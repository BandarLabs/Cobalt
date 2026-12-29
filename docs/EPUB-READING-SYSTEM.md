# EPUB support in Cobalt

Cobalt reads reflowable books with a native block paginator and renders
supported fixed pages as static illustrations. It parses the spine,
resolves chapter links, and draws text, pictures and controls on the device.
The conversion to blocks loses some of the original document structure. That
limits what a later change to the page design can recover.

This is a source review of the shared reader, including the front matter changes
in this branch. It covers the reader side of [EPUB Reading Systems 3.3](https://www.w3.org/TR/epub-rs-33/).
[EPUB 3.3](https://www.w3.org/TR/epub-33/) defines what the publication can
contain. Requirements on authors, such as including particular metadata, are
separate from obligations on the reader. The checks below cover selected books and gestures. They do not establish conformance.

## What matters most for a novel

1. **Keep the publisher’s structure.** Retain section boundaries, semantic roles,
   heading groups, local language, and the stylesheets linked from each file.
   A single file can hold a dedication, a title page and several chapters.
   Reading the first section's role alone cannot distinguish them.
2. **Keep destinations even outside the normal reading order.** Resolve a tap to
   the correct file and anchor, including a note in an auxiliary file. Keep the
   return position, including the paragraph offset, across a font change.
3. **Separate print references from screen pages.** An edition's printed page
   87 stays the same when the reader changes type size. The calculated screen
   page changes. Both numbers can be useful, with distinct labels.
4. **Honor the type hierarchy.** Resolve each run's family, weight, style,
   language and size before line breaking. Measure and paint with the same
   face, including fallback. Keep the reader's size and contrast preferences.
5. **Test layouts as books.** Test opening, jumping, going back, enlarging text,
   rotating and reopening. A parser test alone cannot catch a clipped last
   row or a link that takes a page turn instead of opening its destination.

## Required or conditionally required behavior

Section links go to the reading-system rules. “Partial” means the implementation
handles common cases but leaves the listed behavior uncovered. “Missing” means
the reader path reviewed has no implementation for that feature.

| Area | Status and consequence | Where to look |
| --- | --- | --- |
| [Navigation](https://www.w3.org/TR/epub-rs-33/#sec-nav) | **Partial.** EPUB 3 contents and legacy NCX supply jump targets. The reader also resolves printed contents rows, including chapter anchors at file boundaries. Unlinked group headings can be lost, missing fragments can fall back to file starts and targets in the same block share a position. | [read_nav, contents_of](../crates/kobo-doc/src/epub.rs), [Reader](../crates/kobo-read/src/lib.rs) |
| [Nonlinear spine items](https://www.w3.org/TR/epub-rs-33/#sec-pkg-doc-spine) | **Partial.** Linked auxiliary XHTML opens separately and Back restores the original place. The reader limits auxiliary content to 32 files and 512 KiB. Image plates and arbitrary chains of auxiliary documents need more work. | [load_supplements](../crates/kobo-doc/src/epub.rs), [Reader](../crates/kobo-read/src/lib.rs) |
| [Resource fallback](https://www.w3.org/TR/epub-rs-33/#sec-pkg-doc-manifest) | **Partial.** A foreign spine item can lead to a supported XHTML alternative. The walk stops after 32 items, including on cycles. Embedded objects, images and media still need resource-specific fallbacks. | [Package::readable](../crates/kobo-doc/src/epub.rs) |
| [XML](https://www.w3.org/TR/epub-rs-33/#sec-epub-rs-conf-xml) and [container URLs](https://www.w3.org/TR/epub-rs-33/#sec-container-iri) | **Partial.** A forgiving tag scanner and path resolver handle common files. They do not implement namespace-aware XML processing or the full container URL model. Test arbitrary prefixes, escaped fragments, relative paths and duplicate IDs in separate files. | [for_each_element, resolve, fragment_of](../crates/kobo-doc/src/epub.rs) |
| [Metadata](https://www.w3.org/TR/epub-rs-33/#sec-pkg-doc-metadata) | **Partial.** The first title stays primary. An explicitly refined subtitle, up to 16 distinct creators, language, publisher and modification date are available. Direction and alternate-script handling remain incomplete across fields. | [read_package, Titles, described](../crates/kobo-doc/src/epub.rs) |
| [Language and direction](https://www.w3.org/TR/epub-rs-33/#sec-epub-rs-i18n) and [spine](https://www.w3.org/TR/epub-rs-33/#sec-pkg-doc-spine) | **Partial.** Blocks inherit language and direction. CSS can target language and suppress hyphenation. Justified text supports US and British English, French, Spanish, Italian and Portuguese patterns. Right-to-left spine progression reverses page turns independently of paragraph direction. Reflowable text can run in vertical columns from the right or the left. Mixed orientation rotates Latin text and keeps ideographs upright. Readings can sit on either side of the base. Explicit `rb` groups, `rtc` rows, `rbspan` and nested annotations can combine pronunciations and glosses. Selection uses the base text. The renderer uses single-glyph OpenType `vrt2` and `vert` alternates from embedded fonts, with Unicode vertical punctuation and rotation as fallbacks. Inter-character ruby, more than one row on the same side, contextual vertical shaping and inline language changes remain incomplete. | [BlockStyle](../crates/kobo-doc/src/lib.rs), [hyphenation_for](../crates/kobo-read/src/lines.rs) |
| [XHTML](https://www.w3.org/TR/epub-rs-33/#sec-xhtml) and [CSS](https://www.w3.org/TR/epub-rs-33/#sec-css) | **Partial.** Chapters use linked and embedded CSS with bounded local imports. The cascade handles descendant and child selectors, selected attribute tests, language, specificity and importance. Spacing, indents, line height, alignment, hidden content, small caps and initials are supported within reader limits. Block prefixes and suffixes can combine text, attributes and decimal counters. Simple feature queries, inherited custom properties with fallbacks and addition or subtraction of supported lengths in `calc()` are bounded. Screen conditions exclude print, speech and dark-only styles. The paginator honors widows, orphans and avoid requests where space permits. Viewport queries, nested counter formatting, complex selectors, general floats and nested fragmentation remain incomplete. | [PublisherStyles](../crates/kobo-doc/src/epub.rs), [StyleSheet](../crates/kobo-doc/src/html.rs) |
| [Embedded fonts](https://www.w3.org/TR/epub-rs-33/#sec-css) | **Partial.** The reader registers up to eight supported TrueType/OpenType faces. WOFF and WOFF2 files are unpacked within the same 2 MiB per face and 4 MiB per book limits. Blocks and inline spans can select distinct families, with bold and italic cuts. Small caps are synthesized. Variable axes and full fallback lists remain incomplete. | [load_book_fonts](../crates/kobo-read/src/lib.rs), [text layout](../crates/kobo-ui/src/lib.rs) |
| [Images](https://www.w3.org/TR/epub-rs-33/#sec-epub-rs-conf-cmt) and [SVG](https://www.w3.org/TR/epub-rs-33/#sec-svg) | **Partial.** Books and Gutenbird support PNG, JPEG and static GIF and WebP images. Static SVG spine documents and local SVG illustrations use a bounded renderer. External references, filters, scripting, animation and interactive SVG links are unsupported. | [image formats](../crates/kobo-image/Cargo.toml), [vectors](../crates/kobo-bookview/src/vectors.rs), [is_readable](../crates/kobo-doc/src/epub.rs) |
| [Presentation MathML](https://www.w3.org/TR/epub-rs-33/#sec-xhtml-mathml) | **Partial.** Formula extraction, typesetting and text fallbacks exist. Full presentation-tree layout is unverified. Test fractions, matrices, stretchy operators and scripts without a TeX alternative. | [math](../crates/kobo-doc/src/html.rs), [formula drawing](../crates/kobo-bookview/src/lib.rs) |
| [Fixed layout](https://www.w3.org/TR/epub-rs-33/#sec-fixed-layouts) | **Partial.** Each pre-paginated spine item gets a single page, including empty items. Item overrides can mix reflowable and fixed pages. The static renderer supports viewport sizing, text positioned from all four edges, upright vertical columns, backgrounds, local PNG and JPEG art and basic inline vectors. XHTML pages can share compressed background and foreground artwork, decoded when a page is drawn. Bitmap spine pages keep their own artwork. Standalone SVG can include local raster references and simple class styles, including styles in CDATA. Fixed SVG pages can use embedded TrueType and OpenType faces by their CSS family names. The renderer checks up to 32 font files per drawing and keeps those faces local to the page. Unsupported filter effects are omitted. Text widths are approximate. Image sources are limited to 2 MiB each and 8 MiB per book, including encoded page artwork. Positioned boxes support percentage and viewport offsets, logical edges, padding, min/max sizes, simple length arithmetic, sibling z-order and 2D translate, scale and rotate around a specified origin. The renderer uses parent boxes and local stacking, without a full CSS formatting or stacking context. Orientation locks, text selection and links within the rendered image are unsupported. | [fixed pages](../crates/kobo-doc/src/epub/fixed.rs), [pagination](../crates/kobo-read/src/lib.rs) |
| [Synthetic spreads](https://www.w3.org/TR/epub-rs-33/#sec-fxl-spreads) | **Partial.** Fixed pages follow spine direction, page side, center and spread overrides. Blank leaves retain their position. Auto pairs pages in landscape. For ordinary prose, automatic pairing requires at least 100 mm of text width or an explicit page side in landscape. The `both` policy allows portrait pairs too. Spine items choose their own measure. Reflow and fixed leaves can face each other. Centered or single items interrupt a pair and subsequent eligible items can pair again. Reflow sections with tables, inline illustrations, vertical text or ruby still need the full panel. | [Spread metadata](../crates/kobo-doc/src/epub.rs), [pagination](../crates/kobo-read/src/columns.rs) |
| [OCF ZIP](https://www.w3.org/TR/epub-rs-33/#sec-container-zip) | **Partial.** Stored and deflated members work in classic ZIP and single-disk ZIP64 v1 archives within the existing entry, memory and platform limits. Encrypted and split archives are unsupported. | [Archive::open and read](../crates/kobo-doc/src/zip.rs) |
| [Audio](https://www.w3.org/TR/epub-rs-33/#sec-epub-rs-conf-cmt) | **Conditional.** On systems capable of prerecorded audio, check core audio formats in EPUB content. No general embedded audio playback path was identified in this reader. A separate audio app alone does not establish EPUB support. | [HTML conversion](../crates/kobo-doc/src/html.rs), [book view](../crates/kobo-bookview/src/lib.rs) |

## Recommendations, optional features and product choices

| Feature | Current limit and value |
| --- | --- |
| [Print page list and landmarks](https://www.w3.org/TR/epub-rs-33/#sec-nav) | The reader offers separate print page and landmark indexes when the EPUB 3 navigation document supplies usable targets. Print labels stay distinct from changing screen page numbers. The EPUB 2 guide and NCX page list supply fallback destinations when their EPUB 3 counterparts are absent. |
| [Structural semantics](https://www.w3.org/TR/epub-rs-33/#sec-structural-semantics) | Opening pages and nested section roles guide title, dedication and chapter layout. Auxiliary notes have a return path. Empty reflowable files count as blank leaves when explicitly marked as blank by title, class, ID or semantic role. Other empty reflowable files are skipped. Complex sidebars remain incomplete. |
| [Richer metadata](https://www.w3.org/TR/epub-rs-33/#sec-pkg-doc-metadata) | All creators are recommended where space permits. Contributor roles, alternate scripts, sort keys, edition, series order, subjects, descriptions, rights and accessibility metadata are candidates for Book details. Displaying every field on the title page is unnecessary. |
| [Reflow preferences](https://www.w3.org/TR/epub-rs-33/#sec-reflowable-layouts) | Automatic pagination is allowed. Per-document scrolling preferences and other flow choices are absent. |
| [Font obfuscation](https://www.w3.org/TR/epub-rs-33/#sec-container-fobfus) | Recommended. No standard embedded font restoration step was found. A valid book can therefore fall back to the system font. |
| [Media overlays](https://www.w3.org/TR/epub-rs-33/#sec-media-overlays) | Recommended on audio-capable systems. Synchronized SMIL narration, phrase tracking, skipping and escape controls are absent. |
| [Scripting](https://www.w3.org/TR/epub-rs-33/#sec-scripted-content), [network access](https://www.w3.org/TR/epub-rs-33/#sec-epub-rs-network-access) and [forms](https://www.w3.org/TR/epub-rs-33/#sec-xhtml-forms) | Script support is recommended in specified contexts. Network access and form submission are optional. Keep offline reading predictable, preserve static alternatives and review privacy before enabling active content. |
| [Accessibility](https://www.w3.org/TR/epub-rs-33/#sec-accessibility) | The reader guidance is advisory. Track reading order, usable alt text, accessible navigation, language changes and assistive-technology output. [EPUB Accessibility 1.1](https://www.w3.org/TR/epub-a11y-11/) primarily addresses publications. |
| Reader experience | The shape of the bottom bar, highlight gestures, dictionary, drop-cap design and local saved positions are product choices. Use a stable source anchor plus text context for recovery if a parser update changes block numbering. |

## Checks on a Clara BW

On an earlier development build, Gutenbird opened Project Gutenberg downloads of
*A Christmas Carol* and *Moby-Dick*. In *Moby-Dick*, holding a word brought
up selection actions and a saved highlight could be reopened and removed.
Books opened EPUB, Markdown and plain text sent through Send to Kobo.
Checks included following contents links and returning, changing text size,
following a nonlinear note, jumping to a landmark and distinguishing print
page 7 from screen page 6. A subsequent Books build verified the split-file
chapter fix with *Moby-Dick*. The manifest fallback test ran on the host.

## Host checks for fixed pages and typography

Eight [W3C test books](https://w3c.github.io/epub-tests/) exercised fixed layout,
XHTML viewports with and without units, spine overrides, RTL progression,
GIF, WebP and hyphenation. Host checks covered page counts, visible ink on
11 fixed pages, equivalent viewport pixels, image decoding and progression
metadata. Opening the hyphenation sample alone does not verify line breaks.
A separate regression checks artwork and text on page 65 followed by a blank.
The larger host run covered 64 [Project Gutenberg](https://gutenberg.pglaf.org/)
EPUBs, 15 [Standard Ebooks](https://github.com/standardebooks) source editions
packed locally from their EPUB trees, [Pro Git](https://git-scm.com/book/en/v2)
and 29 [IDPF samples](https://github.com/IDPF/epub3-samples). Each book used
portrait and landscape Clara BW metrics at two sizes. Checks sampled opening
screens, the first, middle and last contents destinations and return actions.
A separate render pass decoded 95 fixed-page images in the IDPF set.
These checks have not been repeated on the Clara BW.

## How to verify the gaps

Use [W3C EPUB tests](https://w3c.github.io/epub-tests/) alongside small,
versioned book fixtures. Record parser output, rendered pages, tap targets and
Back behavior separately. Run each fixture at normal and large type in both
orientations. Repeat on a device before making claims about touch or E Ink.

Start with a nested contents list, a print page list, a nonlinear note, two
files with conflicting styles, a multilingual title, an embedded font family
with italic and bold, a fallback chain, and a fixed-layout spread with a blank
verso. Compare positions before and after a font change and after reopening.


## EPUBCheck import fixtures

[EPUBCheck](https://github.com/w3c/epubcheck) checks publications. Its test
cases also exercise the importer, but opening a case says nothing about
whether its markup is valid or its appearance matches the publisher's intent.
For reader behavior, use the [W3C reading system tests](https://w3c.github.io/epub-tests/).

The host run used [revision 6000e8e](https://github.com/w3c/epubcheck/tree/6000e8e2e9d2625af371bad953993772f0dd8860/src/test/resources)
outside the source tree. We packaged the 169 folders ending in `-valid`
with a root `mimetype` file, writing it first and uncompressed. Of these,
163 opened. Five media-only cases and an iframe-only chapter had no
readable content in the static reader. The 24 prebuilt archives include
deliberately invalid files. We tested those separately for import or clean
rejection. No upstream fixture or asset is distributed with Cobalt.

The regression tests use original examples of padded package identifiers,
canonically equivalent Unicode paths, empty XHTML script elements and basic
EPUB 2 DTBook headings and paragraphs. These checks do not imply support
for executing scripts or the full DAISY vocabulary.
