#!/usr/bin/env python3
"""Which of rust.yml's jobs a push needs, and a hint for each Nim file it
changes without its Rust twin.

  rust/tools/ci_changes.py <base> <head>      CI: the push's or PR's range
  rust/tools/ci_changes.py origin/main HEAD   a desk, before pushing

Prints tests=true|false and parity=true|false, also to $GITHUB_OUTPUT. A
missing or unknown base (workflow_dispatch, a new branch, a force push) runs
both and hints nothing.

The hints are warnings, never failures: parity is the gate for the cores,
and a comment-only Nim edit rightly leaves the Rust alone. They reach what
parity cannot: paths no parity ROM runs within its frames, the frontends,
the tests. Needs commits and trees only (a blob:none clone will do).
"""
import os, re, subprocess, sys

CORES = ('gb', 'gba', 'nds', 'common')
# What each job reads. rust/'s Markdown and progress page are read by neither.
PARITY = tuple(f'src/dingbat/{c}/' for c in CORES) + (
    'src/dingbat/vendor/', 'nim.cfg', 'tools/rsparity/', 'tests/roms/', 'tests/nds/',
    'rust/Cargo.toml', 'rust/Cargo.lock', 'rust/crates/dingbat-core/', 'rust/crates/dingbat-cli/',
    'rust/tools/', '.github/workflows/rust.yml')
TESTS = ('rust/', 'tests/', 'web/signaling/', 'src/dingbat/frontend/', 'tools/gba_hle_bios.sh',
         'tools/nds_hle_bios.sh', 'tools/hle_bios_lib.sh',
         '.github/workflows/rust.yml', '.github/scripts/build-webrtc.sh')
FIXED_TWINS = {
    'src/dingbat.nim': ['rust/crates/dingbat-desktop/src/main.rs'],
    'src/dingbat_ios.nim': ['rust/crates/dingbat-ios/src/'],
    'src/dingbat_wasm.nim': ['rust/crates/dingbat-em/src/'],
    'src/dingbat_nds_wasm.nim': ['rust/crates/dingbat-em-nds/src/'],
    'web/signaling/server.nim': ['rust/crates/dingbat-signaling/src/'],
}


def git(*args):
    return subprocess.run(['git', *args], capture_output=True, text=True)


def twins(path):
    """Where a Nim file's Rust port may live (rust/PORTING.md, Layout);
    a trailing / is a directory. None: not a ported kind of file."""
    stem, ext = os.path.splitext(path)
    if ext != '.nim':
        return None
    parts = path.split('/')
    if path in FIXED_TWINS:
        return FIXED_TWINS[path]
    if parts[:2] == ['src', 'dingbat'] and len(parts) > 3 and parts[2] in CORES:
        rel = stem[len('src/dingbat/'):]
        return [f'rust/crates/dingbat-core/src/{rel}.rs', f'rust/crates/dingbat-core/src/{rel}/mod.rs']
    if parts[:3] == ['src', 'dingbat', 'frontend']:
        return [f'rust/crates/dingbat-desktop/src/{stem[len("src/dingbat/frontend/"):]}.rs']
    name = os.path.basename(stem)
    if len(parts) == 2 and parts[0] == 'tests':
        return [f'rust/crates/dingbat-tests/src/bin/{name}.rs', f'rust/crates/dingbat-tests/src/bin/{name}/',
                f'rust/crates/dingbat-tests/src/support/{name}.rs', f'rust/crates/dingbat-desktop/src/bin/{name}.rs']
    if len(parts) == 2 and parts[0] == 'tools':
        return [f'rust/crates/dingbat-tools/src/bin/{name}.rs']
    return None


def hit(path, twin):
    return path.startswith(twin) if twin.endswith('/') else path == twin


def drift_hints(changes, head):
    tree = git('ls-tree', '-r', '--name-only', head, 'rust/crates').stdout.splitlines()
    changed = [p for _, p in changes]
    hints = []
    for status, path in changes:
        cands = twins(path)
        if not cands:
            continue
        present = [t for t in cands if any(hit(f, t) for f in tree)]
        if any(hit(p, t) for p in changed for t in cands):
            continue
        if status == 'D':
            if present:
                hints.append((path, f'deleted; its Rust twin {present[0]} is still there'))
        elif present:
            hints.append((path, f'changed; its Rust twin {present[0]} did not'))
        elif status == 'A':
            hints.append((path, f'new, with no Rust twin (expected at {cands[0]})'))
    return hints


def test_yml_matters(base, head):
    """test.yml feeds the tests job only through its ROM cache key and the
    test binaries it runs (ci.sh mirrors both)."""
    diff = git('diff', '-U0', base, head, '--', '.github/workflows/test.yml').stdout
    return any(l[:1] in ('+', '-') and not l.startswith(('+++', '---')) and
               ('test-roms-' in l or './dingbat_' in l or 'build-tests.sh' in l)
               for l in diff.splitlines())


def main():
    base = sys.argv[1] if len(sys.argv) > 1 else ''
    head = sys.argv[2] if len(sys.argv) > 2 else 'HEAD'
    out = {'tests': True, 'parity': True}
    hints = []
    if not base or re.fullmatch('0+', base) or git('cat-file', '-e', base + '^{commit}').returncode:
        print(f'no usable base ({base or "none"}): every job runs')
    else:
        r = git('diff', '--no-renames', '--name-status', base, head)
        if r.returncode:
            print(r.stderr.strip() + '\nevery job runs')
        else:
            changes = [tuple(l.split('\t', 1)) for l in r.stdout.splitlines() if '\t' in l]
            paths = [p for _, p in changes]
            mine = [p for p in paths if not (p.startswith('rust/') and (p.endswith('.md') or p.startswith('rust/progress/')))]
            out['parity'] = any(p.startswith(PARITY) for p in mine)
            out['tests'] = any(p.startswith(TESTS) for p in mine) or (
                '.github/workflows/test.yml' in paths and test_yml_matters(base, head))
            print(f'{len(paths)} files changed in {base}..{head}')
            hints = drift_hints(changes, head)
    gha = bool(os.environ.get('GITHUB_ACTIONS'))
    for path, msg in hints:
        print(f'::warning file={path}::{path} {msg} (a hint: rust.yml\'s parity job is the check)'
              if gha else f'hint: {path} {msg}')
    if hints and os.environ.get('GITHUB_STEP_SUMMARY'):
        with open(os.environ['GITHUB_STEP_SUMMARY'], 'a') as f:
            f.write('### Nim changed, Rust twin did not\n\n' +
                    ''.join(f'- `{p}` {m}\n' for p, m in hints) + '\n')
    for k, v in out.items():
        print(f'{k}={str(v).lower()}')
    if os.environ.get('GITHUB_OUTPUT'):
        with open(os.environ['GITHUB_OUTPUT'], 'a') as f:
            f.write(''.join(f'{k}={str(v).lower()}\n' for k, v in out.items()))
    return 0


if __name__ == '__main__':
    sys.exit(main())
