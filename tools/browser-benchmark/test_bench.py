"""Accounting tests use small local examples. No network or installed browsers."""
import io
import json
from pathlib import Path
import tempfile
import unittest
from unittest.mock import patch

import changes
import device
import dashboard
import fixture
import journeys
import mac
import network
import visual
import wpt


class Comparisons(unittest.TestCase):
    def test_archive_pins_browser_inputs_and_frame_contents(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            (root / 'frames').mkdir()
            cases = [['a', 'b', 'match', '123', '456'], ['c', 'b', 'match', '789', '456']]
            header = visual.capture_inputs(cases, '10', 'chrome')
            self.assertEqual(header['count'], 3)
            hashes = {}
            for name in 'abc':
                visual.frame_path(root, name).write_bytes(name.encode())
                hashes[name] = visual.digest(name.encode())
            path = root / 'chrome-frames.json'
            path.write_text(json.dumps(dict(header, sha256=hashes)))
            with self.assertRaises(ValueError):
                visual.open_archive(root, cases, '11', 'chrome')
            with self.assertRaises(ValueError):
                visual.open_archive(root, cases[::-1], '10', 'chrome')
            _, read = visual.open_archive(root, cases, '10', 'chrome')
            self.assertEqual(read('a'), b'a')
            visual.frame_path(root, 'a').write_bytes(b'x')
            with self.assertRaises(ValueError):
                read('a')
            path.write_text(json.dumps(dict(header, sha256=hashes, timeouts=['b'])))
            with self.assertRaises(ValueError):
                visual.open_archive(root, cases, '10', 'chrome')
            del hashes['b']
            path.write_text(json.dumps(dict(header, sha256=hashes, timeouts=['b'])))
            _, read = visual.open_archive(root, cases, '10', 'chrome')
            self.assertIsInstance(read('b'), TimeoutError)
            path.write_text(json.dumps(dict(header, sha256=hashes)))
            with self.assertRaises(ValueError):
                visual.open_archive(root, cases, '10', 'chrome')

    def test_archive_resume_verifies_skipped_frames_and_timeout_pixels(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            (root / 'frames').mkdir()
            cases = [['a', 'r', 'match', '1', '2'], ['b', 'r', 'match', '3', '2'],
                     ['c', 'b', 'match', '4', '3']]
            header = visual.capture_inputs(cases, '10', 'chrome')
            hashes = {}
            for name in 'acr':
                visual.frame_path(root, name).write_bytes(name.encode())
                hashes[name] = visual.digest(name.encode())
            (root / 'chrome-frames.json').write_text(json.dumps(dict(header, sha256=hashes, timeouts=['b'])))
            _, archived = visual.open_archive(root, cases, '10', 'chrome')
            log = root / 'visual.tsv'
            valid = ('id\ttest\trelation\tbrowse\tchrome\tdifferent_pixels\treference_pixels'
                     '\tcontrol\tcontrol_pixels\tcontrol_reference_pixels\n'
                     '0\ta\tmatch\tPASS\tPASS\t0\t0\tPASS\t0\t0\n'
                     '1\tb\tmatch\tPASS\tTIMEOUT\t\t0\tFAIL\t\t1\n'
                     '2\tc\tmatch\tFAIL\tTIMEOUT\t2\t\tPASS\t0\t\n')
            log.write_text(valid)
            reads = []
            def read(name):
                reads.append(name)
                return archived(name)

            self.assertEqual(list(visual.pending(log, cases, read)), [])
            self.assertCountEqual(reads, ['a', 'b', 'c', 'r'])
            for invalid in [valid.replace('TIMEOUT', 'PASS'),
                            valid.replace('TIMEOUT\t\t', 'TIMEOUT\t0\t'),
                            valid.replace('PASS\t0\t\n', 'PASS\t0\t0\n')]:
                log.write_text(invalid)
                with self.assertRaises(ValueError):
                    visual.pending(log, cases, archived)
            log.write_text(valid)
            visual.frame_path(root, 'r').write_bytes(b'changed')
            with self.assertRaisesRegex(ValueError, 'Chrome frame changed'):
                visual.pending(log, cases, archived)
            visual.frame_path(root, 'r').unlink()
            with self.assertRaises(FileNotFoundError):
                visual.pending(log, cases, archived)

    def test_control_uses_only_paired_complete_pixels_and_chrome_passes(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            (root/'chrome-version.txt').write_text('test')
            (root/'eligible.tsv').write_text('a\nb\nc\nd\n')
            (root/'visual.tsv').write_text(
                'id\ttest\tbrowse\tchrome\tdifferent_pixels\tcontrol\tcontrol_pixels\n'
                '0\ta\tPASS\tPASS\t0\tFAIL\t50\n'
                '1\tb\tFAIL\tPASS\t10\tPASS\t0\n'
                '2\tc\tPASS\tFAIL\t10\tFAIL\t10\n'
                '3\td\tPASS\tPASS\t0\tTIMEOUT\t\n')
            html = dashboard.visuals(root)
            self.assertIn('Among 3 Chrome passes, 1 mismatches became passes and 1 passes became mismatches', html)
            self.assertIn('Closer to Chrome', html)
            self.assertIn('Control', html)
            self.assertIn('Chrome capture source unavailable', html)
            stamp = root / 'visual-inputs.json'
            stamp.write_text(json.dumps({'chrome': 'test'}))
            self.assertIn('Live Chrome capture', dashboard.visuals(root))
            digest = visual.digest(b'archive')
            stamp.write_text(json.dumps({'chrome': 'test', 'archive': digest}))
            archived = dashboard.visuals(root)
            self.assertIn('Frozen Chrome archive', archived)
            self.assertIn('href="visual-inputs.json"', archived)
            self.assertIn(digest, archived)
            self.assertNotIn('Live Chrome capture', archived)
            with patch.object(wpt, 'public', return_value={}):
                with patch.object(wpt, 'peer', return_value='PASS'):
                    wpt.visual_peers(root, root)
            self.assertIn('Same paths on wpt.fyi', dashboard.visuals(root))
            with patch.object(wpt, 'RUNS', [dict(r, id=0) for r in wpt.RUNS]):
                self.assertNotIn('Same paths on wpt.fyi', dashboard.visuals(root))
            (root / 'visual-peers-run.json').write_text(json.dumps({'status': 'FAILED'}))
            self.assertNotIn('Same paths on wpt.fyi', dashboard.visuals(root))

    def test_pins(self):
        self.assertEqual({r['browser_name'] for r in wpt.RUNS},
                         {'chrome', 'firefox', 'safari', 'ladybird', 'servo'})
        for run in wpt.RUNS:
            self.assertIn(wpt.REVISION, run['results_url'])
        self.assertEqual(len(wpt.AREAS), len(set(wpt.AREAS)))

    def test_archived_intersection(self):
        def sample(run, cache):
            return {
                '/a/test.html': {'s': 'O', 'c': [1,1]},
                '/b/test.html': {'s': 'P', 'c': [0,0]},
                '/b/skipped.html': {'s': 'S' if run['browser_name']=='servo' else 'P', 'c': [0,0]},
                '/b/timeout.html': {'s': 'T', 'c': [0,0]},
            }
        with patch.object(wpt, 'public', sample), tempfile.TemporaryDirectory() as folder:
            out = Path(folder)
            data = wpt.aligned(out)
            self.assertEqual(data['selected'], 4)
            self.assertEqual(data['areas']['all']['shared'], 3)
            self.assertEqual(data['areas']['all']['chrome'], 2)
            wpt.save_aligned(out/'aligned.json',data)
            self.assertEqual(data,json.loads((out/'aligned.json').read_text()))
            dashboard.render(out)
            self.assertIn('Five public engines', (out/'index.html').read_text())

    def test_incomplete_harness(self):
        self.assertEqual(wpt.peer({'s': 'O', 'c': [0, 0]}), 'EMPTY')
        self.assertEqual(wpt.peer({'s': 'O', 'c': [1, 2]}), 'FAIL')
        self.assertEqual(wpt.peer({'s': 'T', 'c': [2, 2]}), 'TIMEOUT')
        self.assertEqual(wpt.peer(None), 'MISSING')
        with self.assertRaises(ValueError):
            wpt.verdict('OK', 3, 2)

    def test_server_comparison_counts_regressions_and_rejects_missing_urls(self):
        a = {'/fetch/api/a':['FAIL',1,2], '/xhr/b':['PASS',2,2]}
        b = {'/fetch/api/a':['PASS',2,2], '/xhr/b':['TIMEOUT',0,0]}
        with tempfile.TemporaryDirectory() as tmp, patch.object(wpt,'local', side_effect=[a,b,a,{}]):
            out = Path(tmp)
            with patch('builtins.print'):
                network.compare(out)
            data = json.loads((out/'network.json').read_text())['areas']
            self.assertEqual(data['xhr']['lost'], 1)
            self.assertEqual(data['fetch/api']['gained'], 1)
            dashboard.render(out)
            self.assertIn('Server passes', (out/'index.html').read_text())
            with self.assertRaises(ValueError):
                network.compare(out)

    def test_common_denominator(self):
        rows = {
            '/css/a/1': ['PASS', 2, 2, 'FAIL', 'PASS'],
            '/css/a/2': ['CRASH', 0, 0, 'PASS', 'PASS'],
            '/css/a/3': ['PASS', 3, 3, 'SKIP', 'PASS'],
            '/css/a/4': ['EMPTY', 0, 0, 'PASS', 'MISSING'],
        }
        c = wpt.summary(rows, ['chrome', 'servo'])['all']
        self.assertEqual([c[k] for k in ('selected','shared','browse','chrome','servo')], [4,2,1,1,2])
        self.assertEqual(c['chrome_only'], 1)
        self.assertEqual(c['browse_over_chrome'], 1)

    def test_no_double_counting(self):
        with tempfile.TemporaryDirectory() as tmp:
            for name in ('window', 'secure'):
                (Path(tmp) / (name + '.tsv')).write_text('url\tstatus\tpassed\ttotal\n/a\tOK\t1\t1\n')
            with self.assertRaisesRegex(ValueError, 'Duplicate'):
                wpt.local(Path(tmp))

    def test_reference_eligibility(self):
        test = 'css/test.html'
        ref = b'<link rel=mismatch href="/css/ref.html">'
        self.assertEqual(visual.reference(test, ref), ('mismatch','css/ref.html'))
        for path in ('test.html', 'x.html?v', 'x.html#id', '//other.test/x'):
            self.assertIsNone(visual.reference(test, f'<link rel="match" href="{path}">'.encode()))
        self.assertIsNone(visual.reference(test, ref + ref))
        for source in [b'<script>', b'@import "a";', b'<link rel=stylesheet>', b'url(a.jpg)']:
            self.assertTrue(visual.DEPENDENCY.search(source))

    def test_reproducible_prefix(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            for name in ('css/CSS2', 'css/css-grid', 'other'):
                folder = root / name
                folder.mkdir(parents=True)
                (folder/'r.html').write_text('<p>Reference')
                for n in range(3):
                    (folder/f'{n}.html').write_text(f'<link rel=match href="r.html">{name}{n}')
            focused = list(visual.cohort(root))
            all_rows = list(visual.cohort(root, True))
            self.assertEqual(len(focused), 6)
            self.assertEqual(len(all_rows), 9)
            self.assertEqual(all_rows[:6], focused)
            self.assertTrue(focused[1][0].startswith('css/css-grid/'))

    def test_solid_pair_and_single_channel(self):
        try:
            from PIL import Image
        except ImportError:
            self.skipTest('Pixel tests need Pillow')
        a = Image.new('RGB', visual.SIZE, 'white')
        b = a.copy()
        self.assertEqual(visual.score(a,b,'match'), 'INCONCLUSIVE')
        b.putpixel((40, 10), (254,255,255))
        self.assertEqual(visual.difference(a,b), 1)
        self.assertEqual(visual.score(a,b,'match'), 'FAIL')
        self.assertEqual(visual.score(a,b,'mismatch'), 'PASS')
        with self.assertRaises(ValueError):
            visual.difference(a, a.crop((0, 0, 3, 4)))

    def test_pairing_physical_readers(self):
        a = dict(product='browse', reader='a', firmware='4.2', panel=[1072,1448],
                 case='001', step='scroll', conditions='portrait')
        b = dict(a, product='nickel')
        device.check_pair(a, b)
        for key in a:
            with self.assertRaises(ValueError):
                device.check_pair(a, dict(b, **{key: 'other'}))

    def test_resume_does_not_rescore_or_mix_cases(self):
        with tempfile.TemporaryDirectory() as tmp:
            log = Path(tmp) / 'visual.tsv'
            log.write_text('id\ttest\trelation\tbrowse\tchrome\tdifferent_pixels\treference_pixels\n'
                           '1\tb\tmatch\tTIMEOUT\tPASS\t\t\n')
            cases = [('a','r','match'),('b','r','match')]
            self.assertEqual(list(visual.pending(log,cases)), [(0,cases[0])])
            with self.assertRaises(ValueError):
                visual.pending(log,cases[::-1])

    def test_truncated_mac_frame_and_result(self):
        pipe = io.BytesIO()
        fixture.send(pipe, b'S', 'title', b'hello')
        self.assertEqual(list(fixture.fields(pipe.getvalue()[4:])), [b'title', b'hello'])
        with self.assertRaises(ValueError):
            list(fixture.fields(pipe.getvalue()[4:-1]))
        with self.assertRaises(ValueError):
            fixture.decode('RESULT-1')

    def test_changes_require_matching_inputs(self):
        a = ('PASS', 'inputs')
        b = ('FAIL', 'inputs')
        self.assertEqual(changes.classify(a,b), 'REGRESSION')
        self.assertEqual(changes.classify(b,a), 'FIXED')
        self.assertEqual(changes.classify(('FAIL','other'),a), 'CHECK_INPUTS')
        self.assertEqual(changes.classify(('FAIL',None),('PASS',None)), 'CHECK_INPUTS')
        self.assertEqual(changes.classify(None,a), 'ADDED')
        self.assertEqual(changes.classify(a,None), 'MISSING')

    def test_replay_hash_includes_resources(self):
        before = {'index':('text/html',b'page'),'app':('text/css',b'red')}
        after = dict(reversed(before.items()))
        self.assertEqual(journeys.replay_hash('index', before), journeys.replay_hash('index', after))
        after['app'] = ('text/css',b'blue')
        self.assertNotEqual(journeys.replay_hash('index', before), journeys.replay_hash('index', after))

    def test_replay_requires_an_html_response(self):
        self.assertTrue(journeys.replayable('TEXT/HTML; charset=utf-8'))
        for mime in ('text/plain', 'application/pdf', 'application/xhtml+xml', '', 'text/html-foo'):
            self.assertFalse(journeys.replayable(mime))

    def test_site_list_and_privacy(self):
        self.assertEqual(len(journeys.read_cases()), 100)
        self.assertEqual(journeys.stats(dict(text='Some Text', went=['private'], wrong=[]), 'text'),
                         {'marker': True})

    def test_site_report_preserves_unavailable_and_failed_cases(self):
        with tempfile.TemporaryDirectory() as tmp:
            out = Path(tmp)
            file = out / 'journeys.jsonl'
            rows = [dict(id=f'{i:03}', task='Check <form>', status=403) for i in range(1, 101)]
            rows[0].update(browse={'marker':False}, chrome={'marker':True}, status=200,
                           scroll_return=None, tap_destination=False, chrome_tap=True, feature_present=None)
            file.write_text(''.join(json.dumps(row) + '\n' for row in rows))
            html = dashboard.sites(out)
            self.assertIn('1 / 100', html)
            self.assertIn('0 / 1', html)
            self.assertIn('Fail / Pass', html)
            self.assertIn('Check &lt;form&gt;', html)
            rows[-1] = rows[0]
            file.write_text(''.join(json.dumps(row) + '\n' for row in rows))
            with self.assertRaises(ValueError):
                dashboard.sites(out)

    def test_failed_run_cannot_publish_last_score(self):
        with tempfile.TemporaryDirectory() as tmp:
            out = Path(tmp)
            (out/'visual-run.json').write_text(json.dumps(dict(status='FAILED', commit='a', dirty=False, platform='x')))
            (out/'visual.tsv').write_text('stale')
            dashboard.render(out)
            page = (out/'index.html').read_text()
            self.assertNotIn('Static rendering', page)
            self.assertIn('FAILED', page)
            self.assertNotIn('<b>',dashboard.table(['title'],[['<b>']]))


class NativeWindow(unittest.TestCase):
    def test_page_down_does_not_mask_a_missed_wheel(self):
        for initial in (0, 242):
            states = iter([initial, 242])
            actions = []

            def ask(command):
                actions.append(command)
                return f'window top={next(states)}' if command == 'state' else 'ok'

            checks = {}
            mac.scroll(ask, checks)
            self.assertEqual(checks['scroll'], bool(initial))
            self.assertEqual(checks.get('Page Down'), True if not initial else None)
            self.assertEqual(any(a.startswith('key ') for a in actions), not initial)


if __name__ == '__main__':
    unittest.main()
