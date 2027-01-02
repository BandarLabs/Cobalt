import csv
import gzip
import io
import json
from pathlib import Path
import tempfile
import unittest

import nightly


def row(url, tests, status='OK'):
    return dict(url=url, tests=tests, status=status, message='')


class Nightly(unittest.TestCase):
    def test_lost_and_missing_are_distinct(self):
        before = row('/x', [('a', 0), ('b', 0), ('c', 1)])
        after = row('/x', [('c', 0), ('a', 1), ('d', 1)])
        self.assertEqual(
            nightly.compare_rows(before, after),
            ['FAIL', 'FAIL', 'changed', ['a'], ['c'], ['b'], ['d']],
        )
        self.assertIsNone(
            nightly.compare_rows(before, dict(before, tests=before['tests'][::-1]))
        )
        self.assertEqual(
            nightly.compare_rows(before, row('/x', [('a', 0), ('a', 1)]))[2],
            'ambiguous names',
        )

    def test_incomplete(self):
        with tempfile.TemporaryDirectory() as temp:
            path = Path(temp)
            with self.assertRaisesRegex(ValueError, 'missing'):
                nightly.suite(path, None, 'testharness', {'/x'}, None)
            with self.assertRaisesRegex(ValueError, 'four'):
                nightly.paired_metric([1], [1])

    def test_no_cancelling(self):
        with tempfile.TemporaryDirectory() as temp:
            p = Path(temp)
            previous = p / 'previous'
            previous.mkdir()
            for root, status in ((previous, 0), (p, 1)):
                with gzip.open(root / 'shard-1.jsonl.gz', 'wt') as f:
                    for url, code in (('/x', status), ('/y', 1 - status)):
                        f.write(json.dumps(row(url, [('name', code)])) + '\n')
            out = io.StringIO()
            stats = nightly.suite(
                p, previous, 'testharness', {'/x', '/y'}, csv.writer(out)
            )
            self.assertEqual((stats['lost_files'], stats['gained_files']), (1, 1))
            self.assertIn('/x,PASS,FAIL', out.getvalue())
            self.assertIn('/y,FAIL,PASS', out.getvalue())
            (p / 'shard-2.jsonl.gz').write_bytes((p / 'shard-1.jsonl.gz').read_bytes())
            with self.assertRaisesRegex(ValueError, 'Invalid shard'):
                nightly.suite(p, None, 'testharness', {'/x', '/y'}, None)

    def test_paired_metric(self):
        m = nightly.paired_metric([10, 100, 5, 80], [11, 120, 6, 88])
        self.assertAlmostEqual(m['paired_pct'], 15)
        self.assertAlmostEqual(m['low'], 10)
        self.assertAlmostEqual(m['high'], 20)

    def test_reference_images(self):
        from nightly_visual import score, FRAME

        solid = bytes(FRAME)
        other = b'x' + solid[1:]
        self.assertEqual(score(solid, solid, 'match'), 'INCONCLUSIVE')
        self.assertEqual(score(solid, other, 'mismatch'), 'PASS')
        self.assertEqual(score(other, other, 'match'), 'PASS')
        self.assertEqual(score(other, solid, 'match'), 'FAIL')
        with self.assertRaises(ValueError):
            score(other, b'', 'mismatch')

    def test_invalid_frame_does_not_end_the_panel(self):
        import asyncio
        from unittest.mock import AsyncMock, Mock, patch
        import nightly_visual as visual

        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            panel, dest = root / 'panel', root / 'out'
            panel.write_text(''.join(f'{i}\tref\tmatch\tx\ty\n' for i in range(13550)))
            workers = [Mock(returncode=None, wait=AsyncMock()) for _ in range(3)]
            good = b'x' + bytes(visual.FRAME - 1)
            with (
                patch.object(visual, 'document', return_value=b'input'),
                patch.object(
                    visual, 'frame', side_effect=[ValueError(), good, good, good, good]
                ),
                patch.object(asyncio, 'create_subprocess_exec', side_effect=workers),
            ):
                asyncio.run(visual.run(root, 'renderer', panel, dest, 3))
            workers[0].kill.assert_called_once()
            self.assertEqual(
                dest.read_text().splitlines()[1:],
                [
                    '0\tFAIL',
                    '1\tPASS',
                    '2\tPASS',
                ],
            )

    def test_retention(self):
        with tempfile.TemporaryDirectory() as tmp:
            history = Path(tmp).resolve()
            for i in range(9):
                p = history / f'2027010{i + 1}T000000Z'
                (p / 'wpt').mkdir(parents=True)
                (p / 'wpt/shard-10-000000.jsonl.gz').touch()
                (p / 'summary.json').touch()
            (history / 'latest').symlink_to('20270101T000000Z')
            nightly.trim_shards(history)
            self.assertEqual(len(list(history.glob('2*/wpt/shard*'))), 8)
            self.assertEqual(len(list(history.glob('2*/summary.json'))), 9)

    def test_test262_control_directory(self):
        with tempfile.TemporaryDirectory() as tmp:
            folder = Path(tmp)
            url = '/infrastructure/test262/basic.test262.html'
            with gzip.open(folder / 'shard-one.jsonl.gz', 'wt') as stream:
                stream.write(json.dumps(row(url, [('x', 0)])) + '\n')
            groups = {}
            nightly.suite(folder, None, 'test262', {url}, None, groups)
            self.assertEqual(groups['test262', 'infrastructure/test262']['PASS'], 1)

    def test_failed_report_does_not_publish(self):
        with tempfile.TemporaryDirectory() as tmp:
            history = Path(tmp).resolve()
            previous = history / 'previous'
            previous.mkdir()
            (history / 'latest').symlink_to(previous)
            folder = history / 'current'
            (folder / 'wpt').mkdir(parents=True)
            (folder / 'inputs.json').write_text('{"page_check":"a"}')
            (folder / 'wpt/metadata.json').write_text('{"engine":"b"}')
            with self.assertRaisesRegex(ValueError, 'Different WPT binary'):
                nightly.publish(folder)
            self.assertEqual((history / 'latest').resolve(), previous)

    def test_all_launch_checks(self):
        with tempfile.TemporaryDirectory() as tmp:
            folder = Path(tmp)
            inputs = dict(assets='hash', binaries={'A': 'one', 'B': 'two'})
            for mode in ('timing', 'style', 'invalidation', 'reader', 'audit'):
                for i, side in enumerate('AB' if mode == 'audit' else 'ABBABAAB'):
                    sample = dict(
                        mode=mode,
                        engine=inputs['binaries'][side],
                        manifest='hash',
                        driver='same',
                        platform='linux',
                        stats=dict(peak=10, processor=1, scripts=1, layout=1, paint=1),
                        date=f'2027-01-01T01:00:0{i}Z',
                    )
                    if mode == 'timing':
                        times = {str(n): 10 for n in range(20)}
                        sample.update(
                            score=10,
                            rounds=3,
                            result=[dict(suites=times, score=10)] * 3,
                        )
                    elif mode == 'audit':
                        sample.update(
                            tooltip=dict(status='PASS'),
                            result=dict(actions=list(range(58))),
                        )
                    else:
                        sample.update(
                            result=dict(ms=10, errors=0, checks=10248, sum=537600)
                        )
                    with (folder / f'{side}.{mode}.jsonl').open('a') as f:
                        f.write(json.dumps(sample) + '\n')
            perf = nightly.performance(folder, inputs)
            self.assertEqual(perf['Speedometer 3.1']['paired_pct'], 0)
            path = folder / 'B.reader.jsonl'
            path.write_text(path.read_text().replace('10248', '10247'))
            with self.assertRaisesRegex(ValueError, 'Reader layout mismatch'):
                nightly.performance(folder, inputs)

    def test_pixels_change_despite_a_pass(self):
        from nightly_visual import Frames, FRAME
        import struct
        import zlib

        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            first = root / 'first'
            first.mkdir()
            (first / 'visual.tsv').write_text(
                'test\tstatus\na\tPASS\nb\tPASS\nc\tFAIL\n'
            )
            old = Frames(first, None)
            black, white = bytes(FRAME), b'\xff' * FRAME
            old.add('a', 'match', 'PASS', black, black)
            old.add('b', 'match', 'PASS', black, black)
            old.save()
            now = Frames(root, first)
            now.add('a', 'match', 'PASS', white, white)
            now.add('b', 'match', 'FAIL', white, black)
            now.add('c', 'match', 'FAIL', white, black)
            now.save()
            self.assertEqual(
                (root / 'pixel-changes.tsv').read_text().splitlines()[1:],
                ['a\t1\t1', 'b\t1\t0'],
            )
            self.assertEqual(now.captures, [('b', 'match', 'visual-01.png')])
            data = (root / 'visual-01.png').read_bytes()
            self.assertEqual(struct.unpack('>II', data[16:24]), (2400, 600))
            pos = data.index(b'IDAT') + 4
            self.assertEqual(
                zlib.decompress(data[pos:])[:7201],
                b'\0' + white[:2400] + black[:2400] + white[:2400],
            )

    def test_comparison_keeps_unrun_visible(self):
        import nightly_review as review

        stats = dict(planned={'wdspec': 2}, status={'wdspec': {'smalt': {'UNRUN': 2}}})
        self.assertEqual(review.coverage(stats), [('wdspec', 2, 0)])
        comparison = dict(
            coverage=review.coverage(stats),
            files={
                'wdspec': {
                    'chrome': dict(passed=1, total=2),
                    'servo': dict(passed=1, total=1),
                }
            },
            gaps=[],
            runs={},
            matched={},
        )
        self.assertIn(
            '| wdspec | 2 | — | 1 (50.00%) | — | — | — | — |', review.tables(comparison)
        )
        stats['planned']['wdspec'] = 3
        with self.assertRaisesRegex(ValueError, 'Incomplete inventory'):
            review.coverage(stats)
        comparison['matched'] = {
            'testharness': {
                'smalt': dict(urls=1, total=2),
                'chrome': dict(urls=1, total=1),
            }
        }
        with self.assertRaisesRegex(ValueError, 'denominators'):
            review.tables(comparison)

    def test_priorities_only_use_identical_assertion_sets(self):
        import nightly_review as review

        with tempfile.TemporaryDirectory() as tmp:
            d = Path(tmp)
            with self.assertRaisesRegex(ValueError, 'Missing pinned report'):
                review.require_peers(d)
            with gzip.open(d / 'scores.gz', 'wt') as f:
                f.write(
                    'type\turl\tcomparison\tchrome\tsmalt\n'
                    'testharness\t/css/grid/a\tmatched\tOK 2/2\tOK 1/2\n'
                    'testharness\t/css/grid/b\tdifferent\tOK 2/2\tOK 1/2\n'
                    'test262\t/third_party/test262/test/built-ins/Object/x.html?strict\tmatched\tOK 1/1\tOK 0/1\n'
                    'test262\t/third_party/test262/test/language/statements/y.html\tmatched\tOK 1/1\tOK 0/1\n'
                    'testharness\t/css/grid/c\tmatched\tOK 1/2\tOK 0/2\n'
                )
            self.assertEqual(
                review.priorities(d / 'scores.gz', d / 'gaps'),
                {
                    ('testharness', 'css/grid'): 1,
                    ('test262', 'built-ins/Object'): 1,
                    ('test262', 'language/statements'): 1,
                },
            )
