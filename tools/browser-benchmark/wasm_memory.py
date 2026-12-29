"""Compare standard and standalone Memory builds outside the main WPT score."""
import argparse
import csv
import hashlib
import json
from pathlib import Path
import subprocess

import wpt

BYTE_STREAMS = 'streams/readable-byte-streams/non-transferable-buffers.any.html'
MEMORY = 'wasm/jsapi/memory'
PROBE = """<!doctype html><script>
console.log('memory-probe ' + [typeof WebAssembly, typeof globalThis.WebAssembly?.Memory,
    typeof globalThis.WebAssembly?.instantiate].join(','));
</script>"""


def check_mode(engine, probe, expected):
    result = subprocess.run([engine, 'page', probe], capture_output=True, text=True, check=True)
    if 'console: memory-probe ' + expected not in result.stderr.splitlines():
        raise ValueError(f'Unexpected WebAssembly exposure for {engine}: {result.stderr}')


def measure(engine, root, out, mode, cases):
    report = out / (mode + '.tsv')
    with (out / (mode + '.log')).open('w') as log:
        subprocess.run([engine, 'wpt', '--suite', root, '--jobs', '1',
                        '--report', report, '--list-failures', out / (mode + '.fail'),
                        *cases], stdout=log, stderr=subprocess.STDOUT, check=True)
    with report.open() as f:
        rows = list(csv.DictReader(f, delimiter='\t'))
    if len(rows) != len(cases) or {r['url'] for r in rows} != {'/' + c for c in cases}:
        raise ValueError(f'Incomplete case set for {mode}')
    results = {}
    for row in rows:
        counts = int(row['passed']), int(row['total'])
        results[row['url']] = [wpt.verdict(row['status'], *counts), *counts]
    print(mode, BYTE_STREAMS, *results['/' + BYTE_STREAMS], flush=True)
    return dict(engine_sha256=hashlib.sha256(engine.read_bytes()).hexdigest(), results=results)


def run(args):
    root = args.wpt.resolve()
    wpt.checkout(root, directories=['streams/readable-byte-streams', MEMORY, 'resources'])
    for script in ('wasm/jsapi/assertions.js', 'wasm/jsapi/wasm-module-builder.js',
                   MEMORY + '/assertions.js'):
        if not (root / script).is_file():
            raise ValueError('Missing WPT dependency ' + script)
    cases = [BYTE_STREAMS, *(str(p.relative_to(root).with_suffix('.html'))
                             for p in sorted((root / MEMORY).glob('*.any.js')))]
    if len(cases) != 12:
        raise ValueError('Expected all 11 Memory files from the pinned WPT revision')
    args.out.mkdir(parents=True, exist_ok=False)
    probe = args.out / 'exposure.html'
    probe.write_text(PROBE)
    standard, memory = args.engine.resolve(), args.memory_engine.resolve()
    check_mode(standard, probe, 'undefined,undefined,undefined')
    check_mode(memory, probe, 'object,function,undefined')
    result = dict(revision=wpt.REVISION,
                  qualification='Standalone wasm32 Memory only. No module execution. Excluded from standard scores.',
                  standard=measure(standard, root, args.out, 'standard', cases),
                  memory_only=measure(memory, root, args.out, 'memory-only', cases))
    (args.out / 'qualification.json').write_text(json.dumps(result, indent=2) + '\n')


if __name__ == '__main__':
    parser = argparse.ArgumentParser(description=__doc__)
    for key in ('engine', 'memory-engine', 'wpt', 'out'):
        parser.add_argument('--' + key, type=Path, required=True)
    run(parser.parse_args())
