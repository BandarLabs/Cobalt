#!/bin/sh
# Builds Browse.app for the Mac this runs on and prints where it is.
#
#   desktop/browse-macos/build.sh [OUT_DIR]
set -eu
here=$(cd "$(dirname "$0")" && pwd)
out=${1:-"$here/out"}
app="$out/Browse.app"
(cd "$here/engine" && cargo build --release --locked --offline --target-dir "$here/engine/target")
rm -rf "$app"
mkdir -p "$app/Contents/MacOS"
# The compiler alone will do, and it is there also where only Apple's command
# line tools are installed.
swiftc -O -swift-version 5 -target "$(uname -m)-apple-macosx13.0" \
    -o "$app/Contents/MacOS/Browse" "$here"/Sources/Browse/*.swift
cp "$here/engine/target/release/browse-engine" "$app/Contents/MacOS/"
cp "$here/Info.plist" "$app/Contents/Info.plist"
for one in "$app/Contents/MacOS/browse-engine" "$app"; do
    codesign --force --options runtime --sign - "$one"
done
echo "$app"
