#!/usr/bin/env python3
"""Run one or more browser benchmarks and write an offline comparison report."""
import argparse
import asyncio
import json
import hashlib
import os
from pathlib import Path
import platform
import re
import subprocess
import sys
import time

import wpt

ROOT = Path(__file__).resolve().parents[2]
TARGET = Path(os.environ.get('CARGO_TARGET_DIR', ROOT / 'target')).resolve()
MAC = Path('/Applications/Smalt.app/Contents/MacOS/browse-engine')
SUITES = ('fixture', 'chrome', 'visual', 'visual-peers', 'wpt', 'compare', 'peers', 'network', 'sites', 'native', 'safety', 'sim', 'js', 'report')
GATES = (
    'post_review_does_not_send_and_cancel_returns_to_form',
    'a_failed_fetch_explains_offers_retry_and_leaves_history_alone',
    'cancelling_a_load_stays_on_the_page_and_ignores_a_late_answer',
    'a_second_file_never_replaces_the_one_on_its_way_and_a_kept_one_opens_once',
    'files_asked_for_together_are_kept_one_after_another_as_distinct_files',
    'ordinary_http_links_upgrade_before_fetch_and_history',
    'clearing_history_requires_confirmation_and_preserves_bookmarks',
    'browser_endurance',
)


def command(args, path, seconds=3600):
    print('Running', *args, flush=True)
    with path.open('w') as log:
        subprocess.run(args, stdout=log, stderr=subprocess.STDOUT, timeout=seconds, check=True)


def build(project, program):
    manifest = ROOT / 'tools' / project / 'Cargo.toml'
    subprocess.run(['cargo', 'build', '--locked', '--manifest-path', manifest,
                    '--profile', 'checked', '--target-dir', TARGET], check=True)
    return TARGET / 'checked' / program


def safety(out):
    base = ['cargo', 'test', '--locked', '-p', 'kobo-browser', '--bin', 'kobo-browser']
    command([*base, '--', '--include-ignored', '--exact', *['tests::' + case for case in GATES]],
            out / 'safety.log', 1200)
    lines = (out / 'safety.log').read_text().splitlines()
    missing = [case for case in GATES if f'test tests::{case} ... ok' not in lines]
    if missing:
        raise RuntimeError(f'Missing required safety or endurance tests: {missing}')


def exercise(name, args):
    out = args.out
    if name in ('fixture', 'sites', 'wpt', 'network'):
        if args.engine is None:
            args.engine = build('page-check', 'page-check')
    if name == 'fixture':
        import fixture
        result = fixture.run(args.engine, out, args.channel, args.smalt, args.repeat)
        for row in result['runs']:
            for product, response in row.items():
                if 'runner_error' in response or response['checks']['viewport'] != 'PASS':
                    raise RuntimeError(f'Invalid fixture run for {product}')
    elif name in ('chrome', 'visual'):
        import visual
        full = args.limit == 0
        root = args.wpt or TARGET / ('browse-markup' if full else 'browse-wpt')
        wpt.checkout(root, full)
        if any(not (root / d).is_dir() for d in wpt.VISUAL):
            raise ValueError('Missing visual test directories')
        cases = visual.select(root, out, full)
        if args.limit > len(cases):
            raise ValueError('Requested more tests than the eligible population')
        if name == 'chrome':
            return asyncio.run(visual.record(root, out, cases[:args.limit or None],
                                             args.jobs, args.channel))
        if not args.renderer:
            subprocess.run(['cargo', 'build', '--profile', 'test', '--locked', '-p',
                            'kobo-browser', '--example', 'browse_visual'], check=True)
            args.renderer = TARGET / 'debug/examples/browse_visual'
        asyncio.run(visual.measure(args.renderer, root, out, cases[:args.limit or None],
                                   args.jobs, args.channel, args.resume, args.control_renderer,
                                   args.chrome_frames))
    elif name in ('wpt', 'compare'):
        if name == 'wpt':
            wpt.run(args.engine, args.wpt or TARGET / 'browse-wpt', out, args.jobs, args.server)
        wpt.compare(out, TARGET / 'wpt-public')
    elif name == 'visual-peers':
        wpt.visual_peers(out, TARGET / 'wpt-public')
    elif name == 'peers':
        data = wpt.aligned(TARGET / 'wpt-public')
        wpt.save_aligned(out / 'aligned.json', data)
    elif name == 'network':
        import network
        network.run(args.engine, args.wpt or TARGET / 'browse-network', out, args.jobs)
    elif name == 'sites':
        import journeys
        asyncio.run(journeys.run(args.engine, out, args.jobs, args.channel))
    elif name == 'native':
        import mac
        mac.run(args.mac_source, args.smalt or MAC, out)
    elif name == 'safety':
        safety(out)
    elif name == 'sim':
        command([sys.executable, 'scripts/check-apps-sim.py', '--all-routes', '--out',
                 out / 'sim', 'browser'], out / 'sim.log')
        rows = json.loads((out / 'sim/results.json').read_text())['results']
        expected = 1 + len(list((ROOT / 'apps/browser').glob('drive-*.kobo')))
        if len(rows) != expected or any(r['status'] != 'pass' for r in rows):
            raise ValueError('Incomplete simulator routes')
    elif name == 'js':
        js = build('js-check', 'js-check')
        command([js, 'conformance', '--suite', args.test262, '--jobs', str(args.jobs),
                 '--time-limit', '30', '--list-failures', out / 'test262.fail'], out / 'test262.log', 7200)
        if not (out / 'test262.fail').is_file() or not re.search(
                r'^\d+ of the [1-9]\d* tests that were run passed', (out/'test262.log').read_text(), re.M):
            raise ValueError('Missing or empty Test262 report')


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('suites', nargs='+', choices=SUITES)
    parser.add_argument('--out', type=Path, default=TARGET / 'browser-report')
    parser.add_argument('--engine', type=Path, help='existing page-check executable')
    parser.add_argument('--control-renderer', type=Path, help='also score a control build on the same Chrome frames')
    parser.add_argument('--chrome-frames', type=Path, help='reuse a matching chrome suite archive')
    parser.add_argument('--renderer', type=Path, help='existing browse_visual executable')
    parser.add_argument('--mac-source', type=Path, help='desktop/browse-macos tree for native window tests')
    parser.add_argument('--smalt', type=Path, nargs='?', const=MAC, help='include installed Mac page process')
    parser.add_argument('--wpt', type=Path, help='existing pinned WPT checkout')
    parser.add_argument('--server', help='optional local WPT server HOST:PORT')
    parser.add_argument('--test262', type=Path, default=Path(os.environ.get('TEST262', 'test262')))
    parser.add_argument('--limit', type=int, default=5000, help='visual cases, 0 for every eligible case')
    parser.add_argument('--resume', action='store_true', help='resume identical visual inputs')
    parser.add_argument('--channel', default='chrome')
    parser.add_argument('--jobs', type=int, default=3)
    parser.add_argument('--repeat', type=int, default=1)
    args = parser.parse_args()
    if 'native' in args.suites and (sys.platform != 'darwin' or not args.mac_source):
        parser.error('native requires a Mac and --mac-source')
    if args.smalt and (sys.platform != 'darwin' or not args.smalt.is_file()
                       or not {'fixture','native'}.intersection(args.suites)):
        parser.error('--smalt requires fixture or native, macOS and a Smalt page engine')
    if args.jobs < 1 or args.limit < 0 or args.repeat < 1:
        parser.error('Positive jobs and repeat required, limit must be nonnegative')
    for key in ('out', 'engine', 'chrome_frames', 'renderer', 'control_renderer', 'wpt', 'test262', 'mac_source', 'smalt'):
        value = getattr(args, key)
        if value:
            setattr(args, key, value.resolve())
    os.chdir(ROOT)
    out = args.out
    out.mkdir(parents=True, exist_ok=True)
    errors = []
    for name in args.suites:
        if name == 'report':
            continue
        if (name == 'visual-peers' and 'visual' in errors) or (name == 'compare' and 'wpt' in errors):
            continue
        info = dict(commit=wpt.git(ROOT, 'rev-parse', 'HEAD'), platform=platform.platform(),
                    dirty=bool(wpt.git(ROOT, 'status', '--porcelain')), started=time.time(),
                    status='RUNNING', server=bool(args.server) or name == 'network')
        if name in ('visual', 'chrome'):
            info.update(requested=args.limit, channel=args.channel,
                        replayed=bool(name == 'visual' and args.chrome_frames))
        if name == 'js':
            info['suite'] = str(args.test262.name)
            if (args.test262 / '.git').exists():
                info['test262_revision'] = wpt.git(args.test262, 'rev-parse', 'HEAD')
                info['test262_dirty'] = bool(wpt.git(args.test262, 'status', '--porcelain'))
        if name in ('wpt', 'chrome', 'visual', 'peers', 'compare', 'network'):
            info['wpt_revision'] = wpt.REVISION
        meta = out / (name + '-run.json')
        meta.write_text(json.dumps(info))
        try:
            exercise(name, args)
            binary = args.renderer if name == 'visual' else args.engine if name in ('fixture','wpt','sites','network') else None
            if binary:
                info['binary_sha256'] = hashlib.sha256(binary.read_bytes()).hexdigest()
            info['status'] = 'COMPLETE'
        except Exception as exc:
            errors.append(name)
            info['status'] = 'FAILED'
            print(f'{name}: {exc}', file=sys.stderr)
        info['elapsed'] = time.time() - info['started']
        meta.write_text(json.dumps(info, indent=2) + '\n')
    import dashboard
    dashboard.render(out)
    print(out / 'index.html')
    return int(bool(errors))


if __name__ == '__main__':
    sys.exit(main())
