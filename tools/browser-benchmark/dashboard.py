"""Generate a portable HTML report. Only complete, attributed measurements are scores."""
import collections
import csv
import hashlib
from html import escape
import json
from pathlib import Path
import re

import wpt


def table(headings, rows, name=''):
    head = ''.join(f'<th scope="col">{escape(str(k))}</th>' for k in headings)
    body = ''.join('<tr>' + ''.join(f'<td>{escape(str(v))}</td>' for v in row)
                   + '</tr>' for row in rows)
    return f'<div class="scroll"><table id="{name}"><thead><tr>{head}</tr></thead><tbody>{body}</tbody></table></div>'


def fraction(n, d):
    return f'{n:,} / {d:,} · {100*n/d:.1f}%' if d else 'Unmeasured'


def peers(data):
    if data['revision'] != wpt.REVISION or data['runs'] != {r['browser_name']:r['id'] for r in wpt.RUNS}:
        raise ValueError('Refresh aligned.json when changing the pinned public runs')
    runs = wpt.RUNS
    totals = data['areas']['all']
    n = totals['shared']
    link = 'https://wpt.fyi/results/?' + '&amp;'.join('run_id=' + str(r['id']) for r in runs)
    parts = ['<h2>Five public engines</h2>',
             f'<p><a href="{link}">Archived WPT runs</a> at <code>{wpt.REVISION[:12]}</code>. '
             f'{n:,} common URLs from {data["selected"]:,} across all suites. '
             'Missing results, skips and unmet preconditions are excluded. Errors and timeouts remain. '
             'A clean harness needs at least one assertion and all must pass. '
             'These are separate builds from the local stable Chrome comparison.</p>']
    parts.append(table(['Browser','Build','OS','Full passes'], [
        [r['browser_name'].title(),r['browser_version'],r['os_name'],
         fraction(totals[r['browser_name']], n)] for r in runs]))
    rows = []
    for key,c in sorted(data['areas'].items(),key=lambda x:-x[1]['shared']):
        if key != 'all':
            rows.append([key,c['shared'],*[c[r['browser_name']] for r in runs]])
    parts.append('<details><summary>Full passes by area</summary>' +
                 table(['Area','Shared',*[r['browser_name'].title() for r in runs]],rows) + '</details>')
    return ''.join(parts)


def platform(data):
    products = ['browse', *data['runs']]
    parts = [f'<h2>Web Platform Tests</h2><p>Revision <code>{data["revision"][:12]}</code>. '
             'Each file needs a complete harness and every reported assertion passing. '
             'The browsers run on different systems. Missing, skipped and unmet preconditions '
             'are outside the common set. Timeouts and errors earn no credit.</p>']
    counts = data['areas']['all']
    shared = counts['shared']
    parts.append(f'<p>{shared:,} shared URLs of {counts["selected"]:,} selected. '
                 f'Browse reported {fraction(counts["passed_assertions"], counts["assertions"])} assertions passing. '
                 f'{counts.get("different_assertion_counts","Unknown")} selected URLs have a different assertion '
                 'count in at least one public run. Equal counts cannot establish identical assertion names.</p>')
    for product in products:
        n = counts.get(product, 0)
        parts.append(f'<div class="bar"><b>{escape(product.title())}</b>'
                     f'<progress aria-label="{escape(product)}" value="{n}" max="{shared}"></progress>'
                     f'<span>{fraction(n,shared)}</span></div>')
    parts.append('<h3>Where peers pass and Browse does not</h3>'
                 '<p>Sorted by cases Ladybird passes that Browse misses. Differences include runner limitations.</p>'
                 '<label>Filter areas <input type="search" id="filter" placeholder="e.g. css/grid"></label>')
    rows = []
    for key, c in sorted(data['areas'].items(), key=lambda x: -x[1].get('ladybird_only', 0)):
        if key != 'all':
            rows.append([key, c['selected'], c.get('shared', 0), *[c.get(k, 0) for k in products],
                         c.get('ladybird_only', 0), c.get('chrome_only', 0)])
    parts.append(table(['Area','Selected','Shared', *[p.title() for p in products],
                        'Ladybird wins','Chrome wins'], rows, 'areas'))
    url = 'https://wpt.fyi/results/?' + '&amp;'.join('run_id=' + str(int(i)) for i in data['runs'].values())
    parts.append(f'<p><a href="{url}">Public runs</a> · <a href="comparison.tsv">All results</a></p>')
    return ''.join(parts)


def capture_source(out):
    stamp = out / 'visual-inputs.json'
    if not stamp.is_file():
        return 'Chrome capture source unavailable.'
    inputs = json.loads(stamp.read_text())
    if 'archive' in inputs:
        digest = escape(inputs['archive'])
        return ('Frozen Chrome archive · '
                f'<a href="visual-inputs.json" title="{digest}">Manifest SHA-256 {digest[:12]}…</a>.')
    return 'Live Chrome capture · <a href="visual-inputs.json">Inputs and hashes</a>.'


def visuals(out):
    with (out / 'visual.tsv').open() as f:
        cases = list(csv.DictReader(f, delimiter='\t'))
    results = []
    with (out / 'eligible.tsv').open() as manifest:
        selected = list(csv.reader(manifest, delimiter='\t'))
    ids = {int(r['id']) for r in cases}
    if len(ids) != len(cases) or any(not 0 <= int(r['id']) < len(selected) or
                                     selected[int(r['id'])][0] != r['test'] for r in cases):
        raise ValueError('Mismatched visual manifest')
    holdout = [r for r in cases if int(r['id']) < 5000]
    paired = bool(cases and 'control' in cases[0])
    for product in (['control'] if paired else []) + ['browse', 'chrome']:
        counts = collections.Counter(r[product] for r in cases)
        prefix = sum(r[product] == 'PASS' for r in holdout)
        results.append([product.title(), fraction(prefix, 5000) if len(holdout)==5000 else 'Pending',
                        fraction(counts['PASS'], len(cases)), counts['FAIL'],
                        counts['INCONCLUSIVE'], sum(counts[k] for k in ('ERROR', 'TIMEOUT', 'CRASH'))])
    same = sum(r['different_pixels'] == '0' for r in cases)
    gaps = collections.Counter(wpt.area('/' + r['test']) for r in cases
                               if r['chrome'] == 'PASS' and r['browse'] == 'FAIL')
    parts = ['<h2>Static rendering</h2>', f'<p>{len(cases):,} measured of {len(selected):,} eligible inputs in this checkout. '
             'Passes compare each engine with its own reference. Uniform identical images are inconclusive.</p>',
             table(['Engine','First 5,000','All measured','Mismatch','Solid pair','Incomplete'], results),
             f'<p>Chrome comparison browser · {escape((out / "chrome-version.txt").read_text())} · 800 × 600. '
             f'{capture_source(out)} '
             f'{same:,} identical test images across engines, including solid images. '
             'Fonts and antialiasing affect this diagnostic. '
             '<a href="visual.tsv">View pixel counts</a> · <a href="eligible.tsv">Eligible inputs</a></p>']
    if paired:
        matched = [r for r in cases if r['chrome'] == 'PASS']
        gained = sum(r['control'] == 'FAIL' and r['browse'] == 'PASS' for r in matched)
        lost = sum(r['control'] == 'PASS' and r['browse'] == 'FAIL' for r in matched)
        complete = [r for r in cases if r['control_pixels'] != '' and r['different_pixels'] != '']
        changes = [int(r['different_pixels']) - int(r['control_pixels']) for r in complete]
        parts.append(f'<h3>Paired control</h3><p>Among {len(matched):,} Chrome passes, '
                     f'{gained:,} mismatches became passes and {lost:,} passes became mismatches. '
                     'These transitions exclude inconclusive and interrupted results.</p>')
        parts.append(table(['Complete test frames','Closer to Chrome','Same pixel count','Farther from Chrome',
                            'Identical before','Identical after'],
                           [[len(changes),sum(n < 0 for n in changes),changes.count(0),sum(n > 0 for n in changes),
                             sum(r['control_pixels']=='0' for r in complete),
                             sum(r['different_pixels']=='0' for r in complete)]]))
    archive = out / 'visual-peers.json'
    run = out / 'visual-peers-run.json'
    if archive.exists() and (not run.exists() or json.loads(run.read_text())['status'] == 'COMPLETE'):
        data = json.loads(archive.read_text())
        if (data['inputs'] == hashlib.sha256((out / 'visual.tsv').read_bytes()).hexdigest()
                and data['revision'] == wpt.REVISION
                and data.get('runs') == {r['browser_name']: r['id'] for r in wpt.RUNS}):
            parts.append(f'<h3>Same paths on wpt.fyi</h3><p>{data["shared"]:,} common paths. '
                         'Archived runs use WPT reference rules, browser fonts and platform settings. '
                         'Only the two local rows use this screenshot protocol. '
                         '<a href="visual-peers.tsv">Individual verdicts</a></p>')
            parts.append(table(['Run','Passes on shared paths'],
                               [[name if name in ('Browse','Local Chrome') else 'Archived ' + name,
                                 fraction(n,data['shared'])] for name,n in data['passes'].items()]))
    parts.append(table(['Area','Chrome pass / Browse mismatch'], gaps.most_common(12)))
    for r in sorted(cases, key=lambda r: int(r['id'])):
        i = int(r['id'])
        if r['chrome'] == 'PASS' and r['browse'] == 'FAIL' and (out / f'{i}-test-browse.png').exists():
            parts.append(f'<h3>{escape(r["test"])}</h3><div class="pair">')
            for product in ('browse','chrome'):
                parts.append(f'<figure><img loading="lazy" src="{i}-test-{product}.png" '
                             f'alt="{product} test image"><figcaption>{product.title()}</figcaption></figure>')
            parts.append('</div>')
            break
    return ''.join(parts)


def replay_diagnostics(done):
    """Describe limitations of the captured inputs without changing any scores."""
    warnings = {'possible_browse_error_view': 'Possible error page in Browse',
                'possible_chrome_error_view': 'Possible error page in Chrome',
                'possible_both_error_view': 'Possible error pages in both'}

    def requests(counts):
        if counts is None:
            return '—'
        return ', '.join(f'{kind} × {n}' for kind, n in sorted(counts.items())) or 'None'

    details, flagged = [], []
    for row in sorted(done, key=lambda r: r['id']):
        warning = warnings.get(row.get('tap_qualification'))
        if warning:
            flagged.append(row['id'])
        measured = 'tap_qualification' in row and row.get('tap_destination') is not None
        details.append([row['id'], warning or ('No warning' if measured else '—'),
                        requests(row.get('browse_missing_initiators')),
                        requests(row.get('chrome_missing_types'))])
    if not details:
        return ''
    note = ('<p>Link checks that may involve an error page include ' +
            escape(', '.join(flagged)) + '. These checks remain in the totals.</p>') if flagged else ''
    return (note + '<details><summary>Replay diagnostics</summary>'
            '<p>Browse groups missing responses by what requested them. Chrome groups them by resource type. '
            'A missing response can change the page. A dash means the observation was unavailable '
            'or inapplicable.</p>' +
            table(['ID', 'Link context', 'Browse missing by initiator', 'Chrome missing by type'], details) +
            '</details>')


def sites(out):
    rows = [json.loads(s) for s in (out / 'journeys.jsonl').read_text().splitlines()]
    if len(rows) != 100 or {r['id'] for r in rows} != {f'{i:03}' for i in range(1, 101)}:
        raise ValueError('A site comparison requires all 100 journey IDs, including failures')
    done = [r for r in rows if 'browse' in r]
    counts = []
    for label, values in [
        ('Paired replays', [bool('browse' in r) for r in rows]),
        ('Chrome marker', [r['chrome']['marker'] for r in done]),
        ('Browse marker', [r['browse']['marker'] for r in done]),
        ('Both markers', [r['browse']['marker'] and r['chrome']['marker'] for r in done]),
        ('Chrome scroll and return', [r.get('chrome_scroll_return') for r in done]),
        ('Browse scroll and return', [r['scroll_return'] for r in done]),
        ('Chrome text entry', [r.get('chrome_field') for r in done]),
        ('Browse text entry', [r.get('browse_field') for r in done]),
        ('Chrome requested expected link', [r.get('chrome_tap') for r in done]),
        ('Browse requested expected link', [r['tap_destination'] for r in done]),
        ('Browse on links working in Chrome', [r['tap_destination'] for r in done if r.get('chrome_tap')]),
        ('Content in Browse when present in Chrome',
         [r['feature_present'] for r in done if r.get('feature') and r['chrome'].get(r['feature'])]),
        ('Requested kind of content present', [r['feature_present'] for r in done]),
    ]:
        counts.append([label, fraction(values.count(True), len(values)-values.count(None))])
    missing = collections.Counter(str(r.get('error',r.get('status'))) for r in rows if 'browse' not in r)
    steps = []

    def outcome(browse, chrome):
        labels = {True:'Pass', False:'Fail', None:'—'}
        return labels[browse] + ' / ' + labels[chrome]

    for r in sorted(rows, key=lambda r: r['id']):
        ours, peer = r.get('browse', {}), r.get('chrome', {})
        steps.append([r['id'], r.get('error', r.get('status', 'Unknown')),
                      outcome(ours.get('marker'), peer.get('marker')),
                      outcome(r.get('scroll_return'), r.get('chrome_scroll_return')),
                      outcome(r.get('tap_destination'), r.get('chrome_tap')),
                      outcome(r.get('browse_field'), r.get('chrome_field')), r['task']])
    return ('<h2>100 public journeys</h2><p>Each check has its own denominator. '
            'A marker checks DOM text, which may still be unreadable. A tap measures navigation intent. '
            'Inspect the original tasks for remaining manual checks.</p>' +
            table(['Observation','Success / applicable'], counts) +
            (table(['No paired result', 'Count'], missing.most_common()) if missing else '') +
            replay_diagnostics(done) +
            '<details><summary>Journey results in Browse / Chrome order</summary>'
            '<p>A dash means the step was unavailable or inapplicable. The task column lists the original '
            'goal for manual verification.</p>' +
            table(['ID','Capture or error','Marker','Scroll','Link','Entry','Task'], steps) +
            '</details><p><a href="journeys.jsonl">Individual steps and unavailable sites</a></p>')


def render(out):
    body = []
    def has(suite, path):
        meta = out / (suite + '-run.json')
        return (out / path).is_file() and (not meta.exists() or json.loads(meta.read_text())['status'] == 'COMPLETE')

    if has('wpt', 'wpt.json') and has('compare', 'wpt.json'):
        body.append(platform(json.loads((out / 'wpt.json').read_text())))
    if has('network', 'network.json'):
        network = json.loads((out/'network.json').read_text())
        body.append('<h2>Fetch and XMLHttpRequest</h2><p>Same URLs, page engine and timeout, '
                    'first with local files, then with dynamic WPT handlers on loopback. '
                    'The runner maps virtual origins to one HTTP port. This does not test TLS. '
                    '<a href="network.tsv">URL and assertion changes</a></p>' +
                    table(['Area','URLs','Offline passes','Server passes','Gained','Lost'],
                          [[area, c['total'], c['offline'], c['dynamic'], c['gained'], c['lost']]
                           for area, c in network['areas'].items()]))
    if has('visual', 'visual.tsv'):
        body.append(visuals(out))
    if has('fixture', 'fixture.json'):
        data = json.loads((out / 'fixture.json').read_text())
        runs = data['runs']
        products = list(runs[0])
        checks = sorted({k for run in runs for entry in run.values() for k in entry.get('checks', {})})
        def status(p, k):
            states = {r[p].get('checks', {}).get(k, 'NO RESULT') for r in runs}
            return '/'.join(sorted(states))
        rows = [[k, *[status(p,k) for p in products]] for k in checks]
        body.append('<h2>Scripted page</h2><p>Same HTML, CSS, JavaScript and SVG in a 536 × 635 viewport '
                    'at 2×. Smalt refers to its Mac page process. <a href="fixture.json">Build and input hashes</a></p>'
                    + table(['Check', *[p.title() for p in products]], rows))
    if has('native','native.json'):
        native = json.loads((out / 'native.json').read_text())
        body.append('<h2>Smalt window on macOS</h2><p>Instrumented Swift window and browser broker on journey 001. '
                    '<a href="native.json">Build hashes and wheel measurements</a></p>' +
                    table(['Action','Observed'], [[k,'Pass' if v else 'Fail'] for k,v in native['checks'].items()]))
    if has('sites','journeys.jsonl'):
        body.append(sites(out))
    if has('js','test262.log'):
        line = re.search(r'^\d+ of the \d+ tests that were run passed.*$', (out/'test262.log').read_text(), re.M)
        if line:
            body.append('<h2>Test262</h2><p>' + escape(line[0]) + '</p>')
    if has('sim','sim/results.json'):
        runs = json.loads((out / 'sim/results.json').read_text())['results']
        body.append('<h2>Kobo simulator</h2>' + table(['Route','Status'], [[r.get('route'),r['status']] for r in runs]))
    if has('device','device.json'):
        hardware = json.loads((out / 'device.json').read_text())
        rows = [[r[k] if r[k] is not None else '—'
                 for k in ('case','step','product','build','firmware','observed','elapsed_ms')]
                for r in hardware['captures'].values()]
        body.append(f'<h2>Physical reader</h2><p>{len(hardware["pairs"])} matched Browse and Nickel checkpoints. '
                    'Operator observations and timings. Screenshots record the framebuffer.</p>' +
                    table(['Case','Step','Product','Build','Firmware','Observed','Time (ms)'],rows))
    if has('safety', 'safety.log'):
        names = re.findall(r'^test tests::(\w+) \.\.\. ok$', (out / 'safety.log').read_text(), re.M)
        body.append('<h2>Safety and endurance</h2>' + table(['Required test','Result'],[[n,'Pass'] for n in names]))
    aligned = out / 'aligned.json'
    if not aligned.exists():
        aligned = wpt.HERE / 'aligned.json'
    if aligned.exists():
        body.append(peers(json.loads(aligned.read_text())))
    stamps = []
    for file in sorted(out.glob('*-run.json')):
        meta = json.loads(file.read_text())
        stamps.append([file.name[:-9], meta['status'], meta['commit'][:10] + (' + edits' if meta['dirty'] else ''),
                       meta['platform'], round(meta.get('elapsed',0))])
    if stamps:
        body.append('<h2>Run history</h2>' + table(['Suite','State','Source','Host','Seconds'], stamps))
    template = (Path(__file__).parent / 'report.html').read_text()
    (out / 'index.html').write_text(template.replace('<!--results-->', '\n'.join(body)))
