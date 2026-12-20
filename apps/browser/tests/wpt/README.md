# Browse visual reftests

Run from the workspace root with Python 3, Pillow, Playwright and Google Chrome installed.

```sh
python3 apps/browser/tests/wpt/render.py /tmp/browse-wpt
```

Use `--channel chromium` to run a Playwright Chromium installation. The first run fetches the files listed in [visual.tsv](visual.tsv) from [Web Platform Tests](https://github.com/web-platform-tests/wpt/tree/7efa3ab5de117cfd01ac23b65a7ab58d43397238/css/CSS2) at the same revision as the form fixtures. Each row gives the test path, reference path and both SHA-256 digests. Subsequent runs verify the cached bytes. The default 22 CSS2 cases exercise text transformation, selectors, block formatting and sizing. Use `--expanded` to include 313 more tests from [expanded.tsv](expanded.tsv). They need no fonts outside the browser, script, frames, images, response headers or linked style sheets.

Browse uses its native Page painter and bundled face. Chrome runs with JavaScript disabled. The runner supplies the original bytes, uses XHTML for Chrome's `.xht` pages and blocks all other network requests. Browse uses the same bytes, including the XML path for recognized XHTML documents. Both render the first 800 × 600 pixels at scale 1. This checks the host paint path. It does not exercise Reader reflow, networking, page turns or e-ink presentation.

Open `index.html` to inspect all four screenshots per case. The counts in `results.json` are differing RGB pixels. Each engine is compared to its own rendering of the upstream reference, as in a [WPT reftest](https://web-platform-tests.org/writing-tests/reftests.html). A uniform canvas cannot pass. The cross-engine count compares the two test screenshots directly, including differences in fonts and antialiasing. The default run requires exact matches in both engines for all 22 pairs.

## Expanded comparison

Run `python3 apps/browser/tests/wpt/render.py /tmp/browse-wpt --expanded`. The 335 pairs span backgrounds, borders, boxes, display, cascade, colors, fonts, lists, flow, selectors, syntax, tables and text. Each extra manifest row ends with expectations for Browse and Chrome. A `match` must stay exact. An `open` result is reported and counted as a mismatch whenever pixels differ or a canvas is blank. Use `--strict` to fail on every mismatch. A renderer refusal is recorded in a .refused file and counted as a mismatch. Missing output and invalid dimensions always fail.

The sample takes static test files from the pinned CSS2 tree, shuffling within each directory with seed 1729 and alternating directories. It excludes dependencies such as Ahem, scripts and linked resources. The selection was fixed before comparing output. Some families, especially first-letter punctuation, appear frequently. Several tests share a reference. A score describes these pairs and this viewport only. It does not establish cross-browser parity.

### December 17 comparison

Browse matched 332 of 335 pairs and Chrome 159 matched 317. All 184 previously
required Browse matches stayed exact. The expanded manifest now requires 148
additional matches. Only one nonuniform test image matched across engines.

Three pairs remain open in both engines. The original references and the
blank-screen safeguard are unchanged. Run
`cargo test --locked -p kobo-browser page_view::tests` for the companion
paint tests with visible controls.

- `first-line-inherit-001` produces two white canvases. The companion test
  checks that a zero-height box inheriting `overflow: scroll` through an
  inline span clips red content and leaves a green marker visible.
- `root-box-003` expects green. Both engines show white because
  [CSS Backgrounds](https://drafts.csswg.org/css-backgrounds-3/#special-backgrounds)
  makes the canvas transparent for a hidden root. The companion tests also
  check that a visible head cannot supply the body's canvas color.
- `inherit-computed-001` expects a black border. Both engines inherit the
  [currentColor keyword](https://drafts.csswg.org/css-color-4/#currentcolor-color)
  and resolve it to red on the child. The companion test checks that
  `larger` and `smaller` scale the parent size and `inherit` preserves
  the resulting size.

## Static HTML, CSS and MathML on wpt.live

Run the complete sample from the repository root.

```sh
python3 apps/browser/tests/wpt/render.py /tmp/browse-wpt-live --additional
```

This includes the 335 CSS2 pairs above and 217 more pairs from
[additional.tsv](additional.tsv). The combined sample has 470 CSS, 59 HTML
and 23 MathML tests. Use a separate output directory for the live sample.
The runner fetches from [wpt.live](https://wpt.live/), verifies the SHA-256
of every test and reference, then supplies the same bytes to each engine.
A changed upstream file stops the run. Check upstream changes before updating
a digest. Delete the output directory or use a fresh directory to refetch.
The sample excludes tests that need scripts, external resources or a test
harness. It cannot measure overall standards support.

The gallery shows the test and its reference in Browse, followed by the
same pair in Chrome. A raw match means zero differing pixels between the
two images **within one engine**. A missing detail can produce a raw match
when the reference relies on the same unsupported feature.

[paint_checks.py](paint_checks.py) checks for specific drawing details on
both sides of selected pairs and runs the same checks on Chrome as a control.
Missing required details fail the run. Additional probes record known shared
omissions in each case's `issues` list. They are excluded from
`browse_after_checks` and fail `--strict` even if both Browse images match.
Unprobed pairs may still have shared rendering defects.

### Browse 0.1.11 snapshot

On December 18, 2026, the desktop Page painter matched 542 of 552
references at 800 × 600 with JavaScript off. Chrome 159.0.8154.108 matched
518. Only 19 test images were identical between engines.

| Cases | Pairs | Browse | Chrome |
| --- | ---: | ---: | ---: |
| CSS | 470 | 462 | 440 |
| HTML | 59 | 57 | 56 |
| MathML | 23 | 23 | 22 |

Browse 0.1.9 matched 483 pairs. The same inputs now have 59 more required
matches. All 89 visible paint checks passed, including checks for a cyan
collapsed table border and a green option group label. Both details were
missing from matching test and reference images during development.

The 10 open pairs include eight pixel differences and two identical white
pairs. The latter cover first-line inheritance and fixed positioning.
The harness treats equal solid images as inconclusive. A white canvas
against a green reference is a mismatch, as in the root box case.
Five of the eight mismatches also differ in Chrome. Other open cases cover
nested columns, wrapping flex baselines, intrinsic sizing, inherited values
and fieldset legends. None of the ten requires JavaScript.

For the two white pairs, the Page tests check clipping with a visible
marker and fixed positioning with a colored wrapping flex box. Widening
the parent must expose a red strip beside the box. These controls are
separate from the WPT counts.

These counts cover only this static sample. Screenshots from live sites
on a reader use its own viewport, grayscale display and Page or Reader
mode. Keep those results separate from the desktop comparisons.
