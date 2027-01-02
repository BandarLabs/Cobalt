#!/bin/sh
# Builds the engine as it ships and prints the benchmark tables. Results for
# the other engines are read from the saved baseline, so a run after a change
# costs only this engine's own time. Extra options go to `js-check bench`.
set -eu
here=$(cd "$(dirname "$0")" && pwd)
cargo build --release --quiet --manifest-path "$here/Cargo.toml"
base=${JS_BASELINE:-$HOME/Downloads/cobalt-research/js-rivals/baseline.tsv}
if [ -f "$base" ]; then
    set -- --against "$base" "$@"
fi
exec "${CARGO_TARGET_DIR:-$here/target}/release/js-check" bench "$@"
