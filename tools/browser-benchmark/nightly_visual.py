"""Recheck the frozen static rendering panel with Browse's offline rasterizer."""

import argparse
import asyncio
import csv
import hashlib
from pathlib import Path
import struct

FRAME = 800 * 600 * 3


def score(first, second, relation):
    if len(first) != FRAME or len(second) != FRAME:
        raise ValueError('Missing RGB frame')
    if first == second and first == first[:3] * (FRAME // 3):
        return 'INCONCLUSIVE'
    return 'PASS' if (first == second) == (relation == 'match') else 'FAIL'


def document(root, name, checksum):
    path = (root / name).resolve()
    if (
        not path.is_relative_to(root)
        or not path.is_file()
        or path.stat().st_size > 2 << 20
    ):
        raise ValueError(f'Invalid fixture {name}')
    body = path.read_bytes()
    if hashlib.sha256(body).hexdigest() != checksum:
        raise ValueError(f'Changed fixture {name}')
    return struct.pack('>BI', path.suffix in ('.xht', '.xhtml'), len(body)) + body


async def frame(proc, data):
    proc.stdin.write(data)
    await proc.stdin.drain()
    (size,) = struct.unpack('>I', await proc.stdout.readexactly(4))
    if size != FRAME:
        raise ValueError('Invalid frame length')
    return await proc.stdout.readexactly(size)


async def run(root, binary, files, dest, limit):
    with files.open() as f:
        cases = list(csv.reader(f, delimiter='\t'))
    if len(cases) != 13550 or len({r[0] for r in cases}) != len(cases):
        raise ValueError('Wrong static panel')
    queue = iter(cases[:limit])
    results = {}

    async def worker():
        proc = None
        try:
            for test, ref, relation, left, right in queue:
                if relation not in ('match', 'mismatch'):
                    raise ValueError('Unknown reference relation')
                pair = document(root, test, left), document(root, ref, right)
                if proc is None:
                    proc = await asyncio.create_subprocess_exec(
                        binary,
                        stdin=asyncio.subprocess.PIPE,
                        stdout=asyncio.subprocess.PIPE,
                    )
                try:
                    a = await asyncio.wait_for(frame(proc, pair[0]), timeout=12)
                    b = await asyncio.wait_for(frame(proc, pair[1]), timeout=12)
                    results[test] = score(a, b, relation)
                except (
                    asyncio.TimeoutError,
                    asyncio.IncompleteReadError,
                    ConnectionError,
                    ValueError,
                ) as exc:
                    if isinstance(exc, asyncio.TimeoutError):
                        results[test] = 'TIMEOUT'
                    elif isinstance(exc, ValueError):
                        results[test] = 'FAIL'
                    else:
                        results[test] = 'CRASH'
                    if proc.returncode is None:
                        proc.kill()
                    await proc.wait()
                    proc = None
        finally:
            if proc is not None:
                proc.stdin.close()
                await asyncio.wait_for(proc.wait(), timeout=12)

    await asyncio.gather(worker(), worker())
    with dest.open('x', newline='') as f:
        writer = csv.writer(f, delimiter='\t')
        writer.writerow(['test', 'status'])
        writer.writerows(sorted(results.items()))


if __name__ == '__main__':
    parser = argparse.ArgumentParser(description=__doc__)
    for arg in ('root', 'binary', 'files', 'dest'):
        parser.add_argument(arg, type=Path)
    parser.add_argument('--limit', type=int)
    opts = parser.parse_args()
    asyncio.run(
        run(opts.root.resolve(), opts.binary, opts.files, opts.dest, opts.limit)
    )
