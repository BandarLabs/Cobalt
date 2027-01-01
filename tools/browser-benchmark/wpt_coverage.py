"""Join completed manifest shards to the five pinned wpt.fyi summaries."""

import argparse
import collections
import csv
import gzip
import json
from pathlib import Path

import wpt
from wpt_manifest import load, verdict

EXCLUDED = {'MISSING', 'NOTRUN', 'SKIP', 'PRECONDITION', 'UNRUN', 'BAD RECORD'}


def compare(folder, cache):
    meta = json.loads((folder / 'metadata.json').read_text())
    if meta['revision'] != wpt.REVISION:
        raise ValueError('Different WPT revision')
    with gzip.open(folder / 'inventory.json.gz') as f:
        inventory = json.load(f)
    rows = {}
    processed = {}
    for kind, directory in [('testharness', folder), ('test262', folder / 'test262')]:
        if not directory.exists():
            continue
        other = json.loads((directory / 'metadata.json').read_text())
        if any(other[k] != meta[k] for k in ('engine', 'manifest', 'revision', 'server', 'runner')):
            raise ValueError('Changed Test262 inputs')
        processed[kind] = 0
        for path in sorted(directory.glob('shard-*.jsonl.gz')):
            part = load(path)
            if rows.keys() & part.keys() or not part.keys() <= inventory[kind].keys():
                raise ValueError(f'Unexpected or repeated URL in {path}')
            rows.update(part)
            processed[kind] += len(part)
    peers = {r['browser_name']: wpt.public(r, cache) for r in wpt.RUNS}
    both = collections.Counter()
    counts = collections.Counter()
    by_type = collections.Counter()
    missing = collections.Counter()
    groups = collections.defaultdict(collections.Counter)
    group_counts = collections.defaultdict(collections.Counter)
    with gzip.open(folder / 'coverage.tsv.gz', 'wt') as f:
        out = csv.writer(f, delimiter='\t')
        out.writerow(
            ['type', 'url', 'engine', 'engine_assertions', *peers, 'shared', 'counts_equal']
        )
        for kind, items in inventory.items():
            for url in sorted(items):
                group = {p: results.get(url) for p, results in peers.items()}
                states = {p: wpt.peer(r) for p, r in group.items()}
                if not EXCLUDED.intersection(states.values()):
                    by_type[kind] += 1
                row = rows.get(url) if kind in processed else None
                local = verdict(row)
                total = len(row['tests']) if row else None
                shared = not EXCLUDED.intersection([local, *states.values()])
                equal = shared and all(total == r['c'][1] for r in group.values())
                if shared:
                    for label, result in [
                        ('all', both),
                        ('equal', counts),
                        ('all', groups[kind]),
                        ('equal', group_counts[kind]),
                    ]:
                        if label == 'equal' and not equal:
                            continue
                        result['urls'] += 1
                        result['engine'] += local == 'PASS'
                        for product, status in states.items():
                            result[product] += status == 'PASS'
                if row and local != 'PASS' and states.get('chrome') == 'PASS':
                    missing[wpt.area(url)] += 1
                out.writerow([kind, url, local, total, *states.values(), int(shared), int(equal)])
    summary = dict(
        metadata=meta,
        planned={k: len(v) for k, v in inventory.items()},
        peers_shared=by_type,
        processed=len(rows),
        by_type_processed=processed,
        remaining=sum(len(inventory.get(k, {})) for k in ('testharness', 'test262')) - len(rows),
        outcomes=collections.Counter(map(verdict, rows.values())),
        shared_passes=both,
        same_count_passes=counts,
        shared_by_type=groups,
        same_count_by_type=group_counts,
        chrome_pass_engine_miss=missing.most_common(),
    )
    (folder / 'coverage.json').write_text(json.dumps(summary, indent=2) + '\n')
    return summary


if __name__ == '__main__':
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('folder', type=Path)
    parser.add_argument('cache', type=Path)
    args = parser.parse_args()
    summary = compare(args.folder, args.cache)
    for k, v in summary.items():
        print(k, v[:10] if isinstance(v, list) else v)
