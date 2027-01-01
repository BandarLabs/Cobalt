"""Run the manifest's Test262 URLs with upstream WPT-generated wrapper pages."""

import argparse
import asyncio
import collections
import gzip
import http.client
import json
from pathlib import Path
import tempfile
import time

import wpt_manifest as runner


def fetch(server, url):
    # page-check reads its top-level HTML from disk. Request the exact page
    # from the same loopback wptserve used for the nested test and its assets.
    if not url.startswith('/') or '..' in url.split('/') or '?' in url or '#' in url:
        raise ValueError(url)
    conn = http.client.HTTPConnection(server, timeout=15)
    try:
        conn.request('GET', url, headers={'Host': 'web-platform.test:8000'})
        response = conn.getresponse()
        body = response.read()
        if (
            response.status != 200
            or b'/resources/testharnessreport.js' not in body
            or b'test262-iframe' not in body
        ):
            raise ValueError(f'Unexpected WPT wrapper at {url}, HTTP {response.status}')
        return body
    finally:
        conn.close()


def main(args):
    parent = args.out
    meta = json.loads((parent / 'metadata.json').read_text())
    suite = args.suite.resolve()
    if (
        meta['engine'] != runner.digest(args.engine)
        or meta['manifest'] != runner.digest(suite / 'MANIFEST.json')
        or meta['runner'] != runner.digest(Path(runner.__file__))
        or meta['server'] != args.server
        or meta['revision'] != runner.wpt.REVISION
    ):
        raise ValueError('Input mismatch with testharness run')
    runner.check_revision(suite, args.archive)
    with gzip.open(parent / 'inventory.json.gz') as f:
        urls = json.load(f)['test262']
    root = parent / 'test262'
    root.mkdir(exist_ok=True)
    meta.update(wrapper=runner.digest(Path(__file__)), jobs=args.jobs)
    record = root / 'metadata.json'
    if record.exists() and json.loads(record.read_text()) != meta:
        raise ValueError('Changed Test262 inputs')
    record.write_text(json.dumps(meta, indent=2))
    count = 0
    with tempfile.TemporaryDirectory() as tmp:
        args.suite = Path(tmp)
        for name in ('resources', 'third_party/test262/harness'):
            dest = args.suite / name
            dest.parent.mkdir(exist_ok=True, parents=True)
            dest.symlink_to(suite / name, target_is_directory=True)

        async def execute(batch, timeout, target):
            for url in batch:
                path = args.suite / url[1:]
                path.parent.mkdir(parents=True, exist_ok=True)
                path.write_bytes(fetch(args.server, url))
            await runner.run_chunk(args, batch, timeout, target)
            for url in batch:
                (args.suite / url[1:]).unlink()

        # The infrastructure directory includes deliberate harness failures.
        controls = [
            '/infrastructure/test262/' + u + '.test262.html'
            for u in ('basic', 'basic-failure', 'async')
        ]
        smoke = root / 'controls.jsonl.gz'
        asyncio.run(execute(controls, 10, smoke))
        results = runner.load(smoke)
        checks = [runner.verdict(results[k]) for k in controls]
        print('Test262 controls', checks, flush=True)
        if checks != ['PASS', 'FAIL', 'PASS']:
            raise ValueError('Unexpected Test262 controls')
        for timeout in [10, 60]:
            ids = runner.ordered(u for u, t in urls.items() if t == timeout)
            for pos in range(0, len(ids), meta['shard']):
                target = root / f'shard-{timeout}-{pos:06}.jsonl.gz'
                batch = ids[pos : pos + meta['shard']]
                if not target.exists():
                    if args.temperature:
                        while int(args.temperature.read_text()) > 75000:
                            time.sleep(5)
                    asyncio.run(execute(batch, timeout, target))
                rows = runner.load(target)
                if set(rows) != set(batch):
                    raise ValueError(f'Incorrect Test262 shard {target}')
                count += len(rows)
                stats = collections.Counter(map(runner.verdict, rows.values()))
                print(
                    time.strftime('%H:%M:%S'),
                    count,
                    len(urls),
                    target.name,
                    dict(stats),
                    flush=True,
                )
                if len(rows) >= 20 and stats['PASS'] == 0:
                    raise ValueError('Check Test262 infrastructure before continuing')
                if args.stop_after and count >= args.stop_after:
                    return


if __name__ == '__main__':
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument('suite', type=Path)
    p.add_argument('engine', type=Path)
    p.add_argument('out', type=Path)
    p.add_argument('--archive', type=Path)
    p.add_argument('--server', default='127.0.0.1:8000')
    p.add_argument('--jobs', type=int, default=3)
    p.add_argument('--temperature', type=Path)
    p.add_argument('--stop-after', type=int)
    args = p.parse_args()
    if args.jobs < 1:
        p.error('Expected positive job count')
    main(args)
