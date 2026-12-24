#!/usr/bin/env python3
"""A decision model plays a game to its first save: a script for a game the
corpus has none for.

  drive.py ROM --name NAME [--goal TEXT] [--model openrouter:typesafe/jev-1.16]
           [--fallback openrouter:google/gemini-decision-2] [--max-steps 400]

It plays in a lockstep session on the authoring emulators (session.py), so
every step it takes is recorded as a frozen script, as a live author's
would be. Each step is one request (decide.py) with the screen now, the
screen at the last step and the last few actions; besides the button it
asks whether the screen is the title, whether the player is in play, and
whether the game has just been saved. Then:

  - the chosen button is pressed and held 6 frames, then 40 frames run
  - a press (or a wait) that changes nothing, or a press that lands on a
    screen seen LOOP times,
    is rewound and the next likeliest button not yet tried on that screen
    is pressed instead (the models judge a screen well but cannot see
    ahead: code does the trying); once every button has been tried on a
    screen it starts over there, and a screen seen LOOP times is named as
    such in the prompt
  - once in play, the prompt says to look for a way to save (and --hint
    can say where)
  - a press is also rewound when the lead emulator, given the same frames
    with nothing pressed, ends on the same frame: the game took no notice
  - an answer below `--escalate` confidence goes to the fallback model
  - once in play with no save, every SWEEP_EVERY steps each menu button is
    pressed in turn and the screen read for SAVE (the screen reader, no
    model call); a menu that shows one stays open. After --play-budget
    steps in play with no save, it gives up
  - checkpoints are taken the first time a screen reads as the title, the
    first time it reads as play, and at the save
  - it stops once the save reads as done, or the lead emulator's battery
    file (`flush`ed after every step) has been written after the title; then it waits
    until every emulator's battery file has stopped changing (then runs 120 frames so the
    battery write lands), or after --max-steps

[load] is then played the same way from each emulator's own save, until
the loaded game is in play. The script goes to out/drive/<name>.play;
`playtest.py shorten` then tightens it, and `run` checks it.
"""
import argparse
import datetime
import hashlib
import json
import os
import re
import shutil
import sys

HERE = os.path.dirname(os.path.abspath(__file__))
sys.path.insert(0, HERE)

import decide  # noqa: E402
import emu as emulib  # noqa: E402
import img  # noqa: E402
import saves as saveslib  # noqa: E402
import screen  # noqa: E402
import session as sessionlib  # noqa: E402

OUT = os.environ.get('PLAYTEST_OUT', os.path.join(HERE, 'out'))
DEFAULT_RTC = 1136073600
HOLD, AFTER = 6, 40
LOOP = 3               # a screen seen this often is a loop
SEEK_SAVE = ('The game is in play now: find a way to save. Open the menus (START, or A or B outside a menu) '
             'and look for an entry like Save, Record, Diary or Rest; in a town, a save point, inn or church.')
SAVE_WRITE = 60        # frames past the last battery write, then the checkpoint
SURE = 0.8             # a yes/no answer counts from this probability
PLAY_AFTER = 60        # with no title seen, "in play" counts from this step
TEXTS = 3              # lines of game text remembered for the prompt
PLAY_BUDGET = 200      # steps from the first "in play" to a save, or stop
NO_PLAY_AFTER = 70     # steps past the title that stand in for "in play"
SWEEP_AFTER = 30       # steps in play with no save before the menus are swept
SWEEP_EVERY = 60
SWEEP_KEYS = ('START', 'SELECT', 'B', 'R', 'L')
SAVE_WORDS = re.compile(r'\b(SAVE|RECORD|DIARY|REPORT)\b', re.I)

CHECKS = {
    'title': 'The screen is the game\'s title screen (the logo, usually with PRESS START).',
    'playing': 'The player is in control of the game itself: walking a character, moving a cursor over a map '
               'or battlefield, or racing. Not a title screen, an intro, a cutscene, a file or options menu, '
               'or a text box being read.',
    'saved': 'The screen says the game has just been saved (for example "saved the game", "save complete", '
             '"data saved").',
}
LOAD_CHECKS = {k: v for k, v in CHECKS.items() if k != 'saved'}


def ident_of(h, read):
    """What makes two screens the same one for the prompt's "come up N
    times": the text and the highlighted entry when there is text (an
    animated menu never repeats a frame hash), else the frame hash. Buttons
    tried and presses undone go by the exact frame: the same text can be a
    different screen (a chess move leaves the board's text as it was)."""
    words = read['text'].split()
    if len(words) < 2:
        return h
    return 'T:' + screen.normalize(read['text']) + '|' + screen.normalize(read.get('selected') or '')


def yes_no(statement):
    return {'type': 'choice', 'instructions': f'Is this true of the screen now? {statement}',
            'criteria': {'yes': 'It is true.', 'no': 'It is not true.'}}


def blank(battery):
    """A battery file that holds nothing (None, not known, is not blank)."""
    return battery is not None and not (battery.strip(b'\xff') and battery.strip(b'\0'))


class Driver:
    def __init__(self, name, rom, title, goal, model, fallback, escalate, emus, rtc, save=None, log=print,
                 seek_save=False, targets=()):
        self.name = name
        self.title = title
        self.goal = goal
        self.model = model.split(':', 1)
        self.fallback = fallback.split(':', 1) if fallback else None
        self.escalate = escalate
        self.log = log
        self.sess = sessionlib.Session(name, rom, emus, OUT, save=save, rtc=rtc)
        self.lead = next(iter(self.sess.execs.values())).emu
        self.dir = os.path.join(OUT, 'drive', name)
        os.makedirs(os.path.join(self.dir, 'screens'), exist_ok=True)
        self.history, self.prev = [], None
        self.texts = []
        self.text = ''         # the screen's text now
        self.text_log = []     # (step, normalized text) of every screen with words
        self.targets = set(targets)   # [load]: texts that mean the saved game is back
        self.in_play_at = None
        self.title_at = None
        self.swept_at = None
        self.split = None      # (step, frame, key) since which the emulators' screens differ
        self.seen, self.tried, self.seen_frames = {}, {}, {}
        self.checkpoints = set()
        self.calls, self.cost, self.steps = 0, 0.0, 0
        self.seek_save = seek_save
        self.battery = self.written()
        self.trace = open(os.path.join(self.dir, f'{self.sess.section}.jsonl'), 'w')

    def screen(self):
        ppm = os.path.join(self.dir, 'screens', 'now.ppm')
        self.lead.shot(ppm)
        h = self.lead.hash()
        png = os.path.join(self.dir, 'screens', f'{self.sess.section}-{self.steps:04}-{h[:8]}.png')
        img.write_png(png, img.upscale(img.read_ppm(ppm), 2))
        # directions given in a text box are gone once it closes: keep the
        # last few sentences the game showed
        r = self.sess.reader.read(ppm, key=h)
        text = self.text = r['text'].replace(' | ', ' ')
        if len(text.split()) >= 3:
            self.text_log.append((self.steps, screen.normalize(text)))
        if len(text.split()) >= 4 and not any(text in t or t in text for t in self.texts[-1:]):
            self.texts = (self.texts + [text[:160]])[-TEXTS:]
        return h, png, ident_of(h, r)

    def do(self, *lines):
        for line in lines:
            r = self.sess.command(line)
            if r.get('error') or r.get('recorded') is False:
                raise RuntimeError(f'{line!r}: {r.get("error") or r.get("results")}')

    def ask(self, png, checks, note=''):
        s = {'game': self.title, 'goal': self.goal, 'history': self.history[-decide.HISTORY:],
             'image': png, 'prev_image': self.prev, 'note': note}
        extra = {k: yes_no(v) for k, v in checks.items()}
        r = decide.ask(*self.model, s, extra)
        self.count(self.model, r)
        ans = r.get('answers') or {}
        if r.get('_error'):
            raise RuntimeError(r['_error'])
        button = ans.get('button') or {}
        if self.fallback and (button.get('confidence') or 0) < self.escalate:
            r2 = decide.ask(*self.fallback, s)
            self.count(self.fallback, r2)
            if (r2.get('answers') or {}).get('button'):
                button = dict(r2['answers']['button'], escalated=True)
        flags = {k: ((ans.get(k) or {}).get('probabilities') or {}).get('yes', 0) for k in checks}
        return button, flags

    def count(self, model, r):
        self.calls += 1
        tok, cost = decide.tokens_and_cost(model[1], r)
        self.cost += cost or 0

    def settle(self, most=20):
        """Waits in steps of 60 frames until no emulator's battery file has
        changed for two steps: emulators write a save at different speeds
        (mGBA takes longer over a Gen3 flash save than dingbat)."""
        def files():
            out = {}
            for n, ex in self.sess.execs.items():
                try:
                    ex.emu.cmd('flush')
                except emulib.DriverError:
                    continue        # no flush (the second reference)
                p = ex.emu.save_path
                out[n] = open(p, 'rb').read() if os.path.exists(p) else b''
            return out
        last, still = files(), 0
        for _ in range(most):
            self.do('wait 60')
            now = files()
            still = still + 1 if now == last else 0
            last = now
            if still >= 2:
                return True
        return False

    def written(self):
        """The lead emulator's battery file as it stands (`flush` first)."""
        try:
            self.lead.cmd('flush')
        except emulib.DriverError:
            return None
        p = self.lead.save_path
        return open(p, 'rb').read() if os.path.exists(p) else b''

    def act(self, key):
        self.do('wait 60' if key == 'WAIT' else f'press {key} hold={HOLD} after={AFTER}')

    def ignored(self):
        """After a press from mark `try`: True when the lead emulator ends on
        the same frame with nothing pressed, i.e. the game took no notice
        (an animated screen changes either way, so comparing with the
        screen before the press cannot tell). Only the lead runs it."""
        lead, name = self.lead, self.lead.name
        pressed, frame, held = lead.hash(), lead.frame, lead.held
        tmp = os.path.join(self.sess.dir, f'idle-{name}.state')
        lead.state_save(tmp)
        lead.state_load(os.path.join(self.sess.dir, f'mark-try-{name}.state'))
        sessionlib.restore_keys(lead, self.sess.marks['try'][2][name][1])
        lead.run(HOLD + AFTER)
        idle = lead.hash()
        lead.state_load(tmp)
        lead.frame = frame
        sessionlib.restore_keys(lead, held)
        return idle == pressed

    def read(self):
        ppm = os.path.join(self.dir, 'screens', 'now.ppm')
        self.lead.shot(ppm)
        h = self.lead.hash()
        return h, self.sess.reader.read(ppm, key=h)

    def read_text(self):
        return self.read()[1]['text'].replace(' | ', ' ')

    def sweep(self):
        """Opens each menu button in turn and reads the screen for a save
        entry (the screen reader, no model call); the first that shows one
        stays open, the rest are rewound."""
        self.swept_at = self.steps
        for key in SWEEP_KEYS:
            self.do('mark sweep')
            self.act(key)
            m = SAVE_WORDS.search(self.read_text())
            if m:
                self.history.append(f'pressed {key}')
                self.log(f'   sweep at step {self.steps}: {key} shows "{m.group(0)}"')
                return key
            self.do('rewind sweep')
        self.log(f'   sweep at step {self.steps}: no menu shows a save')
        return None

    def checkpoint(self, name):
        if name not in self.checkpoints:
            if name == 'in_play':
                self.in_play_at = self.steps
            if name == 'title':
                self.title_at = self.steps
            self.checkpoints.add(name)
            self.do(f'checkpoint {name} window=30')
            self.log(f'   checkpoint {name} at step {self.steps}')

    def anchor(self):
        """The step that stands in for "in play" when seeking a save: in
        play itself, else a while after the title (a card or golf game may
        never read as play), else PLAY_AFTER (a game list with no title);
        the earliest, so play read late does not restart the budget."""
        stand_in = PLAY_AFTER if self.title_at is None else self.title_at + NO_PLAY_AFTER
        return stand_in if self.in_play_at is None else min(self.in_play_at, stand_in)

    def step(self, checks):
        h, png, ident = self.screen()
        self.seen[ident] = self.seen.get(ident, 0) + 1
        self.seen_frames[h] = self.seen_frames.get(h, 0) + 1
        tried = self.tried.setdefault(h, set())
        note = []
        if self.texts:
            note.append('Text the game showed recently, oldest first: '
                        + ' / '.join(f'"{t}"' for t in self.texts) + '.')
        if self.seek_save and self.steps >= self.anchor():
            m = SAVE_WORDS.search(self.text)
            note.append(f'The screen shows "{m.group(0)}": choose it to save.' if m else SEEK_SAVE)
        if self.seen[ident] >= LOOP:
            note.append(f'This screen has come up {self.seen[ident]} times: do something not yet done here'
                        + (f' (already pressed: {", ".join(sorted(tried))})' if tried else '') + '.')
        button, flags = self.ask(png, checks, ' '.join(note))
        probs = button.get('probabilities') or {}
        ranked = sorted(probs, key=probs.get, reverse=True) or ['A']
        order = [k for k in ranked if k not in tried]
        if not order:
            # every button has been tried here: the way on may be a button
            # tried before, from somewhere else in the game, so start over
            tried.clear()
            order = ranked
        record = {'step': self.steps, 'frame': self.lead.frame, 'screen': h, 'flags': flags,
                  'choice': button.get('choice'), 'confidence': button.get('confidence'),
                  'escalated': bool(button.get('escalated')), 'pressed': None, 'rejected': []}
        if flags.get('title', 0) >= SURE:
            self.checkpoint('title')
        # an intro or attract demo can look like play: before the title it
        # is not
        if flags.get('playing', 0) >= SURE and ('title' in self.checkpoints or self.steps >= PLAY_AFTER):
            self.checkpoint('in_play')
        # a game that never reads as play is back when a screen from just
        # before its save comes up again
        elif self.targets and 'title' in self.checkpoints and screen.normalize(self.text) in self.targets:
            self.checkpoint('in_play')
        # a screen that only sounds like a save leaves the file blank
        if flags.get('saved', 0) >= SURE and not blank(self.written()):
            record['pressed'] = 'SAVED'
            self.trace.write(json.dumps(record) + '\n')
            return 'saved'
        looping = None
        for key in order[:3]:
            tried.add(key)
            self.do('mark try')
            self.act(key)
            after = self.lead.hash()
            if key != 'WAIT' and after != h and self.ignored():
                record['rejected'].append(key)
                record.setdefault('ignored', []).append(key)
                self.do('rewind try')
                continue
            if after == h or (key != 'WAIT' and self.seen_frames.get(after, 0) >= LOOP):
                record['rejected'].append(key)
                self.do('rewind try')
                if after != h and looping is None:
                    looping = key
                continue
            record['pressed'] = key
            break
        if record['pressed'] is None:
            # back to a well-worn screen beats standing still; failing that,
            # let the game run, which a fade or a timer needs
            record['pressed'] = looping or 'WAIT'
            self.act(record['pressed'])
        # a route that parts the emulators for good (a random preset name,
        # a timer) leaves saves that cannot be compared; an intro a frame
        # apart that comes back together does not count
        if len({ex.emu.hash() for ex in self.sess.execs.values()}) <= 1:
            self.split = None
        elif self.split is None:
            self.split = (self.steps, self.lead.frame, record['pressed'])
        self.history.append('waited' if record['pressed'] == 'WAIT' else f'pressed {record["pressed"]}')
        self.prev = png
        # the battery file says a save happened even when the screen
        # saying so goes by unrecognised
        now = self.battery is not None and self.written()
        # a game may format its save at boot; after the title a write is
        # the game's own (a profile, a new file, a save)
        armed = 'title' in self.checkpoints or 'in_play' in self.checkpoints or self.steps >= PLAY_AFTER
        record['battery'] = bool(armed and now and now != self.battery and not blank(now))
        if now is not False and not armed:
            self.battery = now
        self.trace.write(json.dumps(record) + '\n')
        self.trace.flush()
        return 'saved' if record['battery'] else None

    def play(self, checks, max_steps, until, play_budget=PLAY_BUDGET):
        """Steps until `until(flags)` or the budget; True when reached."""
        while self.steps < max_steps:
            anchor = self.anchor()
            if until == 'saved' and self.steps >= anchor:
                if self.steps - anchor >= play_budget:
                    self.log(f'   stopping: {play_budget} steps in play and no save')
                    return False
                if self.steps - anchor >= SWEEP_AFTER and \
                        (self.swept_at is None or self.steps - self.swept_at >= SWEEP_EVERY):
                    self.sweep()
            self.steps += 1
            if self.step(checks) == 'saved' and until == 'saved':
                return True
            if until == 'playing' and 'in_play' in self.checkpoints:
                return True
            if self.steps % 25 == 0:
                self.log(f'   step {self.steps}: frame {self.lead.frame}, {self.calls} calls, ${self.cost:.4f}')
        return False


def drive(rom, name, title, goal, model, fallback, escalate, emus, rtc, max_steps, log=print,
          play_budget=PLAY_BUDGET):
    """`goal` may carry a hint on where the game saves (--hint)."""
    for sec in ('new', 'load'):
        shutil.rmtree(os.path.join(OUT, 'drive', f'{name}-{sec}'), ignore_errors=True)
        shutil.rmtree(os.path.join(OUT, 'sessions', f'{name}-{sec}'), ignore_errors=True)
    report = {'name': name, 'title': title, 'model': model, 'fallback': fallback,
              'when': datetime.datetime.now().isoformat(timespec='seconds')}
    log(f'[new] {title}: {goal}')
    d = Driver(name + '-new', rom, title, goal, model, fallback, escalate, emus, rtc, log=log, seek_save=True)
    saved = False
    try:
        saved = d.play(CHECKS, max_steps, 'saved', play_budget)
        if saved:
            if not d.settle():
                log('[new] a battery file was still changing after 1200 frames')
            d.do(f'wait {SAVE_WRITE}')
            if len({ex.emu.hash() for ex in d.sess.execs.values()}) <= 1:
                d.split = None      # apart only while one emulator was still saving
            d.checkpoint('saved')
        if d.split:
            log(f'[new] the emulators\' screens differ from step {d.split[0]} (frame {d.split[1]}, '
                f'after {d.split[2]}) to the end: check the route\'s saves before trusting it')
        new_script = d.sess.render()
    finally:
        d.sess.close()
        d.trace.close()
    report['new'] = {'saved': saved, 'split': d.split, 'steps': d.steps, 'calls': d.calls, 'cost': round(d.cost, 4),
                     'frames': d.lead.frame}
    savedir = os.path.join(d.sess.dir, 'saves')
    rominfo = saveslib.rom_info(rom)
    saves = {n: os.path.join(savedir, n + '.sav') for n in emus
             if not saveslib.describe(os.path.join(savedir, n + '.sav'), rominfo).get('blank', True)}
    report['new']['saves'] = sorted(saves)
    log(f'[new] saved={saved} steps={d.steps} calls={d.calls} ${d.cost:.4f} frames={d.lead.frame} '
        f'non-blank saves: {sorted(saves) or "none"}')
    load_script = ''
    if saved and saves:
        log('[load]')
        goal_load = 'continue the saved game until it is being played again'
        last = d.text_log[-1][0] if d.text_log else 0
        targets = {t for st, t in d.text_log if st >= last - 30}
        dl = Driver(name + '-load', rom, title, goal_load, model, fallback, escalate, list(saves), rtc,
                    save=saves, log=log, targets=targets)
        try:
            back = dl.play(LOAD_CHECKS, max_steps // 2, 'playing')
            load_script = dl.sess.render()
        finally:
            dl.sess.close()
            dl.trace.close()
        report['load'] = {'in_play': back, 'steps': dl.steps, 'calls': dl.calls, 'cost': round(dl.cost, 4),
                          'frames': dl.lead.frame}
        log(f'[load] in play={back} steps={dl.steps} calls={dl.calls} ${dl.cost:.4f}')
    sha1 = hashlib.sha1(open(rom, 'rb').read()).hexdigest()
    with open(rom, 'rb') as f:
        f.seek(0xAC)
        code = f.read(4).decode('ascii', 'replace')
    head = [f'@title {title}', f'@file {os.path.basename(rom)}', f'@game {code}', f'@chip {rominfo["chip"]}' + (' + RTC' if rominfo['rtc'] else ''),
            f'@frozen {",".join(saves or emus)}']
    if not saved:
        head.append('@save skip: drive.py did not reach a save')
    head += [f'# {goal}.', f'# Route found by drive.py ({model}'
             + (f', {fallback} below {escalate:.0%} confidence' if fallback else '') + f', {report["when"][:10]}).',
             '']
    text = '\n'.join(head) + '\n' + new_script + ('\n' + load_script if load_script else '')
    out = os.path.join(OUT, 'drive', f'{sha1}.play')
    open(out, 'w').write(text)
    json.dump(report, open(os.path.join(OUT, 'drive', f'{name}-report.json'), 'w'), indent=1)
    log(f'written: {out}')
    return out, report


def main():
    ap = argparse.ArgumentParser(description=__doc__.split('\n\n')[0])
    ap.add_argument('rom')
    ap.add_argument('--name', required=True)
    ap.add_argument('--title', help='default: the ROM file name')
    ap.add_argument('--goal', default='start a new game and play to the first point where the game can be '
                                      'saved, then save it')
    ap.add_argument('--hint', help='where the game saves, for the prompt (e.g. "save at the inn")')
    ap.add_argument('--model', default='openrouter:typesafe/jev-1.16')
    ap.add_argument('--fallback', default='openrouter:google/gemini-decision-2')
    ap.add_argument('--escalate', type=float, default=0.7)
    ap.add_argument('--emus', default=','.join(sessionlib.AUTHORING))
    ap.add_argument('--rtc', type=int, default=DEFAULT_RTC)
    ap.add_argument('--max-steps', type=int, default=400)
    ap.add_argument('--play-budget', type=int, default=PLAY_BUDGET,
                    help='steps from the first in-play screen to a save before giving up')
    a = ap.parse_args()
    title = a.title or os.path.splitext(os.path.basename(a.rom))[0]
    goal = f'{a.goal} ({a.hint})' if a.hint else a.goal
    drive(a.rom, a.name, title, goal, a.model, a.fallback or None, a.escalate, a.emus.split(','), a.rtc,
          a.max_steps, play_budget=a.play_budget)


if __name__ == '__main__':
    main()
