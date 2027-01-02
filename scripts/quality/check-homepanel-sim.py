#!/usr/bin/env python3
"""Drive Home Panel against a fixture Home Assistant over TLS: guided connect,
tile actions with acknowledgements, climate target control, tile editing, the
wall-panel layout, connection failure and recovery, and a restart - all through
the real simulator with real taps, against a server that records everything."""
import argparse
import http.server
import json
import os
from pathlib import Path
import re
import ssl
import subprocess
import tempfile
import threading
import time

ROOT = Path(__file__).resolve().parents[2]
TOKEN = 'fixture-ha-token'


class Home:
    """The fixture Home Assistant, and everything it was asked to do."""

    def __init__(self):
        self.requests = []
        self.drop = False
        self.token = TOKEN
        self.entities = {
            'light.desk': {'state': 'on', 'attributes': {
                'friendly_name': 'Desk lamp', 'brightness': 153}},
            'switch.fan': {'state': 'off', 'attributes': {'friendly_name': 'Fan'}},
            'climate.bedroom': {'state': 'heat', 'attributes': {
                'friendly_name': 'Bedroom', 'current_temperature': 19.5, 'temperature': 21}},
            'sensor.outside': {'state': '12.3', 'attributes': {
                'friendly_name': 'Outside', 'unit_of_measurement': '°C'}},
            'lock.front': {'state': 'locked', 'attributes': {'friendly_name': 'Front door'}},
            'cover.garage': {'state': 'closed', 'attributes': {
                'friendly_name': 'Garage', 'device_class': 'garage'}},
            'media_player.kitchen': {'state': 'playing', 'attributes': {
                'friendly_name': 'Kitchen speaker', 'volume_level': 0.35,
                # Pause, volume, previous, next and play, and not off.
                'supported_features': 1 | 4 | 16 | 32 | 16384,
                'media_title': 'Morning news', 'media_channel': 'City Radio'}},
            'group.downstairs': {'state': 'on', 'attributes': {
                'friendly_name': 'Downstairs', 'entity_id': ['light.desk']}},
        }

    # What needs attention, as the panel's template lists it.
    attention = ()

    def running(self):
        """What is on and can be turned off, as the panel's template lists it."""
        return [[eid, e['attributes']['friendly_name'],
                 'pause' if eid.startswith('media_player.') else 'off']
                for eid, e in self.entities.items()
                if eid.split('.')[0] in ('light', 'fan', 'media_player')
                and e['state'] in ('on', 'playing')]

    def states_payload(self):
        return [{'entity_id': eid, 'state': e['state'], 'attributes': e['attributes']}
                for eid, e in self.entities.items()]

    def template(self, body):
        if body.endswith('{{ns.on|tojson}}'):
            return self.running()
        if 'for e in states %}' in body:
            # Discovery: every entity with its friendly name and unit.
            return [{'id': eid, 's': e['state'],
                     'n': e['attributes'].get('friendly_name', eid),
                     'u': e['attributes'].get('unit_of_measurement', '')}
                    for eid, e in sorted(self.entities.items())]
        # The tiles asked about follow the part that counts what is on.
        ids = re.findall(r"'([a-z_]+\.[a-z_0-9]+)'", body[body.rindex('{% for e in ['):])
        answer = []
        for eid in ids:
            entity = self.entities.get(eid)
            if entity is None:
                continue
            attrs = entity['attributes']
            answer.append({'id': eid, 's': entity['state'], 'a': {
                # A light that is off has no brightness to give.
                'brightness': attrs.get('brightness') if entity['state'] == 'on' else None,
                'vol': attrs.get('volume_level'),
                'can': attrs.get('supported_features'),
                'title': attrs.get('media_title'),
                'by': attrs.get('media_channel'),
                'unit': attrs.get('unit_of_measurement'),
                'name': attrs.get('friendly_name'),
                'ct': attrs.get('current_temperature'),
                't': attrs.get('temperature'),
                'dc': attrs.get('device_class')}})
        return answer + [{'on': len(self.running()), 'at': list(self.attention)}]

    def service(self, domain, action, body):
        named = body.get('entity_id')
        named = named if isinstance(named, list) else [named]
        # What is asked of a group is done by everything in it.
        targets = [member for eid in named if eid in self.entities
                   for member in (self.entities[eid]['attributes'].get('entity_id') or [eid])]
        for eid in targets:
            self.act(self.entities[eid], domain, action, body)
        # A group is on while anything in it is.
        group = self.entities['group.downstairs']
        members = group['attributes']['entity_id']
        group['state'] = 'on' if any(
            self.entities[eid]['state'] == 'on' for eid in members) else 'off'

    @staticmethod
    def act(entity, domain, action, body):
        if domain == 'climate' and action == 'set_temperature':
            entity['attributes']['temperature'] = body['temperature']
            return
        if action == 'toggle':
            # Home Assistant has no toggle for a lock or a group of its own.
            assert domain not in ('lock', 'group'), f'{domain}.toggle does not exist'
            entity['state'] = 'off' if entity['state'] != 'off' else 'on'
            return
        if 'brightness_pct' in body:
            entity['attributes']['brightness'] = round(body['brightness_pct'] * 255 / 100)
        if action == 'volume_set':
            entity['attributes']['volume_level'] = body['volume_level']
        after = {'media_play': 'playing', 'turn_on': 'on', 'turn_off': 'off', 'lock': 'locked', 'unlock': 'unlocked',
                 'open_cover': 'open', 'close_cover': 'closed', 'media_pause': 'paused'}
        entity['state'] = after.get(action, entity['state'])


def handler_for(home):
    class Handler(http.server.BaseHTTPRequestHandler):
        protocol_version = 'HTTP/1.1'

        def log_message(self, *_):
            pass

        def record(self, method, body=None):
            home.requests.append({'method': method, 'path': self.path,
                                  'authorization': self.headers.get('Authorization'),
                                  'body': body})

        def reply(self, payload, status=200):
            body = json.dumps(payload).encode()
            self.send_response(status)
            self.send_header('Content-Type', 'application/json')
            self.send_header('Content-Length', str(len(body)))
            self.end_headers()
            self.wfile.write(body)

        def unavailable(self):
            # The reply never arrives: what Wi-Fi trouble looks like.
            self.close_connection = True

        def refused(self):
            # A token that is not this Home Assistant's is refused as HA does.
            if self.headers.get('Authorization') == f'Bearer {home.token}':
                return False
            self.send_response(401)
            self.send_header('Content-Length', '0')
            self.end_headers()
            return True

        def do_GET(self):
            if home.drop:
                self.record('GET')
                return self.unavailable()
            if self.refused():
                return
            if self.path == '/api/':
                self.record('GET')
                self.reply({'message': 'API running.'})
            elif self.path == '/api/states':
                self.record('GET')
                self.reply(home.states_payload())
            else:
                self.send_error(404)

        def do_POST(self):
            length = int(self.headers.get('Content-Length') or 0)
            raw = self.rfile.read(length) if length else b''
            if home.drop:
                self.record('POST')
                return self.unavailable()
            if self.refused():
                return
            if self.path == '/api/template':
                self.record('POST', raw.decode())
                # Home Assistant reads the template out of a JSON object and
                # refuses anything else. A fixture that took the bare text let
                # a panel pass here that no real Home Assistant ever answered.
                try:
                    template = json.loads(raw)['template']
                except (ValueError, KeyError, TypeError):
                    return self.reply({'message': 'Invalid JSON specified.'}, 400)
                self.reply(home.template(template))
            elif self.path.startswith('/api/services/'):
                domain, _, action = self.path[len('/api/services/'):].partition('/')
                body = json.loads(raw or b'{}')
                self.record('POST', {'domain': domain, 'action': action, **body})
                home.service(domain, action, body)
                self.reply([])
            else:
                self.send_error(404)

    return Handler


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--output', type=Path, required=True)
    args = parser.parse_args()
    output = args.output.resolve()
    output.mkdir(parents=True, exist_ok=True)
    target = Path(os.environ.get('CARGO_TARGET_DIR', str(ROOT / 'target'))).resolve()
    cli = target / 'debug/kobo'
    process = None
    result = {'checks': []}
    try:
        with tempfile.TemporaryDirectory(prefix='cobalt-homepanel-', dir='/tmp') as temporary:
            private = Path(temporary)
            env = dict(os.environ, TMPDIR=str(private), CARGO_TARGET_DIR=str(target),
                       CARGO_PROFILE_DEV_DEBUG='0', CARGO_INCREMENTAL='0')
            config = private / 'config'
            env.update(KOBO_STREAM_CONFIG_DIR=str(config), KOBO_SIM_TRUST_DIR=str(config / 'trust'))
            # Staying awake is not one of the simulator's ordinary services.
            env.update(KOBO_SIM_BACKENDS='network,battery-read,frontlight-control,wifi-control,'
                                         'cover-sensor,library,keep-awake')
            subprocess.run([str(cli), 'stream', 'init', '--sim', '--host', '127.0.0.1'], cwd=ROOT,
                           env=env, check=True, capture_output=True, timeout=60)

            home = Home()
            main.requests = home.requests
            server = http.server.ThreadingHTTPServer(('127.0.0.1', 0), handler_for(home))
            tls = ssl.SSLContext(ssl.PROTOCOL_TLS_SERVER)
            tls.load_cert_chain(config / 'stream/cert.pem', config / 'stream/key.pem')
            server.socket = tls.wrap_socket(server.socket, server_side=True)
            threading.Thread(target=server.serve_forever, daemon=True).start()
            origin = f'https://127.0.0.1:{server.server_port}'

            def connect(token):
                """The setup step exactly as the guide words it, against the fixture."""
                return subprocess.run([str(cli), 'connect', 'homepanel', '--sim', '--server',
                                       origin, '--stdin'], cwd=ROOT, env=env, input=token,
                                      text=True, capture_output=True, timeout=120)

            (private / 'cobalt-sim-state/homepanel').mkdir(parents=True)
            (private / 'cobalt-sim-data/homepanel').mkdir(parents=True)

            def start():
                nonlocal process
                process = subprocess.Popen(
                    [str(cli), 'dev'], cwd=ROOT / 'apps/homepanel', env=env,
                    stdout=subprocess.PIPE, stderr=subprocess.STDOUT, text=True)
                address = None
                deadline = time.time() + 180
                while time.time() < deadline:
                    line = process.stdout.readline()
                    if not line:
                        break
                    match = re.search(r'http://(127\.0\.0\.1:\d+)', line)
                    if match:
                        address = match.group(1)
                        break
                assert address, 'simulator did not start'
                return address

            def stop():
                nonlocal process
                if process:
                    process.terminate()
                    process.wait(timeout=30)
                    process = None

            def drive(*steps, timeout=300):
                command = [str(cli), 'drive', '--address', address, '--ideal',
                           '--shots', str(output)]
                for step in steps:
                    command += ['--step', step]
                log_path = output / 'simulator.log'
                with open(log_path, 'a') as log:
                    subprocess.run(command, cwd=ROOT, env=env, stdout=log, stderr=log,
                                   check=True, timeout=timeout)

            def capture(name):
                drive('clean', 'shot ' + name)

            try:
                address = start()
                # The token command and the HTTPS requirement are on the first
                # screen, before anything has failed.
                drive('wait-for kobo connect homepanel', 'expect must be on HTTPS')
                capture('homepanel-setup')
                drive('tap Check again', 'wait-for No address has arrived')
                capture('homepanel-check-again-before-connect')

                wrong = connect('not-the-token')
                assert wrong.returncode != 0 and 'did not accept the token' in wrong.stderr, wrong
                assert not (private / 'cobalt-sim-state/homepanel/base-url').exists()
                done = connect(TOKEN)
                assert done.returncode == 0, done.stderr
                assert (private / 'cobalt-sim-state/homepanel/base-url').read_text() == origin
                assert (private / 'cobalt-sim-secrets/homeassistant').read_text().strip() == TOKEN
                home.requests.clear()
                result['checks'].append(dict(
                    name='kobo connect homepanel',
                    detail='a wrong token is refused on the computer and nothing is installed; '
                           'the right one installs the token and the address, and Check again '
                           'on the reader opens the panel with nothing typed.',
                    status='passed'))

                # Check again opens the panel with nothing typed on the reader.
                drive('tap Check again', 'wait-for No tiles')
                capture('homepanel-empty')

                # Add eight tiles from the discovered devices.
                for name in ('Desk lamp', 'Bedroom', 'Front door', 'Garage',
                             'Kitchen speaker', 'Outside', 'Downstairs', 'Fan'):
                    drive('tap Add tile', f'wait-for {name}', f'tap {name}',
                          'wait-for Home Panel')
                # The tiles are one picture, so they are found by the device
                # each one is for. What they say is looked at in the shots.
                drive('wait-for-id tile.climate.bedroom', 'wait-for 2 things on')
                capture('homepanel-grid')

                # A tile action is acknowledged by name after the next poll.
                drive('tap-id tile.light.desk', 'wait-for Desk lamp is now off.')
                capture('homepanel-ack')

                # Climate: room temperature on the tile, target on the screen.
                drive('tap-id tile.climate.bedroom', 'wait-for Target: 21°')
                capture('homepanel-climate')
                drive('tap Warmer', 'wait-for Target: 21.5°')
                capture('homepanel-climate-warmer')
                drive('tap back', 'wait-for Home Panel')

                # Opening a door asks first, and Cancel sends nothing.
                def moves():
                    return [r['body']['action'] for r in home.requests
                            if r['method'] == 'POST' and isinstance(r['body'], dict)
                            and r['body'].get('domain') in ('lock', 'cover')]
                drive('tap-id tile.cover.garage', 'wait-for Open Garage?',
                      'expect It is closed now.')
                capture('homepanel-ask')
                drive('tap Cancel', 'wait-idle', 'expect-missing Open Garage?')
                assert moves() == [], f'a cancelled door moved: {moves()}'
                drive('tap-id tile.cover.garage', 'wait-for Open Garage?', 'tap Open',
                      'wait-for Garage is now open.')
                # Closing it, and locking up, take one tap.
                drive('tap-id tile.cover.garage', 'wait-for Garage is now closed.')
                drive('tap-id tile.lock.front', 'wait-for Unlock Front door?', 'tap Unlock',
                      'wait-for Front door is now unlocked.')
                drive('tap-id tile.lock.front', 'wait-for Front door is now locked.')
                assert moves() == ['open_cover', 'close_cover', 'unlock', 'lock'], moves()

                # On now lists the house, not only the tiles, and turns it off.
                drive('tap-id tile.light.desk', 'wait-for Desk lamp is now on.')
                home.entities['light.hall'] = {
                    'state': 'on', 'attributes': {'friendly_name': 'Hall'}}
                drive('tap things on', 'wait-for Turn off all 3', 'expect Hall',
                      'expect Kitchen speaker')
                capture('homepanel-on-now')
                drive('tap Hall', 'wait-for Turn off all 2', 'expect Hall is off.')
                drive('tap Turn off all 2', 'wait-for Nothing is on')
                capture('homepanel-nothing-on')
                assert home.running() == [], home.running()
                drive('tap back', 'wait-for Nothing on')
                drive('tap-id tile.light.desk', 'wait-for Desk lamp is now on.')

                # A group turns what is in it off and on.
                for after in ('off', 'on'):
                    drive('tap-id tile.group.downstairs', f'wait-for Downstairs is now {after}.')
                    lamp = home.entities['light.desk']['state']
                    assert lamp == after, f'the group left its lamp {lamp}'

                # A lamp's level opens its own controls and leaves it on. Taps in
                # a row end where they stopped.
                drive('tap-id level.light.desk', 'wait-for Brightness 60%')
                capture('homepanel-light')
                drive('tap-id level-less', 'tap-id level-less', 'wait-for Brightness 40%',
                      'wait 1500', 'expect Brightness 40%')
                lamp = home.entities['light.desk']
                assert (lamp['state'], lamp['attributes']['brightness']) == ('on', 102), lamp
                drive('tap Turn off', 'wait-for Desk lamp is now off.')
                drive('tap 50%', 'wait-for Turn off', 'expect Brightness 50%')
                drive('tap back', 'wait-for Home Panel')

                # A speaker says what is playing and answers to its buttons.
                drive('tap-id level.media_player.kitchen', 'wait-for Morning news',
                      'expect City Radio', 'tap-id press-play', 'wait-for-id press-pause',
                      'expect-missing Turn off')
                capture('homepanel-speaker')
                drive('tap-id level-more', 'wait-for Volume 40%', 'tap-id press-next',
                      'wait 1500')
                speaker = home.entities['media_player.kitchen']
                assert speaker['attributes']['volume_level'] == 0.4, speaker
                assert any(r['body'].get('action') == 'media_next_track' for r in home.requests
                           if isinstance(r['body'], dict)), 'Next was not sent'
                drive('tap-id press-pause', 'wait-for-id press-play', 'tap back',
                      'wait-for Home Panel')

                # What needs attention is over the tiles, and a door that was
                # hidden is said again after it has been closed.
                leak = ['binary_sensor.washer', 'Washing machine', 'moisture', None]
                door = ['binary_sensor.back', 'Back door', 'open', 21]
                flat = ['sensor.hall_battery', 'Hall motion sensor Battery', 'battery', 8]
                home.attention = [leak, door, flat]
                drive('wait 11000', 'wait-for-id attention')
                capture('homepanel-alert')
                drive('tap-id attention', 'wait-for Water leak', 'expect Open for 20 minutes',
                      'expect Battery 8%')
                capture('homepanel-needs-attention')
                drive('tap-id hide.binary_sensor.back', 'wait-for Show 1 hidden',
                      'expect-missing Back door')
                saved = private / 'cobalt-sim-state/homepanel/hidden'
                assert saved.read_text() == 'binary_sensor.back', saved.read_text()
                home.attention = [leak]
                drive('wait 11000', 'wait-idle', 'expect-missing Show 1 hidden')
                home.attention = [leak, door]
                drive('wait 11000', 'wait-for Back door')
                home.attention = []
                drive('wait 11000', 'wait-for Nothing needs attention', 'tap back',
                      'wait-for Home Panel')

                # Stay awake is granted, and is kept with the other switch.
                drive('tap Settings', 'wait-for Stay awake', 'tap Stay awake', 'wait-idle',
                      'expect While the panel is open. Keep it on a charger.')
                capture('homepanel-settings')
                saved = private / 'cobalt-sim-state/homepanel/settings'
                assert saved.read_text() == 'awake=1\n', saved.read_text()
                drive('tap back', 'wait-for Home Panel')

                # Edit tiles: move up, then remove.
                drive('tap Settings', 'wait-for Edit tiles', 'tap Edit tiles',
                      'tap More tiles', 'wait-for Fan')
                drive('tap Fan', 'wait-for Move up', 'tap Move up',
                      'wait-for Edit tiles')
                drive('tap Fan', 'wait-for Remove', 'tap Remove',
                      'wait-for Fan removed.', 'tap back', 'wait-for Wall panel', 'tap back',
                      'wait-for Home Panel')
                tiles = (private / 'cobalt-sim-state/homepanel/tiles').read_text()
                assert 'switch.fan' not in tiles, tiles
                capture('homepanel-edited')

                # Wall panel: one large tile per row.
                drive('tap Settings', 'tap Wall panel', 'tap back',
                      'wait-for Home Panel')
                capture('homepanel-wall')
                drive('tap Settings', 'tap Wall panel', 'tap back',
                      'wait-for Home Panel')

                # Connection failure is honest, recovery clears it.
                home.drop = True
                drive('wait 12000', 'wait-for Home Assistant did not answer.')
                capture('homepanel-offline')
                home.drop = False
                drive('wait 12000', 'wait-for Updated')
                capture('homepanel-recovered')

                # A replaced token on the server: the panel blames the token.
                home.token = 'rotated-token'
                drive('wait 12000', 'wait-for refused your account')
                capture('homepanel-token-refused')
                home.token = TOKEN
                drive('wait 12000', 'wait-for Updated')

                # State survives a restart.
                stop()
                address = start()
                drive('wait-for-id tile.light.desk', 'wait-for 1 thing on')
                capture('homepanel-restored')

                toggles = [r for r in home.requests
                           if r['method'] == 'POST' and isinstance(r['body'], dict)
                           and r['body'].get('action') == 'toggle']
                assert any(t['body'].get('entity_id') == ['light.desk'] for t in toggles), \
                    f'no toggle for light.desk: {toggles}'
                sets = [r for r in home.requests
                        if r['method'] == 'POST' and isinstance(r['body'], dict)
                        and r['body'].get('action') == 'set_temperature']
                assert any(s['body'].get('temperature') == 21.5 for s in sets), \
                    f'no set_temperature 21.5: {sets}'
                authed = [r for r in home.requests if r['authorization'] == f'Bearer {TOKEN}']
                assert authed and len(authed) == len(home.requests), \
                    'a request reached the server without the token'

                result['checks'].append(dict(
                    name='homepanel journey',
                    detail='guided https setup with a connection test, eight tiles added '
                           'from discovery, toggle acknowledged by name after repoll, '
                           'climate target set to 21.5, a garage and a lock that ask before '
                           'opening and not before closing, everything on in the house listed '
                           'and turned off, a lamp dimmed, a speaker played and turned up, '
                           'a leak and an open door listed, hidden and said again, '
                           'staying awake, tiles reordered and removed, '
                           'wall-panel layout, server outage reported with the last '
                           'good reading time, a rotated token blamed on the token, recovery, '
                           'and a restart with state kept. '
                           'Every server request carried the installed bearer token.',
                    status='passed'))
            finally:
                stop()
                server.shutdown()
    except subprocess.CalledProcessError as error:
        seen = [(r['method'], r['path']) for r in getattr(main, 'requests', [])]
        result['checks'].append(dict(name='homepanel journey',
                                     detail=f'drive failed; server saw {seen}',
                                     status='failed'))
    result['status'] = 'passed' if result['checks'] and all(
        check['status'] == 'passed' for check in result['checks']) else 'failed'
    (output / 'result.json').write_text(json.dumps(result, indent=2))
    print(json.dumps(result, indent=2))
    raise SystemExit(0 if result['status'] == 'passed' else 1)


if __name__ == '__main__':
    main()
