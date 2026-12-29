"""Compare public GET responses in two clean, offline renderers. Never submit a form."""
import asyncio
import hashlib
import json
from pathlib import Path
import tempfile
from urllib.parse import urldefrag

from run import read_cases

HERE = Path(__file__).resolve().parent
SCRIPT = HERE / 'journey.js'
LIMIT = 2 << 20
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
               'labels footnotes list captions typed').split()
    counts = {k: snapshot[k] for k in allowed if isinstance(snapshot.get(k), (int, float))}
    return {**counts, 'marker': marker.casefold() in snapshot['text'].casefold()}


async def evaluate(browser, engine, row, url, data):
    context = await browser.new_context(viewport={'width': 536, 'height': 635},
                                        device_scale_factor=2, service_workers='block')
    page = await context.new_page()

    destinations = []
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
            await route.abort()

    await context.route_web_socket('**/*', lambda ws: ws.close())
    await context.route('**/*', replay)
    script = SCRIPT.read_text()
    # Use the same destination and control in each replay. Do not submit data.
    prefer = {'023': '.subtext a:last-child', '024': '.titleline > a',
              '025': '.titleline > a', '028': '.next a', '029': '.next a',
              '030': '.next a', '061': '.next a', '062': '.next a'}
    field = 'input.new-todo, input[placeholder]' if row['id'] in ('067','068','069','070') else None
    try:
        await page.goto(url, timeout=12000)
        await page.wait_for_timeout(5500 if row['id'] == '063' else 600)
        chrome = json.loads(await page.evaluate(script + '.look()'))
        distance = {'012':6350, '014':chrome['height']//2}.get(row['id'], 635)
        chrome_scroll = await page.evaluate("""y => {
          window.scrollTo({top:y, behavior:'instant'});
          const down = scrollY;
          window.scrollTo({top:0, behavior:'instant'});
          return down > 0 && scrollY === 0;
        }""", distance)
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
                await control.fill('browse test', timeout=2500)
                chrome_field = (await control.input_value(timeout=1000)) == 'browse test'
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

    with tempfile.TemporaryDirectory() as tmp:
        folder = Path(tmp)
        index = [f'page\tGET\t{url}\t\t']
        for i, (address, (mime, body)) in enumerate(data.items()):
            if any(c in address + mime for c in '\t\r\n'):
                continue
            index.append(f'200\tGET\t{address}\t{mime}\t{i}')
            (folder / str(i)).write_bytes(body)
        (folder / 'index.tsv').write_text('\n'.join(index) + '\n')
        steps = [f'scroll {distance}', 'scroll 0']
        if field:
            steps.append('type ' + field + ' => browse test')
        if selector:
            steps.append('tap ' + selector)
        (folder / 'steps').write_text('\n'.join(steps))
        proc = await asyncio.create_subprocess_exec(
            engine, 'use', '--saved', folder, folder / 'frame', folder / 'steps', SCRIPT,
            stdout=asyncio.subprocess.DEVNULL, stderr=asyncio.subprocess.DEVNULL)
        try:
            await asyncio.wait_for(proc.wait(), 60)
        except asyncio.TimeoutError:
            return {'error': 'BROWSE_TIMEOUT'}
        finally:
            if proc.returncode is None:
                proc.kill()
                await proc.wait()
        if proc.returncode:
            return {'error': 'CRASH' if proc.returncode < 0 else 'ENGINE_ERROR'}
        frames = [json.loads((folder / f'frame-{i}.json').read_text()) for i in range(len(steps)+1)]
        start, down, back = frames[:3]
        ours, peer = [stats(f, row['marker']) for f in (start, chrome)]
        feature = FEATURE.get(row['id'])
        return {'browse': ours, 'chrome': peer, 'feature': feature,
                'feature_present': bool(ours[feature]) if feature else None,
                'chrome_scroll_return': chrome_scroll if peer['height'] > 635 else None,
                'scroll_return': down['scroll'] > 0 and back['scroll'] == 0 if peer['height'] > 635 else None,
                'chrome_field': chrome_field, 'browse_field': frames[3].get('typed', False) if field else None,
                'chrome_tap': chrome_tap,
                'tap_destination': ('GET ' + dest in frames[-1]['went']) if dest else None,
                'step_ms': [f['took'] for f in frames[1:]]}


async def run(engine, out, jobs, channel, ids=None):
    from playwright.async_api import async_playwright
    rows = [r for r in read_cases() if not ids or r['id'] in ids]
    if not rows:
        raise ValueError('No matching journeys')
    async with async_playwright() as pw:
        browser = await pw.chromium.launch(channel=channel)
        queue = iter(rows)
        with (out / 'journeys.jsonl').open('w', buffering=1) as log:
            async def work():
                for row in queue:
                    result = {'id': row['id'], 'task': row['check'], 'reference': browser.version}
                    stage = 'capture'
                    try:
                        context = await browser.new_context(service_workers='block', accept_downloads=False,
                                                            viewport={'width':536, 'height':635}, device_scale_factor=2)
                        info, replay = await capture(context, row['url'])
                        result.update(info)
                        if replay:
                            stage = 'replay'
                            result.update(await evaluate(browser, engine, row, *replay))
                    except Exception as exc:
                        result['error'] = stage + '_' + type(exc).__name__
                    print(json.dumps(result), file=log)
                    print(row['id'], result.get('error', result.get('status')), flush=True)
            await asyncio.gather(*(work() for _ in range(jobs)))
        await browser.close()
