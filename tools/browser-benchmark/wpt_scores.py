"""Compare the pinned wpt.fyi reports by URL and exact subtest names.

Whole-report totals use LadybirdBrowser/wpt-fyi-indexer at 5acc202c71d3.
The smaller matched panel is a different metric. Neither changes how the
browser was driven. Never turn missing Smalt results into a full-suite score.
"""

import argparse
from collections import Counter
import csv
import gzip
import hashlib
import json
from pathlib import Path
import re
import subprocess
import tempfile

import wpt
from wpt_manifest import load

KINDS = (
    'testharness',
    'test262',
    'reftest',
    'crashtest',
    'wdspec',
    'print-reftest',
    'aamtest',
)


ARCHIVES = {
    'chrome': '3ff800345e773c186af7098dbc8a7a02ec5e356a7fca6c999a09e441bcd32ac7',
    'firefox': '3a8483380a7ffc8da291da2c127ae357bddb5f39e77274c20dd114e6a70222dc',
    'safari': '8f6c42cdea3808d881211181fbd37ec8b55acf4179d9ba23293643e11323fc5d',
    'ladybird': 'd7d4e6f7e6a5cf0203594c0e00493c3dffa17c7e912b60000b3058d7c08e92b7',
    'servo': '574649abf72e2e4b729a8ba5e758d46c465a67ecc0442d7f3a5f3af6ead7bacd',
}


def check_archive(path, name):
    with path.open('rb') as stream:
        digest = hashlib.sha256()
        for block in iter(lambda: stream.read(1024 * 1024), b''):
            digest.update(block)
    if digest.hexdigest() != ARCHIVES[name]:
        raise ValueError(f'Archive checksum mismatch for {name}')


def archive(run, directory):
    name = run['browser_name']
    path = directory / (str(run['id']) + '.report.json.gz')
    if path.exists():
        check_archive(path, name)
        return path
    with tempfile.NamedTemporaryFile(dir=directory, delete=False) as f:
        temp = Path(f.name)
    try:
        subprocess.run(
            [
                'curl',
                '-fsSL',
                '--retry',
                '2',
                '--max-time',
                '300',
                '-H',
                'Accept-Encoding: gzip',
                run['raw_results_url'],
                '-o',
                str(temp),
            ],
            check=True,
        )
        check_archive(temp, name)
        temp.replace(path)
    finally:
        temp.unlink(missing_ok=True)
    return path


def points(status, passes, total):
    if not 0 <= passes <= total:
        raise ValueError('Invalid subtest counts')
    return max(int(status == 'PASS'), passes), max(1, total)


def names_key(names):
    """Keep punctuation, case and whitespace. Ambiguous duplicate names are excluded."""
    if not names or not all(names) or len(set(names)) != len(names):
        return None
    return hashlib.sha256(
        json.dumps(sorted(names), ensure_ascii=True).encode()
    ).digest()


def report_rows(stream, info):
    """Read the archived reports one result at a time, including large single tests."""
    head = stream.read(65536)
    start = re.match(r'\s*\{\s*"results"\s*:\s*\[', head)
    if not start:
        raise ValueError('Expected a wpt.fyi archive beginning with results')
    buf, pos = head, start.end()
    decoder = json.JSONDecoder()
    first = True
    while True:
        if len(buf) - pos < 4096:
            buf, pos = buf[pos:] + stream.read(65536), 0
        pos = re.compile(r'\s*').match(buf, pos).end()
        if buf[pos : pos + 1] == ']':
            tail = json.loads('{"results":[]' + buf[pos + 1 :] + stream.read())
            info.update(tail['run_info'])
            return
        if not first:
            comma = re.compile(r',\s*').match(buf, pos)
            if not comma:
                raise ValueError('Missing result separator')
            pos = comma.end()
        while True:
            try:
                row, pos = decoder.raw_decode(buf, pos)
                break
            except json.JSONDecodeError:
                more = stream.read(max(65536, len(buf) - pos))
                if not more:
                    raise
                buf, pos = buf[pos:] + more, 0
        yield row
        first = False


def raw_rows(path, name, info):
    with gzip.open(path, 'rt', encoding='utf-8') as f:
        for row in report_rows(f, info):
            tests = row.get('subtests', [])
            passed = sum(x['status'] == 'PASS' for x in tests)
            yield row['test'], row['status'], passed, [x['name'] for x in tests]
    if info['product'] != name or info['revision'] != wpt.REVISION:
        raise ValueError(f'Wrong product or revision in {path}')


def peer_rows(run, cache, directory, info):
    """Check the raw report against its own summary before comparing browsers."""
    if run['full_revision_hash'] != wpt.REVISION:
        raise ValueError('WPT revision mismatch')
    summary = wpt.public(run, cache)
    name = run['browser_name']
    for url, status, passed, names in raw_rows(archive(run, directory), name, info):
        expected = summary.pop(url, None)
        if expected is None or expected['c'] != [passed, len(names)]:
            raise ValueError(f'Summary mismatch for {name} {url}')
        if (status == 'PASS') != (expected['s'] == 'P'):
            raise ValueError(f'Parent status mismatch for {url}')
        yield url, status, passed, names
    if summary:
        raise ValueError(f'{len(summary)} URLs absent from raw report')


def local_rows(folder, inventory, meta):
    for kind, root in [('testharness', folder), ('test262', folder / 'test262')]:
        if not root.exists():
            continue
        other = json.loads((root / 'metadata.json').read_text())
        if any(
            other[k] != meta[k]
            for k in ('engine', 'manifest', 'revision', 'server', 'runner')
        ):
            raise ValueError('Mixed engine or runner versions')
        for shard in sorted(root.glob('shard-*.jsonl.gz')):
            for url, row in load(shard).items():
                if url not in inventory[kind]:
                    raise ValueError(f'Unexpected {kind} URL {url}')
                tests = row['tests']
                yield (
                    url,
                    row['status'],
                    sum(code == 0 for _, code in tests),
                    [n for n, _ in tests],
                )


def summarize(rows, kinds):
    seen = {}
    for url, status, passed, names in rows:
        if url not in kinds or url in seen:
            raise ValueError(f'Unknown or repeated result for {url}')
        score = points(status, passed, len(names))
        key = names_key(names) if status == 'OK' else None
        seen[url] = (status, *score, key)
    return seen


def panel(kinds, reports, output):
    """Retain every URL and explain why each one enters or leaves a comparison."""
    counts = {'selection': {}, 'status': {}}

    def add(group, kind, product, passed, total):
        row = (
            counts.setdefault(group, {})
            .setdefault(kind, {})
            .setdefault(product, Counter())
        )
        row.update(urls=1, passed=passed, total=total)

    with gzip.open(output, 'wt', newline='', encoding='utf-8') as f:
        writer = csv.writer(f, delimiter='\t')
        writer.writerow(['type', 'url', 'comparison', *reports])
        for url, kind in sorted(kinds.items()):
            values = [results.get(url) for results in reports.values()]
            if None in values:
                label = 'incomplete'
            elif any(
                row[0]
                not in (
                    'OK',
                    'PASS',
                    'FAIL',
                    'TIMEOUT',
                    'ERROR',
                    'CRASH',
                    'HANG',
                    'STOPPED',
                    'NO REPORT',
                )
                for row in values
            ):
                label = 'unavailable'
            elif any(row[3] is None for row in values):
                label = 'no comparable names'
            elif len({row[3] for row in values}) != 1:
                label = 'different names'
            else:
                label = 'matched'
            counts['selection'].setdefault(kind, Counter())[label] += 1
            fields = []
            for product, row in zip(reports, values):
                states = (
                    counts['status'].setdefault(kind, {}).setdefault(product, Counter())
                )
                states[row[0] if row else 'UNRUN'] += 1
                if row is None:
                    fields.append('UNRUN')
                    continue
                status, passed, total, _ = row
                fields.append(f'{status} {passed}/{total}')
                full = status == 'PASS' or (status == 'OK' and passed == total)
                add('files', kind, product, int(full), 1)
                add('reported', kind, product, passed, total)
                if label not in ('incomplete', 'unavailable'):
                    add('shared_urls', kind, product, passed, total)
                if label == 'matched':
                    add('matched_names', kind, product, passed, total)
                    add('areas', url.split('/')[1], product, passed, total)
            writer.writerow([kind, url, label, *fields])
    return counts


def compare(folder, cache, directory, browser_report=None, *, archives=None):
    directory.mkdir(parents=True, exist_ok=True)
    meta = json.loads((folder / 'metadata.json').read_text())
    if meta['revision'] != wpt.REVISION:
        raise ValueError('Local WPT revision mismatch')
    with gzip.open(folder / 'inventory.json.gz') as f:
        inventory = json.load(f)
    kinds = {url: k for k in KINDS for url in inventory[k]}
    if len(kinds) != sum(len(inventory[k]) for k in KINDS):
        raise ValueError('Same URL in multiple test types')
    reports = {}
    evidence = {}
    for run in wpt.RUNS:
        name = run['browser_name']
        info = {}
        reports[name] = summarize(
            peer_rows(run, cache, archives or directory, info), kinds
        )
        evidence[name] = dict(id=run['id'], sha256=ARCHIVES[name], run_info=info)
        print(name, len(reports[name]), flush=True)
    if browser_report:
        info = {}
        reports['smalt'] = summarize(raw_rows(browser_report, 'smalt', info), kinds)
        meta = dict(run_info=info, revision=wpt.REVISION)
    else:
        reports['smalt'] = summarize(local_rows(folder, inventory, meta), kinds)
    result = panel(kinds, reports, directory / 'scores.tsv.gz')
    result['missing_from_ladybird_scope'] = {
        k: sum(
            url not in reports['smalt']
            for url in reports['ladybird']
            if kinds[url] == k
        )
        for k in KINDS
    }
    result.update(
        local=meta, archives=evidence, planned={k: len(inventory[k]) for k in KINDS}
    )
    (directory / 'scores.json').write_text(json.dumps(result, indent=2) + '\n')
    for kind, panel_rows in result.get('matched_names', {}).items():
        print(kind, panel_rows)
    return result


if __name__ == '__main__':
    cli = argparse.ArgumentParser(description=__doc__)
    for arg in ('folder', 'cache', 'directory'):
        cli.add_argument(arg, type=Path)
    cli.add_argument(
        '--browser-report',
        type=Path,
        help='Use a gzip Smalt wptreport instead of the page-check shards',
    )
    opts = cli.parse_args()
    compare(opts.folder, opts.cache, opts.directory, opts.browser_report)
