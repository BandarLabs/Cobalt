"""Starts the web-platform-tests' own server for tests that need its handlers.

    python3 tools/page-check/serve.py PATH/TO/WPT

It listens on 127.0.0.1 only, ports 8000 and 8001, and writes nothing into the
checkout. Give page-check `--server 127.0.0.1:8000`. Stop it with an interrupt or
a plain `kill` of its process id; its own processes go with it.
"""

import json
import os
import signal
import sys
import tempfile

# Set for the server's own processes too.
os.environ["PYTHONDONTWRITEBYTECODE"] = "1"
sys.dont_write_bytecode = True

if __name__ == "__main__":
    suite = os.path.abspath(sys.argv[1])
    os.environ["WPT_CHECKOUT"] = suite
else:
    suite = os.environ["WPT_CHECKOUT"]
sys.path.insert(0, os.path.join(suite, "tools"))

import localpaths  # noqa: E402,F401
from serve import serve  # noqa: E402

CONFIG = {
    "server_host": "127.0.0.1",
    "check_subdomains": False,
    "ports": {
        "http": [8000, 8001],
        "http-local": [],
        "http-public": [],
        "https": [8443, 8444],
        "https-local": [],
        "https-public": [],
        "h2": [],
        "ws": [],
        "wss": [],
        "webtransport-h3": [],
        "websocket-h3": [],
        "dns": [],
    },
    "logging": {"level": "warning"},
}

if __name__ == "__main__":
    # WPT handlers can open fixtures relative to the checkout root.
    os.chdir(suite)

    # Only an interrupt makes the server take its own processes along, and a
    # shell may have told what it runs in the background to ignore those.
    for sig in (signal.SIGTERM, signal.SIGINT):
        signal.signal(sig, signal.default_int_handler)
    with tempfile.NamedTemporaryFile("w", suffix=".json") as f:
        json.dump(CONFIG, f)
        f.flush()
        serve.run(**vars(serve.get_parser().parse_args(["--config", f.name, "--no-h2"])))
