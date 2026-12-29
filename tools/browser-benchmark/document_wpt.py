"""Run focused HTML window tests offline and with WPT's local HTTP handlers.

Use the same Python environment as bench.py network:
python document_wpt.py --engine PATH --wpt DIR --out DIR
"""
import argparse
import csv
import hashlib
import json
from pathlib import Path
import subprocess
import tempfile

import network
import wpt

SCRIPT = 'html/semantics/scripting-1/the-script-element'
IMAGE = 'html/semantics/embedded-content/the-img-element'
CASES = [
    'html/browsers/history/the-location-interface/create-script-set-location.html',
    *(f'{SCRIPT}/async_{n:03}.htm' for n in range(3, 11)),
    *(f'{SCRIPT}/moving-between-documents/after-prepare-createHTMLDocument-{result}-external-{kind}.html'
      for result in ('success', 'fetch-error', 'parse-error') for kind in ('classic', 'module')),
    *(f'{SCRIPT}/module/dynamic-import/{name}.any.js'
      for name in ('concurrent-failed-imports', 'repeated-imports')),
    'html/dom/documents/dom-tree-accessors/Document.currentScript.html',
    'html/syntax/parsing/template/creating-an-element-for-the-token/template-owner-document.html',
    *(f'{IMAGE}/decode/image-decode{suffix}.html'
      for suffix in ('', '-path-changes', '-picture', '-settlement-timing', '-with-quick-attach')),
    f'{IMAGE}/404-response-with-actual-image-data.html',
    'html/semantics/scripting-1/the-template-element/template-for/template-for-complexity.html',
]


def measure(engine, root, out, jobs, address=None):
    mode = 'dynamic' if address else 'offline'
    report = out / (mode + '.tsv')
    with (out / (mode + '.log')).open('w') as log:
        subprocess.run([engine, 'wpt', '--suite', root, '--jobs', str(jobs),
                        '--time-limit', '10', '--report', report, '--list-failures', out / (mode + '.fail'),
                        *(['--server', address] if address else []), *CASES], check=True, stdout=log)
    with report.open() as f:
        rows = list(csv.DictReader(f, delimiter='\t'))
    expected = {'/' + case.replace('.any.js', '.any.html') for case in CASES}
    if len(rows) != len(CASES) or {row['url'] for row in rows} != expected:
        raise ValueError(f'Unexpected {mode} test set')
    results = {}
    for row in rows:
        counts = int(row['passed']), int(row['total'])
        results[row['url']] = [wpt.verdict(row['status'], *counts), *counts]
    return results


def run(engine, root, out, jobs):
    # Avoid running handler code supplied by an unpinned checkout.
    paths = sorted(set(network.ROOTS + wpt.SUPPORT + [str(Path(case).parent) for case in CASES]))
    wpt.checkout(root, directories=paths)
    out.mkdir(parents=True, exist_ok=True)
    result = out / 'documents.json'
    result.unlink(missing_ok=True)
    offline = measure(engine, root, out, jobs)
    with network.server(root) as address:
        dynamic = measure(engine, root, out, jobs, address)
    result.write_text(json.dumps(dict(revision=wpt.REVISION,
        engine_sha256=hashlib.sha256(engine.read_bytes()).hexdigest(),
        offline=offline, dynamic=dynamic), indent=2) + '\n')
    for url in offline:
        print(url, *offline[url], '->', *dynamic[url])


def profile_patches(engine, root, out):
    """Independent scaling probes, never substituted for the unmodified WPT."""
    # Time fragment parsing and matching only. Markup generation, counting,
    # process start and whole-document serialization are outside the interval.
    script = """<!doctype html><body><script>
    const target = document.createElement('div'), chunks = [];
    const count = COUNT, paired = PAIRED;
    chunks.push('<main>');
    if (paired) for (let n=0; n<count; n++)
      chunks.push('<section><?start name="p'+n+'"><i></i><?end></section>');
    chunks.push('<b>.</b>'.repeat(count * 5), '</main>');
    for (let n=count-1; n>=0; n--)
      chunks.push('<template for="p'+n+'"><em>new</em></template>');
    const markup = chunks.join('');
    const start = performance.now();
    target.setHTMLUnsafe(markup);
    const elapsed = performance.now() - start;
    const found = target.querySelectorAll(paired ? 'main > section > em' : 'template').length;
    console.log('patches:' + found + ':' + elapsed);
    </script>"""
    with tempfile.TemporaryDirectory() as temp, (out / 'patch-profile.tsv').open('w') as log:
        table = csv.writer(log, delimiter='\t', lineterminator='\n')
        table.writerow(['mode','count','run','status','ms'])
        path = Path(temp) / 'fragment.html'
        for mode in ('matched', 'unmatched'):
            for n in (500, 1000, 2000, 4000, 8000):
                path.write_text(script.replace('COUNT', str(n)).replace('PAIRED', str(mode == 'matched').lower()))
                for repeat in range(1, 4):
                    status, elapsed = 'NO_RESULT', ''
                    try:
                        proc = subprocess.run([engine, 'page', '--suite', root, path], timeout=15,
                                              stdout=subprocess.DEVNULL, stderr=subprocess.PIPE, text=True)
                        for line in proc.stderr.splitlines():
                            if line.startswith('console: patches:'):
                                found, elapsed = line.removeprefix('console: patches:').split(':')
                                status = 'OK' if int(found) == n else 'WRONG_COUNT'
                            elif 'too much memory' in line:
                                status = 'MEMORY_LIMIT'
                        if proc.returncode:
                            status = 'ENGINE_ERROR'
                    except subprocess.TimeoutExpired:
                        status = 'TIMEOUT'
                    table.writerow([mode, n, repeat, status, elapsed])


if __name__ == '__main__':
    parser = argparse.ArgumentParser(description=__doc__)
    for name in ('engine', 'wpt', 'out'):
        parser.add_argument('--' + name, type=Path, required=True)
    parser.add_argument('--jobs', type=int, default=2)
    parser.add_argument('--profile-patches', action='store_true', help='time independent fragment scaling probes')
    args = parser.parse_args()
    if args.jobs < 1:
        parser.error('Positive jobs required')
    run(args.engine.resolve(), args.wpt.resolve(), args.out.resolve(), args.jobs)
    if args.profile_patches:
        profile_patches(args.engine.resolve(), args.wpt.resolve(), args.out.resolve())
