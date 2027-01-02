"""Build a Linux engine using a profile from a local library search page."""
import json
import os
from pathlib import Path
from select import select
from shutil import copy2
from socket import socketpair
from subprocess import PIPE, Popen, check_output, run
import sys
from tempfile import TemporaryDirectory
from time import monotonic

from wire import pack, read


def browse(binary, directory):
    """Exercise a fresh page and let it exit normally to flush its counters."""
    html = Path(__file__).with_name("library.html").read_bytes()
    url = "https://example.test/"
    env = {"LLVM_PROFILE_FILE": str(directory / "page-%m.profraw")}
    # The GPU process is stopped once the page exits. Its unfinished
    # counters must never be merged into the page profile.
    gpu_env = dict(os.environ, LLVM_PROFILE_FILE=str(directory.parent / "worker-%m.profraw"))
    client, server = socketpair()
    with client, server, Popen(
        [binary, "page", str(client.fileno())],
        stdin=PIPE, stdout=PIPE, pass_fds=(client.fileno(),), env=env,
    ) as page, Popen([binary, "gpu"], stdin=server, stdout=server, env=gpu_env) as gpu:
        client.close()
        server.close()

        def send(kind, *args):
            page.stdin.write(pack(kind, 0, *args))
            page.stdin.flush()

        try:
            send("I", 758, 1024, 1, url, 200, html, "", "content-type", "text/html; charset=utf-8")
            send("h", 1)
            end = monotonic() + 60
            poll = monotonic()
            while monotonic() < end:
                if monotonic() >= poll:
                    send("q", 1)
                    poll = monotonic() + 0.1
                if not select([page.stdout], [], [], 0.1)[0]:
                    continue
                kind, _, fields = read(page.stdout)
                if kind == "Q":
                    send("l", 0)
                elif kind == "R":
                    if fields[2] != b"https://example.test/favicon.ico":
                        raise ValueError("Unexpected resource in the training page")
                    send("H", fields[0], 204, fields[2], b"")
                elif kind == "S":
                    stats = dict(zip(fields[1::2], fields[2::2]))
                    if stats.get(b"failed") or stats.get(b"cuts"):
                        raise RuntimeError("Training page stopped early")
                    title = stats.get(b"title", b"")
                    if title.startswith(b"RESULT "):
                        result = json.loads(title[7:])
                        if result["errors"] or result["round"] != 26:
                            raise ValueError("Incomplete library search")
                        page.communicate(timeout=15)
                        if page.returncode:
                            raise RuntimeError("Could not save the profile")
                        return
            raise TimeoutError("Library search did not finish")
        finally:
            for child in (page, gpu):
                if child.poll() is None:
                    child.kill()


def build(manifest, target):
    host = next(line.split()[1] for line in check_output(
        ["rustc", "-vV"], text=True
    ).splitlines() if line.startswith("host:"))
    sysroot = Path(check_output(["rustc", "--print", "sysroot"], text=True).strip())
    tool = Path(os.environ.get("LLVM_PROFDATA", sysroot / "lib/rustlib" / host / "bin/llvm-profdata"))
    if not tool.is_file():
        sys.exit("Install the matching Rust tools with rustup component add llvm-tools-preview")

    def compile_engine(target_dir, flag):
        encoded = os.environ.get("CARGO_ENCODED_RUSTFLAGS")
        flags = encoded.split("\x1f") if encoded else os.environ.get("RUSTFLAGS", "").split()
        flags.append(flag)
        run(["cargo", "build", "--locked", "--release", "--manifest-path", manifest,
             "--target", host, "--target-dir", target_dir],
            check=True, env=dict(os.environ, CARGO_ENCODED_RUSTFLAGS="\x1f".join(flags)))

    target.mkdir(parents=True, exist_ok=True)
    with TemporaryDirectory(prefix="profiles-", dir=target) as folder:
        work = Path(folder)
        raw = work / "raw"
        raw.mkdir()
        with TemporaryDirectory(prefix="instrument-", dir=work) as training:
            compile_engine(training, f"-Cprofile-generate={raw}")
            browse(Path(training) / host / "release/browse-engine", raw)
        profile = work / "merged.profdata"
        # The tool distributed with rustc links to its copy of LLVM.
        libraries = [str(sysroot / "lib")]
        if os.environ.get("LD_LIBRARY_PATH"):
            libraries.append(os.environ["LD_LIBRARY_PATH"])
        inputs = sorted(raw.glob("page-*.profraw"))
        if not inputs:
            raise RuntimeError("The training page wrote no profile")
        run([tool, "merge", "-o", profile, *inputs], check=True,
            env=dict(os.environ, LD_LIBRARY_PATH=os.pathsep.join(libraries)))
        # The profile name changes on each build. Keep the executable and
        # discard the build cache tied to this particular profile.
        output = work / "optimized"
        compile_engine(output, f"-Cprofile-use={profile}")
        copy2(output / host / "release/browse-engine", work / "browse-engine")
        (work / "browse-engine").replace(target / "browse-engine")


if __name__ == "__main__":
    build(Path(sys.argv[1]), Path(sys.argv[2]).resolve())
