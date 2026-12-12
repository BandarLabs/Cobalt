#!/usr/bin/env python3
"""Copy a book off an Audiobookshelf server and play it, with the server
standing in as a private HTTPS fixture that speaks the real API shapes:
libraries, a page of books, one book's files, and one of those files.

The reader never holds the API key: `kobo connect audiobook` checks the key
against the server and installs it where the runtime keeps it, so the app
asks for the books and the reader fetches them. What is checked here is the
whole way round: a wrong key is refused and nothing is set up, the right one
opens the shelf, a book is copied onto the reader in pieces and plays, and a
restart opens the copy with no server in reach.
"""
import argparse
import http.server
import json
import os
from pathlib import Path
import re
import signal
import ssl
import subprocess
import tempfile
import threading
import time
import urllib.request

ROOT = Path(__file__).resolve().parents[2]

HOST = 'shelf.example'
KEY = 'fixture-audiobookshelf-key'
LIBRARY = 'b1f0c2d4-1111-4a2b-9c3d-000000000001'
QUIET = 'a1b2c3d4-0000-4000-8000-000000000001'
TRACK = 'a1b2c3d4-0000-4000-8000-000000000002'
FIXTURES = ROOT / 'crates/kobo-audio/fixtures'
# What each inode holds, as bytes the reader can decode, so a copied book
# really plays.
AUDIO = {
    '101': ('.mp3', (FIXTURES / 'chapters.mp3').read_bytes()),
    '102': ('.mp3', (FIXTURES / 'stereo.mp3').read_bytes()),
    '201': ('.m4b', (FIXTURES / 'track-chapters.m4b').read_bytes()),
}

# Two books, as an Audiobookshelf library lists them: one folder of MP3s and
# one M4B, which is the difference the reader has to carry.
BOOKS = {
    QUIET: dict(title='The Quiet Shelf', author='Ada Example', duration=6.0,
                files=['101', '102']),
    TRACK: dict(title='Track Chapters', author='Ada Example', duration=4.0,
                files=['201']),
}


def minified(item_id, book):
    return dict(id=item_id, media=dict(
        metadata=dict(title=book['title'], authorName=book['author']),
        duration=book['duration']))


def detail(item_id, book):
    return dict(
        id=item_id,
        media=dict(metadata=dict(title=book['title'], authorName=book['author']),
                   duration=book['duration']),
        libraryFiles=[dict(ino=ino, fileType='audio',
                           metadata=dict(ext=AUDIO[ino][0], size=len(AUDIO[ino][1])))
                      for ino in book['files']])


def certificate(private, hosts):
    """A private certificate authority and one server certificate naming
    every fixture host, as the simulator's trust directory expects."""
    trust = private / 'trust'
    trust.mkdir(parents=True)

    def openssl(*arguments):
        subprocess.run(['openssl', *arguments], check=True, capture_output=True, timeout=60)

    names = ','.join(f'DNS:{host}' for host in hosts)
    extensions = private / 'server.ext'
    extensions.write_text(f'basicConstraints=CA:FALSE\nsubjectAltName={names}\n'
                          'extendedKeyUsage=serverAuth\n')
    openssl('req', '-x509', '-newkey', 'rsa:2048', '-nodes', '-days', '2', '-subj',
            '/CN=Fixture authority', '-keyout', str(private / 'root.key'),
            '-out', str(trust / 'root.pem'), '-addext', 'basicConstraints=critical,CA:TRUE',
            '-addext', 'keyUsage=critical,keyCertSign')
    openssl('req', '-newkey', 'rsa:2048', '-nodes', '-subj', f'/CN={hosts[0]}',
            '-keyout', str(private / 'key.pem'), '-out', str(private / 'server.csr'))
    openssl('x509', '-req', '-in', str(private / 'server.csr'), '-CA', str(trust / 'root.pem'),
            '-CAkey', str(private / 'root.key'), '-CAcreateserial', '-days', '2',
            '-extfile', str(extensions), '-out', str(private / 'cert.pem'))
    return trust


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--output', type=Path, required=True)
    parser.add_argument('--scale', default='default')
    args = parser.parse_args()
    out = args.output.resolve()
    out.mkdir(parents=True, exist_ok=True)
    target = Path(os.environ.get('CARGO_TARGET_DIR', str(ROOT / 'target'))).resolve()
    cli = target / 'debug/kobo'
    requests = []
    checks = []

    with tempfile.TemporaryDirectory(prefix='cobalt-audiobook-server-', dir='/tmp') as temporary:
        private = Path(temporary)
        trust = certificate(private, [HOST])

        class Handler(http.server.BaseHTTPRequestHandler):
            protocol_version = 'HTTP/1.1'

            def log_message(self, *_):
                pass

            def answer(self, status, kind, body):
                self.send_response(status)
                self.send_header('Content-Type', kind)
                self.send_header('Content-Length', str(len(body)))
                self.end_headers()
                self.wfile.write(body)

            def audio(self, data):
                """A file, or the piece of it the reader asked for. The
                runtime asks with a byte range and holds the answer to the
                bytes it asked for, so the range is what is answered."""
                asked = self.headers.get('Range', '')
                if asked.startswith('bytes='):
                    first, _, last = asked[6:].partition('-')
                    start = int(first or 0)
                    end = min(int(last) if last else len(data) - 1, len(data) - 1)
                    piece = data[start:end + 1]
                    self.send_response(206)
                    self.send_header('Content-Type', 'audio/mpeg')
                    self.send_header('Content-Range', f'bytes {start}-{end}/{len(data)}')
                    self.send_header('Content-Length', str(len(piece)))
                    self.end_headers()
                    return self.wfile.write(piece)
                return self.answer(200, 'audio/mpeg', data)

            def do_GET(self):
                requests.append(self.path)
                if self.headers.get('Authorization') != f'Bearer {KEY}':
                    return self.answer(401, 'application/json',
                                       b'{"error":"Unauthorized"}')
                route, _, query = self.path.partition('?')
                if route == '/api/libraries':
                    return self.answer(200, 'application/json', json.dumps(dict(libraries=[
                        dict(id=LIBRARY, name='Audiobooks', mediaType='book')])).encode())
                if route == f'/api/libraries/{LIBRARY}/items':
                    # The page grammar the app asks with, kept as a real server
                    # would: the answer holds only what the request asked for.
                    assert 'limit=' in query and 'page=' in query, query
                    return self.answer(200, 'application/json', json.dumps(dict(
                        results=[minified(item_id, book) for item_id, book in BOOKS.items()],
                        total=len(BOOKS), limit=25, page=0)).encode())
                parts = route.strip('/').split('/')
                if len(parts) == 3 and parts[:2] == ['api', 'items'] and parts[2] in BOOKS:
                    return self.answer(200, 'application/json',
                                       json.dumps(detail(parts[2], BOOKS[parts[2]])).encode())
                if len(parts) == 5 and parts[:2] == ['api', 'items'] and parts[3] == 'file':
                    book = BOOKS.get(parts[2])
                    if book and parts[4] in book['files']:
                        return self.audio(AUDIO[parts[4]][1])
                self.answer(404, 'application/json', b'{"error":"Not Found"}')

        server = http.server.ThreadingHTTPServer(('127.0.0.1', 0), Handler)
        server.daemon_threads = True
        tls = ssl.SSLContext(ssl.PROTOCOL_TLS_SERVER)
        tls.load_cert_chain(private / 'cert.pem', private / 'key.pem')
        server.socket = tls.wrap_socket(server.socket, server_side=True)
        threading.Thread(target=server.serve_forever, daemon=True).start()
        socket = f'{HOST}=127.0.0.1:{server.server_port}'

        env = dict(os.environ, TMPDIR=str(private), CARGO_TARGET_DIR=str(target),
                   CARGO_PROFILE_DEV_DEBUG='0', CARGO_INCREMENTAL='0',
                   KOBO_SIM_PROFILE='clara-bw-391', KOBO_TEXT_SCALE=args.scale,
                   KOBO_SIM_SEED='0', KOBO_SIM_TRUST_DIR=str(trust),
                   KOBO_SIM_HTTP_FIXTURE=socket)
        env.pop('KOBO_SIM_OFFLINE', None)
        (private / 'cobalt-sim-state/audiobook').mkdir(parents=True)
        log_path = out / 'simulator.log'
        log_path.write_text('')
        process = None
        address = None

        def stop():
            nonlocal process
            if process is not None and process.poll() is None:
                os.killpg(process.pid, signal.SIGTERM)
                process.wait(timeout=15)
            process = None

        def start(offline=False):
            nonlocal process, address
            stop()
            log_path.write_text('')
            started = dict(env, KOBO_SIM_OFFLINE='1') if offline else env
            sink = log_path.open('a')
            process = subprocess.Popen([str(cli), 'dev', '127.0.0.1:0'],
                                       cwd=ROOT / 'examples/audiobook', env=started,
                                       stdout=sink, stderr=sink, start_new_session=True)
            deadline = time.monotonic() + 300
            while time.monotonic() < deadline:
                if process.poll() is not None:
                    raise RuntimeError(log_path.read_text()[-3000:])
                found = re.search(r'Kobo app simulator: http://(127\.0\.0\.1:\d+)',
                                  log_path.read_text())
                if found:
                    sink.close()
                    address = found.group(1)
                    return address
                time.sleep(.1)
            raise RuntimeError('Simulator did not start')

        def drive(*steps, timeout=300):
            command = [str(cli), 'drive', '--address', address, '--ideal',
                       '--shots', str(out)]
            for step in steps:
                command += ['--step', step]
            with log_path.open('a') as sink:
                subprocess.run(command, cwd=ROOT, env=env, stdout=sink, stderr=sink,
                               check=True, timeout=timeout)

        def capture(name):
            """The screen, as the words on it, with a picture kept beside it."""
            drive('wait-idle 60000', 'clean', 'shot ' + name)
            with urllib.request.urlopen(f'http://{address}/layout', timeout=10) as answer:
                layout = json.load(answer)
            (out / (name + '.layout.json')).write_text(json.dumps(layout, indent=2) + '\n')
            drawn = ' '.join(str(line) for node in layout['nodes'] for line in node['lines'])
            return ' '.join(drawn.split())

        def connect(key):
            return subprocess.run(
                [str(cli), 'connect', 'audiobook', '--sim', '--server', f'https://{HOST}',
                 '--ca', str(trust / 'root.pem'), '--stdin'],
                cwd=ROOT, env=env, input=key, text=True, capture_output=True, timeout=120)

        start()
        try:
            # The shelf's first row is the way to a server, and says what it
            # would take: a command on the computer, not a key typed here.
            drive('wait-for Audiobooks', 'expect From Audiobookshelf')
            capture('audiobook-server-not-connected')
            drive('tap From Audiobookshelf', 'wait-for Audiobookshelf',
                  'expect No server has arrived')
            said = capture('audiobook-server-connect')
            checks.append('the library offers a server row that says it is not connected yet')

            # A key the server does not know is refused, and leaves nothing
            # behind: no server, no books, nothing installed.
            refused = connect('wrong-key')
            assert refused.returncode != 0, refused.stdout + refused.stderr
            assert 'did not accept' in (refused.stdout + refused.stderr).lower(), \
                refused.stdout + refused.stderr
            drive('tap Back', 'wait-for Audiobooks', 'expect From Audiobookshelf')
            checks.append('a key the server refuses sets nothing up and is said plainly')

            # The real thing: the key is checked against the server and
            # installed, and the app picks the server up without typing it.
            done = connect(KEY)
            assert done.returncode == 0, done.stdout + done.stderr
            start()
            drive('wait-for Audiobooks', 'expect From Audiobookshelf')
            drive('tap From Audiobookshelf', 'wait-for The Quiet Shelf',
                  'expect Track Chapters', 'expect Ada Example')
            said = capture('audiobook-server-shelf')
            assert '/api/libraries' in requests, requests
            assert any(path.startswith(f'/api/libraries/{LIBRARY}/items?') for path in requests), requests
            checks.append('a key checked from the computer opens the shelf without typing it on the reader')

            # A book is copied onto the reader, in pieces, and plays from
            # what was copied rather than from the server.
            before = len(requests)
            drive('tap The Quiet Shelf', 'wait 400', 'shot audiobook-server-copying')
            drive('wait-for Now playing', timeout=300)
            said = capture('audiobook-server-playing')
            assert 'The Quiet Shelf' in said, said
            copied = requests[before:]
            assert any(path.startswith(f'/api/items/{QUIET}') for path in copied), copied
            assert any('/file/' in path for path in copied), copied
            checks.append('a book is read off the server file by file and plays on the reader')

            # A restart opens the copy with the server out of reach: the
            # shelf row counts it, and playing it asks nothing of anybody.
            start(offline=True)
            before = len(requests)
            drive('wait-for Audiobooks', 'tap From Audiobookshelf',
                  'wait-for The Quiet Shelf', 'expect On this reader')
            capture('audiobook-server-on-reader')
            drive('tap The Quiet Shelf', 'wait-for Now playing', timeout=300)
            said = capture('audiobook-server-offline-playing')
            assert 'The Quiet Shelf' in said, said
            assert len(requests) == before, requests[before:]
            checks.append('a copied book is listed and plays with the radio off')

            (out / 'result.json').write_text(json.dumps(
                dict(status='passed', scale=args.scale, checks=checks, requests=requests),
                indent=2) + '\n')
        finally:
            stop()
            server.shutdown()
            (out / 'requests.json').write_text(json.dumps(requests, indent=2) + '\n')


if __name__ == '__main__':
    main()
