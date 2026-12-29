"""Checks for the shared replay driver. No network or browser required."""
import json
from pathlib import Path
import tempfile
import unittest

import changes
import journeys


class Journeys(unittest.TestCase):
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

    def test_error_replay_warns_without_rewriting_observations(self):
        snapshot = {'text':'Something went WRONG, please try again.'}
        counts = {'marker':False, 'consent_ui':1}
        flags = journeys.replay_flags(snapshot, counts, 1)
        self.assertTrue(all(flags.values()))
        self.assertEqual(counts, {'marker':False, 'consent_ui':1})
        self.assertFalse(any(journeys.replay_flags({'text':'Hello'}, {'marker':True}, 0).values()))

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
