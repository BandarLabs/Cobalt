# Smalt with upstream wptrunner

The Ubuntu nightly builds beta once, runs the existing timing and reader checks,
then starts a separate systemd user service after a successful run. Both paths
use the same engine revision. Only upstream results enter the WPT report.
The older page-check and static rendering panels remain useful for diagnosis.

The pinned WPT revision is `378208ebc46feee452369329e2c06599f1d27ac8`. Its
product entry point starts the Smalt desktop page process for each navigation.
Upstream owns test discovery, URL variants, readiness scripts, assertions,
reference matching (including fuzzy metadata), scheduling and report formatting.
The adapter uses an 800 × 600 viewport, software painting, and HTTP/1.1 and
TLS against the upstream local servers. Each shard starts in its own
loopback-only network namespace. No changes are needed in WPT or on Kobo.

This measures the page process. Native window behavior, persistent storage,
multi-window interaction, cookies and network transports differ from a
production browser. Testdriver supports simple clicks, text, and common editing
and navigation keys in the top document. A single mouse can move, click and
drag with the primary button. Wheel steps use viewport coordinates. Timed pauses
are supported. Interpolated motion, touch, pen, key sequences, held modifiers
and other browsing contexts remain unsupported. A generated report does not imply
publication on wpt.fyi or parity with other products.

## Install on the existing Ubuntu benchmark host

After configuring the parent nightly, run the following as the same user with
Python 3.10+, pip, user namespaces, iproute2, util-linux and systemd 249+.
The installer puts requirements, including the pinned Brotli and Zstandard decoders, in the benchmark directory. It does not change
the system Python packages. Use a dedicated, trusted test host.

```sh
cd tools/browser-benchmark/official
bash install.sh
PYTHONPATH="$HOME/.local/share/smalt-nightly/official/codecs" python3 -B -m unittest discover
systemctl --user show smalt-nightly.service -p OnSuccess
systemctl --user list-timers smalt-nightly.timer
```

The existing persistent timer runs at 02:30 local time. The companion runs
after the parent exits successfully, with a lock, CPU temperature check,
free-space floor and 15-hour deadline. If the preceding suite is still running when the next timer fires, the parent waits up to seven hours before starting timed work. The parent handles checkout, builds
and checksums. No live chat or SSH session is needed. For a repeat, start
`smalt-wpt.service` manually. Interrupted runs resume at shard boundaries if
the build, inventory and adapter match. A published run is immutable.

```sh
cd ~/.local/share/smalt-nightly/official
python3 -B runner/status.py "$(cat last-attempt)"
tail "$(cat last-attempt)/batch.log"
cat history/latest/report.md
gzip -dc history/latest/wptreport.json.gz > /tmp/wptreport.json
```

Each shard preserves upstream JSON. The combined report streams those results
unchanged with the earliest start and latest finish. The inventory check
rejects missing, duplicate or extra URLs, incompatible metadata, wrong engine
versions and broken positive or negative controls. Only then does latest move.
The two newest successful runs retain full raw data when the next batch starts.
Summaries, per-URL verdicts, changes, feature totals and a bounded sample of
visual comparisons remain available separately.

## Comparing runs

The report compares against the last published run only when the runner
fingerprint (including the worker count), URL inventory and recorded conditions
match. Otherwise it starts a new baseline and samples existing rendering
failures. For example, adding keyboard support can turn a blocked test into a
pass on the same engine binary. To measure an engine change across that
boundary, replay both binaries with the same runner and inputs.

## Denominators

The snapshot has 129,898 automated URLs. The first stage schedules 41,760
testharness, 54,062 Test262, 30,338 screen references and 2,259 crash tests.
The 98.86% ceiling applies to coverage. Skips and NOTRUN do not count as
attempts. A harness file needs at least one subtest, a successful harness and
all subtests passing to receive a full pass. Inspect the original subtests
for detailed comparisons. Manual and manual visual tests are excluded.

The remaining 714 WebDriver, 464 print and 301 accessibility tests need a
driver endpoint, real paginated print output and an exposed platform
accessibility tree, respectively. They remain visible in the denominator.
