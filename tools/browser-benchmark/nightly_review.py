"""Keep the full WPT inventory separate from comparable assertion scores."""

import csv
import gzip
from collections import Counter
import wpt_scores


def require_peers(cache):
    # Do not download or replace any inputs during a timed nightly.
    for run in wpt_scores.wpt.RUNS:
        for suffix in ('.json.gz', '.report.json.gz'):
            path = cache / (str(run['id']) + suffix)
            if not path.is_file():
                raise ValueError(f'Missing pinned report {path}')


def coverage(scores):
    rows = []
    for kind, count in scores['planned'].items():
        states = scores['status'][kind]['smalt']
        if sum(states.values()) != count:
            raise ValueError(f'Incomplete inventory for {kind}')
        rows.append((kind, count, count - states.get('UNRUN', 0)))
    return rows


def feature(url):
    parts = url.split('?')[0].strip('/').split('/')
    if parts[:3] == ['third_party', 'test262', 'test'] and len(parts) > 3:
        parts = parts[3:]
    return '/'.join(parts[:2]) if len(parts) > 2 else parts[0]


def priorities(path, output):
    """Count failures on identical, uniquely named assertions, grouped by feature."""
    losses = Counter()
    with gzip.open(path, 'rt') as f:
        for row in csv.DictReader(f, delimiter='\t'):
            if row['comparison'] != 'matched':
                continue

            def full(product):
                passed, total = map(int, row[product].split()[-1].split('/'))
                return passed == total and total > 0

            if full('chrome') and not full('smalt'):
                area = feature(row['url'])
                losses[(row['type'], area)] += 1
    with output.open('w', newline='') as f:
        writer = csv.writer(f, delimiter='\t')
        writer.writerow(['kind', 'area', 'chrome_full_smalt_partial'])
        for (kind, area), count in losses.most_common():
            writer.writerow([kind, area, count])
    return losses


def compare(folder, cache):
    require_peers(cache)
    scores = wpt_scores.compare(folder / 'wpt', cache, folder, archives=cache)
    losses = priorities(folder / 'scores.tsv.gz', folder / 'gaps.tsv')
    return dict(
        coverage=coverage(scores),
        files=scores['files'],
        matched=scores.get('matched_names', {}),
        runs={name: v['id'] for name, v in scores['archives'].items()},
        gaps=losses.most_common(8),
    )


def tables(review):
    planned = sum(row[1] for row in review['coverage'])
    run = sum(row[2] for row in review['coverage'])
    lines = [
        '## Automated WPT inventory',
        '',
        f'{run:,} of {planned:,} URLs accounted for by the local worker. '
        f'{planned - run:,} unrun. No full-browser score is available.',
        '',
        '| Type | Manifest URLs | Local records | Unrun |',
        '|---|---:|---:|---:|',
    ]
    for kind, total, count in review['coverage']:
        lines.append(f'| {kind} | {total:,} | {count:,} | {total - count:,} |')
    products = ['smalt', 'chrome', 'firefox', 'safari', 'ladybird', 'servo']
    lines += [
        '',
        '## Full passes by test type',
        '',
        'Each cell uses the whole manifest category. A dash means incomplete coverage. '
        'Smalt uses a local engine worker. Peers use archived browser runs. '
        'Harness and platform differences affect these counts.',
        '',
        '| Suite | URLs | Smalt | Chrome | Firefox | Safari | Ladybird | Servo |',
        '|---|---:|---:|---:|---:|---:|---:|---:|',
    ]
    for kind, count, _ in review['coverage']:
        cells = []
        for product in products:
            row = review['files'].get(kind, {}).get(product)
            cells.append(
                f'{row["passed"]:,} ({row["passed"] / count:.2%})'
                if row and count and row['total'] == count
                else '—'
            )
        lines.append(f'| {kind} | {count:,} | ' + ' | '.join(cells) + ' |')
    lines += [
        '',
        '## Matched assertions',
        '',
        'Local engine diagnostic and archived wpt.fyi browser reports at the same revision. '
        'Only completed harnesses with the same URL and identical unique assertion names '
        'across all six products qualify. This excludes many failures. The drivers differ. '
        'See scores.tsv.gz for every automated URL and reason for exclusion.',
        '',
        '| Suite | URLs | Assertions | Smalt | Chrome | Firefox | Safari | Ladybird | Servo |',
        '|---|---:|---:|---:|---:|---:|---:|---:|---:|',
    ]
    for kind, group in review['matched'].items():
        n, total = group['smalt']['urls'], group['smalt']['total']
        if not total or any(
            (group[p]['urls'], group[p]['total']) != (n, total) for p in products
        ):
            raise ValueError('Different comparison denominators')
        values = ' | '.join(f'{group[p]["passed"] / total:.2%}' for p in products)
        lines.append(f'| {kind} | {n:,} | {total:,} | {values} |')
    if not review['matched']:
        lines.append('| No comparable assertions | 0 | 0 | — | — | — | — | — | — |')
    lines += [
        '',
        'Pinned reports include '
        + ', '.join(
            f'[{p}](https://wpt.fyi/results/?run_id={v})'
            for p, v in review['runs'].items()
        )
        + '.',
        '',
        '### Files Chrome passed in full where Smalt failed assertions',
        '',
        'Matched files only. See gaps.tsv for the complete list by area.',
        '',
    ]
    for (kind, area), count in review['gaps']:
        lines.append(f'- {kind} · {area} · {count:,} files')
    return lines + ['']
