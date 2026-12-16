#!/bin/sh
# Refresh the Mac screenshots used by the README, companion guide and site.
# Run on macOS with cwebp installed. The app renders its own sample data.
set -eu
root=$(cd "$(dirname "$0")/.." && pwd)
cd "$root"
command -v cwebp >/dev/null || { echo 'Install cwebp to encode the screenshots.' >&2; exit 1; }
mkdir -p target
tmp=$(mktemp -d "$root/target/mac-shots.XXXXXX")
trap 'rm -rf "$tmp"' EXIT
tools/build-macos-shell.sh "$tmp" >&2
capture() {
    name=$1
    scenario=$2
    appearance=${3:-wide-light}
    "$tmp/Cobalt.app/Contents/MacOS/Cobalt" --render-states "$tmp" \
        --pictures "$root/docs/media/site/apps" --scale 2 --only "$scenario" --kinds "$appearance"
    cwebp -quiet -lossless -m 5 "$tmp/$scenario-$appearance.png" -o "$tmp/mac-$name.webp"
}
capture reader reader-clara-online
capture install path-writing
capture apps store-browse
capture chess store-app-many-pictures
capture send send-ready
capture history send-history
capture music-stand panel-musicstand-made wide-dark
capture sidekick tool-sidekick
capture deck tool-deck wide-dark
capture display settings-reader light
capture browsers settings-browsers-list light
cp "$tmp"/mac-*.webp docs/media/desktop/
