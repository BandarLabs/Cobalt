#!/bin/sh
# Builds Smalt.app for the Mac this runs on, prints where it is, and with
# --open starts it.
#
#   desktop/browse-macos/build.sh [--open] [OUT_DIR]
#
# PROFILE=quick builds the engine in a fraction of the time, to try things out.
set -eu
here=$(cd "$(dirname "$0")" && pwd)
opens=no
if [ "${1:-}" = --open ]; then
    opens=yes
    shift
fi
if ! command -v swiftc >/dev/null; then
    echo "Apple's command line tools are missing: xcode-select --install" >&2
    exit 1
fi
if ! command -v cargo >/dev/null; then
    echo "Rust is missing: https://rustup.rs" >&2
    exit 1
fi
out=${1:-"$here/out"}
app="$out/Smalt.app"
work="$out/work"
profile=${PROFILE:-release}
mkdir -p "$out" "$work"
rm -rf "$app"
mkdir -p "$app/Contents/MacOS" "$app/Contents/Resources"
# The two halves have nothing to do with each other until they are packed.
(cd "$here/engine" && cargo build --profile "$profile" --locked --target-dir "$here/engine/target") &
engine=$!
# What this window shares with others is a part of it.
(cd "$here/.." && cargo build --profile "$profile" --locked -p smalt-c --target-dir "$here/../target")
# The compiler alone will do, and it is there also where only Apple's command
# line tools are installed.
swiftc -O -swift-version 5 -target "$(uname -m)-apple-macosx14.0" \
    -I "$here/Sources/SmaltC" -L "$here/../target/$profile" -Xlinker -dead_strip \
    -o "$app/Contents/MacOS/Smalt" "$here"/Sources/Smalt/*.swift
# Reads PDFs, in a process that can reach nothing else.
swiftc -O -swift-version 5 -target "$(uname -m)-apple-macosx14.0" \
    -o "$app/Contents/MacOS/smalt-paper" "$here"/Sources/Paper/*.swift
if [ ! -f "$work/Smalt.icns" ] || [ "$here/Icon.swift" -nt "$work/Smalt.icns" ]; then
    swiftc -swift-version 5 -o "$work/icon" "$here/Icon.swift"
    rm -rf "$work/Smalt.iconset"
    "$work/icon" "$work/Smalt.iconset"
    iconutil -c icns -o "$work/Smalt.icns" "$work/Smalt.iconset"
fi
wait "$engine"
cp "$work/Smalt.icns" "$app/Contents/Resources/"
cp "$here/engine/target/$profile/browse-engine" "$app/Contents/MacOS/"
cp "$here/../../apps/browser/data/adaway.txt" "$app/Contents/Resources/"
cp "$here/Info.plist" "$app/Contents/Info.plist"
revision=$(git -C "$here" describe --always --dirty 2>/dev/null || echo unknown)
plutil -replace SmaltRevision -string "$revision" "$app/Contents/Info.plist"
for one in "$app/Contents/MacOS/browse-engine" "$app/Contents/MacOS/smalt-paper" "$app"; do
    codesign --force --options runtime --sign - "$one"
done
echo "$app"
if [ "$opens" = yes ]; then
    open "$app"
fi
