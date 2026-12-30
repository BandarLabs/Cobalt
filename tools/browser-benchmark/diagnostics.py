"""Repeat the focused engine checks with the network suite's Python environment.

python tools/browser-benchmark/diagnostics.py --engine PATH --wpt DIR --out DIR
Use --standard-only when replaying a binary without diagnostic budget flags.
No expanded-budget result is counted in the standard report or dashboard.
"""
import argparse
import csv
import hashlib
import json
from pathlib import Path
import subprocess

import network
import wpt

INPUTS = 'html/semantics/forms/the-input-element'
PATCH = 'html/semantics/scripting-1/the-template-element/template-for/template-for-complexity.html'
XHR = 'xhr/sync-no-timeout.any.html'
STORAGE = 'webstorage/localstorage-cross-origin-iframe.https.window.html'
LARGE = [
    'html/semantics/forms/the-select-element/options-length-too-large.html',
    'custom-elements/form-associated/ElementInternals-target-element-is-held-strongly.html',
]
LONG = [
    *(f'dom/nodes/NodeList-static-length-getter-tampered-{prefix}{i}.html'
      for prefix in ('', 'indexOf-') for i in (1, 2, 3)),
    *(f'dom/ranges/Range-{n}.html' for n in ('compareBoundaryPoints', 'insertNode', 'surroundContents')),
]
CONTROLS = [
    'dom/nodes/moveBefore/iframe-document-preserve.window.html',
    'custom-elements/registries/scoped-registry-define-upgrade-order.html',
    'shadow-dom/focus/blur-on-shadow-host-delegatesFocus.html',
    *(f'shadow-dom/untriaged/events/retargeting-{kind}/test-{i:03}.html'
      for kind in ('focus-events', 'relatedtarget') for i in (1, 2, 3)),
    *(f'{INPUTS}/{name}.html' for name in (
        'radio-disconnected-group-owner', 'checkable-active-onblur', 'checkable-active-onblur-with-click')),
    'streams/readable-byte-streams/non-transferable-buffers.any.html',
]
NETWORK = [
    'url/percent-encoding.window.html',
    'fetch/api/basic/conditional-get.any.html',
    *(f'fetch/api/request/request-cache-{mode}.any.html'
      for mode in ('only-if-cached', 'force-cache', 'reload')),
    *(f'fetch/api/cors/cors-{n}.any.html' for n in (
        'expose-star.sub', 'cookies-redirect', 'redirect-credentials',
        'redirect-preflight', 'preflight-cache-tainted')),
    'xhr/cors-expose-star.sub.any.html',
    'xhr/formdata.html', 'xhr/responsexml-document-properties.htm', XHR,
]
ROOTS = sorted(set(network.ROOTS + wpt.SUPPORT + [
    'dom/nodes', 'dom/ranges', 'custom-elements', 'shadow-dom', INPUTS,
    'html/semantics/forms/the-select-element', str(Path(PATCH).parent),
    'streams/readable-byte-streams', 'webstorage', 'url',
]))


def run(args):
    wpt.checkout(args.wpt, directories=ROOTS)
    args.out.mkdir(parents=True, exist_ok=False)
    report = dict(revision=wpt.REVISION, engine_sha256=hashlib.sha256(args.engine.read_bytes()).hexdigest(),
                  standard={}, diagnostic={})

    def check(name, cases, server=None, secure=False, budget=()):
        output = args.out / (name + '.tsv')
        jobs = 1 if budget else args.jobs
        command = [args.engine.resolve(), 'wpt', '--suite', args.wpt.resolve(),
                   '--jobs', str(jobs), '--time-limit', '120',
                   '--report', output, '--list-failures', args.out / (name + '.fail'),
                   *(['--https'] if secure else []), *(['--server', server] if server else []),
                   *budget, *cases]
        with (args.out / (name + '.log')).open('w') as log:
            subprocess.run(command, stdout=log, stderr=subprocess.STDOUT, check=True)
        with output.open() as f:
            rows = list(csv.DictReader(f, delimiter='\t'))
        if len(rows) != len(cases) or {r['url'] for r in rows} != {'/' + c for c in cases}:
            raise ValueError(f'Incomplete or unexpected test set for {name}')
        results = {}
        for row in rows:
            counts = int(row['passed']), int(row['total'])
            results[row['url']] = [wpt.verdict(row['status'], *counts), *counts]
        group = report['diagnostic' if budget else 'standard']
        group[name] = dict(budget=budget, jobs=jobs, timeout_seconds=120,
                           server=bool(server), results=results)
        print(name, sum(v[0] == 'PASS' for v in results.values()), '/', len(rows), flush=True)

    check('controls', CONTROLS + LARGE + [PATCH] + LONG)
    with network.server(args.wpt.resolve()) as address:
        check('dynamic', NETWORK, address)
        check('storage', [STORAGE], address, secure=True)
        if not args.standard_only:
            check('extended-xhr', [XHR], address, budget=['--wpt-script-seconds', '30'])
    if not args.standard_only:
        check('extended-memory', LARGE, budget=['--wpt-memory', '384'])
        check('extended-template', [PATCH], budget=['--wpt-memory', '512'])
        check('extended-time', LONG, budget=['--wpt-script-seconds', '90'])
    (args.out / 'diagnostics.json').write_text(json.dumps(report, indent=2) + '\n')


if __name__ == '__main__':
    parser = argparse.ArgumentParser(description=__doc__)
    for key in ('engine', 'wpt', 'out'):
        parser.add_argument('--' + key, type=Path, required=True)
    parser.add_argument('--jobs', type=int, default=2)
    parser.add_argument('--standard-only', action='store_true')
    options = parser.parse_args()
    if options.jobs < 1:
        parser.error('--jobs must be positive')
    run(options)
