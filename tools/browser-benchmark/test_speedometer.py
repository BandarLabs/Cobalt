"""Local accounting checks for paired launch summaries."""
import json
from pathlib import Path
import tempfile
import unittest

from speedometer import paired


class PairedTests(unittest.TestCase):
    def run_folder(self, day=1, order='CABBACCBAABC', change=None):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        folder = Path(tmp.name)
        count = dict.fromkeys('ABC', 0)
        for minute, key in enumerate(order):
            i = count[key]
            count[key] += 1
            score = {'A': 10, 'B': [12, 11, 9, 10][i], 'C': 40}[key]
            times = dict.fromkeys((f'suite{n}' for n in range(20)), 10)
            times['suite7'] = {'A': 80, 'B': 60, 'C': 20}[key]
            # A large outlier in a single iteration should not dominate the launch.
            slow = dict(times, suite7=900) if key == 'B' else times
            row = dict(mode='timing', rounds=3, engine=key, manifest='fixed',
                       date=f'2026-01-{day:02}T01:{minute:02}:00.000Z', score=score,
                       result=[dict(score=score, suites=t) for t in [slow, times, times]])
            if change:
                change(row)
            with (folder / f'{key}.timing.jsonl').open('a') as output:
                print(json.dumps(row), file=output)
        return folder

    def test_paired_effects_and_priority(self):
        text = paired.report([self.run_folder(), self.run_folder(2)])
        self.assertIn('paired B/A +20.0% +10.0% -10.0% +0.0%', text)
        self.assertIn('+5.0% 10.0', ' '.join(text.split()))
        first = next(line for line in text.splitlines() if line.startswith('suite'))
        self.assertEqual(first.split()[0:2], ['suite7', '-25.0%'])
        self.assertEqual(first.split()[-3:], ['8/8', '60.0', '+40.0'])

    def test_optional_chrome(self):
        text = paired.report([self.run_folder(order='ABBABAAB')])
        self.assertNotIn('B-C ms', text)
        self.assertNotIn('of Chrome', text)

    def test_target_uses_the_larger_score_and_pools_launches(self):
        text = paired.report([self.run_folder()])
        self.assertIn('B 10.50 is 26.2% of Chrome 40.00. Target 40.00', text)

        def faster_chrome(row):
            if row['engine'] == 'C':
                row['score'] = 80
                for iteration in row['result']:
                    iteration['score'] = 80

        fast = self.run_folder(2, change=faster_chrome)
        self.assertIn('Target 64.00', paired.report([fast]))
        self.assertIn('Target 48.00', paired.report([self.run_folder(), fast]))

    def test_linux_target_uses_recorded_platform(self):
        linux = self.run_folder(change=lambda r: r.update(platform='linux'))
        self.assertIn('Target 32.00 (80% of Chrome on Linux)', paired.report([linux]))
        mac = self.run_folder(2, change=lambda r: r.update(platform='darwin'))
        self.assertIn('Target 40.00', paired.report([mac]))
        with self.assertRaisesRegex(ValueError, 'platform'):
            paired.report([linux, mac])

    def test_chrome_and_smalt_must_share_platform(self):
        def tag(row):
            row['platform'] = 'linux' if row['engine'] == 'C' else 'darwin'
        with self.assertRaisesRegex(ValueError, 'mixed platforms'):
            paired.report([self.run_folder(change=tag)])

    def test_reject_mixed_runs_and_repeated_launches(self):
        original = self.run_folder()
        for other in [self.run_folder(), self.run_folder(2, order='ABBABAAB'),
                      self.run_folder(2, change=lambda r: r.update(manifest='new'))]:
            with self.assertRaises(ValueError):
                paired.report([original, other])

    def test_reject_invalid_launches(self):
        for folder in [self.run_folder(order='ABABABAB'), self.run_folder(order='ABBA'),
                       self.run_folder(change=lambda r: r.update(score=99)),
                       self.run_folder(change=lambda r: r.update(stats={'cuts': 'budget'})),
                       self.run_folder(change=lambda r: r['result'][0]['suites'].update(suite7=0))]:
            with self.assertRaises(ValueError):
                paired.report([folder])

    def test_chrome_tiers_are_separate_controls(self):
        def ignition(row):
            if row['engine'] == 'C':
                row['flags'] = '--no-sparkplug --no-maglev --no-turbofan'

        diagnostic = self.run_folder(2, change=ignition)
        text = paired.report([diagnostic])
        self.assertIn('--no-sparkplug', text)
        self.assertNotIn('Target ', text)
        with self.assertRaisesRegex(ValueError, 'control'):
            paired.report([self.run_folder(), diagnostic])

        def mixed(row):
            if 'T01:00:' in row['date']:
                ignition(row)

        with self.assertRaisesRegex(ValueError, 'mixed Chrome flags'):
            paired.report([self.run_folder(change=mixed)])

    def test_reject_mixed_page_drivers(self):
        def switch(row):
            if row['engine'] == 'B':
                row['driver'] = 'changed'
        with self.assertRaisesRegex(ValueError, 'mixed page drivers'):
            paired.report([self.run_folder(change=switch)])
        current = self.run_folder(2, change=lambda r: r.update(driver='current'))
        with self.assertRaisesRegex(ValueError, 'driver'):
            paired.report([self.run_folder(), current])
