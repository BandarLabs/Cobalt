"""Run Fetch and XHR twice, with and without WPT's dynamic HTTP handlers."""
from contextlib import contextmanager
import csv
import errno
from http.client import HTTPConnection
import json
import logging
import os
from pathlib import Path
import sys

import wpt

PATHS = ['fetch/api', 'xhr']
ROOTS = ['fetch', 'xhr', 'common', 'resources', 'images', 'fonts', 'interfaces',
         'html/semantics/forms/form-submission-0/resources',
         'html/dom/documents/resource-metadata-management/support',
         'tools/wptserve', 'tools/wpt', 'tools/serve']


def probe(port, virtual_port=8000):
    for path, method, status in [('/xhr/resources/content.py', 'POST', 200),
                                 ('/fetch/api/resources/status.py?code=201&content=probe', 'GET', 201)]:
        connection = HTTPConnection('127.0.0.1', port, timeout=10)
        try:
            connection.request(method, path, b'probe' if method == 'POST' else None,
                               headers={'Host':f'web-platform.test:{virtual_port}'})
            reply = connection.getresponse()
            if (reply.status != status or reply.read() != b'probe'
                    or reply.getheader('X-Request-Method') != method):
                raise RuntimeError('WPT handler probe failed for ' + path)
        finally:
            connection.close()


@contextmanager
def server(root):
    # Only the pinned checkout supplies handler code. The reader's WPT
    # transport preserves the virtual Host and maps 8001 to the next port.
    old_path = sys.path.copy()
    old_stash = os.environ.get('WPT_STASH_CONFIG')
    sys.path[:0] = [str(root/'tools/wptserve'), str(root)]
    try:
        import wptserve
        from wptserve.config import ConfigBuilder
        from wptserve.stash import StashServer
        if not Path(wptserve.__file__).resolve().is_relative_to(root/'tools/wptserve'):
            raise ValueError('Unexpected wptserve installation')
        with ConfigBuilder(logging.getLogger(), browser_host='web-platform.test',
                           subdomains={'www','www1','www2'}, ports={'http':[8000,8001]}) as config, StashServer():
            def bind(port):
                return wptserve.WebTestHttpd(host='127.0.0.1', port=port, doc_root=str(root), config=config)

            # Bind both sockets before running a test. Never leave the second
            # origin pointing at an unowned local port. Keep page-check's
            # existing --server protocol so old binaries can be replayed.
            for _ in range(16):
                http = bind(0)
                if http.port == 65535:
                    http.httpd.server_close()
                    continue
                try:
                    second = bind(http.port + 1)
                except OSError as exc:
                    http.httpd.server_close()
                    if exc.errno != errno.EADDRINUSE:
                        raise
                else:
                    break
            else:
                raise RuntimeError('No adjacent loopback ports for the two WPT origins')
            try:
                http.start()
                second.start()
                probe(http.port)
                probe(second.port, 8001)
                yield '127.0.0.1:' + str(http.port)
                probe(http.port)
                probe(second.port, 8001)
            finally:
                for listener in (second, http):
                    if listener.started:
                        listener.stop()
                    else:
                        listener.httpd.server_close()
    finally:
        sys.path[:] = old_path
        if old_stash is None:
            os.environ.pop('WPT_STASH_CONFIG', None)
        else:
            os.environ['WPT_STASH_CONFIG'] = old_stash


def compare(out):
    offline, dynamic = (wpt.local(out / name) for name in ('offline', 'dynamic'))
    if offline.keys() != dynamic.keys():
        raise ValueError('Different URL sets in the two network runs')
    totals = {}
    with (out/'network.tsv').open('w') as f:
        table = csv.writer(f, delimiter='\t', lineterminator='\n')
        table.writerow(['url','offline','passed','total','dynamic','passed_dynamic','total_dynamic'])
        for path in PATHS:
            urls = sorted(u for u in offline if u.startswith('/' + path + '/'))
            if not urls:
                raise ValueError('Missing ' + path)
            wins = {u for u in urls if offline[u][0] == 'PASS'}
            live = {u for u in urls if dynamic[u][0] == 'PASS'}
            totals[path] = dict(total=len(urls), offline=len(wins), dynamic=len(live),
                                gained=len(live-wins), lost=len(wins-live))
            for url in urls:
                table.writerow([url, *offline[url], *dynamic[url]])
    result = dict(revision=wpt.REVISION, areas=totals)
    (out/'network.json').write_text(json.dumps(result, indent=2) + '\n')
    print(totals, flush=True)


def run(engine, root, out, jobs):
    wpt.checkout(root, directories=ROOTS)
    for name in ('offline', 'dynamic'):
        (out/name).mkdir(exist_ok=True)
    wpt.run(engine, root, out/'offline', jobs, areas=PATHS)
    with server(root) as address:
        wpt.run(engine, root, out/'dynamic', jobs, address, areas=PATHS)
    compare(out)
