#!/usr/bin/env python3
"""drive_batch.py: drive.py over a list of games, each route vetted, the good ones adopted.

    OPENROUTER_API_KEY=... drive_batch.py run LIST.tsv --floor 10 [--jobs 3]
    drive_batch.py adopt LIST.tsv

LIST.tsv has one game a line, most wanted first: ROM file (a path, or a name
in the library), short name, title, then optionally a hint on where the game
saves, --max-steps and --play-budget. `run` drives a game, plays the route it
wrote through `playtest.py run`, and appends to out/batch/<LIST>/results.tsv;
a game with a row there is skipped, so a stopped run resumes. Nothing starts
once the OpenRouter balance is under --floor. `adopt` copies each route that
passed into scripts/ with a line on how the emulators' saves and screens
compare.

Don't rebase or edit the checkout during a run: a driver older than its
sources is refused, and `run` stops at the first such error.
"""
import argparse
import concurrent.futures
import glob
import json
import os
import re
import subprocess
import sys
import threading
import urllib.request

HERE = os.path.dirname(os.path.abspath(__file__))
sys.path.insert(0, HERE)
import library  # noqa: E402

OUT = os.path.join(HERE, 'out')
SCRIPTS = os.path.join(HERE, 'scripts')
MARK = '# Route found by drive.py'


def read_list(path):
    games = []
    for line in open(path):
        if line.strip() and not line.startswith('#'):
            f = line.rstrip('\n').split('\t') + [''] * 6
            games.append({'file': f[0], 'name': f[1], 'title': f[2], 'hint': f[3],
                          'steps': f[4] or '400', 'budget': f[5] or '200'})
    return games


def find_rom(name):
    for path in [name] + [os.path.join(d, name) for d in library.DEFAULT_DIRS]:
        if os.path.exists(path):
            return path
    return None


def balance():
    req = urllib.request.Request('https://openrouter.ai/api/v1/credits',
                                 headers={'Authorization': 'Bearer ' + os.environ['OPENROUTER_API_KEY']})
    d = json.load(urllib.request.urlopen(req, timeout=30))['data']
    return d['total_credits'] - d['total_usage']


def outcome(report):
    """PASS, FAIL, BLANK (dingbat's battery file holds nothing: the route
    saved nothing) or ERROR (dingbat's driver never ran) of a results.json."""
    if any('DriverError' in str(r.get('error')) for n, r in report['new'].items() if n.startswith('dingbat')):
        return 'ERROR'
    if report['saves'].get('dingbat', {}).get('blank', True):
        return 'BLANK'
    return 'PASS' if report['verdicts']['dingbat']['pass'] else 'FAIL'


def note(report):
    """One line on how the emulators compare on a route."""
    def same(a, b):
        p = report['save_pairs'].get(f'{a}~{b}', {})
        return bool(p.get('identical') or p.get('chip_body_identical'))
    dm, dn, mn = same('dingbat', 'mgba'), same('dingbat', 'nba'), same('mgba', 'nba')
    if dm and dn:
        saves = 'the same in every emulator'
    elif dn:
        saves = "dingbat's matches the second reference, not mgba"
    elif dm:
        saves = "dingbat's matches mgba, not the second reference"
    elif mn:
        saves = "dingbat's differs from both references, which match"
    else:
        saves = 'no two match, not diagnostic'
    screens = []
    for cp, r in report['new_checkpoints'].items():
        v = [r['pairs'].get(k, {}).get('verdict', '?') for k in ('dingbat~mgba', 'dingbat~nba', 'mgba~nba')]
        if v != ['IDENTICAL'] * 3:
            screens.append(f'{cp} {v[0]} to mgba, {v[1]} to the second reference ({v[2]} between them)')
    return f'# Saves: {saves}. Screens: {"; ".join(screens) or "every checkpoint IDENTICAL"}.'


def with_note(text, line):
    """The script `text` with `line` under its driver line, replacing a note
    written there before."""
    lines = text.split('\n')
    i = next(i for i, l in enumerate(lines) if l.startswith(MARK)) + 1
    if lines[i].startswith('# Saves: '):
        del lines[i]
    return '\n'.join(lines[:i] + [line] + lines[i:])


def one(game, out):
    """Drive and vet one game: its results.tsv fields."""
    rom = find_rom(game['file'])
    if rom is None:
        return ['no-rom', '', '']
    base = os.path.join(out, game['name'])
    cmd = [sys.executable, '-u', os.path.join(HERE, 'drive.py'), rom, '--name', game['name'], '--title', game['title'],
           '--max-steps', game['steps'], '--play-budget', game['budget']]
    if game['hint']:
        cmd += ['--hint', game['hint']]
    with open(base + '.drive.log', 'w') as f:
        subprocess.run(cmd, stdout=f, stderr=subprocess.STDOUT)
    log = open(base + '.drive.log').read()
    cost = sum(float(c) for c in re.findall(r'^\[(?:new|load)\] (?:saved|in play)=.*?\$([\d.]+)', log, re.M))
    written = re.search(r'^written: (.*)$', log, re.M)
    if 'DriverError' in log or not written:
        return ['ERROR', f'{cost:.4f}', '']
    if not re.search(r'^\[new\] saved=True', log, re.M):
        return ['no-save', f'{cost:.4f}', written[1]]
    if not re.search(r'^\[load\] in play=True', log, re.M):
        return ['no-reload', f'{cost:.4f}', written[1]]
    with open(base + '.run.log', 'w') as f:
        subprocess.run([sys.executable, os.path.join(HERE, 'playtest.py'), 'run', rom, '--script', written[1],
                        '--no-audio'], stdout=f, stderr=subprocess.STDOUT)
    ran = re.search(r'^   out: (.*)$', open(base + '.run.log').read(), re.M)
    path = os.path.join(ran[1], 'results.json') if ran else ''
    if not os.path.exists(path):
        return ['ERROR', f'{cost:.4f}', written[1]]
    return [outcome(json.load(open(path))), f'{cost:.4f}', written[1]]


def run(a, out, results):
    done = {l.split('\t')[0] for l in open(results)} if os.path.exists(results) else set()
    lock, stop, failed = threading.Lock(), threading.Event(), threading.Event()

    def work(game):
        if stop.is_set():
            return
        left = balance()
        if left < a.floor:
            stop.set()
            print(f'stopping: ${left:.2f} left, floor ${a.floor:.2f}', flush=True)
            return
        row = one(game, out)
        with lock:
            print(f'{game["name"]}: {row[0]} ${row[1] or 0} (${left:.2f} before it)', flush=True)
            if row[0] == 'ERROR':
                stop.set()
                failed.set()
                print(f'stopping: see {out}/{game["name"]}.*.log', flush=True)
            else:
                with open(results, 'a') as f:
                    f.write('\t'.join([game['name']] + row) + '\n')

    with concurrent.futures.ThreadPoolExecutor(a.jobs) as pool:
        list(pool.map(work, [g for g in read_list(a.list) if g['name'] not in done]))
    return 1 if failed.is_set() else 0


def adopt(results):
    for line in open(results):
        name, verdict, _, path = line.rstrip('\n').split('\t')
        sha1 = os.path.basename(path)[:-5]
        target = os.path.join(SCRIPTS, sha1 + '.play')
        if verdict != 'PASS' or os.path.exists(target):
            continue
        report = json.load(open(glob.glob(os.path.join(OUT, 'runs', f'*-{sha1[:8]}', 'latest', 'results.json'))[0]))
        line = note(report)
        with open(target, 'w') as f:
            f.write(with_note(open(path).read(), line))
        print(f'{name}: {line[2:]}')
    return 0


def main():
    ap = argparse.ArgumentParser(description=__doc__.split('\n\n')[0])
    ap.add_argument('command', choices=('run', 'adopt'))
    ap.add_argument('list')
    ap.add_argument('--floor', type=float, help='start no game with less than this many dollars left')
    ap.add_argument('--jobs', type=int, default=3)
    a = ap.parse_args()
    out = os.path.join(OUT, 'batch', os.path.splitext(os.path.basename(a.list))[0])
    os.makedirs(out, exist_ok=True)
    results = os.path.join(out, 'results.tsv')
    if a.command == 'adopt':
        return adopt(results)
    if a.floor is None:
        ap.error('run needs --floor')
    return run(a, out, results)


if __name__ == '__main__':
    sys.exit(main())
