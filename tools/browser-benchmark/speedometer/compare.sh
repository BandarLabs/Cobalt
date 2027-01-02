#!/bin/sh
# Supply the two release executables and an unused results path.
set -eu
base=$1
candidate=$2
out=$3
here=$(CDPATH='' cd -- "$(dirname -- "$0")" && pwd)
mkdir "$out"
run() {
    which=$1
    engine=$base
    if [ "$which" = B ]; then engine=$candidate; fi
    echo "$(date +%T) $which $2" >&2
    node "$here/run.mjs" "$engine" "$2" "${3:-3}" >> "$out/$which.$2.jsonl"
}
chrome() {
    if [ "${CHROME:-0}" = 1 ] || [ "${CHROME:-0}" = ignition ]; then
        echo "$(date +%T) Chrome $1" >&2
        node "$here/chrome.cjs" "$1" >> "$out/C.$1.jsonl"
    fi
}
chrome audit
run A audit
run B audit
for which in A B B A B A A B; do run "$which" style; done
for which in C A B B A C C B A A B C; do
    if [ "$which" = C ]; then chrome timing; else run "$which" timing 3; fi
done
python3 "$here/summary.py" "$out"
