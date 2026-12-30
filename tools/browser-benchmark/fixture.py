"""Exercise the same local document and subresources in three page implementations."""
import hashlib
import json
from pathlib import Path
import re
import selectors
import struct
import subprocess
import tempfile
import time

HERE = Path(__file__).resolve().parent
BASE = 'https://bench.test/'
URL = BASE + 'index.html'
TYPES = {'index.html': 'text/html; charset=utf-8', 'checks.js': 'text/javascript',
         'layout.css': 'text/css', 'dot.svg': 'image/svg+xml'}
FILES = {BASE + name: (kind, (HERE / 'fixture' / name).read_bytes())
         for name, kind in TYPES.items()}
NAMES = re.findall(r'^  "([^"]+)":', FILES[BASE + 'checks.js'][1].decode(), re.M)
WIDTH, HEIGHT, SCALE = 536, 635, 2


def decode(title):
    match = re.fullmatch(r'RESULT-([10E]+)', title)
    if not match or len(match[1]) != len(NAMES) or not NAMES or len(set(NAMES)) != len(NAMES):
        raise ValueError(f'Incomplete result: {title[:120]}')
    return dict(zip(NAMES, [{'1': 'PASS', '0': 'FAIL', 'E': 'ERROR'}[v] for v in match[1]]))


def browse(engine, out):
    # Saved responses keep the network out of the measurement, including on retries.
    with tempfile.TemporaryDirectory() as folder:
        root = Path(folder)
        index = [f'page\tGET\t{URL}\t\t']
        for url, (kind, data) in FILES.items():
            name = url.split('/')[-1]
            (root / name).write_bytes(data)
            index.append(f'200\tGET\t{url}\t{kind}\t{name}')
        (root / 'index.tsv').write_text('\n'.join(index) + '\n')
        p = subprocess.run([engine, 'paint', '--saved', root, '--eval', 'document.title',
                            out / 'browse'], capture_output=True, text=True, timeout=30)
        (out / 'browse.log').write_text(p.stdout + p.stderr)
        p.check_returncode()
        title = re.search('^eval: (.*)$', p.stdout, re.M)
        if not title or not (out / 'browse-0.png').is_file():
            raise ValueError('Missing result or screenshot, see browse.log')
        return decode(title[1])


def chrome(out, channel):
    from playwright.sync_api import sync_playwright

    def serve(route):
        answer = FILES.get(route.request.url)
        if answer is None:
            route.abort()
        else:
            route.fulfill(content_type=answer[0], body=answer[1])

    with sync_playwright() as pw:
        browser = pw.chromium.launch(channel=channel, headless=True)
        page = browser.new_page(viewport={'width': WIDTH, 'height': HEIGHT},
                                device_scale_factor=SCALE, service_workers='block')
        page.route('**/*', serve)
        page.goto(URL, timeout=15000)
        page.wait_for_function("document.title.startsWith('RESULT-')", timeout=10000)
        page.screenshot(path=out / 'chrome.png')
        return browser.version, decode(page.title())


def send(pipe, kind, *values):
    body = bytearray(kind + bytes(4))
    for value in values:
        data = value if isinstance(value, bytes) else str(value).encode()
        body.extend(struct.pack('>I', len(data)))
        body.extend(data)
    pipe.write(struct.pack('>I', len(body)) + body)
    pipe.flush()


def fields(body):
    pos = 5
    while pos < len(body):
        length, = struct.unpack_from('>I', body, pos)
        pos += 4
        if pos + length > len(body):
            raise ValueError('Short Smalt message')
        yield body[pos:pos + length]
        pos += length


def smalt(engine):
    # Only this repository's fixture. Never pass external URLs, profiles, or user data
    # to the standalone page process. The browser's broker is not under test here.
    with subprocess.Popen([engine, 'page'], stdin=subprocess.PIPE, stdout=subprocess.PIPE,
                          stderr=subprocess.DEVNULL) as proc, selectors.DefaultSelector() as sel:
        try:
            sel.register(proc.stdout, selectors.EVENT_READ)
            send(proc.stdin, b'I', WIDTH, HEIGHT, SCALE, URL, 200, FILES[URL][1],
                 '', 'content-type', FILES[URL][0])
            end = time.monotonic() + 15
            buf = bytearray()
            while time.monotonic() < end:
                if not sel.select(0.1):
                    send(proc.stdin, b'q', 1)
                    continue
                data = proc.stdout.read1(65536)
                if not data:
                    raise RuntimeError('Smalt page closed before reporting')
                buf.extend(data)
                while len(buf) >= 4:
                    size, = struct.unpack_from('>I', buf)
                    if not 5 <= size <= 128 << 20:
                        raise ValueError('Invalid Smalt frame')
                    if len(buf) < 4 + size:
                        break
                    kind = bytes(buf[4:5])
                    if kind in (b'S', b'R'):
                        args = list(fields(bytes(buf[4:4 + size])))
                    del buf[:4 + size]
                    if kind == b'S':
                        title = dict(zip(args[1::2], args[2::2])).get(b'title', b'')
                        if title.startswith(b'RESULT-'):
                            return decode(title.decode())
                    elif kind == b'R':
                        ident, method, address = args[:3]
                        answer = FILES.get(address.decode()) if method == b'GET' else None
                        if answer:
                            send(proc.stdin, b'H', ident, 200, address, answer[1],
                                 'content-type', answer[0])
                        else:
                            send(proc.stdin, b'X', ident, 'outside fixture')
                    elif kind == b'Q':
                        send(proc.stdin, b'l', 0)
            raise TimeoutError('Smalt page did not report')
        finally:
            proc.kill()


def run(engine, out, channel, mac, repeat):
    report = {'inputs': {k: hashlib.sha256(v).hexdigest() for k, (_, v) in FILES.items()},
              'viewport': [WIDTH, HEIGHT, SCALE], 'runs': []}
    for i in range(repeat):
        row = {}
        for name in ['browse', 'chrome', 'smalt']:
            if name == 'smalt' and not mac:
                continue
            start = time.monotonic()
            try:
                if name == 'chrome':
                    report['chrome'], checks = chrome(out, channel)
                elif name == 'smalt':
                    report['smalt_sha256'] = hashlib.sha256(mac.read_bytes()).hexdigest()
                    checks = smalt(mac)
                else:
                    checks = browse(engine, out)
                row[name] = {'checks': checks}
                print(name, sum(x == 'PASS' for x in checks.values()), '/', len(NAMES),
                      [k for k, v in checks.items() if v != 'PASS'], flush=True)
            except Exception as exc:
                row[name] = {'runner_error': str(exc)}
                print(name, exc, flush=True)
            row[name]['wall_ms'] = round((time.monotonic() - start) * 1000)
        report['runs'].append(row)
        (out / 'fixture.json').write_text(json.dumps(report, indent=2) + '\n')
    return report
