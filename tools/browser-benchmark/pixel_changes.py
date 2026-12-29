"""Track pixel regressions through consecutive paired runs on one Chrome archive."""
import argparse
from collections import Counter
import csv
import json
from pathlib import Path

import visual


def load(folder):
    def read(name):
        return json.loads((folder / name).read_text())

    meta = read('visual-inputs.json')
    if read('visual-run.json')['status'] != 'COMPLETE' or not meta.get('control') or not meta.get('archive'):
        raise ValueError(f'Expected a complete archived paired run in {folder}')
    with (folder / 'eligible.tsv').open() as f:
        cases = list(csv.reader(f, delimiter='\t'))[:meta['count']]
    if len(cases) != meta['count'] or visual.digest(json.dumps(cases).encode()) != meta['cases']:
        raise ValueError('Visual manifest changed')
    log = folder / 'visual.tsv'
    if next(visual.pending(log, cases), None) is not None:
        raise ValueError('Incomplete visual log')
    with log.open() as f:
        rows = sorted(csv.DictReader(f, delimiter='\t'), key=lambda row: int(row['id']))
    return meta, rows


def movement(first, previous, current):
    if not all((first, previous, current)):
        return 'UNSCORED'
    first, previous, current = map(int, (first, previous, current))
    if previous > first:
        if current <= first:
            return 'RESTORED'
        if current < previous:
            return 'PARTIAL'
        return 'STILL_WORSE' if current == previous else 'FURTHER_LOSS'
    if current > previous:
        return 'NEW_LOSS'
    return 'CLOSER' if current < previous else 'UNCHANGED'


def compare(previous, current):
    a, old = load(previous)
    b, new = load(current)
    if a['renderer'] != b['control'] or any(a[k] != b[k] for k in
            ('chrome', 'channel', 'driver', 'archive', 'viewport', 'count', 'cases')):
        raise ValueError('Expected the previous renderer as control on the same Chrome frames and inputs')
    for left, right in zip(old, new, strict=True):
        if (left['browse'], left['chrome'], left['different_pixels'], left['reference_pixels']) != (
                right['control'], right['chrome'], right['control_pixels'], right['control_reference_pixels']):
            raise ValueError(f'Control changed for {left["test"]}')
        values = [left['control_pixels'], left['different_pixels'], right['different_pixels']]
        yield [left['id'], left['test'], movement(*values), *values, left['browse'], right['browse'], right['chrome']]


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('previous', type=Path)
    parser.add_argument('current', type=Path)
    parser.add_argument('--out', type=Path, required=True)
    args = parser.parse_args()
    rows = list(compare(args.previous, args.current))
    with args.out.open('x') as f:
        write = csv.writer(f, delimiter='\t', lineterminator='\n').writerow
        write(['id', 'test', 'movement', 'original_pixels', 'previous_pixels', 'current_pixels',
               'previous_verdict', 'current_verdict', 'chrome'])
        for row in rows:
            write(row)
    for result, count in sorted(Counter(r[2] for r in rows).items()):
        print(result, count)


if __name__ == '__main__':
    main()
