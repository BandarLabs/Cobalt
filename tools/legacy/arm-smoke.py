"""Boot Cobalt's ARM doctor and sandbox in a disposable guest."""

import argparse
from pathlib import Path
import subprocess
import tempfile


def ramdisk(binaries):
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
    entry("TRAILER!!!", 0)
    return data


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("kernel", type=Path)
    parser.add_argument(
        "--machine",
        choices=["versatilepb", "vexpress-a9", "virt"],
        default="vexpress-a9",
    )
    parser.add_argument(
        "--expect",
        required=True,
        choices=["pass", "legacy-oom", "no-privilege-ceiling"],
    )
    args = parser.parse_args()
    with tempfile.TemporaryDirectory() as tmp:
        archive = Path(tmp) / "test.cpio"
        archive.write_bytes(
            ramdisk(Path("target/armv7-unknown-linux-musleabihf/debug"))
        )
        cmd = [
            "qemu-system-arm",
            "-M",
            args.machine,
            "-cpu",
            "cortex-a15" if args.machine == "virt" else "cortex-a9",
            "-m",
            "256M",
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
            "-kernel",
            str(args.kernel),
            "-initrd",
            str(archive),
            "-append",
            "console=ttyAMA0 rdinit=/init panic=1",
        ]
        with subprocess.Popen(
            cmd, stdout=subprocess.PIPE, stderr=subprocess.STDOUT
        ) as guest:
            try:
                output, _ = guest.communicate(timeout=15)
            except subprocess.TimeoutExpired:
                guest.kill()
                output, _ = guest.communicate()
        print(output.decode(errors="replace").replace("\0", ""))
        required = [
            b"legacy-test: eight synthetic identities checked",
            b"legacy-test: complete",
        ]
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
            required.append(
                b"legacy-test: launch refused Invalid argument (os error 22)"
            )
            if b"legacy-test: isolated child" in output:
                raise SystemExit("Unexpected application launch")
        for marker in required:
            if marker not in output:
                raise SystemExit(f"ARM guest missing {marker!r}")


if __name__ == "__main__":
    main()
