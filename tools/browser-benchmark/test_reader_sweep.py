import contextlib
import hashlib
import io
import json
from pathlib import Path
import subprocess
import tempfile
import unittest
from unittest.mock import patch

import reader_sweep as sweep

try:
    from PIL import Image
except ImportError:
    Image = None


@unittest.skipIf(Image is None, 'Reader captures need Pillow')
class ReaderSweep(unittest.TestCase):
    def setUp(self):
        folder = tempfile.TemporaryDirectory()
        self.addCleanup(folder.cleanup)
        root = Path(folder.name)
        self.lock, self.out = root / 'lock', root / 'trial'
        self.lock.mkdir()
        self.owner = self.lock / 'owner'
        self.owner.write_text('tester\n')
        self.args = ['--lock-dir', str(self.lock), '--lock-owner', 'tester',
                     '--device', '192.0.2.1', '--build', 'abc123', '--out', str(self.out)]
        self.header = 'screen 77 of browser, panel 80 by 120'
        self.active = False
        self.bar = '12'
        self.draft = ''
        self.battery = 65
        self.glyph = 'Reload'
        self.entered = []
        self.commands = []
        self.now = 0
        self.after = lambda: None
        for name, func in [('subprocess.run', self.command), ('time.monotonic', lambda: self.now),
                           ('time.sleep', self.advance)]:
            mock = patch('reader_sweep.' + name, side_effect=func)
            mock.start()
            self.addCleanup(mock.stop)

    def advance(self, seconds):
        self.now += seconds

    def command(self, argv, **kwargs):
        self.assertEqual(self.owner.read_text().strip(), 'tester')
        self.assertEqual(argv[0], 'kobo')
        self.commands.append(argv)
        self.assertTrue(kwargs['capture_output'])
        self.assertIn('192.0.2.1', argv)
        if argv[1] == 'shell':
            self.assertIn('pidof kobod', argv[-1])
            value = f'4.46.23852\n{self.battery}\n'
        elif argv[1] == 'shot':
            self.assertFalse(self.active)
            path = argv[argv.index('--out') + 1]
            Image.new('L', (80, 120)).save(path)
            value = ''
        elif argv[1:3] == ['dev', 'screen']:
            value = self.header + '\nTopBar 0,0,80,10 12\n'
            if self.active:
                shown = self.draft if len(self.draft) < 24 else '…' + self.draft[-20:]
                value += ('BarGlyph 0,0,10,10 32 Close keyboard\n'
                          f'Field 0,0,40,10 {self.bar}\nFieldValue 0,0,40,10 {self.bar} {shown}|\n')
            else:
                value += ('BarGlyph 0,0,10,10 31 Close browser\n'
                          f'BarGlyph 0,0,10,10 33 {self.glyph}\nPicture 0,20,80,90 9\n'
                          'QuietLink 20,20,30,10 81\n')
        else:
            self.assertEqual(argv[1:3], ['dev', 'key'])
            keys = argv[3:-2]
            if keys == ['ctrl+l']:
                self.active = True
            elif keys == ['ctrl+a']:
                self.draft = ''
            elif keys == ['enter']:
                self.entered.append(self.draft)
                self.active = False
            else:
                self.assertTrue(self.active)
                self.draft += ''.join(keys)
            value = ''
        self.after()
        return subprocess.CompletedProcess(argv, 0, value)

    def invoke(self, *ids):
        output = io.StringIO()
        with contextlib.redirect_stdout(output), contextlib.redirect_stderr(output):
            code = sweep.main([*self.args, '--ids', *map(str, ids)])
        self.assertNotIn('192.0.2.1', output.getvalue())
        self.assertNotIn('benchmark=public', output.getvalue())
        return code

    def test_observations_are_private_and_resume_on_the_same_reader(self):
        self.assertEqual(self.invoke(1, 4, 95, 97), 0)
        self.assertEqual(self.entered, [sweep.read_cases()[i]['url'] for i in (0, 3, 96)])
        self.assertEqual(self.invoke(1, 4, 95, 97), 0)
        self.assertEqual(len(self.entered), 3)
        contents = (self.out / 'pages.jsonl').read_text()
        for text in (contents, (self.out / 'run.json').read_text()):
            for value in ['192.0.2.1', 'benchmark=public', 'https://', 'tester', 'pass']:
                self.assertNotIn(value, text)
        row = json.loads(contents.splitlines()[0])
        self.assertTrue(row['has_picture'] and row['reload_available'])
        self.assertEqual(row['link_targets'], 1)
        self.assertEqual(row['sha256'], hashlib.sha256((self.out / '001.png').read_bytes()).hexdigest())
        self.args[self.args.index('abc123')] = 'def456'
        self.assertEqual(self.invoke(2), 1)
        self.assertEqual(len(self.entered), 3)

    def test_mismatched_screenshot_stops_before_further_input(self):
        self.assertEqual(self.invoke(1), 0)
        (self.out / '001.png').write_bytes(b'changed')
        self.assertEqual(self.invoke(1, 2), 1)
        self.assertEqual(len(self.entered), 1)

    def test_manual_case_and_missing_lock_send_no_commands(self):
        self.assertEqual(self.invoke(95), 0)
        self.owner.unlink()
        self.assertEqual(self.invoke(1), 1)
        self.assertFalse(self.commands)
        self.assertFalse(self.out.exists())

    def test_loss_of_lock_before_enter_stops_without_more_commands(self):
        def handoff():
            if self.draft.startswith('https'):
                self.owner.write_text('other')
        self.after = handoff
        self.assertEqual(self.invoke(1), 1)
        self.assertFalse(self.entered)
        self.assertEqual(self.owner.read_text(), 'other')

    def test_editor_must_belong_to_browse_top_bar(self):
        self.bar = '999'
        self.assertEqual(self.invoke(1), 1)
        self.assertEqual(self.draft, '')
        self.assertFalse(self.entered)

    def test_foreground_change_and_stale_input_prevent_submission(self):
        def wrong_address():
            if self.draft:
                self.draft = 'unexpected'
        self.after = wrong_address
        self.assertEqual(self.invoke(1), 1)
        self.assertFalse(self.entered)
        self.header = 'screen 77 of books, panel 80 by 120'
        self.commands.clear()
        self.assertEqual(self.invoke(1), 1)
        self.assertFalse(any('key' in command for command in self.commands))

    def test_stop_on_timeout_and_low_battery(self):
        self.glyph = 'Stop'
        self.assertEqual(self.invoke(1, 2), 1)
        row = json.loads((self.out / 'pages.jsonl').read_text())
        self.assertFalse(row['reload_available'])
        self.assertGreaterEqual(row['observed_s'], 24)
        self.battery = 17
        self.assertEqual(self.invoke(2), 1)
        self.assertEqual(len(self.entered), 1)

    def test_subprocess_error_hides_command_line(self):
        def fail():
            raise subprocess.CalledProcessError(1, ['192.0.2.1', 'benchmark=public'])
        self.after = fail
        self.assertEqual(self.invoke(97), 1)


if __name__ == '__main__':
    unittest.main()
