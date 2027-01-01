import gzip
import json
from pathlib import Path
import tempfile
import unittest
from unittest.mock import patch

import wpt
import wpt_coverage
import wpt_manifest as runner


class Manifest(unittest.TestCase):
    def test_exact_ids(self):
        urls = ['/a.any.worker.html?x', '/a.any.html?x', '/a.any.html?y']
        inventory = runner.plan([('testharness', u, i == 1) for i, u in enumerate(urls)])
        self.assertEqual(inventory['testharness'], dict(zip(urls, [10, 60, 10])))
        for url in ('//wrong', '/bad\n/x', '/../x', *urls[:1]):
            with self.assertRaises(ValueError):
                runner.plan([('testharness', urls[0], False), ('testharness', url, False)])

    def test_worker(self):
        status, _, tests = runner.decode(b'0\x1f\x1e0\x1fhi\\nthere\x1f\x1e1\x1fb\x1fmsg\n')
        self.assertEqual(tests, [['hi\nthere', 0], ['b', 1]])
        self.assertEqual(runner.verdict(dict(status=status, tests=tests)), 'FAIL')
        self.assertEqual(runner.verdict(dict(status='OK', tests=[])), 'EMPTY')
        self.assertEqual(runner.verdict(dict(status='TIMEOUT', tests=tests[:1])), 'TIMEOUT')

    def test_coverage(self):
        with tempfile.TemporaryDirectory() as d:
            root = Path(d)
            (root / 'metadata.json').write_text(
                json.dumps(
                    dict(
                        revision=wpt.REVISION, server='local', engine='a', manifest='b', runner='c'
                    )
                )
            )
            with gzip.open(root / 'inventory.json.gz', 'wt') as f:
                json.dump(
                    dict(
                        testharness=dict.fromkeys('abcde', 10), reftest={'f': 10}, test262={'g': 10}
                    ),
                    f,
                )
            with gzip.open(root / 'shard-test.jsonl.gz', 'wt') as f:
                for u in 'abcd':
                    f.write(
                        json.dumps(
                            dict(url=u, status='TIMEOUT' if u == 'c' else 'OK', tests=[['x', 0]])
                        )
                        + '\n'
                    )
            sub = root / 'test262'
            sub.mkdir()
            (sub / 'metadata.json').write_bytes((root / 'metadata.json').read_bytes())
            with gzip.open(sub / 'shard-test.jsonl.gz', 'wt') as f:
                f.write(json.dumps(dict(url='g', status='ERROR', tests=[])) + '\n')
            data = {
                k: dict(s='S' if k == 'd' else 'O', c=[1, 2 if k == 'b' else 1]) for k in 'abcdef'
            }
            with patch.object(wpt, 'public', return_value=data):
                summary = wpt_coverage.compare(root, root)
            self.assertEqual(summary['remaining'], 1)
            self.assertEqual(summary['by_type_processed'], {'testharness': 4, 'test262': 1})
            self.assertEqual(summary['shared_passes']['urls'], 3)
            self.assertEqual(summary['same_count_passes']['urls'], 2)
            self.assertEqual(summary['same_count_passes']['engine'], 1)
            self.assertEqual(summary['peers_shared']['reftest'], 1)
            self.assertEqual(summary['shared_by_type']['testharness']['urls'], 3)
            self.assertEqual(summary['same_count_by_type']['testharness']['engine'], 1)
            self.assertNotIn('test262', summary['shared_by_type'])
