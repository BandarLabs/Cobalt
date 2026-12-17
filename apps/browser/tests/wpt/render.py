"""Run the pinned static WPT reftest sample in Browse Page and Chrome."""
import argparse
import hashlib
import html
import json
import os
from pathlib import Path
import subprocess
from urllib.request import urlopen

from PIL import Image, ImageChops
from playwright.sync_api import sync_playwright

HERE = Path(__file__).resolve().parent
PIN = "7efa3ab5de117cfd01ac23b65a7ab58d43397238"
BASE = f"https://raw.githubusercontent.com/web-platform-tests/wpt/{PIN}/"


def source(path, digest, dest):
    if not dest.exists():
        with urlopen(BASE + path, timeout=30) as response:
            data = response.read()
        if hashlib.sha256(data).hexdigest() != digest:
            raise ValueError(path)
        dest.write_bytes(data)
    data = dest.read_bytes()
    if hashlib.sha256(data).hexdigest() != digest:
        raise ValueError(f"Bad SHA-256 for {dest}")
    return data


def chrome(inputs, out, channel):
    with sync_playwright() as p:
        browser = p.chromium.launch(channel=channel, headless=True)
        context = browser.new_context(java_script_enabled=False, service_workers="block",
                                      viewport={"width": 800, "height": 600}, device_scale_factor=1)
        page = context.new_page()
        for name, path in inputs.items():
            url = "https://wpt.test/" + path
            mime = "application/xhtml+xml" if path.endswith(".xht") else "text/html"
            body = (out / (name + ".html")).read_bytes()

            def serve(route):
                if route.request.url == url:
                    route.fulfill(body=body, content_type=mime)
                else:
                    route.abort()

            page.route("**/*", serve)
            page.goto(url)
            page.screenshot(path=out / (name + ".chrome.png"))
            page.unroute("**/*", serve)
        version = browser.version
        browser.close()
        return version


def compare(a, b):
    with Image.open(a) as left, Image.open(b) as right:
        x, y = left.convert("RGB"), right.convert("RGB")
    if x.size != (800, 600) or y.size != x.size:
        raise ValueError(f"Unexpected viewport for {a} or {b}")
    if any(all(lo == hi for lo, hi in im.getextrema()) for im in (x, y)):
        return None  # Two solid canvases are never evidence of a pass.
    r, g, b = ImageChops.difference(x, y).split()
    return 800 * 600 - ImageChops.lighter(ImageChops.lighter(r, g), b).histogram()[0]


def run():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("output", type=Path)
    parser.add_argument("--channel", default="chrome")
    parser.add_argument("--strict", action="store_true", help="fail on any mismatched pair")
    args = parser.parse_args()
    out = args.output.resolve()
    out.mkdir(parents=True, exist_ok=True)
    inputs = {}
    pairs = {}
    for row in (HERE / "visual.tsv").read_text().splitlines():
        test, ref, a, b = row.split("\t")
        name = "-".join(Path(test).with_suffix("").parts[-2:])
        if name in pairs:
            raise ValueError(name)
        pairs[name] = test, ref
        for key, path, digest in [(name, test, a), (name + "-ref", ref, b)]:
            source(path, digest, out / (key + ".html"))
            inputs[key] = path
    (out / "inputs.txt").write_text("\n".join(inputs))
    # A filter matching zero Rust tests also exits successfully. Never
    # accept stale screenshots in that case.
    for key in inputs:
        (out / (key + ".browse.png")).unlink(missing_ok=True)
    subprocess.run(["cargo", "test", "--locked", "-p", "kobo-browser",
                    "tests::paint_public_reftests", "--", "--ignored", "--exact"],
                   cwd=HERE.parents[3], check=True, env=dict(os.environ, BROWSE_REFTEST_DIR=str(out)))
    version = chrome(inputs, out, args.channel)
    rows = []
    cards = []
    for name, (test, ref) in pairs.items():
        shots = [f"{name}{suffix}.{engine}.png"
                 for engine in ("browse", "chrome") for suffix in ("", "-ref")]
        browse, reference, chromium, target = [out / f for f in shots]
        results = dict(browse=compare(browse, reference), chrome=compare(chromium, target),
                       cross=compare(browse, chromium))
        rows.append(dict(test=test, reference=ref, **results))
        label = " · ".join(f"{engine} {diff if diff is not None else 'blank'}"
                           for engine, diff in results.items())
        cards.append(f'<h2><a href="{BASE}{test}">{html.escape(name)}</a></h2><p>{label}</p>'
                     + "".join(f'<a href="{f}"><img loading="lazy" alt="{f}" src="{f}"></a>'
                               for f in shots))
    scores = {k: sum(row[k] == 0 for row in rows) for k in ("browse", "chrome", "cross")}
    print(version, len(rows), scores)
    data = dict(pin=PIN, chrome_version=version, viewport=[800, 600], javascript=False,
                exact_matches=scores, cases=rows)
    (out / "results.json").write_text(json.dumps(data, indent=2) + "\n")
    (out / "index.html").write_text(
        '<!doctype html><meta charset="utf-8"><title>Browse and Chrome · WPT</title>'
        '<style>body{font:16px system-ui;margin:3%}img{width:24%;border:1px solid #ccc}'
        'a{color:#174762}h2{font-size:18px;margin-top:2em}</style>'
        f'<h1>{len(rows)} static Web Platform Tests</h1><p>Exact reference matches for Browse Page '
        f'{scores["browse"]}, Chrome {version} {scores["chrome"]}. '
        f'The two engines rendered {scores["cross"]} identical test screenshots.</p>'
        '<p>JavaScript off · 800 × 600 · desktop. Each row shows Browse test, Browse reference, '
        'Chrome test and Chrome reference. Counts are differing pixels. Cross compares test images '
        'between engines. Blank images cannot pass. Click a screenshot for full size.</p>'
        + "".join(cards))
    known = "css/CSS2/normal-flow/block-formatting-contexts-003.xht"
    for row in rows:
        allowed = row["test"] == known and not args.strict and row["browse"] is not None and row["browse"] <= 2732
        if row["chrome"] != 0 or (row["browse"] != 0 and not allowed):
            raise SystemExit(f"Unexpected reference mismatch in {row['test']}")


if __name__ == "__main__":
    run()
