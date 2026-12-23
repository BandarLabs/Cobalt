#!/bin/sh
# Standalone builds only. Never overwrite a regular release's ARM binaries.
set -eu
cd "$(dirname "$0")/../.."
target=armv7-unknown-linux-musleabihf
export CARGO_TARGET_DIR="$PWD/target/tab-arm"
if command -v "$target-gcc" >/dev/null; then
    export CC_armv7_unknown_linux_musleabihf="$target-gcc"
    export AR_armv7_unknown_linux_musleabihf="$target-ar"
fi
cargo build --locked --release --target "$target" -p kobo-doctor
bin="$CARGO_TARGET_DIR/$target/release"
doctor="$bin/kobo-doctor"
out="$PWD/target/cobalt-tab"
if [ "$#" -eq 0 ]; then set -- 5 6 trial; fi
for variant in "$@"; do
    trial=OFF
    case "$variant" in
        5) qt=5
           digest=f804141228f7224f5395a0c004e0b9ced1796117dfb58892b90083ac035bd19f
           sdk=/tc/qt5 ;;
        6|trial) qt=6
           digest=706e6f27d97d7869151e3ad1a47d44f2660ce95fa404b058f36ea418c3f2dfaf
           sdk=/tc/arm-kobo-linux-gnueabihf ;;
        *) echo 'Expected 5, 6 or trial' >&2; exit 2 ;;
    esac
    stage="$out/qt$variant"
    mkdir -p "$stage"
    cp tools/cobalt-tab/plugin.cpp tools/cobalt-tab/tab.cpp tools/cobalt-tab/tab.h tools/cobalt-tab/CMakeLists.txt \
        tools/cobalt-tab/plugin.json tools/cobalt-tab/targets.inc "$doctor" "$stage/"
    if [ "$variant" = trial ]; then
        trial=ON
        cargo build --locked --release --target "$target" -p kobod --features kobod/qt6-pilot -p kobo-launcher -p kobo-books
        cp "$bin/kobod" "$bin/kobo-launcher" "$bin/kobo-books" "$stage/"
    fi
    docker run --rm --network none --platform linux/arm64 --entrypoint /bin/sh \
        -v "$stage:/work" -w /work -e SDK="$sdk" -e TRIAL="$trial" "ghcr.io/nicoverbruggen/kobuild@sha256:$digest" \
        -ec 'export PATH="$SDK/bin:$PATH"
             cmake -G Ninja -S . -B build -DCMAKE_TOOLCHAIN_FILE="$SDK/toolchain.cmake" -DCMAKE_BUILD_TYPE=Release -DTAB_TRIAL="$TRIAL"
             cmake --build build --parallel 2'
    if [ "$variant" = trial ]; then
        python3 tools/cobalt-tab/pack.py "$qt" "$stage/build/libcobalttab.so" "$doctor" "$out" --trial "$stage"
    else
        python3 tools/cobalt-tab/pack.py "$qt" "$stage/build/libcobalttab.so" "$doctor" "$out"
    fi
done
