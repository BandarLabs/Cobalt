"""Exercise the two actual Qt 6 ZIP installers on temporary directories only."""

import json
import re
from pathlib import Path
import subprocess
import sys
import tarfile
import tempfile
import zipfile


ROOT = Path(__file__).resolve().parents[2]


def install(package, model, code, firmware, trial):
    with tempfile.TemporaryDirectory() as temp:
        volume = Path(temp) / "reader"
        metadata = volume / ".kobo"
        metadata.mkdir(parents=True)
        (metadata / "version").write_text(
            f"{model}test,x,{firmware},x,y,00000000-0000-0000-0000-000000000{code}\n"
        )
        command = [sys.executable, str(package / "install.py"), str(volume)]
        # Model the shape of a diagnostic for installer testing only. The
        # fixture never reaches a real reader or the runtime write gate.
        if trial:
            report = Path(temp) / "report.json"
            data = json.loads(
                (ROOT / "docs/quality/fixtures/clara-bw-synthetic.json").read_text()
            )
            data["origin"] = "cobalt-device-probe"
            data["observed"]["identity"] = dict(
                serial_prefix=model,
                firmware_version=firmware,
                device_code=code,
                kernel_release="4.9.77",
            )
            data["tab_checks"] = dict.fromkeys(
                (
                    "event_fifo",
                    "session_bus",
                    "dbus_send",
                    "sickel",
                    "bootcount",
                    "reboot",
                ),
                True,
            )
            report.write_text(json.dumps(data))
            command.extend(["--launch", "--report", str(report)])
        subprocess.run(command, check=True, stdout=subprocess.DEVNULL)
        assert not (volume / ".adds").exists()
        subprocess.run(
            command + ["--install"],
            input=f"TEST {model} {firmware}\n",
            text=True,
            check=True,
            stdout=subprocess.DEVNULL,
        )
        with tarfile.open(metadata / "Kobo.tgz") as update:
            assert update.getnames() == ["imageformats/libcobalttab.so"]
            assert (
                update.extractfile(update.getmembers()[0]).read()
                == (package / "tab.arm").read_bytes()
            )
        assert not (metadata / "KoboRoot.tgz").exists()
        pilot = volume / ".adds/cobalt-tab"
        assert (pilot / "mode").read_text().strip() == ("trial" if trial else "probe")
        runtime = volume / ".adds/cobalt"
        if trial:
            for binary in ("kobod", "kobo-launcher", "kobo-books"):
                assert (runtime / "bin" / binary).read_bytes() == (
                    package / binary
                ).read_bytes()
        else:
            assert not runtime.exists()
            assert (pilot / "kobo-doctor").read_bytes() == (
                package / "kobo-doctor"
            ).read_bytes()
        print(package.name, model, firmware, "OK")


if __name__ == "__main__":
    for variant in ("diagnostic", "trial"):
        name = "cobalt-tab-5x-6x-" + variant
        with tempfile.TemporaryDirectory() as tmp:
            with zipfile.ZipFile(
                ROOT / "target/cobalt-tab" / (name + ".zip")
            ) as bundle:
                bundle.extractall(tmp)
            expected = {
                "README.md",
                "install.py",
                "targets.inc",
                "tab.arm",
                "LICENSE",
                "THIRD-PARTY.md",
                "licenses/LICENSE-Rust-dependencies.txt",
            }
            if variant == "diagnostic":
                expected.add("kobo-doctor")
            else:
                expected.update(("kobod", "kobo-launcher", "kobo-books"))
            package = Path(tmp) / name
            assert {
                f.relative_to(package).as_posix()
                for f in package.rglob("*")
                if f.is_file()
            } == expected
            cases = [
                (model, int(code), fw)
                for model, code, fw in re.findall(
                    r"^TARGET\((N\d{3}),(\d{3}),([\d.]+),6\)$",
                    (package / "targets.inc").read_text(),
                    re.M,
                )
            ]
            assert len(set(cases)) == 9
            for reader, pid, build in cases:
                install(package, reader, pid, build, variant == "trial")
