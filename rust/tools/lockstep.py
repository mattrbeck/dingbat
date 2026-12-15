#!/usr/bin/env python3
"""Two builds of dingbat-rs in lockstep: the first frame whose picture or
state differs, then the first instruction (GB, GBA). For a ROM
rust/tools/refs.py reports changed, between the commit the reference was
made at and now.

  rust/tools/lockstep.py [--a=REV|PATH] [--b=REV|PATH] [--frames=N] [--core=gb|gba|nds] rom... [-- tracer flags]

A and B are each a commit (built once into rust/target/lockstep/<sha>, from
a temporary worktree) or a dingbat-rs binary; default A is HEAD, B the
working tree's rust/target/release/dingbat-rs. Tracer flags (--press=,
--dmg, ...) go to both. The core follows the ROM's extension.
"""
import argparse, os, shutil, subprocess, sys, tempfile

ROOT = os.path.dirname(os.path.dirname(os.path.dirname(os.path.abspath(__file__))))
CORE_OF = {'.gb': 'gb', '.gbc': 'gb', '.gba': 'gba', '.nds': 'nds'}


def git(*a, cwd=ROOT):
    return subprocess.run(['git', *a], cwd=cwd, check=True, capture_output=True, text=True).stdout.strip()


def binary(spec):
    """A dingbat-rs for a path or a revision (built on first use)."""
    if os.path.isfile(spec):
        return os.path.abspath(spec)
    sha = git('rev-parse', '--verify', f'{spec}^{{commit}}')
    out = os.path.join(ROOT, 'rust', 'target', 'lockstep', sha)
    exe = os.path.join(out, 'dingbat-rs')
    if os.access(exe, os.X_OK):
        return exe
    wt = tempfile.mkdtemp(prefix='lockstep-')
    try:
        git('worktree', 'add', '--detach', wt, sha)
        print(f'building dingbat-rs at {sha[:12]}', file=sys.stderr, flush=True)
        # one target dir for every commit: the crates that did not change are reused
        subprocess.run(['cargo', 'build', '--release', '--locked', '-p', 'dingbat-cli', '--target-dir',
                        os.path.join(ROOT, 'rust', 'target', 'lockstep', 'build')], cwd=os.path.join(wt, 'rust'),
                       check=True, env=dict(os.environ, CARGO_PROFILE_RELEASE_LTO='off'))
        os.makedirs(out, exist_ok=True)
        shutil.copy2(os.path.join(ROOT, 'rust', 'target', 'lockstep', 'build', 'release', 'dingbat-rs'), exe)
    finally:
        git('worktree', 'remove', '--force', wt)
    return exe


def run(exe, core, rom, frames, flags):
    with tempfile.TemporaryDirectory() as tmp:
        local = os.path.join(tmp, 'rom' + os.path.splitext(rom)[1])
        shutil.copyfile(rom, local)
        p = subprocess.run([exe, core + 'trace', local, str(frames), *flags], cwd=tmp, capture_output=True,
                           text=True, env=dict(os.environ, TZ='UTC'))
    return p.stdout.splitlines(), p.returncode, p.stderr


def first_diff(a, b):
    for i in range(max(len(a), len(b))):
        x = a[i] if i < len(a) else '<none>'
        y = b[i] if i < len(b) else '<none>'
        if x != y:
            return i, x, y
    return None


def main():
    argv = sys.argv[1:]
    extra = argv[argv.index('--') + 1:] if '--' in argv else []
    argv = argv[:argv.index('--')] if '--' in argv else argv
    ap = argparse.ArgumentParser(description=__doc__.split('\n\n')[0])
    ap.add_argument('--a', default='HEAD')
    ap.add_argument('--b', default=os.path.join(ROOT, 'rust', 'target', 'release', 'dingbat-rs'))
    ap.add_argument('--frames', type=int, default=300)
    ap.add_argument('--core', default=None)
    ap.add_argument('roms', nargs='+')
    args = ap.parse_args(argv)
    a, b = binary(args.a), binary(args.b)
    bad = 0
    for rom in args.roms:
        core = args.core or CORE_OF[os.path.splitext(rom)[1].lower()]
        la, ra, ea = run(a, core, rom, args.frames, extra)
        lb, rb, eb = run(b, core, rom, args.frames, extra)
        d = first_diff(la, lb)
        name = os.path.basename(rom)
        if not d and ra == rb == 0:
            print(f'ok   {name} ({len(la)} frames)')
            continue
        bad += 1
        print(f'DIFF {name} (exit {ra} / {rb})')
        if not d:
            print('     ' + (ea or eb).strip()[-600:])
            continue
        i, x, y = d
        print(f'     a: {x}\n     b: {y}')
        frame = x.split()[1] if x.startswith('F ') else y.split()[1] if y.startswith('F ') else None
        if core in ('gb', 'gba') and frame is not None:
            ia, _, _ = run(a, core, rom, int(frame) + 1, extra + [f'--insn={frame}'])
            ib, _, _ = run(b, core, rom, int(frame) + 1, extra + [f'--insn={frame}'])
            ia = [l for l in ia if l.startswith('I ')]
            ib = [l for l in ib if l.startswith('I ')]
            di = first_diff(ia, ib)
            if di:
                j, x, y = di
                print(f'     instruction {j} of frame {frame}:\n       a: {x}\n       b: {y}')
                if j:
                    print(f'       before it: {ia[j - 1]}')
            else:
                print(f'     the {len(ia)} instructions of frame {frame} agree: the difference is in what they touch')
    print(f'{len(args.roms) - bad}/{len(args.roms)} identical')
    return 1 if bad else 0


if __name__ == '__main__':
    sys.exit(main())
