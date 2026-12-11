#!/bin/sh
# Cross-compiles the read-only reader doctor for a host `kobo` to carry.
#
# `kobo doctor --reader`, `shot --reader`, `record` and `touch-probe` upload
# this ARM program to the reader. A released `kobo` has no toolchain or
# checkout to build it with, so the release builds it here, from the same
# commit, and `crates/kobo-cli/build.rs` embeds it when KOBO_BUNDLED_DOCTOR
# names the file this prints.
#
# The doctor's dependency tree is pure Rust, so the only linker it needs is
# the rust-lld every rustup toolchain carries, and it builds the same way on
# every host runner, Windows included.
set -eu

target=armv7-unknown-linux-musleabihf
sysroot=$(rustc --print sysroot)
host=$(rustc -vV | sed -n 's/^host: //p')
linker="$sysroot/lib/rustlib/$host/bin/rust-lld"
[ -f "$linker" ] || linker="$linker.exe"
[ -f "$linker" ] || {
    echo "rust-lld is not in the active toolchain under $sysroot" >&2
    exit 1
}
CARGO_TARGET_ARMV7_UNKNOWN_LINUX_MUSLEABIHF_LINKER=$linker \
    cargo build --locked --release --target "$target" \
    -p kobo-doctor --bin kobo-doctor >&2
binary="target/$target/release/kobo-doctor"
[ -f "$binary" ] || {
    echo "missing $binary after the build" >&2
    exit 1
}
# Git Bash on the Windows runner spells $PWD as /d/a/..., which cargo there
# cannot open; cygpath gives the D:/a/... form it can.
if command -v cygpath >/dev/null 2>&1; then
    cygpath -m "$PWD/$binary"
else
    printf '%s\n' "$PWD/$binary"
fi
