"""Run the upstream testharness manifest on page-check, track every other type separately.

This is an engine diagnostic. The worker uses its own clock, networking and input
model. Never upload this as a wptrunner browser result.
"""

import argparse
import asyncio
import collections
import gzip
import hashlib
import json
from pathlib import Path
import re
import sys
import time
import tarfile

import wpt_core as wpt


def inventory(root):
    sys.path.insert(0, str(root / 'tools'))
    import localpaths  # noqa: F401
    from manifest import manifest

    data = manifest.load(str(root), str(root / 'MANIFEST.json'))
    if not data:
        raise ValueError('Build MANIFEST.json with ./wpt manifest --no-download')
    for kind, path, items in data.itertypes():
        if kind in ('support', 'spec'):
            continue
        for item in items:
            yield kind, item.id, getattr(item, 'timeout', None) == 'long'


def plan(items):
    result = collections.defaultdict(dict)
    for kind, url, long_timeout in items:
        if url in result[kind]:
            raise ValueError(f'Duplicate {kind} URL {url}')
        if kind in ('testharness', 'test262') and (
            not url.startswith('/')
            or url.startswith('//')
            or set(url).intersection('\r\n\t\0')
            or '..' in url.partition('?')[0].split('/')
        ):
            raise ValueError(f'Invalid worker URL {url!r}')
        result[kind][url] = 60 if long_timeout else 10
    if not result.get('testharness'):
        raise ValueError('No testharness URLs')
    return result


STATUS = {
    0: 'OK',
    1: 'ERROR',
    2: 'TIMEOUT',
    3: 'PRECONDITION',
    5: 'CRASH',
    6: 'HANG',
    7: 'STOPPED',
    8: 'NO REPORT',
    9: 'MISSING',
}


def decode(line):
    # tools/page-check/src/run.rs Outcome::write escapes newlines and backslashes.
    text = re.sub(
        r'\\([nr\\])',
        lambda m: {'n': '\n', 'r': '\r', '\\': '\\'}[m[1]],
        line.decode().rstrip('\r\n'),
    )
    head, *rows = text.split('\x1e')
    status, message = head.split('\x1f', 1)
    tests = []
    for raw in rows:
        code, name, _ = raw.split('\x1f', 2)
        tests.append([name, int(code)])
    return STATUS[int(status)], message[:240], tests


def verdict(row):
    if row is None:
        return 'UNRUN'
    return wpt.verdict(row['status'], sum(code == 0 for _, code in row['tests']), len(row['tests']))


def digest(path):
    with path.open('rb') as f:
        result = hashlib.sha256()
        for chunk in iter(lambda: f.read(1024 * 1024), b''):
            result.update(chunk)
        return result.hexdigest()


def ordered(urls):
    return sorted(urls, key=lambda s: hashlib.sha256(s.encode()).digest())


async def run_chunk(args, urls, timeout, target):
    async def worker(todo, log):
        process = None
        try:
            for url in todo:
                if not process:
                    process = await asyncio.create_subprocess_exec(
                        str(args.engine.resolve()),
                        'worker',
                        '--suite',
                        str(args.suite.resolve()),
                        '--server',
                        args.server,
                        '--time-limit',
                        str(timeout),
                        stdin=asyncio.subprocess.PIPE,
                        stdout=asyncio.subprocess.PIPE,
                        limit=32 * 1024 * 1024,
                    )
                start = time.monotonic()
                try:
                    process.stdin.write(url.encode() + b'\n')
                    await process.stdin.drain()
                    line = await asyncio.wait_for(process.stdout.readline(), timeout + 15)
                    if not line:
                        raise BrokenPipeError()
                    status, message, tests = decode(line)
                except (asyncio.TimeoutError, ConnectionError, ValueError, KeyError) as exc:
                    status = (
                        'HANG'
                        if isinstance(exc, asyncio.TimeoutError)
                        else 'CRASH'
                        if isinstance(exc, ConnectionError)
                        else 'BAD RECORD'
                    )
                    if process.returncode is None:
                        try:
                            process.kill()
                        except ProcessLookupError:
                            pass
                    message = f'{type(exc).__name__}, exit {await process.wait()}'
                    process = None
                    tests = []
                row = dict(
                    url=url,
                    status=status,
                    message=message,
                    tests=tests,
                    ms=round((time.monotonic() - start) * 1000),
                )
                log.write(json.dumps(row, separators=(',', ':')) + '\n')
        finally:
            if process and process.returncode is None:
                process.stdin.close()
                await process.wait()

    tmp = target.with_suffix('.partial')
    with gzip.open(tmp, 'wt', compresslevel=2) as log:
        todo = iter(urls)
        await asyncio.gather(*(worker(todo, log) for _ in range(args.jobs)))
    if set(load(tmp)) != set(urls):
        raise ValueError(f'Incomplete shard {tmp}')
    tmp.replace(target)


def load(path):
    with gzip.open(path, 'rt') as f:
        rows = [json.loads(line) for line in f]
    results = {r['url']: r for r in rows}
    if len(results) != len(rows):
        raise ValueError(f'Duplicate results in {path}')
    return results


def check_revision(root, archive):
    if not archive:
        if not (root / '.git').exists() or wpt.git(root, 'rev-parse', 'HEAD') != wpt.REVISION:
            raise ValueError('Expected pinned WPT revision')
        if wpt.git(root, 'status', '--porcelain', '--untracked-files=no') or any(
            s.startswith('S ') for s in wpt.git(root, 'ls-files', '-t').splitlines()
        ):
            raise ValueError('Use a clean full WPT tree')
        return
    with tarfile.open(archive, 'r|gz') as source:
        if source.pax_headers.get('comment') != wpt.REVISION:
            raise ValueError('Archive revision mismatch')
        for entry in source:
            if not entry.isfile():
                continue
            path = root / Path(entry.name).relative_to('wpt-' + wpt.REVISION)
            if path.read_bytes() != source.extractfile(entry).read():
                raise ValueError(f'Different file {path}')


def run(args):
    check_revision(args.suite, args.archive)
    root = args.out
    root.mkdir(exist_ok=True, parents=True)
    meta = dict(
        engine=digest(args.engine),
        manifest=digest(args.suite / 'MANIFEST.json'),
        runner=digest(Path(__file__)),
        server=args.server,
        jobs=args.jobs,
        shard=args.shard,
        revision=wpt.REVISION,
    )
    record = root / 'metadata.json'
    if record.exists() and json.loads(record.read_text()) != meta:
        raise ValueError('Changed inputs. Use a fresh output folder')
    record.write_text(json.dumps(meta, indent=2))
    cases = plan(inventory(args.suite))
    tmp = root / 'inventory.partial'
    with gzip.open(tmp, 'wt') as f:
        json.dump(cases, f, sort_keys=True)
    tmp.replace(root / 'inventory.json.gz')
    print({k: len(v) for k, v in cases.items()}, flush=True)
    tests = cases['testharness']
    count = 0
    for timeout in [10, 60]:
        urls = ordered(u for u, t in tests.items() if t == timeout)
        for pos in range(0, len(urls), args.shard):
            target = root / f'shard-{timeout}-{pos:06}.jsonl.gz'
            batch = urls[pos : pos + args.shard]
            if target.exists():
                if set(load(target)) != set(batch):
                    raise ValueError(f'Wrong URLs in {target}')
            else:
                if args.temperature:
                    while int(args.temperature.read_text()) > 75000:
                        time.sleep(5)
                asyncio.run(run_chunk(args, batch, timeout, target))
            rows = load(target)
            count += len(rows)
            stats = collections.Counter(map(verdict, rows.values()))
            print(
                time.strftime('%H:%M:%S'), count, len(tests), target.name, dict(stats), flush=True
            )
            if (
                len(batch) >= 20
                and sum(stats[k] for k in ('CRASH', 'BAD RECORD', 'MISSING')) >= len(batch) * 0.9
            ):
                raise ValueError('Check worker or suite before continuing')
            if args.stop_after and count >= args.stop_after:
                return


if __name__ == '__main__':
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument('suite', type=Path)
    p.add_argument('engine', type=Path)
    p.add_argument('out', type=Path)
    p.add_argument('--archive', type=Path)
    p.add_argument('--server', default='127.0.0.1:8000')
    p.add_argument('--jobs', type=int, default=4)
    p.add_argument('--shard', type=int, default=256)
    p.add_argument('--stop-after', type=int)
    p.add_argument('--temperature', type=Path)
    args = p.parse_args()
    if min(args.shard, args.jobs) < 1:
        p.error('Expected positive jobs and shard size')
    run(args)
