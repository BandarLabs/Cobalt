#!/usr/bin/env python3
"""Run the two keyboard switcher routes against a runtime simulator with two apps."""
import argparse
import json
import os
from pathlib import Path
import re
import signal
import subprocess
import sys
import tempfile
import time

ROOT = Path(__file__).resolve().parents[2]
ROUTES = ['examples/launcher/drive-switcher.kobo', 'examples/launcher/drive-switcher-quick.kobo']


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--output', type=Path, required=True)
    parser.add_argument('--profile', default='clara-bw-391')
    args = parser.parse_args()
    args.output.mkdir(parents=True, exist_ok=True, mode=0o700)
    target = Path(os.environ.get('CARGO_TARGET_DIR', ROOT / 'target')).resolve()
    cli = target / 'debug/kobo'
    process = None
    with tempfile.TemporaryDirectory(prefix='cobalt-switcher-', dir='/tmp') as private:
        # The first route waits for the launcher's grid, which the What's new
        # sheet would cover on the day the workspace version is the one the
        # notes are for.
        subprocess.run([sys.executable, str(ROOT / 'scripts/sim-notes-read.py'), str(private)],
                       check=True)
        # The clock is the route's to move: the list is drawn only once the
        # wait for a quick press has run out, and a route cannot rely on how
        # long its own steps happened to take.
        env = dict(os.environ, TMPDIR=private, CARGO_TARGET_DIR=str(target),
                   CARGO_PROFILE_DEV_DEBUG='0', CARGO_INCREMENTAL='0',
                   KOBO_SIM_PROFILE=args.profile, KOBO_SIM_SEED='0',
                   KOBO_SIM_CLOCK_MILLIS='1788850860000')
        env.pop('KOBO_SIM_APP_STORE', None)
        with (args.output / 'simulator.log').open('w') as log:
            try:
                process = subprocess.Popen([str(cli), 'dev', '--runtime', '127.0.0.1:0',
                                            '--apps', 'todo,tictactoe'],
                                           cwd=ROOT, env=env, stdout=log, stderr=log,
                                           start_new_session=True)
                deadline = time.monotonic() + 600
                while time.monotonic() < deadline:
                    text = (args.output / 'simulator.log').read_text()
                    if process.poll() is not None:
                        raise RuntimeError('Runtime simulator stopped: ' + text[-2000:])
                    match = re.search(r'Kobo runtime simulator: http://(127\.0\.0\.1:\d+)', text)
                    if match:
                        address = match.group(1)
                        break
                    time.sleep(.1)
                else:
                    raise RuntimeError('Runtime simulator did not start')
                # In this order: the first route begins with nothing but the
                # launcher running, and leaves both applications open for the
                # second.
                for route in ROUTES:
                    subprocess.run([str(cli), 'drive', '--address', address, '--ideal',
                                    '--shots', str(args.output), '--script', str(ROOT / route)],
                                   cwd=ROOT, env=env, check=True, timeout=120)
                result = dict(status='passed', basis='real-host-sdk-processes',
                              profile=args.profile, hardware_validation=False, routes=ROUTES)
                (args.output / 'result.json').write_text(json.dumps(result, indent=2) + '\n')
            finally:
                if process is not None and process.poll() is None:
                    os.killpg(process.pid, signal.SIGTERM)
                    try:
                        process.wait(timeout=5)
                    except subprocess.TimeoutExpired:
                        os.killpg(process.pid, signal.SIGKILL)
                        process.wait(timeout=5)


if __name__ == '__main__':
    main()
