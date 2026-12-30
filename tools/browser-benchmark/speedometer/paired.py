"""Describe adjacent Speedometer launch pairs from one or more compare.sh runs."""
import argparse
from datetime import datetime
import json
from math import isclose, isfinite
from pathlib import Path
from statistics import median


def positive(value):
    return type(value) in (int, float) and isfinite(value) and value > 0


def load(folder):
    """Verify the launch order before pairing equal indices of A and B."""
    manifests, names, dates, engines, runs = set(), set(), [], {}, {}
    drivers, platforms = set(), set()
    chrome = any(folder.glob('C.*.jsonl'))
    for key in 'ABC' if chrome else 'AB':
        path = folder / f'{key}.timing.jsonl'
        rows = [json.loads(line) for line in path.read_text().splitlines()]
        if len(rows) != 4 or len({r['engine'] for r in rows}) != 1:
            raise ValueError(f'{path} needs four launches of one engine')
        engines[key] = rows[0]['engine']
        if key == 'C':
            flags = {r.get('flags', '') for r in rows}
            if len(flags) != 1:
                raise ValueError(f'{path} mixed Chrome flags')
            if rows[0].get('flags'):
                engines['flags'] = rows[0]['flags']
        runs[key] = []
        for row in rows:
            stats = row.get('stats', {})
            if ('error' in row or row.get('errors') or row.get('absent') or stats.get('failed')
                    or stats.get('cuts') or row['mode'] != 'timing' or row['rounds'] != 3
                    or len(row['result']) != 3 or not row['engine'] or not row['manifest']):
                raise ValueError(f'{path} failed or incomplete launch')
            platforms.add(row.get('platform'))
            manifests.add(row['manifest'])
            if key in ('A', 'B'):
                drivers.add(row.get('driver', 'legacy'))
            stamp = datetime.fromisoformat(row['date'].replace('Z', '+00:00'))
            if stamp.tzinfo is None:
                raise ValueError(f'{path} missing time zone')
            dates.append((stamp, key))
            for item in row['result']:
                suites = item['suites']
                if len(suites) != 20 or not all(positive(t) for t in [item['score'], *suites.values()]):
                    raise ValueError(f'{path} invalid iteration')
                names.add(tuple(sorted(suites)))
            if (len(names) != 1 or not positive(row['score'])
                    or not isclose(row['score'], sum(r['score'] for r in row['result']) / 3)):
                raise ValueError(f'{path} inconsistent score or suites')
            times = {name: median(t['suites'][name] for t in row['result']) for name in suites}
            runs[key].append((stamp, row['score'], times))
        runs[key].sort(key=lambda r: r[0])
    expected = 'CABBACCBAABC' if 'C' in runs else 'ABBABAAB'
    if len(set(t for t, _ in dates)) != len(expected) or ''.join(k for _, k in sorted(dates)) != expected:
        raise ValueError(f'{folder} expected timing order {expected}')
    if engines['A'] == engines['B'] or len(manifests) != 1:
        raise ValueError(f'{folder} needs different builds and one manifest')
    if len(drivers) != 1:
        raise ValueError(f'{folder} mixed page drivers')
    if len(platforms) != 1:
        raise ValueError(f'{folder} mixed platforms')
    return (engines, manifests.pop(), names.pop(), drivers.pop(), platforms.pop()), runs


def spread(values):
    middle = median(values)
    mad = median(abs(x - middle) for x in values)
    return f'{middle:+6.1f}%  {mad:5.1f}  [{min(values):+6.1f}, {max(values):+6.1f}]'


def report(folders):
    identity = None
    pairs, seen, lines = [], set(), []
    candidates, chrome = [], []
    for folder in folders:
        info, runs = load(folder)
        if identity and identity != info:
            raise ValueError(f'{folder} changed engines, control, manifest, suites, driver or platform')
        identity = info
        engines, manifest, names, driver, platform = info
        stamps = {t for rows in runs.values() for t, _, _ in rows}
        if stamps & seen:
            raise ValueError(f'{folder} repeats launches')
        seen.update(stamps)
        candidates.extend(row[1] for row in runs['B'])
        chrome.extend(row[1] for row in runs.get('C', []))
        changes = []
        for i, (a, b) in enumerate(zip(runs['A'], runs['B'])):
            # The two Chrome launches enclose a whole four-launch block.
            start = i // 2 * 2
            controls = runs.get('C', [])[start:start+2]
            changes.append(100 * (b[1] / a[1] - 1))
            pairs.append((changes[-1], a[2], b[2], controls))
        scores = '  '.join(f'{k} {median(r[1] for r in rows):.2f}' for k, rows in runs.items())
        lines.append(f'{folder}  {scores}  paired B/A ' + ' '.join(f'{x:+.1f}%' for x in changes))
    if not pairs:
        raise ValueError('Supply at least one run directory')
    lines.insert(0, f'Engines {engines}\nManifest {manifest}\nPage driver {driver}')
    if chrome:
        candidate, control = median(candidates), median(chrome)
        # Old logs have no platform. Keep their original target even if a
        # report is regenerated on a different machine.
        target = 0.8 * control
        goal = '80% of Chrome on Linux'
        if platform != 'linux':
            target = max(40, target)
            goal = '40 or 80% of Chrome, whichever is higher'
        comparison = f'Timing only. B {candidate:.2f} is {100 * candidate / control:.1f}% of Chrome {control:.2f}.'
        if 'flags' in engines:
            lines.append(f"{comparison} Diagnostic control with {engines['flags']}.")
        else:
            lines.append(f'{comparison} Target {target:.2f} ({goal}).')
        lines.append('Check the interaction and tooltip audits separately.')
    lines.append('Paired changes in percent, median  MAD  [min, max]')
    lines.append('Score (higher is better)  ' + spread([r[0] for r in pairs]))
    lines.append('Time (lower is better)                     median    MAD    [min, max]      faster   B ms'
                 + ('    B-C ms' if 'C' in engines else ''))
    priorities = []
    for name in names:
        changes = [100 * (b[name] / a[name] - 1) for _, a, b, _ in pairs]
        cost = median(b[name] for _, _, b, _ in pairs)
        gap = None
        if 'C' in engines:
            gap = median(b[name] - median(c[2][name] for c in controls) for _, _, b, controls in pairs)
        wins = sum(x < 0 for x in changes)
        line = f'{name:42} {spread(changes)} {wins:3}/{len(changes)} {cost:8.1f}'
        if gap is not None:
            line += f' {gap:+8.1f}'
        priorities.append((-(gap if gap is not None else cost), line))
    lines.extend(line for _, line in sorted(priorities))
    lines.append('Exploratory timing only. Ranges describe observed variation. No confidence level is inferred.')
    return '\n'.join(lines)


if __name__ == '__main__':
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('folders', type=Path, nargs='+')
    try:
        print(report(parser.parse_args().folders))
    except (ValueError, OSError, TypeError, KeyError, AttributeError) as exc:
        parser.error(str(exc))
