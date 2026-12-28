#!/usr/bin/env python3
"""Drive Fanshelf against a local TLS fixture posing as AO3: look a work up
by its numeric ID, parse the work page, download the EPUB the page points to,
and open it in the reader - through the actual simulator with real taps. Then
post a chapter on the fixture and check that one tap both finds it and
downloads it, and that Update all ends on one sentence.

The fixture serves a synthetic work page and one of two downloads: the
repository's own synthetic EPUB (apps/calibre-web/fixtures/river.epub), or with
`--kind html` a synthetic work in the shape of AO3's HTML file, which Fanshelf
turns into an EPUB. No archive traffic leaves the
machine; TLS is anchored in the trust roots `kobo stream init` creates, the
same owner trust the device loads.
"""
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

from simulator_cli import build_cli, verify_cli

ROOT = Path(__file__).resolve().parents[2]
EPUB = ROOT / "apps/calibre-web/fixtures/river.epub"

# Mirrors the parser test fixture in apps/fanshelf/src/library.rs: a complete
# synthetic work page whose EPUB link is relative, the shape AO3 serves.
WORK_PAGE = """
  <html><head><title>The Lantern Library | Archive of Our Own</title></head><body>
  <h2 class="title heading">The Lantern Library</h2>
  <h3 class="byline heading"><a rel="author">River Quill</a></h3>
  <dt class="rating tags">Rating:</dt>
  <dd class="rating tags"><ul><li><a>Teen And Up Audiences</a></li></ul></dd>
  <dt class="warning tags">Archive Warning:</dt>
  <dd class="warning tags"><ul><li><a>No Archive Warnings Apply</a></li></ul></dd>
  <dt class="fandom tags">Fandoms:</dt>
  <dd class="fandom tags"><ul><li><a>Public Domain Fairy Tales</a></li><li><a>Whispered Cartographies</a></li></ul></dd>
  <blockquote class="userstuff summary module"><p>A synthetic fixture.</p></blockquote>
  <dt class="updated">Updated:</dt>
  <dd class="updated">{updated}</dd>
  <dt class="chapters">Chapters:</dt>
  <dd class="chapters">{chapters}/?</dd>
  <a href="/downloads/4242/The_Lantern_Library.{kind}?updated_at={chapters}">Download</a>
  </body></html>
"""


# The shape of the HTML file AO3 makes, which is all it offers while EPUBs are
# off: a preface, one block a chapter with its notes, and an afterword.
CHAPTER = """<div class="meta group">
  <h2 class="heading">Chapter {number}: The {ordinal} Room</h2>
  <p>Chapter Summary</p><blockquote class="userstuff"><p>A lamp is lit.</p></blockquote>
  <p>Chapter Notes</p>
  <div class="endnote-link">See the end of the chapter for <a href="#endnotes{number}">notes</a></div>
</div>
<!--chapter content-->
<div class="userstuff">{prose}</div>
<!--/chapter content-->
<div class="meta" id="endnotes{number}"><p>Chapter End Notes</p>
  <blockquote class="userstuff"><p>Thank you for reading.</p></blockquote></div>
"""
HTML_WORK = """<!DOCTYPE html PUBLIC "-//W3C//DTD XHTML 1.0 Strict//EN" "">
<html><head><meta charset="utf-8" /><title>The Lantern Library - River Quill</title>
<style type="text/css">.toc-heading {{ display: none; }}</style></head><body>
<div id="preface"><h2 class="toc-heading">Preface</h2>
  <p class="message"><b>The Lantern Library</b><br />Posted originally on the
  <a href="https://archiveofourown.org/">Archive of Our Own</a>.</p>
  <div class="meta"><dl class="tags"><dt>Rating:</dt><dd><a>Teen And Up Audiences</a></dd>
  <dt>Archive Warning:</dt><dd><a>No Archive Warnings Apply</a></dd>
  <dt>Language:</dt><dd>English</dd>
  <dt>Stats:</dt><dd>Published: 2026-09-01 Words: 4,000 Chapters: {count}/?</dd></dl>
  <h1>The Lantern Library</h1><div class="byline">by <a rel="author">River Quill</a></div>
  <p>Summary</p><blockquote class="userstuff"><p>A synthetic fixture.</p></blockquote>
  <p>Notes</p><div class="endnote-link">See the end of the work for <a href="#endnotes">notes</a></div>
  </div></div>
<div id="chapters" class="userstuff">{chapters}</div>
<div id="afterword"><h2 class="toc-heading">Afterword</h2>
  <div class="meta"><div id="endnotes"><p>End Notes</p>
  <blockquote class="userstuff"><p>The library closes at dusk.</p></blockquote></div></div>
  <p class="message">Please <a href="#">drop by the Archive and comment</a> to let the creator
  know if you enjoyed their work!</p></div>
</body></html>
"""


PICTURE = ROOT / "apps/frame/sample-photo.jpg"


def html_work(chapters, site):
    """A made-up work of `chapters` chapters, as AO3's HTML download. Its first
    chapter opens with a picture `site` has and one it has lost."""
    prose = "".join(
        f"<p>Mara turned the key and the {word} lamp answered. She read until the "
        "window went grey, set the ribbon between the pages, and listened to the "
        "shelves settle around her like a house at night.</p>"
        for word in ("first", "second", "third", "green", "last") * 3)
    prose += '<p align="center">* * *</p><p><em>The door was open.</em></p>'
    names = "First Second Third Fourth Fifth Sixth Seventh Eighth Ninth Tenth Eleventh Twelfth Last"
    pictures = "".join(f'<p><img src="{site}/pictures/{name}" alt="" /></p>'
                       for name in ("window.jpg", "lost.jpg"))
    parts = [CHAPTER.format(number=n + 1, ordinal=name, prose=prose if n else pictures + prose)
             for n, name in enumerate(names.split()[:chapters])]
    return HTML_WORK.format(count=chapters, chapters="".join(parts)).encode()


class Archive:
    """The fixture archive, and everything it was asked to do."""

    def __init__(self):
        self.pages = 0
        self.downloads = 0
        self.pictures = []
        self.chapters = 12


def handler_for(archive, epub, kind):
    class Handler(http.server.BaseHTTPRequestHandler):
        def log_message(self, *args):
            pass

        def _send(self, code, body, content_type, extra=()):
            self.send_response(code)
            self.send_header("Content-Type", content_type)
            self.send_header("Content-Length", str(len(body)))
            for name, value in extra:
                self.send_header(name, value)
            self.end_headers()
            self.wfile.write(body)

        def do_GET(self):
            path = self.path.split("?", 1)[0]
            print(f"fixture GET {self.path} range={self.headers.get('Range')}", flush=True)
            if re.fullmatch(r"/works/4242", path):
                archive.pages += 1
                updated = "2026-09-01" if archive.chapters == 12 else "2026-10-20"
                page = WORK_PAGE.replace("{chapters}", str(archive.chapters)).replace(
                    "{updated}", updated).replace("{kind}", kind)
                self._send(200, page.encode(), "text/html; charset=utf-8")
                return
            if kind == "html" and path == "/downloads/4242/The_Lantern_Library.html":
                # AO3 makes the file as it is asked for and sends all of it,
                # whatever range was asked for.
                archive.downloads += 1
                site = f"https://{self.headers['Host']}"
                self._send(200, html_work(archive.chapters, site), "text/html; charset=utf-8")
                return
            if path.startswith("/pictures/"):
                archive.pictures.append(path)
                if path == "/pictures/window.jpg":
                    self._send(200, PICTURE.read_bytes(), "image/jpeg")
                    return
            if kind == "epub" and path == "/downloads/4242/The_Lantern_Library.epub":
                offset = 0
                header = self.headers.get("Range")
                if header:
                    match = re.fullmatch(r"bytes=(\d+)-(\d*)", header)
                    if match:
                        offset = int(match.group(1))
                body = epub[offset:]
                archive.downloads += offset == 0
                if offset:
                    self._send(206, body, "application/epub+zip",
                               [("Content-Range", f"bytes {offset}-{len(epub) - 1}/{len(epub)}")])
                else:
                    self._send(200, body, "application/epub+zip")
                return
            self._send(404, b"not found", "text/plain")

    return Handler


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--output", type=Path, required=True)
    parser.add_argument("--scale", default="default")
    parser.add_argument("--kind", choices=("epub", "html"), default="epub",
                        help="the one file the fixture archive offers")
    args = parser.parse_args()
    out = args.output.resolve()
    out.mkdir(parents=True, exist_ok=True)
    target = Path(os.environ.get("CARGO_TARGET_DIR", ROOT / "target")).resolve()
    cli, provenance = build_cli(ROOT, target)
    verify_cli(cli, provenance)

    with tempfile.TemporaryDirectory(prefix="cobalt-fanshelf-epub-", dir="/tmp") as temporary:
        private = Path(temporary)
        env = dict(os.environ, TMPDIR=str(private), RUSTUP_TOOLCHAIN="1.85.1",
                   CARGO_TARGET_DIR=str(target), CARGO_PROFILE_DEV_DEBUG="0",
                   CARGO_INCREMENTAL="0", CARGO_BUILD_JOBS="1",
                   KOBO_TEXT_SCALE=args.scale, KOBO_SIM_PROFILE="clara-bw-391",
                   KOBO_SIM_CLOCK_MILLIS="1767265860000")
        env.pop("KOBO_SIM_OFFLINE", None)
        env.pop("FANSHELF_DEMO", None)
        config = private / "config"
        env.update(KOBO_STREAM_CONFIG_DIR=str(config),
                   KOBO_SIM_TRUST_DIR=str(config / "trust"))
        # --sim: the trust root goes to KOBO_SIM_TRUST_DIR and nothing looks
        # for a reader on the network.
        subprocess.run([str(cli), "stream", "init", "--sim", "--host", "127.0.0.1"],
                       cwd=ROOT, env=env, check=True, capture_output=True,
                       stdin=subprocess.DEVNULL, timeout=60)

        archive = Archive()
        # The first words on the page each kind of download opens at.
        opened = "A Walk by the River" if args.kind == "epub" else "Preface"
        epub = EPUB.read_bytes()
        server = http.server.ThreadingHTTPServer(("127.0.0.1", 0),
                                                 handler_for(archive, epub, args.kind))
        tls = ssl.SSLContext(ssl.PROTOCOL_TLS_SERVER)
        tls.load_cert_chain(config / "stream/cert.pem", config / "stream/key.pem")
        server.socket = tls.wrap_socket(server.socket, server_side=True)
        threading.Thread(target=server.serve_forever, daemon=True).start()
        env["FANSHELF_AO3_BASE"] = f"https://127.0.0.1:{server.server_port}"

        process = None
        address = None
        result = dict(provenance=provenance, scale=args.scale, kind=args.kind,
                      server="local TLS fixture", checks=[])
        with (out / "simulator.log").open("w") as log:
            def stop():
                nonlocal process
                if process is not None and process.poll() is None:
                    os.killpg(process.pid, signal.SIGTERM)
                    process.wait(timeout=15)
                process = None

            def start():
                nonlocal process, address
                offset = (out / "simulator.log").stat().st_size
                process = subprocess.Popen([str(cli), "dev", "127.0.0.1:0"],
                                           cwd=ROOT / "apps/fanshelf", env=env,
                                           stdout=log, stderr=log, start_new_session=True)
                deadline = time.monotonic() + 300
                while time.monotonic() < deadline:
                    if process.poll() is not None:
                        raise RuntimeError("Simulator exited; see simulator.log")
                    match = re.search(r"Kobo app simulator: http://(127\.0\.0\.1:\d+)",
                                      (out / "simulator.log").read_text()[offset:])
                    if match:
                        address = match.group(1)
                        return
                    time.sleep(.1)
                raise TimeoutError("Simulator startup timed out")

            def drive(*steps, timeout=240):
                command = [str(cli), "drive", "--address", address, "--ideal",
                           "--shots", str(out)]
                for step in steps:
                    command.extend(["--step", step])
                subprocess.run(command, cwd=ROOT, env=env, stdout=log, stderr=log,
                               check=True, timeout=timeout)

            def capture(name):
                drive("clean", "shot " + name)

            try:
                start()
                # An empty shelf offers to add a work; the work number is the
                # address form a reader copies off the archive.
                drive("wait-for Add an AO3 work", "wait-idle", timeout=300)
                drive("tap-id number", "wait-for Work address or number")
                drive("type 4242", "tap Open work",
                      "wait-for The Lantern Library", "wait-for River Quill",
                      "wait-for A synthetic fixture.", "wait-idle", timeout=300)
                capture("fanshelf-epub-work")
                assert archive.pages == 1, "the work page was fetched once"
                result["checks"].append(dict(
                    name="work lookup over TLS", status="passed",
                    detail="the numeric ID fetched the fixture work page over TLS "
                           "and the parsed title and byline rendered"))

                # The frozen evidence clock also paces the one-second request
                # spacing; advance it so the download fetch fires. A download
                # started from the work screen opens the reader when it lands.
                # The pictures in the HTML are two requests more, a second
                # apart like the rest.
                pictures = ["clock advance 1500", "wait-idle"] * 2 if args.kind == "html" else []
                drive("tap-id download", "clock advance 1500", "wait-idle", *pictures,
                      "wait-for " + opened, "wait-idle", timeout=300)
                capture("fanshelf-epub-reading")
                assert archive.downloads == 1, "the work was downloaded once"
                assert len(archive.pictures) == (2 if args.kind == "html" else 0), \
                    "each picture was asked for once"
                result["checks"].append(dict(
                    name="EPUB download opens in the reader", status="passed",
                    detail="the relative download link resolved against the archive "
                           "address, the work was saved to the shelf, and it "
                           f"opened straight into the reader at {opened}"))

                # Compare the rendered page, since the text at page three
                # depends on the reader's text size.
                drive("tap-at 942 702", "tap-at 942 702", "wait-idle")
                capture("fanshelf-epub-page")
                drive("tap Back", "wait-for Read", timeout=300)
                drive("tap Shelf", "wait-for reading", "wait-for Ready offline: 1 work",
                      "wait-idle", timeout=300)
                capture("fanshelf-epub-shelf")
                result["checks"].append(dict(
                    name="shelf shows the download", status="passed",
                    detail="back on the shelf the row carries the reading badge "
                           "and the home screen says one work is ready offline: "
                           "the downloaded copy persisted and the reading state "
                           "survived leaving the reader"))

                drive("restart", "wait-for Resume on page", "wait-idle",
                      "tap-id resume", "wait-idle", timeout=300)
                capture("fanshelf-epub-resumed")
                assert (out / "fanshelf-epub-page.png").read_bytes() == (
                    out / "fanshelf-epub-resumed.png").read_bytes(), "resume changed the page"
                assert archive.downloads == 1, "resume fetched the work again"
                result["checks"].append(dict(
                    name="resume after restart", status="passed",
                    detail="the shelf opened the same page offline"))
                drive("tap Back", "wait-for Read", "tap Shelf", "wait-idle")

                # A chapter is posted. Checking finds it and downloads it in
                # the same tap; nothing waits on a second screen.
                archive.chapters = 13
                drive("tap-id work-0", "wait-for-id more", "tap-id more",
                      "tap Check for new chapters", "clock advance 1500", "wait-idle",
                      "clock advance 1500", "wait-idle", *pictures, "clock advance 1500",
                      "wait-for New chapters downloaded.", "wait-idle",
                      "expect-missing No new chapters as of", timeout=300)
                capture("fanshelf-epub-check-downloads")
                assert archive.downloads == 2, \
                    "checking downloaded the new chapters exactly once"
                drive("tap Shelf", "wait-for new chapters", "wait-idle", timeout=300)
                capture("fanshelf-epub-shelf-new-chapters")
                result["checks"].append(dict(
                    name="check and download together", status="passed",
                    detail="with a thirteenth chapter posted, one tap on Check "
                           "for new chapters fetched the work page and then the "
                           "new EPUB, the work screen said the chapters were "
                           "downloaded, and the shelf marked them as not opened"))

                drive("tap Updates", "wait-for Update all", "tap Update all",
                      "clock advance 1500", "wait-idle", "clock advance 1500",
                      "wait-for Checked 1 work. No further chapters.", "wait-idle",
                      timeout=300)
                capture("fanshelf-epub-update-all")
                result["checks"].append(dict(
                    name="update all", status="passed",
                    detail="Update all checked the one work in progress and "
                           "kept its unopened chapters ready to read"))
                result["status"] = "passed"
            finally:
                stop()
                print(f"fixture served pages={archive.pages} downloads={archive.downloads}", flush=True)
        (out / "result.json").write_text(json.dumps(result, indent=2) + "\n")
        print(json.dumps(result, indent=2))


if __name__ == "__main__":
    main()
