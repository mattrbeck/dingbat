#!/usr/bin/env python3
"""Score decision models (Gemini Decision, Jev, ...) as playtest drivers
against the routes the corpus already has.

Each frozen script is a record of which button a player pressed on which
screen. `data` replays a script's [new] in one emulator and keeps, at every
input, the screen just before it, the screen at the input before that, the
last few actions and the button pressed (a `tap` is one decision: mash that
button). A long `wait` also gives a WAIT sample from its middle; those are
weaker labels (an author waited where a press may have skipped) and are
scored apart.

`eval` asks each model one `choice` question per sample: which button now?
and reports how often it picks the script's button, with A and START
counted as one (both confirm on most title screens and menus), and what it
cost.

  decide.py data [FILTER...] [--emu dingbat-bios] [--per-game 60]
  decide.py eval --model openrouter:typesafe/jev-1.14 --model gemini:gemini-decision-2 [--limit N] [--dry-run]

Backends and keys (environment):
  openrouter:MODEL   OPENROUTER_API_KEY   POST openrouter.ai/api/v1/decisions
  gemini:MODEL       GEMINI_API_KEY       POST generativelanguage.googleapis.com/v1beta/decisions
  typesafe:MODEL     TYPESAFE_API_KEY     POST api.typesafe.ai/v1/systemone

Answers are cached by request (out/decide/cache): a rerun pays only for what
it has not asked. --dry-run builds every request, writes one per backend to
out/decide/dry/ and sends nothing.
"""
import argparse
import base64
import concurrent.futures as cf
import hashlib
import json
import os
import random
import statistics
import sys
import time
import urllib.error
import urllib.request

HERE = os.path.dirname(os.path.abspath(__file__))
sys.path.insert(0, HERE)

import img  # noqa: E402
import script  # noqa: E402

OUT = os.environ.get('PLAYTEST_OUT', os.path.join(HERE, 'out'))
DATA = os.path.join(OUT, 'decide', 'data')
CACHE = os.path.join(OUT, 'decide', 'cache')
DEFAULT_RTC = 1136073600

ACTIONS = {
    'A': 'In menus and text: confirm, advance, choose the highlighted item. In play: the game\'s A action.',
    'B': 'In menus: cancel or go back. In play: the game\'s B action.',
    'START': 'Start the game, skip an intro, or open the pause menu.',
    'SELECT': 'The Select button (rarely needed).',
    'UP': 'Move up (cursor or character).',
    'DOWN': 'Move down (cursor or character).',
    'LEFT': 'Move left (cursor or character).',
    'RIGHT': 'Move right (cursor or character).',
    'L': 'Left shoulder button.',
    'R': 'Right shoulder button.',
    'WAIT': 'Press nothing: the game is fading, loading or playing something that no button skips.',
}
SAME = {'START': 'A'}     # lenient scoring: A and START both confirm
WAIT_MIN = 120            # waits at least this long give a WAIT sample
HISTORY = 3               # actions named in each request

# $ per million input tokens where the response gives no cost (output is free)
PRICES = {'gemini-decision-2': 0.10, 'gemini-decision-1': 0.10,
          'jev-1.16.0': 0.021, 'jev-preview': 0.021, 'jev-1.14.0': 0.042, 'jev-latest': 0.042}


# ---------------------------------------------------------------- dataset
def goal_of(text):
    """The script's own summary of its route: the comment lines above [new]."""
    out = []
    for raw in text.splitlines():
        s = raw.strip()
        if s.startswith('['):
            break
        if s.startswith('#'):
            out.append(s.lstrip('#').strip())
    return ' '.join(out)


def label_of(step):
    if step['op'] in ('press', 'tap', 'hold') and step['keys']:
        return '+'.join(step['keys'])
    return None


def build(sha1, rom, emu_name, per_game, log=print):
    """Replays scripts/<sha1>.play [new] in one emulator; writes
    data/<sha1[:12]>/samples.jsonl and the screens beside it."""
    import emu as emulib
    import runner
    import screen
    path = os.path.join(HERE, 'scripts', sha1 + '.play')
    text = open(path).read()
    play = script.parse(text)
    d = os.path.join(DATA, sha1[:12])
    os.makedirs(d, exist_ok=True)
    reader = screen.ScreenReader()
    e = emulib.Emulator(emu_name, rom, os.path.join(OUT, 'decide', 'env', sha1[:12]), rtc_epoch=DEFAULT_RTC)
    ex = runner.Executor(e, os.path.join(d, 'tmp'), reader)
    samples, actions, prev = [], [], None
    goal = goal_of(text)

    def grab(tag):
        ppm = os.path.join(d, 'tmp', 'grab.ppm')
        e.shot(ppm)
        png = os.path.join(d, f'f{e.frame:06}-{tag}.png')
        img.write_png(png, img.upscale(img.read_ppm(ppm), 2))
        return os.path.relpath(png, DATA)

    def sample(label, kind):
        nonlocal prev
        shot = grab(kind)
        samples.append({'game': play['meta'].get('title', sha1), 'sha1': sha1, 'goal': goal, 'frame': e.frame,
                        'label': label, 'kind': kind, 'image': shot, 'prev_image': prev,
                        'history': actions[-HISTORY:]})
        prev = shot

    try:
        for step in play['new']:
            if step['op'] == 'wait' and step['frames'] >= WAIT_MIN:
                e.run(step['frames'] // 2)
                sample('WAIT', 'wait')
                e.run(step['frames'] - step['frames'] // 2)
                actions.append(f'waited {step["frames"]} frames')
                continue
            label = label_of(step)
            if label:
                sample(label, 'input')
                actions.append(f'pressed {label}' + (f' x{step["times"]}' if step['op'] == 'tap' else ''))
            ex.do(step)
    finally:
        e.kill()
        reader.close()
    # spread a long route's samples over all of it
    if len(samples) > per_game:
        keep = sorted(random.Random(sha1).sample(range(len(samples)), per_game))
        samples = [samples[i] for i in keep]
    with open(os.path.join(d, 'samples.jsonl'), 'w') as f:
        for s in samples:
            f.write(json.dumps(s) + '\n')
    log(f'{play["meta"].get("title", sha1)}: {len(samples)} samples')
    return samples


def load_samples(only=()):
    out = []
    if not os.path.isdir(DATA):
        return out
    for g in sorted(os.listdir(DATA)):
        p = os.path.join(DATA, g, 'samples.jsonl')
        if os.path.exists(p):
            rows = [json.loads(l) for l in open(p)]
            if not only or any(o.lower() in (rows[0]['game'] if rows else '').lower() or g.startswith(o)
                               for o in only):
                out += rows
    return out


# ---------------------------------------------------------------- requests
def controls_of(game):
    """The game's buttons in play (controls.json), or {}."""
    global _CONTROLS
    if _CONTROLS is None:
        p = os.path.join(HERE, 'controls.json')
        _CONTROLS = json.load(open(p)) if os.path.exists(p) else {}
    return _CONTROLS.get(game, {})


_CONTROLS = None


def question(s, controls=True):
    hist = '; '.join(s['history']) or 'nothing yet'
    ctl = controls_of(s['game']) if controls else {}
    instructions = (
        f'You are playing {s["game"]} on a Game Boy Advance. Route: {s["goal"] or "start a new game and save"}. '
        'Get there in as few frames as possible: skip intros and cutscenes, advance text, and take the '
        'quickest menu path. '
        + (f'In play: {"; ".join(f"{k} = {v}" for k, v in ctl.items())}. ' if ctl else '')
        + f'Recent actions: {hist}. '
        + (f'{s["note"]} ' if s.get('note') else '')
        + ('The first picture is the screen at the previous decision, the second is the screen now. '
           if s.get('prev_image') else 'The picture is the screen now. ')
        + 'Which button should be pressed now?')
    criteria = dict(ACTIONS)
    for k, v in ctl.items():
        if k in criteria:
            criteria[k] = (criteria[k].split(' In play:')[0] + f' In play: {v}.') if k in ('A', 'B') else \
                f'{criteria[k].rstrip(".")}. In this game: {v}.'
    return {'type': 'choice', 'instructions': instructions, 'criteria': criteria}


def b64(rel):
    return base64.b64encode(open(os.path.join(DATA, rel), 'rb').read()).decode()


def body(backend, model, s, extra=None, controls=True):
    """The request for sample `s`: the button question, plus `extra`
    questions ({name: question}) on the same pictures."""
    q = {'button': question(s, controls), **(extra or {})}
    pics = [p for p in (s.get('prev_image'), s['image']) if p]
    if backend == 'gemini':
        inp = []
        for i, p in enumerate(pics):
            inp.append({'type': 'text', 'text': ('Previous screen:\n' if i < len(pics) - 1 else 'Screen now:\n')})
            inp.append({'type': 'image', 'data': b64(p), 'mime_type': 'image/png', 'resolution': 'low'})
        return {'model': model, 'input': inp, 'questions': q}
    if backend == 'openrouter':
        state = []
        for i, p in enumerate(pics):
            state.append('Previous screen:' if i < len(pics) - 1 else 'Screen now:')
            state.append({'type': 'image_url', 'image_url': {'url': 'data:image/png;base64,' + b64(p)}})
        return {'model': model, 'state': state, 'questions': q}
    if backend == 'typesafe':
        assets, state = {}, {}
        for i, p in enumerate(pics):
            ref = hashlib.sha1(p.encode()).hexdigest()
            assets[ref] = {'type': 'image', 'format': 'png', 'data_base64': b64(p)}
            state['previous_screen' if i < len(pics) - 1 else 'screen_now'] = ref
        return {'model': model, 'state': state, 'assets': assets, 'questions': q}
    raise SystemExit(f'unknown backend {backend!r}')


ENDPOINTS = {
    'openrouter': ('https://openrouter.ai/api/v1/decisions', 'OPENROUTER_API_KEY',
                   lambda k: {'Authorization': f'Bearer {k}'}),
    'gemini': ('https://generativelanguage.googleapis.com/v1beta/decisions', 'GEMINI_API_KEY',
               lambda k: {'x-goog-api-key': k}),
    'typesafe': ('https://api.typesafe.ai/v1/systemone', 'TYPESAFE_API_KEY',
                 lambda k: {'Authorization': f'Bearer {k}', 'TypeSafe-Danger-Zone-Images': 'true'}),
}


def send(backend, payload, tries=5):
    url, env, headers = ENDPOINTS[backend]
    key = os.environ.get(env)
    if not key:
        raise SystemExit(f'{backend}: set {env} (or use --dry-run)')
    data = json.dumps(payload).encode()
    for attempt in range(tries):
        req = urllib.request.Request(url, data=data, method='POST',
                                     headers={'Content-Type': 'application/json', **headers(key)})
        t0 = time.time()
        try:
            with urllib.request.urlopen(req, timeout=60) as r:
                out = json.loads(r.read())
            out['_ms'] = round((time.time() - t0) * 1000)
            return out
        except urllib.error.HTTPError as e:
            msg = e.read().decode(errors='replace')[:400]
            if e.code in (429, 500, 502, 503, 504) and attempt + 1 < tries:
                time.sleep(2 ** attempt)
                continue
            return {'_error': f'HTTP {e.code}: {msg}'}
        except (urllib.error.URLError, TimeoutError) as e:
            if attempt + 1 < tries:
                time.sleep(2 ** attempt)
                continue
            return {'_error': str(e)}


def ask(backend, model, s, extra=None, controls=True):
    payload = body(backend, model, s, extra, controls)
    h = hashlib.sha1(json.dumps([backend, payload], sort_keys=True).encode()).hexdigest()
    p = os.path.join(CACHE, h[:2], h + '.json')
    if os.path.exists(p):
        return json.load(open(p))
    out = send(backend, payload)
    if '_error' not in out:
        os.makedirs(os.path.dirname(p), exist_ok=True)
        json.dump(out, open(p, 'w'))
    return out


def tokens_and_cost(model, resp):
    u = resp.get('usage') or {}
    tok = u.get('input_tokens') or u.get('total_input_tokens') or 0
    if 'cost' in u:
        return tok, float(u['cost'])
    price = PRICES.get(model.split('/')[-1])
    return tok, (tok * price / 1e6 if price is not None else None)


# ---------------------------------------------------------------- scoring
def lenient(k):
    return SAME.get(k, k)


def score(samples, answers, model):
    rows = []
    for s, r in zip(samples, answers):
        a = (r.get('answers') or {}).get('button') or {}
        probs = a.get('probabilities') or {}
        ranked = sorted(probs, key=probs.get, reverse=True)
        tok, cost = tokens_and_cost(model, r)
        rows.append({'game': s['game'], 'kind': s['kind'], 'label': s['label'], 'choice': a.get('choice'),
                     'top2': ranked[:2], 'confidence': a.get('confidence'), 'ms': r.get('_ms'),
                     'tokens': tok, 'cost': cost, 'error': r.get('_error') or (a if a.get('type') == 'refusal' else None)})
    return rows


def summary(rows):
    def rate(sel, hit):
        sel = [r for r in rows if sel(r) and not r['error']]
        return (sum(1 for r in sel if hit(r)) / len(sel), len(sel)) if sel else (None, 0)
    inp = lambda r: r['kind'] == 'input' and '+' not in r['label']  # noqa: E731
    out = {
        'strict': rate(inp, lambda r: r['choice'] == r['label']),
        'lenient': rate(inp, lambda r: lenient(r['choice'] or '') == lenient(r['label'])),
        'top2': rate(inp, lambda r: lenient(r['label']) in {lenient(k) for k in r['top2']}),
        'wait': rate(lambda r: r['kind'] == 'wait', lambda r: r['choice'] == 'WAIT'),
        'errors': sum(1 for r in rows if r['error']),
    }
    ms = [r['ms'] for r in rows if r['ms']]
    out['ms_median'] = statistics.median(ms) if ms else None
    tok = [r['tokens'] for r in rows if r['tokens']]
    out['tokens_mean'] = round(statistics.mean(tok)) if tok else None
    costs = [r['cost'] for r in rows if r['cost'] is not None]
    out['cost_total'] = sum(costs) if costs else None
    out['cost_per_1k'] = (sum(costs) / len(costs) * 1000) if costs else None
    return out


def pct(v):
    return '—' if v[0] is None else f'{v[0] * 100:.0f}% ({v[1]})'


def report(results, path):
    lines = ['# Decision models as playtest drivers', '',
             'Agreement with the corpus scripts\' own button at each input. Lenient: A and START count as one. '
             'Top-2: the script\'s button is among the model\'s two likeliest. WAIT: the model chose to press '
             'nothing in the middle of a long scripted wait (a weak label).', '',
             '| model | strict | lenient | top-2 | WAIT | median ms | tokens/call | $ per 1k calls | errors |',
             '|---|---|---|---|---|---|---|---|---|']
    for name, (rows, s) in results.items():
        cost = '—' if s['cost_per_1k'] is None else f'{s["cost_per_1k"]:.4f}'
        lines.append(f'| {name} | {pct(s["strict"])} | {pct(s["lenient"])} | {pct(s["top2"])} | {pct(s["wait"])} '
                     f'| {s["ms_median"] or "—"} | {s["tokens_mean"] or "—"} | {cost} | {s["errors"]} |')
    lines += ['', '## Per game (lenient)', '', '| game | ' + ' | '.join(results) + ' |',
              '|---|' + '---|' * len(results)]
    games = sorted({r['game'] for rows, _ in results.values() for r in rows})
    for g in games:
        cells = []
        for rows, _ in results.values():
            sel = [r for r in rows if r['game'] == g and r['kind'] == 'input' and not r['error']
                   and '+' not in r['label']]
            hit = sum(1 for r in sel if lenient(r['choice'] or '') == lenient(r['label']))
            cells.append(f'{hit}/{len(sel)}' if sel else '—')
        lines.append(f'| {g} | ' + ' | '.join(cells) + ' |')
    open(path, 'w').write('\n'.join(lines) + '\n')


# ---------------------------------------------------------------- commands
def cmd_data(args):
    import library
    paths = sorted(p for p in os.listdir(os.path.join(HERE, 'scripts')) if p.endswith('.play'))
    lib = library.Library(os.path.join(OUT, 'rom-index.json'))
    for p in paths:
        sha1 = p[:-5]
        text = open(os.path.join(HERE, 'scripts', p)).read()
        title = script.parse(text)['meta'].get('title', '')
        if args.only and not any(o.lower() in title.lower() or sha1.startswith(o) for o in args.only):
            continue
        rom = lib.find(sha1, script.parse(text)['meta'].get('file'))
        if not rom:
            print(f'{title}: no ROM in the library, skipped')
            continue
        build(sha1, rom, args.emu, args.per_game)


def cmd_eval(args):
    samples = load_samples(args.only)
    if args.limit:
        samples = random.Random(0).sample(samples, min(args.limit, len(samples)))
    if not samples:
        raise SystemExit('no samples: run `decide.py data` first')
    results = {}
    for spec in args.model:
        backend, _, model = spec.partition(':')
        if args.dry_run:
            d = os.path.join(OUT, 'decide', 'dry')
            os.makedirs(d, exist_ok=True)
            b = body(backend, model, samples[0], controls=not args.no_controls)
            size = len(json.dumps(b))
            p = os.path.join(d, spec.replace('/', '_').replace(':', '_') + '.json')
            json.dump(b, open(p, 'w'), indent=1)
            print(f'{spec}: {len(samples)} requests, ~{size // 1024} KB each; first: {p}')
            continue
        with cf.ThreadPoolExecutor(args.jobs) as pool:
            answers = list(pool.map(lambda s: ask(backend, model, s, controls=not args.no_controls), samples))
        rows = score(samples, answers, model)
        results[spec] = (rows, summary(rows))
        s = results[spec][1]
        print(f'{spec}: strict {pct(s["strict"])}, lenient {pct(s["lenient"])}, top-2 {pct(s["top2"])}, '
              f'WAIT {pct(s["wait"])}, {s["errors"]} errors, median {s["ms_median"]} ms')
        errs = [r['error'] for r in rows if r['error']]
        if errs:
            print(f'   first error: {errs[0]}')
    if results:
        d = os.path.join(OUT, 'decide')
        report(results, os.path.join(d, 'report.md'))
        json.dump({k: {'summary': s, 'rows': r} for k, (r, s) in results.items()},
                  open(os.path.join(d, 'results.json'), 'w'), indent=1)
        print(f'report: {os.path.join(d, "report.md")}')


def main():
    ap = argparse.ArgumentParser(description=__doc__.split('\n\n')[0])
    sub = ap.add_subparsers(dest='cmd', required=True)
    p = sub.add_parser('data')
    p.add_argument('only', nargs='*', help='title substrings or sha1 prefixes (default: every script)')
    p.add_argument('--emu', default='dingbat-bios')
    p.add_argument('--per-game', type=int, default=60)
    p = sub.add_parser('eval')
    p.add_argument('only', nargs='*')
    p.add_argument('--model', action='append', required=True, help='backend:model, repeatable')
    p.add_argument('--limit', type=int, help='a random subset of this many samples')
    p.add_argument('--jobs', type=int, default=8)
    p.add_argument('--dry-run', action='store_true')
    p.add_argument('--no-controls', action='store_true', help='leave controls.json out of the prompt')
    args = ap.parse_args()
    {'data': cmd_data, 'eval': cmd_eval}[args.cmd](args)


if __name__ == '__main__':
    main()
