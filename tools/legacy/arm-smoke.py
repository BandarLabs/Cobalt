"""Boot Cobalt's ARM doctor and sandbox in a disposable guest."""

import argparse
import json
import re
import subprocess
import tempfile
import threading
from pathlib import Path


def ramdisk(binaries, apps, *, guard=False, pilot=None):
    data = bytearray()

    def entry(name, mode, contents=b"", major=0, minor=0):
        fields = (
            len(data) + 1,
            mode,
            0,
            0,
            1,
            0,
            len(contents),
            0,
            0,
            major,
            minor,
            len(name) + 1,
            0,
        )
        data.extend(b"070701" + "".join(f"{n:08x}" for n in fields).encode())
        data.extend(name.encode() + b"\0")
        data.extend(bytes(-len(data) % 4))
        data.extend(contents)
        data.extend(bytes(-len(data) % 4))

    for name in ["dev", "proc", "jail", "mnt", "mnt/onboard", "mnt/onboard/.kobo"]:
        entry(name, 0o40755)
    entry("dev/console", 0o20600, major=5, minor=1)
    entry("dev/null", 0o20666, major=1, minor=3)
    entry("dev/urandom", 0o20444, major=1, minor=9)
    init = (binaries / "examples/legacy-isolation").read_bytes()
    entry("init", 0o100555, init)
    entry("jail/app", 0o100555, init)
    entry("doctor", 0o100555, (binaries / "kobo-doctor").read_bytes())
    if pilot:
        base = "mnt/onboard/.adds/cobalt-check-1"
        for name in ["tmp", "mnt/onboard/.adds", base]:
            entry(name, 0o40755)
        entry(f"{base}/probe", 0o100555, pilot.read_bytes())
        entry("pilot-doc", 0o100444, (pilot.parent / "verify-menu/doc").read_bytes())
    if apps or guard:
        entry("apps", 0o40755)
        for name, binary in apps.items():
            entry(f"apps/{name}", 0o40755)
            entry(f"apps/{name}/app", 0o100555, binary.read_bytes())
    entry("TRAILER!!!", 0)
    return data


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("kernel", type=Path)
    parser.add_argument(
        "--machine",
        choices=["versatilepb", "vexpress-a9", "virt", "ntx-probe"],
        default="vexpress-a9",
    )
    parser.add_argument(
        "--expect",
        required=True,
        choices=["pass", "legacy-oom", "no-privilege-ceiling"],
    )
    parser.add_argument(
        "--apps",
        action="store_true",
        help="Build and exercise core and catalog apps in offline batches",
    )
    parser.add_argument("--pilot", type=Path, help="Exercise the packaged volunteer probe")
    args = parser.parse_args()
    if args.machine == "ntx-probe" and args.expect != "no-privilege-ceiling":
        parser.error("ntx-probe expects the Mark 6 kernel policy")
    if args.apps and args.expect == "pass":
        parser.error("--apps tests the legacy policy on a pre-3.5 kernel")
    target = "armv7-unknown-linux-musleabihf"
    binaries = Path("target") / target / "debug"
    with tempfile.TemporaryDirectory() as tmp:
        work = Path(tmp)
        if not args.apps:
            boot(args, work, binaries, {})
            return
        # Terminal requires privileged shell access and is outside this test.
        core = ["books", "launcher", "settings", "store"]
        names = core + sorted(
            json.loads(path.read_text())["id"]
            for folder in ("apps", "examples")
            for path in Path(folder).glob("*/cobalt-app.json")
        )
        if (
            names == core
            or len(set(names)) != len(names)
            or any(not re.fullmatch("[a-z0-9-]+", name) for name in names)
        ):
            raise SystemExit("Invalid catalog app list")
        cmd = ["cargo", "build", "--locked", "--target", target]
        for name in names:
            cmd.extend(["-p", "kobo-" + name])
        subprocess.run(cmd, check=True)
        # Bound the uncompressed initramfs on the smallest emulated machine.
        batch = {}
        size = 0
        for name in names:
            path = work / name
            subprocess.run(
                [target + "-strip", "-o", path, binaries / ("kobo-" + name)], check=True
            )
            length = path.stat().st_size
            if batch and size + length > 40 * 1024**2:
                boot(args, work, binaries, batch)
                for copy in batch.values():
                    copy.unlink()
                batch = {}
                size = 0
            batch[name] = path
            size += length
        boot(args, work, binaries, batch)
        print(f"{len(names)} apps sent a screen and exited successfully")


def boot(args, work, binaries, apps):
    archive = work / "test.cpio"
    ntx = args.machine == "ntx-probe"
    archive.write_bytes(ramdisk(binaries, apps, guard=ntx, pilot=args.pilot))
    cmd = [
        "qemu-system-arm",
        "-display",
        "none",
        "-serial",
        "stdio",
        "-monitor",
        "none",
        "-nic",
        "none",
        "-no-reboot",
        "-audio",
        "none",
    ]
    if ntx:
        from kobo_kernel import ntx_boot

        cmd.extend(ntx_boot(work, args.kernel, archive))
    else:
        cmd.extend(
            [
                "-M",
                args.machine,
                "-cpu",
                "cortex-a15" if args.machine == "virt" else "cortex-a9",
                "-m",
                "256M",
                "-kernel",
                str(args.kernel),
                "-initrd",
                str(archive),
                "-append",
                "console=ttyAMA0 rdinit=/init panic=1",
            ]
        )
    with subprocess.Popen(
        cmd, stdout=subprocess.PIPE, stderr=subprocess.STDOUT
    ) as guest:
        timer = threading.Timer(60 + len(apps) * 5, guest.kill)
        timer.start()
        output = bytearray()
        try:
            for line in guest.stdout:
                output.extend(line)
                if b"legacy-test: complete" in line:
                    break
        finally:
            timer.cancel()
            guest.kill()
    transcript = output.decode(errors="replace").replace("\0", "")
    print(transcript, flush=True)
    required = [
        b"legacy-test: eight synthetic identities checked",
        b"legacy-test: complete",
    ]
    if args.pilot:
        required.append(b"legacy-test: pilot checked")
    if ntx and b"legacy-test: kernel " not in output:
        raise SystemExit(
            "NTX kernel did not reach Cobalt init. Isolation was not tested."
        )
    if apps or ntx:
        required.extend(
            [
                b"legacy-test: guarded child passed",
                b"legacy-test: supervisor death killed app",
            ]
        )
    for name in apps:
        if f"legacy-app: passed {name}" not in transcript.splitlines():
            raise SystemExit(f"Missing first screen or clean exit from {name}")
    if args.expect == "pass":
        required.extend(
            [
                b"legacy-test: isolated child",
                b"legacy-test: sandbox passed",
                b"exitkill=true",
                b"set_no_new_privs=true",
            ]
        )
    else:
        required.extend(
            [
                b"PR_GET_NO_NEW_PRIVS failed",
                b"exitkill=false",
                b"set_no_new_privs=false",
            ]
        )
        if args.expect == "legacy-oom":
            required.append(b"oom_score_adj=false oom_adj=true")
        else:
            required.append(b"oom_score_adj=true")
        required.append(b"legacy-test: launch refused Invalid argument (os error 22)")
        if b"legacy-test: isolated child" in output:
            raise SystemExit("Unexpected application launch")
    for marker in required:
        if marker not in output:
            raise SystemExit(f"ARM guest missing {marker!r}")


if __name__ == "__main__":
    main()
