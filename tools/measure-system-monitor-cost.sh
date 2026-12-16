#!/bin/sh
# What a one second refresh costs, measured on a reader.
#
# Run it on the reader itself, over SSH, with Monitor open on the panel and
# left alone. It samples the processor time of the runtime that answers the
# reading and of the application that draws it over a window, and prints
# each one's share of a single core. It changes nothing on the reader.
#
#   sh tools/measure-system-monitor-cost.sh          # 60 seconds
#   sh tools/measure-system-monitor-cost.sh 120      # a longer window
#
# `/proc/<pid>/stat` counts processor time in ticks of USER_HZ, which is 100 a
# second on every reader kernel Cobalt runs on, in fields 14 and 15 (time in
# user and in system code, counted after the bracketed name, which may hold
# spaces and brackets, so the fields are counted from the last bracket).
set -eu

seconds=${1:-60}
hz=100

ticks() {
    # Fields 14 and 15 of /proc/<pid>/stat, counted from the last closing
    # bracket: the name before it may hold spaces and brackets of its own.
    awk '{ i = 0; n = length($0); for (j = 1; j <= n; j++) if (substr($0, j, 1) == ")") i = j
           rest = substr($0, i + 1); sub(/^ +/, "", rest); m = split(rest, f, " ")
           if (m >= 13) print f[12] + f[13]; else print "" }' "$1" 2>/dev/null
}

pid_of() {
    for dir in /proc/[0-9]*; do
        if [ "$(cat "$dir/comm" 2>/dev/null)" = "$1" ]; then
            echo "${dir#/proc/}"
            return
        fi
    done
    echo ""
}

runtime=$(pid_of kobod)
if [ -z "$runtime" ]; then
    echo "kobod is not running; open Cobalt first" >&2
    exit 1
fi
app=$(pid_of kobo-monitor)
if [ -z "$app" ]; then
    echo "Monitor is not running; open it and leave it on the panel" >&2
    exit 1
fi

runtime_before=$(ticks "/proc/$runtime/stat")
app_before=$(ticks "/proc/$app/stat")
start=$(cut -d' ' -f1 /proc/uptime)
sleep "$seconds"
runtime_after=$(ticks "/proc/$runtime/stat")
app_after=$(ticks "/proc/$app/stat")
end=$(cut -d' ' -f1 /proc/uptime)

report() {
    awk -v name="$1" -v a="$2" -v b="$3" -v hz="$hz" -v s="$4" \
        'BEGIN { printf "%-14s %6.2f%% of one core\n", name, (b - a) * 100 / (hz * s) }'
}

wall=$(awk -v a="$start" -v b="$end" 'BEGIN { printf "%.2f", b - a }')
echo "over ${wall}s, Monitor on the panel at a one second refresh:"
report kobod "$runtime_before" "$runtime_after" "$wall"
report kobo-monitor "$app_before" "$app_after" "$wall"
