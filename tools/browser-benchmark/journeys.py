"""Compare public GET responses in two clean, offline renderers. Never submit a form."""
import argparse
import asyncio
from collections import Counter
from contextlib import ExitStack
import hashlib
import json
import os
from pathlib import Path
import tempfile
from urllib.parse import urldefrag

from run import read_cases

HERE = Path(__file__).resolve().parent
SCRIPT = HERE / 'journey.js'
LIMIT = 2 << 20
SCREEN = 635
# What can be asserted mechanically. The original visual/manual task stays alongside it.
FEATURE = {
    'headings': '003 005 015 031 047 049 071 072 074 087 088 089',
    'list': '006 017 023 024 025 026 028 030',
    'code': '008 009 044 046 048 050 051 052 053 054 096',
    'media': '013 016 032 057 059 060 076 077 078 079 080 081 082 083 084 085 091 092',
    'math': '033', 'tables': '034 090 093', 'labels': '094',
    'fields': '065 067 068 069 070', 'footnotes': '018 019',
}
FEATURE = {case: key for key, cases in FEATURE.items() for case in cases.split()}


def probe_hash(driver, row, plan, entry, selector, destination):
    """Pin the requested actions even if a page chooses a different link on replay."""
    data = [driver, row['id'], row['check'], row['marker'], plan, entry, selector, destination]
    return hashlib.sha256(json.dumps(data, ensure_ascii=True).encode()).hexdigest()


def replay_hash(url, data):
    digest = hashlib.sha256()

    def add(content):
        digest.update(len(content).to_bytes(8, 'big'))
        digest.update(content)

    add(url.encode())
    for address, (mime, body) in sorted(data.items()):
        add(address.encode())
        add(mime.encode())
        add(body)
    return digest.hexdigest()


def replayable(mime):
    # page-check use feeds the saved main document to the HTML parser.
    # A PDF or plain text page needs the browser shell's content handler.
    return mime.partition(';')[0].strip().lower() == 'text/html'


async def capture(context, address):
    # Keep document and GET subresources only. A fresh context starts without user data.
    page = await context.new_page()
    saved, pending = {}, []
    size = 0

    async def permit(route):
        req = route.request
        if (req.method != 'GET' or req.resource_type not in
                ('document', 'script', 'stylesheet', 'image', 'font', 'xhr', 'fetch')
                or not req.url.startswith(('http://', 'https://')) or len(saved) >= 80):
            await route.abort()
        else:
            await route.continue_()

    async def keep(response):
        nonlocal size
        if response.status != 200 or size >= 8 << 20:
            return
        try:
            data = await response.body()
            if len(data) <= LIMIT and size + len(data) <= 8 << 20 and len(saved) < 80:
                saved[response.url] = (response.headers.get('content-type', ''), data)
                size += len(data)
        except Exception:
            return

    await context.route_web_socket('**/*', lambda ws: ws.close())
    await context.route('**/*', permit)
    page.on('response', lambda r: pending.append(asyncio.create_task(keep(r))))
    try:
        response = await page.goto(address, wait_until='commit', timeout=15000)
        if not response or response.status != 200:
            return {'status': response.status if response else None}, None
        mime = response.headers.get('content-type', '')
        if not replayable(mime):
            return {'status': 200, 'error': 'NON_HTML', 'type': mime.partition(';')[0]}, None
        url = urldefrag(response.url).url
        body = await asyncio.wait_for(response.body(), 12)
        if len(body) > LIMIT:
            return {'status': 200, 'error': 'DOCUMENT_LIMIT'}, None
        try:
            await page.wait_for_load_state('domcontentloaded', timeout=5000)
        except Exception:
            pass
        await page.wait_for_timeout(600)
        await page.close()
        await asyncio.wait_for(asyncio.gather(*pending), 12)
        saved[url] = (response.headers.get('content-type', 'text/html'), body)
        return {'status': 200, 'responses': len(saved), 'replay_sha256': replay_hash(url, saved),
                'document_sha256': hashlib.sha256(body).hexdigest()}, (url, saved)
    finally:
        await context.close()
        for task in pending:
            if not task.done():
                task.cancel()


def stats(snapshot, marker):
    allowed = ('characters links scroll height width headings tables code media math fields '
               'labels footnotes list captions loaded_images canvases consent_ui alerts').split()
    counts = {k: snapshot[k] for k in allowed if isinstance(snapshot.get(k), (int, float))}
    return {**counts, 'marker': marker.casefold() in snapshot['text'].casefold()}


def scroll_plan(case, height):
    if case in ('012', '014'):
        # Keep Chrome's requested distances fixed across the pair. Record
        # actual positions too so a page clamped at the bottom cannot pass.
        start = height // 2 if case == '014' else 0
        turns = [start + n * SCREEN for n in range(1, 11)]
        return [start, *turns, start, 0] if start else [*turns, 0]
    return [SCREEN, 0]


def scrolled(plan, actual):
    if len(plan) == 2:
        return len(actual) == 2 and actual[0] > 0 and actual[1] == 0
    return actual == plan


def progress(folder):
    """Durable checkpoints survive a timeout without logging page content."""
    path = folder / 'frame.progress'
    if not path.exists():
        return {}
    first = {}
    result = {}
    for line in path.read_text().splitlines():
        parts = line.split()
        if len(parts) != 3:
            continue
        frame, stage, at = parts
        result.update(last_frame=int(frame), last_stage=stage)
        if frame == '0':
            first[stage] = float(at)
    for key, start, end in [('load_ms', 'load', 'loaded'), ('first_frame_ms', 'load', 'encode'),
                            ('snapshot_ms', 'snapshot', 'observe'), ('observe_ms', 'observe', 'done')]:
        if start in first and end in first:
            result[key] = round(first[end] - first[start], 1)
    return result


def tap_outcome(frame, dest):
    # Only export categories. Page data, selectors and URLs stay local.
    hit = frame.get('note')
    if hit in ('missing', 'hidden'):
        return hit
    if not hit:
        return 'no_hit'
    if hit != dest:
        return 'other_hit'
    if 'GET ' + dest in frame['went']:
        return 'requested'
    return 'other_navigation' if any(s.startswith('GET ') for s in frame['went']) else 'no_navigation'


def missing_initiators(frames):
    # page-check's initiator names differ from Chrome's resource types.
    # Older engines do not report them. An absent observation is not zero.
    counts = Counter()
    known = {'script', 'xmlhttprequest', 'fetch', 'img', 'css', 'link', 'iframe', 'track', 'beacon'}
    for frame in frames:
        items = frame.get('missing_initiators')
        if not isinstance(items, list):
            return None
        counts.update(item if isinstance(item, str) and item in known else 'other' for item in items)
    return dict(counts)


ERROR_PHRASES = ('something went wrong', 'please try reloading', 'unable to load',
                 'access denied', 'verify you are human', 'enable javascript')


def replay_flags(snapshot, stats, misses):
    # Diagnostic only. A banner or navigation to an error page does not
    # change any denominator, and a string match alone cannot prove failure.
    text = snapshot['text'].casefold()
    return {'missing_requests': misses > 0, 'missing_marker': not stats['marker'],
            'possible_error_page': any(phrase in text for phrase in ERROR_PHRASES),
            'consent_ui': stats.get('consent_ui', 0) > 0}


def tap_observations(chrome_tap, tap, chrome, start, chrome_flags, browse_flags):
    """Keep both raw outcomes even when the selector may belong to an error view."""
    def suspect(snapshot, flags):
        if not (flags['missing_requests'] and flags['missing_marker'] and flags['possible_error_page']):
            return False
        # Avoid treating long articles about failures or a lone banner as an
        # error view. Only qualify short pages with multiple independent hints.
        if len(snapshot['text']) > 1024 or not (snapshot.get('headings') or snapshot.get('alerts')):
            return False
        text = snapshot['text'].casefold()
        return sum(phrase in text for phrase in ERROR_PHRASES) >= 2

    qualification = None
    if tap is not None:
        peer = suspect(chrome, chrome_flags)
        ours = suspect(start, browse_flags)
        if peer or ours:
            side = 'both' if peer and ours else 'chrome' if peer else 'browse'
            qualification = 'possible_' + side + '_error_view'
    return {'chrome_tap': chrome_tap, 'tap_outcome': tap,
            'tap_destination': tap == 'requested' if tap is not None else None,
            'tap_qualification': qualification}


async def reference(browser, row, url, data):
    context = await browser.new_context(viewport={'width': 536, 'height': 635},
                                        device_scale_factor=2, service_workers='block')
    page = await context.new_page()

    destinations = []
    chrome_misses = Counter()
    tapping = False

    async def replay(route):
        # Observe the request before following it, just like page-check's Ask::Go.
        if tapping and route.request.is_navigation_request():
            if route.request.method == 'GET':
                destinations.append(route.request.url)
            await route.abort()
            return
        item = data.get(route.request.url)
        if item and route.request.method == 'GET':
            await route.fulfill(content_type=item[0], body=item[1])
        else:
            request = route.request
            kind = 'wasm' if request.url.partition('?')[0].lower().endswith('.wasm') else request.resource_type
            chrome_misses[kind] += 1
            await route.abort()

    await context.route_web_socket('**/*', lambda ws: ws.close())
    await context.route('**/*', replay)
    script = SCRIPT.read_text()
    # Use the same destination and control in each replay. Do not submit data.
    prefer = {'023': '.subtext a:last-child', '024': '.titleline > a',
              '025': '.titleline > a', '028': '.next a', '029': '.next a',
              '030': '.next a', '061': '.next a', '062': '.next a'}
    field = 'input.new-todo, input[placeholder]' if row['id'] in ('067','068','069','070') else None
    entry = 'fill ' + field + ' => browse test' if field else None
    try:
        await page.goto(url, timeout=12000)
        await page.wait_for_timeout(5500 if row['id'] == '063' else 600)
        chrome = json.loads(await page.evaluate(script + '.look()'))
        plan = scroll_plan(row['id'], chrome['height'])
        chrome_positions = await page.evaluate("""async plan => {
          const positions = [];
          for (const top of plan) {
            window.scrollTo({top, behavior:'instant'});
            await new Promise(resolve => requestAnimationFrame(() => requestAnimationFrame(resolve)));
            positions.push(Math.round(scrollY));
          }
          return positions;
        }""", plan)
        selector = await page.evaluate("""preferred => {
          const links = Array.from(document.querySelectorAll('a[href]'));
          const a = (preferred && document.querySelector(preferred)) || links.find(e => /^https?:/.test(e.href) && e.getClientRects().length &&
              e.innerText.trim() && !e.href.includes('#'));
          if (!a) return null;
          let path = [];
          for(let e=a; e && e.parentElement; e=e.parentElement)
            path.unshift(e.localName+':nth-child('+(Array.from(e.parentElement.children).indexOf(e)+1)+')');
          return path.join('>');
        }""", prefer.get(row['id']))
        dest = await page.locator(selector).evaluate('a => a.href') if selector else None
        chrome_field = None
        if field and await page.locator(field).count():
            control = page.locator(field).first
            try:
                await control.click(timeout=2500)
                before = await control.input_value(timeout=1000)
                await control.fill('browse test', timeout=2500)
                state = json.loads(await page.evaluate(script + '.look(' + json.dumps(entry) + ')'))
                chrome_field = before != 'browse test' and state['typed'] and state['focused']
            except Exception:
                chrome_field = False
        chrome_tap = None
        if dest and dest.startswith(('http://', 'https://')) and '#' not in dest:
            tapping = True
            try:
                await page.locator(selector).click(timeout=3000, no_wait_after=True)
                await asyncio.sleep(0.5)
            except Exception:
                # An obscured or detached link cannot complete this action.
                pass
            chrome_tap = dest in destinations
        else:
            selector = dest = None
    finally:
        await context.close()

    return chrome, plan, chrome_positions, entry, chrome_field, selector, dest, chrome_tap, chrome_misses


async def evaluate(engine, row, url, data, peer_result):
    chrome, plan, chrome_positions, entry, chrome_field, selector, dest, chrome_tap, chrome_misses = peer_result
    with tempfile.TemporaryDirectory() as tmp:
        folder = Path(tmp)
        index = [f'page\tGET\t{url}\t\t']
        for i, (address, (mime, body)) in enumerate(data.items()):
            if any(c in address + mime for c in '\t\r\n'):
                continue
            index.append(f'200\tGET\t{address}\t{mime}\t{i}')
            (folder / str(i)).write_bytes(body)
        (folder / 'index.tsv').write_text('\n'.join(index) + '\n')
        steps = [f'scroll {top}' for top in plan]
        if entry:
            steps.append(entry)
        if selector:
            steps.append('tap ' + selector)
        (folder / 'steps').write_text('\n'.join(steps))
        env = dict(os.environ, PAGE_CHECK_JOURNEY='1')
        env.pop('PAGE_CHECK_SNAPSHOT', None)
        if row['id'] == '086':
            env['PAGE_CHECK_SNAPSHOT'] = '1'
        proc = await asyncio.create_subprocess_exec(
            engine, 'use', '--saved', folder, folder / 'frame', folder / 'steps', SCRIPT,
            stdout=asyncio.subprocess.DEVNULL, stderr=asyncio.subprocess.DEVNULL, env=env)
        try:
            await asyncio.wait_for(proc.wait(), 60)
        except asyncio.TimeoutError:
            return {'error': 'BROWSE_TIMEOUT', **progress(folder)}
        finally:
            if proc.returncode is None:
                proc.kill()
                await proc.wait()
        timings = progress(folder)
        if proc.returncode:
            return {'error': 'CRASH' if proc.returncode < 0 else 'ENGINE_ERROR', **timings}
        if not timings:
            return {'error': 'INCOMPATIBLE_PAGE_CHECK'}
        for i in range(len(steps)+1):
            if not all((folder / f'frame-{i}.{ext}').is_file() for ext in ('json','png')):
                return {'error': 'MISSING_FRAME', 'frame': i, **timings}
        frames = [json.loads((folder / f'frame-{i}.json').read_text()) for i in range(len(steps)+1)]
        start = frames[0]
        if not isinstance(start.get('text'), str) or any('scroll' not in f for f in frames):
            return {'error': 'OBSERVATION_FAILED', **timings}
        ours, peer = [stats(f, row['marker']) for f in (start, chrome)]
        feature = FEATURE.get(row['id'])
        positions = [f['scroll'] for f in frames[1:len(plan)+1]]
        check_scroll = len(plan) > 2 or peer['height'] > SCREEN
        field_frame = frames[len(plan)+1] if entry else None
        tap = tap_outcome(frames[-1], dest) if dest else None
        misses = sum(s.startswith('fetch ') for f in frames for s in f['went'])
        browse_flags = replay_flags(start, ours, misses)
        chrome_flags = replay_flags(chrome, peer, sum(chrome_misses.values()))
        return {'browse': ours, 'chrome': peer, 'feature': feature, **timings,
                'feature_present': bool(ours[feature]) if feature else None,
                'nonuniform': start['nonuniform'], 'snapshot_bytes': start.get('snapshot_bytes'),
                'chrome_misses': sum(chrome_misses.values()), 'chrome_missing_types': dict(chrome_misses),
                'browse_misses': misses, 'browse_missing_initiators': missing_initiators(frames),
                'browse_flags': browse_flags, 'chrome_flags': chrome_flags,
                'browse_console_count': sum(len(f['wrong']) for f in frames),
                'scroll_plan': plan, 'chrome_positions': chrome_positions, 'browse_positions': positions,
                'chrome_scroll_return': scrolled(plan, chrome_positions) if check_scroll else None,
                'scroll_return': scrolled(plan, positions) if check_scroll else None,
                'chrome_field': chrome_field,
                'browse_field': (field_frame.get('typed') is True and field_frame.get('focused') is True
                                 and field_frame['note'] == 'INPUT') if entry else None,
                **tap_observations(chrome_tap, tap, chrome, start, chrome_flags, browse_flags),
                'step_ms': [f['took'] for f in frames[1:]]}


async def run(engine, out, jobs, channel, ids=None):
    await measure([(engine, out)], jobs, channel, ids)


async def measure(targets, jobs, channel, ids=None):
    """One capture and Chrome control per journey, reused for each target."""
    from playwright.async_api import async_playwright
    probe = hashlib.sha256(SCRIPT.read_bytes() + Path(__file__).read_bytes()).hexdigest()
    rows = [r for r in read_cases() if not ids or r['id'] in ids]
    if not rows or (ids and len(rows) != len(set(ids))):
        raise ValueError('Unknown or missing journey ID')
    binaries = {engine: hashlib.sha256(Path(engine).read_bytes()).hexdigest()
                for engine in {target for target, _ in targets}}
    async with async_playwright() as pw:
        browser = await pw.chromium.launch(channel=channel)
        queue = iter(rows)
        with ExitStack() as files:
            logs = []
            for engine, out in targets:
                out.mkdir(parents=True, exist_ok=True)
                log = files.enter_context((out / 'journeys.jsonl').open('w', buffering=1))
                logs.append((engine, out, log))

            async def work():
                for row in queue:
                    common = {'id': row['id'], 'task': row['check'], 'reference': browser.version,
                              'probe_sha256': probe}
                    stage = 'capture'
                    control = None
                    try:
                        context = await browser.new_context(service_workers='block', accept_downloads=False,
                                                            viewport={'width':536, 'height':635}, device_scale_factor=2)
                        info, replay = await capture(context, row['url'])
                        common.update(info)
                        if replay:
                            stage = 'chrome'
                            control = await asyncio.wait_for(reference(browser, row, *replay), 60)
                            _, plan, _, entry, _, selector, dest, _, _ = control
                            common['probe_sha256'] = probe_hash(probe, row, plan, entry, selector, dest)
                    except Exception as exc:
                        common['error'] = stage + '_' + type(exc).__name__
                    # Alternate the first renderer to distribute ordering effects.
                    for engine, out, log in (logs if int(row['id']) % 2 else reversed(logs)):
                        result = dict(common, engine_sha256=binaries[engine])
                        if control:
                            try:
                                result.update(await evaluate(engine, row, *replay, control))
                            except Exception as exc:
                                result['error'] = 'browse_' + type(exc).__name__
                        print(json.dumps(result), file=log)
                        print(out.name, row['id'], result.get('error', result.get('status')), flush=True)
            await asyncio.gather(*(work() for _ in range(jobs)))
        await browser.close()


if __name__ == '__main__':
    parser = argparse.ArgumentParser(description='Replay the same Chrome capture against multiple page-check builds.')
    parser.add_argument('--before', type=Path, required=True)
    parser.add_argument('--after', type=Path, required=True)
    parser.add_argument('--desktop', type=Path, help='optional page-check built with the Smalt engine')
    parser.add_argument('--out', type=Path, required=True)
    parser.add_argument('--channel', default='chrome')
    parser.add_argument('--jobs', type=int, default=3)
    parser.add_argument('--ids', nargs='+', help='optional list of three-digit case IDs')
    parser.add_argument('--repeat', type=int, default=1, help='replays per build using one captured response set')
    args = parser.parse_args()
    if args.jobs < 1 or args.repeat < 1:
        parser.error('Positive jobs and repeat required')
    runs = []
    for i in range(args.repeat):
        folder = args.out if not i else args.out / f'repeat-{i+1}'
        runs.extend([(args.before.resolve(), folder / 'before'), (args.after.resolve(), folder / 'after')])
        if args.desktop:
            runs.append((args.desktop.resolve(), folder / 'desktop'))
    asyncio.run(measure(runs, args.jobs, args.channel, args.ids))
