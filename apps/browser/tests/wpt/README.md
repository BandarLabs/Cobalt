# Browse visual reftests

Run from the workspace root with Python 3, Pillow, Playwright and Google Chrome installed.

```sh
python3 apps/browser/tests/wpt/render.py /tmp/browse-wpt
```

Use `--channel chromium` to run a Playwright Chromium installation. The first run fetches the files listed in [visual.tsv](visual.tsv) from [Web Platform Tests](https://github.com/web-platform-tests/wpt/tree/7efa3ab5de117cfd01ac23b65a7ab58d43397238/css/CSS2) at the same revision as the form fixtures. Each row gives the test path, reference path and both SHA-256 digests. Subsequent runs verify the cached bytes. The 22 CSS2 cases exercise text transformation, selectors, block formatting and sizing. They need no fonts outside the browser, script, frames, images, response headers or linked style sheets.

Browse uses its native Page painter and bundled face. Chrome runs with JavaScript disabled. The runner supplies the original bytes, uses XHTML for Chrome's `.xht` pages and blocks all other network requests. Browse accepts the same bytes through its HTML parser. Both render the first 800 × 600 pixels at scale 1. This checks the host paint path. It does not exercise Reader reflow, networking, page turns or e-ink presentation.

Open `index.html` to inspect all four screenshots per case. The counts in `results.json` are differing RGB pixels. Each engine is compared to its own rendering of the upstream reference, as in a [WPT reftest](https://web-platform-tests.org/writing-tests/reftests.html). A uniform canvas cannot pass. The cross-engine count compares the two test screenshots directly, including differences in fonts and antialiasing. By default any newly failing pair, blank output or Chrome failure exits with an error. Use `--strict` to also fail on the known difference below.

A pass covers one equivalence at one viewport. It cannot establish browser parity. In particular, `normal-flow/block-formatting-contexts-003.xht` compares nested margins with a collapsed-border table. Review both sides when investigating a mismatch.
