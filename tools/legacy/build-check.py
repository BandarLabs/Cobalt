"""Build one offline volunteer kit with the official pinned NickelMenu release."""

import base64
import hashlib
import html
import io
from pathlib import Path
import subprocess
import tarfile

target = "armv7-unknown-linux-musleabihf"
out = Path("target/legacy-vm")
helper = out / "verify-menu"
helper.mkdir(parents=True, exist_ok=True)


def download(url, expected):
    data = subprocess.check_output([
        "curl", "--fail", "--silent", "--show-error", "--location", "--retry", "2",
        "--proto", "=https", "--max-time", "60", url,
    ])
    if hashlib.sha256(data).hexdigest() != expected:
        raise SystemExit("Unexpected NickelMenu download. No kit built.")
    return data


archive = download(
    "https://github.com/pgaskin/NickelMenu/releases/download/v0.6.0/KoboRoot.tgz",
    "322ff9aa863860e8f5f7e0b55cae561c54bf95983b9bce1d19819d1225d064af",
)
notice = download(
    "https://raw.githubusercontent.com/pgaskin/NickelMenu/v0.6.0/LICENSE",
    "16ab8b4d63c2b06fd0b0ad647e461478906124c9041b44b4cc6da73dcf9a87cc",
)
doc = "./mnt/onboard/.adds/nm/doc"
with tarfile.open(fileobj=io.BytesIO(archive), mode="r:gz") as package:
    if sorted(package.getnames()) != [doc, "./usr/local/Kobo/imageformats/libnm.so"] or not all(
        item.isfile() for item in package
    ):
        raise SystemExit("Unexpected NickelMenu contents")
    # Test fixtures stay in the ignored build directory. Never extract the plugin.
    (helper / "doc").write_bytes(package.extractfile(doc).read())
(helper / "KoboRoot.tgz").write_bytes(archive)
probe = out / "legacy-check"
subprocess.run([
    "cargo", "build", "--release", "--locked", "--target", target,
    "-p", "kobo-abi", "--example", "legacy-check",
], check=True)
subprocess.run([
    f"{target}-strip", "-o", probe,
    Path("target") / target / "release/examples/legacy-check",
], check=True)
binary = probe.read_bytes()
template = Path(__file__).with_name("check.html").read_text(encoding="utf-8")
targets = Path(__file__).with_name("tab-targets.js").read_text(encoding="utf-8")
tab_script = targets + Path(__file__).with_name("tab-check.js").read_text(encoding="utf-8")
template = template.replace("/* TAB_DIAGNOSTIC */", tab_script)
page = (template.replace("__ARM_BASE64__", base64.b64encode(binary).decode("ascii"))
        .replace("__NICKELMENU__", base64.b64encode(archive).decode("ascii"))
        .replace("__NOTICE__", html.escape(notice.decode("utf-8")))
        .replace("__PROBE_SHA256__", hashlib.sha256(binary).hexdigest())
        .replace("__PROBE_SIZE__", str(len(binary))))
kit = out / "Cobalt-Check.html"
kit.write_bytes(page.encode("utf-8"))
for path in (probe, kit):
    print(hashlib.sha256(path.read_bytes()).hexdigest(), path)


# Render the same self-contained probe, menu and drive logic for Pages.
# No network requests are needed after the initial page and site styles load.
def content_hash(text):
    return base64.b64encode(hashlib.sha256(text.encode("utf-8")).digest()).decode("ascii")


def between(text, tag):
    return text.split(f"<{tag}>", 1)[1].split(f"</{tag}>", 1)[0]


installer = Path("docs/install/index.html").read_text(encoding="utf-8")
header = installer[installer.index("<header "):installer.index("</header>") + len("</header>")]
footer = "<footer>" + between(installer, "footer") + "</footer>"
script = between(page, "script")
layout = Path(__file__).with_name("site.html").read_text(encoding="utf-8")
site = (layout.replace("__HEADER__", header.replace(' aria-current="page"', ""))
        .replace("__FOOTER__", footer)
        .replace("__CSS_HASH__", content_hash(between(layout, "style")))
        .replace("__JS_HASH__", content_hash(script))
        .replace("__NOTICE__", html.escape(notice.decode("utf-8")))
        .replace("__SCRIPT__", script))
hosted = out / "kobo-check/index.html"
hosted.parent.mkdir(exist_ok=True)
hosted.write_bytes(site.encode("utf-8"))
print(hashlib.sha256(hosted.read_bytes()).hexdigest(), hosted)

# The public stock check has no native packages or file modification code.
stock = Path(__file__).with_name("stock.html").read_text(encoding="utf-8")
stock = stock.replace("/* TARGETS */", targets)
stock = (stock.replace("__HEADER__", header.replace(' aria-current="page"', ""))
         .replace("__FOOTER__", footer)
         .replace("__CSS_HASH__", content_hash(between(stock, "style")))
         .replace("__JS_HASH__", content_hash(between(stock, "script"))))
volunteer = hosted.with_name("stock.html")
volunteer.write_text(stock, encoding="utf-8")
print(hashlib.sha256(volunteer.read_bytes()).hexdigest(), volunteer)
