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


class VisualRetests(unittest.TestCase):
    def test_only_retest_original_losses_with_matching_manifest_and_control(self):
        import json
        import recheck
        import visual
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            control = root / 'renderer'
            control.write_bytes(b'control')
            cases = [['a', 'b', 'match', 'h1', 'h2'], ['c', 'd', 'match', 'h3', 'h4']]
            identity = dict(count=2, control=visual.digest(b'control'),
                            driver=visual.digest(Path(visual.__file__).read_bytes()),
                            cases=visual.digest(json.dumps(cases).encode()))
            (root / 'visual-inputs.json').write_text(json.dumps(identity))
            (root / 'visual-run.json').write_text('{"status":"COMPLETE"}')
            manifest = root / 'eligible.tsv'
            manifest.write_text(''.join('\t'.join(c) + '\n' for c in cases))
            log = root / 'visual.tsv'
            first = ('id\ttest\trelation\tbrowse\tchrome\tcontrol\treference_pixels\tcontrol_reference_pixels\n'
                     '1\tc\tmatch\tFAIL\tPASS\tPASS\t0\t0\n')
            log.write_text(first)
            with self.assertRaisesRegex(ValueError, 'Incomplete'):
                recheck.losses(root, control)
            log.write_text(first + '0\ta\tmatch\tPASS\tPASS\tFAIL\t0\t0\n')
            self.assertEqual([case for _, case in recheck.losses(root, control)], cases[1:])
            manifest.write_text(manifest.read_text().replace('h1', 'changed'))
            with self.assertRaisesRegex(ValueError, 'manifest'):
                recheck.losses(root, control)
            control.write_bytes(b'another build')
            with self.assertRaisesRegex(ValueError, 'control renderer'):
                recheck.losses(root, control)

    def test_a_new_pass_requires_stable_reference_results(self):
        import recheck
        old = dict(test='a', relation='match', control='PASS', chrome='PASS', browse='FAIL',
                   control_pixels='0', control_reference_pixels='0')
        new = dict(old, browse='PASS')
        self.assertEqual(recheck.classify(old, new), 'RECOVERED')
        self.assertEqual(recheck.classify(old, old), 'MISMATCH')
        self.assertEqual(recheck.classify(old, dict(new, browse='TIMEOUT')), 'INCOMPLETE')
        for field in ('control', 'chrome', 'control_pixels', 'control_reference_pixels'):
            self.assertEqual(recheck.classify(old, dict(new, **{field: 'changed'})), 'CHECK_INPUTS')
