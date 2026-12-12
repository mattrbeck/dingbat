#!/usr/bin/env python3
"""Lockstep parity for CI: tools/rsparity/lockstep.py (the Nim and Rust
cores frame by frame, framebuffer and save-state hashes) over three ROM
sets, several lockstep processes at once.

  rust/tools/parity.py [--frames=N] [--jobs=N] [--sets=repo,cache,nds] [--nds-all]

  repo   tests/roms: every .gb, .gbc and .gba in the repository
  cache  $DINGBAT_ROM_CACHE (test.yml's downloads): its GBA ROMs and its GB
         suites less DocBoy, gambatte, gbmicrotest and wilbertpol's mooneye
         fork (~14,000 ROMs between them; the ROM suite runs those)
  nds    $DINGBAT_NDS_ROMS (default ~/.cache/dingbat-nds/roms): the nine
         ROMs test.yml's nds-roms job builds; --nds-all: every .nds there

Needs <core>trace_nim at the repository root and rust/target/release/
dingbat-rs (rust/tools/ci.sh tracers). Fails on a ROM whose frames differ
or that the Rust tracer fails on; one the Nim tracer fails on is skipped by
lockstep.py and reported as a warning.
"""
import argparse, concurrent.futures, os, subprocess, sys, time

ROOT = os.path.dirname(os.path.dirname(os.path.dirname(os.path.abspath(__file__))))
LOCKSTEP = os.path.join(ROOT, 'tools', 'rsparity', 'lockstep.py')
RS = os.path.join(ROOT, 'rust', 'target', 'release', 'dingbat-rs')
CORE_OF = {'.gb': 'gb', '.gbc': 'gb', '.gba': 'gba', '.nds': 'nds'}
CACHE_SKIP = ('/docboy-', '/gambatte/', '/gbmicrotest/', '/mooneye-test-suite-wilbertpol/', '/singlestep/')
NDS_CI = ('fb_both', 'snd_tone', 'cheat_probe', 'save_write', 'fw_power',
          'built/touch_test', 'built/simple', 'built/Double_Buffer', 'built/Simple_Tri')
# ROMs per lockstep.py run: a DS ROM costs ~5x a GBA one, a GBA one ~3x a GB one.
CHUNK = {'nds': 1, 'gba': 4, 'gb': 12}


def annotate(kind, msg):
    print(f'::{kind}::{msg}' if os.environ.get('GITHUB_ACTIONS') else f'{kind}: {msg}')


def walk(top, skip=()):
    out = []
    for d, dirs, files in os.walk(top):
        dirs.sort()
        for f in sorted(files):
            p = os.path.join(d, f)
            rel = '/' + os.path.relpath(p, top)
            if os.path.splitext(f)[1].lower() in CORE_OF and not any(s in rel for s in skip):
                out.append(p)
    return out


def rom_sets(sets, nds_all):
    roms = []
    if 'repo' in sets:
        roms += walk(os.path.join(ROOT, 'tests', 'roms'))
    if 'cache' in sets:
        cache = os.environ.get('DINGBAT_ROM_CACHE', '')
        if cache and os.path.isdir(cache):
            roms += walk(cache, CACHE_SKIP)
        else:
            annotate('warning', f'no ROM cache at {cache or "$DINGBAT_ROM_CACHE (unset)"}: the cache set is skipped')
    if 'nds' in sets:
        d = os.environ.get('DINGBAT_NDS_ROMS') or os.path.expanduser('~/.cache/dingbat-nds/roms')
        if nds_all:
            roms += [p for p in walk(d) if p.endswith('.nds')]
        else:
            missing = [n for n in NDS_CI if not os.path.isfile(os.path.join(d, n + '.nds'))]
            if missing:
                annotate('warning', f'DS ROMs missing from {d}: {", ".join(missing)}')
            roms += [os.path.join(d, n + '.nds') for n in NDS_CI if n not in missing]
    return roms


def run_chunk(core, roms, frames, timeout):
    cmd = [sys.executable, LOCKSTEP, f'--core={core}', f'--frames={frames}'] + roms
    t = time.time()
    try:
        p = subprocess.run(cmd, capture_output=True, text=True, timeout=timeout)
        return core, roms, p.returncode, p.stdout, p.stderr, time.time() - t
    except subprocess.TimeoutExpired as e:
        dec = lambda s: s.decode(errors='replace') if isinstance(s, bytes) else (s or '')
        return core, roms, 'timeout', dec(e.stdout), dec(e.stderr), time.time() - t


def main():
    ap = argparse.ArgumentParser(description=__doc__.split('\n')[0])
    ap.add_argument('--frames', type=int, default=300)
    ap.add_argument('--jobs', type=int, default=(os.cpu_count() or 2) if os.environ.get('CI') else 2,
                    help='lockstep.py runs at once (CI: the core count; else 2)')
    ap.add_argument('--sets', default='repo,cache,nds')
    ap.add_argument('--nds-all', action='store_true', help='every .nds under $DINGBAT_NDS_ROMS')
    ap.add_argument('--timeout', type=int, default=900, help='seconds per lockstep.py run')
    args = ap.parse_args()
    sets = set(args.sets.split(','))

    roms = rom_sets(sets, args.nds_all)
    by_core = {}
    for r in roms:
        by_core.setdefault(CORE_OF[os.path.splitext(r)[1].lower()], []).append(r)
    need = [os.path.join(ROOT, c + 'trace_nim') for c in by_core] + [RS]
    absent = [p for p in need if not os.access(p, os.X_OK)]
    if absent:
        print('not built: ' + ', '.join(absent) + ' (rust/tools/ci.sh tracers)')
        return 2
    # The slow cores first, so the pool does not end on one long DS run.
    chunks = [(c, rs[i:i + CHUNK[c]]) for c in ('nds', 'gba', 'gb') if c in by_core
              for rs in [by_core[c]] for i in range(0, len(rs), CHUNK[c])]
    print(f'{len(roms)} ROMs ({", ".join(f"{c} {len(v)}" for c, v in sorted(by_core.items()))}), '
          f'{args.frames} frames, {args.jobs} at once', flush=True)

    t0 = time.time()
    ok = {c: 0 for c in by_core}
    diffs, skips, errors = [], [], []
    with concurrent.futures.ThreadPoolExecutor(args.jobs) as pool:
        futs = [pool.submit(run_chunk, c, rs, args.frames, args.timeout) for c, rs in chunks]
        for fut in concurrent.futures.as_completed(futs):
            core, rs, rc, out, err, secs = fut.result()
            block = None
            seen_diff = False
            for line in out.splitlines():
                if line.startswith('ok '):
                    ok[core] += 1
                elif line.startswith('DIFF '):
                    block = [f'[{core}] {line}']
                    diffs.append(block)
                    seen_diff = True
                elif line.startswith('     ') and block is not None:
                    block.append(line)
                elif line.startswith('SKIP '):
                    skips.append(f'[{core}] {line}')
                    block = None
            if rc == 'timeout' or (rc != 0 and not seen_diff):
                errors.append(f'[{core}] lockstep.py {"timed out" if rc == "timeout" else f"exited {rc}"} '
                              f'on {", ".join(os.path.basename(r) for r in rs)}\n{err.strip()[-1500:]}')

    for b in diffs:
        print('\n'.join(b))
        annotate('error', 'Nim and Rust differ: ' + b[0].split(' rc=')[0])
    for s in skips:
        annotate('warning', 'the Nim tracer failed, so not compared: ' + s)
    for e in errors:
        print(e)
        annotate('error', e.split('\n')[0])
    summary = '; '.join(f'{c} {ok[c]}/{len(by_core[c])} identical' for c in sorted(by_core))
    print(f'{summary}; {len(diffs)} differ, {len(skips)} skipped, {len(errors)} errors, '
          f'{time.time() - t0:.0f}s at {args.frames} frames')
    if os.environ.get('GITHUB_STEP_SUMMARY'):
        with open(os.environ['GITHUB_STEP_SUMMARY'], 'a') as f:
            f.write(f'### Nim/Rust lockstep, {args.frames} frames\n\n{summary}\n\n')
            for b in diffs:
                f.write('```\n' + '\n'.join(b) + '\n```\n')
            for s in skips:
                f.write(f'- skipped: `{s}`\n')
    return 1 if diffs or errors else 0


if __name__ == '__main__':
    sys.exit(main())
