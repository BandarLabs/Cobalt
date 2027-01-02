#!/bin/bash
# Run as the account that owns the existing smalt-nightly.timer.
set -euo pipefail
umask 077
cd "$(dirname "$0")"
root=$HOME/.local/share/smalt-nightly
R=$root/official
units=$HOME/.config/systemd/user
export XDG_RUNTIME_DIR=${XDG_RUNTIME_DIR:-/run/user/$(id -u)}
wpt=$root/inputs/wpt/wpt-378208ebc46feee452369329e2c06599f1d27ac8
test -s "$wpt/MANIFEST.json"
systemctl --user is-enabled smalt-nightly.timer
systemctl --user is-active smalt-nightly.timer
unshare -Urn -- ip link set dev lo up
mkdir -p "$R/runner" "$units/smalt-nightly.service.d"
if systemctl --user show smalt-wpt.service -p ActiveState --value | grep -Eq '^activ';then
    echo 'Wait for the current upstream suite to finish.' >&2
    exit 1
fi
if ! test -d "$R/deps";then
    tmp=$(mktemp -d "$R/deps-XXXXXXXX")
    python3 -m pip install --no-cache-dir --no-compile --target "$tmp" -r "$wpt/tools/wptrunner/requirements.txt"
    mv "$tmp" "$R/deps"
fi
if ! cmp -s codecs.txt "$R/codecs/versions";then
    tmp=$(mktemp -d "$R/codecs-XXXXXXXX")
    python3 -m pip install --no-cache-dir --no-compile --only-binary=:all: --target "$tmp" -r codecs.txt
    cp codecs.txt "$tmp/versions"
    if test -d "$R/codecs";then mv "$R/codecs" "$tmp.previous";fi
    mv "$tmp" "$R/codecs"
fi
install -m600 codecs.txt *.py batch.sh register.sh run.sh "$R/runner/"
install -m600 smalt-wpt.service "$units/"
install -m600 official.conf "$units/smalt-nightly.service.d/"
systemd-analyze --user verify smalt-wpt.service smalt-nightly.service
systemctl --user daemon-reload
systemctl --user show smalt-nightly.service -p OnSuccess --value | grep -w smalt-wpt.service
