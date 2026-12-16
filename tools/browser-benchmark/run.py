"""Probe public HTML and a local paired Sidekick. Save timings, never page bodies."""
import argparse
import csv
import http.client
import json
import os
import ssl
import sys
import time
from html.parser import HTMLParser
from pathlib import Path
from urllib.parse import urlsplit
from urllib.request import Request, urlopen
from urllib.error import HTTPError

HERE = Path(__file__).resolve().parent
LIMIT = 1024 * 1024


class Body(HTMLParser):
    def __init__(self):
        super().__init__()
        self.parts = []
        self.skip = 0

    def handle_starttag(self, tag, attrs):
        if tag in ("script", "style", "template", "title"):
            self.skip += 1

    def handle_endtag(self, tag):
        if tag in ("script", "style", "template", "title"):
            self.skip = max(0, self.skip - 1)

    def handle_data(self, data):
        if not self.skip:
            self.parts.append(data)


def read_cases():
    with (HERE / "urls.tsv").open(encoding="utf-8") as stream:
        rows = list(csv.DictReader(stream, delimiter="\t"))
    if (len(rows) != 100 or len({row["url"] for row in rows}) != 100
            or any(row["id"] != f"{n:03}" or not row["marker"] or not row["check"]
                   or urlsplit(row["url"]).scheme not in ("http", "https")
                   for n, row in enumerate(rows, 1))):
        raise ValueError("Expected exactly 100 unique, numbered web destinations")
    return rows


def companion(port):
    root = Path(os.environ.get("KOBO_SIDEKICK_CONFIG_DIR", Path.home() / ".config/kobo")) / "sidekick"
    trust = ssl.create_default_context(cafile=str(root / "ca-cert.pem"))
    token = (root / "browser-token").read_text().strip()

    def render(url):
        parts = urlsplit(url)
        if parts.scheme != "https" or parts.query:
            return "skip", b""
        # Never follow a redirect with a pairing token. Only contact local Sidekick.
        connection = http.client.HTTPSConnection("127.0.0.1", port, context=trust, timeout=14)
        try:
            data = json.dumps({"token": token, "url": url.partition("#")[0]}).encode()
            connection.request("POST", "/browser/render", data, {"Content-Type": "application/json"})
            response = connection.getresponse()
            return response.status, response.read(LIMIT + 1)
        finally:
            connection.close()
    return render


def direct(url):
    try:
        with urlopen(Request(url, headers={"User-Agent": "Cobalt browser benchmark"}), timeout=12) as page:
            return page.status, page.read(LIMIT + 1)
    except HTTPError as error:
        return error.code, b""


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("mode", choices=["check", "direct", "sidekick"])
    parser.add_argument("--port", type=int, default=9331)
    parser.add_argument("--ids", nargs="+", type=int, choices=range(1, 101), metavar="ID")
    args = parser.parse_args()
    cases = read_cases()
    if args.mode == "check":
        print("100 unique URLs")
        return
    fetch = direct if args.mode == "direct" else companion(args.port)
    writer = csv.writer(sys.stdout, delimiter="\t", lineterminator="\n")
    writer.writerow(["id", "status", "seconds", "bytes", "marker", "note"])
    for case in cases:
        if args.ids and int(case["id"]) not in args.ids:
            continue
        start = time.monotonic()
        status, body, marker, note = 0, b"", "", ""
        try:
            status, body = fetch(case["url"])
            if status == 200:
                if body.startswith(b"%PDF"):
                    marker = "pdf"
                else:
                    page = Body()
                    page.feed(body.decode("utf-8", errors="replace"))
                    text = " ".join(" ".join(page.parts).split())
                    marker = "yes" if case["marker"].casefold() in text.casefold() else "no"
                if len(body) > LIMIT:
                    note = "first MiB only"
        except (OSError, http.client.HTTPException, ValueError) as error:
            note = type(error).__name__
        writer.writerow([case["id"], status, round(time.monotonic() - start, 2),
                         len(body), marker, note])
        sys.stdout.flush()
        time.sleep(0.4)


if __name__ == "__main__":
    main()
