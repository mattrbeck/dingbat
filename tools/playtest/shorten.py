"""`playtest.py shorten`: the same route in fewer frames.

A frozen script waits as long as the slowest emulator needed when it was
authored, and authors often let an intro or a dialogue play out where a
button would have skipped it. This replays the script on the authoring
emulators in lockstep and, one segment (the steps up to a checkpoint) at a
time, from a save state at the step being shortened:

  - every `wait` and every `press ... after=` is cut to the fewest frames
    that still reach the same checkpoint screen, plus `margin`
  - every `tap` (a frozen mash) is cut to the fewest presses, also at a
    faster rate (`every=`)
  - a long `wait` is tried with a press of each `skip` key at its start
    (A skipping an intro); kept only when it saves `SKIP_GAIN` frames

A candidate passes when every emulator's checkpoint is the same screen as
that emulator's own checkpoint on the route so far (the reference: the
original steps of the segment played from the shortened prefix): IDENTICAL,
or SLIP or MINOR with the same text and the same entry selected. A
reference that moved from the original route's checkpoint is reported as
DRIFT with how alike its text is, for a human: a scrolled screen or a
timer is harmless, a menu on another entry is not, and the two can read
equally unalike. When the new route fails its save, the message names the
segment before the first drift; `--keep` leaves named segments uncut.

Binary search assumes a shorter wait that fails is not followed by a still
shorter one that passes, which holds for "the game ignores input until it is
ready" and is checked anyway: the value kept is always one that passed.
Steps after a segment's last checkpoint are left alone: in [new] they lead to
the battery write, whose timing no screen shows. [new] is replayed whole at
the end and must still write a save of the same size (and, for games with a
decoder in saves.py, the same player fields); [load] is then shortened from
the new saves.

Comments in the script are kept; the `[reached ...]` / `[taps ...]` counts in
them are the original route's.
"""
import concurrent.futures as cf
import difflib
import os
import shutil

import classify
import emu as emulib
import runner
import saves as saveslib
import screen
import script
import session as sessionlib

SKIP_MIN = 120      # waits shorter than this are not tried with a skip press
SKIP_GAIN = 30      # frames a skip press must save over plain shortening
TEXT_SAME = 0.9     # OCR similarity of a MINOR picture that shows the same screen
SLOW = ('nba',)     # the second reference: several times slower, so tried last


class Rig:
    """The authoring emulators in lockstep, with named save states."""

    def __init__(self, rom, emus, workdir, rtc, save=None):
        self.dir = workdir
        self.reader = screen.ScreenReader()
        self.execs = {}
        for n in emus:
            seed = save.get(n) if isinstance(save, dict) else save
            e = emulib.Emulator(n, rom, os.path.join(workdir, 'env', n), rtc_epoch=rtc, save_in=seed)
            self.execs[n] = runner.Executor(e, os.path.join(workdir, 'shots', n), self.reader)
        self.states = {}
        self.pool = cf.ThreadPoolExecutor(len(self.execs))

    def each(self, fn, only=None):
        futs = {n: self.pool.submit(fn, ex) for n, ex in self.execs.items() if only is None or n in only}
        return {n: f.result() for n, f in futs.items()}

    def save(self, tag):
        def one(ex):
            ex.emu.state_save(os.path.join(self.dir, f'{tag}-{ex.emu.name}.state'))
            return ex.emu.frame, ex.emu.held
        self.states[tag] = self.each(one)

    def load(self, tag, only=None):
        def one(ex):
            ex.emu.state_load(os.path.join(self.dir, f'{tag}-{ex.emu.name}.state'))
            ex.emu.frame, held = self.states[tag][ex.emu.name]
            sessionlib.restore_keys(ex.emu, held)
        self.each(one, only)

    def play(self, steps, only=None):
        def one(ex):
            for s in steps:
                ex.do(s)
        self.each(one, only)

    def probe(self, cp, tag, only=None):
        """Every emulator's checkpoint `cp`, pictures under shots/<tag>/."""
        def one(ex):
            ex.outdir = os.path.join(self.dir, 'shots', tag, ex.emu.name)
            os.makedirs(ex.outdir, exist_ok=True)
            return ex.checkpoint(cp['name'], cp['window'], cp.get('compare', 'pixels'))
        return self.each(one, only)

    def quit(self, savedir):
        os.makedirs(savedir, exist_ok=True)
        out = {}
        for n, ex in self.execs.items():
            p = ex.emu.quit()
            if os.path.exists(p) and os.path.getsize(p):
                out[n] = os.path.join(savedir, n + '.sav')
                shutil.copyfile(p, out[n])
        return out

    def close(self):
        for ex in self.execs.values():
            ex.emu.kill()
        self.pool.shutdown()
        self.reader.close()


def frames_of(step):
    op = step['op']
    if op == 'wait':
        return step['frames']
    if op == 'press':
        return step['hold'] + step['after']
    if op == 'tap':
        return step['times'] * step['every']
    if op == 'checkpoint':
        return 2 * step['window']
    return 0


def merge_waits(steps):
    """Adjacent waits as one (a frozen `until` is often followed by a fixed
    wait); the merged step keeps every line it came from."""
    out = []
    for s in steps:
        if s['op'] == 'wait' and out and out[-1]['op'] == 'wait':
            out[-1] = dict(out[-1], frames=out[-1]['frames'] + s['frames'],
                           lines=out[-1]['lines'] + [s['line']])
        else:
            out.append(dict(s, lines=[s['line']]))
    return out


def segments(steps):
    """[(steps, checkpoint)] for each checkpoint that is judged, then
    (trailing steps, None)."""
    out, cur = [], []
    for s in steps:
        if s['op'] == 'checkpoint' and s.get('compare', 'pixels') != 'none':
            out.append((cur, s))
            cur = []
        else:
            cur.append(s)
    out.append((cur, None))
    return out


def judge(ref, got):
    """{emu: verdict} of each emulator's checkpoint against its reference."""
    return {n: classify.classify(ref[n], got.get(n))['verdict'] for n in ref}


def text_alike(a, b):
    la, lb = (sorted(screen.normalize(t) for t in c['text'].split(' | ')) for c in (a, b))
    return difflib.SequenceMatcher(None, '\n'.join(la), '\n'.join(lb)).ratio()


def same_screen(ref, got):
    """The checkpoint shows what its reference does. MINOR alone is not
    enough: a menu cursor one entry off is a few pixels (Emerald's START
    menu on BAG instead of SAVE read MINOR, and the route never saved); nor
    is SLIP: a blinking PRESS START seen in the window but off on the
    checkpoint frame left Emerald's title checkpoint without it. Either must
    also read the same and have the same entry selected."""
    if got is None:
        return False
    v = classify.classify(ref, got)['verdict']
    if v == 'IDENTICAL' or (v == 'MINOR' and ref.get('compare') in ('text', 'none')):
        return True
    return (v in ('SLIP', 'MINOR') and text_alike(ref, got) >= TEXT_SAME
            and screen.normalize(ref.get('selected') or '') == screen.normalize(got.get('selected') or ''))


def all_same(ref, got):
    return all(same_screen(ref[n], got.get(n)) for n in ref)


def drift_of(original, ref):
    """{emu: [verdict, on-screen text similarity]} where the reference moved
    from the original route's checkpoint: a scrolled screen or a timer keeps
    most of its text, a different screen does not."""
    out = {}
    for n, v in judge(original, ref).items():
        if not same_screen(original[n], ref[n]):
            out[n] = [v, round(text_alike(original[n], ref[n]), 2)]
    return out

class Shortener:
    def __init__(self, rig, margin, skip, log):
        self.rig = rig
        self.margin = margin
        self.skip = skip
        self.log = log
        self.trials = 0

    def passes(self, seg, k, variant, cp, ref):
        """Steps `variant` in place of seg[k], the rest of the segment as it
        stands, from the state before seg[k]: same checkpoint screens? The
        slow emulators play only once the others pass (every trial starts
        from a state load, so one that sat a trial out is not behind)."""
        self.trials += 1
        names = list(self.rig.execs)
        fast = [n for n in names if n not in SLOW] or names
        for group in (fast, [n for n in names if n not in fast]):
            if not group:
                continue
            self.rig.load('pre', group)
            self.rig.play(variant + seg[k + 1:], group)
            got = self.rig.probe(cp, 'trial', group)
            if not all_same({n: ref[n] for n in group}, got):
                return False
        return True

    def search(self, lo, hi, ok):
        """Smallest n in [lo, hi] with ok(n), given ok(hi)."""
        while lo < hi:
            mid = (lo + hi) // 2
            if ok(mid):
                hi = mid
            else:
                lo = mid + 1
        return hi

    def shrink_wait(self, seg, k, cp, ref):
        s = seg[k]
        n = s['frames']

        def plain(f):
            return [dict(s, frames=f)] if f else []
        best_n = self.search(0, n, lambda f: self.passes(seg, k, plain(f), cp, ref))
        best = self.settle(seg, k, cp, ref, plain, best_n, n)
        if self.skip and n >= SKIP_MIN:
            for key in self.skip:
                press = dict(op='press', keys=[key], hold=6, after=0, inserted=True)

                def skipped(f, press=press):
                    return [press] + plain(f)
                if not self.passes(seg, k, skipped(n), cp, ref):
                    continue
                f = self.search(0, n, lambda f: self.passes(seg, k, skipped(f), cp, ref))
                cand = self.settle(seg, k, cp, ref, skipped, f, n)
                if sum(map(frames_of, cand)) + SKIP_GAIN <= sum(map(frames_of, best)):
                    best = cand
        return best

    def settle(self, seg, k, cp, ref, make, found, original):
        """`found` plus the margin when that passes too; else the original:
        a value the margin breaks sits next to a failure."""
        if found >= original:
            return make(original)
        padded = min(original, found + self.margin)
        if padded == found or self.passes(seg, k, make(padded), cp, ref):
            return make(padded)
        return make(original)

    def shrink_press(self, seg, k, cp, ref):
        s = seg[k]

        def make(a):
            return [dict(s, after=a)]
        a = self.search(0, s['after'], lambda a: self.passes(seg, k, make(a), cp, ref))
        return self.settle(seg, k, cp, ref, make, a, s['after'])

    def shrink_tap(self, seg, k, cp, ref):
        s = seg[k]
        best = [s]
        rates = sorted({s['every'], max(s['hold'] + 2, s['every'] * 3 // 4), max(s['hold'] + 2, s['every'] // 2)},
                       reverse=True)
        for every in rates:
            def make(t, every=every):
                return [dict(s, times=t, every=every)] if t else []
            if every == s['every']:
                top = s['times']
            else:
                top = -(-s['times'] * s['every'] // every) + 2
                if not self.passes(seg, k, make(top), cp, ref):
                    continue
            t = self.search(0, top, lambda t: self.passes(seg, k, make(t), cp, ref))
            # one more press as the margin, as long as it still passes
            cand = make(t + 1) if t and self.passes(seg, k, make(t + 1), cp, ref) else make(t)
            if sum(map(frames_of, cand)) < sum(map(frames_of, best)):
                best = cand
        return best

    def segment(self, seg, cp, original, idx, keep=False):
        """Shortens seg (steps before checkpoint cp) from the rig's current
        state (only measures it when `keep`); leaves the rig after the
        checkpoint. Returns the new steps, the reference drift (verdicts
        against the original) and the new checkpoints."""
        self.rig.save('seg')
        self.rig.save('pre')
        self.rig.play(seg)
        ref = self.rig.probe(cp, f'ref{idx:02}')
        drift = drift_of(original, ref) if original else {}
        if keep:
            return list(seg), drift, ref
        out = list(seg)
        k = 0
        while k < len(out):
            s = out[k]
            if s['op'] == 'wait':
                repl = self.shrink_wait(out, k, cp, ref)
            elif s['op'] == 'press' and s['after']:
                repl = self.shrink_press(out, k, cp, ref)
            elif s['op'] == 'tap':
                repl = self.shrink_tap(out, k, cp, ref)
            else:
                repl = [s]
            out[k:k + 1] = repl
            # advance the saved state past the steps now decided
            self.rig.load('pre')
            self.rig.play(repl)
            self.rig.save('pre')
            k += len(repl)
        # the checkpoint as the new script will play it: the whole segment
        # from one state load (a state saved just before a checkpoint has
        # come back different in the second reference)
        self.rig.load('seg')
        self.rig.play(out)
        got = self.rig.probe(cp, f'new{idx:02}')
        if not all_same(ref, got):
            self.log(f'   {cp["name"]}: the shortened segment no longer passes ({judge(ref, got)}); '
                     'keeping it as it was')
            self.rig.load('seg')
            self.rig.play(seg)
            return list(seg), drift, self.rig.probe(cp, f'new{idx:02}')
        return out, drift, got


def shorten_section(rig, steps, originals, margin, skip, log, keep=()):
    """-> (new steps, report rows, {checkpoint: {emu: checkpoint}}).
    Segments ending at a checkpoint named in `keep` stay as they are."""
    sh = Shortener(rig, margin, skip, log)
    new, rows, cps = [], [], {}
    for idx, (seg, cp) in enumerate(segments(merge_waits(steps))):
        if cp is None:
            new += seg
            rig.play(seg)
            break
        before = sum(map(frames_of, seg))
        t0 = sh.trials
        out, drift, cps[cp['name']] = sh.segment(seg, cp, originals.get(cp['name']), idx, keep=cp['name'] in keep)
        after = sum(map(frames_of, out))
        rows.append({'checkpoint': cp['name'], 'frames': [before, after], 'trials': sh.trials - t0,
                     'drift': drift})
        log(f'   {cp["name"]:24} {before:6} -> {after:6} frames  ({sh.trials - t0} trials)'
            + ('  kept' if cp['name'] in keep else '')
            + (f'  DRIFT from the original: {", ".join(f"{n} {v} (text {t:.0%} alike)" for n, (v, t) in drift.items())}'
               if drift else ''))
        new += out + [cp]
    return new, rows, cps


def first_drift(rows):
    """The segment before the first checkpoint whose reference moved from
    the original route, and that checkpoint: where to look when the new
    route goes wrong."""
    for i, r in enumerate(rows):
        if r['drift']:
            return (rows[i - 1]['checkpoint'] if i else None), r['checkpoint']
    return None, None


def play_original(rom, emus, workdir, rtc, steps, save=None, quit_to=None):
    """Every checkpoint of `steps` as the script plays them, and the saves
    when `quit_to`."""
    rig = Rig(rom, emus, workdir, rtc, save=save)
    try:
        cps = {}
        for seg, cp in segments(steps):
            rig.play(seg)
            if cp:
                cps[cp['name']] = rig.probe(cp, 'orig')
        return cps, (rig.quit(quit_to) if quit_to else None)
    finally:
        rig.close()


def check_saves(old, new, rom_path):
    """None when every emulator's new save stands in for its old one."""
    rom = saveslib.rom_info(rom_path)
    for n, p in old.items():
        if n not in new:
            return f'{n} wrote no save'
        a, b = saveslib.describe(p, rom), saveslib.describe(new[n], rom)
        if b['blank'] or a['size'] != b['size']:
            return f'{n}: save {b["size"]} bytes, blank={b["blank"]} (was {a["size"]})'
        cmp = saveslib.compare(p, new[n], rom)
        if 'decoded_equivalent' in cmp and not cmp['decoded_equivalent']:
            return f'{n}: decoded save differs: {cmp["decoded"]}'
    return None


def render(text, parsed, sections, notes):
    """The script's text with each shortened section's steps in place of its
    old ones, comments kept; `notes` (comment lines) go above the first
    section."""
    lines = text.splitlines()
    edits = {}
    for name, steps in sections.items():
        for s in parsed[name]:
            edits[s['line']] = []          # a step no new step names is gone
        pending, last = [], None
        for s in steps:
            if s.get('inserted'):
                pending.append(script.format_step(s))
                continue
            first = s['lines'][0]
            edits[first] = pending + [script.format_step(s)]
            pending, last = [], first
        if pending:
            edits[last] = edits[last] + pending
    out, noted = [], False
    for n, raw in enumerate(lines, 1):
        if raw.strip().startswith('[') and not noted:
            while out and not out[-1].strip():
                out.pop()
            out += notes + ['']
            noted = True
        out.extend(edits.get(n, [raw]))
    return '\n'.join(out) + '\n'


class ShortenFailed(RuntimeError):
    pass


def shorten(path, rom, outroot, rtc, emus, margin=sessionlib.SLACK, skip=('A', 'START'), keep=(), log=print):
    """-> (new script text, report). Works in out/shorten/<sha1[:12]>/."""
    text = open(path).read()
    play = script.parse(text)
    work = os.path.join(outroot, 'shorten', os.path.basename(path)[:12])
    shutil.rmtree(work, ignore_errors=True)
    os.makedirs(work)
    has_save = play['meta'].get('save', '').split(':')[0].strip() not in ('none', 'skip')
    report = {'emus': emus, 'margin': margin, 'skip': list(skip), 'sections': {}}
    sections, saves = {}, None
    for name in script.SECTIONS:
        steps = play[name]
        if not steps:
            continue
        if name == 'load' and not saves:
            raise ShortenFailed('[load] needs the saves [new] wrote, and there are none')
        seed = saves if name == 'load' else None
        quit_to = (lambda d: os.path.join(work, d)) if name == 'new' and has_save else (lambda d: None)
        log(f'[{name}] original route')
        orig, orig_saves = play_original(rom, emus, os.path.join(work, f'orig-{name}'), rtc, steps,
                                         save=seed, quit_to=quit_to('orig-saves'))
        log(f'[{name}] shortening')
        rig = Rig(rom, emus, os.path.join(work, f'short-{name}'), rtc, save=seed)
        try:
            new, rows, cps = shorten_section(rig, steps, orig, margin, skip, log, keep)
        finally:
            rig.close()
        # the new route from boot, as a run will play it: the shortening
        # replayed from states, which a fresh run must agree with
        log(f'[{name}] replaying the new route from boot')
        fresh, new_saves = play_original(rom, emus, os.path.join(work, f'check-{name}'), rtc, new,
                                         save=seed, quit_to=quit_to('new-saves'))
        for cp, got in cps.items():
            bad = {n: v for n, v in judge(got, fresh.get(cp, {})).items()
                   if not same_screen(got[n], fresh.get(cp, {}).get(n))}
            if bad:
                raise ShortenFailed(f'[{name}] {cp}: a fresh run of the new route differs from the shortening '
                                    f'({bad}): an emulator does not replay its save states exactly')
        if orig_saves is not None:
            why = check_saves(orig_saves, new_saves, rom)
            if why:
                suspect, at = first_drift(rows)
                hint = (f'; the route first moved from the original at {at}: try --keep {suspect}' if suspect else '')
                raise ShortenFailed(f'[new] the shortened route does not save as the original did: {why}{hint}')
            saves = new_saves
        before = sum(map(frames_of, steps))
        after = sum(map(frames_of, new))
        report['sections'][name] = {'frames': [before, after], 'segments': rows}
        log(f'[{name}] {before} -> {after} frames')
        sections[name] = new
    summary = ', '.join(f'[{n}] {r["frames"][0]} -> {r["frames"][1]}' for n, r in report['sections'].items())
    notes = [f'# Shortened (shorten.py, {",".join(emus)}, margin {margin}): {summary} frames;',
             '# the [reached]/[taps] counts in comments are the original route\'s.']
    return render(text, play, sections, notes), report
