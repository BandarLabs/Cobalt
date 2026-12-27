#!/usr/bin/env python3
"""Tap a link to an AO3 work in Browse and check that Fanshelf opens on it,
that Back returns to the same page of the same visit, and that the work's own
page can still be read in Browse. Then do the same tap with no Fanshelf there.

Browse, Fanshelf and the launcher run as real programs under the runtime
simulator. Both the page the link is on and the work Fanshelf shows come from
a TLS fixture on this machine. Every app starts offline and is only given a
network for a page of the fixture's, so nothing here can ask AO3 for anything,
even when the routing under test is broken.
"""
import argparse
from contextlib import contextmanager
import http.server
import json
import os
from pathlib import Path
import re
import signal
import ssl
import subprocess
import sys
import tempfile
import threading
import time

from simulator_cli import build_cli, verify_cli

ROOT = Path(__file__).resolve().parents[2]
WORK = "https://archiveofourown.org/works/4242"

# The first visit paints the listing as a page image. Tap the first link
# inside it, then check the request and the app that received it. Back from
# the offline work restores the text view, with links that have labels.
WORK_TAP = "tap-at 155,353"

LISTING = """<!doctype html><title>Reading list</title><main><h1>Reading list</h1>
<p>Three things to read by the window this week.</p>
<p><a href="{work}">The Lantern Library, about a keeper</a></p>
<p><a href="/notes">Notes from last week, still here</a></p></main>"""
NOTES = """<!doctype html><title>Last week</title><main><h1>Last week</h1>
<p>A page on the same site, which no app opens.</p></main>"""

# The shape AO3 serves, with made-up contents. The summary is long enough to
# be cut on the page, which is what puts every control in the bar at once.
WORK_PAGE = """<html><head><title>The Lantern Library | Archive of Our Own</title></head><body>
<h2 class="title heading">The Lantern Library</h2>
<h3 class="byline heading"><a rel="author">River Quill</a></h3>
<dt class="rating tags">Rating:</dt>
<dd class="rating tags"><ul><li><a>Teen And Up Audiences</a></li></ul></dd>
<dt class="warning tags">Archive Warning:</dt>
<dd class="warning tags"><ul><li><a>No Archive Warnings Apply</a></li></ul></dd>
<dt class="fandom tags">Fandoms:</dt>
<dd class="fandom tags"><ul><li><a>Public Domain Fairy Tales</a></li></ul></dd>
<blockquote class="userstuff summary module"><p>A synthetic fixture. {more}</p></blockquote>
<dt class="updated">Updated:</dt><dd class="updated">2026-09-01</dd>
<dt class="chapters">Chapters:</dt><dd class="chapters">12/?</dd>
<a href="/downloads/4242/The_Lantern_Library.epub">Download</a></body></html>""".replace(
    "{more}", "A lantern keeper finds a door behind the last shelf. " * 24)


def handler_for(asked):
    pages = {"/list": LISTING.format(work=WORK), "/notes": NOTES, "/works/4242": WORK_PAGE}

    class Handler(http.server.BaseHTTPRequestHandler):
        def log_message(self, *args):
            pass

        def do_GET(self):
            path = self.path.split("?", 1)[0]
            page = pages.get(path)
            if path != "/favicon.ico":
                asked.append(path)
            body = (page or "not found").encode()
            self.send_response(200 if page else 404)
            self.send_header("Content-Type", "text/html; charset=utf-8")
            self.send_header("Content-Length", str(len(body)))
            self.end_headers()
            self.wfile.write(body)

    return Handler


@contextmanager
def simulator(cli, env, apps, log_path):
    """The runtime with the launcher and `apps`, and a function that drives it."""
    with log_path.open("w") as log:
        process = subprocess.Popen(
            [str(cli), "dev", "--runtime", "127.0.0.1:0", "--apps", ",".join(apps)],
            cwd=ROOT, env=env, stdout=log, stderr=log, start_new_session=True)
        try:
            deadline = time.monotonic() + 600
            while True:
                match = re.search(r"Kobo runtime simulator: http://(127\.0\.0\.1:\d+)",
                                  log_path.read_text())
                if match:
                    break
                if process.poll() is not None or time.monotonic() > deadline:
                    raise RuntimeError("The simulator did not start: "
                                       + log_path.read_text()[-2000:])
                time.sleep(.1)

            def drive(*steps):
                command = [str(cli), "drive", "--address", match.group(1), "--ideal",
                           "--shots", str(log_path.parent)]
                for step in steps:
                    command.extend(["--step", step])
                subprocess.run(command, cwd=ROOT, env=env, check=True, timeout=180)

            yield drive
        finally:
            if process.poll() is None:
                os.killpg(process.pid, signal.SIGTERM)
                try:
                    process.wait(timeout=5)
                except subprocess.TimeoutExpired:
                    os.killpg(process.pid, signal.SIGKILL)
                    process.wait(timeout=5)


def open_listing(site):
    """From the launcher to the page with the link, with Browse then offline.

    An app opens in the state the reader was last put in, so going offline
    before Browse opens also keeps Browse from asking for its home page."""
    return ("wait-for Browse", "scenario offline", "tap Browse", "wait-for-id browser-more",
            "tap-id browser-more", "tap-id home", "wait-for Search the web",
            "scenario normal", "tap-id address", f"type {site}/list",
            "tap-id kb.enter", "wait-for /list", "wait-idle",
            "scenario offline")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--output", type=Path, required=True)
    parser.add_argument("--scale", default="default")
    args = parser.parse_args()
    out = args.output.resolve()
    out.mkdir(parents=True, exist_ok=True)
    target = Path(os.environ.get("CARGO_TARGET_DIR", ROOT / "target")).resolve()
    cli, provenance = build_cli(ROOT, target)
    verify_cli(cli, provenance)

    with tempfile.TemporaryDirectory(prefix="cobalt-links-", dir="/tmp") as temporary:
        private = Path(temporary)
        config = private / "config"
        env = dict(os.environ, TMPDIR=str(private), RUSTUP_TOOLCHAIN="1.85.1",
                   CARGO_TARGET_DIR=str(target), CARGO_PROFILE_DEV_DEBUG="0",
                   CARGO_INCREMENTAL="0", KOBO_TEXT_SCALE=args.scale,
                   KOBO_SIM_PROFILE="clara-bw-391",
                   KOBO_STREAM_CONFIG_DIR=str(config),
                   KOBO_SIM_TRUST_DIR=str(config / "trust"))
        for name in ("KOBO_SIM_OFFLINE", "FANSHELF_DEMO", "KOBO_SIM_CLOCK_MILLIS"):
            env.pop(name, None)
        subprocess.run([str(cli), "stream", "init", "--sim", "--host", "127.0.0.1"],
                       cwd=ROOT, env=env, check=True, capture_output=True,
                       stdin=subprocess.DEVNULL, timeout=60)
        subprocess.run([sys.executable, str(ROOT / "scripts/sim-notes-read.py"), str(private)],
                       check=True)

        asked = []
        server = http.server.ThreadingHTTPServer(("127.0.0.1", 0), handler_for(asked))
        tls = ssl.SSLContext(ssl.PROTOCOL_TLS_SERVER)
        tls.load_cert_chain(config / "stream/cert.pem", config / "stream/key.pem")
        server.socket = tls.wrap_socket(server.socket, server_side=True)
        threading.Thread(target=server.serve_forever, daemon=True).start()
        site = f"https://127.0.0.1:{server.server_port}"
        env["FANSHELF_AO3_BASE"] = site
        checks = []

        def passed(name, detail):
            checks.append(dict(name=name, status="passed", detail=detail))

        with simulator(cli, env, ("browser", "fanshelf"), out / "with-fanshelf.log") as drive:
            drive(*open_listing(site), "shot links-1-browse")
            drive(WORK_TAP, "wait-for Try again",
                  "expect Open page in Browse", "wait-idle", "shot links-2-offline")
            assert asked == ["/list"], asked
            drive("scenario normal", "tap Try again", "wait-for Work preview",
                  "wait-for Rating: Teen And Up Audiences", "wait-for Save for later",
                  "wait-idle", "shot links-3-fanshelf")
            assert asked == ["/list", "/works/4242"], asked
            passed("a tapped work link opens in Fanshelf",
                   "the preview came from one request for the work and none for a download")
            drive("tap-id more", "wait-for Open page in Browse", "shot links-4-menu",
                  "expect Shelf", "tap Back", "expect-missing Open page in Browse")
            drive("tap Back", "wait-for /list", "wait-idle", "shot links-5-back")
            assert asked == ["/list", "/works/4242"], asked
            passed("Back returns to the page in Browse", "without asking for it again")

            # Fanshelf still has the work, so neither app needs a network here.
            drive("scenario offline", WORK_TAP, "wait-for Work preview",
                  "scenario offline", "wait-idle", "tap-id more", "tap Open page in Browse", f"wait-for {WORK}",
                  "wait-for No Wi-Fi", "wait-idle", "shot links-6-page-in-browse")
            passed("the page itself opens in Browse",
                   "Browse asked for the address that was tapped, and was offline")
            drive("tap-id back", "wait-for /list", "wait-idle",
                  "scenario normal", "tap Notes from last week",
                  "wait-for /notes", "wait-idle")
            assert asked[-1] == "/notes", asked
            passed("a link nobody declares opens in Browse",
                   "and Browse kept its history through both visits to Fanshelf")

        asked.clear()
        with simulator(cli, env, ("browser",), out / "without-fanshelf.log") as drive:
            drive(*open_listing(site), WORK_TAP, f"wait-for {WORK}",
                  "wait-for No Wi-Fi", "wait-idle", "shot links-7-no-fanshelf")
            assert asked == ["/list"], asked
            passed("with no Fanshelf the link opens in Browse", "as it did before")

        result = dict(provenance=provenance, scale=args.scale, server="local TLS fixture",
                      hardware_validation=False, checks=checks, status="passed")
        (out / "result.json").write_text(json.dumps(result, indent=2) + "\n")
        print(json.dumps(result, indent=2))


if __name__ == "__main__":
    main()
