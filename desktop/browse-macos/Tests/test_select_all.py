#!/usr/bin/env python3
"""Mac CHECKS regression. Run python3 test_select_all.py CHECKS_APP BROWSE_ENGINE."""
from pathlib import Path
import os
import selectors
import subprocess
import sys
import tempfile
import time


def check(program, engine):
    for binary in (program, engine):
        if not binary.is_file() or not os.access(binary, os.X_OK):
            raise ValueError(f"Missing executable {binary}")
    with tempfile.TemporaryDirectory() as profile, selectors.DefaultSelector() as events:
        env = dict(os.environ, SMALT_DATA=profile, TMPDIR=profile, SMALT_ENGINE=str(engine))
        proc = subprocess.Popen([program, "https://example.org/"], env=env, cwd=profile,
                                stdin=subprocess.PIPE, stdout=subprocess.PIPE, text=True, bufsize=1)
        events.register(proc.stdout, selectors.EVENT_READ)

        def ask(command):
            print(command, file=proc.stdin, flush=True)
            if not events.select(20):
                raise RuntimeError("check window did not answer " + command)
            line = proc.stdout.readline()
            if not line:
                raise RuntimeError("check window closed during " + command)
            return line.strip()

        def expect(command, expected):
            got = ask(command)
            if expected not in got:
                raise AssertionError(f"{command} expected {expected!r}, got {got!r}")

        def select():
            ask("key a 0 m")
            ask("wait 500")

        def page_selected(wanted):
            expect("js String(window.getSelection()).includes('documentation examples')", wanted)

        try:
            deadline = time.monotonic() + 45
            while time.monotonic() < deadline:
                ask("wait 500")
                state = ask("state")
                if ("loading=false" in state and "Example Domain" in state
                        and ask("js document.body.innerText.includes('documentation examples')") == "true"):
                    break
            else:
                raise RuntimeError("Example Domain did not load")
            page_selected("false")
            select()
            page_selected("true")

            ask("click 15 285")
            ask("wait 300")
            page_selected("false")
            expect("menu Open Location…", "ok")
            ask("wait 300")
            expect("field", "example.org")
            expect("type zztarget", "ok")
            expect("field", "zztarget chosen {8, 0}")
            select()
            expect("field", "zztarget chosen {0, 8}")
            page_selected("false")

            ask("key Escape 53")
            ask("wait 300")
            select()
            page_selected("true")
            print("PASS Cmd+A selects page, address text, then page again")
        finally:
            proc.stdin.close()
            try:
                proc.wait(timeout=8)
            except subprocess.TimeoutExpired:
                proc.kill()
                proc.wait()


if __name__ == "__main__":
    if len(sys.argv) != 3:
        raise SystemExit(__doc__)
    check(Path(sys.argv[1]).resolve(), Path(sys.argv[2]).resolve())
