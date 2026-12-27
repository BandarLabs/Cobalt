#!/bin/sh
# Builds Smalt.app for the Mac this runs on and prints where it is.
#
#   desktop/browse-macos/build.sh [OUT_DIR]
set -eu
here=$(cd "$(dirname "$0")" && pwd)
out=${1:-"$here/out"}
app="$out/Smalt.app"
work="$out/work"
mkdir -p "$out" "$work"
rm -rf "$app"
mkdir -p "$app/Contents/MacOS" "$app/Contents/Resources"
# The two halves have nothing to do with each other until they are packed.
(cd "$here/engine" && cargo build --release --locked --offline --target-dir "$here/engine/target") &
engine=$!
# The compiler alone will do, and it is there also where only Apple's command
# line tools are installed.
swiftc -O -swift-version 5 -target "$(uname -m)-apple-macosx14.0" \
    -o "$app/Contents/MacOS/Smalt" "$here"/Sources/Smalt/*.swift
if [ ! -f "$work/Smalt.icns" ] || [ "$here/Icon.swift" -nt "$work/Smalt.icns" ]; then
    swiftc -swift-version 5 -o "$work/icon" "$here/Icon.swift"
    rm -rf "$work/Smalt.iconset"
    "$work/icon" "$work/Smalt.iconset"
    iconutil -c icns -o "$work/Smalt.icns" "$work/Smalt.iconset"
fi
wait "$engine"
cp "$work/Smalt.icns" "$app/Contents/Resources/"
cp "$here/engine/target/release/browse-engine" "$app/Contents/MacOS/"
cp "$here/Info.plist" "$app/Contents/Info.plist"
revision=$(git -C "$here" describe --always --dirty 2>/dev/null || echo unknown)
plutil -replace SmaltRevision -string "$revision" "$app/Contents/Info.plist"
for one in "$app/Contents/MacOS/browse-engine" "$app"; do
    codesign --force --options runtime --sign - "$one"
done
echo "$app"
