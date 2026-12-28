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

from paint_checks import omitted_detail, painted

HERE = Path(__file__).resolve().parent
PIN = "7efa3ab5de117cfd01ac23b65a7ab58d43397238"
BASE = f"https://raw.githubusercontent.com/web-platform-tests/wpt/{PIN}/"


def source(path, digest, dest, base):
    if not dest.exists():
        with urlopen(base + path, timeout=30) as response:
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
            url = "https://wpt.live/" + path
            mime = "application/xhtml+xml" if path.endswith((".xht", ".xhtml")) else "text/html"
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
    for path in (a, b):
        if not path.exists() and path.name.endswith(".browse.png"):
            refusal = path.with_name(path.name.removesuffix(".browse.png") + ".refused")
            if refusal.is_file():
                return None
    with Image.open(a) as left, Image.open(b) as right:
        x, y = left.convert("RGB"), right.convert("RGB")
    if x.size != (800, 600) or y.size != x.size:
        raise ValueError(f"Unexpected viewport for {a} or {b}")
    r, g, b = ImageChops.difference(x, y).split()
    changed = 800 * 600 - ImageChops.lighter(ImageChops.lighter(r, g), b).histogram()[0]
    # White against green is a real failure. Identical solid canvases
    # alone cannot establish that either document was painted.
    if changed == 0 and all(lo == hi for lo, hi in x.getextrema()):
        return None
    return changed


def run():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("output", type=Path)
    parser.add_argument("--channel", default="chrome")
    parser.add_argument("--expanded", action="store_true", help="compare the broader static CSS2 corpus")
    parser.add_argument("--additional", action="store_true", help="include the expanded sample and 217 additional static wpt.live pairs")
    parser.add_argument("--strict", action="store_true", help="fail on any mismatched pair, including open cases")
    args = parser.parse_args()
    out = args.output.resolve()
    out.mkdir(parents=True, exist_ok=True)
    inputs = {}
    pairs = {}
    required = {}
    rows = (HERE / "visual.tsv").read_text().splitlines()
    if args.expanded or args.additional:
        rows.extend((HERE / "expanded.tsv").read_text().splitlines())
    if args.additional:
        rows.extend((HERE / "additional.tsv").read_text().splitlines())
    base = "https://wpt.live/" if args.additional else BASE
    for row in rows:
        test, ref, a, b, *expect = row.split("\t")
        if expect and (len(expect) != 2 or not set(expect) <= {"match", "open"}):
            raise ValueError(f"Invalid expectations for {test}")
        required[test] = expect or ["match", "match"]
        name = "-".join(Path(test).with_suffix("").parts[-2:])
        if name in inputs or name + "-ref" in inputs:
            raise ValueError(name)
        pairs[name] = test, ref
        for key, path, digest in [(name, test, a), (name + "-ref", ref, b)]:
            source(path, digest, out / (key + ".html"), base)
            inputs[key] = path
    (out / "inputs.txt").write_text("\n".join(inputs))
    # A filter matching zero Rust tests also exits successfully. Never
    # accept stale screenshots in that case.
    for key in inputs:
        (out / (key + ".browse.png")).unlink(missing_ok=True)
        (out / (key + ".refused")).unlink(missing_ok=True)
    subprocess.run(["cargo", "test", "--locked", "-p", "kobo-browser",
                    "tests::paint_public_reftests", "--", "--ignored", "--exact"],
                   cwd=HERE.parents[3], check=True, env=dict(os.environ, BROWSE_REFTEST_DIR=str(out)))
    for key in inputs:
        png = (out / (key + ".browse.png")).is_file()
        refusal = (out / (key + ".refused")).is_file()
        if png == refusal:
            raise RuntimeError(f"Missing or ambiguous Browse result: {key}")
    version = chrome(inputs, out, args.channel)
    rows = []
    cards = []
    for name, (test, ref) in pairs.items():
        shots = [f"{name}{suffix}.{engine}.png"
                 for engine in ("browse", "chrome") for suffix in ("", "-ref")]
        browse, reference, chromium, target = [out / f for f in shots]
        results = dict(browse=compare(browse, reference), chrome=compare(chromium, target),
                       cross=compare(browse, chromium))
        # A shared omission can make test and reference match pixel for pixel.
        # Enforce a separate visible outcome on both sides when one is known.
        checks = [painted(test, image) for image in (browse, reference) if image.exists()]
        visible = None
        if any(check is not None for check in checks):
            visible = len(checks) == 2 and all(checks)
        control = None
        if visible is not None:
            control = all(painted(test, image) for image in (chromium, target))
        issues = sorted({issue for path in (browse, reference) if path.exists()
                         if (issue := omitted_detail(test, path))})
        if any(omitted_detail(test, path) for path in (chromium, target)):
            control = False
        rows.append(dict(test=test, reference=ref, visible=visible, chrome_visible=control,
                         issues=issues, **results))
        label = " · ".join(f"{engine} {diff if diff is not None else 'blank'}"
                           for engine, diff in results.items())
        if issues:
            label += " · " + html.escape(" · ".join(issues))
        if visible is False:
            label += " · required Browse paint missing"
        if control is False:
            label += " · Chrome paint control failed"
        cards.append(f'<h2><a href="{base}{test}">{html.escape(name)}</a></h2><p>{label}</p>')
        for f in shots:
            if (out / f).exists():
                cards.append(f'<a href="{f}"><img loading="lazy" alt="{f}" src="{f}"></a>')
            else:
                reason = (out / (f.removesuffix(".browse.png") + ".refused")).read_text()
                cards.append(f'<span>Browse declined this page ({html.escape(reason)})</span>')
    scores = {k: sum(row[k] == 0 for row in rows) for k in ("browse", "chrome", "cross")}
    guarded = [row for row in rows if row["visible"] is not None]
    verified = sum(row["browse"] == 0 and row["visible"] is not False and not row["issues"] for row in rows)
    paint = {"checked": len(guarded), "passed": sum(row["visible"] for row in guarded)}
    print(version, len(rows), scores, "visible", paint, "matches after checks", verified)
    data = dict(source=base, pin=None if args.additional else PIN, chrome_version=version, viewport=[800, 600], javascript=False,
                exact_matches=scores, visible_checks=paint, browse_after_checks=verified, cases=rows)
    (out / "results.json").write_text(json.dumps(data, indent=2) + "\n")
    (out / "index.html").write_text(
        '<!doctype html><meta charset="utf-8"><title>Browse and Chrome · WPT</title>'
        '<style>body{font:16px system-ui;margin:3%}img{width:24%;border:1px solid #ccc}'
        'a{color:#174762}h2{font-size:18px;margin-top:2em}</style>'
        f'<h1>{len(rows)} static Web Platform Tests</h1><p>Exact reference matches for Browse Page '
        f'{scores["browse"]}, Chrome {version} {scores["chrome"]}. '
        f'The two engines rendered {scores["cross"]} identical test screenshots.</p>'
        f'<p>Required details present in {paint["passed"]} of {paint["checked"]} checked pairs. '
        f'{verified} Browse pairs match after excluding failed drawing checks. Other pairs '
        'may still match despite shared omissions.</p>'
        '<p>JavaScript off · 800 × 600 · desktop. Each row shows Browse test, Browse reference, '
        'Chrome test and Chrome reference. Counts are differing pixels. Cross compares test images '
        'between engines. Blank or refused images cannot pass. Click a screenshot for full size.</p>'
        + "".join(cards))
    failures = []
    for row in rows:
        if args.strict and row["issues"]:
            failures.append(f"shared omission {row['test']}")
        if row["chrome_visible"] is False:
            failures.append(f"Chrome paint control failed {row['test']}")
        if row["visible"] is False:
            failures.append(f"missing required paint {row['test']}")
        for engine, expect in zip(("browse", "chrome"), required[row["test"]]):
            if row[engine] != 0 and (args.strict or expect == "match"):
                failures.append(f"{engine} {row['test']}")
    if failures:
        raise SystemExit("Unexpected reference mismatches:\n" + "\n".join(failures))


if __name__ == "__main__":
    run()
