"""Package one locally built plugin, its doctor and a self-contained USB installer."""

import argparse
import hashlib
from pathlib import Path
import zipfile

HERE = Path(__file__).resolve().parent


def pack(qt, plugin, doctor, out, trial=None):
    tab, probe = plugin.read_bytes(), doctor.read_bytes()
    for binary in (tab, probe):
        if not (binary.startswith(b"\x7fELF\x01\x01") and binary[18:20] == b"\x28\0"):
            raise ValueError("Expected little-endian ARM32 binaries")
    if (
        f"libQt{qt}Widgets.so.{qt}".encode() not in tab
        or b"qt_plugin_instance" not in tab
    ):
        raise ValueError("Incorrect plugin SDK")
    if not trial and hashlib.sha256(probe).hexdigest().encode() not in tab:
        raise ValueError("Doctor differs from the copy pinned in the plugin")
    if (
        qt == 6
        and not trial
        and any(x in tab for x in (b"cobalt-launch.sh", b"/bin/sh", b"startDetached"))
    ):
        raise ValueError("Qt 6 diagnostic must have no shell or launcher")
    name = "cobalt-tab-4x-pilot" if qt == 5 else "cobalt-tab-5x-6x-diagnostic"
    files = {
        "tab.arm": tab,
        "kobo-doctor": probe,
        "targets.inc": (HERE / "targets.inc").read_bytes(),
    }
    if trial:
        if qt != 6 or b"--qt6-pilot" not in tab or b"/bin/sh" in tab:
            raise ValueError("Expected the dedicated Qt 6 trial")
        name = "cobalt-tab-5x-6x-trial"
        del files["kobo-doctor"]
        for binary in ("kobod", "kobo-launcher", "kobo-books"):
            data = (trial / binary).read_bytes()
            if not data.startswith(b"\x7fELF\x01\x01") or data[18:20] != b"\x28\0":
                raise ValueError(f"Expected ARM32 {binary}")
            if hashlib.sha256(data).hexdigest().encode() not in tab:
                raise ValueError(f"{binary} differs from the copy pinned in the plugin")
            files[binary] = data
        if b"--qt6-pilot" not in files["kobod"]:
            raise ValueError("Runtime lacks the trial entry point")
    hashes = {key: hashlib.sha256(data).hexdigest() for key, data in files.items()}
    template = (HERE / "install.py").read_text()
    files["install.py"] = template.replace(
        "QT = 0\nDIGESTS = {}", f"QT = {qt}\nDIGESTS = {hashes!r}"
    ).encode()
    files["README.md"] = (HERE / "README.md").read_bytes()
    root = HERE.parent.parent
    for record in (
        "LICENSE",
        "THIRD-PARTY.md",
        "licenses/LICENSE-Rust-dependencies.txt",
    ):
        files[record] = (root / record).read_bytes()
    out.mkdir(parents=True, exist_ok=True)
    path = out / (name + ".zip")
    with zipfile.ZipFile(path, "w") as z:
        for key, data in files.items():
            z.writestr(
                zipfile.ZipInfo(name + "/" + key),
                data,
                compress_type=zipfile.ZIP_DEFLATED,
            )
    print(hashlib.sha256(path.read_bytes()).hexdigest(), path)
    return path


if __name__ == "__main__":
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument("qt", type=int, choices=(5, 6))
    p.add_argument("plugin", type=Path)
    p.add_argument("doctor", type=Path)
    p.add_argument("out", type=Path)
    p.add_argument("--trial", type=Path)
    pack(**vars(p.parse_args()))
