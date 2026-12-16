#!/usr/bin/env python3
"""The cores' reference results: for every ROM CI has, dingbat-rs's chains
of picture, audio and state hashes every EVERY frames (`<core>trace
--every`), kept in tests/trace_refs.txt and checked in CI (rust.yml).

  rust/tools/refs.py check  [--sets=repo,cache,nds] [--jobs=N]
  rust/tools/refs.py update [--sets=...]     rewrite the file, then print what moved

  repo   tests/roms: every .gb, .gbc and .gba in the repository
  cache  $DINGBAT_ROM_CACHE (the ROM suites' downloads), less its four largest
         suites (the ROM suite runs those)
  nds    $DINGBAT_NDS_ROMS (default ~/.cache/dingbat-nds/roms): the nine ROMs
         test.yml's nds-roms job builds

A ROM is named by its set and its path in it, and carries the first 12 hex
digits of its SHA-1: a ROM whose bytes are not the ones the file was made
from (the DS ROMs are built by CI's own toolchain) is not compared and is
listed. A change is reported per ROM as the first checkpoint that differs and
in what (picture, audio, state); rust/tools/lockstep.py then finds the frame
and the instruction between two builds.

Regenerate only for a change meant to move a ROM's output, and say in the
commit which ROMs moved and why. Needs rust/target/release/dingbat-rs
(`rust/tools/ci.sh cli`).
"""
import argparse, concurrent.futures, hashlib, os, subprocess, sys, tempfile, time

ROOT = os.path.dirname(os.path.dirname(os.path.dirname(os.path.abspath(__file__))))
RS = os.environ.get('DINGBAT_RS') or os.path.join(ROOT, 'rust', 'target', 'release', 'dingbat-rs')
REFS = os.path.join(ROOT, 'tests', 'trace_refs.txt')
FRAMES, EVERY = 300, 100
CORE_OF = {'.gb': 'gb', '.gbc': 'gb', '.gba': 'gba', '.nds': 'nds'}
DUMP_ENV = {'gb': ('DINGBAT_GB_AUDIO_DUMP',), 'gba': ('DINGBAT_GBA_AUDIO_DUMP',)}
CACHE_SKIP = ('/docboy-', '/gambatte/', '/gbmicrotest/', '/mooneye-test-suite-wilbertpol/', '/singlestep/')
NDS_CI = ('fb_both', 'snd_tone', 'cheat_probe', 'save_write', 'fw_power',
          'built/touch_test', 'built/simple', 'built/Double_Buffer', 'built/Simple_Tri')
ASPECTS = ('picture', 'audio', 'state')


def annotate(kind, msg):
    print(f'::{kind}::{msg}' if os.environ.get('GITHUB_ACTIONS') else f'{kind}: {msg}', flush=True)


def walk(top, skip=()):
    out = []
    for d, dirs, files in os.walk(top):
        dirs.sort()
        for f in sorted(files):
            rel = os.path.relpath(os.path.join(d, f), top)
            if os.path.splitext(f)[1].lower() in CORE_OF and not any(s in '/' + rel for s in skip):
                out.append(rel)
    return out


def stale():
    """A core source newer than the binary (a desk's own build only: CI's
    checkout writes every file after the binary's cache was made)."""
    if os.environ.get('CI') or os.environ.get('DINGBAT_RS'):
        return None
    built = os.path.getmtime(RS)
    for d, _, files in os.walk(os.path.join(ROOT, 'rust', 'crates', 'dingbat-core', 'src')):
        for f in files:
            if os.path.getmtime(os.path.join(d, f)) > built:
                return os.path.relpath(os.path.join(d, f), ROOT)
    return None


def rom_sets(sets):
    """[(set, root, relative path)]"""
    out = []
    if 'repo' in sets:
        top = os.path.join(ROOT, 'tests', 'roms')
        out += [('repo', top, r) for r in walk(top)]
    if 'cache' in sets:
        top = os.environ.get('DINGBAT_ROM_CACHE', '')
        if top and os.path.isdir(top):
            out += [('cache', top, r) for r in walk(top, CACHE_SKIP)]
        else:
            annotate('warning', f'no ROM cache at {top or "$DINGBAT_ROM_CACHE (unset)"}: the cache set is skipped')
    if 'nds' in sets:
        top = os.environ.get('DINGBAT_NDS_ROMS') or os.path.expanduser('~/.cache/dingbat-nds/roms')
        have = [n for n in NDS_CI if os.path.isfile(os.path.join(top, n + '.nds'))]
        if len(have) < len(NDS_CI):
            annotate('warning', f'DS ROMs missing from {top}: {", ".join(n for n in NDS_CI if n not in have)}')
        out += [('nds', top, n + '.nds') for n in have]
    return out


def sha12(path):
    with open(path, 'rb') as f:
        return hashlib.sha1(f.read()).hexdigest()[:12]


def trace(entry, timeout):
    """-> (key, sha12, tokens or None, error)"""
    kind, top, rel = entry
    rom = os.path.join(top, rel)
    core = CORE_OF[os.path.splitext(rel)[1].lower()]
    key = f'{kind} {rel}'
    with tempfile.TemporaryDirectory() as tmp:
        # a copy, alone in its directory: nothing beside the ROM (a .sav)
        # is read, and nothing is written next to the original
        local = os.path.join(tmp, 'rom' + os.path.splitext(rel)[1])
        with open(rom, 'rb') as src, open(local, 'wb') as dst:
            dst.write(src.read())
        env = dict(os.environ, TZ='UTC')
        for v in ('DINGBAT_GB_AUDIO_DUMP', 'DINGBAT_GBA_AUDIO_DUMP', 'TRACE_AUDIO', 'TRACE_LAST'):
            env.pop(v, None)
        for v in DUMP_ENV.get(core, ()):
            env[v] = os.path.join(tmp, 'audio.raw')
        env['DINGBAT_GBA_AUDIO_DUMP_FINE'] = '1'
        try:
            p = subprocess.run([RS, core + 'trace', local, str(FRAMES), f'--every={EVERY}'], cwd=tmp, env=env,
                               capture_output=True, text=True, timeout=timeout)
        except subprocess.TimeoutExpired:
            return key, sha12(rom), None, f'timed out after {timeout}s'
    toks = [l.split()[2] for l in p.stdout.splitlines() if l.startswith('C ')]
    if p.returncode != 0 or len(toks) != FRAMES // EVERY:
        return key, sha12(rom), None, f'exit {p.returncode}: {p.stderr.strip()[-300:]}'
    return key, sha12(rom), toks, ''


def read_refs(path=REFS):
    refs = {}
    if os.path.exists(path):
        for line in open(path):
            if line.startswith('#') or not line.strip():
                continue
            kind, rest = line.rstrip('\n').split(' ', 1)
            rel, sha, *toks = rest.rsplit(' ', FRAMES // EVERY + 1)
            refs[f'{kind} {rel}'] = (sha, toks)
    return refs


def write_refs(rows, path=REFS):
    with open(path, 'w') as f:
        f.write(f'# dingbat-rs <core>trace --every={EVERY}, {FRAMES} frames (rust/tools/refs.py): set, ROM,\n'
                '# its SHA-1 (12 digits), then per checkpoint picture.audio.state, FNV-1a; the picture and\n'
                '# audio hashes run over every frame before the checkpoint.\n')
        for key in sorted(rows):
            sha, toks = rows[key]
            f.write(f'{key} {sha} {" ".join(toks)}\n')


def first_change(old, new):
    """'frames A-B: picture, state' for the first checkpoint that differs."""
    for i, (a, b) in enumerate(zip(old, new)):
        if a != b:
            what = [n for n, x, y in zip(ASPECTS, a.split('.'), b.split('.')) if x != y]
            return f'frames {i * EVERY}-{(i + 1) * EVERY - 1}: {", ".join(what)}'
    return None


def main():
    ap = argparse.ArgumentParser(description=__doc__.split('\n\n')[0])
    ap.add_argument('cmd', choices=['check', 'update'])
    ap.add_argument('--sets', default='repo,cache,nds')
    ap.add_argument('--jobs', type=int, default=(os.cpu_count() or 2) if os.environ.get('CI') else 2)
    ap.add_argument('--timeout', type=int, default=600, help='seconds per ROM')
    ap.add_argument('--out', default=None, help='check: also write the file as this run makes it here')
    args = ap.parse_args()
    if not os.access(RS, os.X_OK):
        print(f'not built: {RS} (cargo build --release -p dingbat-cli)')
        return 2
    newer = stale()
    if newer:
        print(f'{RS} is older than {newer}: run rust/tools/ci.sh cli first')
        return 2
    roms = rom_sets(set(args.sets.split(',')))
    print(f'{len(roms)} ROMs, {FRAMES} frames, every {EVERY}, {args.jobs} at once', flush=True)
    t0 = time.time()
    got, errors = {}, []
    with concurrent.futures.ThreadPoolExecutor(args.jobs) as pool:
        # the DS ROMs first: the slowest
        order = sorted(roms, key=lambda e: e[0] != 'nds')
        for key, sha, toks, err in pool.map(lambda e: trace(e, args.timeout), order):
            if toks is None:
                errors.append(f'{key}: {err}')
            else:
                got[key] = (sha, toks)
    refs = read_refs()
    changed, other_rom, new = [], [], []
    for key, (sha, toks) in sorted(got.items()):
        if key not in refs:
            new.append(key)
        elif refs[key][0] != sha:
            other_rom.append(key)
        else:
            what = first_change(refs[key][1], toks)
            if what:
                changed.append(f'{key}: {what}')
    gone = sorted(k for k in refs if k.split(' ', 1)[0] in args.sets.split(',') and k not in got
                  and not any(e.startswith(k + ':') for e in errors))
    for e in errors:
        annotate('error', f'dingbat-rs failed on {e}')
    for c in changed:
        print(f'DIFF {c}')
    if args.cmd == 'update':
        rows = {k: v for k, v in refs.items() if k not in gone}
        rows.update(got)
        write_refs(rows)
        print(f'wrote {os.path.relpath(REFS, ROOT)}: {len(rows)} ROMs; {len(changed)} changed, {len(new)} new, '
              f'{len(other_rom)} other bytes, {len(gone)} gone')
        for k in new:
            print(f'new  {k}')
        for k in other_rom:
            print(f'ROM  {k}: other bytes')
        for k in gone:
            print(f'gone {k}')
        return 1 if errors else 0
    if args.out:
        write_refs(dict(got), args.out)
    for k in other_rom:
        annotate('warning', f'{k}: not the ROM the reference was made from (SHA-1 {got[k][0]}, '
                            f'reference {refs[k][0]}): not compared')
    if new:
        annotate('warning', f'{len(new)} ROM(s) without a reference, not compared (refs.py update): '
                            + ', '.join(new[:8]) + (' ...' if len(new) > 8 else ''))
    for c in changed:
        annotate('error', f'differs from tests/trace_refs.txt: {c}')
    summary = (f'{len(got) - len(changed) - len(new) - len(other_rom)}/{len(got)} as referenced; {len(changed)} differ, '
               f'{len(other_rom)} other bytes, {len(new)} without a reference, {len(errors)} errors, '
               f'{time.time() - t0:.0f}s')
    print(summary)
    if os.environ.get('GITHUB_STEP_SUMMARY'):
        with open(os.environ['GITHUB_STEP_SUMMARY'], 'a') as f:
            f.write(f'### Reference traces, {FRAMES} frames\n\n{summary}\n\n')
            for c in changed:
                f.write(f'- `{c}`\n')
    return 1 if changed or errors else 0


if __name__ == '__main__':
    sys.exit(main())
