"""Checks for the shared replay driver. No network or browser required."""
import json
from pathlib import Path
import tempfile
import unittest

import changes
import dashboard
import journeys


class Journeys(unittest.TestCase):
    def test_probe_includes_expected_content_and_chosen_actions(self):
        row = dict(id='012', check='read', marker='News')
        args = ['driver', row, [635, 0], None, 'a', 'https://example.org/']
        expected = journeys.probe_hash(*args)
        for i, other in enumerate(['updated', dict(row, marker='New'), [0], 'fill input', 'b', None]):
            changed = list(args)
            changed[i] = other
            self.assertNotEqual(expected, journeys.probe_hash(*changed))

    def test_turns_have_to_reach_each_page_and_restore_the_position(self):
        for case in ('012', '014'):
            plan = journeys.scroll_plan(case, 50000)
            self.assertEqual(plan[-1], 0)
            middle = 25000 if case == '014' else 0
            self.assertEqual(plan[-2] if middle else plan[-1], middle)
            turns = plan[1:-2] if middle else plan[:-1]
            self.assertEqual(turns, [middle + n * 635 for n in range(1, 11)])
            self.assertTrue(journeys.scrolled(plan, plan))
            self.assertFalse(journeys.scrolled(plan, [min(650, y) for y in plan]))
            self.assertFalse(journeys.scrolled(plan, plan[:-1] + [1]))
            self.assertFalse(journeys.scrolled(plan, [6350, 0]))

    def test_short_page_may_reach_the_bottom_before_a_full_turn(self):
        plan = journeys.scroll_plan('069', 700)
        self.assertTrue(journeys.scrolled(plan, [65, 0]))
        self.assertFalse(journeys.scrolled(plan, [0, 0]))

    def test_tap_credits_only_a_matching_hit_and_request(self):
        target = 'https://example.test/article'
        frame = {'went': ['GET ' + target], 'note': target}
        self.assertEqual(journeys.tap_outcome(frame, target), 'requested')
        for hit, outcome in [('missing','missing'), ('hidden','hidden'), ('','no_hit'), ('DIV','other_hit')]:
            self.assertEqual(journeys.tap_outcome(dict(frame, note=hit), target), outcome)
        for went, outcome in [(['GET https://elsewhere.test'], 'other_navigation'),
                              (['POST ' + target], 'no_navigation')]:
            self.assertEqual(journeys.tap_outcome(dict(frame, went=went), target), outcome)

    def test_missing_scripts_count_per_replay_without_exporting_addresses(self):
        empty = {'missing_initiators': []}
        self.assertEqual(journeys.missing_initiators([empty]), {})
        self.assertIsNone(journeys.missing_initiators([empty, {}]))
        frames = [{'missing_initiators': ['script', 'img']}, empty,
                  {'missing_initiators': ['script', 'fetch', 'https://example.test/file.js']}]
        self.assertEqual(journeys.missing_initiators(frames),
                         {'script': 2, 'img': 1, 'fetch': 1, 'other': 1})

    def test_error_replay_warns_without_rewriting_observations(self):
        snapshot = {'text':'Something went WRONG, please try again.'}
        counts = {'marker':False, 'consent_ui':1}
        flags = journeys.replay_flags(snapshot, counts, 1)
        self.assertTrue(all(flags.values()))
        self.assertEqual(counts, {'marker':False, 'consent_ui':1})
        self.assertFalse(any(journeys.replay_flags({'text':'Hello'}, {'marker':True}, 0).values()))

    def test_error_view_qualifies_but_does_not_discard_either_tap(self):
        error = {'text': 'Something went wrong. Please try reloading.', 'headings': 1}
        ok = {'text': 'Article', 'headings': 1}
        failed = journeys.replay_flags(error, {'marker': False}, 2)
        normal = journeys.replay_flags(ok, {'marker': True}, 0)
        result = journeys.tap_observations(True, 'missing', error, ok, failed, normal)
        self.assertEqual(result, {'chrome_tap': True, 'tap_outcome': 'missing',
                                  'tap_destination': False, 'tap_qualification': 'possible_chrome_error_view'})
        result = journeys.tap_observations(False, 'requested', ok, error, normal, failed)
        self.assertTrue(result['tap_destination'])
        self.assertFalse(result['chrome_tap'])
        self.assertEqual(result['tap_qualification'], 'possible_browse_error_view')
        alert = {'text': error['text'], 'alerts': 1}
        result = journeys.tap_observations(True, 'requested', error, alert, failed, failed)
        self.assertEqual(result['tap_qualification'], 'possible_both_error_view')
        result = journeys.tap_observations(None, None, error, error, failed, failed)
        self.assertIsNone(result['tap_destination'])
        self.assertIsNone(result['tap_qualification'])

    def test_ambiguous_error_text_does_not_qualify_a_tap(self):
        error = {'text': 'Access denied. Verify you are human.', 'headings': 1}
        ok = {'text': 'Article'}
        normal = journeys.replay_flags(ok, {'marker': True}, 0)
        for snapshot, marker, misses in [
                (error, True, 1), (error, False, 0), (dict(error, headings=0), False, 1),
                (dict(error, text='Access denied.'), False, 1),
                (dict(error, text=error['text'] + 'x' * 1024), False, 1)]:
            flags = journeys.replay_flags(snapshot, {'marker': marker}, misses)
            result = journeys.tap_observations(True, 'missing', snapshot, ok, flags, normal)
            self.assertIsNone(result['tap_qualification'])

    def test_replay_diagnostics_leave_the_scores_intact(self):
        with tempfile.TemporaryDirectory() as tmp:
            out = Path(tmp)
            rows = [dict(id=f'{i:03}', task='Read article', status=403) for i in range(1, 101)]
            first = rows[0]
            first.update(status=200, browse={'marker': True}, chrome={'marker': False},
                         chrome_tap=True, tap_destination=False, scroll_return=None, feature_present=None)
            def report():
                (out / 'journeys.jsonl').write_text(''.join(json.dumps(row) + '\n' for row in rows))
                return dashboard.sites(out)

            old = report()
            self.assertIn('0 / 1', old)
            self.assertIn('<td>001</td><td>—</td><td>—</td><td>—</td>', old)
            first.update(tap_qualification='possible_chrome_error_view',
                         chrome_missing_types={'fetch': 2}, browse_missing_initiators={'script': 1})
            new = report()
            self.assertEqual(old.split('</table>', 1)[0], new.split('</table>', 1)[0])
            self.assertIn('Possible error page in Chrome', new)
            self.assertIn('script × 1', new)
            self.assertIn('fetch × 2', new)
            self.assertIn('Fail / Pass', new)
            first.update(tap_qualification=None, chrome_missing_types={}, browse_missing_initiators={})
            self.assertIn('<td>No warning</td><td>None</td><td>None</td>', report())

    def test_timeout_does_not_invent_missing_timings(self):
        with tempfile.TemporaryDirectory() as tmp:
            folder = Path(tmp)
            path = folder / 'frame.progress'
            path.write_text('0 load 0.1\n0 loaded 35.3\n0 encode 43.1\n0 snapshot 45.0\n')
            self.assertEqual(journeys.progress(folder), {
                'last_frame': 0, 'last_stage': 'snapshot', 'load_ms': 35.2, 'first_frame_ms': 43.0})
            with path.open('a') as f:
                f.write('0 observe 53.5\n0 done 120.5\n1 action 121.0\n1 paint 178.2\n')
            measured = journeys.progress(folder)
            self.assertEqual(measured['snapshot_ms'], 8.5)
            self.assertEqual(measured['observe_ms'], 67)
            self.assertEqual((measured['last_frame'], measured['last_stage']), (1, 'paint'))

    def test_changed_probe_breaks_comparability_even_on_the_same_capture(self):
        with tempfile.TemporaryDirectory() as tmp:
            folder = Path(tmp)
            path = folder / 'journeys.jsonl'
            case = {'id':'069', 'reference':'1', 'browse':{'marker':True}, 'chrome':{'marker':True},
                    'scroll_return':None, 'tap_destination':None, 'replay_sha256':'same'}
            path.write_text(json.dumps(case))
            old = changes.cases(folder)
            path.write_text(json.dumps(dict(case, probe_sha256='new')))
            new = changes.cases(folder)
            for key in old:
                self.assertEqual(changes.classify(old[key], new[key]), 'CHECK_INPUTS')


if __name__ == '__main__':
    unittest.main()
