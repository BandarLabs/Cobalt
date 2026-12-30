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

    def test_reject_mixed_page_drivers(self):
        def switch(row):
            if row['engine'] == 'B':
                row['driver'] = 'changed'
        with self.assertRaisesRegex(ValueError, 'mixed page drivers'):
            paired.report([self.run_folder(change=switch)])
        current = self.run_folder(2, change=lambda r: r.update(driver='current'))
        with self.assertRaisesRegex(ValueError, 'driver'):
            paired.report([self.run_folder(), current])
