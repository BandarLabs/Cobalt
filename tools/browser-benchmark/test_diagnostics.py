"""Check the separation of reader-budget results from diagnostic reruns."""
from contextlib import nullcontext
import json
from pathlib import Path
import tempfile
from types import SimpleNamespace
import unittest
from unittest.mock import patch

import diagnostics


class Diagnostics(unittest.TestCase):
    def run_cases(self, root, standard_only=False, omit=False):
        engine = root / 'engine'
        engine.write_bytes(b'example')
        args = SimpleNamespace(engine=engine, out=root / 'output', wpt=root,
                               jobs=2, standard_only=standard_only)

        def fake_engine(command, **kwargs):
            paths = [value for value in command if isinstance(value, str)
                     and value.endswith(('.html', '.htm'))]
            extended = '--wpt-memory' in command or '--wpt-script-seconds' in command
            if standard_only:
                self.assertFalse(extended)
            report = command[command.index('--report') + 1]
            with report.open('w') as f:
                f.write('url\tstatus\tpassed\ttotal\n')
                for path in paths[1 if omit else 0:]:
                    result = 'OK\t1\t1' if extended else 'TIMEOUT\t0\t0'
                    f.write(f'/{path}\t{result}\n')

        with patch('diagnostics.wpt.checkout'), patch('diagnostics.network.server',
                    return_value=nullcontext('127.0.0.1:8000')), patch(
                    'diagnostics.subprocess.run', side_effect=fake_engine):
            diagnostics.run(args)
        return json.loads((args.out / 'diagnostics.json').read_text())

    def test_a_diagnostic_pass_keeps_the_standard_timeout(self):
        with tempfile.TemporaryDirectory() as tmp:
            report = self.run_cases(Path(tmp))
        normal = {url: row for run in report['standard'].values() for url, row in run['results'].items()}
        self.assertEqual(len(normal), 40)
        for run in report['diagnostic'].values():
            self.assertTrue(run['budget'])
            self.assertEqual(run['jobs'], 1)
            for url, row in run['results'].items():
                self.assertEqual(row[0], 'PASS')
                self.assertEqual(normal[url][0], 'TIMEOUT')

    def test_old_binary_uses_no_overrides(self):
        with tempfile.TemporaryDirectory() as tmp:
            result = self.run_cases(Path(tmp), standard_only=True)
        self.assertEqual(result['diagnostic'], {})

    def test_missing_case_fails_run(self):
        with tempfile.TemporaryDirectory() as tmp, self.assertRaises(ValueError):
            self.run_cases(Path(tmp), omit=True)

    def test_dom_helpers_are_required_even_when_range_directory_exists(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            (root / 'dom/ranges').mkdir(parents=True)
            with self.assertRaisesRegex(ValueError, 'dom/common.js'):
                diagnostics.wpt.check_resources(root, ['dom/ranges'])
            (root / 'dom/common.js').touch()
            diagnostics.wpt.check_resources(root, ['dom/ranges'])


class StandaloneMemory(unittest.TestCase):
    def test_wrong_build_cannot_be_published_as_standard(self):
        import wasm_memory
        stderr = 'console: memory-probe object,function,undefined\n'
        with patch('wasm_memory.subprocess.run', return_value=SimpleNamespace(stderr=stderr)):
            with self.assertRaisesRegex(ValueError, 'Unexpected WebAssembly'):
                wasm_memory.check_mode('engine', 'probe', 'undefined,undefined,undefined')
            wasm_memory.check_mode('engine', 'probe', 'object,function,undefined')

    def test_missing_memory_files_cannot_disappear_from_the_score(self):
        import wasm_memory
        with tempfile.TemporaryDirectory() as tmp, patch('wasm_memory.subprocess.run'):
            root = Path(tmp)
            (root / 'standard.tsv').write_text('url\tstatus\tpassed\ttotal\n'
                                                '/a.any.html\tOK\t1\t1\n')
            with self.assertRaisesRegex(ValueError, 'Incomplete case set'):
                wasm_memory.measure(root / 'engine', root, root, 'standard',
                                    ['a.any.html', 'b.any.html'])
