"""Run page-check on a pinned WPT checkout and join exact URLs to aligned runs."""
import collections
import csv
import gzip
import hashlib
import json
from pathlib import Path
import subprocess

HERE = Path(__file__).resolve().parent
RUNS = json.loads((HERE / 'wpt-runs.json').read_text())
REVISION, = {r['full_revision_hash'] for r in RUNS}
AREAS = (HERE / 'areas.txt').read_text().split()
SUPPORT = ['common', 'resources', 'html/resources', 'fonts', 'images', 'css/support', 'interfaces',
           'html/anonymous-iframe/resources',
           'html/cross-origin-embedder-policy/credentialless/resources']
VISUAL = 'css/CSS2 html/rendering css/css-multicol css/css-tables css/css-backgrounds css/reference'.split()
MARKUP = ('*.html', '*.htm', '*.xhtml', '*.xht', '*.headers')


def git(root, *args):
    return subprocess.check_output(['git', '-C', root, *args], text=True).strip()


def checkout(root, full=False, directories=None):
    if not root.exists():
        root.mkdir(parents=True)
        git(root, 'init', '-q')
        git(root, 'remote', 'add', 'origin', 'https://github.com/web-platform-tests/wpt.git')
        if full:
            git(root, 'sparse-checkout', 'set', '--no-cone', *MARKUP)
        else:
            git(root, 'sparse-checkout', 'set', '--cone', *(directories or AREAS + SUPPORT + VISUAL))
        git(root, 'fetch', '--depth=1', '--filter=blob:none', 'origin', REVISION)
        git(root, 'checkout', '--detach', 'FETCH_HEAD')
    if git(root, 'rev-parse', 'HEAD') != REVISION or git(root, 'status', '--porcelain'):
        raise ValueError(f'Expected a clean WPT checkout at {REVISION} in {root}')
    if full:
        if any(line.startswith('S ') for line in git(root, 'ls-files', '-t', '--', *MARKUP).splitlines()):
            raise ValueError('Full visual runs require all WPT markup and headers')
        return
    check_resources(root, directories or AREAS + SUPPORT)


def check_resources(root, directories):
    # A non-cone checkout may contain the test directories and still omit
    # parent or sibling helpers, turning a whole suite into ReferenceErrors.
    missing = [p for p in directories if not (root / p).is_dir()]
    helpers = {
        'dom/nodes': ['dom/common.js'],
        'dom/ranges': ['dom/common.js'],
        'shadow-dom': ['html/resources/common.js'],
        'webstorage': ['html/anonymous-iframe/resources/common.js',
                       'html/cross-origin-embedder-policy/credentialless/resources/common.js'],
        'xhr': ['html/semantics/forms/form-submission-0/resources/targetted-form.js',
                'html/dom/documents/resource-metadata-management/support/document-lastModified-utils.js'],
    }
    for area, paths in helpers.items():
        if any(p == area or p.startswith(area + '/') or area.startswith(p + '/') for p in directories):
            missing.extend(p for p in paths if not (root / p).is_file())
    if missing:
        raise ValueError(f'Missing WPT resources: {sorted(set(missing))}')


def run(engine, suite, out, jobs, server=None, areas=None):
    checkout(suite, directories=areas)
    for name, flags in [('window', []), ('secure', ['--https']),
                        ('worker', ['--workers']), ('secure-worker', ['--workers', '--https'])]:
        with (out / f'{name}.log').open('w') as log:
            subprocess.run([engine, 'wpt', '--suite', suite, '--jobs', str(jobs),
                            '--time-limit', '10', '--report', out / f'{name}.tsv',
                            '--list-failures', out / f'{name}.fail',
                            *(['--server', server] if server else []), *flags, *(areas or AREAS)],
                           stdout=log, check=True)
        print(name, (out / f'{name}.log').read_text().splitlines()[-1], flush=True)


def verdict(status, passed, total):
    if not 0 <= passed <= total:
        raise ValueError('Invalid subtest counts')
    if status != 'OK':
        return status
    if not total:
        return 'EMPTY'
    return 'PASS' if passed == total else 'FAIL'


def local(out):
    rows = {}
    for name in ('window', 'secure', 'worker', 'secure-worker'):
        with (out / f'{name}.tsv').open() as f:
            for row in csv.DictReader(f, delimiter='\t'):
                url = row['url']
                if url in rows:
                    raise ValueError(f'Duplicate URL: {url}')
                passed, total = int(row['passed']), int(row['total'])
                rows[url] = [verdict(row['status'], passed, total), passed, total]
    if not rows:
        raise ValueError('No WPT results')
    return rows


def public(run, cache):
    cache.mkdir(parents=True, exist_ok=True)
    path = cache / f"{run['id']}.json.gz"
    if not path.exists():
        data = subprocess.check_output(['curl', '-fsS', '--retry', '2', '--max-time', '180',
                                        run['results_url']])
        if not data.startswith(b'\x1f\x8b'):
            data = gzip.compress(data, compresslevel=2)
        json.loads(gzip.decompress(data))
        path.write_bytes(data)
    with gzip.open(path) as f:
        return json.load(f)


def peer(entry):
    if entry is None:
        return 'MISSING'
    status = {'O': 'OK', 'P': 'PASS', 'F': 'FAIL', 'E': 'ERROR', 'T': 'TIMEOUT',
              'C': 'CRASH', 'N': 'NOTRUN', 'PF': 'PRECONDITION', 'S': 'SKIP'}
    return verdict(status[entry['s']], *entry['c'])


def area(url):
    parts = url.lstrip('/').split('/')
    return '/'.join(parts[:2]) if parts[0] in ('css', 'html') else parts[0]


def summary(rows, products):
    # Keep every local result. Only compare URLs all products actually ran.
    excluded = {'SKIP', 'NOTRUN', 'MISSING', 'PRECONDITION'}
    counts = collections.defaultdict(collections.Counter)
    for url, (ours, passed, total, *peers) in rows.items():
        for key in ('all', area(url)):
            c = counts[key]
            c['selected'] += 1
            c['local_' + ours] += 1
            c['assertions'] += total
            c['passed_assertions'] += passed
            if excluded.intersection([ours, *peers]):
                continue
            c['shared'] += 1
            c['browse'] += int(ours == 'PASS')
            for product, status in zip(products, peers):
                c[product] += int(status == 'PASS')
                c[product + '_only'] += int(status == 'PASS' and ours != 'PASS')
                c['browse_over_' + product] += int(ours == 'PASS' and status != 'PASS')
    return counts


def compare(out, cache):
    rows = local(out)
    products = [r['browser_name'] for r in RUNS]
    mismatches = collections.defaultdict(list)
    for run in RUNS:
        results = public(run, cache)
        for url, row in rows.items():
            entry = results.get(url)
            row.append(peer(entry))
            if entry and entry['c'][1] != row[2]:
                mismatches[url].append(run['browser_name'])
        del results
    counts = summary(rows, products)
    if not counts['all']['shared']:
        raise ValueError('No shared results')
    counts['all']['different_assertion_counts'] = len(mismatches)
    with (out / 'comparison.tsv').open('w', newline='') as f:
        writer = csv.writer(f, delimiter='\t', lineterminator='\n')
        writer.writerow(['url', 'browse', 'passed', 'total', *products, 'different_assertion_counts'])
        writer.writerows([url, *row, ','.join(mismatches[url])] for url, row in sorted(rows.items()))
    result = dict(revision=REVISION, runs={r['browser_name']: r['id'] for r in RUNS},
                  urls_sha256=hashlib.sha256('\n'.join(sorted(rows)).encode()).hexdigest(),
                  areas=counts)
    (out / 'wpt.json').write_text(json.dumps(result, indent=2, sort_keys=True) + '\n')
    print('Area, shared URLs, full passes, and peer passes missed by Browse')
    fields = ['shared', 'browse', *products, 'ladybird_only', 'chrome_only']
    print('area'.ljust(27), *(k.rjust(9) for k in fields))
    for key in sorted(counts, key=lambda k: (-counts[k]['ladybird_only'], k)):
        print(key.ljust(27), *(str(counts[key][k]).rjust(9) for k in fields))


def aligned(cache):
    """The five archived browsers alone, independent of local runner coverage."""
    products = [r['browser_name'] for r in RUNS]
    rows = {}
    for i, run in enumerate(RUNS):
        for url, entry in public(run, cache).items():
            if url not in rows:
                rows[url] = ['MISSING'] * len(products)
            rows[url][i] = peer(entry)
    areas = collections.defaultdict(collections.Counter)
    shared = []
    for url, states in rows.items():
        if {'MISSING', 'NOTRUN', 'SKIP', 'PRECONDITION'}.intersection(states):
            continue
        shared.append(url)
        for group in ('all', area(url)):
            counts = areas[group]
            counts['shared'] += 1
            for product, state in zip(products, states):
                counts[product] += int(state == 'PASS')
    if not shared:
        raise ValueError('No common public results')
    return dict(revision=REVISION, selected=len(rows), areas=areas,
                urls_sha256=hashlib.sha256('\n'.join(sorted(shared)).encode()).hexdigest(),
                runs={r['browser_name']:r['id'] for r in RUNS})


def visual_peers(out, cache):
    """URL overlap is informative even though pixel protocols differ."""
    with (out / 'visual.tsv').open() as f:
        cases = list(csv.DictReader(f, delimiter='\t'))
    rows = {'/' + r['test']: [r['browse'], r['chrome']] for r in cases}
    if not rows or len(rows) != len(cases):
        raise ValueError('Missing or duplicate visual URLs')
    for run in RUNS:
        results = public(run, cache)
        for url, states in rows.items():
            states.append(peer(results.get(url)))
        del results
    totals = collections.Counter()
    products = ['Browse', 'Local Chrome', *[r['browser_name'].title() for r in RUNS]]
    shared = []
    for url, states in rows.items():
        if {'MISSING', 'NOTRUN', 'SKIP', 'PRECONDITION'}.intersection(states):
            continue
        shared.append(url)
        for product, state in zip(products, states):
            totals[product] += int(state == 'PASS')
    if not shared:
        raise ValueError('No overlapping visual results')
    with (out / 'visual-peers.tsv').open('w', newline='') as f:
        writer = csv.writer(f, delimiter='\t', lineterminator='\n')
        writer.writerow(['url', *products])
        writer.writerows([url, *row] for url, row in sorted(rows.items()))
    result = dict(revision=REVISION, selected=len(rows), shared=len(shared), passes=totals,
                  runs={r['browser_name']: r['id'] for r in RUNS},
                  inputs=hashlib.sha256((out / 'visual.tsv').read_bytes()).hexdigest())
    (out / 'visual-peers.json').write_text(json.dumps(result, indent=2) + '\n')
    return result


def save_aligned(path, data):
    # One area per line keeps archived snapshots easy to diff.
    areas = ',\n'.join('    ' + json.dumps(k) + ': ' + json.dumps(v, sort_keys=True)
                       for k,v in sorted(data['areas'].items()))
    meta = {k:v for k,v in data.items() if k != 'areas'}
    path.write_text(json.dumps(meta, indent=2, sort_keys=True)[:-2] +
                    ',\n  "areas": {\n' + areas + '\n  }\n}\n')
