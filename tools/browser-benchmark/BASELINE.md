# Browse baseline · 29 December 2026

Measured on an arm64 Mac running macOS 27.2 with stable Chrome
159.0.8154.113. [Run the suites](README.md) to generate a local dashboard.
The engine under test, input population and host differ between sections.
No single percentage measures browser completeness.

## Rendering

The local visual baseline uses the Browse engine from beta `483604ec2`,
before the rendering fixes in this branch. The inputs come from WPT
`378208ebc46feee452369329e2c06599f1d27ac8`. Each engine paints the same
test and reference offline. A pass satisfies the reference relation.
An identical test image measures something different.

| Set | Browse passes | Stable Chrome passes | Identical test images | Chrome passes and Browse fails |
| --- | ---: | ---: | ---: | ---: |
| First 5,000 unseen documents | 3,133 | 3,977 | 375 | 915 |
| All 13,550 eligible documents | 7,572 | 10,897 | 1,033 | 3,531 |

The first run had 65 Chrome errors after a tab stopped responding and
one timeout. It recorded 3,929 Chrome passes and 372 identical images.
Only the 66 incomplete pairs were repeated. Browse verdicts were unchanged.
One Chrome timeout remained. 34 Browse and 33 Chrome solid pairs were
inconclusive. All remain in the denominator. No completed mismatch was
retried for a better score.

The largest discrepancy groups in the holdout were multicolumn layout
(166), CSS2 (164), grid (132), flexbox (100), text (86) and sizing (68).
CSS2 accounts for 1,086 cases. Its failures include 71 punctuation cases
from one first-letter family. Triage by shared cause as well as raw count.

The extension retained the 5,000-case prefix. A storage interruption
stopped one worker group after 884 results. It resumed on the remaining
inputs. The combined result has exactly one row per selected document.
Browse recorded 5,798 mismatches, 178 inconclusive pairs, one timeout
and one crash. Chrome recorded 2,510 mismatches, 142 inconclusive pairs
and one timeout. CSS Break accounts for 821 Chrome-only passes against
explicit mismatches, followed by CSS2 (499) and gap decorations (313).
Investigate fragmentation alongside grid placement. Both browsers
mismatched their references in 2,258 cases.

### Same paths in public runs

| Run | Passes on the 4,966 common holdout paths |
| --- | ---: |
| Browse on Mac | 3,109 |
| Stable Chrome on Mac | 3,951 |
| Chrome Canary | 4,662 |
| Firefox | 3,912 |
| Safari | 4,171 |
| Ladybird | 4,089 |
| Servo | 3,283 |

Only the first two rows share the local screenshot protocol. The other
five use [archived browser builds](wpt-runs.json) and official WPT
conditions. The 711-pass difference between the Chrome runs is a reason
to investigate fonts, animation, timing and reference rules before
attributing a difference to engine support. The separate [full public
dashboard data](aligned.json) covers 128,736 common URLs across five
browsers. Browse has no score on that full population.

### Rendering fixes

The background color now uses the bottom image layer's clip, counting
empty layers and repeating short clip lists. On
`css/css-backgrounds/background-color-clip.html` the test image changed
from 4,800 differing pixels against stable Chrome to zero, and the
reference matched in both runs. Six control verdicts were unchanged.

The first-letter correction uses Unicode punctuation categories and keeps
grapheme clusters intact. The holdout changed from 36/107 to 107/107 on
the punctuation family. All 339 eligible punctuation cases passed after
the fix in both engines. None of the 339 test images were pixel-identical
between engines. Font rendering differences remain. Across the 339
punctuation cases and one background test, 223 changed from fail to
pass, 117 stayed passing and none regressed. The other 13,210 cases
did not run again for this comparison.

A further fix retained a single transparent gradient stop. In a separate
three-case check, `css/css-color/light-dark-image-none.html` completed
instead of crashing on its reference. Its marker still differed from
Chrome. The two control cases passed. Thirteen focused Rust tests passed
on this revision. The network, site and broad WPT runs predate this
last change.

## JavaScript and Mac

- Test262 at `3bdf15a6e251c469fea90cc613486b84272785a7` passed 49,069
  files in 94,071 modes across language, built-ins and Annex B. One slow
  case was retried. This excludes other Test262 sections and browser APIs.
- In three runs of the same scripted HTML, CSS and SVG page, Browse passed
  22/23 checks each time. The WebAssembly expression errored. Stable Chrome
  and the installed Smalt page process each passed 23/23 in all three runs.
- The instrumented Swift window from Smalt `52dbaa1d7` with the installed
  engine (SHA-256 prefix `d4723f0bd067`) passed load, wheel scroll, click
  through to IANA and Back on case 001. This exercises a separate build
  from beta and does not certify the packaged Mac window.

## Physical reader

A Clara BW on firmware 4.46.23852 ran installed Browse 0.1.29 and
Nickel. Both used the same HTTPS URLs in portrait on Wi-Fi, with their
existing caches and default zoom. Six checkpoints were paired.

| Journey | Browse | Nickel |
| --- | --- | --- |
| 001 · Example Domain | Loaded, reached Learn More, followed it to IANA and returned to page two | Loaded, but the link was absent after scrolling. Follow and Back unmeasured |
| 022 · CNN Lite | Loaded, opened the first story, scrolled and returned to the list | Passed the same four steps on the same story |

Example Domain showed different content in the two browsers. This was
one live trial with operator observations and framebuffer captures.
It cannot establish byte parity, relative speed, optical panel refresh,
battery life or a general winner. Neither browser on this reader contained
the fixes from this branch.

## WPT harness

The local page runner included the background fix and preceded the
first-letter fix. It ran 32 areas with four workers and a 10-second
case limit, using the pinned suite without a dynamic WPT server. It
selected 9,012 URLs in window, secure window and worker variants.
17 lacked a common result. Across all selected URLs Browse recorded
6,358 full passes, 2,252 assertion failures, 208 timeouts, 189 errors,
four stops and one missing harness report. The Mac was under load.

| Browser | Full passes on 8,995 shared URLs |
| --- | ---: |
| Browse | 6,355 |
| Chrome Canary | 8,410 |
| Firefox | 7,715 |
| Safari | 7,669 |
| Ladybird | 7,754 |
| Servo | 6,527 |

The local assertion total was 1,338,086 passes out of 1,364,789.
Encoding alone contributed 1,141,982 assertions. Use full-file results
for prioritization. For 283 selected URLs at least one public assertion
count differed. The local runner cannot establish subtest equivalence.

### Where to start

1. **Grid placement and sizing.** Browse passed 362/760 shared grid
   URLs. Chrome passed 751 and Ladybird 656. Start with absolutely
   positioned children of grid containers, auto-fit tracks and aspect
   ratios. These also recur in the independent rendering sample.
2. **Multicolumn and flex layout.** Reduce the column-height, spanning
   element and fragmentation failures to small reftests. Compare flex
   intrinsic sizes and aspect ratios against Chrome on those same pages.
3. **HTML behavior.** Inspect forms, image and script cases in
   `html/semantics`, where Chrome passed 303 URLs that Browse missed.
   Separate execution and network errors from incorrect assertions.
4. **Fetch and workers.** Use the server results below for triage. Start
   with Cache API availability, service worker interception and abort handling.
   The offline XHR failures substantially overstate the gap.

## Dynamic HTTP comparison

The paired rerun used the same local runner with both CSS fixes, three
workers and a 10-second case limit. The only change between these two
passes was forwarding requests to the pinned WPT HTTP server. Probes
verified POST echo and GET status handling before and after the run.

| Area | Files | Offline passes | Server passes | Gained | Lost |
| --- | ---: | ---: | ---: | ---: | ---: |
| Fetch API | 423 | 202 | 337 | 135 | 0 |
| XMLHttpRequest | 420 | 181 | 404 | 223 | 0 |

On the 829 paths shared with the public runs, Browse passed 727 with the
server, Chrome Canary 768, Firefox 765, Safari 757, Ladybird 764 and Servo
695. Browse passed 336/422 shared Fetch tests and 391/407 shared XHR
tests. Chrome passed 380 and 388, respectively. The runner sends dynamic
requests to one local HTTP port. The results cannot establish HTTPS or
HTTP/2 behavior. Some harness assertion counts changed between runs.

## Public sites

The final run attempted all 100 journeys with the same page binary as
the HTTP comparison. This fresh run supersedes an earlier 93-pair replay
that included two non-HTML responses. The HTML driver now excludes both.
Earlier runs under load had more timeouts. Retain per-run totals and
document hashes when comparing hosts.

| Check | Browse | Stable Chrome |
| --- | ---: | ---: |
| Expected DOM text | 86/91 | 85/91 |
| Scroll and return | 79/79 | 79/79 |
| Text entry | 3/4 | 4/4 |
| Requested expected link | 58/86 | 52/86 |

84 pages had the marker in both engines. Browse found the intended type of
content on 49 of 50 pages where Chrome found it and requested the expected
destination on 51 of 52 links working in Chrome. The missed cases were
080 (Maps content), 073 (Svelte playground link) and 069 (TodoMVC input).
The other 34 Chrome link checks did not produce the expected request.
Treat them as unresolved, including any differences in the click drivers.

Nine journeys had no paired replay. Browse reached its 60-second limit
on two long books (012 and 014) and RFC 9110 (086). Captures timed out on
006 and 019. Case 027 returned 403 and 100 returned the intentional 404.
The PDF (095) and plain text (096) require shell-level tests.
These are step measurements on captured GET responses. They cannot
establish legibility, destination load, Back or full task completion.

## Reliability

The ten-package run before the first-letter change recorded 2,762 passes,
five failures and 23 ignored tests. The large DOM attribute test, deeply
nested styles, bitmap reuse, long row updates and extreme raster tests
all passed unchanged in isolation. Bitmap reuse and row updates also failed
on the first serial retry under high load. No test deadline was relaxed.

All eight required checks passed in the browser with both layout changes.
The endurance test used one runner for 250 navigation cycles with 100
simulated timeouts and suspend/resume sequences. This measures state
recovery. It does not measure memory across a day on the physical reader.

The browser and page suites reran on the background and first-letter
changes with three test threads. All 707 browser and 792 page tests
passed, with 16 ignored. The separate gradient test run is described
above. The Kobo simulator built the browser with the gradient correction
and passed all 22 committed routes. The reader used the installed build.
