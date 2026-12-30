"""Exercise a native Smalt CHECKS window on journey 001."""
import hashlib
import selectors
import json
import os
from pathlib import Path
import re
import subprocess
import sys
import tempfile
import time

HOME = 'https://example.org/'
ARTICLE = 'https://www.iana.org/help/example-domains'


def run(source, engine, out):
    if sys.platform != 'darwin' or not engine.is_file():
        raise ValueError('Native checks require macOS and an installed Smalt engine')
    sources = sorted((source / 'Sources/Smalt').glob('*.swift'))
    if not (source / 'Sources/Smalt/Checks.swift').is_file():
        raise ValueError('Supply the desktop/browse-macos source directory with Checks.swift')
    with tempfile.TemporaryDirectory() as folder:
        binary = Path(folder)/'Smalt'
        with (out/'mac-build.log').open('w') as log:
            subprocess.run(['swiftc','-D','CHECKS','-whole-module-optimization','-swift-version','5','-target',
                            os.uname().machine + '-apple-macosx14.4','-o',binary,*sources],
                           stdout=log,stderr=subprocess.STDOUT,check=True,timeout=420)
        exercise(binary, engine, out, sources)


def scroll(ask, checks):
    wheel = ask('wheel 130 170 95 16')
    ask('wait 500')
    checks['scroll'] = bool(re.search(r' top=[1-9]', ask('state')))
    if not checks['scroll']:
        # Keep a failed wheel check. A separate Page Down may still let us
        # exercise the native link and Back command in a background window.
        ask('key \uf72d 121')
        ask('wait 500')
        checks['Page Down'] = bool(re.search(r' top=[1-9]', ask('state')))
    return wheel


def exercise(binary, engine, out, sources):
    with tempfile.TemporaryDirectory() as profile, selectors.DefaultSelector() as monitor:
        env = dict(os.environ, SMALT_ENGINE=str(engine.resolve()), SMALT_DATA=profile)
        with (out/'native.log').open('w') as log, subprocess.Popen(
                [binary,HOME], env=env, stdin=subprocess.PIPE, stdout=subprocess.PIPE,
                stderr=log, text=True, bufsize=1) as proc:
            monitor.register(proc.stdout, selectors.EVENT_READ)

            def ask(command):
                print(command, file=proc.stdin, flush=True)
                if not monitor.select(15):
                    raise TimeoutError('Native window stopped responding')
                line = proc.stdout.readline()
                if not line:
                    raise RuntimeError('Smalt exited before reporting')
                return line.strip()

            def loaded(url, marker):
                end = time.monotonic() + 24
                while time.monotonic() < end:
                    ask('wait 350')
                    state = ask('state')
                    if f' {url} ' in state and 'loading=false' in state and marker in state:
                        return True
                return False

            try:
                ask('size 720 510')
                checks = {'load': loaded(HOME, 'Example Domain')}
                if not checks['load']:
                    raise ValueError('Journey 001 did not load')
                wheel = scroll(ask, checks)
                # Restrict the native click to the expected public link.
                point = ask("js (()=>{let a=document.querySelector('a');"
                            "if(!a||!['" + ARTICLE + "','https://iana.org/help/example-domains']"
                            ".includes(a.href))return 'missing';"
                            "let r=a.getBoundingClientRect();"
                            "return [r.left+r.width/2,r.top+r.height/2,innerWidth,innerHeight].join(',')})()")
                if not re.fullmatch(r'[0-9.]+(?:,[0-9.]+){3}', point):
                    raise ValueError('No visible IANA link at the expected destination')
                x, y, width, height = map(float, point.split(','))
                if not (0 < x < min(width, 720) and 0 < y < min(height, 510)):
                    raise ValueError('Link outside native viewport')
                ask(f'click {x} {y}')
                checks['click'] = loaded(ARTICLE, 'Example Domains')
                ask('menu Back')
                checks['back'] = loaded(HOME, 'Example Domain')
            finally:
                proc.stdin.close()
                try:
                    proc.wait(timeout=8)
                except subprocess.TimeoutExpired:
                    proc.kill()
    report = dict(checks=checks, engine_sha256=hashlib.sha256(engine.read_bytes()).hexdigest(),
                  sources_sha256=hashlib.sha256(b''.join(p.read_bytes() for p in sources)).hexdigest(),
                  wheel=wheel, case='001')
    (out/'native.json').write_text(json.dumps(report, indent=2)+'\n')
    if not all(checks.values()):
        raise ValueError(f'Native window checks: {checks}')
