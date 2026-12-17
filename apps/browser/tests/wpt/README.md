# Browse visual reftests

Run from the workspace root with Python 3, Pillow, Playwright and Google Chrome installed.

```sh
python3 apps/browser/tests/wpt/render.py /tmp/browse-wpt
```

Use `--channel chromium` to run a Playwright Chromium installation. The first run fetches the files listed in [visual.tsv](visual.tsv) from [Web Platform Tests](https://github.com/web-platform-tests/wpt/tree/7efa3ab5de117cfd01ac23b65a7ab58d43397238/css/CSS2) at the same revision as the form fixtures. Each row gives the test path, reference path and both SHA-256 digests. Subsequent runs verify the cached bytes. The default 22 CSS2 cases exercise text transformation, selectors, block formatting and sizing. Use `--expanded` to include 313 more tests from [expanded.tsv](expanded.tsv). They need no fonts outside the browser, script, frames, images, response headers or linked style sheets.

Browse uses its native Page painter and bundled face. Chrome runs with JavaScript disabled. The runner supplies the original bytes, uses XHTML for Chrome's `.xht` pages and blocks all other network requests. Browse accepts the same bytes through its HTML parser. Both render the first 800 × 600 pixels at scale 1. This checks the host paint path. It does not exercise Reader reflow, networking, page turns or e-ink presentation.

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
