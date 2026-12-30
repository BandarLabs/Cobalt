"""Drive an isolated Smalt CHECKS window, without sending input to other apps."""
from contextlib import contextmanager
import os
import selectors
import subprocess
import tempfile
import time


@contextmanager
def example_window(program, engine):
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
            yield ask, expect
        finally:
            proc.stdin.close()
            try:
                proc.wait(timeout=8)
            except subprocess.TimeoutExpired:
                proc.kill()
                proc.wait()
