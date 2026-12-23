"""Prepare the organizer's file from the reviewed diagnostic ZIP, never the trial."""

import base64
import gzip
import hashlib
import io
import json
from pathlib import Path
import re
import sys
import tarfile
import zipfile

expected = "1e000793e7b6fd81debf1b0efc5c0f19c7efb9f643282bf4c76a381730f2507b"
raw = Path(sys.argv[1]).read_bytes()
if hashlib.sha256(raw).hexdigest() != expected:
    raise SystemExit("Expected the exact 5.x / 6.x diagnostic ZIP from 2ac0ff9b2")
with zipfile.ZipFile(io.BytesIO(raw)) as archive:
    def get(name):
        return archive.read("cobalt-tab-5x-6x-diagnostic/" + name)

    plugin = get("tab.arm")
    doctor = get("kobo-doctor")
    notices = {name: get(name).decode("utf-8") for name in (
        "LICENSE", "THIRD-PARTY.md", "licenses/LICENSE-Rust-dependencies.txt"
    )}
    targets = re.findall(r"^TARGET\((N\d{3}),(\d{3}),([\d.]+),6\)$",
                         get("targets.inc").decode("ascii"), re.M)

if hashlib.sha256(doctor).hexdigest().encode() not in plugin or len(targets) != 9:
    raise SystemExit("Unexpected doctor or target list")

# Same single member and permissions as cobalt-tab/install.py. Store without
# compression to keep the approved bytes independent of zlib's compressor.
buf = io.BytesIO()
with tarfile.open(fileobj=buf, mode="w", format=tarfile.USTAR_FORMAT) as update:
    member = tarfile.TarInfo("imageformats/libcobalttab.so")
    member.size, member.mode = len(plugin), 0o755
    update.addfile(member, io.BytesIO(plugin))
stream = io.BytesIO()
with gzip.GzipFile(fileobj=stream, mode="wb", compresslevel=0, mtime=0) as zipped:
    zipped.write(buf.getvalue())
payload = stream.getvalue()
with tarfile.open(fileobj=io.BytesIO(payload), mode="r:gz") as check:
    if check.getnames() != [member.name] or check.extractfile(member.name).read() != plugin:
        raise SystemExit("Update verification failed")

bundle = json.dumps({
    "source": "https://github.com/BandarLabs/Cobalt/tree/2ac0ff9b271c2171bea6433479f5060b03771b29",
    "notices": notices,
    "doctor": base64.b64encode(doctor).decode(),
    "update": base64.b64encode(payload).decode(),
}, sort_keys=True, separators=(",", ":")).encode()
dest = Path("target/legacy-vm/Cobalt-diagnostic.cobalt-check")
dest.parent.mkdir(parents=True, exist_ok=True)
dest.write_bytes(bundle)
for name, data in (("package", bundle), ("update", payload), ("doctor", doctor)):
    print(name, len(data), hashlib.sha256(data).hexdigest())
print(targets)
