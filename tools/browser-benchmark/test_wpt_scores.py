import gzip
import io
import json
from pathlib import Path
import tempfile
import unittest

import wpt_scores as scores


class Scores(unittest.TestCase):
    def test_indexer(self):
        self.assertEqual(scores.points('PASS', 0, 0), (1, 1))
        self.assertEqual(scores.points('OK', 0, 0), (0, 1))
        self.assertEqual(scores.points('SKIP', 0, 0), (0, 1))
        self.assertEqual(scores.points('TIMEOUT', 7, 8), (7, 8))
        self.assertEqual(scores.points('PASS', 0, 4), (1, 4))
        with self.assertRaises(ValueError):
            scores.points('OK', 2, 1)

    def test_names(self):
        key = scores.names_key
        self.assertEqual(key(['a', 'b']), key(['b', 'a']))
        self.assertNotEqual(key(['a', 'b']), key(['b', 'a ']))
        self.assertNotEqual(key(['a', 'b']), key(['A', 'b']))
        for names in ([], ['a', 'a'], ['']):
            self.assertIsNone(key(names))

    def test_stream(self):
        rows = [{'test': '/a'}, {'test': '/b', 'message': 'x' * 150000}, {'test': '/c'}]
        info = {}
        report = json.dumps({'results': rows, 'run_info': {'product': 'smalt'}})
        self.assertEqual(list(scores.report_rows(io.StringIO(report), info)), rows)
        self.assertEqual(info['product'], 'smalt')
        for malformed in (report[:-1], report[:80000], report.replace('}, {', '} {')):
            with self.assertRaises(ValueError):
                list(scores.report_rows(io.StringIO(malformed), {}))

    def test_wrong_revision(self):
        with tempfile.TemporaryDirectory() as d:
            path = Path(d) / 'raw.gz'
            with gzip.open(path, 'wt') as f:
                json.dump(
                    dict(results=[], run_info=dict(product='smalt', revision='other')),
                    f,
                )
            with self.assertRaisesRegex(ValueError, 'revision'):
                list(scores.raw_rows(path, 'smalt', {}))
            with self.assertRaisesRegex(ValueError, 'checksum'):
                scores.check_archive(path, 'chrome')

    def test_duplicate(self):
        row = ('/a', 'OK', 1, ['x'])
        for kinds in ({}, {'/a': 'testharness'}):
            with self.assertRaises(ValueError):
                scores.summarize([row, row], kinds)

    def test_panel(self):
        kinds = dict.fromkeys(['/a', '/b', '/c', '/d', '/e', '/f'], 'testharness')
        rows = [
            ('/a', 'OK', 1, ['x', 'y']),
            ('/b', 'OK', 1, ['x']),
            ('/c', 'TIMEOUT', 1, ['x']),
            ('/d', 'OK', 0, []),
            ('/e', 'SKIP', 0, []),
            ('/f', 'OK', 1, ['x']),
        ]
        reports = dict(
            smalt=scores.summarize(rows[:-1], kinds),
            chrome=scores.summarize(
                [('/a', 'OK', 2, ['y', 'x']), ('/b', 'OK', 1, ['z']), *rows[2:]], kinds
            ),
        )
        with tempfile.TemporaryDirectory() as d:
            counts = scores.panel(kinds, reports, Path(d) / 'scores.gz')
        self.assertEqual(
            counts['selection']['testharness'],
            {
                'matched': 1,
                'different names': 1,
                'incomplete': 1,
                'unavailable': 1,
                'no comparable names': 2,
            },
        )
        self.assertEqual(
            counts['matched_names']['testharness']['smalt'],
            dict(urls=1, passed=1, total=2),
        )
        self.assertEqual(
            counts['files']['testharness']['smalt'], dict(urls=5, passed=1, total=5)
        )
        self.assertEqual(counts['status']['testharness']['smalt']['UNRUN'], 1)
