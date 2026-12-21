# Flashcards package compatibility

`flashcards-import` is an unofficial host-only converter for the Anki package
subset listed below. It is not affiliated with, endorsed by, or
sponsored by Ankitects, Anki, or AnkiWeb and includes no upstream logo or
artwork. It does not claim complete package or application compatibility.
Exact host source pins, full licence texts, dependency notices, and
distribution requirements are in
[`licenses/NOTICE-Flashcards-Anki.md`](../licenses/NOTICE-Flashcards-Anki.md).

## Artifact boundary

Pinned Anki rslib, `anki_i18n`, and supporting Anki Rust packages are linked
only into the host converter. The converter outputs a documented,
Cobalt-owned `CBFLASH` version 4 bundle containing normalized metadata,
rendered text, scheduling state, and bounded media. That bundle is not an Anki
database or executable format. Original collection/notetype/template JSON is
preserved as inert reconciliation metadata; the device does not execute,
interpret, or resolve it.

The Kobo `.cobalt-app` parses only `CBFLASH`. It contains no linked Anki code,
does no collection migration or card-template execution, and requests no
remote-network capability. It uses Cobalt's local Unix-domain IPC transport to talk
to the device runtime, which is not internet access. Anki AGPL/source notices
therefore ship with the host helper only. The app's **Licences & about** screen
carries only the Flashcards device notice, the resvg, font and Cobalt Japanese
font terms, and the resolved device-dependency licences for code and assets in
that binary.

`CBFLASH` version 3 bundles, which embedded the host source pin, are rejected.
Re-import the original APKG/COLPKG with the current converter and send the
version-4 bundle. The owner-local review log survives that replacement.

Build the complete validation artifact set with the repository's configured
`rust-lld` device linker, then audit it:

```sh
target_root=/path/to/flashcards-target-root
scripts/build-flashcards-validation-artifacts.sh "$target_root"
scripts/audit-flashcards-artifacts.sh "$target_root"
```

The build script varies only symbol stripping between production and audit
device builds. Both scripts ignore caller compiler/archiver/linker overrides,
restart with a minimal environment and fixed system-tool path, discover ARM
tools only from fixed directories and name allowlists, clear Rust
compiler/wrapper/flag overrides, reject rustup directory overrides, and pin the
account-default toolchain's real `cargo`, `rustc`, and `rust-lld` executables.
Cargo runs with a clean configuration home. Only registry archives/indexes and Git object databases
are shared as cache inputs; Cargo rematerializes all compiled source trees for
each build and audit. The scripts reject toolchain configuration above the
audited repository, force empty wrapper/rustflag overrides, pin cargo-about
0.6.4 at its fixed tool path, and run Python validation in isolated mode. The
fixed validation signing material is public, removed immediately, and derives
the fixed audit public key
`d759793bbc13a2819a827c76adb6fba8a49aee007f49f2d0992d99b825ad2c48`.
It is not trusted by production runtimes. The script requires a clean committed
checkout so the host helper and `flashcards-import.source-commit.txt` can carry
the exact Cobalt source revision.

The audit checks the device Cargo dependency closure, a required unstripped
static ARM ELF's symbols, production package strings, empty Store capability
list, and absence of known high-level remote-network implementation symbols.
It does not claim generic socket primitives are absent: those primitives are
required by Cobalt's Unix-domain runtime transport and cannot identify an
address family by symbol name alone. The empty signed capability list is the
enforced remote-network boundary. The audit separately proves the host helper
contains pinned Anki rslib/i18n/io/proto plus the complete AGPL notice, source
revision, and corresponding-source instructions. The validation `.cobalt-app` and
single-entry catalog are verified with Cobalt's real Ed25519/canonical parsers,
bound back to `apps/catalog.json`, and checked against the exact standalone
ARM ELF.

The verifier CLI is rebuilt from the clean audited checkout in a freshly
emptied target directory together with a host helper. The audit is the
finalization step for the distributed host artifact: it discards any candidate
helper, installs the fresh audited-source build, and regenerates its
notice/licence sidecars. Host binary byte reproducibility is not claimed.
Production and unstripped device ELFs are rebuilt in fresh target directories
and must be byte-identical to the packaged artifact inputs. Fresh reference
build directories and the packaging-only host CLI are removed before the audit
succeeds. Cargo intermediates are pruned and the audit recursively rejects
every undeclared file, directory, dotfile, or symlink with a newline-safe
Python path inventory. The build starts by removing every existing child of
the dedicated target root except `.cobalt-flashcards-validation-root`. A
non-empty directory without that sentinel is refused, as are `/`, the home
directory, the repository, and paths that contain or sit inside the
repository. The audit also checks all four linked Anki crates against the exact Cargo
metadata Git revision and regenerates both dependency notice bundles in
`--check` mode. Source cleanliness and `HEAD` are rechecked after each trusted
build and before the final report. It writes the verified summary and hashes itself to
`artifacts/ARTIFACT-AUDIT.txt`; callers do not supply or redirect that report.

## Exact supported package boundary

The host accepts a bounded ZIP `.apkg` in merge mode or `.colpkg` in
replacement mode when all of the following are true:

- the collection is one SQLite `collection.anki2` or `collection.anki21`, or,
  in the layout Anki 2.1.50 and later export by default, a zstd-compressed
  `collection.anki21b` described by a `meta` member;
- `media` is the JSON filename map of the older layout or the zstd-compressed
  protobuf list of the current one, and media members have numeric names;
- collection schema is **11 or 14 through 18**; and
- each template either renders through the pinned Anki rslib or has a
  supported static representation. Scripts and add-on code never execute.

The importer opens the copied collection with Anki rslib pinned at
`9e32ad8849068510a82273889c21b22e1acf0949`. That executes upstream integrity
checking, schema migration to 18, metadata normalization, existing-card
rendering, media-reference extraction, and scheduler queue construction.
There is no handwritten collection migration, scheduler, cloze renderer, or
template-filter substitute.

Schemas 12 and 13 are explicitly refused because this pinned rslib requires
those transient schemas to be cleanly downgraded first. Schemas below 11 and
above 18 are refused. A package whose `meta` names a layout newer than the
pinned rslib knows is refused with the export option that avoids it: tick
Support older Anki versions in Anki's export window. Every zstd member is
decompressed against a fixed limit, and the placeholder `collection.anki2`
that current Anki writes for older readers is ignored. Encrypted ZIP entries
and compression methods other than stored/deflate are also refused.

## Scheduling and rendering

The bundle preserves every note, card, normalized notetype, deck, deck
configuration, collection configuration/tag record, grave, scheduling field,
and revlog row. The review queue is separate from the complete card inventory.
For each top-level deck root, the host asks pinned rslib for its queue and
stores the returned order and new/learning/review counts. Deck limits, child
deck semantics, due cutoffs, learning-ahead behavior, and day-rollover
unburying therefore come from upstream. Suspended, still-buried, and non-due
cards do not enter the queue. Existing rslib card ordinals drive cloze
rendering, including multi-cloze notes.

The importer recognizes specific field layouts of Cloze Overlapping, Replace,
Image Occlusion Enhanced and Image Occlusion. It reads their study fields
directly, uses Anki's cloze parser, and composites supported SVG or rectangular
masks onto the original illustration. These are static cards. Optional extra
fields retain text and the first available local illustration when the answer
has no media. Remote thumbnails are never fetched. For characters missing from
the reader fonts, the display copy can show Unicode numbers. Original fields
remain in the note.

Other templates use rslib's existing-card service. A partial upstream
render is first used to detect filters that rslib reserves for external code;
such add-on filters reject the package. Source templates containing script,
active embedded documents, JavaScript URLs, or event handlers are rejected.
Built-in Anki filters such as cloze, furigana, kanji, kana, hint, text, TTS,
and type-answer pass through rslib. Type-answer markers become explicitly
retained marker text followed by a visible
`[Type answer is unavailable on Kobo]` notice, with diagnostics; marker text is
never silently deleted. HTML and CSS never execute on the Kobo:
rendered HTML is reduced to bounded plain text and source styling remains inert
metadata. Semantic bold, emphasis, underline, superscript, and subscript from
the rendered HTML and a bounded safe subset of notetype CSS are retained as
validated byte ranges. CSS cannot choose geometry, colours, fonts, animation,
or device layout.

The review interface is portrait-first for the 1072×1448 Clara BW panel. It
opens on a paged deck picker, keeps deck/progress context compact, gives card
content the dominant region, pins a single **Reveal answer** action on the
question, and uses stable two-by-two **Again / Hard / Good / Easy** targets on
the answer. Good is the one filled default.

The reader starts from the imported queue and schedules each card it grades
with FSRS at Anki's default 90% retention. A card's first local grade
continues from the memory Anki left: the FSRS state in the card's data, or
its SM-2 ease and interval converted by FSRS. Again puts the card back at the
end of the same day's queue; Hard, Good and Easy set a due day at least one
day out. Cards Anki had scheduled after import day come due on their own day,
counted from the collection's creation date. A merge restates the added
collection's due days from the reader's collection's creation date, so every
deck counts from one day; in a bundle merged before the importer did so, such
cards are only placed for decks that had cards due on import day. Each grade is a
review-log record with the reader's calendar day (format 3; format 2 records
from earlier versions are still read). A grade counts for a card while the
card still carries the due date and repetition count it was graded against,
so pushing an unchanged collection again keeps the reader's progress, and a
card studied in Anki since then starts from Anki's schedule. Nothing is
written back to Anki. New cards beyond those in the imported queue arrive
with the next push.

Long card text is split against the actual panel metrics and text scale, with
visible page controls and the review actions retained on every page.

## Check the installed helper

The import, push and stage commands are in the
[Flashcards README](../apps/flashcards/README.md); `kobo flashcards --help`
lists them all.

`kobo flashcards status` shows the selected executable, helper version,
source-build identity and notice. `kobo flashcards formats` prints that helper's
supported package subset without importing a file. `kobo flashcards --licenses`
shows its bundled license and source documents. A missing helper reports the
steps to restore it (`kobo update`, or a source build) and starts nothing.

## Host toolchain

The standalone importer requires Rust 1.88 or newer and its own lockfile. This
allows the patched `time` parser (RUSTSEC-2026-0009) without changing the device
workspace's Rust 1.85.1 requirement. The root `rust-toolchain.toml` pins 1.85.1
and applies in the importer's directory too, so importer commands name their
compiler with `cargo +1.88.0`. CI tests and audits both lockfiles. Install
`protobuf-compiler` (or `protoc` on macOS) before building the companion.

## Media and image safety

Media names are NFC-normalized and path components, controls, duplicate
normalized names, duplicate JSON keys, and content/name conflicts are refused.
The helper checks media signatures and normalizes supported JPEG, PNG,
single-frame GIF and static WebP illustrations to JPEG or PNG. It composites
transparency over paper when resizing. Animated GIF and WebP are refused.
The original archive is unchanged. Large packages may omit unreferenced
media, downscale images or convert PNG illustrations to grayscale. Images
already on the reader are kept when a new deck needs additional space.

Up to 16 images on a card side are combined in source order into one
illustration. The reader verifies and displays one image at a time, preferring
answer-only media after reveal. A missing required image stops the import.
Audio and video are retained without playback.
Executable add-on media (`.js`, `.mjs`, `.cjs`, `.html`, `.wasm`) is rejected.

Accepted SVG is UTF-8 XML with at most 20,000 nodes and bounded intrinsic
dimensions/pixels. Entity declarations, active/animated/foreign elements,
event handlers, external/relative/absolute/data image references, external
CSS/font references, and non-fragment `url()` values are refused. resvg/usvg's
default file resolver is replaced with resolvers that always return `None`.
Atkinson Hyperlegible remains the interface face. A deterministically derived,
renamed **Cobalt Japanese** font subset covers Latin-1, JIS X 0208, and the
documented JIS X 0213 plane-one additions for Japanese card and SVG text.
Its exact Noto CJK source revision, source hash, subset recipe, output hash, and
SIL OFL terms ship with both host and device artifacts. Text needing another
glyph is rejected instead of becoming an empty box. A harmless legacy doctype
may be stripped only when there are no entity declarations. The host creates a
deterministic greyscale PNG named from the source digest; the original SVG is
retained for reconciliation. Host verification/staging check every SVG, and
device admission checks every SVG referenced by the bounded due queue: both
re-parse/re-rasterize and require byte-for-byte equality with the PNG. The
device also decodes every due-card PNG/JPEG during admission. The review screen
then uses only those checked bytes, so a crafted redirect or corrupt raster
cannot detach or silently remove displayed content.

## Merge, replacement, and review records

An APKG merge adds the package to the collection already on the reader. What
the reader has always stays as it is, with its scheduling, and only what is new
is added:

- Decks are known by full name, ignoring case. An incoming deck goes into the
  reader's deck of that name whatever its id. A deck with a new name keeps its
  id unless the reader uses it for another deck, and then gets a new one.
  Decks that hold none of the package's cards and are not above one that does,
  such as the empty Default deck most packages carry, are not added.
- Deck options presets that share an id with one of the reader's keep the
  reader's settings, and incoming decks that use that id study with them.
- Note types that share an id are the same when their fields and card
  templates have the same names in the same order. Otherwise the incoming note
  type gets a new id and its notes follow it, unless the reader already has it
  under another id from an earlier send, and then that one is used.
- Notes are known by guid. An unchanged note adds nothing. A note that differs
  from the reader's copy keeps the reader's copy, and its incoming cards are
  left out. A different note that uses an id the reader has gets a new id.
- Cards are known by note and template. A card the reader already has stays as
  it is, so a deck sent twice adds nothing. A different card that uses an id
  the reader has gets a new id, and its review history follows it. An added
  card's due day is moved by the days between the two collections' creation
  dates, so it falls on the same calendar day as it did in Anki.
- Review history and deletion records with an id the reader has are left out
  unless they are equal.
- Media is known by name. Equal bytes are the same file. Differing bytes keep
  the reader's file when no added card shows it, and refuse the merge when one
  does, since files are not renamed.

New ids are one past the largest in use, so the same inputs always give the
same bundle, and a package that adds nothing leaves the bundle byte for byte as
it was. The importer prints one `merged:` line naming each kind of record it
left out or renumbered, which `kobo send` repeats.

A COLPKG replacement atomically replaces the Flashcards collection bundle and
does not merge the previous Anki metadata. The separately named, owner-local
`cobalt-review-log.ndjson` is the only Cobalt state preserved by collection
replacement and staging. Each record binds the card ID, one of `again`, `hard`,
`good` or `easy`, the imported due date and repetition count, the exact bundle
SHA-256 and, from format 3, the reader's calendar day. `kobo flashcards
export-review-log` requires exact fields, a supported grade, a valid digest,
bounded newline-terminated records, and byte-for-byte verification after the
atomic write.
The log is not presented as an Anki scheduler round trip.

## Bounds and deterministic publication

The reader rejects path traversal, absolute paths, backslashes, controls,
directories, symlinks, duplicate members, suspicious expansion ratios, more
than 8,192 archive entries, an expanded archive over 576 MiB, an Anki
database over 64 MiB, a source media file over 32 MiB, a published media
file over 4 MiB, or an SVG source over 512 KiB.
The Mac upload service accepts up to 512 MiB. The standalone importer checks
expanded data separately from the size of the compressed package. Small collections continue to use
version 4 with a 32 MiB file, 16 MiB manifest and 48 MiB decoded media ceiling.
Version 5 uses a compressed index and seekable media. A collection must fit
the reader’s 32-bit offsets (under 4 GiB), available storage and host memory.
The decoded index can be up to 32 MiB. A collection can contain up to
100,000 cards and 65,536 media records. The computer verifies the entire
file. The reader checks the index digest and contiguous offsets on open
and verifies each illustration before display, including the source and
rendered image of an SVG. Publication and Kobo staging use synced partial files, digest checks,
and atomic rename.

The private owner-deck equivalence test is opt-in so the package and its media
never enter source control:

```sh
COBALT_ANKI_EQUIVALENCE_APKG=/path/to/private.apkg \
  cargo +1.88.0 test --manifest-path crates/kobo-flashcards-import/Cargo.toml \
  private_owner_deck_matches_pinned_rslib_aggregates_when_available
```

It compares only aggregate hashes/counts for rendered question/answer identity,
side media references, notes/cards, and upstream scheduler queues. It does not
print card text, media filenames, SSIDs, credentials, or package contents.
