"""Validate comparison of visual controls recorded in the same run."""
from pathlib import Path
import tempfile
import unittest

import changes


class PairedComparison(unittest.TestCase):
    def test_requires_one_complete_control(self):
        with tempfile.TemporaryDirectory() as tmp:
            before = Path(tmp) / 'before'
            after = Path(tmp) / 'after'
            for folder in (before, after):
                folder.mkdir()
                (folder / 'journeys.jsonl').write_text('{"id":"001","status":"unavailable"}\n')
                (folder / 'chrome-version.txt').write_text('local')
                (folder / 'eligible.tsv').write_text('a\tb\tmatch\tx\ty\n')
            paired = 'id\ttest\tbrowse\tchrome\tcontrol\n0\ta\tPASS\tPASS\tFAIL\n'
            (after / 'visual.tsv').write_text(paired)
            result = changes.compare(before, after, paired_visual=True)
            self.assertEqual(result['visual', 'FIXED'], 1)
            self.assertEqual(result['site', 'CHECK_INPUTS'], 1)
            (before / 'visual.tsv').write_text(paired)
            with self.assertRaisesRegex(ValueError, 'Two visual controls'):
                changes.compare(before, after, paired_visual=True)
            (before / 'visual.tsv').unlink()
            (after / 'visual.tsv').write_text(paired.replace('FAIL', ''))
            with self.assertRaisesRegex(ValueError, 'Missing control'):
                changes.compare(before, after, paired_visual=True)
            (after / 'visual-run.json').write_text('{"status":"RUNNING"}')
            with self.assertRaisesRegex(ValueError, 'No complete'):
                changes.compare(before, after, paired_visual=True)
