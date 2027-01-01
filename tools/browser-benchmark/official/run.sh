#!/bin/bash
# Enter a new network namespace before starting any WPT server.
set -euo pipefail
umask 077
: "${W:?WPT checkout}" "${B:?Smalt engine}" "${R:?WPT runtime}"
kit=$(cd "$(dirname "$0")" && pwd)
ip link set dev lo up
export PYTHONPATH="$kit:$R/registration:$R/codecs:$R/deps:$W:$W/tools:$W/tools/wptrunner:$W/../vendor"
export PYTHONDONTWRITEBYTECODE=1 TZ=UTC LC_ALL=C.UTF-8
python3 "$kit/launch.py" --product smalt --headless --enable-webtransport-h3 --enable-websocket-h3 --binary "$B" --tests "$W" --metadata "$W" \
  --manifest "$W/MANIFEST.json" --no-manifest-download --no-manifest-update \
  --ssl-type pregenerated --ca-cert-path "$W/tools/certs/cacert.pem" \
  --host-key-path "$W/tools/certs/web-platform.test.key" --host-cert-path "$W/tools/certs/web-platform.test.pem" \
  --no-restart-on-unexpected --no-pause-after-test --no-fail-on-unexpected \
  --no-restart-on-new-group --log-wptreport report.json --log-mach - --log-mach-level info "$@"
