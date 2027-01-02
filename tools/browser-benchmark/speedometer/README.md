# Speedometer 3.1 on macOS and Linux

Use this to profile the Rust page process of Smalt. It runs the 20 default
[Speedometer 3.1 workloads](https://browserbench.org/Speedometer3.1/about.html)
with the companion GPU process. A separate, untimed run checks 58 steps in all 20 workloads.

| Workload | Evidence collected after each action |
| --- | --- |
| 12 TodoMVC apps | Item and completion counts, including open shadow roots |
| Next and Nuxt | Route, leading article text and article count |
| CodeMirror and TipTap | Substantial text, preserved length and added highlighting |
| Observable Plot | Expected rectangle and circle counts |
| React Stockcharts | SVG marks after rendering, panning and zooming |
| Chart.js | Scatter frames, mouse position, active flights, tooltip geometry, route text and sampled pixels |
| Perf Dashboard | Nonblank, changing canvas samples during interactions |

Canvas checks sample every seventeenth pixel. A shape or selection can still
look wrong. Use screenshot comparisons to check appearance. Pixel readback
and chart observation happen only in the untimed modes.
Run `node --test tools/speedometer.test.mjs` to test the audit itself.

The small style workload toggles 500 checkboxes
twice each and checks two computed styles after every change.
The separate `invalidation` mode toggles a class twice on each of 256 rows
and checks both affected and unaffected siblings and descendants.
Run `node "$kit/run.mjs" "$engine" invalidation` on either build.
Neither of these diagnostics contributes to the Speedometer score.

This is an instrumented offline diagnostic. Public benchmark claims should use
the unmodified site in a packaged browser. The driver uses a fixed 1280 × 900
viewport at scale 2, returns local bytes for known URLs and polls for the
result through the document title. It bypasses native browser networking,
input and window presentation.

The page driver drains all image bytes and counts incoming bytes, complete
messages and decoded bytes in `pipe`. It only reconstructs control messages.
Compare both engines again after a driver change. The paired report rejects
mixed driver fingerprints, including combinations with older recordings
that assembled every image in a growing buffer.

The stock runner computes the timings and scores. The optional Chrome control uses the same files, dimensions and
reporting script with Playwright and headless stable Chrome. The shells,
scheduling and graphics paths differ. A completed score alone does not
validate the visual output of every workload.

## Run

Use Node 22 or newer, Python 3 and two release builds of the same platform’s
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

### Check the Chart.js tooltip

Run the stock chart workload in isolation to enforce the stricter check.
The Chrome command needs Playwright (see the installation command below)
and installed stable Chrome.

```sh
mkdir -p target
node "$kit/run.mjs" "$engine" tooltip > target/tooltip-engine.json
NODE_PATH="$PWD/target/browser-tools/node_modules" node "$kit/chrome.cjs" tooltip > target/tooltip-chrome.json
```

The probe observes the workload's own mousemove, Chart.js selection and
`fillText` calls. The pinned control in `chart-reference.json` was recorded
with Chrome 159.0.8154.113 on macOS at scale 2. The mouse offset must be
(135, 92) and all 38 selected flight indices must match in order, including
Indianapolis to Kansas City at index 2426. The chart must paint its route
label, then reset on opaque redraw. CSS pixel tolerances are 1 for the
point and caret, 2 for plot bounds and 4 for the tooltip and label.
The model extends below the canvas. The probe checks only the visible
intersection for dark background and light text, including the target row.
These samples cannot prove that every glyph is right. Investigate differences
in installed fonts before attributing a geometry failure to rendering.

Both `tooltip` and `audit` produce a `tooltip.status` of PASS or FAIL in the
JSON. The isolated command exits nonzero on a mismatch. The full audit
reports it separately so a build with the known offset bug can still serve
as a timing baseline. A failing tooltip disqualifies claims of chart parity.
Recheck the control against a fresh Chrome run when changing the pinned
assets, browser, fonts or dimensions. Keep the original observation with
each comparison.

### Compare builds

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

Set `CHROME=ignition` instead of `CHROME=1` for a separate comparison
with V8's JavaScript compilation tiers disabled. The driver passes
`--no-sparkplug --no-maglev --no-turbofan` to V8 and records the flags on
each Chrome launch. Use a new output directory. This control helps locate
costs in the interpreter and browser engine. Use the default Chrome
configuration to measure progress toward the overall score target.

A and B are the original and changed binaries. Each has four launches of
three iterations in ABBA then BAAB order. C is Chrome, when enabled, before
and after each four-run block. Preserve every JSON line. The score is the
median of four launch means. Workload times are medians of 12 iteration
totals. Lower times and higher scores are better. The macOS page instruction
count includes setup, polling and teardown up to sampling, divided by
iterations. It excludes GPU and driver work. The existing status poll also
reports frames, process CPU time, page step, layout and paint CPU time, the
longest step, peak sampled JS heap and page RSS. These counters cover a
whole launch. Steps include work besides JavaScript, and CPU buckets can
overlap. Frames describe page output, not display refresh. Inspect the raw
status for console output and outstanding requests. Small changes within run-to-run
variation are inconclusive. Failures in the 58-step checks, a missing resource, an
incomplete run or a timeout stop the comparison. The suite does not run on a
Kobo and does not estimate e-ink responsiveness.

## Linux

Build [Smalt for Ubuntu](../../../desktop/browse-ubuntu/README.md) or just its Rust engine.
The driver starts the page and GPU binaries directly. Neither GTK nor a display
server is needed. For a separate Chrome for Testing installation, set
`CHROME_BIN` to the trusted Chrome executable before running with `CHROME=1`.
The default is the installed stable Chrome channel. Use only the pinned inputs with this driver. It bypasses the
broker and its OS sandbox. The Linux page reports CPU time and peak RSS.
The macOS instruction counter is omitted on other platforms. Keep results
separate by OS, CPU, browser version, graphics driver and build profile. Check
the tooltip status separately, since font metrics can differ across controls.

## Compare repetitions

After each comparison passes its own audits, run
`python3 "$kit/paired.py" target/run1 target/run2` on one or more saved runs
from the same machine and conditions. This timing-only report checks build
identities, the manifest and launch order. It pairs adjacent launches within
ABBA and BAAB. Each launch contributes one mean score and the median of three
times per workload. Changes are B/A minus one, expressed as a percentage.

Read the median alongside the median absolute deviation (MAD, percentage
points), observed range and count of faster B launches. These describe the
sample and cannot establish significance. With Chrome, workloads are ranked
by median excess milliseconds over the two controls bracketing each block.
Without Chrome they are ranked by candidate time. Use the ranking to choose
what to profile. It cannot predict how much the overall score would change.

When Chrome is included, the paired report compares the candidate's median
launch score to 80% of Chrome's median on Linux. The macOS target is the
higher of 40 and 80% of Chrome's median. Older logs without a recorded
platform retain the original macOS target. The report uses the platform
in the logs even when read elsewhere. Both medians use every launch
across the supplied runs. Read this as a timing target on
one machine. Check the separate audits, including tooltip geometry, before
claiming parity. Keep Mac and Linux comparisons in different reports.
