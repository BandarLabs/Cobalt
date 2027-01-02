"""Recheck the frozen static rendering panel with Browse's offline rasterizer."""

import argparse
import asyncio
import csv
import gzip
import hashlib
import zlib
from pathlib import Path
import struct

FRAME = 800 * 600 * 3


def score(first, second, relation):
    if len(first) != FRAME or len(second) != FRAME:
        raise ValueError('Missing RGB frame')
    if first == second and first == first[:3] * (FRAME // 3):
        return 'INCONCLUSIVE'
    return 'PASS' if (first == second) == (relation == 'match') else 'FAIL'


def snapshot(path, actual, expected):
    """Lossless contact sheet. Actual, reference and a high-contrast pixel mask."""

    def chunk(name, data):
        return (
            struct.pack('>I', len(data))
            + name
            + data
            + struct.pack('>I', zlib.crc32(name + data))
        )

    if len(actual) != FRAME or len(expected) != FRAME:
        raise ValueError('Missing preview frame')
    body = bytearray()
    width = 800 * 3
    for start in range(0, FRAME, width):
        row = actual[start : start + width]
        ref = expected[start : start + width]
        body.extend(b'\0' + row + ref)
        if row == ref:
            body.extend(bytes(width))
        else:
            for i in range(0, width, 3):
                body.extend(
                    b'\xff\xff\xff' if row[i : i + 3] != ref[i : i + 3] else b'\0\0\0'
                )
    header = struct.pack('>IIBBBBB', 2400, 600, 8, 2, 0, 0, 0)
    path.write_bytes(
        b'\x89PNG\r\n\x1a\n'
        + chunk(b'IHDR', header)
        + chunk(b'IDAT', zlib.compress(body, 2))
        + chunk(b'IEND', b'')
    )


class Frames:
    """Track pixel changes even when test and reference both change in the same way."""

    def __init__(self, folder, previous):
        self.folder = folder
        self.rows = {}
        self.previous = {}
        self.old_status = {}
        self.captures = []
        if previous and (previous / 'visual.tsv').is_file():
            with (previous / 'visual.tsv').open() as f:
                self.old_status = {
                    r['test']: r['status'] for r in csv.DictReader(f, delimiter='\t')
                }
            if (previous / 'pixels.tsv.gz').is_file():
                with gzip.open(previous / 'pixels.tsv.gz', 'rt') as f:
                    self.previous = {
                        r[0]: tuple(r[1:]) for r in csv.reader(f, delimiter='\t')
                    }

    def add(self, test, relation, status, a, b):
        self.rows[test] = (hashlib.sha256(a).hexdigest(), hashlib.sha256(b).hexdigest())
        if status != 'FAIL' or len(self.captures) >= 8:
            return
        if self.old_status and self.old_status.get(test) != 'PASS':
            return
        name = f'visual-{len(self.captures) + 1:02}.png'
        snapshot(self.folder / name, a, b)
        self.captures.append((test, relation, name))

    def save(self):
        with gzip.open(self.folder / 'pixels.tsv.gz', 'wt', newline='') as f:
            writer = csv.writer(f, delimiter='\t')
            writer.writerows((name, *v) for name, v in sorted(self.rows.items()))
        with (self.folder / 'pixel-changes.tsv').open('w', newline='') as f:
            writer = csv.writer(f, delimiter='\t')
            writer.writerow(['test', 'test_changed', 'reference_changed'])
            for name in sorted(self.rows.keys() & self.previous.keys()):
                old, new = self.previous[name], self.rows[name]
                if old != new:
                    writer.writerow(
                        [name, int(old[0] != new[0]), int(old[1] != new[1])]
                    )
        with (self.folder / 'captures.tsv').open('w', newline='') as f:
            writer = csv.writer(f, delimiter='\t')
            writer.writerow(['test', 'relation', 'image'])
            writer.writerows(self.captures)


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


async def run(root, binary, files, dest, limit, frames=None):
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
                    if frames:
                        frames.add(test, relation, results[test], a, b)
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
    if frames:
        frames.save()
    with dest.open('x', newline='') as f:
        writer = csv.writer(f, delimiter='\t')
        writer.writerow(['test', 'status'])
        writer.writerows(sorted(results.items()))


if __name__ == '__main__':
    parser = argparse.ArgumentParser(description=__doc__)
    for arg in ('root', 'binary', 'files', 'dest'):
        parser.add_argument(arg, type=Path)
    parser.add_argument('--limit', type=int)
    parser.add_argument('--previous', type=Path)
    opts = parser.parse_args()
    asyncio.run(
        run(
            opts.root.resolve(),
            opts.binary,
            opts.files,
            opts.dest,
            opts.limit,
            Frames(opts.dest.parent, opts.previous),
        )
    )
