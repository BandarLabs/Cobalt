# Corpus sources

Real pages, fetched once and shrunk with `minimize.py`. The shrinking keeps
what the browser reads; before these were committed, each shrunk page was
checked to give the same title, warnings, visible text and link list as the
page it came from.

All were fetched on 2026-09-25 (UTC) with plain `curl -L`, HTTP 200, no
cookies.

| File | Fetched from | Licence of the content |
| --- | --- | --- |
| `wikipedia-e-reader.html` | https://en.wikipedia.org/wiki/E-reader | CC BY-SA 4.0, Wikipedia contributors |
| `wikipedia-search.html` | https://en.wikipedia.org/w/index.php?search=e-ink+display&fulltext=1&ns0=1 | CC BY-SA 4.0, Wikipedia contributors |
| `rust-book-installation.html` | https://doc.rust-lang.org/book/ch01-01-installation.html | MIT or Apache 2.0, The Rust Project |
| `rust-std-option.html` | https://doc.rust-lang.org/std/option/index.html | MIT or Apache 2.0, The Rust Project |
| `rust-blog-post.html` | https://blog.rust-lang.org/2025/02/20/Rust-1.85.0/ | MIT or Apache 2.0, The Rust Project |
| `python-tutorial-intro.html` | https://docs.python.org/3/tutorial/introduction.html | PSF License 2, Python Software Foundation |

Two bad pages are made from these, not fetched:

- `cut-short.html`: the Wikipedia article cut off inside a link's start tag,
  a little under 60 KB in, as a dropped connection leaves it.
- `windows-1252.html`: the Python tutorial page re-encoded as Windows-1252,
  its charset declaration changed to match.

Hacker News was fetched too but is not included: its content has no licence
that allows copying it here.

## Documentation pages the colour-panel tests read

Nine frozen documentation pages, fetched on 2026-11-23 (UTC) without cookies or
script execution, and stored exactly as served. They are the input to
`native_docs_colour_chapter_pages_fit_panel` and
`python_numbers_native_section_fits_colour_panel`, which lay a whole chapter out
at a colour panel's size and check that it fits and keeps its authored colours.

They are captured third-party pages used as engine input, not content written
here. Each file's SHA-256 matches the manifest of the tool corpus they came from
(`tools/cobalt-text-preview/corpus/manifest.json` on the branch the app was
ported from), so these are the same bytes and not a re-render. The nine are the
chapters those two tests name, not the whole of that corpus: its other chapters,
its per-page censuses and the harness that produced them stay where they are.

| File | Fetched from | Licence of the content |
| --- | --- | --- |
| `python-introduction.html` | https://docs.python.org/3/tutorial/introduction.html | PSF License 2, Python Software Foundation |
| `python-controlflow.html` | https://docs.python.org/3/tutorial/controlflow.html | PSF License 2, Python Software Foundation |
| `python-datastructures.html` | https://docs.python.org/3/tutorial/datastructures.html | PSF License 2, Python Software Foundation |
| `python-errors.html` | https://docs.python.org/3/tutorial/errors.html | PSF License 2, Python Software Foundation |
| `python-modules.html` | https://docs.python.org/3/tutorial/modules.html | PSF License 2, Python Software Foundation |
| `rust-installation.html` | https://doc.rust-lang.org/book/ch01-01-installation.html | MIT or Apache 2.0, The Rust Project |
| `rust-guessing.html` | https://doc.rust-lang.org/book/ch02-00-guessing-game-tutorial.html | MIT or Apache 2.0, The Rust Project |
| `rust-variables.html` | https://doc.rust-lang.org/book/ch03-01-variables-and-mutability.html | MIT or Apache 2.0, The Rust Project |
| `rust-functions.html` | https://doc.rust-lang.org/book/ch03-03-how-functions-work.html | MIT or Apache 2.0, The Rust Project |

The Python pages carry Sphinx's and Pygments' notices inside them; copies of the
three content licences are in `notices/`.
