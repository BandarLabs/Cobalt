"""Package the stripped volunteer probe as one offline file."""

import base64
import hashlib
from pathlib import Path
import subprocess

target = "armv7-unknown-linux-musleabihf"
out = Path("target/legacy-vm")
out.mkdir(parents=True, exist_ok=True)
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
page = (template.replace("__ARM_BASE64__", base64.b64encode(binary).decode("ascii"))
        .replace("__PROBE_SHA256__", hashlib.sha256(binary).hexdigest())
        .replace("__PROBE_SIZE__", str(len(binary))))
kit = out / "Cobalt-Check.html"
kit.write_bytes(page.encode("utf-8"))
for path in (probe, kit):
    print(hashlib.sha256(path.read_bytes()).hexdigest(), path)
