"""Independent static WPT holdout. Both engines receive the same bytes offline."""
import asyncio
import collections
import csv
import hashlib
from html.parser import HTMLParser
import io
import json
from pathlib import Path
import re
import struct
from urllib.parse import urljoin, urlsplit

from wpt import HERE, AREAS, SUPPORT, VISUAL

SIZE = (800, 600)
ROOTS = ('css', 'html', 'mathml')
FOCUS = tuple(AREAS + SUPPORT + VISUAL)
# No script, font or image fetching in this lane. The live fixture covers those.
DEPENDENCY = re.compile(rb'<(?:script|img|svg|iframe|object|video|canvas|embed|audio|base)\b|'
                        rb'\b(?:src|srcset|onload)\s*=|url\s*\(|@import|\bahem\b|'
                        rb'\bstylesheet\b|reftest-wait|name=["\']?fuzzy|http-equiv=["\']?refresh', re.I)


class Links(HTMLParser):
    def __init__(self):
        super().__init__()
        self.refs = []

    def handle_starttag(self, tag, attrs):
        a = dict(attrs)
        if tag == 'link' and a.get('rel') in ('match', 'mismatch'):
            self.refs.append((a['rel'], a.get('href') or ''))


def digest(data):
    return hashlib.sha256(data).hexdigest()


def source(suite, path):
    file = suite / path
    if (not file.resolve().is_relative_to(suite) or not file.is_file()
            or file.suffix not in ('.html', '.htm', '.xht', '.xhtml') or file.stat().st_size > 2 << 20
            or file.with_name(file.name + '.headers').exists()):
        return None
    data = file.read_bytes()
    if not data or DEPENDENCY.search(data):
        return None
    return data


def reference(test, body):
    links = Links()
    links.feed(body.decode('utf-8', 'replace'))
    if len(links.refs) != 1:
        return None
    relation, ref = links.refs[0]
    u = urlsplit(urljoin('/' + test, ref))
    if not ref or u.scheme or u.netloc or u.query or u.fragment or u.path == '/' + test:
        return None
    return relation, u.path.lstrip('/')


def focused(path):
    # Git cone mode checks out immediate children of each ancestor too.
    return (path.split('/')[0] in ROOTS and
            any(path.startswith(d + '/') or d.startswith(path.rpartition('/')[0] + '/')
                for d in FOCUS))


def cohort(suite, full=False):
    suite = suite.resolve()
    old = HERE.parents[1] / 'apps/browser/tests/wpt'
    old_hashes = set()
    for name in ('visual', 'expanded', 'additional'):
        for line in (old / (name + '.tsv')).read_text().splitlines():
            old_hashes.add(line.split('\t')[2])
    seen = set()
    # Keep the original holdout as a stable prefix, even in a full checkout.
    for extension in ([False, True] if full else [False]):
        groups = collections.defaultdict(list)
        roots = [suite] if extension else [suite / r for r in ROOTS]
        for root in roots:
            for file in sorted(root.rglob('*')):
                if file.suffix not in ('.html', '.htm', '.xht', '.xhtml'):
                    continue
                test = file.relative_to(suite).as_posix()
                if test.startswith('.git/') or (not extension and not focused(test)):
                    continue
                body = source(suite, test)
                if not body or b'match' not in body or b'<link' not in body:
                    continue
                sha = digest(body)
                if sha in seen or (not extension and sha in old_hashes):
                    continue
                link = reference(test, body)
                if not link:
                    continue
                relation, ref = link
                if not extension and not focused(ref):
                    continue
                target = source(suite, ref)
                if target is None or body == target:
                    continue
                seen.add(sha)
                area = '/'.join(test.split('/')[:2])
                groups[area].append((test, ref, relation, sha, digest(target)))
        yield from balance(groups)


def balance(groups):
    # Fix the order before observing any outcomes. Round-robin avoids a CSS2 prefix.
    for rows in groups.values():
        rows.sort(key=lambda row: digest(('browse-v1/' + row[0]).encode()))
    for i in range(max(map(len, groups.values()), default=0)):
        for name in sorted(groups):
            if i < len(groups[name]):
                yield groups[name][i]


def select(suite, out, full=False):
    rows = list(cohort(suite, full))
    with (out / 'eligible.tsv').open('w') as f:
        csv.writer(f, delimiter='\t', lineterminator='\n').writerows(rows)
    print(len(rows), 'distinct eligible cases', flush=True)
    return rows


def difference(left, right):
    from PIL import ImageChops
    if left.size != SIZE or right.size != SIZE:
        raise ValueError('Incorrect viewport')
    r, g, b = ImageChops.difference(left, right).split()
    return SIZE[0] * SIZE[1] - ImageChops.lighter(ImageChops.lighter(r, g), b).histogram()[0]


def score(left, right, relation):
    changed = difference(left, right)
    if not changed and all(lo == hi for lo, hi in left.getextrema()):
        return 'INCONCLUSIVE'
    return 'PASS' if (changed == 0) == (relation == 'match') else 'FAIL'


class Worker:
    def __init__(self, program):
        self.program, self.proc = program, None

    async def close(self):
        if self.proc:
            if self.proc.returncode is None:
                self.proc.kill()
            await self.proc.wait()
            self.proc = None

    async def render(self, data, xml):
        from PIL import Image
        if not self.proc:
            self.proc = await asyncio.create_subprocess_exec(
                self.program, stdin=asyncio.subprocess.PIPE, stdout=asyncio.subprocess.PIPE)
        self.proc.stdin.write(struct.pack('>BI', xml, len(data)) + data)
        await self.proc.stdin.drain()
        size, = struct.unpack('>I', await self.proc.stdout.readexactly(4))
        if size != 3 * SIZE[0] * SIZE[1]:
            raise ValueError('No complete RGB frame')
        return Image.frombytes('RGB', SIZE, await self.proc.stdout.readexactly(size))


def pending(log, cases, archived=None):
    completed = set()
    timed_out = {}
    if log.exists():
        with log.open() as source:
            for row in csv.DictReader(source, delimiter='\t'):
                i = int(row['id'])
                if (i in completed or not 0 <= i < len(cases) or cases[i][0] != row['test']
                        or cases[i][2] != row['relation'] or not row['browse'] or not row['chrome']
                        or row['reference_pixels'] is None
                        or ('control' in row and (not row['control'] or row['control_reference_pixels'] is None))):
                    raise ValueError('Corrupt or unrelated visual log')
                if archived:
                    # A resumed row skips pair(), including its integrity check.
                    # Read each previously used frame once, keeping only its status.
                    test, ref = cases[i][:2]
                    for name in (test, ref):
                        if name not in timed_out:
                            timed_out[name] = isinstance(archived(name), TimeoutError)
                    if (timed_out[test] or timed_out[ref]) != (row['chrome'] == 'TIMEOUT'):
                        raise ValueError('Chrome timeout does not match archive')
                    for name, fields in ((test, ('different_pixels', 'control_pixels')),
                                         (ref, ('reference_pixels', 'control_reference_pixels'))):
                        if timed_out[name] and any(row.get(k) for k in fields):
                            raise ValueError('Pixel score for missing Chrome frame')
                completed.add(i)
    return ((i, case) for i, case in enumerate(cases) if i not in completed)


def documents(cases):
    return {row[i]: row[i + 3] for row in cases for i in (0, 1)}


def capture_inputs(cases, version, channel):
    return dict(protocol=1, chrome=version, channel=channel, viewport=list(SIZE),
                cases=digest(json.dumps(cases).encode()), count=len(documents(cases)))


def frame_path(root, test):
    return root / 'frames' / (digest(test.encode()) + '.png')


def open_archive(root, cases, version, channel):
    raw = (root / 'chrome-frames.json').read_bytes()
    header = json.loads(raw)
    hashes = header.pop('sha256')
    timeouts = set(header.pop('timeouts', []))
    if (header != capture_inputs(cases, version, channel)
            or set(hashes) & timeouts or set(hashes) | timeouts != set(documents(cases))):
        raise ValueError('Chrome archive does not match the browser and corpus')

    def read(test):
        if test in timeouts:
            return TimeoutError(test)
        data = frame_path(root, test).read_bytes()
        if digest(data) != hashes[test]:
            raise ValueError(f'Chrome frame changed: {test}')
        return data
    return digest(raw), read


async def offline_page(chrome, response):
    async def serve(route):
        answer = response.get(route.request.url)
        if answer:
            await route.fulfill(body=answer[0], content_type=answer[1])
        else:
            await route.abort()

    page = await chrome.new_page(viewport={'width': SIZE[0], 'height': SIZE[1]},
                                 device_scale_factor=1, java_script_enabled=False,
                                 service_workers='block')
    page.set_default_timeout(10000)
    await page.route('**/*', serve)
    return page


def document(suite, path, expected, response):
    data = (suite / path).read_bytes()
    if digest(data) != expected:
        raise ValueError(f'Changed WPT bytes: {path}')
    xml = path.endswith(('.xht', '.xhtml'))
    url = 'https://bench.test/' + path
    response.clear()
    response[url] = (data, 'application/xhtml+xml' if xml else 'text/html')
    return data, xml, url


async def record(suite, out, cases, jobs, channel):
    """Publish a reusable archive once every document has a frame or an explicit timeout."""
    from PIL import Image
    from playwright.async_api import async_playwright
    (out / 'frames').mkdir()
    queue = iter(documents(cases).items())
    hashes = {}
    timeouts = []
    from playwright.async_api import TimeoutError as ChromeTimeout
    async with async_playwright() as pw:
        chrome = await pw.chromium.launch(channel=channel, headless=True)
        header = capture_inputs(cases, chrome.version, channel)

        async def task():
            response = {}
            page = await offline_page(chrome, response)
            for test, expected in queue:
                _, _, url = document(suite, test, expected, response)
                try:
                    await page.goto(url)
                    png = await page.screenshot()
                except ChromeTimeout:
                    # Retain the missing peer verdict without inventing
                    # pixels or preventing both Rust engines from running.
                    timeouts.append(test)
                    await page.close()
                    page = await offline_page(chrome, response)
                    continue
                if Image.open(io.BytesIO(png)).size != SIZE:
                    raise ValueError(f'Incorrect viewport: {test}')
                frame_path(out, test).write_bytes(png)
                hashes[test] = digest(png)
            await page.close()

        await asyncio.gather(*(task() for _ in range(jobs)))
        await chrome.close()
    if len(hashes) + len(timeouts) != header['count']:
        raise RuntimeError('Incomplete Chrome archive')
    (out / 'chrome-frames.json').write_text(json.dumps(dict(header, sha256=hashes, timeouts=timeouts)))


async def measure(program, suite, out, cases, jobs, channel, resume=False, control=None, archive=None):
    from PIL import Image
    from playwright.async_api import async_playwright
    async with async_playwright() as pw:
        chrome = await pw.chromium.launch(channel=channel, headless=True)
        path = out / 'visual.tsv'
        stamp = out / 'visual-inputs.json'
        identity = dict(control=digest(control.read_bytes()) if control else None,
                        renderer=digest(program.read_bytes()), chrome=chrome.version,
                        channel=channel, viewport=list(SIZE), driver=digest(Path(__file__).read_bytes()),
                        cases=digest(json.dumps(cases).encode()), count=len(cases))
        cached = None
        if archive:
            identity['archive'], cached = open_archive(archive, cases, chrome.version, channel)
        if resume and (not stamp.exists() or json.loads(stamp.read_text()) != identity):
            raise ValueError('Resume requires identical browsers, script and inputs')
        if not resume:
            path.write_text('')
        stamp.write_text(json.dumps(identity, indent=2) + '\n')
        queue = pending(path, cases, cached)
        (out / 'chrome-version.txt').write_text(chrome.version + '\n')
        with path.open('a', buffering=1) as log:
            write = csv.writer(log, delimiter='\t', lineterminator='\n').writerow
            if not path.stat().st_size:
                write(['id', 'test', 'relation', 'browse', 'chrome', 'different_pixels', 'reference_pixels']
                      + (['control', 'control_pixels', 'control_reference_pixels'] if control else []))

            async def task():
                workers = [Worker(program)] + ([Worker(control)] if control else [])
                response = {}

                page = None if cached else await offline_page(chrome, response)

                async def snapshot(url, png):
                    if isinstance(png, TimeoutError):
                        raise png
                    if png is None:
                        await page.goto(url)
                        png = await page.screenshot()
                    return Image.open(io.BytesIO(png)).convert('RGB')

                async def pair(path, expected):
                    data, xml, url = document(suite, path, expected, response)
                    # Archive integrity errors invalidate the whole run.
                    png = cached(path) if cached else None
                    frames = await asyncio.gather(snapshot(url, png), *(
                        asyncio.wait_for(w.render(data, xml), 12) for w in workers
                    ), return_exceptions=True)
                    for worker, frame in zip(workers, frames[1:]):
                        if isinstance(frame, Exception):
                            await worker.close()
                    return frames

                try:
                    for i, (test, ref, relation, a, b) in queue:
                        left = await pair(test, a)
                        right = await pair(ref, b)
                        results = []
                        for x, y in zip(left, right):
                            err = next((v for v in (x, y) if isinstance(v, Exception)), None)
                            if err is None:
                                results.append(score(x, y, relation))
                            elif isinstance(err, (asyncio.IncompleteReadError, BrokenPipeError)):
                                results.append('CRASH')
                            elif 'Timeout' in type(err).__name__:
                                results.append('TIMEOUT')
                            else:
                                results.append('ERROR')
                        def diffs(index):
                            return [difference(frames[index], frames[0])
                                    if isinstance(frames[index], Image.Image) and isinstance(frames[0], Image.Image)
                                    else '' for frames in (left, right)]

                        extra = [results[2], *diffs(2)] if control else []
                        write([i, test, relation, results[1], results[0], *diffs(1), *extra])
                        if page and results[0] not in ('PASS', 'FAIL', 'INCONCLUSIVE'):
                            # A crashed tab otherwise invalidates every later pair on this worker.
                            await page.close()
                            page = await offline_page(chrome, response)
                        if i < 80 and all(isinstance(v, Image.Image) for v in left + right):
                            for role, frames in [('test', left), ('ref', right)]:
                                for product, image in zip(('chrome', 'browse', 'control'), frames):
                                    image.save(out / f'{i}-{role}-{product}.png')
                finally:
                    for worker in workers:
                        await worker.close()
                    if page:
                        await page.close()

            await asyncio.gather(*(task() for _ in range(jobs)))
        await chrome.close()
        if next(pending(path, cases), None) is not None:
            raise RuntimeError('Incomplete visual results')
