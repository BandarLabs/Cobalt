"""Compare saved results by case identity, including missing and changed cases."""
import argparse
from collections import Counter
import csv
import json
from pathlib import Path


def read(root, name):
    return json.loads((root/name).read_text())


def rows(root, name):
    with (root/name).open() as f:
        yield from csv.DictReader(f, delimiter='\t')


def available(root, suite, name):
    stamp = suite + '-run.json'
    return (root/name).is_file() and (not (root/stamp).exists() or read(root,stamp)['status']=='COMPLETE')


def cases(root, *, paired_control=False):
    result = {}

    def add(suite, name, status, inputs):
        key = (suite, name)
        if key in result or not status:
            raise ValueError(f'Invalid or duplicate result for {key}')
        result[key] = (status, inputs)

    if available(root, 'visual', 'visual.tsv'):
        version = (root/'chrome-version.txt').read_text().strip()
        with (root/'eligible.tsv').open() as f:
            manifest = list(csv.reader(f, delimiter='\t'))
        for row in rows(root, 'visual.tsv'):
            i = int(row['id'])
            if not 0 <= i < len(manifest) or manifest[i][0] != row['test'] or len(manifest[i]) != 5:
                raise ValueError('Visual results do not match manifest')
            column = 'control' if paired_control else 'browse'
            if not row.get(column):
                raise ValueError(f'Missing {column} verdict for {row["test"]}')
            add('visual', row['test'], row[column], (version, manifest[i], row['chrome']))
    if paired_control:
        if not result:
            raise ValueError('No complete paired visual run')
        return result
    if available(root, 'wpt', 'wpt.json') and available(root, 'compare', 'wpt.json'):
        meta = read(root, 'wpt.json')
        server = read(root, 'wpt-run.json')['server'] if (root/'wpt-run.json').exists() else meta.get('server')
        for row in rows(root, 'comparison.tsv'):
            add('wpt', row['url'], row['browse'], (meta['revision'], meta['runs'], server, row['total']))
    if available(root, 'network', 'network.json'):
        revision = read(root, 'network.json')['revision']
        for row in rows(root, 'network.tsv'):
            for suite, total in [('offline','total'), ('dynamic','total_dynamic')]:
                add(suite, row['url'], row[suite], (revision, row[total]))
    if available(root, 'sites', 'journeys.jsonl'):
        for row in map(json.loads, (root/'journeys.jsonl').read_text().splitlines()):
            if 'browse' not in row:
                add('site',row['id'],str(row.get('error',row.get('status'))), None)
                continue
            replay = row.get('replay_sha256')
            inputs = (replay, row.get('probe_sha256')) if replay else None
            add('site',row['id'],'PASS',inputs)
            for name, ours, peer in [
                ('marker',row['browse']['marker'],row['chrome']['marker']),
                ('scroll',row['scroll_return'],row.get('chrome_scroll_return')),
                ('link',row['tap_destination'],row.get('chrome_tap')),
                ('entry',row.get('browse_field'),row.get('chrome_field')),
            ]:
                if ours is not None:
                    add('site',row['id']+'/'+name,'PASS' if ours else 'FAIL',
                        (inputs, row['reference'], peer) if inputs else None)
    if not result:
        raise ValueError(f'No comparable suite in {root}')
    return result


def classify(old, new):
    if old is None:
        return 'ADDED'
    if new is None:
        return 'MISSING'
    if old[1] is None or old[1] != new[1]:
        return 'CHECK_INPUTS'
    if old[0] == new[0]:
        return 'UNCHANGED'
    if old[0] == 'PASS':
        return 'REGRESSION'
    if new[0] == 'PASS':
        return 'FIXED'
    return 'CHANGED_FAILURE'


def compare(before, after, *, paired_visual=False):
    a, b = cases(before), cases(after)
    if paired_visual:
        if any(suite == 'visual' for suite, _ in a):
            raise ValueError('Two visual controls supplied. Choose one.')
        a.update(cases(after, paired_control=True))
    common = a.keys() & b.keys()
    if not common:
        raise ValueError('No common cases')
    counts = Counter()
    with (after/'changes.tsv').open('w') as f:
        table = csv.writer(f, delimiter='\t', lineterminator='\n')
        table.writerow(['suite','case','before','after','change'])
        for key in sorted(a.keys() | b.keys()):
            outcome = classify(a.get(key), b.get(key))
            counts[key[0],outcome] += 1
            table.writerow([*key, a.get(key, ('',))[0], b.get(key, ('',))[0], outcome])
    return counts


if __name__ == '__main__':
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('before', type=Path)
    parser.add_argument('after', type=Path)
    parser.add_argument('--paired-visual', action='store_true',
                        help='use the control column recorded with the candidate screenshots')
    args = parser.parse_args()
    if args.before.resolve() == args.after.resolve():
        parser.error('Choose two separate result directories')
    for (suite, change), count in sorted(compare(args.before, args.after, paired_visual=args.paired_visual).items()):
        print(suite, change, count)
    print(args.after/'changes.tsv')
