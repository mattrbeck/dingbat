"""shorten.py's script surgery and decide.py's requests and scoring (no
emulator, no network).

  python3 -m unittest discover tools/playtest/tests
"""
import json
import os
import sys
import tempfile
import unittest

import numpy as np

sys.path.insert(0, os.path.join(os.path.dirname(os.path.abspath(__file__)), '..'))

HERE = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
import decide  # noqa: E402
import script  # noqa: E402
import shorten  # noqa: E402

TEXT = """@title Game
# New game, save at once.

[new]
wait 900
press START
# until text 'PRESS START'  [reached a+620]
wait 624
wait 10
checkpoint title window=30
tap A times=40 every=20 hold=4
checkpoint saved window=0
wait 30

[load]
wait 100
checkpoint resumed window=30
"""


class Surgery(unittest.TestCase):
    def setUp(self):
        self.play = script.parse(TEXT)

    def test_adjacent_waits_merge_and_keep_their_lines(self):
        merged = shorten.merge_waits(self.play['new'])
        self.assertEqual([s['op'] for s in merged], ['wait', 'press', 'wait', 'checkpoint', 'tap', 'checkpoint', 'wait'])
        self.assertEqual(merged[2]['frames'], 634)
        self.assertEqual(len(merged[2]['lines']), 2)

    def test_segments_end_at_judged_checkpoints(self):
        segs = shorten.segments(shorten.merge_waits(self.play['new']))
        self.assertEqual([cp and cp['name'] for _, cp in segs], ['title', 'saved', None])
        self.assertEqual([s['op'] for s in segs[2][0]], ['wait'])

    def test_render_replaces_drops_and_inserts(self):
        m = shorten.merge_waits(self.play['new'])
        wait1, press, wait2, title, tap, saved, tail = m
        new = [dict(wait1, frames=120), press,
               dict(op='press', keys=['A'], hold=6, after=0, inserted=True), dict(wait2, frames=50), title,
               dict(tap, times=12, every=10), saved, tail]
        out = shorten.render(TEXT, self.play, {'new': new}, ['# shortened'])
        body = out.split('[new]')[1].split('[load]')[0]
        self.assertIn('wait 120\npress START\n', body)
        # the merged second wait's lines: the first holds the new step, the
        # comment stays, the second is gone
        self.assertIn("# until text 'PRESS START'  [reached a+620]\npress A\nwait 50\ncheckpoint title", body)
        self.assertNotIn('wait 10\n', body)
        self.assertIn('tap A times=12 every=10 hold=4', body)
        self.assertIn('# shortened\n\n[new]', out)
        # [load] untouched
        self.assertTrue(out.endswith('[load]\nwait 100\ncheckpoint resumed window=30\n'))
        self.assertEqual(script.parse(out)['new'][0], dict(script.parse_step('wait 120'), line=6))

    def test_a_step_cut_to_nothing_is_removed(self):
        m = shorten.merge_waits(self.play['new'])
        out = shorten.render(TEXT, self.play, {'new': m[1:]}, [])
        self.assertTrue(out.split('[new]\n')[1].startswith('press START'))

    def test_frames(self):
        self.assertEqual(shorten.frames_of(script.parse_step('tap A times=3 every=20')), 60)
        self.assertEqual(shorten.frames_of(script.parse_step('press A after=10')), 16)


def ppm(path, rgb):
    with open(path, 'wb') as f:
        f.write(b'P6\n240 160\n255\n' + rgb.tobytes())
    return path


class SameScreen(unittest.TestCase):
    """A menu cursor one entry off is a few pixels: MINOR, not the same
    screen (Emerald's START menu)."""

    def cp(self, d, name, rgb, selected, text='BAG | AA | SAVE | OPTION | EXIT'):
        return {'hash': name, 'hashes': [name], 'center': 0, 'ppm': ppm(os.path.join(d, name + '.ppm'), rgb),
                'text': text, 'selected': selected, 'compare': 'pixels'}

    def test_cursor_moved_is_not_the_same_screen(self):
        base = np.zeros((160, 240, 3), np.uint8)
        base[:, :, 2] = np.arange(240, dtype=np.uint8)[None, :] // 8 * 8   # a menu panel, not a blank screen
        moved = base.copy()
        moved[20:28, 160:166] = 248          # the cursor drawn one entry up
        with tempfile.TemporaryDirectory() as d:
            ref = self.cp(d, 'ref', base, 'SAVE')
            self.assertFalse(shorten.same_screen(ref, self.cp(d, 'bag', moved, 'BAG')))
            self.assertTrue(shorten.same_screen(ref, self.cp(d, 'blink', moved, 'SAVE')))
            # the same frame a few frames away (SLIP) still has to read the same
            slip = dict(ref, hash='x', hashes=['x', 'ref'], center=0)
            self.assertTrue(shorten.same_screen(ref, slip))
            self.assertFalse(shorten.same_screen(ref, dict(slip, text='BAG | AA')))
            self.assertFalse(shorten.same_screen(ref, None))


class Decide(unittest.TestCase):
    S = {'game': 'Game', 'goal': 'save at once', 'history': ['pressed START'], 'kind': 'input', 'label': 'A',
         'image': 'x/now.png', 'prev_image': 'x/prev.png'}

    def setUp(self):
        self._b64 = decide.b64
        decide.b64 = lambda rel: 'B64:' + rel

    def tearDown(self):
        decide.b64 = self._b64

    def test_bodies(self):
        g = decide.body('gemini', 'gemini-decision-2', self.S)
        self.assertEqual([b['type'] for b in g['input']], ['text', 'image', 'text', 'image'])
        self.assertEqual(g['input'][3]['data'], 'B64:x/now.png')
        q = g['questions']['button']
        self.assertEqual(q['type'], 'choice')
        self.assertIn('WAIT', q['criteria'])
        self.assertIn('pressed START', q['instructions'])
        o = decide.body('openrouter', 'typesafe/jev-1.14', self.S)
        self.assertEqual(o['state'][3]['image_url']['url'], 'data:image/png;base64,B64:x/now.png')
        t = decide.body('typesafe', 'jev-1.16.0', self.S)
        ref = t['state']['screen_now']
        self.assertEqual(t['assets'][ref]['data_base64'], 'B64:x/now.png')

    def test_scoring(self):
        samples = [dict(self.S, label='A'), dict(self.S, label='START'), dict(self.S, label='DOWN'),
                   dict(self.S, label='WAIT', kind='wait')]

        def ans(choice, second):
            return {'answers': {'button': {'type': 'choice', 'choice': choice,
                                           'probabilities': {choice: 0.6, second: 0.3, 'B': 0.1}}},
                    'usage': {'input_tokens': 1000, 'cost': 0.0001}, '_ms': 150}
        rows = decide.score(samples, [ans('A', 'B'), ans('A', 'START'), ans('UP', 'DOWN'), ans('WAIT', 'A')],
                            'typesafe/jev-1.14')
        s = decide.summary(rows)
        self.assertEqual(s['strict'], (1 / 3, 3))
        self.assertEqual(s['lenient'], (2 / 3, 3))
        self.assertEqual(s['top2'], (1.0, 3))
        self.assertEqual(s['wait'], (1.0, 1))
        self.assertAlmostEqual(s['cost_per_1k'], 0.1)

    def test_controls_go_in_the_prompt(self):
        s = dict(self.S, game='Metroid Fusion (USA)')
        q = decide.question(s)
        self.assertIn('B = shoot', q['instructions'])
        self.assertIn('shoot', q['criteria']['B'])
        self.assertNotIn('cancel', q['criteria']['B'].split('In play:')[1])
        self.assertNotIn('shoot', decide.question(s, controls=False)['criteria']['B'])
        self.assertNotIn('In play:', decide.question(self.S)['instructions'])

    def test_controls_name_scripted_games(self):
        titles = set()
        for f in [f for f in os.listdir(os.path.join(HERE, 'scripts')) if f.endswith('.play')]:
            for line in open(os.path.join(HERE, 'scripts', f)):
                if line.startswith('@title '):
                    titles.add(line[7:].strip())
        names = set(json.load(open(os.path.join(HERE, 'controls.json')))) - {'_about'}
        self.assertEqual(names - titles, set())

    def test_extra_questions_share_the_pictures(self):
        b = decide.body('openrouter', 'm', self.S, {'title': {'type': 'choice', 'criteria': {}}})
        self.assertEqual(sorted(b['questions']), ['button', 'title'])

    def test_goal_is_the_header_comment(self):
        self.assertEqual(decide.goal_of(TEXT), 'New game, save at once.')


if __name__ == '__main__':
    unittest.main()
