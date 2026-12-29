# Speedometer 3.1 on macOS

Use this to profile the Rust page process of Smalt. It runs the 20 default
[Speedometer 3.1 workloads](https://browserbench.org/Speedometer3.1/about.html)
with the companion GPU process. A separate run checks the actual number of
items and checked boxes after each step in all 12 TodoMVC suites, including
items inside open shadow roots. The small style workload toggles 500 checkboxes
twice each and checks two computed styles after every change.

This is an instrumented offline diagnostic. Public benchmark claims should use
the unmodified site in a packaged browser. The driver uses a fixed 1280 × 900
viewport at scale 2, returns local bytes for known URLs and polls for the
result through the document title. It bypasses native browser networking,
input and window presentation. The stock runner computes the timings and
scores. The optional Chrome control uses the same files, dimensions and
reporting script with Playwright and headless stable Chrome. The shells,
scheduling and graphics paths differ. A completed score alone does not
validate the visual output of every workload.

## Run

Use Node 22 or newer, Python 3 and two release builds of the Mac
`browse-engine` executable. Use the same toolchain, settings and hardware.
Run from the repository root. The first command downloads and verifies the
169 files pinned in `manifest.json`. It reuses verified files for later runs.
A changed response fails verification. Keep the old cache with the results.

```sh
kit=tools/browser-benchmark/speedometer
node "$kit/prepare.mjs"
engine=/Applications/Smalt.app/Contents/MacOS/browse-engine
node "$kit/run.mjs" "$engine" audit
node "$kit/run.mjs" "$engine" timing 3
```

For the paired comparison, set `before` and `after` to the absolute paths of
the two executables. Use a new output directory. Let builds finish first and
keep the power mode and background load stable. Chrome is optional.

```sh
mkdir -p target
"$kit/compare.sh" "$before" "$after" target/speedometer
# To include the Chrome control, use a separate directory.
npm install --prefix target/browser-tools --no-save playwright@1.58.2
CHROME=1 NODE_PATH="$PWD/target/browser-tools/node_modules" \
  "$kit/compare.sh" "$before" "$after" target/speedometer-chrome
python3 "$kit/summary.py" target/speedometer-chrome
```

A and B are the original and changed binaries. Each has four launches of
three iterations in ABBA then BAAB order. C is Chrome, when enabled, before
and after each four-run block. Preserve every JSON line. The score is the
median of four launch means. Workload times are medians of 12 iteration
totals. Lower times and higher scores are better. The macOS page instruction
count includes setup, polling and teardown up to sampling, divided by
iterations. It excludes GPU and driver work. Small changes within run-to-run
variation are inconclusive. Failures in the audit, a missing resource, an
incomplete run or a timeout stop the comparison. The suite does not run on a
Kobo and does not estimate e-ink responsiveness.
