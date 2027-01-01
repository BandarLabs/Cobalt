#!/usr/bin/env python3
"""Check real launcher destinations on a private multi-app simulator.

Start kobo dev --runtime with fresh TMPDIR, notes read and the apps to test.
Use --address 127.0.0.1:PORT followed by the same app IDs. The runtime must
start at Home. Do not run against a reader or a simulator with personal data.
"""
import argparse
import json
import re
import time
from urllib.request import urlopen


def action_id(name):
    value = 2166136261
    for byte in name.encode():
        value = ((value ^ byte) * 16777619) & 0xffffffff
    return value or 1


class Reader:
    def __init__(self, address):
        if not re.fullmatch(r'127\.0\.0\.1:\d+', address):
            raise ValueError('Use a local runtime simulator')
        self.url = 'http://' + address
        if self.get('/simulation')['navigation']['mode'] != 'multi-app':
            raise RuntimeError('The simulator must be running with --runtime')

    def get(self, path):
        with urlopen(self.url + path, timeout=10) as response:
            return json.load(response)

    def send(self, path, body):
        with urlopen(self.url + path, body.encode(), timeout=10) as response:
            response.read()

    def foreground(self):
        return self.get('/simulation')['navigation']['app']

    def controls(self):
        # A background picture can report the action at its centre. Only
        # individual controls have a centre that belongs to that control.
        return {n['action']: n['centre'] for n in self.get('/layout')['nodes']
                if n['action'] and n['width'] and n['height']
                and not n['kind'].startswith('Picture(')}

    def find(self, name, paged=False):
        deadline = time.monotonic() + 10
        pages = set()
        while time.monotonic() < deadline:
            controls = self.controls()
            if action_id(name) in controls:
                return controls[action_id(name)]
            current = frozenset(controls)
            if paged and action_id('apps-pinned') in controls and current not in pages:
                pages.add(current)
                self.send('/input', 'page next')
            time.sleep(.05)
        raise RuntimeError(f'Cannot reach {name} in {self.foreground()}')

    def tap(self, name, count=1, paged=False):
        point = self.find(name, paged)
        # Send both touches without waiting for a paint or callback between them.
        for _ in range(count):
            self.send('/touch', 'x={x}&y={y}'.format(**point))

    def expect(self, wanted, source):
        deadline = time.monotonic() + 10
        while time.monotonic() < deadline:
            active = self.foreground()
            if active == wanted:
                # A second queued launch can displace the right first answer.
                time.sleep(.3)
                if self.foreground() == wanted:
                    return
            elif active != source:
                break
            time.sleep(.05)
        raise RuntimeError(f'From {source}, expected {wanted}, reached {self.foreground()}')

    def home(self):
        source = self.foreground()
        self.send('/input', 'press cmd+h')
        self.send('/input', 'release')
        self.expect('launcher', source)
        self.find('place-apps')

    def launch(self, app, count):
        direct = {'books': 'place-library', 'settings': 'place-settings', 'store': 'place-store'}
        if app in direct:
            self.tap(direct[app], count)
        else:
            self.tap('place-apps')
            self.find('apps-pinned')
            self.tap('open-' + app, count, paged=True)
        self.expect(app, 'launcher')
        self.home()


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--address', required=True)
    parser.add_argument('apps', nargs='+')
    args = parser.parse_args()
    reader = Reader(args.address)
    reader.find('place-apps')
    for count in (1, 2):
        for app in args.apps:
            if app != 'launcher':
                reader.launch(app, count)
                print(f'PASS {count} tap(s) to {app} and back to launcher', flush=True)


if __name__ == '__main__':
    main()
