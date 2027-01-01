"""Publish only complete Smalt diagnostics. Keep archived comparisons separate from local scores."""

import argparse
from collections import Counter
import csv
import gzip
import json
import re
from pathlib import Path
from statistics import median

from speedometer import paired
import wpt_manifest as worker
import nightly_review

CONTROLS = {
    '/infrastructure/assumptions/html-elements.html': 'PASS',
    '/infrastructure/expected-fail/failing-test.html': 'FAIL',
    '/infrastructure/server/context.any.html': 'PASS',
}
SIZES = {'testharness': 41760, 'test262': 54062}


def read(path):
    return json.loads(path.read_text())


def require(ok, reason):
    if not ok:
        raise ValueError(reason)


def launches(folder, side, mode, expected):
    path = folder / f'{side}.{mode}.jsonl'
    rows = [json.loads(line) for line in path.read_text().splitlines()]
    require(len(rows) == expected, f'Incomplete {path}')
    for row in rows:
        stats = row['stats']
        require(
            row['mode'] == mode
            and 'error' not in row
            and not stats.get('failed')
            and not stats.get('cuts'),
            f'Failed {path}',
        )
    return rows


def performance(folder, inputs):
    # paired.load checks driver, launch order, suite names, timings and scores.
    identity, runs = paired.load(folder)
    binaries, manifest, suites, driver, platform = identity
    require(
        binaries == inputs['binaries']
        and manifest == inputs['assets']
        and platform == 'linux',
        'Unexpected speed inputs',
    )
    values = {}
    checks = {}
    for side in 'AB':

        def rows(mode, count=4):
            records = launches(folder, side, mode, count)
            for r in records:
                require(
                    (r['engine'], r['manifest'], r['driver'])
                    == (binaries[side], manifest, driver),
                    'Mixed launch inputs',
                )
            return records

        (audit,) = rows('audit', 1)
        require(
            audit['tooltip']['status'] == 'PASS'
            and sum(map(len, audit['result'].values())) == 58,
            'Incomplete action audit',
        )
        checks[side] = audit['result']
        data = rows('timing')
        metrics = {'Speedometer 3.1': [r['score'] for r in data]}
        for name in suites:
            metrics[name + ' ms'] = [r[2][name] for r in runs[side]]
        for key in ('processor', 'scripts', 'layout', 'paint', 'peak'):
            metrics[key + (' MiB' if key == 'peak' else ' s')] = [
                r['stats'][key] / (1048576 if key == 'peak' else 1) for r in data
            ]
        for mode in ('reader', 'style', 'invalidation'):
            batch = rows(mode)
            for r in batch:
                result = r['result']
                require(result['errors'] == 0 and paired.positive(result['ms']), mode)
                if mode == 'reader':
                    require(
                        result['checks'] == 10248 and result['sum'] == 537600,
                        'Reader layout mismatch',
                    )
            metrics[mode + ' ms'] = [r['result']['ms'] for r in batch]
            if mode == 'reader':
                metrics['reader peak MiB'] = [
                    r['stats']['peak'] / 1048576 for r in batch
                ]
                metrics['reader CPU s'] = [r['stats']['processor'] for r in batch]
        require(
            all(paired.positive(v) for a in metrics.values() for v in a),
            'Invalid time or memory',
        )
        values[side] = metrics
    require(checks['A'] == checks['B'], 'Action results changed')
    return {key: paired_metric(a, values['B'][key]) for key, a in values['A'].items()}


def paired_metric(a, b):
    require(len(a) == len(b) == 4, 'Need all four launch pairs')
    changes = [100 * (y / x - 1) for x, y in zip(a, b)]
    return dict(
        control=median(a),
        candidate=median(b),
        paired_pct=median(changes),
        low=min(changes),
        high=max(changes),
        pairs=changes,
    )


def compare_rows(old, new):
    """Distinguish lost assertions from valid pass-to-fail transitions."""
    if old == new:
        return None
    before, after = worker.verdict(old), worker.verdict(new)
    a, b = (dict(x['tests']) for x in (old, new))
    if len(a) != len(old['tests']) or len(b) != len(new['tests']) or '' in a or '' in b:
        return [before, after, 'ambiguous names', None, None, None, None]
    common = a.keys() & b.keys()
    lost = sorted(n for n in common if a[n] == 0 and b[n] != 0)
    gained = sorted(n for n in common if a[n] != 0 and b[n] == 0)
    if before == after and a == b and old['status'] == new['status']:
        return None
    return [
        before,
        after,
        'changed',
        lost,
        gained,
        sorted(a.keys() - b),
        sorted(b.keys() - a),
    ]


def suite(root, previous, kind, wanted, writer, groups=None):
    counts, seen = Counter(), set()
    for path in sorted(root.glob('shard-*.jsonl.gz')):
        current = worker.load(path)
        require(
            current and not seen.intersection(current) and current.keys() <= wanted,
            f'Invalid shard {path}',
        )
        seen.update(current)
        if previous:
            baseline = worker.load(previous / path.name)
            require(current.keys() == baseline.keys(), f'Changed shard {path.name}')
        for url, row in current.items():
            state = worker.verdict(row)
            if url in CONTROLS:
                require(state == CONTROLS[url], f'Failed infrastructure control {url}')
            counts[state] += 1
            if groups is not None:
                parts = url.split('?')[0].strip('/').split('/')
                if parts[:3] == ['third_party', 'test262', 'test'] and len(parts) > 3:
                    parts = parts[3:]
                group = '/'.join(parts[:2]) if len(parts) > 2 else parts[0]
                area = groups.setdefault((kind, group), Counter())
                area['urls'] += 1
                area[state] += 1
            counts['assertions'] += len(row['tests'])
            counts['passed_assertions'] += sum(n == 0 for _, n in row['tests'])
            if not previous:
                continue
            delta = compare_rows(baseline[url], row)
            if delta:
                before, after = delta[:2]
                if groups is not None:
                    area['lost'] += before == 'PASS' and after != 'PASS'
                    area['gained'] += before != 'PASS' and after == 'PASS'
                counts['changed'] += 1
                counts['lost_files'] += before == 'PASS' and after != 'PASS'
                counts['gained_files'] += before != 'PASS' and after == 'PASS'
                writer.writerow(
                    [kind, url, *delta[:3], *(json.dumps(a) for a in delta[3:])]
                )
    require(seen == wanted, f'{kind} missing {len(wanted - seen)} URLs')
    counts['urls'] = len(seen)
    return counts


def correctness(root, previous, destination):
    with gzip.open(root / 'inventory.json.gz') as f:
        inventory = json.load(f)
    meta = read(root / 'metadata.json')
    other = read(root / 'test262/metadata.json')
    require(
        meta['revision'] == worker.wpt.REVISION
        and all(
            meta[k] == other[k]
            for k in ('engine', 'manifest', 'revision', 'runner', 'shard', 'server')
        ),
        'Mixed WPT inputs',
    )
    require(
        sum(len(a) for k, a in inventory.items() if k not in ('manual', 'visual'))
        == 129898,
        'Unexpected inventory',
    )
    require(CONTROLS.keys() <= inventory['testharness'].keys(), 'Missing controls')
    if previous:
        with gzip.open(previous / 'inventory.json.gz') as f:
            require(inventory == json.load(f), 'Manifest inventory changed')
    results, groups = {}, {}
    with gzip.open(destination, 'wt', newline='') as f:
        writer = csv.writer(f, delimiter='\t')
        writer.writerow(
            [
                'suite',
                'url',
                'before',
                'after',
                'change',
                'lost',
                'gained',
                'removed',
                'added',
            ]
        )
        for kind, size in SIZES.items():
            sub = 'test262' if kind == 'test262' else '.'
            wanted = inventory[kind].keys()
            require(len(wanted) == size, 'Unexpected WPT test count')
            results[kind] = suite(
                root / sub,
                previous / sub if previous else None,
                kind,
                wanted,
                writer,
                groups,
            )
    with destination.with_name('areas.tsv').open('w', newline='') as f:
        writer = csv.writer(f, delimiter='\t')
        columns = [
            'urls',
            'PASS',
            'FAIL',
            'ERROR',
            'CRASH',
            'TIMEOUT',
            'lost',
            'gained',
        ]
        writer.writerow(['suite', 'area', *columns])
        for (kind, area), counts in sorted(groups.items()):
            writer.writerow([kind, area, *(counts[k] for k in columns)])
    return results


def rendering(folder, previous):
    def load(root):
        with (root / 'visual.tsv').open() as f:
            rows = list(csv.DictReader(f, delimiter='\t'))
        data = {r['test']: r['status'] for r in rows}
        require(
            len(data) == len(rows) == 13550
            and set(data.values())
            <= {'PASS', 'FAIL', 'CRASH', 'INCONCLUSIVE', 'TIMEOUT'},
            'Incomplete static panel',
        )
        return data

    current = load(folder)
    counts = Counter(current.values())
    before = load(previous) if previous else current
    require(before.keys() == current.keys(), 'Changed static panel')
    with (folder / 'visual-changes.tsv').open('w', newline='') as f:
        writer = csv.writer(f, delimiter='\t')
        writer.writerow(['test', 'before', 'after'])
        for path, state in current.items():
            if state != before[path]:
                writer.writerow([path, before[path], state])
                counts['lost'] += before[path] == 'PASS'
                counts['gained'] += state == 'PASS'
    return counts


def report(result, prior):
    lines = [
        '# Smalt on Ubuntu',
        '',
        f'Revision `{result["commit"]}`',
        '',
        'The WPT engine diagnostic covers 95,822 of 129,898 automated URLs. '
        'A file passes only when its harness and every assertion pass.',
        '',
    ]
    if prior:
        lines.append(f'Compared with `{prior["commit"]}` from {prior["run"]}.')
    else:
        lines.append('New baseline. No comparable previous run.')
    if result.get('comparison'):
        lines.extend(['', *nightly_review.tables(result['comparison'])])
    for name, c in result['wpt'].items():
        lines += [
            '',
            f'## {name} · {c["PASS"]:,} / {c["urls"]:,} ({c["PASS"] / c["urls"]:.2%})',
            '',
            ' · '.join(f'{v:,} {k}' for k, v in c.items() if k.isupper()),
        ]
        if c['assertions']:
            lines.append(
                f'\n{c["passed_assertions"]:,} / {c["assertions"]:,} assertions passed '
                f'({c["passed_assertions"] / c["assertions"]:.2%} of reported assertions).'
            )
        if prior:
            lines.append(
                f'\n{c["lost_files"]:,} lost full passes and '
                f'{c["gained_files"]:,} gained full passes. See changes.tsv.gz.'
            )
    lines += [
        '',
        'See areas.tsv for counts by directory. Crashes, timeouts, errors and '
        'missing reports are separate from failed assertions. No manual, visual, '
        'reference, accessibility or WebDriver results contribute.',
        '',
        '## Static rendering',
        '',
        'Separate offline panel of 13,550 image comparisons with scripts disabled.',
        ' · '.join(f'{v:,} {k}' for k, v in result['visual'].items()),
        '',
        'See visual-changes.tsv for every changed result. Identical flat-color frames '
        'are inconclusive.',
        '',
    ]
    if 'pixel_changes' in result:
        lines += [
            f'{result["pixel_changes"]:,} pairs changed pixels. See pixel-changes.tsv. '
            'A pixel change alone does not establish a regression.',
            '',
        ]
    if result.get('pictures'):
        lines += [
            'Sample failures, from left to right, show the current render, reference '
            'and differing pixels in white. Mismatch tests expect different images.',
            '',
        ]
        for capture in result['pictures']:
            lines.append(
                f'- [{capture["relation"]} · {capture["test"]}]({capture["image"]})'
            )
        lines.append('')
    lines += [
        '## Offline performance',
        '',
        'Four paired launches in ABBA BAAB order. Each score launch has three rounds. '
        'Positive score changes are faster. Lower time and memory are better. '
        'Ranges show observed variation. The reader test is a one-core desktop proxy.',
        '',
        '| Metric | Reference | Current | Paired change | Range | Previous paired change |',
        '|---|---:|---:|---:|---:|---:|',
    ]
    suspects = []
    for key, m in result['performance'].items():
        direction = -1 if key == 'Speedometer 3.1' else 1
        if direction * m['paired_pct'] >= 3 and all(
            direction * x > 0 for x in m['pairs']
        ):
            suspects.append(key)
        last = f'{prior["performance"][key]["paired_pct"]:+.2f}%' if prior else '—'
        lines.append(
            f'| {key} | {m["control"]:.3f} | {m["candidate"]:.3f} | '
            f'{m["paired_pct"]:+.2f}% | {m["low"]:+.2f}…{m["high"]:+.2f}% | {last} |'
        )
    lines += [
        '',
        '## Review before accepting a speed change',
        '',
        'At least 3% worse at the median with all four pairs worse than the fixed '
        'reference. Repeat these measurements before assigning a cause.',
        '',
        ', '.join(suspects) or 'No metrics crossed this review threshold.',
    ]
    return '\n'.join(lines) + '\n'


def trim_shards(history):
    # Only retire reproducible shards from successful runs generated here.
    # Summaries, changes, logs and measurements remain available.
    runs = sorted(
        p
        for p in history.iterdir()
        if re.fullmatch(r'\d{8}T\d{6}Z', p.name)
        and not p.is_symlink()
        and (p / 'summary.json').is_file()
    )
    for run in runs[:-7]:
        if run.resolve() == (history / 'latest').resolve():
            continue
        for sub in ('wpt', 'wpt/test262'):
            root = run / sub
            if root.resolve() == root:
                for shard in root.glob('shard-*.jsonl.gz'):
                    shard.unlink()


def publish(folder, peers=None):
    inputs = read(folder / 'inputs.json')
    meta = read(folder / 'wpt/metadata.json')
    require(meta['engine'] == inputs['page_check'], 'Different WPT binary')
    metrics = performance(folder / 'bench', inputs)
    key = dict(
        inputs['conditions'],
        reference=inputs['binaries']['A'],
        assets=inputs['assets'],
        manifest=meta['manifest'],
        revision=meta['revision'],
        runner=meta['runner'],
        jobs=meta['jobs'],
        wrapper=read(folder / 'wpt/test262/metadata.json'),
    )
    key['wrapper'].pop('engine')
    previous = folder.parent / 'latest'
    prior = read(previous / 'summary.json') if previous.is_dir() else None
    if prior and prior['conditions'] != key:
        prior = None
    scores = correctness(
        folder / 'wpt', previous / 'wpt' if prior else None, folder / 'changes.tsv.gz'
    )
    result = dict(
        run=folder.name,
        commit=inputs['commit'],
        conditions=key,
        wpt=scores,
        visual=rendering(folder, previous if prior else None),
        performance=metrics,
        previous=prior['run'] if prior else None,
    )
    if peers:
        result['comparison'] = nightly_review.compare(folder, peers)
    result['pictures'] = []
    if (folder / 'captures.tsv').exists():
        with (folder / 'captures.tsv').open() as f:
            result['pictures'] = list(csv.DictReader(f, delimiter='\t'))
    if (
        prior
        and (previous / 'pixels.tsv.gz').exists()
        and (folder / 'pixel-changes.tsv').exists()
    ):
        with (folder / 'pixel-changes.tsv').open() as f:
            result['pixel_changes'] = sum(1 for _ in csv.DictReader(f, delimiter='\t'))
    (folder / 'report.md').write_text(report(result, prior))
    (folder / 'summary.json').write_text(json.dumps(result, indent=2) + '\n')
    link = folder / 'promote'
    link.symlink_to(folder.name)
    link.replace(previous)
    trim_shards(folder.parent)


if __name__ == '__main__':
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('folder', type=Path)
    parser.add_argument('--peers', type=Path)
    options = parser.parse_args()
    publish(options.folder.resolve(), options.peers)
