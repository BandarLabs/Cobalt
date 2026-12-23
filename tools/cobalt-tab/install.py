"""USB installer for one explicitly selected Cobalt tab pilot. Python 3.9+."""

import argparse
import ctypes
import hashlib
import io
import json
import os
from pathlib import Path
import re
import shutil
import sys
import tarfile
import tempfile

# pack.py binds each standalone installer to one SDK and its exact payloads.
QT = 0
DIGESTS = {}
HERE = Path(__file__).resolve().parent
ENTRY = (
    b"menu_item :main :Cobalt :cmd_spawn :quiet:/mnt/onboard/.adds/cobalt-launch.sh\n"
)
UPDATES = ("Kobo.tgz", "KoboRoot.tgz", "update.tar", "update.tar.tmp", "upgrade")
WARNING = """WARNING — Experimental Cobalt tab. No physical validation for this build.
A plugin runs inside Kobo's reader. A crash or boot loop could require a
factory reset and erase local data. Back up first, charge the reader, and
know how to recover it. Removal on startup cannot cover an early load failure."""


def require(condition, message):
    if not condition:
        raise ValueError(message)


def safe(root, relative):
    path = root
    for name in Path(relative).parts:
        path = path / name
        require(not path.is_symlink(), f"Refusing symlink at {path}")
    return path


def payload(name):
    data = (HERE / name).read_bytes()
    require(
        hashlib.sha256(data).hexdigest() == DIGESTS.get(name), f"Damaged payload {name}"
    )
    return data


def targets():
    for item in re.findall(
        rb"^TARGET\((N\d{3}),(\d{3}),([\d.]+),([56])\)$", payload("targets.inc"), re.M
    ):
        yield tuple(field.decode() for field in item)


def identify(root):
    version = safe(root, ".kobo/version")
    require(
        version.is_file() and version.stat().st_size <= 512, "No usable .kobo/version"
    )
    fields = version.read_bytes().strip().decode("ascii").split(",")
    require(len(fields) == 6 and len(fields[0]) >= 5, "Unexpected Kobo version record")
    model, fw = fields[0][:4], fields[2]
    for device, code, build, qt in targets():
        product = "00000000-0000-0000-0000-000000000" + code
        if (model, fw, QT, fields[-1]) == (device, build, int(qt), product):
            return model, fw
    raise ValueError("Wrong pilot package or untested model, product ID or firmware")


def idle(root):
    for name in UPDATES:
        require(
            not safe(root, ".kobo/" + name).exists(), f"Pending Kobo update ({name})"
        )


PROGRAMS = ("kobod", "kobo-launcher", "kobo-books")
EMPTY_DIRS = ("data", "state", "apps", "store", "secrets", "trust")


def diagnostic(path, model, fw):
    require(path is not None, "Supply the previous diagnostic with --report")
    require(path.is_file() and path.stat().st_size <= 32768, "Bad report size")
    raw = path.read_bytes()
    report = json.loads(raw)
    require(
        isinstance(report, dict)
        and report.get("schema") == "cobalt.hardware-observation"
        and report.get("version") == 1
        and report.get("origin") == "cobalt-device-probe",
        "A hardware diagnostic is required",
    )
    checks = report.get("tab_checks")
    require(isinstance(checks, dict), "Run the current diagnostic package first")
    for key in (
        "event_fifo",
        "session_bus",
        "dbus_send",
        "sickel",
        "bootcount",
        "reboot",
    ):
        require(checks.get(key) is True, f"Missing prerequisite in report: {key}")
    observed = report.get("observed")
    require(
        isinstance(observed, dict)
        and observed.get("touch")
        and observed.get("framebuffer"),
        "Missing touch or display observation",
    )
    identity = observed.get("identity")
    require(
        isinstance(identity, dict)
        and identity.get("serial_prefix") == model
        and identity.get("firmware_version") == fw
        and identity.get("kernel_release") == "4.9.77"
        and (model, str(identity.get("device_code")), fw, str(QT)) in targets()
        and type(identity.get("device_code")) is int,
        "Diagnostic does not match this reader and firmware",
    )
    return raw


def plan(root, alongside, launch):
    model, fw = identify(root)
    idle(root)
    marker = safe(root, ".adds/nm/doc").is_file()
    if QT == 5:
        require(
            not safe(root, ".adds/nm/uninstall").exists(), "NickelMenu removal pending"
        )
        require(not alongside or marker, "--alongside requires NickelMenu on 4.x")
        if (marker and not alongside) or launch:
            for name in (".adds/cobalt-launch.sh", ".adds/cobalt/bin/kobod"):
                require(
                    safe(root, name).is_file(),
                    "Install Cobalt 4.x first with --no-menu --no-ssh",
                )
        if marker and not alongside:
            if (
                safe(root, ".adds/nm/doc").stat().st_mtime
                < safe(root, ".kobo/version").stat().st_mtime
            ):
                print(
                    "NickelMenu marker predates firmware. Verify the menu is still visible."
                )
            for item in (root / ".adds/nm").iterdir():
                if (
                    item.name.startswith(".")
                    or item.name == "doc"
                    or item.is_symlink()
                    or not item.is_file()
                ):
                    continue
                if item.stat().st_size > 1024 * 1024:
                    continue
                for line in item.read_bytes().splitlines():
                    if line.strip().startswith(b"#"):
                        continue
                    if b"cobalt-launch.sh" in line or b":Cobalt" in line:
                        require(
                            b"".join(line.split()) == b"".join(ENTRY.split()),
                            "Review existing Cobalt menu entry",
                        )
                        return model, fw, "already configured"
            require(
                not safe(root, ".adds/nm/cobalt").exists(),
                "Preserving custom NickelMenu config",
            )
            action = "NickelMenu"
        else:
            action = ("launch" if launch else "probe") + (
                "-alongside" if alongside else ""
            )

    elif "kobod" in DIGESTS:
        require(
            launch and not alongside, "Trial package requires --launch and --report"
        )
        for folder in (
            "cobalt",
            "cobalt.prev",
            "cobalt.next",
            "cobalt.owner",
            "cobalt.staging",
            "cobalt-launch.sh",
        ):
            require(
                not safe(root, ".adds/" + folder).exists(),
                "Preserving existing Cobalt data",
            )
        action = "trial"
    else:
        require(not launch and not alongside, "Diagnostic package cannot launch Cobalt")
        action = "probe"
    if action != "NickelMenu":
        require(
            not safe(root, ".adds/cobalt-tab").exists(),
            "Move the previous cobalt-tab folder off the reader first",
        )
    return model, fw, action


def archive(plugin):
    output = io.BytesIO()
    with tarfile.open(fileobj=output, mode="w:gz", format=tarfile.USTAR_FORMAT) as tar:
        entry = tarfile.TarInfo("imageformats/libcobalttab.so")
        entry.size, entry.mode = len(plugin), 0o755
        tar.addfile(entry, io.BytesIO(plugin))
    return output.getvalue()


def publish(src, dest):
    # Atomic no-replace rename, including on FAT where hard links cannot be used.
    if sys.platform == "win32":
        os.rename(src, dest)
        return
    libc = ctypes.CDLL(None, use_errno=True)
    a, b = os.fsencode(src), os.fsencode(dest)
    if sys.platform == "darwin":
        status = libc.renamex_np(a, b, 4)  # RENAME_EXCL
    elif sys.platform.startswith("linux") and hasattr(libc, "renameat2"):
        status = libc.renameat2(-100, a, -100, b, 1)  # RENAME_NOREPLACE
    else:
        raise ValueError("No safe exclusive rename on this system")
    if status:
        code = ctypes.get_errno()
        raise OSError(code, os.strerror(code), dest)


def write(path, data):
    with path.open("xb") as f:
        f.write(data)
        f.flush()
        os.fsync(f.fileno())
    require(path.read_bytes() == data, f"Verification failed for {path.name}")


def install(root, alongside=False, launch=False, apply=False, ask=input, report=None):
    root = root.resolve(strict=True)
    device = plan(root, alongside, launch)
    version = (root / ".kobo/version").read_bytes()
    model, fw, action = device
    trial = action == "trial"
    require(trial or report is None, "--report is only for the trial package")
    prior = diagnostic(report, model, fw) if trial else None
    programs = {name: payload(name) for name in PROGRAMS} if trial else {}
    print(f"{model} on {fw} — {action}")
    if action == "already configured":
        return
    menu = action == "NickelMenu"
    if not menu:
        bundle = archive(payload("tab.arm"))
        doctor = None if trial else payload("kobo-doctor")
        require(
            shutil.disk_usage(root).free
            > sum(map(len, programs.values())) + (128 if trial else 8) * 1024 * 1024,
            "Insufficient free space",
        )
        print(WARNING)
        if trial:
            print(
                "One attended launch. Takes over the display, then reboots. No SSH or updates."
            )
        elif action.startswith("probe"):
            print(
                "One session only. Tap Cobalt to save hardware diagnostics locally. No Cobalt desktop or apps."
            )
        else:
            print(
                "One session only. Tapping Cobalt starts your existing 4.x installation and takes over the screen."
            )
    if not apply:
        print("Preview only. Use --install to request installation.")
        return
    phrase = f"TEST {model} {fw}" if not menu else "ADD MENU"
    require(
        ask(f"Type {phrase} to proceed, or press Return to cancel > ") == phrase,
        "Cancelled",
    )
    require(
        plan(root, alongside, launch) == device
        and (root / ".kobo/version").read_bytes() == version,
        "Reader changed during confirmation",
    )
    if menu:
        dest = root / ".adds/nm/cobalt"
        with tempfile.TemporaryDirectory(dir=dest.parent, prefix=".tab-") as temp:
            source = Path(temp) / "entry"
            write(source, ENTRY)
            publish(source, dest)
        print("Added the Cobalt menu entry. Eject the reader safely.")
        return
    adds = root / ".adds"
    adds.mkdir(exist_ok=True)
    pilot = adds / "cobalt-tab"
    with tempfile.TemporaryDirectory(dir=root / ".kobo", prefix=".tab-") as temp:
        update = Path(temp) / "payload"
        write(update, bundle)
        staged = Path(temp) / "data"
        staged.mkdir()
        write(staged / "mode", action.encode() + b"\n")
        if trial:
            write(staged / "report.json", prior)
            runtime = Path(temp) / "cobalt"
            (runtime / "bin").mkdir(parents=True)
            for name, data in programs.items():
                program = runtime / "bin" / name
                write(program, data)
                if os.name != "nt" and not os.access(program, os.X_OK):
                    program.chmod(0o755)
            for folder in EMPTY_DIRS:
                (runtime / folder).mkdir()
        elif action.startswith("probe"):
            write(staged / "kobo-doctor", doctor)
        require(
            plan(root, alongside, launch) == device
            and (root / ".kobo/version").read_bytes() == version,
            "Reader changed while staging",
        )
        publish(staged, pilot)
        runtime_published = False
        try:
            if trial:
                publish(runtime, adds / "cobalt")
                runtime_published = True
            idle(root)
            require((root / ".kobo/version").read_bytes() == version, "Reader changed")
            publish(update, root / ".kobo/Kobo.tgz")
        except (OSError, ValueError):
            # Leave any unexpected owner files intact, even during rollback.
            if runtime_published:
                installed = adds / "cobalt"
                for name, data in programs.items():
                    path = installed / "bin" / name
                    if not path.is_symlink() and path.read_bytes() == data:
                        path.unlink()
                for name in ("bin", *EMPTY_DIRS):
                    folder = installed / name
                    if (
                        folder.is_dir()
                        and not folder.is_symlink()
                        and not any(folder.iterdir())
                    ):
                        folder.rmdir()
                if not any(installed.iterdir()):
                    installed.rmdir()
            for name in ("mode", "kobo-doctor", "report.json"):
                (pilot / name).unlink(missing_ok=True)
            pilot.rmdir()
            raise
    print("Staged one pilot. Safely eject and let Kobo finish updating before testing.")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("reader", type=Path, help="Mounted Kobo USB volume")
    parser.add_argument(
        "--install", action="store_true", help="Prompt before writing anything"
    )
    parser.add_argument(
        "--alongside", action="store_true", help="4.x only, test next to NickelMenu"
    )
    parser.add_argument(
        "--launch",
        action="store_true",
        help="Request a launch with the 4.x pilot or the separate Qt 6 trial",
    )
    parser.add_argument(
        "--report", type=Path, help="Previous diagnostic report for the trial"
    )
    try:
        args = parser.parse_args()
        install(
            args.reader, args.alongside, args.launch, args.install, report=args.report
        )
    except (ValueError, OSError, EOFError, KeyboardInterrupt) as error:
        sys.exit(f"Stopped. {error}")
