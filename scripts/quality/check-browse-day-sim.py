#!/usr/bin/env python3
"""Read with Browse for a day in the simulator, against a private HTTPS
fixture, and see that it is still the program it was in the morning.

One process shows page after page: long articles, pages of scripts, pictures
and forms, with pages turned, Back and Forward, a site that fails now and then,
and the reader put to sleep and woken. After each round its memory, threads,
open files and saved state are written to rounds.tsv. The day fails if Browse
ends or is started anew, if a step fails twice, or if any of these still grows
once it has settled.

Needs Linux, for /proc, and a debug build of kobo and Browse. Nothing here
reaches the network. --hours 0.02 is a trial of about a minute."""
import argparse
import http.server
import json
import os
from pathlib import Path
import re
import signal
import ssl
import statistics
import subprocess
import sys
import tempfile
import threading
import time
import urllib.request

ROOT = Path(__file__).resolve().parents[2]
HOST = 'day.example'
CORPUS = ROOT / 'apps/browser/tests/corpus'
PICTURES = ROOT / 'apps/browser/tests/images'

SCRIPTED = b"""<!doctype html><title>Scripts</title><style>li{float:left;width:9em}</style>
<h1>A page of scripts</h1><ul id=list></ul><canvas id=c width=300 height=150></canvas><script>
const rows = Array.from({ length: 800 }, (_, i) => ({ i, text: 'row ' + i }));
const draw = () => list.replaceChildren(...rows.map(r => {
    const e = document.createElement('li'); e.textContent = r.text; e.onclick = () => r.i++; return e }));
draw(); let n = 0;
const again = setInterval(() => { rows.reverse(); draw(); if (++n > 5) clearInterval(again) }, 200);
const g = c.getContext('2d'); for (let i = 0; i < 300; i += 3) g.fillRect(i, i / 2, 2, 60);
localStorage.setItem('visits', 1 + Number(localStorage.getItem('visits')));
fetch('/data.json').then(r => r.json()).then(d => document.title = 'Scripts ' + d.length);
</script>"""
FORM = b"""<!doctype html><title>Form</title><h1>A form</h1><form action=/found>
<input name=q value=words><select name=s><option>one<option>two</select>
<textarea name=t>more words</textarea><button>Search</button></form>"""


def pages():
    """What the fixture serves, by path: the saved pages, and three of ours."""
    found = {f'/{page.stem}': ('text/html', page.read_bytes()) for page in sorted(CORPUS.glob('*.html'))}
    found['/scripts'] = ('text/html', SCRIPTED)
    found['/form'] = ('text/html', FORM)
    shown = [p for p in sorted(PICTURES.iterdir()) if p.suffix in ('.png', '.jpg')]
    found['/pictures'] = ('text/html', b'<!doctype html><title>Pictures</title><h1>Pictures</h1>'
                          + b''.join(f'<p>{p.stem}<img src="/i/{p.name}" width=300>'.encode() for p in shown))
    kinds = {'.png': 'image/png', '.jpg': 'image/jpeg'}
    return found, {f'/i/{p.name}': (kinds[p.suffix], p.read_bytes()) for p in shown}


class Site(http.server.BaseHTTPRequestHandler):
    protocol_version = 'HTTP/1.1'
    pages, files = pages()
    # What the site does wrong at the moment: nothing, 'down' or 'cut'.
    fault = None
    # How often the scripts of a page have asked for something.
    asked = 0

    def log_message(self, *_):
        pass

    def do_GET(self):
        path = self.path.split('?')[0]
        kind, body = self.pages.get(path) or self.files.get(path) or ('text/html', b'<p>Not here.')
        status = 200
        if path == '/data.json':
            kind, body = 'application/json', json.dumps(list(range(2000))).encode()
            Site.asked += 1
        if Site.fault == 'down' and path in self.pages:
            status, body = 503, b'<p>Back soon.'
        self.send_response(status)
        self.send_header('Content-Type', kind)
        self.send_header('Content-Length', str(len(body)))
        self.end_headers()
        if Site.fault == 'cut' and path in self.pages:
            body = body[:len(body) // 2]
            self.close_connection = True
        self.wfile.write(body)


def certificates(config):
    """A private authority and a certificate for the site that outlive the day."""
    trust = config / 'trust'
    trust.mkdir(parents=True)

    def openssl(*arguments):
        subprocess.run(['openssl', *arguments], check=True, capture_output=True, timeout=60)

    extensions = config / 'server.ext'
    extensions.write_text(f'basicConstraints=CA:FALSE\nsubjectAltName=DNS:{HOST}\n'
                          'extendedKeyUsage=serverAuth\n')
    openssl('req', '-x509', '-newkey', 'rsa:2048', '-nodes', '-days', '9', '-subj',
            '/CN=Fixture authority', '-keyout', str(config / 'root.key'),
            '-out', str(trust / 'root.pem'), '-addext', 'basicConstraints=critical,CA:TRUE',
            '-addext', 'keyUsage=critical,keyCertSign')
    openssl('req', '-newkey', 'rsa:2048', '-nodes', '-subj', f'/CN={HOST}',
            '-keyout', str(config / 'key.pem'), '-out', str(config / 'server.csr'))
    openssl('x509', '-req', '-in', str(config / 'server.csr'), '-CA', str(trust / 'root.pem'),
            '-CAkey', str(config / 'root.key'), '-CAcreateserial', '-days', '9',
            '-extfile', str(extensions), '-out', str(config / 'cert.pem'))
    return trust


def children(process):
    """Every process below this one."""
    below = []
    for task in Path(f'/proc/{process}/task').glob('*/children'):
        for child in task.read_text().split():
            below += [int(child), *children(int(child))]
    return below


def browse_in(process):
    for child in children(process):
        try:
            if Path(os.readlink(f'/proc/{child}/exe')).name == 'kobo-browser':
                return child
        except OSError:
            continue
    return None


def weigh(process, state):
    """What Browse has now: memory of its own in KB, threads, files, state."""
    status = Path(f'/proc/{process}/status').read_text()
    number = lambda name: int(re.search(rf'^{name}:\s+(\d+)', status, re.MULTILINE).group(1))
    return {'memory_kb': number('RssAnon'), 'peak_kb': number('VmHWM'), 'threads': number('Threads'),
            'files': len(os.listdir(f'/proc/{process}/fd')),
            'state_kb': sum(f.stat().st_size for f in state.rglob('*') if f.is_file()) >> 10}


class Pauses(threading.Thread):
    """How long this whole test stood still. A shared machine may stop such work
    while it is hot or busy, and nothing that is late for that is a fault."""

    def __init__(self):
        super().__init__(daemon=True)
        self.lost = 0.0

    def run(self):
        last = time.monotonic()
        while True:
            time.sleep(1)
            now = time.monotonic()
            if now - last > 10:
                self.lost += now - last
            last = now


# How much each may still grow from the second fifth of the day to the last.
# The first fifth fills what is kept on purpose: faces, pages and history.
ROOM = {'memory_kb': 16 << 10, 'threads': 0, 'files': 4, 'state_kb': 24 << 10}


def growth(rounds):
    """What went on growing, in words. A median, as each page needs its own."""
    fifth = len(rounds) // 5
    if fifth < 3:
        return []
    said = []
    for name, room in ROOM.items():
        early = statistics.median(r[name] for r in rounds[fifth:2 * fifth])
        late = statistics.median(r[name] for r in rounds[-fifth:])
        if late - early > room:
            said.append(f'{name} went from {early:.0f} to {late:.0f}')
    return said


def main():
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument('--output', type=Path, required=True)
    parser.add_argument('--hours', type=float, default=24)
    parser.add_argument('--rest', type=float, default=5, help='seconds on each page, as somebody reads it')
    args = parser.parse_args()
    if not Path('/proc/self/status').exists():
        parser.error('this needs /proc, which only Linux has')
    # A day that is called off still stops its simulator and says how far it got.
    signal.signal(signal.SIGTERM, lambda *_: (_ for _ in ()).throw(RuntimeError('called off')))
    output = args.output.resolve()
    output.mkdir(parents=True, exist_ok=True)
    target = Path(os.environ.get('CARGO_TARGET_DIR', str(ROOT / 'target'))).resolve()
    cli = target / 'debug/kobo'
    process = None
    with tempfile.TemporaryDirectory(prefix='cobalt-browse-day-', dir='/tmp') as temporary:
        private = Path(temporary)
        config = private / 'config'
        trust = certificates(config)
        server = http.server.ThreadingHTTPServer(('127.0.0.1', 0), Site)
        server.daemon_threads = True
        tls = ssl.SSLContext(ssl.PROTOCOL_TLS_SERVER)
        tls.load_cert_chain(config / 'cert.pem', config / 'key.pem')
        server.socket = tls.wrap_socket(server.socket, server_side=True, do_handshake_on_connect=False)
        threading.Thread(target=server.serve_forever, daemon=True).start()
        env = dict(os.environ, TMPDIR=str(private), CARGO_TARGET_DIR=str(target),
                   KOBO_SIM_PROFILE='clara-bw-391', KOBO_SIM_SEED='0', KOBO_SIM_TRUST_DIR=str(trust),
                   KOBO_SIM_HTTP_FIXTURE=f'{HOST}=127.0.0.1:{server.server_port}')
        env.pop('KOBO_SIM_OFFLINE', None)
        log_path = output / 'simulator.log'
        problems, rounds, again = [], [], 0
        pauses = Pauses()
        pauses.start()
        with log_path.open('w') as log, (output / 'rounds.tsv').open('w') as table:
            process = subprocess.Popen([str(cli), 'dev', '127.0.0.1:0'], cwd=ROOT / 'apps/browser', env=env,
                                       stdout=log, stderr=log, start_new_session=True)

            def drive(*steps):
                command = [str(cli), 'drive', '--address', address, '--ideal', '--shots', str(output)]
                for step in steps:
                    command.extend(['--step', step])
                done = subprocess.run(command, cwd=ROOT, env=env, capture_output=True, text=True, timeout=600)
                if done.returncode:
                    raise RuntimeError((done.stdout + done.stderr).strip()[-600:])

            def visit(path, turns):
                drive('tap-id edit-address', 'wait-for-id kb.enter', 'maybe-tap-id url-clear',
                      f'type {HOST}{path}', 'tap-id kb.enter', 'wait-idle 60000')
                for _ in range(turns):
                    drive('page next', 'wait-idle 30000')

            try:
                deadline = time.monotonic() + 600
                while not (found := re.search(r'Kobo app simulator: http://(127\.0\.0\.1:\d+)', log_path.read_text())):
                    if process.poll() is not None or time.monotonic() > deadline:
                        raise RuntimeError('The simulator did not start:\n' + log_path.read_text()[-3000:])
                    time.sleep(.2)
                address = found.group(1)
                drive('wait-for Browse is still new', 'wait-idle 60000', 'tap-id knows-new', 'wait-for-id edit-address', 'wait-idle 60000')
                browse = browse_in(process.pid)
                if browse is None:
                    raise RuntimeError('Browse is not among the processes of the simulator')
                start = time.monotonic() - pauses.lost
                # The hours are of reading, without what was lost.
                read_for = lambda: time.monotonic() - start - pauses.lost
                paths = list(Site.pages)
                number = 0
                while read_for() < args.hours * 3600 and not problems:
                    path = paths[number % len(paths)]
                    # A site that fails, every seventh time, and is whole again
                    # when it is asked for the second time. Not in the first
                    # round, which leaves a picture of each page.
                    Site.fault = {3: 'down', 10: 'cut'}.get(number % 14) if number >= len(paths) else None
                    started = time.monotonic()
                    attempt = 0
                    while True:
                        lost = pauses.lost
                        try:
                            whole, asked = Site.fault is None, Site.asked
                            visit(path, number % 4)
                            Site.fault = None
                            if whole:
                                drive('expect-missing The site did not answer')
                                if path == '/scripts' and Site.asked == asked:
                                    raise RuntimeError('the scripts of the page did not run')
                            if number < len(paths):
                                # What each page looked like the first time.
                                drive(f'shot page{path.replace("/", "-")}')
                            if number % 3 == 0:
                                drive('maybe-tap-id back', 'wait-idle 60000', 'maybe-tap-id forward', 'wait-idle 60000')
                            if number % 9 == 0:
                                drive('lifecycle background', 'wait 300', 'lifecycle foreground', 'wait-idle 60000')
                            break
                        except (RuntimeError, subprocess.TimeoutExpired) as why:
                            # A machine that is busy with other work can make
                            # any one step late.
                            Site.fault = None
                            time.sleep(2)  # For the pause to be seen, if there was one.
                            attempt += pauses.lost == lost
                            if attempt == 2 or browse_in(process.pid) != browse:
                                problems.append(f'visit {number} to {path}: {why}')
                            else:
                                again += 1
                                with (output / 'again.log').open('a') as notes:
                                    notes.write(f'visit {number} to {path}: {why}\n\n')
                    if browse_in(process.pid) != browse:
                        problems.append(f'Browse ended or was started anew at visit {number} to {path}')
                        break
                    row = {'visit': number, 'at_s': round(read_for()), 'paused_s': round(pauses.lost),
                           'took_s': round(time.monotonic() - started, 1), **weigh(browse, private), 'page': path}
                    if not rounds:
                        table.write('\t'.join(row) + '\n')
                    rounds.append(row)
                    table.write('\t'.join(map(str, row.values())) + '\n')
                    table.flush()
                    number += 1
                    time.sleep(args.rest)
                if not problems:
                    with urllib.request.urlopen(f'http://{address}/diagnostics', timeout=10) as answer:
                        issues = json.load(answer)['issues']
                    problems += [f"the last screen: {i}" for i in issues if i['severity'] == 'error']
                    drive('shot last-screen')
                    problems += growth(rounds)
            except Exception as why:  # The report has to say how the day ended.
                problems.append(str(why))
            finally:
                if process.poll() is None:
                    os.killpg(process.pid, signal.SIGKILL)
                process.wait(timeout=10)
                server.shutdown()
        report = {'status': 'failed' if problems else 'passed', 'hours': args.hours, 'visits': len(rounds),
                  'tried_again': again, 'paused_s': round(pauses.lost), 'problems': problems,
                  'first': rounds[0] if rounds else None, 'last': rounds[-1] if rounds else None}
        (output / 'result.json').write_text(json.dumps(report, indent=2) + '\n')
        print(json.dumps(report, indent=2))
        return 1 if problems else 0


if __name__ == '__main__':
    sys.exit(main())
