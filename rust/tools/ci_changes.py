#!/usr/bin/env python3
"""Which of rust.yml's jobs a push needs.

  rust/tools/ci_changes.py <base> <head>      CI: the push's or PR's range
  rust/tools/ci_changes.py origin/main HEAD   a desk, before pushing

Prints tests=true|false and refs=true|false, also to $GITHUB_OUTPUT. A
missing or unknown base (workflow_dispatch, a new branch, a force push) runs
both. Needs commits and trees only (a blob:none clone will do).
"""
import os, re, subprocess, sys

# What each job reads. rust/'s Markdown is read by neither.
REFS = ('tests/roms/', 'tests/nds/', 'tests/trace_refs.txt',
        'rust/Cargo.toml', 'rust/Cargo.lock', 'rust/crates/dingbat-core/', 'rust/crates/dingbat-cli/',
        'rust/tools/', '.github/workflows/rust.yml')
TESTS = ('rust/', 'tests/', 'web/signaling/', 'tools/gba_hle_bios.sh',
         'tools/nds_hle_bios.sh', 'tools/hle_bios_lib.sh',
         '.github/workflows/rust.yml', '.github/scripts/build-webrtc.sh')


def git(*args):
    return subprocess.run(['git', *args], capture_output=True, text=True)


def main():
    base = sys.argv[1] if len(sys.argv) > 1 else ''
    head = sys.argv[2] if len(sys.argv) > 2 else 'HEAD'
    out = {'tests': True, 'refs': True}
    if not base or re.fullmatch('0+', base) or git('cat-file', '-e', base + '^{commit}').returncode:
        print(f'no usable base ({base or "none"}): every job runs')
    else:
        r = git('diff', '--no-renames', '--name-only', base, head)
        if r.returncode:
            print(r.stderr.strip() + '\nevery job runs')
        else:
            paths = r.stdout.splitlines()
            mine = [p for p in paths if not (p.startswith('rust/') and p.endswith('.md'))]
            out['refs'] = any(p.startswith(REFS) for p in mine)
            out['tests'] = any(p.startswith(TESTS) for p in mine)
            print(f'{len(paths)} files changed in {base}..{head}')
    for k, v in out.items():
        print(f'{k}={str(v).lower()}')
    if os.environ.get('GITHUB_OUTPUT'):
        with open(os.environ['GITHUB_OUTPUT'], 'a') as f:
            f.write(''.join(f'{k}={str(v).lower()}\n' for k, v in out.items()))
    return 0


if __name__ == '__main__':
    sys.exit(main())
