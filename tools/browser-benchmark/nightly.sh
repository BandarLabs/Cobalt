#!/usr/bin/env bash
# Dedicated, disposable sparse clone. Keep the runner outside the checkout.
set -euo pipefail
umask 077
cd "$HOME/.local/share/smalt-nightly"
root=$PWD
export PATH="$HOME/.cargo/bin:$HOME/.local/opt/node22/bin:/usr/local/bin:/usr/bin:/bin"
export RUSTUP_TOOLCHAIN=stable RUSTUP_AUTO_INSTALL=0 CARGO_TARGET_DIR="$root/target"
export GIT_TERMINAL_PROMPT=0 PYTHONDONTWRITEBYTECODE=1 TZ=UTC LC_ALL=C.UTF-8
export LIBGL_ALWAYS_SOFTWARE=1 GALLIUM_DRIVER=llvmpipe
temp=$(grep -l '^k10temp$' /sys/class/hwmon/hwmon*/name | head -1)
temp=${temp%/*}/temp1_input
test -r "$temp"
kit=$root/tools/speedometer
engine=$CARGO_TARGET_DIR/x86_64-unknown-linux-gnu/release/browse-engine
worker=$CARGO_TARGET_DIR/quick/page-check
visual=$CARGO_TARGET_DIR/quick/examples/browse_visual
suite=$root/inputs/wpt
rev=378208ebc46feee452369329e2c06599f1d27ac8

# A fresh, loopback-only network namespace for each test type.
if [[ ${1:-} == wpt ]]; then
    ip link set dev lo up
    export PYTHONPATH="$suite/vendor"
    python3 tools/serve.py "$suite/wpt-$rev" >"$out/$2-server.log" 2>&1 &
    server=$!
    trap 'kill "$server" 2>/dev/null || :; wait "$server" || :' EXIT
    probe=(curl --noproxy '*' -fsS --max-time 3 -H 'Host: web-platform.test:8000'
           http://127.0.0.1:8000/resources/testharness.js -o /dev/null)
    for _ in {1..30}; do
        if "${probe[@]}" 2>/dev/null; then break; fi
        kill -0 "$server"
        sleep 1
    done
    "${probe[@]}"
    args=("$suite/wpt-$rev" "$worker" "$out/wpt" --archive "$suite/suite.tar.gz" --temperature "$temp")
    if [[ $pilot == yes ]]; then args+=(--stop-after 128); fi
    python3 -u "tools/wpt_$2.py" "${args[@]}" --jobs "$3"
    kill -0 "$server"
    exit 0
fi

exec 8>nightly.lock
flock -n 8 || exit 75
export pilot=no
if [[ ${1:-} == pilot ]]; then pilot=yes; else test "$#" -eq 0; fi
export out
out=$root/history/$(date -u +%Y%m%dT%H%M%SZ)
mkdir "$out"
mkdir "$out/bench"
printf '%s\n' "$out" >last-attempt
record_exit() {
    local result=$?
    printf '%s %s\n' "$(date -u -Iseconds)" "$result" >"$out/exit"
}
trap record_exit EXIT
exec >>"$out/job.log" 2>&1
date -u
test "$(df --output=avail -k . | tail -1)" -gt 1500000
sha256sum --quiet -c inputs.sha256
git -C checkout diff --quiet HEAD --
test -z "$(git -C checkout status --porcelain --untracked-files=normal)"
# A network failure must never silently benchmark yesterday's checkout.
fetch_branch() {
    local delay
    for delay in 0 30 120 300; do
        sleep "$delay"
        if timeout 180 git -C checkout fetch --depth=1 --no-tags origin refs/heads/beta; then
            return 0
        fi
    done
    return 1
}
fetch_branch
git -C checkout checkout --detach FETCH_HEAD
git -C checkout rev-parse HEAD >"$out/commit"
# Resolve all consumers from the same revision before measuring anything.
python3 -B checkout/tools/browser-benchmark/engine_sync.py >"$out/engine.json"
python3 -m unittest discover -s tools -p test_nightly.py
quick=(--profile quick --config 'profile.quick.inherits="release"' --config 'profile.quick.lto=false'
       --config 'profile.quick.codegen-units=16' --config 'profile.quick.panic="unwind"'
       --config 'profile.quick.package.wasmi.codegen-units=1' --config 'profile.quick.strip="debuginfo"')
(
    cd checkout
    cargo build --locked -j3 --manifest-path tools/page-check/Cargo.toml "${quick[@]}" --features large
    cargo build --locked -j3 --manifest-path tools/page-check/Cargo.toml "${quick[@]}" --features large --example browse_visual
    RUSTFLAGS="-Cprofile-use=$root/inputs/measured.profdata" cargo build --locked -j3 \
        --manifest-path desktop/browse-macos/engine/Cargo.toml --target x86_64-unknown-linux-gnu --release
    if [[ $pilot == no ]]; then
        RUST_TEST_THREADS=2 cargo test --locked -j3 "${quick[@]}" --lib -p kobo-dom -p kobo-page -p kobo-paint \
            --features kobo-page/movement,kobo-page/wasm,kobo-page/locked,kobo-page/helpers,kobo-page/large,kobo-page/gl,kobo-page/offline
    fi
)
export engine worker visual
python3 - <<'PY'
import hashlib, json, os, pathlib, platform, subprocess
p = pathlib.Path(os.environ['out'])
def digest(path):
    return hashlib.sha256(pathlib.Path(path).read_bytes()).hexdigest()
def cmd(*args):
    return subprocess.check_output(args, text=True).strip()
inputs = dict(commit=(p/'commit').read_text().strip(), page_check=digest(os.environ['worker']),
              visual=digest(os.environ['visual']),
              binaries={'A':digest('inputs/control'), 'B':digest(os.environ['engine'])},
              assets=digest('tools/speedometer/manifest.json'),
              conditions=dict(hashes=digest('inputs.sha256'),rust=cmd('rustc','-vV'),
                              python=platform.python_version(),node=cmd('node','-v'),
                              kernel=platform.release(),host=platform.node(),cpu=cmd('uname','-m')))
(p/'inputs.json').write_text(json.dumps(inputs, indent=2)+'\n')
PY
launch() {
    local binary=$root/inputs/control cores=1,2,3
    if [[ $1 == B ]]; then binary=$engine; fi
    if [[ $2 == reader ]]; then cores=2; fi
    while (( $(cat "$temp") > 71000 )); do sleep 5; done
    echo "$(date -u -Iseconds) $1 $2 $(cat "$temp") $(cat /proc/loadavg)"
    timeout 180 taskset -c "$cores" node "$kit/run.mjs" "$binary" "$2" 3 >>"$out/bench/$1.$2.jsonl"
}
for side in A B; do launch "$side" audit; done
sides=(A B B A B A A B)
if [[ $pilot == yes ]]; then sides=(A B); fi
for mode in style invalidation reader timing; do
    for side in "${sides[@]}"; do launch "$side" "$mode"; done
done
if [[ $pilot == no ]]; then
    python3 tools/speedometer/paired.py "$out/bench" >"$out/paired.txt"
fi
extra=()
if [[ $pilot == no && -f history/latest/inputs.json ]] &&
   python3 - "$out/inputs.json" history/latest/inputs.json <<'PYTHON'
import json, sys
a, b = [json.load(open(p))['conditions'] for p in sys.argv[1:]]
sys.exit(a != b)
PYTHON
then
    extra+=(--previous history/latest)
fi
if [[ $pilot == yes ]]; then extra=(--limit 32); fi
python3 tools/nightly_visual.py "$suite/wpt-$rev" "$visual" inputs/eligible.tsv "$out/visual.tsv" "${extra[@]}"
for kind in manifest test262; do
    jobs=5
    if [[ $kind == test262 ]]; then jobs=3; fi
    unshare -Urn -- bash tools/nightly.sh wpt "$kind" "$jobs"
done
if [[ $pilot == yes ]]; then
    echo 'Pilot only. No baseline published.'
    exit 0
fi
python3 tools/nightly.py "$out" --peers inputs/peers
date -u
