"""drive_batch.py: how a driven route is judged and described, with no emulator or model."""
import os
import sys
import unittest

sys.path.insert(0, os.path.dirname(os.path.dirname(os.path.abspath(__file__))))
import drive  # noqa: E402
import drive_batch as batch  # noqa: E402

YES, NO = {'identical': True}, {'identical': False, 'chip_body_identical': False}
PADDED = {'identical': False, 'chip_body_identical': True}     # 512 bytes against 8192


def report(dm=YES, dn=YES, mn=YES, blank=False, ok=True, error=None, screens=('IDENTICAL',) * 3):
    return {'new': {'dingbat': {'error': error}, 'mgba': {'error': None}},
            'saves': {'dingbat': {'blank': blank}},
            'verdicts': {'dingbat': {'pass': ok}},
            'save_pairs': {'dingbat~mgba': dm, 'dingbat~nba': dn, 'mgba~nba': mn},
            'new_checkpoints': {'saved': {'pairs': {
                k: {'verdict': v} for k, v in zip(('dingbat~mgba', 'dingbat~nba', 'mgba~nba'), screens)}}}}


class Outcome(unittest.TestCase):
    def test_outcomes(self):
        self.assertEqual(batch.outcome(report()), 'PASS')
        self.assertEqual(batch.outcome(report(ok=False)), 'FAIL')

    def test_a_route_that_saved_nothing(self):
        self.assertEqual(batch.outcome(report(blank=True)), 'BLANK')
        r = report()
        r['saves'] = {'dingbat': {'exists': False}}
        self.assertEqual(batch.outcome(r), 'BLANK')

    def test_a_driver_that_never_ran_is_no_verdict(self):
        self.assertEqual(batch.outcome(report(ok=False, blank=True, error='DriverError: built from other sources')),
                         'ERROR')


class Note(unittest.TestCase):
    def test_saves(self):
        for args, want in (((YES, PADDED, PADDED), 'the same in every emulator'),
                           ((NO, YES, NO), 'matches the second reference, not mgba'),
                           ((YES, NO, NO), 'matches mgba, not the second reference'),
                           ((NO, NO, PADDED), 'differs from both references, which match'),
                           ((NO, NO, NO), 'not diagnostic')):
            self.assertIn(want, batch.note(report(*args)))

    def test_screens(self):
        self.assertIn('every checkpoint IDENTICAL', batch.note(report()))
        self.assertIn('saved MINOR to mgba, SLIP to the second reference (MAJOR between them)',
                      batch.note(report(screens=('MINOR', 'SLIP', 'MAJOR'))))

    def test_note_goes_under_the_driver_line_once(self):
        text = f'@title X\n{batch.MARK} (m).\n\n[new]\nwait 60\n'
        first = batch.with_note(text, '# Saves: a. Screens: b.')
        self.assertEqual(first, text.replace('(m).\n', '(m).\n# Saves: a. Screens: b.\n'))
        self.assertEqual(batch.with_note(first, '# Saves: c. Screens: d.'), first.replace('a. Screens: b', 'c. Screens: d'))


class Blank(unittest.TestCase):
    def test_blank(self):
        for b in (b'', b'\xff' * 512, bytes(512)):
            self.assertTrue(drive.blank(b))
        self.assertFalse(drive.blank(b'\xff\x01'))
        self.assertFalse(drive.blank(None))


if __name__ == '__main__':
    unittest.main()
