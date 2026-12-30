"""Rerun every lost visual pass in a fresh directory, keeping the original score."""
import argparse
import asyncio
from collections import Counter
import csv
from html import escape
import json
from pathlib import Path

import visual


def inputs(folder):
    return json.loads((folder / 'visual-inputs.json').read_text())


def losses(folder, control):
    original = inputs(folder)
    if original['control'] != visual.digest(control.read_bytes()):
        raise ValueError('Use the original control renderer')
    if original['driver'] != visual.digest(Path(visual.__file__).read_bytes()):
        raise ValueError('The original visual driver has changed')
    if json.loads((folder / 'visual-run.json').read_text())['status'] != 'COMPLETE':
        raise ValueError('The original visual run did not complete')
    with (folder / 'eligible.tsv').open() as f:
        cases = list(csv.reader(f, delimiter='\t'))[:original['count']]
    if visual.digest(json.dumps(cases).encode()) != original['cases']:
        raise ValueError('The original visual manifest has changed')
    log = folder / 'visual.tsv'
    if next(visual.pending(log, cases), None) is not None:
        raise ValueError('Incomplete visual log')
    with log.open() as f:
        rows = sorted(csv.DictReader(f, delimiter='\t'), key=lambda row: int(row['id']))
    return [(row, cases[int(row['id'])]) for row in rows
            if row['control'] == 'PASS' and row['browse'] != 'PASS']


def classify(old, new):
    if any(old[key] != new[key] for key in
           ('test', 'relation', 'control', 'chrome', 'control_pixels', 'control_reference_pixels')):
        return 'CHECK_INPUTS'
    if new['browse'] == 'PASS':
        return 'RECOVERED'
    return 'MISMATCH' if new['browse'] == 'FAIL' else 'INCOMPLETE'


def report(folder, out, selected):
    original, fresh = inputs(folder), inputs(out)
    if any(original[k] != fresh[k] for k in ('chrome', 'channel', 'viewport', 'driver', 'control')):
        raise ValueError('Changed reference browser, renderer protocol or control')
    counts = Counter()
    sections = []
    with (out / 'visual.tsv').open() as f, (out / 'recheck.tsv').open('w') as log:
        write = csv.writer(log, delimiter='\t', lineterminator='\n').writerow
        write(['original_id', 'test', 'original', 'retest', 'chrome', 'result'])
        rows = sorted(csv.DictReader(f, delimiter='\t'), key=lambda row: int(row['id']))
        if len(rows) != len(selected):
            raise ValueError('Missing retest results')
        for new in rows:
            i = int(new['id'])
            old = selected[i][0]
            result = classify(old, new)
            counts[result] += 1
            write([old['id'], old['test'], old['browse'], new['browse'], new['chrome'], result])
            sections.append(f'<section class="{result}"><h2>{result} · {escape(old["test"])}</h2>'
                            f'<p>Case {int(old["id"])} · {escape(old["relation"])} · '
                            f'{escape(old["browse"])} → {escape(new["browse"])} · '
                            f'Chrome {escape(new["chrome"])}</p>')
            if (out / f'{i}-test-browse.png').is_file():
                for frame in ('test', 'ref'):
                    sections.append('<div>')
                    for product in ('control', 'browse', 'chrome'):
                        png = f'{i}-{frame}-{product}.png'
                        sections.append(f'<a href="{png}">{product.title()} · {frame}'
                                        f'<img loading="lazy" alt="{product} {frame}" src="{png}"></a>')
                    sections.append('</div>')
            sections.append('</section>')
    summary = ' · '.join(f'{k} {n}' for k, n in sorted(counts.items()))
    (out / 'index.html').write_text(
        '<!doctype html><meta charset=utf-8><title>Visual regressions</title>'
        '<style>body{font:16px system-ui;margin:3%;color:#193446}h2{font-size:17px;'
        'overflow-wrap:anywhere;margin-top:2em}div{display:grid;gap:1em;grid-template-columns:'
        'repeat(3,minmax(0,1fr));margin-bottom:1em}img{display:block;width:100%;outline:1px solid #abc}'
        'a{color:#075e75}input:checked~section.RECOVERED{display:none}'
        'section{border-top:1px solid #ccc;margin-top:1em}</style><h1>Retest of lost passes</h1>'
        f'<p>{summary}</p><p>This targeted run leaves the full result unchanged. '
        'Previews cover the first 80 cases when all frames are available. Open an image at full size.</p>'
        '<a href="recheck.tsv">Verdicts</a> · <a href="visual-inputs.json">Build hashes</a> · '
        '<input id="hide" type="checkbox"><label for="hide">Hide recovered cases</label>'
        + ''.join(sections))
    print(summary, out / 'index.html')


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('original', type=Path)
    for name in ('renderer', 'control-renderer', 'wpt', 'out'):
        parser.add_argument('--' + name, required=True, type=Path)
    parser.add_argument('--jobs', type=int, default=2)
    args = parser.parse_args()
    if args.jobs < 1:
        parser.error('Use at least one worker')
    selected = losses(args.original, args.control_renderer)
    if not selected:
        print('No lost passes')
        return
    cases = [case for _, case in selected]
    suite = args.wpt.resolve()
    for case in cases:
        for path in case[:2]:
            if visual.source(suite, path) is None:
                raise ValueError(f'Ineligible input: {path}')
    args.out.mkdir(parents=True)
    with (args.out / 'eligible.tsv').open('w') as f:
        csv.writer(f, delimiter='\t', lineterminator='\n').writerows(cases)
    asyncio.run(visual.measure(args.renderer, suite, args.out, cases, args.jobs,
                               inputs(args.original)['channel'], control=args.control_renderer))
    report(args.original, args.out, selected)


if __name__ == '__main__':
    main()
