# Third-party licences

Cobalt is licensed under the GNU Affero General Public License, version 3. It
links code and embeds fonts written by other people, all under permissive
licences or compatible copyleft terms. The GPL-covered parts of a combined
work retain their GPL terms under section 13 of both licences.

## Rust dependencies

Every crate in the dependency graph, grouped by the licence selected for the
binary distribution. Regenerate the source inventory with:

```
cargo metadata --format-version 1 --all-features
```

| Selected licence | Crates |
| --- | --- |
| Apache-2.0 | dependencies that offer Apache-2.0 as an alternative, including `image`, `jpeg-decoder`, `http`, `rustls`, `rustix`, `errno`, `linux-raw-sys`, `libc`, `png`, `flate2`, `ttf-parser`, and their transitive dependencies |
| MIT | `byteorder`, `bytes`, `byteorder-lite`, `derive_more`, `dom_query`, `dom_smoothie`, `extended`, `gjson`, `h2`, `html-escape`, `lzma-rs`, `memchr`, `memoffset`, `new_debug_unreachable`, `nix`, `nom`, `phf`, `phf_shared`, `precomputed-hash`, `pulldown-cmark`, `pulldown-cmark-escape`, `qrcodegen`, `rustbus`, `simd-adler32`, `slab`, `tokio`, `tokio-util`, `tracing`, `tracing-core`, `vt100`, `zip` |
| Apache-2.0 and ISC | `ring` |
| ISC | `rustls-webpki`, `untrusted` |
| BSD-3-Clause | `alloc-no-stdlib`, `alloc-stdlib`, `brotli-decompressor`, `curve25519-dalek`, `ed25519-dalek`, `rusty-opus`, `subtle`, `zstd`, `zstd-safe` and the Zstandard library it builds |
| BSD-3-Clause and BSD-2-Clause | `zstd-sys` |
| MPL-2.0 | `symphonia` and its `symphonia-*` crates; `cssparser`, `selectors`, `dtoa-short` |
| CDLA-Permissive-2.0 | `webpki-roots` |
| Apache-2.0 and Unicode-3.0 | `idna_mapping`, whose tables are made from the Unicode data files |
| GPL-3.0-or-later | `shakmaty`, `kobo-stockfish` |
| Zlib | `foldhash` |
| Unicode-3.0 | `icu_collections`, `icu_locale`, `icu_locale_core`, `icu_locale_data`, `icu_provider`, `icu_segmenter`, `icu_segmenter_data`, `litemap`, `potential_utf`, `tinystr`, `writeable`, `yoke`, `zerofrom`, `zerotrie`, `zerovec` |

Proc-macro and build-script crates (`unicode-ident` and its dependents, `cc`,
and similar) run at compile time only; no code from them ships in a binary, so
their terms do not attach to the distribution.

The release archive contains the complete selected terms and package-specific
notices in `licenses/LICENSE-Rust-dependencies.txt`. That includes `ring`'s
Apache-2.0 and ISC terms and the CDLA-Permissive-2.0 agreement for the Mozilla
CA data bundled by `webpki-roots`. The GPL-3.0-or-later terms selected for
`shakmaty` ship separately in `licenses/LICENSE-shakmaty.txt`.

## Stockfish 10

The offline opponent in Lichess links a modified [Stockfish 10](third_party/stockfish/README.md)
under [GPLv3 or later](licenses/LICENSE-Stockfish.txt). See the [authors](third_party/stockfish/AUTHORS)
and individual source headers for attribution. The Store build links to its
exact source revision under **Play the computer → Licences and source**.
Run `kobo-lichess --licenses` for the engine notices and licence texts.
The ARM build statically links the GCC runtime libraries under the
[GCC Runtime Library Exception](https://www.gnu.org/licenses/gcc-exception-3.1.html).

## Audio dependencies

Audiobooks are decoded by `symphonia` 0.6.1 (MPL-2.0) and its format and
codec crates: MP3, AAC-LC in MPEG-4, Ogg Vorbis, FLAC and WAV, all pure Rust.
The MPL is a file-level copyleft: the crates are used unmodified, their source
is public, and nothing here changes the terms a binary built from this tree is
distributed under. Ogg Opus is decoded by `rusty-opus` 1.0.2 (BSD-3-Clause), a
pure Rust port of libopus whose notice carries the Xiph.Org copyright; it is
behind the `opus` feature of `kobo-audio`, on by default, so a build can leave
it out. The `minimp3` C decoder, and the `slice-ring-buffer` advisory it
carried, are gone.

## Network dependencies

The runtime unpacks answers that a server sent with Brotli with
`brotli-decompressor` 6.4.2 (offered under BSD-3-Clause or MIT; BSD-3-Clause is
selected) and the `alloc-no-stdlib` 3.0.0 and `alloc-stdlib` 0.3.0 crates it
takes its memory through (BSD-3-Clause). They are built without their `unsafe`
features. The `brotli` 9.1.5 encoder (BSD-3-Clause and MIT) packs what the tests
unpack and is in no binary.

Requests that share a connection speak HTTP/2 with `h2` 0.4.19 (MIT). It brings
`tokio` 1.55.0, `tokio-util` 0.7.19, `tracing` 0.1.44, `tracing-core` 0.1.36 and
`slab` 0.4.12 (MIT), and `atomic-waker` 1.1.2, `fnv` 1.0.7 and `futures-sink`
0.3.34 (MIT or Apache-2.0; Apache-2.0 is selected). Of `tokio` only the traits
for reading and writing are built. There is no async runtime, and `tracing` is
compiled out of release builds.

Connections that stay open are waited for with `poll`, which the standard library
does not have, through `rustix` 1.1.6 with `linux-raw-sys` 0.12.1 (offered under
Apache-2.0 with the LLVM exception, Apache-2.0 or MIT) and `errno` 0.3.15 (MIT or
Apache-2.0). Apache-2.0 is selected for all three. What is said over such
connections is read and written by Cobalt's own code.

## QR code dependency

The runtime draws the code node with `qrcodegen` 1.8.0 (MIT) by Project
Nayuki. It is pure Rust, forbids unsafe code and has no dependencies of its
own. `kobo-ui` reaches it only from the renderer, so an application that
never draws a screen itself links none of it. Its notice is included in the
Rust dependency notices above.

## Comic archive dependency

The shared CBZ reader uses `zip` 4.6.1 (MIT), with default features disabled,
Stored and DEFLATE compression only, and `flate2`'s pure Rust backend. Its
resolved normal dependency closure is `crc32fast` 1.5.1, `cfg-if` 1.0.4,
`flate2` 1.1.10, `miniz_oxide` 0.9.1, `adler2` 2.0.1,
`simd-adler32` 0.3.10, `indexmap` 2.14.2, `equivalent` 1.0.2,
`hashbrown` 0.17.1 and `memchr` 2.8.3. Each offers MIT or Apache-2.0;
select Apache-2.0 when offered, otherwise MIT. ZIP's notice is included in
the Rust dependency notices above. No upstream archive fixtures are copied.
CBR is deferred; no RAR decoder is linked or invoked.

See [the shared comic decision](docs/quality/comic-reader-decision.md) for
resource limits, remaining release checks and the dependency assessment.

## Web article dependencies

`kobo clip` on the owner's computer, and Browse's Export to Reader on the
reader, find the article in a web page with `dom_smoothie` 0.20.0 (MIT), a
reader-mode extractor, and the HTML parser and selector engine it is built on:
`dom_query` 0.30.0 (MIT), `html5ever` and its `markup5ever`, `tendril`,
`string_cache` and `web_atoms` crates (MIT or Apache-2.0), and `selectors`,
`cssparser` and `dtoa-short` (MPL-2.0). The MPL-2.0 crates are used unmodified
and their source is public, as with `symphonia` above. `dom_smoothie` is built
from a copy in `vendor/dom_smoothie` with one fix that keeps a page from
stopping Browse; `vendor/dom_smoothie/COBALT-CHANGES.md` lists it and the
copy keeps its MIT notice. Only the `kobo-article` crate depends on these
crates, and `kobo-cli` and the Browse app depend on that, so the Browse
package on a reader links them; `cargo tree -i dom_smoothie --workspace`
shows both paths. Their notices are in `licenses/LICENSE-Rust-dependencies.txt`.

## JPEG decoder

`jpeg-decoder` 0.3.2 (MIT or Apache-2.0) is built from a copy in
`vendor/jpeg-decoder` that decodes on one thread, because an application on a
reader may not start another. `vendor/jpeg-decoder/COBALT-CHANGES.md` lists the
change, and the copy keeps both licences.

`zune-jpeg` 0.4.21 (MIT, Apache-2.0 or Zlib), which the `image` crate decodes
JPEG pictures with, is built from a copy in `vendor/zune-jpeg` that ends with a
damaged picture that it went on with forever. `vendor/zune-jpeg/COBALT-CHANGES.md`
lists the change, and the copy keeps the licences.

## AVIF decoder

`heifer-av1-dec` 1.10.0 (MIT or Apache-2.0) is built from a copy in
`vendor/heifer-av1-dec` that builds with this project's compiler and can leave
out what a small grey picture does not show.
`vendor/heifer-av1-dec/COBALT-CHANGES.md` lists the changes, and the copy keeps
both licences. Its one dependency is `bytemuck` (Zlib, Apache-2.0 or MIT),
which the drawing library uses too.

## Allocator

`dlmalloc` 0.2.14 (MIT or Apache-2.0) hands out memory in Browse on a reader.
It is built from a copy in `vendor/dlmalloc` that leaves large pieces to the
system. `vendor/dlmalloc/COBALT-CHANGES.md` lists the change, and the copy
keeps both licences.

## Bundled content

| Application | Content | Terms |
| --- | --- | --- |
| `grimoire` | Excerpts from the System Reference Document 5.1 and 5.2 by Wizards of the Coast LLC | Creative Commons Attribution 4.0 International; attribution is also included in the app |
| `pubquiz` | Question packs the owner downloads from Open Trivia DB (the bundled questions are original) | Creative Commons Attribution-ShareAlike 4.0; the app carries `QUESTION-DATA-LICENSE.md` and stores it beside each cached pack |
| `verses` | Short poems by Emily Dickinson, William Blake and Percy Bysshe Shelley | Public domain; source and publication year are retained with each poem |
| `honeycomb` | Word lists made from ENABLE, 12dicts 6.0.2 by Alan Beale, and Google Books Ngram counts ranked by gwordlist; a published list of offensive words is used to leave words out | ENABLE is public domain, and so is 12dicts but for its 2+2+3 lists, which carry the AGID, WordNet and UK Advanced Cryptics Dictionary notices in `apps/honeycomb/licenses/AGID.txt`; the Ngram counts are Creative Commons Attribution 3.0; the list of words left out is Creative Commons Attribution 4.0 |
| `bookclock`, `characters`, `chessbooks`, `crossstitch`, `cryptograms`, `euclid`, `instalments`, `parallel`, `plays`, `recipebox`, `shortstories` | Texts and pictures from Project Gutenberg. Each app's `README.md` lists its ebook numbers, authors and translators, and what was changed | Public domain in the United States |
| `dailyoffice` | The Book of Common Prayer (1979) and the World English Bible Updated from eBible.org | Public domain, as stated by their publishers; "World English Bible" is a trademark of eBible.org |
| `go` | Old problems, 19 game records and 6 from a book of 1908, listed in its `THIRD-PARTY.md` | MIT for the 19 game records; the books are public domain. The person who copied out the 867 old problems gives them away and names no licence |
| `instalments` | Magazine names and years of first printing from At the Circulating Library: A Database of Victorian Fiction, 1837 to 1901, by Troy J. Bassett, shortened | Creative Commons Attribution 4.0 |
| `japanesereader` | Entries from JMdict and KANJIDIC by the Electronic Dictionary Research and Development Group, shortened and put in another order | Creative Commons Attribution-ShareAlike 4.0, which the adapted files keep |
| `japanesereader` | Stroke shapes and parts from KanjiVG, copyright 2009 to 2013 Ulrich Apel, with the curves rewritten | Creative Commons Attribution-ShareAlike 3.0, which the adapted files keep |
| `japanesereader` | Ten stories from Aozora Bunko, listed in its `README.md` | Public domain |
| `knownwords` | Stories from the French, Spanish, German, Italian and Portuguese Wikisource, with the revisions in its `README.md` | Public domain |
| `openpapers` | Two whole papers and ten search results, credited in its `README.md` | Creative Commons Attribution 4.0 or CC0, as marked on each |
| `pictureschedule` | Mulberry Symbols, listed in its `THIRD-PARTY.md` | Creative Commons Attribution-ShareAlike 4.0 |
| `reference` | 51 articles about knots from the English Wikipedia, shortened | Creative Commons Attribution-ShareAlike 4.0; every article ends with a link to its original |
| `solitaire`, `mahjong` (`kobo-pieces`) | Court cards by Dmitry Fomin from Wikimedia Commons, and tile faces from riichi-mahjong-tiles by FluffyStuff, both redrawn in greys | CC0 1.0 |
| `cratepusher` | Levels from Microban I to IV by David W. Skinner | May be freely distributed provided they remain properly credited; the app names him |
| `starchart` | Stars, deep sky objects, constellation figures and places, listed in its `THIRD-PARTY.md` | Creative Commons Attribution-ShareAlike 4.0, BSD 3-Clause and public domain, as listed there |
| `calendar`, `dayboard` (`kobo-ics`) | Time zone rules from the tz database, release 2026f, shortened (`crates/kobo-ics/src/zones.txt`) | Public domain |
| Runtime (`kobo-ui`) | Desk wallpaper photographs and artwork, [credits and feed terms](licenses/WALLPAPERS.md#desk-editions) | The Met Open Access (CC0), US National Archives, NASA and mission partner media terms |
| Launcher and App Store (`kobo-bundles`) | Nine wood engravings drawn by John Tenniel and cut by the Dalziel brothers for *Alice's Adventures in Wonderland* (1865) and *Through the Looking-Glass* (1871) (`crates/kobo-bundles/art`), from scans on Wikimedia Commons, reduced to ink on paper. The flat colours under the ink on colour readers were added for Cobalt | Public domain; the scans are listed in `crates/kobo-bundles/art/source/SOURCES.md` |
| Runtime (`kobo-ui`) | The Moon's near side, 128 pixels square (`crates/kobo-ui/src/wallpaper/near-side.grey`), drawn on the Moons sleep wallpapers. Projected as seen from Earth from the 1024 by 512 colour map in NASA's CGI Moon Kit (Scientific Visualization Studio, from Lunar Reconnaissance Orbiter Camera data), reduced to grey and its contrast stretched | Public domain, as a work of NASA |

## Test fixtures

These files are copied for tests only; they are not bundled into an
application or distributed to readers.

| Application | Fixture | Terms | Notice |
| --- | --- | --- | --- |
| `kobo-article` | "Common kingfisher" from English Wikipedia, revision 1379243991, saved as HTML (`crates/kobo-article/fixtures/wikipedia-common-kingfisher.html`) | Creative Commons Attribution-ShareAlike 4.0; authors are the page's contributors | Source, revision and attribution in `crates/kobo-article/fixtures/SOURCES.md` |
| `kobo-article` | A NASA Science story and a NIST news release, saved as HTML | Public domain in the United States, as works of the US government | `crates/kobo-article/fixtures/SOURCES.md` |
| `kobo-article` | "The Yellow Wallpaper", Project Gutenberg eBook 1952, saved as HTML | Public domain in the United States; the file keeps its Project Gutenberg licence | `crates/kobo-article/fixtures/SOURCES.md` |
| `parser` | Compiled Lamplight story (`apps/parser/fixtures/lamplight.z3`), Z-machine version 3 release 1 serial 260919, from the original source in `apps/parser/fixtures/lamplight.inf` built with Inform 6 and the PunyInform library | MIT | `licenses/LICENSE-PunyInform.txt`; provenance in `licenses/SOURCE-Parser-Lamplight.md` |

## Icons

The icon geometry every application draws comes from a published set rather
than being drawn here.

| Set | Licence | File |
| --- | --- | --- |
| Tabler Icons 3.46.0 | MIT | `licenses/LICENSE-Tabler.txt` |

The artwork is converted once, offline, into checked-in Rust at
`crates/kobo-ui/src/vector/tabler.rs`, so nothing at build time or run time
reads an SVG or reaches the network. `scripts/import-icons.sh` reproduces that
file from the upstream tag, and `tools/icon-import/icons.txt` records which
icon stands behind which `Glyph`.

MIT imposes no copyleft, so this geometry travels inside an AGPL binary
without changing anything about it. What it does ask is that the notice
travels too, which is what the file above is for.

## Fonts

Three typefaces are embedded in the `kobo-text` crate and end up inside every
binary. Atkinson Hyperlegible is embedded in two weights, which the one licence
below covers. Flashcards additionally embeds the bounded Cobalt Japanese font
subset in its own host/device dependency closure. Their licences ship beside
the artifacts that contain them.

| Font | Licence | File |
| --- | --- | --- |
| Atkinson Hyperlegible (Regular and Bold, with a plain zero) | SIL Open Font License 1.1 | `crates/kobo-text/fonts/LICENSE-AtkinsonHyperlegible.txt`; the change in `licenses/SOURCE-AtkinsonHyperlegible.md` |
| Cobalt Mincho (subsets of Noto Serif JP, in `japanesereader`) | SIL Open Font License 1.1 | `apps/japanesereader/data/CobaltMincho-OFL.txt` |
| DejaVu Sans Mono | Bitstream Vera and Arev fonts licence | `crates/kobo-text/fonts/LICENSE-DejaVu.txt` |
| Literata (Regular, SemiBold and Italic, Latin subset) | SIL Open Font License 1.1 | `crates/kobo-text/fonts/LICENSE-Literata.txt`; subset recipe in `licenses/SOURCE-Literata.md` |
| Noto Sans Bengali, Gujarati, Gurmukhi, Kannada, Malayalam, Tamil and Telugu | SIL Open Font License 1.1 | `crates/kobo-text/fonts/indic/OFL.txt` and `crates/kobo-text/fonts/indic/README.md` |
| Cobalt Han (Noto Sans SC subset) | SIL Open Font License 1.1 | `crates/kobo-text/fonts/LICENSE-Cobalt-Han.txt` and `crates/kobo-text/fonts/subset_han.py` |
| Cobalt Japanese (derived Noto Sans CJK JP subset) | SIL Open Font License 1.1 | `licenses/LICENSE-Cobalt-Japanese-font.txt`; source and deterministic subset recipe in `licenses/SOURCE-Cobalt-Japanese-font.md` |
| KaTeX formula fonts, in books and Browse, from the package `ratex-katex-fonts` (MIT) | SIL Open Font License 1.1 | `licenses/LICENSE-Formula-fonts.txt` |

Both licences permit embedding and redistribution. The OFL forbids selling the font on
its own and requires the reserved name to be kept, which embedding does not
touch.

## Hyphenation patterns

The runtime (`kobo-ui`) embeds six hyphenation pattern files from the
hyph-utf8 package ([hyphenation.org](http://www.hyphenation.org/tex)), used
to break long words in books that ask for it. Each file keeps its original
header with the copyright and licence notice; the notices are also in
`licenses/LICENSE-Hyphenation-patterns.txt`.

| Patterns | Copyright | Licence | File |
| --- | --- | --- | --- |
| US English | Gerard D.C. Kuiken, 1990, 2004, 2005 | Copying and distribution, with or without modification, permitted provided the copyright notice and the notice are preserved | `crates/kobo-ui/src/hyphenation/en-us.txt` |
| British English | Dominik Wujastyk, Graham Toal, 1992, 1996, 2005, 2016 | MIT | `crates/kobo-ui/src/hyphenation/en-gb.txt` |
| French | 1994-2002 Daniel Flipo, Bernard Gaulle, 2016 Arthur Reutenauer | MIT | `crates/kobo-ui/src/hyphenation/fr.txt` |
| Spanish | 1993, 1997 Javier Bezos, 2001-2019 Javier Bezos, CervanTeX | MIT | `crates/kobo-ui/src/hyphenation/es.txt` |
| Italian | 2008-2011 Claudio Beccari | MIT | `crates/kobo-ui/src/hyphenation/it.txt` |
| Portuguese | 1987, 1994, 1996, 2015 Pedro J. de Rezende, 1996, 2015 J. Joao Dias Almeida, 2024 Leonardo Araujo and Aline Benevides | BSD-3-Clause | `crates/kobo-ui/src/hyphenation/pt.txt` |

French, Spanish, Italian and Portuguese use the [upstream TeX patterns](https://github.com/hyphenation/tex-hyphen/tree/5684c0f51c0b81133db2efbe60a408b4155a3ff5/hyph-utf8/tex/generic/hyph-utf8/patterns/tex) with one entry per line.

## Fonts and locale data of Browse

Browse paints web pages with Liberation Sans, whose letters are as wide as
those of the faces most pages ask for. It is under the SIL Open Font License
1.1, see `licenses/LICENSE-LiberationSans.txt`; the files are in
`crates/kobo-paint/fonts`.

For emoji, signs, mathematics and scripts that Liberation Sans lacks, among
them Korean, Thai, Khmer, Burmese and Tibetan, it has fourteen subsets of the
Noto fonts under the same licence, see `crates/kobo-text/fonts/world/OFL.txt`.
What each has and how it is made is in `crates/kobo-text/fonts/NOTO-SUBSETS.md`.

Where a line of Thai, Lao, Khmer or Burmese may end is found with the word
lists of `icu_segmenter`, under the Unicode License v3.

The script engine (`crates/kobo-js`) carries names of months, units, eras,
currencies and languages, and patterns for numbers and dates, taken from the
Unicode locale data (CLDR). They are under the Unicode License v3, see
`licenses/LICENSE-Unicode-locale-data.txt`.

Which addresses belong to one owner, and so which site a cookie is for, is
told by the Public Suffix List of publicsuffix.org, unmodified in
`crates/kobo-page/data/public_suffix_list.dat`, and by `suffixes.txt` beside
it, which is made from it. Both are under the Mozilla Public License 2.0.

Files packed with Brotli are read with the word list that RFC 7932 defines in
its Appendix A, in `crates/kobo-faces/data/brotli-words.bin`.

## Flashcards host conversion

The host-only converter is unofficial and is not affiliated with Ankitects,
Anki, or AnkiWeb. It uses no upstream logo or artwork. It links Anki rslib and
its i18n/proto support at one exact pinned revision. The Anki AGPL terms, resvg
source pin, exact revision, and host distribution requirements are in
[`licenses/NOTICE-Flashcards-Anki.md`](licenses/NOTICE-Flashcards-Anki.md).
Full Anki terms and corresponding-source instructions are in
`licenses/LICENSE-Anki.txt` and `licenses/SOURCE-Flashcards-Anki.md`.

The Kobo app consumes a Cobalt-owned neutral bundle and links no Anki code.
Consequently its package intentionally omits the Anki source/licence notice.
Resolved non-Anki dependency notices for the host helper and complete resolved
dependency notices for the device app are in
`licenses/LICENSE-Flashcards-host-dependencies.txt` and
`licenses/LICENSE-Flashcards-device-dependencies.txt`. The host's linked Anki
packages are noticed separately in the Anki notice/licence/source files. These
texts are embedded only in the corresponding artifacts; the app exposes its
device notices as paged text and the host helper prints its host notices with
`--licenses`.
Regenerate both deterministically with
`scripts/generate-flashcards-licenses.py`; its accepted SPDX policy is scoped
in `licenses/flashcards-about.toml`.

The device application links the FSRS review scheduler, which is vendored at
`third_party/fsrs` under BSD-3-Clause, and everything the scheduler itself
depends on. That subtree was absent from the generated notices: the policy
ignored packages marked `publish = false`, which is right for Cobalt's own
crates and wrong for vendored third-party source, and it took the scheduler's
dependencies out with it. The policy no longer ignores them.

`priority-queue`, which the scheduler uses, offers LGPL-3.0-or-later or
MPL-2.0. MPL-2.0 is the selected term: its obligations attach to the files it
covers, which a reader can satisfy from the source this project already
publishes, while LGPL-3.0 asks for relinking of a statically linked device
binary. LGPL-3.0 is therefore no longer an accepted term for this app, so the
choice cannot quietly revert the next time the notices are regenerated.

## Reader and Flashcards SVG rendering

The reader uses `resvg` and `usvg` 0.45.1 to draw embedded line diagrams
with labels set in the bundled Literata font.

The host Flashcards importer links `resvg`/`usvg` 0.45.1 to rasterize accepted
SVG image media before publication. The device application links the same
bounded path to verify due-card source/raster equality at admission, then
displays only the digest-addressed PNG. resvg is dual-licensed Apache-2.0 or
MIT; both selected terms travel in
[`licenses/LICENSE-resvg.txt`](licenses/LICENSE-resvg.txt).

## Services

The example applications talk to services this project does not own.

| Application | Service | Terms |
| --- | --- | --- |
| `hn` | Hacker News Firebase API | Public, unauthenticated, no key |
| `gutenbird` | Gutendex and Project Gutenberg | Public; Gutenberg texts are public domain in the US |
| `lichess` | Lichess Board, puzzle and account APIs | Official HTTPS origin; public puzzle access, and an optional runtime-held personal token for the Board API and account features |
| `arxiv` | arXiv API and HTML papers | Public, unauthenticated |
| `zotero-reader` | Zotero web API | Owner's account, using a runtime-held API key |
| `readeck` | Readeck API | Owner-supplied HTTPS service using a runtime-held token |
| `linkwarden` | Linkwarden REST API | Owner-supplied HTTPS service (Linkwarden Cloud or self-hosted) using a runtime-held access token; Linkwarden is AGPL-3.0 and no Linkwarden code or artwork is included |
| `rss` | Feedsearch | Public; the search screen carries the attribution its terms ask for |
| `calibre-web` | calibre-web or calibre content-server OPDS | Owner-supplied HTTPS service; optional HTTP Basic credential |
| `fanshelf` | Archive of Our Own public work pages | Public, unauthenticated lookups with an identifying user agent |
| `homepanel` | Home Assistant API | Owner-supplied HTTPS service using a runtime-held long-lived token |
| `kitchencard` | Mealie API | Owner-supplied service; Mealie is AGPL-3.0 |
| `needles` | Ravelry API | Account access through a runtime-held HTTP Basic credential |
| `panels` | Komga OPDS | Optional owner-supplied service; Komga is MIT licensed |
| `post` | Hermes gateway | Owner-supplied HTTPS gateway; Hermes Agent is MIT licensed |
| `pubquiz` | Open Trivia DB | Public question-pack API; returned question content is CC-BY-SA-4.0 |
| `readlater` | Wallabag API | Owner-supplied or hosted service; Wallabag is MIT licensed |
| `rss-miniflux` | Miniflux API | Owner-supplied or hosted service; Miniflux is Apache-2.0 licensed |
| `calendar`, `dayboard` | Calendar feeds | Owner-supplied HTTPS addresses in the iCalendar format |
| `featured` | Wikipedia and Wikimedia Commons | Public, unauthenticated, with a user agent that names Cobalt; each text and picture keeps its own licence, shown beside it |
| `morningpaper` | News sites' own feeds | Public feeds; the articles belong to their publishers |
| `oldnews` | Library of Congress newspaper pictures and text | Public, unauthenticated |
| `openpapers` | Europe PMC and the PubMed Central open access files | Public, unauthenticated; only papers whose licence allows changes are opened |
| `readinglog` | Open Library | Public, unauthenticated |
| `rfcs` | RFC Editor | Public, unauthenticated |

None of them is paid for or rate-limit-exempt. An application that hammers
them is your responsibility, not theirs.

## Optional Music Stand models

`kobo musicstand models install` installs three Python packages from PyPI
into a folder of its own, only when asked: basic-pitch 0.4.0 (Apache-2.0),
which hears notes, and Verovio 6.4.1 (LGPL-3.0), which draws the pages.
`--band` adds dettato 2.0.1, whose code and weights are Apache-2.0; it fetches
its weights from Hugging Face the first time it runs. Some of the data
dettato's band and drum models were trained on is licensed for non-commercial
use only, and the Music Stand documentation says so where `--band` is
described. None of these is stored in this repository or in Cobalt release
artifacts. Verovio runs as its own program, so no LGPL code is linked into
`kobo`. `kobo` links `resvg` 0.45.1 (Apache-2.0 or MIT, see above) to turn
the drawn pages into pictures.

## Optional Tailscale runtime

The Tailscale app downloads the official, unmodified Tailscale 1.104.7 ARM
build from `pkgs.tailscale.com` the first time it is switched on. The runtime
checks the archive against a pinned SHA-256 digest before unpacking it, and
each of the two programs against its own pinned digest before every start.
The programs are not stored in this repository or in Cobalt release
artifacts. Tailscale is distributed under the BSD 3-Clause License. Its
copyright notice, conditions and disclaimer are reproduced verbatim in
[`licenses/LICENSE-Tailscale.txt`](licenses/LICENSE-Tailscale.txt), which is
installed on the reader with Cobalt. The corresponding source is
<https://github.com/tailscale/tailscale/tree/v1.104.7>, and the digests are
listed in [`apps/tailscale/THIRD-PARTY.md`](apps/tailscale/THIRD-PARTY.md).

## PDF rendering

The separate PDF worker links MuPDF. See [source and licence information](tools/pdf/NOTICE.md).
