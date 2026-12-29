"""Record a physical reader checkpoint with kobo shot. Never switch apps or send taps."""
import argparse
import hashlib
import json
from pathlib import Path
import secrets
import subprocess
import time

from run import read_cases


def check_pair(left, right):
    for key in ('reader','firmware','panel','case','step','conditions'):
        if left[key] != right[key]:
            raise ValueError(f'Mismatched physical runs: {key}')
    if {left['product'], right['product']} != {'browse', 'nickel'}:
        raise ValueError('Expected one Browse and one Nickel checkpoint')


def probe(device):
    query = """cut -d, -f3 /mnt/onboard/.kobo/version
if pidof kobod >/dev/null; then echo browse
elif pidof nickel >/dev/null; then echo nickel
fi"""
    state = subprocess.check_output(['kobo','shell','--device',device,query],
                                    timeout=25, text=True).strip().splitlines()
    if len(state) != 2 or not state[0] or state[1] not in ('browse','nickel'):
        raise ValueError('Cannot verify the running environment')
    if state[1] == 'browse':
        screen = subprocess.check_output(['kobo','dev','screen','--device',device],
                                         timeout=20, text=True)
        if 'browser' not in screen.partition('\n')[0].lower():
            raise ValueError('Open Browse on the reader before capturing')
    return state


def main():
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument('product', choices=['browse','nickel'])
    p.add_argument('case', choices=[r['id'] for r in read_cases()])
    p.add_argument('step', choices=['loaded','follow','back','scroll'])
    p.add_argument('--device', required=True, help='paired physical reader address')
    p.add_argument('--build', required=True)
    p.add_argument('--conditions', required=True, help='network, cache, zoom, orientation, trial')
    p.add_argument('--out', type=Path, required=True)
    p.add_argument('--observed', choices=['pass','fail','unreadable'], required=True)
    p.add_argument('--elapsed-ms', type=int, help='operator timed, from input to readable result')
    a = p.parse_args()
    if a.elapsed_ms is not None and a.elapsed_ms <= 0:
        p.error('elapsed time must be positive')
    firmware, actual = probe(a.device)
    if a.product != actual:
        p.error(f'Reader currently runs {actual}')
    from PIL import Image
    a.out.mkdir(parents=True, exist_ok=True)
    salt = a.out / '.reader-salt'
    if not salt.exists():
        salt.write_bytes(secrets.token_bytes(32))
    reader = hashlib.sha256(salt.read_bytes() + a.device.encode()).hexdigest()
    name = f'{a.case}-{a.step}-{actual}'
    target = a.out / (name + '.png')
    path = a.out / 'device.json'
    report = json.loads(path.read_text()) if path.exists() else {'captures': {}, 'pairs': []}
    captures = report['captures']
    if target.exists() or name in captures:
        p.error('Use a fresh output folder for a second trial')
    subprocess.run(['kobo','shot','--device',a.device,'--out',target], timeout=40, check=True)
    with Image.open(target) as img:
        panel = list(img.size)
        img.verify()
    result = dict(product=actual, build=a.build, firmware=firmware, reader=reader,
                  case=a.case, step=a.step, conditions=a.conditions, panel=panel,
                  observed=a.observed, elapsed_ms=a.elapsed_ms, captured=time.time(),
                  sha256=hashlib.sha256(target.read_bytes()).hexdigest())
    peer = f'{a.case}-{a.step}-' + ('nickel' if actual == 'browse' else 'browse')
    if peer in captures:
        check_pair(captures[peer], result)
        report['pairs'].append([peer,name])
    captures[name] = result
    path.write_text(json.dumps(report, indent=2) + '\n')
    print(len(report['pairs']), 'paired checkpoints')


if __name__ == '__main__':
    main()
