# Compare Browse with other browsers

See the [measured baseline and known gaps](BASELINE.md).

Run from the repository root with Python 3.10+, the workspace Rust toolchain
and stable Google Chrome. Install the Python dependencies in an isolated
environment. Use a fresh output directory per build. The HTML report opens
locally and needs no server. Read the per-suite status before comparing scores.

```sh
python3 -m venv target/browser-env
. target/browser-env/bin/activate
python -m pip install 'playwright==1.60.0' 'Pillow>=9'
bench=tools/browser-benchmark/bench.py
python "$bench" report
python "$bench" safety fixture sim
python "$bench" visual visual-peers --jobs 3
python "$bench" visual visual-peers --limit 0 --out target/browser-all
python "$bench" wpt
# Server dependencies for the network suite, tested on Python 3.12
python -m pip install h2==4.4.1 pywebsocket3==4.0.2 cryptography==50.0.1
python "$bench" network
python "$bench" compare --out target/browser-report/dynamic
python "$bench" sites
python "$bench" js --test262 /path/to/test262
# On a Mac with Smalt installed
python "$bench" fixture --repeat 3 --smalt --out target/browser-mac
python "$bench" native --mac-source desktop/browse-macos --out target/browser-mac
```

The default output is `target/browser-report/index.html`. `report` rebuilds
the page without running browsers. The five archived public results are
available immediately from [aligned.json](aligned.json). `peers` refreshes
them in the output directory. The dashboard presents the subsets separately.
Do not combine their percentages into a single browser score.

## Compare two builds on identical inputs

With the Python environment and server dependencies above, use two clean
worktrees containing this version of the benchmark tools. Run from the
candidate root. The second argument must be a new directory. The script
builds checked page engines and visual renderers in separate target trees.
It runs platform, network and fixture checks for each, then the 100 paired
journeys, all eligible static reftests, the archived peer comparison and
the candidate safety and simulator checks. It leaves the control checkout
untouched. Set `LIMIT=5000` for the holdout or `LIMIT=20` for a visual
smoke run. The limit affects only the visual population.

```sh
JOBS=3 sh tools/browser-benchmark/pair.sh ../control target/paired
```

Open `target/paired/after/index.html` and inspect `after/changes.tsv`.
The source commit and working tree status for each build sit beside the
results. The per-suite stamp identifies the driver checkout. Verify binary
hashes when supplying prebuilt engines. Test262, Speedometer, native windows
and the physical reader have separate prerequisites and commands.

### Recheck every lost visual pass

Keep the original control executable. Rebuild only the candidate after a fix.
Point `--wpt` at the same pinned checkout used for the paired run. The example
uses the default target directory for a full run.

```sh
cargo build --locked --profile checked --manifest-path tools/page-check/Cargo.toml \
  --target-dir target/paired-browser/after --example browse_visual
python tools/browser-benchmark/recheck.py target/paired/after \
  --wpt target/browse-markup --out target/recheck \
  --renderer target/paired-browser/after/checked/examples/browse_visual \
  --control-renderer target/paired-browser/before/checked/examples/browse_visual
```

Open `target/recheck/index.html` for the control, candidate and Chrome images
of both test and reference. The first 80 cases have previews when all six
frames are available. The TSV keeps every retested case and its original ID.
Changes in control verdict, Chrome verdict or control pixel counts require
review. This is a targeted check and cannot detect new regressions elsewhere.
Run the full comparison for a new score.

To rerun individual steps with existing executables, set `A` and `B` to
the two checked output directories, each containing `page-check` and
`examples/browse_visual`. Both engines must support the same replay
commands. A journey reuses one capture across all repeats and alternates
the order of engines by case. The before and after logs identify the engine,
probe and replay bytes. No checkout of a different revision is needed
between browser runs.

```sh
tools=tools/browser-benchmark
python "$tools/journeys.py" --before "$A/page-check" --after "$B/page-check" \
  --out target/paired-books --ids 012 014 086 --repeat 3 --jobs 1
python "$tools/bench.py" visual visual-peers --limit 0 --out target/paired-books/after \
  --control-renderer "$A/examples/browse_visual" --renderer "$B/examples/browse_visual"
python "$tools/changes.py" target/paired-books/before target/paired-books/after --paired-visual
```

The paired visual run uses one Chrome frame per document for both builds.
The visual table retains both verdicts and both pixel distances. The
`--paired-visual` comparison requires an unambiguous control. Resume only
when the renderer hashes, input manifest, Chrome and driver still match.

### Reuse a frozen Chrome baseline

For repeated local comparisons, capture each distinct document once into
a fresh directory. Keep the same limit for capture and replay.

```sh
python "$tools/bench.py" chrome --limit 0 --out target/chrome-baseline
python "$tools/bench.py" visual visual-peers --limit 0 --out target/next-run \
  --chrome-frames target/chrome-baseline \
  --control-renderer "$A/examples/browse_visual" --renderer "$B/examples/browse_visual"
```

The visual run checks the installed Chrome version and channel, viewport,
ordered corpus and input hashes. It verifies each PNG against the archive
manifest and records that manifest’s digest in `visual-inputs.json`.
A changed or missing frame fails the run. Explicit capture timeouts stay
in the archive as Chrome timeouts with no pixel score. The archive freezes the original
machine’s fonts and rendering environment. Refresh it after changing either,
and omit `--chrome-frames` for an independent live comparison.

### Focused document and resource checks

These drivers use the same pinned WPT revision and local Python handlers.
Use new output directories. The first command runs 26 documents with and
without dynamic handlers, including script order, imports and image decode.
The optional patch profile records separate scaling measurements. The
second command covers 40 control, DOM, storage and request cases. The
default and expanded script or memory budgets are recorded separately.
Use `--standard-only` for an older control or to skip diagnostic budgets.
The 120-second process timeout on this focused run is longer than the
10-second broad WPT timeout. Keep the denominators separate.

```sh
python "$tools/document_wpt.py" --engine "$B/page-check" --wpt target/document-wpt \
  --out target/documents --profile-patches
python "$tools/diagnostics.py" --engine "$B/page-check" --wpt target/diagnostic-wpt \
  --out target/diagnostics
```

### Compare independently saved runs

Use the same machine, Chrome build and suite options on both commits.
Use a new result directory for each commit. Save the old one outside any
build tree you plan to clean. For example, run the first command on the
baseline checkout and the second after switching commits.

```sh
python "$bench" visual network sites --out target/before
python "$bench" visual network sites --out target/after
python tools/browser-benchmark/changes.py target/before target/after
```

The last command writes `target/after/changes.tsv`. It joins by case path
or journey step. Added and missing tests stay separate. Changes to reference
verdicts, visual inputs, Chrome versions, WPT assertion counts or replay
bytes are marked `CHECK_INPUTS` for review. Live sites can change on
every capture. An older site run without resource hashes cannot establish
an improvement. Check failed suite stamps before interpreting a missing
result. A transition from a crash to a mismatch is a changed failure.
Run `wpt` in both directories to include the aligned WPT comparison.

## What the checks measure

- **Static layout and paint**. The first 5,000 are a holdout from the 552
  earlier cases. Selection excludes their document hashes before any
  rendering. Within each area a fixed SHA-256 ordering of paths is interleaved
  round-robin. The [32 priority areas](areas.txt) plus the support and visual
  directories in [wpt.py](wpt.py) give 7,159 new cases at the pinned revision.
  CSS2 contributes 1,086 of the first 5,000. `--limit 0` enumerates markup
  across the entire WPT tree, retains that prefix, and includes previously
  tested cases in the remaining population. At this pin it finds 13,550
  distinct eligible documents. `--limit 20` is a quick check. Repeat an
  interrupted command with `--resume` to keep completed results only when
  the renderer, Chrome version, driver, viewport and input list match.
- The static lane selects self-contained HTML and XHTML up to 2 MiB with
  one local match or mismatch reference. It rejects known dependencies,
  special headers, fuzzy metadata, identical source pairs and multi-reference
  graphs. See the exact filters in [visual.py](visual.py). This is a
  conservative local selection. The official WPT runner uses its own manifest.
  Both engines paint the same verified bytes at 800 × 600 and scale 1 with
  scripts and network disabled. Exact RGB equality decides a match, inequality
  decides a mismatch, and equal uniform frames earn no credit. A mismatch
  relation alone cannot prove the right thing was drawn. System fonts,
  animation timing and antialiasing can affect results. Check the Chrome
  verdict and both reference images before treating a pixel delta as a bug.
  `eligible.tsv` records both hashes. `visual.tsv` gives IDs and pixel
  counts. The first 80 cases keep four screenshots, or six with a control.
- **Scripts and resources**. The local fixture gives Chrome and the shared
  page engine the same HTML, JS, CSS and SVG at 536 × 635 and scale 2.
  It measures known DOM, layout, script, event and hit-test results. On
  macOS `--smalt` also drives the installed Smalt page process using its
  frame protocol. Supply an alternate executable after the flag if needed.
  The Mac run requires Darwin. It does not test the window, network broker
  or whole app. The binary hash identifies the tested installation.
- **Native Mac window**. On macOS 14.4+ with Swift command-line tools,
  point `--mac-source` at the Smalt checkout containing `Checks.swift`
  (`desktop/browse-macos` in this checkout). The runner builds its Swift window with
  `CHECKS`, uses a fresh temporary data directory and starts the installed
  engine as broker. It opens journey 001 over HTTPS, sends wheel events, clicks
  the IANA link and uses Back. It requires a network connection. No screen recording or input to other apps
  is needed. The report identifies both the engine and Swift source hashes.
  This is an instrumented window, separate from the packaged app.
- **Platform APIs**. `wpt` fetches the revision shared by the five
  [wpt.fyi runs](wpt-runs.json), runs page-check for window and worker
  tests in HTTP and HTTPS modes, and joins exact URLs including queries.
  Use `--wpt DIR` for an existing clean checkout. `compare` reuses four
  local TSV files. `--server HOST:PORT` enables an existing local WPT server.
  Without it, dynamic endpoints may fail. This runner selects supported
  variants, excludes tentative tests and has its own timeout model. A file
  passes only with a successful harness and every reported assertion
  passing. Empty harnesses, crashes and timeouts receive no credit.
  Missing results, unmet preconditions and skipped cases stay outside
  the shared denominator. `comparison.tsv` flags unequal assertion
  counts. Query and count agreement still cannot prove subtest equivalence.
  The public Chrome run is Canary on Linux. Local screenshots use the
  installed stable browser unless `--channel` overrides it.
- **Dynamic Fetch and XHR**. `network` checks out the same pinned WPT
  revision, runs both areas offline, starts local WPT HTTP listeners on
  adjacent free loopback ports for the two virtual origins, and runs the
  same URLs again with `--server`. Handler probes check response bodies,
  methods and status codes on both ports before and after testing. The server and shared WPT stash stop on exit.
  No system hosts or certificate changes are needed. The runner handles
  static resources itself and forwards dynamic requests with the virtual
  Host. Secure URLs still travel over local HTTP. This does not establish
  real DNS, TLS, HTTP/2 or full cross-origin browser behavior. Inspect
  `network.tsv` and both sets of failures. A gained pass identifies a
  dependency on the harness. The offline and server scores stay separate.
  Run `compare` in the dynamic output directory to see the five public
  browsers on just those URLs. Run it in `offline` for the control.
- **Real sites**. `sites` visits all 100 URLs in fresh Chrome contexts,
  records bounded successful GET bodies in temporary storage and replays
  those bytes in Chrome and Browse. It measures text markers, page dimensions,
  visible element counts, scrolling and return, selected text entry without
  submission, and whether a click in Chrome and a tap in Browse request
  the same expected link. Chrome intercepts the navigation before loading
  its target. Browse exposes the request through the page driver. A second
  denominator counts only links that worked in the Chrome replay. Response bodies
  are capped at 2 MiB each, up to 80 resources and about 8 MiB per page.
  The page driver parses saved main documents as HTML. Non-HTML responses
  such as the PDF and plain text journeys remain in the report as `NON_HTML`
  for separate shell checks. The replay lacks full response headers, streaming, service workers and
  live server state. Text in the DOM does not establish legibility. A tap
  request does not prove a successful destination page or working Back.
  Each row retains its remaining human task. Inspect both the missing
  results and the denominator for each metric. The 404 is intentional.
  No sign-in or existing browser profile is needed. Treat logs as local data.
- **JavaScript**. Point `--test262` at a Test262 checkout with its harness.
  Preserve its commit and paths when reporting results. The runner
  distinguishes tests from strict, sloppy, raw and module runs.
- **Safety and endurance**. The existing CI test job requires the Browse
  checks for workspace and browser changes. A missing named test fails the
  gate. These cover POST confirmation, cancellation, failed requests, stale
  downloads, separate approvals, HTTPS upgrade, history and 250 navigation
  cycles with 100 interruptions and suspend/resume cycles. They do not
  establish long-term memory stability or complete security.
- **A whole day**. [check-browse-day-sim.py](../../scripts/quality/check-browse-day-sim.py)
  has one Browse in the simulator read saved pages from a private fixture for
  24 hours, on Linux. It fails if Browse ends, if a step fails twice, or if
  memory, threads, open files or saved state still grow after the first fifth.
  A computer has other word sizes and no memory limit, so this finds leaks and
  crashes but does not say what a page takes on a reader. See its `--help`.
- **Kobo simulator**. `sim` runs the committed browser routes with
  `check-apps-sim.py`. A failed, skipped or empty route set cannot pass.
  A simulation is separate from reader evidence.

## Physical reader comparison

Use one paired reader and the same firmware, network, cache policy,
orientation, zoom, test URL and task. Coordinate exclusive use first.
Open the URL in each browser, checking the full scheme and final address.
Drive the steps on the reader. Capture each checkpoint while it is still
visible, replacing the example values with actual observations.

```sh
device=tools/browser-benchmark/device.py
conditions='Clara BW, portrait, Wi-Fi, default zoom, existing cache, trial 1'
python "$device" browse 001 loaded --device "$READER" --build "$BROWSE_VERSION" \
  --conditions "$conditions" --observed pass --out target/physical
# After switching to Nickel and repeating the same step
python "$device" nickel 001 loaded --device "$READER" --build "$FIRMWARE" \
  --conditions "$conditions" --observed pass --out target/physical
python "$bench" report --out target/physical
```

Checkpoints are `loaded`, `scroll`, `follow` and `back`. Record failures
with `--observed fail` or `unreadable`. Leave impossible steps unpaired.
Use a new folder for each trial. The CLI verifies the running environment,
uses the paired device address as a local identifier, checks firmware and
image size, and pairs the same case, step and stated conditions. Verify
the physical device and visible Nickel page yourself. `--elapsed-ms` is
optional operator timing. Never substitute command round-trip time.
Framebuffer snapshots cannot measure optical refresh, ghosting or battery.
Restore the previous app and keep reader screenshots out of git.

### Observe a list of live pages in Browse

Reserve the reader, use a clean test profile and open a page in Browse with
the toolbar visible and the keyboard closed. This opt-in run sends real
keystrokes and navigates to public sites. Set READER to the paired address,
BUILD to the installed build identifier and OWNER to the name you put in
the reservation directory’s `owner` file.

```sh
python tools/browser-benchmark/reader_sweep.py --device "$READER" --build "$BUILD" \
  --lock-dir /tmp/cobalt-clara-bw.device-lock --lock-owner "$OWNER" \
  --out target/reader-trial --ids 1 2 10
```

Omit `--ids` to observe every HTML case. Check the PDF (095) separately.
The runner never installs software, takes a lock or switches apps. It stops
on lost ownership, a changed foreground app or a load timeout. Inspect the
reader before resuming with the same command. Existing observations with
matching metadata and PNG hashes are skipped, including timeouts. Use a new
directory for a retry. Keep captures private. A picture can contain a blank
page or an error. Verify content and interactions separately. Observation
time includes polling and is unsuitable for comparing speed with Nickel.
Restore the original session and release the reservation after testing.

## Existing network probes

Each row of [urls.tsv](urls.tsv) has a stable ID, a public URL, a short text
marker and a task to try on the reader. The first 30 cases focus on native
HTML, the next 30 on layout and scripts, the next 25 on JavaScript, and the
last 15 on limits and recovery. Some JavaScript examples already include
useful server-rendered HTML.

Run from this directory with Python 3.9 or later.

```sh
python3 run.py check
python3 run.py direct > direct.tsv
python3 run.py sidekick --ids 23 61 62 63 64 70 97 98 99
python3 run.py sidekick > sidekick.tsv
```

The direct probe makes ordinary HTTP requests from the computer. It looks for
markers in the first MiB, ignoring script, style, title and template contents.
It cannot tell whether the reader draws that text. A missing marker can also
mean that a site changed, redirected or served a consent page.

The second probe needs a [paired Sidekick](../../crates/kobo-browser/CHROMIUM.md)
running on this computer and an installed Chrome or Chromium. It connects to
loopback over TLS on port 9331 (override with `--port`) and reads the pairing
files from the same configuration directory as Sidekick. Run one probe at a
time. Query strings and HTTP URLs skip the helper. Fragments stay local.
The results contain status, elapsed seconds, bytes inspected and marker
presence. A 503 asks Browse to load the page directly. The reader can also
fall back before a late response arrives. A marker match alone proves neither
visual fidelity nor a working interactive app.

## On the reader

1. Record the build, device, orientation and text size. Compare the page with
   desktop Chrome at the same CSS width. Check the address, contrast, margins,
   missing glyphs, links and page turns. Perform the task in the final column.
2. Repeat unpaired, on LAN, over Tailscale and after stopping Sidekick during
   a request. Verify one history entry, no helper error and a working Back
   button. Check case 061 against 029 to distinguish script output from HTML.
3. Sample browser RSS, peak RSS and system available memory before opening,
   after each page turn and on return to the launcher. Repeat a short sequence
   with images and a long document to distinguish cache growth from leaks.
4. Keep separate results for load, visual quality and interaction. Note the
   final URL, elapsed time to readable content, fallback reason if known,
   memory high-water mark and screenshot. Record simulations separately from
   physical panels. Skip logins, purchases and form submissions.

## Speedometer on macOS

Use the [paired Speedometer driver](speedometer/README.md) for two release
builds of Smalt and an optional stable Chrome control. It checks 58 outcomes
across all 20 workloads separately from timing. Keep these instrumented page results
separate from native window journeys and measurements on the reader.

### Standalone wasm32 memory diagnostic

The optional `kobo-page/wasm-memory` feature installs `WebAssembly.Memory` in the
shared page engine and workers. It provides mutable ArrayBuffers backed by
64 KiB pages, bounds growth by the declared maximum and VM budget, and rejects
transfer through JS, structured cloning and byte streams. This experiment
does not implement module compilation, instantiation, shared memory, memory64
or resizable buffers. Keep it disabled for production, for standard scores
and on hosts that already install WebAssembly through an interpreter.

Run from the repository root with separate output directories to retain both
binaries. Use a new results directory each time.

```sh
cargo test --locked -p kobo-page wasm_memory_is_not_advertised_on_ordinary_pages
cargo test --locked -p kobo-page --features wasm-memory wasm_memory
cargo build --locked --profile checked --manifest-path tools/page-check/Cargo.toml --target-dir target/memory-check/standard
cargo build --locked --profile checked --manifest-path tools/page-check/Cargo.toml --features wasm-memory --target-dir target/memory-check/experiment
python3 tools/browser-benchmark/wasm_memory.py \
  --engine target/memory-check/standard/checked/page-check \
  --memory-engine target/memory-check/experiment/checked/page-check \
  --wpt target/memory-check/wpt --out target/memory-check/results
```

The driver checks each binary's exposed globals, then runs the same byte
stream transfer test and all eleven pinned Memory window files, including
unsupported cases. It saves separate logs, failure lists, TSVs and a
`qualification.json` with the revision, engine hashes and per-file outcomes.
These results stay outside the comparison dashboard.

### Track pixel losses between builds

For two complete paired runs that use the same Chrome frame archive, use
the first candidate as the second control. Then run

```sh
python tools/browser-benchmark/pixel_changes.py target/first/after target/second/after \
  --out target/second/pixels.tsv
```

This verifies that the repeated control reproduces both pixel counts and
its reference verdict. A restored test has at most as many differing test
pixels as the original control. It can still fail its reference or differ
from Chrome. Partial improvements, newly worse cases and missing scores
remain separate. The output includes all cases, including Chrome failures.

A changed control stops the comparison by default. Use `--report-drift`
to keep those rows as `CONTROL_DRIFT`, excluded from gains and losses.
Compare the recorded and replayed control counts in the last three columns.

### Verify the shared engine in Browse and Smalt

Develop all engine changes on branches based on `beta` and send a single
pull request there. Build each consumer from the same checkout. The macOS
and Ubuntu shells use the same Rust worker. Kobo and embedded hosts use
the page crate directly. Keep browser behavior and optimizations in the
shared crates. Put host facilities such as windowing and permissions in
the shells. Use features and runtime budgets for optional resource costs.

```sh
python3 tools/browser-benchmark/engine_sync.py
```

CI and the Ubuntu nightly use this command. It checks locked Cargo
resolution for Kobo, macOS, Ubuntu and a shell-free Rust host. Each must
resolve the DOM, CSS and layout, JavaScript, page and paint crates from
this checkout. The report shows each target’s features. When bumping the
workspace version, refresh the worker lockfile with
`cargo tree --manifest-path desktop/browse-macos/engine/Cargo.toml` and
check that only the expected local versions changed.

For a historical comparison, pass another checkout as the first argument.
The check then compares committed shared files and modes between checkouts.
Use `--source-only` with that argument to skip Cargo.

For historical branches with known differences only, pass both `--base`
and `--desktop-base` to replay the older five-crate change comparison.
That mode cannot detect divergence already present in the base revisions.
Run shell and device tests separately. See the [offscreen example](../../crates/kobo-page/README.md)
for embedding the engine without either shell.

To compare identical website captures, first build the Browse and control
drivers as in the paired run. Fetch the Smalt dependencies in this checkout
with Cargo. Use a separate target so the desktop binary cannot overwrite
the Browse build.

```sh
tools=tools/browser-benchmark
CARGO_TARGET_DIR="$PWD/target/smalt-check" python "$tools/desktop_check.py" . target/smalt-driver
python "$tools/journeys.py" --before target/paired-browser/before/checked/page-check \
    --after target/paired-browser/after/checked/page-check \
    --desktop target/smalt-check/checked/page-check --out target/three-way-journeys
```

The desktop driver copies the tracked page-check harness into a new directory,
links the Smalt checkout’s crates, and requests the features Cargo reports
for Smalt. Keep its generated lockfile and build.json with the results.
The driver runs outside AppKit with extra testing features. The native
fixture and wheel tests exercise Smalt itself. A result from a physical
Kobo always requires a separate capture on the reader.

### Full manifest inventory and Smalt engine coverage

Use a clean, complete checkout of the revision in `wpt-runs.json`. Run
`./wpt manifest --no-download` there with no filters. For a GitHub source
archive, extract it into an empty directory, generate the manifest there,
and pass the original tarball as `--archive FILE` to verify its revision and
regular files. Start `python3 tools/page-check/serve.py "$WPT"` separately
with the WPT server dependencies installed. Then run from the repository root

```sh
python3 tools/browser-benchmark/wpt_manifest.py "$WPT" "$PAGE_CHECK" "$OUT" --jobs 4
python3 tools/browser-benchmark/wpt_test262.py "$WPT" "$PAGE_CHECK" "$OUT" --jobs 3
python3 tools/browser-benchmark/wpt_coverage.py "$OUT" "$CACHE"
```

The inventory includes every test type from WPT's manifest, excluding support
files and spec metadata. The engine worker runs `testharness` and
`test262`. The second command uses the first command’s inventory and
the same revision check. Its temporary
directory holds only WPT-generated top-level wrappers for the current shard.
The nested pages come from wptserve. Three infrastructure cases check for
success, intentional failure and asynchronous completion before the run.

The worker gets exact URLs including queries, workers and tentative cases in a
fixed hash order. Normal and long cases use 10 and 60 seconds, plus a 15-second
worker watchdog. A second run with the same inputs resumes after complete
shards. Use a separate output directory for changed inputs. Keep the server
and checkout unchanged. Results are machine-local and include subtest names.

To check the setup first, pass `--stop-after 256` to each runner. It stops
after the first complete shard reaching the requested count. Rerun without
that flag to continue. Use one writer per test type and output folder.

Run the coverage command during or after testing. It reads only complete
shards. Check `remaining` before quoting results. `coverage.tsv.gz` keeps
all manifest URLs, including UNRUN entries. `coverage.json` reports shared
results and the stricter subset with equal subtest counts. Neither guarantees
matching subtest names. Timed-out and crashed tests count as unsuccessful.
Skips, missing results, preconditions and unreadable records stay visible but
do not contribute to the shared denominator.

Do not present these results as an official browser run. The worker synthesizes
some responses, advances timers and delivers some input directly to DOM nodes.
It lacks wptrunner's WebDriver integration, full network environment and
screenshot comparison. Keep static visual diagnostics in a separate table.

### Reproduce Ladybird totals and match assertion names

After both workers finish, run the following with Python 3.10 or newer.

```sh
python3 tools/browser-benchmark/wpt_scores.py "$OUT" "$CACHE" "$OUT/comparison"
```

This downloads five compressed raw reports (about 90 MiB) from the pinned
wpt.fyi runs. It checks hashes, run metadata, URLs and subtest totals against
the summaries. Use a new comparison directory when changing inputs.
`scores.tsv.gz` lists every automated URL, its selection reason, and each
product's parent status and points. `scores.json` separates these measures.

* `reported` applies the [Ladybird indexer's arithmetic](https://github.com/LadybirdBrowser/wpt-fyi-indexer/blob/5acc202c71d372258655ec58cf72504e2ed8173d/src/Command/SyncTotalsCommand.php#L44-L65)
  independently per product. Each URL contributes at least one possible
  point. Count passing subtests, with at least one point on a parent PASS.
  The totals vary by product. This is unsuitable for a head-to-head ranking.
* `files` counts full passes per reported URL. For a fixed denominator check
  the URL counts against `planned` for every product first. Skips, missing
  records, and unrun types are visible under `status`. Do not treat a missing
  type as a measured failure or remove broken tests from a fixed URL panel.
* `matched_names` counts subtests on URLs where every harness finished OK
  and every product reported the same nonempty set of unique, nonempty
  names. Order can differ. This excludes many unsupported features and
  harness failures. Always include `selection` and the fixed URL panel.
* `missing_from_ladybird_scope` counts Ladybird report URLs absent locally.
  Zero missing URLs alone would not establish runner or environment parity.

To evaluate a browser run independently of the engine diagnostic, add
`--browser-report PATH` with a gzip-compressed Smalt WPT report in the
archive format (results first, then run_info with product and revision).
This replaces all local rows. Never splice results from different runners.
Use the same manifest inventory. Keep the exact binary and run configuration
with the report, and verify host, display, input and server conditions
separately before making comparisons.

### Nightly Ubuntu run

The Ubuntu host runs `smalt-nightly.timer` at 02:30 Asia/Kolkata. It fetches
`beta` into a dedicated checkout and records the resolved engine features in
`engine.json`. A Mac session is unnecessary.
The timer runs in the Ubuntu user's systemd manager. It starts without an
interactive login when lingering is enabled. A missed night runs at the next
activation. Fetch failures get three retries. The job stops instead of
publishing stale results if the branch remains unreachable. Cargo can fetch
new dependencies pinned by the checked-out lockfiles. An interrupted or failed
run leaves the last successful report in place. Check both the latest attempt
and the latest report.

```sh
cd ~/.local/share/smalt-nightly
systemctl --user list-timers smalt-nightly.timer
tail -30 "$(cat last-attempt)/job.log"
cat history/latest/report.md
less history/latest/areas.tsv
gzip -dc history/latest/changes.tsv.gz | less -S
less history/latest/visual-changes.tsv
```

The worker and renderer use local results. The comparison joins five
archived wpt.fyi runs from the same revision in `wpt_core.py`. All inputs
are local during the nightly. The report lists the full automated inventory,
including types the worker cannot run. It leaves incomplete categories
unscored. The matched assertion table requires the same URL and the same
unique assertion names on all six products. A different harness still
affects results. See `scores.tsv.gz` for each inclusion decision and
`gaps.tsv` for areas where Chrome passes files that Smalt partially fails.

* The job builds the large page-check worker, the standalone visual renderer
  and a PGO desktop release with locked dependencies. It runs the DOM, page
  and paint library tests before collecting scores.
* Run the Speedometer action and tooltip audits, then compare both builds in
  four launch pairs, alternating which goes first. Keep each of the 20 suite
  times, CPU times, peak page RSS and the reader, style and invalidation
  checks. The one-core reader proxy checks 10,248 layout values at 758 × 1024.
  It cannot substitute for a Kobo measurement. The report flags a metric
  for review at a median loss of at least 3% with all four pairs worse.
  This is a review threshold, not a significance test. Repeat without other
  work on the host before accepting a speed claim.
* Run 13,550 offline image comparisons separately from the two manifest
  suites. See `visual-changes.tsv` for verdict changes and `pixel-changes.tsv`
  for pixel changes even if both sides still match. Each captured PNG
  contains the test, its reference and a white mask of differing pixels.
  Save at most eight new failures per run, or eight sample failures at the
  first baseline. Identical flat frames remain inconclusive.
  These static tests have scripts disabled. The WPT service runs
  in a network namespace with loopback only. The job records all URLs,
  including failed harnesses. Changes to named assertions remain visible
  even when a file fails on both nights. Inspect lost names separately from
  passing assertions that became failures. Ambiguous names receive no
  assertion comparison.
* Compare with the last completed run only when the input fingerprints,
  host, kernel, compiler, runner and test settings agree. The speed control
  is a fixed binary. The job never substitutes yesterday's timing for a
  same-night control. It keeps seven successful runs of raw WPT shards,
  retaining the smaller reports, change lists and benchmark samples.
  Check `last-attempt` and the service journal for failed jobs, including
  disk or dependency failures. No result is uploaded.

#### Host setup and updates

The installed scripts and calibration files are separate from the code being
measured. Update them deliberately. Use a dedicated Linux user directory
with the following layout, Node 22 in `~/.local/opt/node22/bin`, Rust stable,
a k10temp sensor and CPUs 1–3 available.
User namespacing and a lingering user systemd manager are required on this
host. The timer is persistent, so a missed run may start after boot.

```sh
mkdir -p ~/.local/share/smalt-nightly/{inputs,history,tools/speedometer}
cd ~/.local/share/smalt-nightly
git clone --depth 1 --filter=blob:none --single-branch --branch beta \
    --no-checkout https://github.com/BandarLabs/Cobalt.git checkout
git -C checkout sparse-checkout init --cone
git -C checkout sparse-checkout set --cone crates vendor apps examples tools/icon-import \
    third_party/fsrs desktop/browse-macos/engine tools/page-check tools/browser-benchmark
git -C checkout checkout --detach origin/beta
```

Place the reference executable in `inputs/control` and its training profile
in `inputs/measured.profdata`. Use the verified Speedometer asset directory
as `inputs/assets` and the original static panel selection as
`inputs/eligible.tsv`. Place the upstream archive, full extracted checkout
with regenerated manifest and Python server dependencies in
`inputs/wpt/{suite.tar.gz,wpt-REVISION,vendor}`. Preserve the hash list
alongside each calibration. Replacing a fixture starts a new baseline.

```sh
kit=checkout/tools/browser-benchmark
cp "$kit"/{nightly.sh,nightly.py,nightly_visual.py,nightly_review.py,test_nightly.py,wpt.py,wpt_scores.py,wpt-runs.json,areas.txt,wpt_core.py,wpt_manifest.py,wpt_test262.py,smalt-nightly.service,smalt-nightly.timer} tools/
cp checkout/tools/page-check/serve.py tools/
mkdir -p inputs/peers
PYTHONPATH=tools python3 -B - <<'PYTHON'
from pathlib import Path
import wpt_scores as scores
cache = Path("inputs/peers")
for run in scores.wpt.RUNS:
    scores.wpt.public(run, cache)
    scores.archive(run, cache)
PYTHON
cp "$kit"/speedometer/*.{mjs,json,cjs,html,js,py} tools/speedometer/
ln -s ../../inputs/assets tools/speedometer/assets
(sha256sum inputs/{control,eligible.tsv,measured.profdata,wpt/suite.tar.gz,wpt/wpt-*/MANIFEST.json}
 find tools inputs/peers inputs/wpt/vendor -type f ! -path '*/__pycache__/*' -print0 | LC_ALL=C sort -z | xargs -0 sha256sum) >inputs.sha256
bash tools/nightly.sh pilot
mkdir -p ~/.config/systemd/user
cp tools/smalt-nightly.{service,timer} ~/.config/systemd/user/
systemctl --user daemon-reload
systemctl --user enable --now smalt-nightly.timer
```

The pilot checks the builds, both audits, one launch per build for each
workload, 32 static case pairs and one shard of each WPT type. It skips
Rust unit tests and cannot publish a score. Run the complete service manually
with `systemctl --user start --no-block smalt-nightly.service`.
