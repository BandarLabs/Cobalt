#!/bin/bash
# One completed engine run supplies both the browser and the expected URLs.
set -euo pipefail
umask 077
N=$HOME/.local/share/smalt-nightly
export R=$N/official
export W=$N/inputs/wpt/wpt-378208ebc46feee452369329e2c06599f1d27ac8
export B=$N/target/x86_64-unknown-linux-gnu/release/browse-engine
kit=$(cd "$(dirname "$0")" && pwd)
cd "$R"
exec 8>batch.lock
flock -n 8 || exit 75
source_run=$(readlink -e "$N/history/${SMALT_SOURCE:-latest}")
[[ $source_run == "$N/history/"* && ${source_run##*/} =~ ^[0-9]{8}T[0-9]{6}Z$ ]]
test "$(awk 'NF==2 {print $2}' "$source_run/exit" )" = 0
mkdir -p history
out=$R/history/$(basename "$source_run")
mkdir -p "$out"
for input in "$source_run"/{inputs.json,commit,wpt/inventory.json.gz,wpt/metadata.json};do
    if test -e "$out/${input##*/}"; then cmp "$input" "$out/${input##*/}"
    else cp "$input" "$out/"; fi
done
# Keep this build even if cargo replaces the release path during a slow run.
snapshot=$(mktemp -d "$R/snapshot-XXXXXXXX")
ln "$B" "$snapshot/browse-engine"
export B=$snapshot/browse-engine
cleanup() {
    local code=$?
    rm -f "$snapshot/browse-engine"
    rmdir "$snapshot"
    printf '%s %s\n' "$(date -u -Iseconds)" "$code" >"$out/exit"
}
trap cleanup EXIT
python3 -B - "$out" <<'PY'
import json,sys,hashlib,os
from pathlib import Path
out=Path(sys.argv[1])
inputs=json.loads((out/'inputs.json').read_text())
meta=json.loads((out/'metadata.json').read_text())
def check(path,expected):
    if hashlib.sha256(path.read_bytes()).hexdigest()!=expected:
        raise SystemExit(f'Changed input {path}')
check(Path(os.environ['B']),inputs['binaries']['B'])
check(Path(os.environ['W'])/'MANIFEST.json',meta['manifest'])
if inputs['commit']!=(out/'commit').read_text().strip() or not os.environ['W'].endswith(meta['revision']):
    raise SystemExit('Revision mismatch')
PY
# Never resume a partial report with a different product or process count.
jobs=${SMALT_WPT_JOBS:-6}
fingerprint=$(cd "$kit";sha256sum launch.py smalt.py smalt_page.py visual_evidence.py run.sh;echo "$jobs workers")
if test -e "$out/runner";then test "$(cat "$out/runner")" = "$fingerprint";fi
echo "$fingerprint" >"$out/runner"
printf '%s\n' "$out" >last-attempt
exec >>"$out/batch.log" 2>&1
if [[ $(readlink -f history/latest) == "$out" ]]; then exit 0; fi
bash "$kit/register.sh"
python3 -B "$kit/results.py" expire "$R/history"
if [[ -f history/latest/runner && "$(cat history/latest/runner)" == "$fingerprint" && "$(readlink -e history/latest)" != "$out" ]];then
    export SMALT_PRIOR_PASSES=$R/history/latest/passed-reftests.txt
fi
sensor=$(grep -l '^k10temp$' /sys/class/hwmon/hwmon*/name|head -1)
sensor=${sensor%/*}/temp1_input
test -r "$sensor"
for plan in crashtest:1 reftest:8 test262:5 testharness:12;do
    type=${plan%:*}
    count=${plan#*:}
    for ((i=1;i<=count;i++));do
        d="$out/$type-$i"
        if test -s "$d/report.json.gz";then continue;fi
        while (( $(cat "$sensor") > 74500 ));do sleep 10;done
        test "$(df --output=avail -k "$out"|tail -1)" -gt 1500000
        date -u
        echo "$type $i of $count with $jobs workers"
        mkdir -p "$d"
        (
            cd "$d"
            # Keep only recent console output. The full upstream report is saved.
            timeout -k 20s 2h unshare -Urn -- bash "$kit/run.sh" --processes "$jobs" \
                --browser-version "$(cat ../commit)" --chunk-type id_hash --total-chunks "$count" \
                --this-chunk "$i" --test-types "$type" 2>&1 | python3 -B "$kit/progress.py"
            python3 -B "$kit/results.py" check "$type" "$i" "$count"
            gzip -1c report.json >report.tmp
            mv report.tmp report.json.gz
            rm report.json
        )
    done
done
python3 -B "$kit/results.py" publish "$out"
date -u
