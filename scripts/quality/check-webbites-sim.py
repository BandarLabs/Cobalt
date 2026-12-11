#!/usr/bin/env python3
"""Drive WebBites against a fixture account: the QR sign-in through to the
feeds, the unread list, an article with its summary, the library and the
reading options, through the actual simulator with real taps.

The account is invented. The feeds and bookmarks are original text, the one
article read in full is from Thoreau's Walden (1854, public domain), and the
pictures are Frame's generated demo album (scripts/fixtures/frame)."""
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
from urllib.parse import parse_qs, urlsplit

ROOT = Path(__file__).resolve().parents[2]
API = 'api.webbites.io'
PICTURES = 'pictures.example.org'
KEY = 'wb_fixture_key_0123456789abcdef'
CODE = 'MXRT-PLWK'


def picture(name):
    return f'https://{PICTURES}/{name}.jpg'


FEEDS = [
    {'id': 'WaldenWeekly1', 'title': 'Walden Weekly'},
    {'id': 'HarbourLight1', 'title': 'Harbour Light'},
    {'id': 'FieldAndHill1', 'title': 'Field and Hill'},
    {'id': 'KitchenGarden', 'title': 'The Kitchen Garden'},
    {'id': 'CitySketches1', 'title': 'City Sketches'},
]

WALDEN = ('<p>I went to the woods because I wished to live deliberately, to front '
          'only the essential facts of life, and see if I could not learn what it '
          'had to teach, and not, when I came to die, discover that I had not '
          'lived. I did not wish to live what was not life, living is so dear; nor '
          'did I wish to practise resignation, unless it was quite necessary.</p>'
          '<p>Our life is frittered away by detail. An honest man has hardly need to '
          'count more than his ten fingers, or in extreme cases he may add his ten '
          'toes, and lump the rest. Simplicity, simplicity, simplicity! I say, let '
          'your affairs be as two or three, and not a hundred or a thousand; instead '
          'of a million count half a dozen, and keep your accounts on your '
          'thumb-nail.</p>')

# (id, feed, title, day, excerpt, picture, unread, later)
ARTICLES = [
    ('WaldenWhere01', 0, 'Where I Lived, and What I Lived For', '2026-12-10T07:30:00.000Z',
     'Why Thoreau went to the woods, in his own words.', None, True, False),
    ('HarbourKeep01', 1, "The lighthouse keeper's winter log", '2026-12-10T06:10:00.000Z',
     'Three storms, one lamp and a kettle that never cools.', 'lighthouse', True, True),
    ('FieldHills001', 2, 'Hills at dawn: a short walking route', '2026-12-09T18:45:00.000Z',
     'Seven miles, two stiles and the best light of the day.', 'hills-at-dawn', True, False),
    ('FieldLake0001', 2, 'A mountain lake in October', '2026-12-09T08:20:00.000Z',
     'Still water, cold mornings and where to sit to see it all.', 'mountain-lake', True, False),
    ('GardenBeans01', 3, 'Sowing broad beans before the frost', '2026-12-08T16:00:00.000Z',
     'Why late autumn is the right time, and how deep to plant.', None, True, True),
    ('CitySkyline01', 4, 'The skyline from the old river bridge', '2026-12-08T09:30:00.000Z',
     'An evening sketch of the city, drawn from one spot.', 'city-skyline', True, False),
    ('WaldenSounds1', 0, 'Sounds', '2026-12-03T07:30:00.000Z',
     'The railroad, the bells and the whip-poor-wills.', None, False, False),
    ('GardenRhubarb', 3, 'Why the rhubarb sulks in December', '2026-12-02T12:00:00.000Z',
     'Forcing pots, a little straw and a lot of patience.', None, False, False),
]

BOOKMARKS = [
    {'id': 'BookmarkLeaf1', 'title': 'Looking after a monstera in winter',
     'url': 'https://plants.example.org/monstera-winter',
     'description': 'Less water, more light, and no cold draughts.',
     'summary': {'tldr': 'Water it less and keep it near a bright window.'},
     'createdAt': '2026-12-09T20:00:00.000Z', 'image': picture('monstera-leaf')},
    {'id': 'BookmarkBird1', 'title': 'Birds on a wire, counted at noon',
     'url': 'https://birds.example.org/wire-count',
     'description': 'A small winter census from one street.',
     'createdAt': '2026-12-07T12:00:00.000Z', 'image': picture('birds-on-a-wire')},
    {'id': 'BookmarkMap01', 'title': 'Footpaths of the river valley',
     'url': 'https://walks.example.org/river-valley',
     'description': 'Every right of way along the valley, with distances.',
     'createdAt': '2026-12-05T09:00:00.000Z'},
]

BOARDS = [
    {'id': 'BoardWalks001', 'name': 'Walks to try', 'kind': 'board', 'bookmarkCount': 1},
    {'id': 'BoardGarden01', 'name': 'Garden notes', 'kind': 'board', 'bookmarkCount': 1},
]


def item_json(row, full=False):
    ident, feed, title, day, excerpt, image, unread, later = row
    item = {'id': ident, 'feedId': FEEDS[feed]['id'], 'feedTitle': FEEDS[feed]['title'],
            'title': title, 'publishedAt': day, 'excerpt': excerpt,
            'imageUrl': picture(image) if image else None,
            'isRead': not unread, 'isReadLater': later}
    if full:
        item['author'] = 'Henry David Thoreau' if feed == 0 else 'The editors'
        item['link'] = f'https://example.org/{ident}'
        item['rssContentHtml'] = WALDEN if feed == 0 else f'<p>{excerpt}</p>'
        if feed == 0:
            item['aiSummary'] = {
                'tldr': 'Thoreau explains why he moved to a cabin by Walden Pond.',
                'pointsThatBestDescribeThePage': [
                    {'title': 'Living deliberately',
                     'oneLineDescription': 'He wanted to meet only the essential facts of life.'},
                    {'title': 'Simplicity',
                     'oneLineDescription': 'Keep your affairs few enough to count on one hand.'}]}
    return item


class Account:
    def __init__(self):
        self.approved = False
        self.read = set()
        self.requests = []


def handler_for(account):
    class Handler(http.server.BaseHTTPRequestHandler):
        def log_message(self, *args):
            pass

        def log_request(self, code='-', size='-'):
            account.requests.append(f'{self.command} {self.path} {code}')

        def _send(self, code, body, kind='application/json'):
            self.send_response(code)
            self.send_header('Content-Type', kind)
            self.send_header('Content-Length', str(len(body)))
            self.end_headers()
            self.wfile.write(body)

        def _json(self, payload, code=200):
            self._send(code, json.dumps(payload).encode())

        def _authorized(self):
            return self.headers.get('Authorization') == f'Bearer {KEY}'

        def _rows(self):
            return [row[:6] + (row[6] and row[0] not in account.read, row[7])
                    for row in ARTICLES]

        def do_GET(self):
            if self.headers.get('Host', '').split(':')[0] == PICTURES:
                name = Path(urlsplit(self.path).path).name
                path = ROOT / 'scripts/fixtures/frame' / name
                if re.fullmatch(r'[a-z-]+\.jpg', name) and path.exists():
                    return self._send(200, path.read_bytes(), 'image/jpeg')
                return self._send(404, b'')
            if not self._authorized():
                return self._json({'error': 'unauthorized'}, 401)
            url = urlsplit(self.path)
            query = {k: v[0] for k, v in parse_qs(url.query).items()}
            rows = self._rows()
            if url.path == '/v1/rss/subscriptions':
                subs = [dict(feed, unreadCount=sum(1 for r in rows if FEEDS[r[1]] is feed and r[6]))
                        for feed in FEEDS]
                return self._json({'success': True, 'subscriptions': subs,
                                   'totalUnread': sum(1 for r in rows if r[6])})
            if url.path == '/v1/rss/items':
                if query.get('unreadOnly') == 'true':
                    rows = [r for r in rows if r[6]]
                if query.get('readLater') == 'true':
                    rows = [r for r in rows if r[7]]
                if 'subscriptionId' in query:
                    rows = [r for r in rows if FEEDS[r[1]]['id'] == query['subscriptionId']]
                return self._json({'success': True, 'items': [item_json(r) for r in rows],
                                   'nextCursor': None})
            found = re.fullmatch(r'/v1/rss/items/(\w+)', url.path)
            if found:
                row = next((r for r in rows if r[0] == found.group(1)), None)
                if row is None:
                    return self._json({'error': 'not found'}, 404)
                return self._json({'success': True, 'item': item_json(row, full=True)})
            if url.path == '/v1/api/bookmarks':
                return self._json({'bookmarks': BOOKMARKS, 'nextBefore': None})
            if url.path == '/v1/boards':
                return self._json({'success': True, 'total': len(BOARDS), 'boards': BOARDS})
            found = re.fullmatch(r'/v1/boards/(\w+)', url.path)
            if found:
                held = BOOKMARKS[2:3] if found.group(1) == 'BoardWalks001' else BOOKMARKS[0:1]
                return self._json({'success': True, 'role': 'owner',
                                   'totalBookmarks': len(held),
                                   'items': [{'website': b} for b in held]})
            found = re.fullmatch(r'/v1/api/bookmarks/(\w+)', url.path)
            if found:
                mark = next((b for b in BOOKMARKS if b['id'] == found.group(1)), None)
                if mark is None:
                    return self._json({'error': 'not found'}, 404)
                return self._json(dict(mark, extractedText=mark['description']))
            return self._json({'error': 'unknown route'}, 404)

        def do_POST(self):
            length = int(self.headers.get('Content-Length') or 0)
            body = json.loads(self.rfile.read(length) or b'{}')
            if self.path == '/v1/auth/device/start':
                return self._json({'deviceCode': 'fixtureDeviceCode0123456789',
                                   'userCode': CODE,
                                   'verificationUrl': f'https://webbites.io/cli?code={CODE}',
                                   'expiresIn': 600, 'interval': 2})
            if self.path == '/v1/auth/device/poll':
                if body.get('deviceCode') != 'fixtureDeviceCode0123456789':
                    return self._json({'status': 'expired'})
                if account.approved:
                    return self._json({'status': 'approved', 'apiKey': KEY})
                return self._json({'status': 'pending'})
            if not self._authorized():
                return self._json({'error': 'unauthorized'}, 401)
            found = re.fullmatch(r'/v1/rss/items/(\w+)/(read|unread|readLater)', self.path)
            if found:
                if found.group(2) == 'read':
                    account.read.add(found.group(1))
                elif found.group(2) == 'unread':
                    account.read.discard(found.group(1))
                return self._json({'success': True, 'changed': True})
            return self._json({'error': 'unknown route'}, 404)

    return Handler


def certificate(private):
    """A fixture CA, and one server certificate for both hostnames."""
    trust = private / 'trust'
    trust.mkdir()
    quiet = dict(stdout=subprocess.DEVNULL, stderr=subprocess.PIPE, check=True)
    subprocess.run(['openssl', 'req', '-x509', '-newkey', 'rsa:2048', '-nodes', '-days', '2',
                    '-subj', '/CN=Cobalt local fixture CA', '-keyout', str(private / 'ca.key'),
                    '-out', str(trust / 'ca.pem')], **quiet)
    subprocess.run(['openssl', 'req', '-newkey', 'rsa:2048', '-nodes', '-subj', f'/CN={API}',
                    '-keyout', str(private / 'server.key'), '-out', str(private / 'server.csr')],
                   **quiet)
    (private / 'extensions').write_text(
        f'subjectAltName=DNS:{API},DNS:{PICTURES}\nbasicConstraints=critical,CA:FALSE\n'
        'keyUsage=digitalSignature,keyEncipherment\nextendedKeyUsage=serverAuth\n')
    subprocess.run(['openssl', 'x509', '-req', '-in', str(private / 'server.csr'),
                    '-CA', str(trust / 'ca.pem'), '-CAkey', str(private / 'ca.key'),
                    '-CAcreateserial', '-days', '2', '-extfile', str(private / 'extensions'),
                    '-out', str(private / 'server.pem')], **quiet)
    return trust


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--output', type=Path, required=True)
    parser.add_argument('--scale', default='default')
    parser.add_argument('--profile', default='clara-bw-391')
    args = parser.parse_args()
    output = args.output.resolve()
    output.mkdir(parents=True, exist_ok=True)
    target = Path(os.environ.get('CARGO_TARGET_DIR', str(ROOT / 'target'))).resolve()
    subprocess.run(['cargo', 'build', '-p', 'kobo-cli'], cwd=ROOT, check=True)
    cli = target / 'debug/kobo'
    process = None
    with tempfile.TemporaryDirectory(prefix='cobalt-webbites-', dir='/tmp') as temporary:
        private = Path(temporary)
        trust = certificate(private)
        account = Account()
        server = http.server.ThreadingHTTPServer(('127.0.0.1', 0), handler_for(account))
        tls = ssl.SSLContext(ssl.PROTOCOL_TLS_SERVER)
        tls.load_cert_chain(private / 'server.pem', private / 'server.key')
        server.socket = tls.wrap_socket(server.socket, server_side=True)
        threading.Thread(target=server.serve_forever, daemon=True).start()
        socket = f'127.0.0.1:{server.server_port}'
        env = dict(os.environ, TMPDIR=str(private), CARGO_TARGET_DIR=str(target),
                   KOBO_SIM_PROFILE=args.profile, KOBO_TEXT_SCALE=args.scale,
                   KOBO_SIM_TRUST_DIR=str(trust),
                   # An unoptimised build takes seconds to decode a picture,
                   # longer than a tap may take.
                   CARGO_PROFILE_DEV_OPT_LEVEL='2',
                   KOBO_SIM_HTTP_FIXTURE=f'{API}={socket},{PICTURES}={socket}')
        env.pop('KOBO_SIM_OFFLINE', None)
        log_path = output / 'simulator.log'
        with log_path.open('w') as log:
            process = subprocess.Popen([str(cli), 'dev', '127.0.0.1:0'],
                                       cwd=ROOT / 'apps/webbites', env=env,
                                       stdout=log, stderr=log, start_new_session=True)
            try:
                deadline = time.monotonic() + 600
                address = None
                while address is None:
                    if process.poll() is not None or time.monotonic() > deadline:
                        raise RuntimeError('the simulator did not start; see simulator.log')
                    found = re.search(r'Kobo app simulator: http://(127\.0\.0\.1:\d+)',
                                      log_path.read_text())
                    address = found and found.group(1)
                    time.sleep(.2)

                def drive(*steps):
                    command = [str(cli), 'drive', '--address', address, '--ideal',
                               '--shots', str(output)]
                    for step in steps:
                        command += ['--step', step]
                    subprocess.run(command, cwd=ROOT, env=env, stdout=log, stderr=log,
                                   check=True, timeout=240)

                drive('wait-for Check that this code matches', f'expect {CODE}',
                      'clean', 'shot sign-in')
                account.approved = True
                drive('wait-for Walden Weekly', 'wait-idle', 'expect All unread',
                      'clean', 'shot feeds')
                drive('tap Unread', 'wait-for Hills at dawn', 'wait-idle', 'clean', 'shot unread')
                drive('tap Where I Lived, and What I Lived For', 'wait-for-id reader-forward',
                      'wait-idle', 'expect Living deliberately', 'clean', 'shot article')
                drive('tap Back', 'wait-for Hills at dawn', 'tap Library',
                      'wait-for Walks to try', 'wait-idle', 'clean', 'shot library')
                drive('tap Account', 'wait-for Reading options', 'tap Reading options',
                      'wait-for Offline reading', 'wait-idle', 'clean', 'shot options')
                print(f'shots in {output}')
            finally:
                (output / 'requests.log').write_text('\n'.join(account.requests) + '\n')
                os.killpg(process.pid, signal.SIGTERM)
                process.wait(timeout=15)
                server.shutdown()


if __name__ == '__main__':
    main()
