#!/bin/sh
# Run from the candidate checkout. Keep the control checkout untouched.
set -eu
if [ "$#" -ne 2 ]; then
    echo "usage: sh tools/browser-benchmark/pair.sh CONTROL_CHECKOUT NEW_OUTPUT" >&2
    exit 2
fi
control=$(cd "$1" && pwd)
cd "$(dirname "$0")/../.."
here=$PWD/tools/browser-benchmark
jobs=${JOBS:-3}
limit=${LIMIT:-0}
python=${PYTHON:-python3}
if [ "$control" = "$PWD" ] || [ ! -f "$control/tools/page-check/Cargo.toml" ]; then
    echo "Supply a separate Cobalt control checkout" >&2
    exit 2
fi
mkdir "$2"
out=$(cd "$2" && pwd)
export CARGO_TARGET_DIR=${CARGO_TARGET_DIR:-"$PWD/target"}
mkdir -p "$CARGO_TARGET_DIR"
export CARGO_TARGET_DIR=$(cd "$CARGO_TARGET_DIR" && pwd)
for side in before after; do
    source=$control
    if [ "$side" = after ]; then source=$PWD; fi
    target=$CARGO_TARGET_DIR/paired-browser/$side
    mkdir "$out/$side"
    git -C "$source" rev-parse HEAD > "$out/$side/source-commit.txt"
    git -C "$source" status --porcelain > "$out/$side/source-status.txt"
    cargo build --locked --profile checked --manifest-path "$source/tools/page-check/Cargo.toml" \
        --target-dir "$target" --bin page-check --example browse_visual -j "$jobs"
    "$python" "$here/bench.py" wpt network fixture --out "$out/$side" \
        --jobs "$jobs" --engine "$target/checked/page-check"
done
a=$CARGO_TARGET_DIR/paired-browser/before/checked
b=$CARGO_TARGET_DIR/paired-browser/after/checked
"$python" "$here/journeys.py" --before "$a/page-check" --after "$b/page-check" \
    --out "$out" --jobs "$jobs"
"$python" "$here/bench.py" visual visual-peers --limit "$limit" --jobs "$jobs" \
    --out "$out/after" --renderer "$b/examples/browse_visual" \
    --control-renderer "$a/examples/browse_visual"
"$python" "$here/changes.py" "$out/before" "$out/after" --paired-visual
"$python" "$here/bench.py" safety sim --out "$out/after"
