//! Turning something somebody wants to read into something a panel can draw.
//!
//! # What this is for
//!
//! An application on this platform cannot open a file. Everything it reads
//! arrives as bytes (from a download, from the store, from a task) and
//! everything it draws is nodes. This crate is the middle: bytes of some
//! format in, a [`Document`] out, and the Reader turns a `Document` into pages
//! of nodes.
//!
//! # Why a document and not a string
//!
//! Plain text was enough while the only thing being read was Project
//! Gutenberg's plain text, and it is the reason the reader in gutenbird is a
//! wall of identical paragraphs. A heading is not a paragraph in bold; it is
//! where a chapter starts, which is what a table of contents is made of, what
//! "next chapter" moves between, and what a reader looks for when they come
//! back to a book after a week. Flattening it to a string throws that away at
//! the first step and no amount of care later gets it back.
//!
//! # The shape of the thing
//!
//! A document is a flat list of [`Block`]s. Not a tree: the panel draws one
//! column of blocks one after another, nothing here nests visually except a
//! quotation, and a tree would be a shape the renderer immediately flattens
//! again. Structure that matters (where a chapter begins) is a block, not a
//! level of nesting.
//!
//! # Limits
//!
//! Everything here is bounded. These parsers are pointed at bytes from the
//! open internet, on a device with 512 MB of memory shared with the stock
//! reader, and the failure the reader would see is the whole application being
//! killed rather than a message saying the book was odd. So a document has a
//! ceiling on blocks and on total text, and reaching it truncates rather than
//! fails: most of a book is worth more than an error.

#![forbid(unsafe_code)]

pub mod address;
pub mod epub;
pub mod html;
/// Finding the article inside a web page, for a reader that opens pages
/// fetched from a link. Re-exported so a crate that reads documents through
/// this one gets the cut from the same place it gets the parser.
pub use kobo_html::article as web;
pub mod markdown;
pub mod text;
pub mod zip;

use std::collections::BTreeMap;

/// What a file turned out to be.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Format {
    Text,
    Markdown,
    Html,
    Epub,
}

/// Works out what a file is, from its name and the bytes themselves.
///
/// The bytes are asked first where they can answer. A name is a hint somebody
/// typed: Gutenberg serves an EPUB from a URL ending in `.txt.utf-8`, and a
/// download saved as `book.epub` is often a plain text file the server had a
/// different opinion about. A zip's signature is not a hint.
#[must_use]
pub fn sniff(name: &str, bytes: &[u8]) -> Format {
    // "PK\x03\x04". Every EPUB is a zip, and nothing else here is.
    if bytes.starts_with(b"PK\x03\x04") {
        return Format::Epub;
    }
    let name = name.to_ascii_lowercase();
    let name = name.split(['?', '#']).next().unwrap_or(&name);
    for (suffix, format) in [
        (".epub", Format::Epub),
        (".md", Format::Markdown),
        (".markdown", Format::Markdown),
        (".commonmark", Format::Markdown),
        (".htm", Format::Html),
        (".html", Format::Html),
        (".xhtml", Format::Html),
        (".txt", Format::Text),
    ] {
        if name.ends_with(suffix) {
            // An `.epub` that is not a zip is not an EPUB whatever it is
            // called, and trying to unpack it can only fail.
            return if format == Format::Epub {
                Format::Text
            } else {
                format
            };
        }
    }
    // No usable name. A file that opens with markup is markup; anything else
    // is prose, which is the reading that cannot mangle what it is given.
    let head = &bytes[..bytes.len().min(1024)];
    let head = String::from_utf8_lossy(head).to_ascii_lowercase();
    if head.contains("<html") || head.contains("<!doctype html") || head.contains("<body") {
        Format::Html
    } else {
        Format::Text
    }
}

/// Reads a file of any supported format.
///
/// # Errors
///
/// Only an EPUB can fail to be read at all: the other three formats have no
/// input they cannot interpret as *something*, which is deliberate, a book
/// that renders oddly can still be read, and one that refuses to open cannot.
pub fn read(name: &str, bytes: &[u8]) -> Result<Document, epub::Fault> {
    match sniff(name, bytes) {
        Format::Epub => epub::parse(bytes),
        Format::Markdown => {
            let source = String::from_utf8_lossy(bytes);
            let name = name.split(['?', '#']).next().unwrap_or(name);
            if name
                .rsplit_once('.')
                .is_some_and(|(_, ext)| ext.eq_ignore_ascii_case("commonmark"))
            {
                Ok(markdown::parse_commonmark(&source))
            } else {
                Ok(markdown::parse(&source))
            }
        }
        Format::Html => Ok(html::parse(&String::from_utf8_lossy(bytes))),
        Format::Text => Ok(text::parse(&String::from_utf8_lossy(bytes))),
    }
}

/// The most blocks one document may hold.
///
/// A long novel is a few thousand paragraphs. This is an order of magnitude
/// above that, and it is here so that a file which is one million empty list
/// items cannot become a million allocations.
pub const MAX_BLOCKS: usize = 60_000;

/// The most text one document may hold, in bytes.
///
/// Sixteen megabytes is far more than any book anybody reads on this device
/// (the largest thing in Project Gutenberg's top hundred is under three) and
/// far below the point at which holding it is a problem.
pub const MAX_TEXT: usize = 16 * 1024 * 1024;

/// The most named places one document may hold.
///
/// A heavily cross-referenced book names a few thousand: every footnote, every
/// verse, every entry in an index. This is above that and below the point
/// where a generated file whose every paragraph carries an identifier can make
/// the map cost more than the book.
pub const MAX_ANCHORS: usize = 20_000;

/// The most links one document may hold.
///
/// An annotated edition links every other sentence to a note. This is above
/// that and below the point where the list costs more than the book it is a
/// list of.
pub const MAX_LINKS: usize = 20_000;

/// The most text one block may hold.
///
/// A paragraph is a few hundred characters. A "paragraph" of a megabyte is a
/// file with no line breaks in it, and cutting it is better than handing the
/// layout engine a single block it will spend a second wrapping.
pub const MAX_BLOCK_TEXT: usize = 64 * 1024;

/// The most columns one table row is kept at.
///
/// A panel seven centimetres across cannot show a dozen columns of prose and
/// nothing is gained by carrying them: past this the row is not a table any
/// more, it is a spreadsheet somebody published as a web page. Cells past the
/// limit are dropped rather than merged, because merging them silently
/// changes which value sits under which heading.
pub const MAX_ROW_CELLS: usize = 12;
/// Styled runs retained for one block. Pathological tag-per-character XHTML
/// degrades into one final run rather than growing the render protocol.
const MAX_RICH_SPANS: usize = 256;

/// The deepest heading level that means anything.
///
/// HTML has six. Past three the distinction is invisible on a panel this size,
/// so deeper headings are clamped rather than dropped: an `<h5>` is still a
/// heading, it just does not get a fifth size nobody could tell from the
/// fourth.
pub const MAX_HEADING_LEVEL: u8 = 3;

/// One thing in a document, in the order it is read.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Block {
    /// Where a chapter or a section starts. `level` is 1–[`MAX_HEADING_LEVEL`].
    Heading { level: u8, text: String },
    /// Ordinary prose.
    Paragraph(String),
    /// Somebody else's words, set in from the margin.
    Quote(String),
    /// Something whose line breaks and spaces are the point: a poem, a
    /// listing, an address. Never re-wrapped.
    Preformatted(String),
    /// One item of a list.
    ///
    /// Its mark, a bullet or its number, leads the text, written there by
    /// whatever read the list. A mark was once left to be worked out when the
    /// item was drawn, and nothing ever drew one: every list in every book
    /// came out as bare lines, and a numbered procedure lost its numbers. In
    /// the text it is found by a search, copied with the item and counted in
    /// its length like any other character, and [`item_mark_len`] says where
    /// it ends for whoever sets the words after it in line with each other.
    ///
    /// `depth` is how many lists the item sits inside, from one. A contents
    /// page is three lists deep and reads as nothing but a column of titles
    /// with the nesting thrown away.
    Item {
        ordered: bool,
        text: String,
        depth: u8,
    },
    /// Text belonging to the illustration immediately before it.
    Caption(String),
    /// A picture the book set into its text.
    ///
    /// Carried as the name it was stored under rather than as pixels, because
    /// a block is copied and compared all over this crate and an illustrated
    /// book is twenty-five megabytes of them. The bytes live once, in
    /// [`Document::images`], and this says which.
    Picture {
        /// The key into [`Document::images`].
        name: String,
        /// What the book says the picture shows.
        ///
        /// Kept even when the picture is drawn: it is what a reader gets when
        /// the image will not decode, and on a panel that cannot show colour
        /// a caption is often the more useful of the two.
        alt: String,
        /// Whether this is an illustration rather than a piece of the text.
        ///
        /// An illustration is a thing set into the page, and a reader gets a
        /// rule around it so that a pale sky is not mistaken for the margin.
        /// A formula set on its own line is not an illustration of the text,
        /// it *is* the text, drawn rather than written, and a box around it
        /// would read as oddly as a box around a sentence.
        illustration: bool,
    },
    /// One row of a table.
    ///
    /// A table is a run of these, and the run is the table: there is no
    /// enclosing block, because a document is a flat list and a nested one
    /// would have to be paginated, searched and highlighted through a second
    /// shape. Consecutive rows are laid out together, so the columns of a
    /// table line up without any block having to own the whole of it.
    ///
    /// Cells were previously joined into one paragraph with an em dash
    /// between them, which reads as a sentence made of fragments and loses
    /// the one thing a table is for: knowing which value belongs to which
    /// column.
    Row {
        /// Whether the row was written with `th` rather than `td`, and so
        /// names the columns rather than filling them.
        header: bool,
        /// Left to right, as written. Empty cells are kept: a gap in a table
        /// is where the alignment of everything after it comes from.
        cells: Vec<String>,
    },
    /// A break between parts with no words on it.
    Rule,
    /// Where one file of a book ends and the next begins.
    ///
    /// Kept because an EPUB's chapters are separate files and a reader who
    /// asks for the next chapter means the next file, even when the author
    /// never wrote a heading at the top of it.
    Break,
}

/// The deepest a list item is set. A list nested further than this is drawn
/// at this depth: every level costs a column of the page, and a sixth level
/// on a six-inch panel leaves its words a few characters to a line.
pub const MAX_LIST_DEPTH: u8 = 5;

/// How many bytes at the start of a list item's text are its mark: a bullet
/// or a number, and the space after it. Zero for an item with none.
///
/// What is asked by whatever hangs an item's mark out to the left of its
/// words. A number written by the book's own generator, `1)` or `iv.`-less
/// `12.`, counts as much as one written here, because it reads as one.
#[must_use]
pub fn item_mark_len(text: &str) -> usize {
    // A task's box is its mark: "[x] done" has no bullet beside it.
    if text.starts_with("[x] ") || text.starts_with("[ ] ") {
        return 4;
    }
    // A label a paper gives its hypotheses: "(ii) ", "(H2) ".
    if let Some((label, _)) = text
        .strip_prefix('(')
        .and_then(|rest| rest.split_once(") "))
    {
        if (1..=5).contains(&label.len()) && label.bytes().all(|b| b.is_ascii_alphanumeric()) {
            return label.len() + 3;
        }
    }
    let mut characters = text.char_indices();
    let Some((_, first)) = characters.next() else {
        return 0;
    };
    let after_mark = if matches!(first, '\u{2022}' | '\u{25e6}' | '\u{2013}') {
        first.len_utf8()
    } else if first.is_ascii_digit() {
        let digits = text.bytes().take_while(u8::is_ascii_digit).count();
        match text.as_bytes().get(digits) {
            Some(b'.' | b')') if digits <= 9 => digits + 1,
            _ => return 0,
        }
    } else {
        return 0;
    };
    match text.as_bytes().get(after_mark) {
        Some(b' ') => after_mark + 1,
        _ => 0,
    }
}

/// A local lookup key. Runs stay copyable without copying a family name
/// for every change of emphasis. Keys never cross the protocol boundary.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Ord, PartialOrd)]
pub struct FamilyKey(u64);

impl FamilyKey {
    #[must_use]
    pub fn of(family: &str) -> Self {
        use std::hash::{DefaultHasher, Hasher};
        let mut key = DefaultHasher::new();
        for byte in family.bytes() {
            key.write_u8(byte.to_ascii_lowercase());
        }
        Self(key.finish())
    }
}

/// Inline emphasis retained from HTML/XHTML instead of flattened away.
#[allow(clippy::struct_excessive_bools)]
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct InlineStyle {
    /// Index of the pronunciation for this base run in its block.
    pub ruby: Option<u16>,
    pub family: Option<FamilyKey>,
    pub strikethrough: bool,
    pub task: Option<bool>,
    pub strong: bool,
    pub small_caps: bool,
    pub code: bool,
    pub emphasis: bool,
    pub underline: bool,
    pub superscript: bool,
    pub subscript: bool,
}

/// What a typeset formula's picture is named in [`Document::images`].
///
/// A formula is drawn at a fixed [`FORMULA_PICTURE_EM`] pixels to the em so
/// that it has detail to spare, and set on the page at the size of the text
/// it belongs to. An application has to be able to tell one apart from an
/// illustration to size it that way, and the name is how.
pub const FORMULA_PICTURE_PREFIX: &str = "formula:";

/// Locally embedded diagrams never name network resources.
pub const DIAGRAM_PREFIX: &str = "diagram:";

/// The pixels to the em a formula's picture was drawn at.
pub const FORMULA_PICTURE_EM: u32 = 48;

/// Maximum distinct expressions named in a document. The reader keeps
/// their sources separately from the bounded cache of decoded pixels.
pub const MAX_FORMULA_PICTURES: usize = 2_048;

/// The same, for the renderer, which measures type in fractions of a pixel.
#[cfg(feature = "raster")]
const FORMULA_PICTURE_EM_F32: f32 = 48.0;

/// Typesets one formula, given the LaTeX [`Document::formulae`] kept for it.
///
/// Separated from parsing because of what it costs: 4.7 ms on a Clara BW, and
/// a paper is hundreds of formulae. Called from whatever is drawing the
/// document, a few at a time, so that no single callback spends more than the
/// runtime allows one.
///
/// Returns `None` when the source will not parse or will not draw. There is
/// no half-drawn formula, and no need for one: the written form of it is
/// already in the text, so a formula that never draws simply reads.
#[cfg(feature = "raster")]
#[must_use]
pub fn draw_formula(latex: &str) -> Option<Vec<u8>> {
    kobo_html::math::raster(latex, FORMULA_PICTURE_EM_F32)
}

#[cfg(feature = "raster")]
pub use kobo_html::math::{Line as FormulaLine, Room as FormulaRoom};

/// Typesets one formula at exactly the size and place `room` describes.
///
/// [`draw_formula`] is for somebody who does not know yet how large the page
/// will want it. A reader with the page in front of it does know, and a
/// formula drawn at its own size keeps strokes as black as the letters it
/// stands between.
#[cfg(feature = "raster")]
#[must_use]
pub fn draw_formula_in(latex: &str, room: &FormulaRoom) -> Option<Vec<u8>> {
    kobo_html::math::raster_in(latex, room)
}

/// How big a formula's picture should be drawn, for a given reading em.
///
/// The picture was typeset at [`FORMULA_PICTURE_EM`] pixels to the em, so it
/// is already in the units type is measured in: setting it beside text of a
/// given em is a matter of scaling by the ratio of the two. The em rather
/// than the line height, because the line height is the em plus the space a
/// reader wants between lines, and a formula scaled to that comes out a fifth
/// larger than the letters either side of it.
#[must_use]
pub fn formula_size(source: (u32, u32), em: u32) -> (u32, u32) {
    let scaled = |side: u32| {
        (side.saturating_mul(em.max(1)))
            .div_ceil(FORMULA_PICTURE_EM)
            .max(1)
    };
    (scaled(source.0), scaled(source.1))
}

/// One styled run inside a block of prose.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct InlineSpan {
    pub text: String,
    pub style: InlineStyle,
    /// The typeset picture to draw over this run, keyed into
    /// [`Document::images`], when the run is a formula.
    ///
    /// Mathematics does not survive being written out in a line: a fraction
    /// stacks and an index sits above its letter, and neither is a sequence
    /// of characters. So `text` holds the best linear reading of the formula
    /// -- which is what a search matches and what a reader without the
    /// picture gets -- and this says what to draw over it instead.
    pub formula: Option<String>,
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum TextAlignment {
    #[default]
    Start,
    Center,
    End,
    Justify,
}

/// Where the publisher permits a word to break.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Hyphens {
    #[default]
    Auto,
    Manual,
    None,
}

/// The first and last base markers survive whitespace folding and inline styling.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct RubyAnchor {
    pub first: u16,
    pub last: u16,
    pub under: bool,
}

/// Safe publisher styling that affects one reflowable block.
// Four independent facts about a block, any of which may be true with any
// other: where the page breaks round it, and how it is set.
#[allow(clippy::struct_excessive_bools)]
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct BlockStyle {
    /// Vertical progression, true for right-to-left columns.
    pub vertical: Option<bool>,
    pub upright: bool,
    pub ruby_under: bool,
    pub readings: Vec<String>,
    pub ruby_anchors: Vec<RubyAnchor>,
    /// The language named by a fenced code block.
    pub code_language: Option<String>,
    /// Closest language tag, falling back to publication metadata.
    pub language: Option<String>,
    /// None asks the typesetter to infer direction from the text.
    pub right_to_left: Option<bool>,
    pub hyphens: Hyphens,
    pub alignment: TextAlignment,
    pub authored_alignment: bool,
    pub contents_entry: bool,
    pub initial_lines: u8,
    /// Percent of the selected face's natural line height.
    pub line_height_percent: u16,
    /// Before/after spacing in hundredths of an em.
    pub margin_before_em: u16,
    pub margin_after_em: u16,
    pub first_line_indent_em: i16,
    pub font_family: Option<String>,
    /// Minimum lines below and above a split, inherited from the container.
    pub widows: u8,
    pub orphans: u8,
    pub avoid_inside: bool,
    pub keep_next: bool,
    pub keep_previous: bool,
    pub page_break_before: bool,
    pub page_break_after: bool,
    /// The block is small print: a paragraph the document set wholly in
    /// `<small>`, which is how a page writes a credit, a dateline or a note
    /// of where something came from. Set smaller and quieter than the text,
    /// so that it is not read as a sentence of it.
    pub small_print: bool,
    /// The block is a listing: its columns line up only in a face whose
    /// characters are all one width. A poem keeps its lines too, but is set
    /// in the face of the text, so the two cannot be told apart by the kind
    /// of block alone.
    pub fixed_pitch: bool,
}

impl Default for BlockStyle {
    fn default() -> Self {
        Self {
            vertical: None,
            upright: false,
            ruby_under: false,
            readings: Vec::new(),
            ruby_anchors: Vec::new(),
            alignment: TextAlignment::Start,
            language: None,
            right_to_left: None,
            hyphens: Hyphens::Auto,
            authored_alignment: false,
            contents_entry: false,
            initial_lines: 0,
            line_height_percent: 100,
            margin_before_em: 0,
            margin_after_em: 0,
            first_line_indent_em: 0,
            font_family: None,
            widows: 2,
            orphans: 2,
            avoid_inside: false,
            keep_next: false,
            keep_previous: false,
            page_break_before: false,
            page_break_after: false,
            small_print: false,
            code_language: None,
            fixed_pitch: false,
        }
    }
}

/// Structure and publisher styling retained for a text block.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct RichBlock {
    pub spans: Vec<InlineSpan>,
    pub style: BlockStyle,
}

impl Block {
    /// The words in this block, if it has any.
    #[must_use]
    pub fn text(&self) -> Option<&str> {
        match self {
            Self::Heading { text, .. }
            | Self::Paragraph(text)
            | Self::Quote(text)
            | Self::Preformatted(text)
            | Self::Item { text, .. }
            | Self::Caption(text) => Some(text),
            // A picture's description is not the words of the book: returning
            // it here would put a caption into a search, a highlight and the
            // count of what a page holds, all of which are about prose.
            //
            // A row has words but no single string of them: joining the cells
            // to answer this is exactly the flattening this block exists to
            // stop. What a row reads as is [`Block::row_text`], which the
            // things that genuinely want prose ask for by name.
            Self::Picture { .. } | Self::Rule | Self::Break | Self::Row { .. } => None,
        }
    }

    /// A row read out as one line, for the things that can only take one.
    ///
    /// Search and the word count want the words; they do not want the
    /// columns. The cells are joined with a space rather than with a mark, so
    /// that a phrase which happens to straddle two cells is still found.
    #[must_use]
    pub fn row_text(&self) -> Option<String> {
        let Self::Row { cells, .. } = self else {
            return None;
        };
        Some(
            cells
                .iter()
                .filter(|cell| !cell.trim().is_empty())
                .map(String::as_str)
                .collect::<Vec<_>>()
                .join(" "),
        )
    }

    /// Whether this block is where a reader would say a chapter starts.
    #[must_use]
    pub fn starts_a_part(&self) -> bool {
        matches!(self, Self::Heading { level: 1 | 2, .. } | Self::Break)
    }
}

/// Something to read, and what is known about it.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct Document {
    /// Spine placement of pre-paginated leaves by block index.
    pub spreads: BTreeMap<usize, epub::Spread>,
    /// The default when a continuous prose book can use facing columns.
    pub reflow_spread: Option<epub::SpreadPolicy>,
    /// Effective policy at each spine boundary, including item overrides.
    pub spine_policies: BTreeMap<usize, epub::SpreadPolicy>,
    /// Explicit placement at an item boundary, before pagination.
    pub spine_sides: BTreeMap<usize, epub::PageSide>,
    /// Reflowable EPUB pages use book margins and default to justified prose.
    pub is_epub: bool,
    /// Physical page progression is independent of the language of the text.
    pub right_to_left: Option<bool>,
    /// Standalone text and Markdown share the reading shelf and book gutters.
    pub is_text_book: bool,
    /// Cell-local runs and alignment, indexed by the row's block number.
    pub table_styles: BTreeMap<usize, Vec<RichBlock>>,
    /// A short, standalone title leaf in the spine. The original blocks and
    /// their anchors stay addressable, including a separately named subtitle.
    pub title_page: Option<std::ops::Range<usize>>,
    /// EPUB 3 title explicitly refined as a subtitle.
    pub subtitle: Option<String>,
    /// From the file itself, never from its name. A title guessed from a
    /// filename is wrong often enough to be worse than nothing.
    pub title: Option<String>,
    pub author: Option<String>,
    /// The language the book says its text is in, as a tag such as `en-GB`,
    /// when it says. Read for the breaking of long words, which follows a
    /// language's own rules and is wrong when applied to any other.
    pub language: Option<String>,
    pub blocks: Vec<Block>,
    /// Whether something was left out because a limit was reached.
    ///
    /// Carried rather than swallowed so the Reader can say so. A book that
    /// silently stops two thirds of the way through looks like a book that
    /// ends abruptly, and the reader has no way to tell the difference.
    pub truncated: bool,
    /// The book's own table of contents, when it published one.
    ///
    /// Empty for a format that has no such thing, and for an EPUB whose
    /// contents could not be matched to anything in the spine. [`parts`] is
    /// the fallback and is always available, but it is a guess assembled from
    /// headings and file seams: it cannot tell a preface from chapter one, and
    /// it names a part after whatever heading happens to open it. A book that
    /// states its own contents is stating what its author called each part and
    /// in what order, which is not something to re-derive when it was given.
    ///
    /// [`parts`]: Document::parts
    pub contents: Vec<Contents>,
    /// Publisher navigation, kept separate from chapter boundaries.
    pub landmarks: Vec<Contents>,
    pub print_pages: Vec<Contents>,
    /// Linked nonlinear XHTML, deliberately outside normal page turns.
    pub auxiliary: BTreeMap<String, Document>,
    /// Every named place in the book, and the block it names.
    ///
    /// A fragment is how one part of a book points at another: a table of
    /// contents entry, a footnote marker, a cross-reference. Gutenberg's
    /// EPUBs make this unavoidable rather than a nicety -- they put a whole
    /// novel's chapters in one file and tell them apart only by fragment, so
    /// a reader that resolves an href to a file lands every chapter of Pride
    /// and Prejudice on the same page.
    ///
    /// Keyed as the target is written after resolution, which for an EPUB is
    /// the archive name and the fragment together, because the same `id` is
    /// used in every file of most books.
    pub anchors: BTreeMap<String, usize>,
    /// The pictures the book set into its text, as they were stored.
    ///
    /// Undecoded on purpose. Turning bytes into pixels costs memory this
    /// device has to share with the reader it is pretending not to be, so the
    /// decision of how many to decode, and when, belongs to whatever is
    /// drawing them rather than to the parser. A book of four hundred
    /// engravings should not cost four hundred decodes to open.
    pub images: BTreeMap<String, Vec<u8>>,
    /// Local bitmap layers shared by fixed XHTML pages. Decoded by the
    /// vector renderer only when it draws the page.
    pub plate_art: BTreeMap<String, std::sync::Arc<Vec<u8>>>,
    /// The LaTeX behind each formula the text refers to, keyed as its picture
    /// is keyed in [`images`].
    ///
    /// Source rather than a picture, for the same reason the pictures above
    /// arrive undecoded: typesetting one costs 4.7 ms on a Clara BW and a
    /// paper carries hundreds of them, so a parser that drew them would spend
    /// the whole of a lifecycle callback -- and several more after it --
    /// before the first page could be shown. What the parser can afford is to
    /// say which formula is which and what it says, and to leave the drawing
    /// to whatever owns a clock and a picture queue.
    ///
    /// A name here and not in [`images`] is a formula nothing has drawn yet,
    /// or one nothing will. Either way the page reads: the written form of
    /// every formula stays in the text it belongs to, and the picture is laid
    /// over those words rather than in place of them.
    ///
    /// [`images`]: Document::images
    pub formulae: BTreeMap<String, String>,
    /// TeX reconstructed from presentation `MathML` for expressions whose
    /// author macros may not be available on the reader.
    pub presented_formulae: BTreeMap<String, String>,
    /// Outline fonts embedded by the publisher, keyed by their resolved
    /// archive name.
    ///
    /// Kept as bounded, undecoded bytes for the same reason pictures are: the
    /// document parser has no panel and no glyph cache, while the reader can
    /// choose one face and hand it to the runtime only when publisher styling
    /// is enabled. WOFF/WOFF2 assets are retained for diagnostics but only
    /// OpenType/TrueType faces are currently usable by the rasterizer.
    pub fonts: BTreeMap<String, EmbeddedFont>,
    /// Rich XHTML representation for blocks that carried inline/CSS styling.
    /// Blocks absent from the map use their ordinary semantic presentation.
    pub rich: BTreeMap<usize, RichBlock>,
    /// The links the book makes from one part of itself to another.
    ///
    /// A footnote marker, an endnote's way back, a cross-reference: all of
    /// them were flattened to plain text, so the words stayed and the going
    /// there did not. Kept in reading order.
    pub links: Vec<Link>,
    /// Where an EPUB points outside itself, to a page on the web.
    ///
    /// Apart from `links`, because a book is mostly read where nothing can be
    /// fetched, and one full of citations would be full of underlined words
    /// that leave it. Whoever opens the book says whether these are offered.
    pub outside: Vec<Link>,
}

/// One font declared by an EPUB package.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct EmbeddedFont {
    pub italic: bool,
    pub bold: bool,
    /// MIME type from the package manifest, when it supplied one.
    pub media_type: String,
    /// Family named by the publisher's `@font-face`, when one refers to this
    /// asset. This lets the reader choose the face the book actually asks for
    /// instead of whichever font filename sorts first.
    pub family: Option<String>,
    /// The bounded font bytes exactly as stored in the EPUB.
    pub bytes: Vec<u8>,
}

/// Somewhere the book points, and the words it points from.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct Link {
    /// The block the words sit in, as an index into [`Document::blocks`].
    pub block: usize,
    pub text: String,
    /// Where in the block's text the words begin, in bytes, for a format that
    /// says. The same words are often in a paragraph twice with only one of
    /// them a link, and a note's mark is a figure that any number may hold.
    pub at: Option<usize>,
    /// What it points at, in the same spelling [`Document::anchors`] uses.
    ///
    /// A target that is not in the anchors is one this book cannot reach: a
    /// link out to the web, or into a file the reading order left out. Kept
    /// rather than dropped, so a reader can be told the difference between a
    /// link that goes nowhere and a link that was never there.
    pub target: String,
}

impl Document {
    fn text_book(mut self) -> Self {
        self.is_text_book = true;
        let headings = self
            .blocks
            .iter()
            .enumerate()
            .filter_map(|(block, item)| match item {
                Block::Heading { level, text } => Some(Contents {
                    block,
                    title: text.clone(),
                    depth: level.saturating_sub(1),
                }),
                _ => None,
            })
            .take(2048)
            .collect::<Vec<_>>();
        if matches!(
            self.blocks.as_slice(),
            [
                Block::Heading { level: 1, .. },
                Block::Heading { level: 1, .. },
                ..
            ]
        ) {
            self.title_page = Some(0..1);
        }
        if headings.len() > 1 {
            self.contents = headings;
        }
        self
    }

    /// Where a link goes, when it goes somewhere in this book.
    #[must_use]
    pub fn destination(&self, link: &Link) -> Option<usize> {
        let target = if self.is_text_book {
            link.target.strip_prefix('#').unwrap_or(&link.target)
        } else {
            &link.target
        };
        self.anchors.get(target).copied()
    }
}

/// One line of a book's own table of contents.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct Contents {
    pub title: String,
    /// Where it starts, as an index into [`Document::blocks`].
    ///
    /// Resolved when the book is read rather than followed later, because the
    /// href it came from is relative to the file it was written in and that
    /// file is inside an archive nobody keeps open. An entry whose target is
    /// not in the reading order is dropped rather than pointed somewhere else.
    pub block: usize,
    /// How deep this entry sits, zero for a top-level part.
    ///
    /// Kept so a contents screen can indent rather than present a flat list of
    /// two hundred sections, which is what a book with numbered subsections
    /// looks like when the nesting is thrown away.
    pub depth: u8,
}

impl Document {
    /// Where each part of the document starts, as indices into `blocks`.
    ///
    /// The first entry is always zero, even when the document opens with
    /// prose: everything belongs to some part, and a book whose first chapter
    /// has no heading would otherwise have a stretch at the front that "next
    /// chapter" could never reach.
    #[must_use]
    pub fn parts(&self) -> Vec<usize> {
        let mut parts = vec![0];
        for (index, block) in self.blocks.iter().enumerate().skip(1) {
            // A run of boundary blocks is one boundary. An EPUB chapter is a
            // file whose first element is its heading, so every seam in a book
            // is a `Break` immediately followed by a `Heading`; counting both
            // gives twice as many chapters as the book has, half of them one
            // block long.
            if block.starts_a_part() && !self.blocks[index - 1].starts_a_part() {
                parts.push(index);
            }
        }
        parts
    }

    /// The heading a part is known by, when it has one.
    #[must_use]
    pub fn part_title(&self, start: usize) -> Option<&str> {
        // A `Break` carries no words, so the name of that part is whatever
        // heading follows it, but only immediately, and only after a break.
        // Looking ahead unconditionally would give the unnamed stretch at the
        // front of a book the name of the chapter that follows it, which is
        // the one part that genuinely has no name.
        let at = match self.blocks.get(start)? {
            Block::Heading { text, .. } => return Some(text.as_str()),
            Block::Break => start + 1,
            _ => return None,
        };
        match self.blocks.get(at)? {
            Block::Heading { text, .. } => Some(text.as_str()),
            _ => None,
        }
    }
}

/// Collects blocks while keeping every limit in one place.
///
/// Each parser would otherwise have to remember to check three ceilings on
/// every push, and the one that forgot would be the one pointed at a hostile
/// file.
pub(crate) struct Builder {
    document: Document,
    text_used: usize,
    /// Whether a `\n` in prose is a line the author broke.
    ///
    /// In plain text and Markdown it is the file's hard wrap and folds into a
    /// space. HTML says where a line ends with `<br>`, and its parser hands
    /// that over as the only `\n` left in the block.
    line_breaks: bool,
}

impl Builder {
    pub(crate) fn new() -> Self {
        Self {
            document: Document::default(),
            text_used: 0,
            line_breaks: false,
        }
    }

    /// A builder for markup, where the only `\n` in prose is a `<br>`.
    ///
    /// An EPUB goes through two of these, the chapter's and then the book's,
    /// so the second has to keep what the first kept: a builder that folded
    /// the breaks back into spaces would undo every poem on the way in.
    pub(crate) fn keeping_line_breaks() -> Self {
        Self {
            line_breaks: true,
            ..Self::new()
        }
    }

    /// How many blocks have been kept so far.
    ///
    /// Asked while a book is being assembled, so that a format which knows
    /// where its own parts begin can record the position of each one as it
    /// goes. Counting afterwards would not do: blocks are dropped on the way
    /// in, so the number of blocks pushed and the number kept are different.
    pub(crate) fn len(&self) -> usize {
        self.document.blocks.len()
    }

    /// Records the book's own table of contents.
    pub(crate) fn set_contents(&mut self, contents: Vec<Contents>) {
        self.document.contents = contents;
    }

    /// Notes that a named place in the document starts here.
    ///
    /// Recorded against the block that is about to be pushed rather than the
    /// one just finished, because an `id` sits on the element whose words
    /// follow it. The first use of a name wins: a book that reuses one has
    /// already made it ambiguous, and picking the first keeps a link pointing
    /// backwards rather than to wherever the name was last repeated.
    pub(crate) fn mark_anchor(&mut self, id: &str) {
        if id.is_empty() || self.document.anchors.len() >= MAX_ANCHORS {
            return;
        }
        let at = self.document.blocks.len();
        self.document.anchors.entry(id.to_owned()).or_insert(at);
    }

    /// The blocks kept so far, for a format that needs to look at what it has
    /// assembled before it can say what else the book needs.
    pub(crate) fn blocks(&self) -> &[Block] {
        &self.document.blocks
    }

    /// Notes a link from the block being assembled.
    ///
    /// Recorded against the block it will become, the same way an anchor is,
    /// because the words of a link are part of a paragraph that has not been
    /// pushed yet. `before` is what that paragraph says up to the link.
    pub(crate) fn record_link(&mut self, before: &str, text: &str, target: &str) {
        let start = collapse(before).len();
        let spaced = before.ends_with(char::is_whitespace) || text.starts_with(char::is_whitespace);
        let at = start + usize::from(start > 0 && spaced);
        let text = collapse(text);
        if text.is_empty() || target.trim().is_empty() || self.document.links.len() >= MAX_LINKS {
            return;
        }
        self.document.links.push(Link {
            block: self.document.blocks.len(),
            text,
            at: Some(at),
            target: target.to_owned(),
        });
    }

    /// Replaces the links, once a caller has resolved their targets.
    pub(crate) fn set_links(&mut self, links: Vec<Link>) {
        self.document.links = links;
    }

    /// Records the links that leave the book for the web.
    pub(crate) fn set_outside(&mut self, links: Vec<Link>) {
        self.document.outside = links;
    }

    /// Records the pictures the book refers to.
    pub(crate) fn set_images(&mut self, images: BTreeMap<String, Vec<u8>>) {
        self.document.images = images;
    }

    /// Records publisher fonts that passed the EPUB resource bounds.
    pub(crate) fn set_fonts(&mut self, fonts: BTreeMap<String, EmbeddedFont>) {
        self.document.fonts = fonts;
    }

    /// Replaces the anchors, once a caller has re-keyed them.
    pub(crate) fn set_anchors(&mut self, anchors: BTreeMap<String, usize>) {
        self.document.anchors = anchors;
    }

    /// Adds a block, trimming its text and dropping it if it says nothing.
    ///
    /// Blank blocks are dropped here rather than by each parser because every
    /// format produces them: a text file with three blank lines between
    /// paragraphs, a Markdown heading that is only hashes, an HTML `<p></p>`
    /// left behind by an editor.
    pub(crate) fn push(&mut self, block: Block) {
        let block = match block {
            Block::Preformatted(text) => {
                // Not trimmed on the inside, because the spaces are what it is
                // for. Only the blank lines around it go. Not trimmed on the
                // inside and not re-wrapped, but control characters still go:
                // a `\u{7}` has no drawing, and leaving one in makes every
                // renderer downstream decide what a bell looks like. Tabs and
                // newlines stay, they are the reason this block is
                // preformatted.
                let text: String = text
                    .trim_matches('\n')
                    .chars()
                    .filter(|c| *c == '\n' || *c == '\t' || !c.is_control())
                    .collect();
                if text.trim().is_empty() {
                    return;
                }
                Block::Preformatted(self.fit(text))
            }
            // A picture carries no words to trim and no ceiling to fit it to,
            // and an empty name is a picture nobody can find, so it is the one
            // block kept or dropped on its own terms.
            Block::Picture { ref name, .. } => {
                if name.trim().is_empty() {
                    return;
                }
                block
            }
            // A row is normalised cell by cell, because the thing that has
            // to be bounded is the row's width in columns as well as its
            // length in characters. A row of nothing but blanks is a spacer
            // somebody drew with a table and is not kept.
            Block::Row { header, cells } => {
                let mut kept: Vec<String> = cells
                    .into_iter()
                    .take(MAX_ROW_CELLS)
                    .map(|cell| self.fit(collapse(&cell)))
                    .collect();
                while matches!(kept.last(), Some(cell) if cell.is_empty()) {
                    kept.pop();
                }
                if kept.iter().all(String::is_empty) {
                    return;
                }
                Block::Row {
                    header,
                    cells: kept,
                }
            }
            Block::Rule | Block::Break => {
                // Two rules in a row, or a break with nothing between it and
                // the last one, is a seam in the source rather than something
                // to draw twice.
                if matches!(
                    self.document.blocks.last(),
                    None | Some(Block::Rule | Block::Break)
                ) {
                    return;
                }
                block
            }
            other => {
                let Some(text) = other.text() else {
                    return;
                };
                let text = if self.line_breaks {
                    collapse_keeping_lines(text)
                } else {
                    collapse(text)
                };
                if text.is_empty() {
                    return;
                }
                let text = self.fit(text);
                match other {
                    Block::Heading { level, .. } => Block::Heading {
                        level: level.clamp(1, MAX_HEADING_LEVEL),
                        text,
                    },
                    Block::Paragraph(_) => Block::Paragraph(text),
                    Block::Quote(_) => Block::Quote(text),
                    Block::Item { ordered, depth, .. } => Block::Item {
                        ordered,
                        text,
                        depth: depth.clamp(1, MAX_LIST_DEPTH),
                    },
                    Block::Caption(_) => Block::Caption(text),
                    Block::Preformatted(_)
                    | Block::Picture { .. }
                    | Block::Rule
                    | Block::Break
                    | Block::Row { .. } => return,
                }
            }
        };
        if self.document.blocks.len() >= MAX_BLOCKS {
            self.document.truncated = true;
            return;
        }
        self.document.blocks.push(block);
    }

    /// Adds a block while retaining its independently bounded XHTML styling.
    pub(crate) fn push_rich(&mut self, block: Block, mut rich: RichBlock) {
        let at = self.document.blocks.len();
        self.push(block);
        if self.document.blocks.len() == at + 1 && !rich.spans.is_empty() {
            let canonical = self.document.blocks[at].text().unwrap_or_default();
            bound_rich_spans(&mut rich.spans, canonical);
            self.document.rich.insert(at, rich);
        }
    }

    /// Cuts `text` to what is left of the ceilings.
    fn fit(&mut self, mut text: String) -> String {
        if text.len() > MAX_BLOCK_TEXT {
            truncate_to(&mut text, MAX_BLOCK_TEXT);
            self.document.truncated = true;
        }
        let room = MAX_TEXT.saturating_sub(self.text_used);
        if text.len() > room {
            truncate_to(&mut text, room);
            self.document.truncated = true;
        }
        self.text_used += text.len();
        text
    }

    pub(crate) fn set_title(&mut self, title: &str) {
        let title = collapse(title);
        if !title.is_empty() && self.document.title.is_none() {
            self.document.title = Some(title);
        }
    }

    pub(crate) fn set_language(&mut self, language: &str) {
        let language = language.trim();
        if !language.is_empty() && self.document.language.is_none() {
            self.document.language = Some(language.to_owned());
        }
    }

    pub(crate) fn set_author(&mut self, author: &str) {
        let author = collapse(author);
        if !author.is_empty() && self.document.author.is_none() {
            self.document.author = Some(author);
        }
    }

    pub(crate) fn finish(self) -> Document {
        self.finish_part(false)
    }

    pub(crate) fn finish_part(mut self, continues: bool) -> Document {
        let original = self.document.blocks.len();
        // The contents were recorded against the blocks as they arrived, and
        // stripping the licence off the front of a Gutenberg book moves every
        // one of them. Shifting them here rather than resolving them later is
        // what keeps a chapter entry pointing at its own first words instead
        // of somewhere twenty paragraphs along.
        let removed_from_front = strip_boilerplate(&mut self.document.blocks);
        // A document that ends on a rule or a break ends on a mark pointing at
        // nothing.
        while matches!(
            self.document.blocks.last(),
            Some(Block::Rule | Block::Break)
        ) {
            self.document.blocks.pop();
        }
        let kept = self.document.blocks.len();
        self.document.title_page = self.document.title_page.take().and_then(|range| {
            let start = range.start.checked_sub(removed_from_front)?;
            let end = range.end.checked_sub(removed_from_front)?;
            (start < end && end <= kept).then_some(start..end)
        });
        // An entry whose target was inside the licence, or past the end after
        // the trailing marks came off, no longer names anything in the book.
        // It is dropped rather than clamped to the nearest block, because a
        // contents line that silently goes to the wrong chapter is worse than
        // one that is not offered at all.
        for index in [
            &mut self.document.contents,
            &mut self.document.landmarks,
            &mut self.document.print_pages,
        ] {
            index.retain_mut(|entry| {
                let Some(block) = entry.block.checked_sub(removed_from_front) else {
                    return false;
                };
                entry.block = block;
                block < kept
            });
        }
        self.document.anchors = std::mem::take(&mut self.document.anchors)
            .into_iter()
            .filter_map(|(name, at)| {
                let at = at.checked_sub(removed_from_front)?;
                // Split EPUBs can leave the anchor at EOF, immediately
                // before the following file's chapter heading.
                (at < kept || (continues && at == kept && at + removed_from_front == original))
                    .then_some((name, at))
            })
            .collect();
        for links in [&mut self.document.links, &mut self.document.outside] {
            links.retain_mut(|link| {
                let Some(block) = link.block.checked_sub(removed_from_front) else {
                    return false;
                };
                link.block = block;
                block < kept
            });
        }
        self.document.table_styles = std::mem::take(&mut self.document.table_styles)
            .into_iter()
            .filter_map(|(at, cells)| {
                let at = at.checked_sub(removed_from_front)?;
                (at < kept).then_some((at, cells))
            })
            .collect();
        self.document.rich = std::mem::take(&mut self.document.rich)
            .into_iter()
            .filter_map(|(at, rich)| {
                let at = at.checked_sub(removed_from_front)?;
                (at < kept).then_some((at, rich))
            })
            .collect();
        self.document
    }
}

/// Where Project Gutenberg's own text starts and stops.
///
/// The markers have been stable for twenty years. Matched on a prefix because
/// the line carries the book's title, which differs per book, and because some
/// editions write "THIS PROJECT GUTENBERG EBOOK" where others write "THE".
const GUTENBERG_START: &str = "*** START OF TH";
const GUTENBERG_END: &str = "*** END OF TH";

/// Drops the licence a Project Gutenberg book is wrapped in.
///
/// # Why this is here and not in the plain text parser
///
/// It was there, working on the raw file, and it only ever helped the one
/// format. Gutenberg serves the *same book* as EPUB and as HTML, wrapped in
/// the same thirty lines of header and five hundred of footer, and page one of
/// every one of those was a paragraph about redistribution in the United
/// States, identical for every book in the library. Doing it on blocks instead
/// means it works for every format there is and every format there will be,
/// because the markers survive into the blocks whatever parsed them.
///
/// A file with no markers is left exactly as it was. Guessing where somebody
/// else's front matter ends is not something this can do.
/// Removes Project Gutenberg's licence from around the book.
///
/// Returns how many blocks came off the *front*, which is the only part that
/// moves everything after it. Truncating the end removes blocks too, so a
/// caller measuring the length before and against after would count both and
/// shift every recorded position by the size of the licence at the end as
/// well -- which is how a table of contents ends up pointing a chapter or two
/// early in exactly the books that have both markers.
fn strip_boilerplate(blocks: &mut Vec<Block>) -> usize {
    let marked = |block: &Block, marker: &str| {
        block
            .text()
            .is_some_and(|text| text.trim_start().starts_with(marker))
    };
    let mut removed_from_front = 0;
    if let Some(start) = blocks
        .iter()
        .position(|block| marked(block, GUTENBERG_START))
    {
        blocks.drain(..=start);
        removed_from_front = start + 1;
    }
    if let Some(end) = blocks.iter().position(|block| marked(block, GUTENBERG_END)) {
        blocks.truncate(end);
    }
    removed_from_front
}

/// Cuts a string to at most `limit` bytes without splitting a character.
fn bound_rich_spans(spans: &mut Vec<InlineSpan>, canonical: &str) {
    let joined = spans
        .iter()
        .map(|span| span.text.as_str())
        .collect::<String>();
    if !joined.starts_with(canonical) {
        *spans = vec![InlineSpan {
            text: canonical.to_owned(),
            style: InlineStyle::default(),
            formula: None,
        }];
        return;
    }
    let mut left = canonical.len();
    for span in spans.iter_mut() {
        if span.text.len() > left {
            truncate_to(&mut span.text, left);
        }
        left = left.saturating_sub(span.text.len());
    }
    spans.retain(|span| !span.text.is_empty());
    if spans.len() > MAX_RICH_SPANS {
        let tail = spans
            .drain(MAX_RICH_SPANS - 1..)
            .map(|span| span.text)
            .collect::<String>();
        spans.push(InlineSpan {
            text: tail,
            style: InlineStyle::default(),
            formula: None,
        });
    }
}

pub(crate) fn truncate_to(text: &mut String, limit: usize) {
    if text.len() <= limit {
        return;
    }
    let mut at = limit;
    while at > 0 && !text.is_char_boundary(at) {
        at -= 1;
    }
    text.truncate(at);
}

/// Folds every run of whitespace into one space and trims the ends.
///
/// Every format arrives hard-wrapped by something: Gutenberg wraps at seventy
/// columns, HTML is indented by whoever wrote it, Markdown is wrapped by the
/// author's editor. Those line breaks belong to the file, not to the sentence,
/// and honouring them gives a column of ragged short lines on a panel that is
/// already narrow.
#[must_use]
pub fn collapse(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut space = false;
    for character in text.chars() {
        if character.is_whitespace() {
            space = !out.is_empty();
            continue;
        }
        // Control characters are dropped rather than drawn. A renderer handed
        // a `\u{7}` has to decide what a bell looks like, and there is no
        // right answer.
        if character.is_control() {
            continue;
        }
        if space {
            out.push(' ');
            space = false;
        }
        out.push(character);
    }
    out
}

/// [`collapse`], except that a run holding a `\n` becomes that line break.
///
/// For markup, where the only `\n` left in prose is a `<br>`: a poem's lines,
/// a letter's closing and an address all ran together as one sentence when
/// the break was folded into a space. A run of breaks is one break, and one
/// at either end of the block is dropped, because an empty line inside a
/// paragraph is a gap the paginator would have to draw as a line of nothing.
/// It is one byte, like the space it replaces, so a place kept in a block
/// before this still points at the same word.
#[must_use]
pub(crate) fn collapse_keeping_lines(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut gap: Option<char> = None;
    for character in text.chars() {
        if character.is_whitespace() {
            if !out.is_empty() && gap != Some('\n') {
                gap = Some(if character == '\n' { '\n' } else { ' ' });
            }
            continue;
        }
        if character.is_control() {
            continue;
        }
        if let Some(gap) = gap.take() {
            out.push(gap);
        }
        out.push(character);
    }
    out
}

/// Folds every line-ending convention onto `\n`.
///
/// Gutenberg serves CRLF. Without this, a paragraph break that only matches
/// one convention is a paragraph break that usually does not match, and an
/// entire book parses as a single block.
#[must_use]
pub fn normalise_breaks(text: &str) -> String {
    text.replace("\r\n", "\n").replace('\r', "\n")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_bytes_outrank_the_name_they_arrived_under() {
        // Gutenberg serves an EPUB from a URL ending `.txt.utf-8`, and a
        // download saved as `book.epub` is often whatever the server felt like
        // sending.
        assert_eq!(sniff("book.txt", b"PK\x03\x04rest"), Format::Epub);
        assert_eq!(sniff("book.epub", b"Just some prose."), Format::Text);
    }

    #[test]
    fn a_name_decides_when_the_bytes_cannot() {
        assert_eq!(sniff("notes.md", b"# Notes"), Format::Markdown);
        assert_eq!(sniff("page.html", b"<p>hi"), Format::Html);
        assert_eq!(sniff("book.txt", b"words"), Format::Text);
        assert_eq!(sniff("page.html?v=2", b"<p>hi"), Format::Html);
    }

    #[test]
    fn markup_with_no_name_is_still_markup() {
        assert_eq!(sniff("", b"<!DOCTYPE html><html><body>hi"), Format::Html);
        assert_eq!(sniff("", b"Just some prose."), Format::Text);
    }

    #[test]
    fn reading_a_file_of_any_format_yields_the_same_kind_of_thing() {
        assert_eq!(
            read("a.md", b"# Title\n\nWords.")
                .expect("markdown always reads")
                .blocks[1],
            Block::Paragraph("Words.".to_owned())
        );
        assert_eq!(
            read("a.html", b"<p>Words.</p>")
                .expect("html always reads")
                .blocks[0],
            Block::Paragraph("Words.".to_owned())
        );
        assert_eq!(
            read("a.txt", b"Words.").expect("text always reads").blocks[0],
            Block::Paragraph("Words.".to_owned())
        );
    }

    #[test]
    fn gutenbergs_licence_is_stripped_whatever_format_it_arrived_in() {
        // Gutenberg serves the same book as text, as HTML and as EPUB, wrapped
        // in the same licence. Doing this on the raw text of one format left
        // page one of the other two as a paragraph about redistribution in the
        // United States, identical for every book in the library.
        let page = "<p>This eBook is for the use of anyone anywhere.</p>\
                    <p>*** START OF THE PROJECT GUTENBERG EBOOK SOMETHING ***</p>\
                    <p>It began badly.</p>\
                    <p>*** END OF THE PROJECT GUTENBERG EBOOK SOMETHING ***</p>\
                    <p>Redistribution is subject to the terms of the licence.</p>";
        assert_eq!(
            html::parse(page).blocks,
            vec![Block::Paragraph("It began badly.".to_owned())]
        );
    }

    #[test]
    fn a_document_with_no_markers_is_not_cut_about() {
        let page = "<p>One.</p><p>Two.</p>";
        assert_eq!(html::parse(page).blocks.len(), 2);
    }

    #[test]
    fn a_run_of_whitespace_is_one_space() {
        assert_eq!(collapse("  a\n\tb   c  "), "a b c");
        assert_eq!(collapse("\n\n\n"), "");
    }

    #[test]
    fn a_control_character_is_dropped_rather_than_drawn() {
        assert_eq!(collapse("a\u{7}b"), "ab");
    }

    #[test]
    fn every_line_ending_convention_folds_onto_one() {
        assert_eq!(normalise_breaks("a\r\nb\rc\nd"), "a\nb\nc\nd");
    }

    #[test]
    fn a_block_that_says_nothing_is_not_kept() {
        let mut builder = Builder::new();
        builder.push(Block::Paragraph("   \n  ".to_owned()));
        builder.push(Block::Heading {
            level: 1,
            text: String::new(),
        });
        assert!(builder.finish().blocks.is_empty());
    }

    #[test]
    fn a_heading_deeper_than_the_panel_can_show_is_clamped_not_dropped() {
        // An `<h5>` is still where a section starts. Dropping it would lose
        // the boundary; giving it a fifth size nobody can tell from the fourth
        // would be a lie about the hierarchy.
        let mut builder = Builder::new();
        builder.push(Block::Heading {
            level: 9,
            text: "Deep".to_owned(),
        });
        assert_eq!(
            builder.finish().blocks,
            vec![Block::Heading {
                level: MAX_HEADING_LEVEL,
                text: "Deep".to_owned()
            }]
        );
    }

    #[test]
    fn preformatted_text_keeps_the_spaces_that_are_the_point_of_it() {
        let mut builder = Builder::new();
        builder.push(Block::Preformatted(
            "\n    fn main() {\n        ok();\n    }\n".to_owned(),
        ));
        let blocks = builder.finish().blocks;
        let Some(Block::Preformatted(text)) = blocks.first() else {
            panic!("expected preformatted text, got {blocks:?}");
        };
        assert!(
            text.starts_with("    fn main"),
            "the indent was collapsed away: {text:?}"
        );
        assert!(text.contains('\n'), "the line breaks were collapsed away");
    }

    #[test]
    fn a_document_never_ends_on_a_mark_pointing_at_nothing() {
        let mut builder = Builder::new();
        builder.push(Block::Paragraph("Words.".to_owned()));
        builder.push(Block::Rule);
        builder.push(Block::Break);
        assert_eq!(
            builder.finish().blocks,
            vec![Block::Paragraph("Words.".to_owned())]
        );
    }

    #[test]
    fn a_run_of_marks_is_drawn_once() {
        let mut builder = Builder::new();
        builder.push(Block::Rule);
        builder.push(Block::Paragraph("One.".to_owned()));
        builder.push(Block::Rule);
        builder.push(Block::Rule);
        builder.push(Block::Paragraph("Two.".to_owned()));
        assert_eq!(
            builder.finish().blocks,
            vec![
                Block::Paragraph("One.".to_owned()),
                Block::Rule,
                Block::Paragraph("Two.".to_owned()),
            ]
        );
    }

    #[test]
    fn a_paragraph_longer_than_a_block_is_cut_and_says_so() {
        let mut builder = Builder::new();
        builder.push(Block::Paragraph("x".repeat(MAX_BLOCK_TEXT * 2)));
        let document = builder.finish();
        assert!(document.truncated, "the cut was made silently");
        assert_eq!(
            document.blocks[0].text().map(str::len),
            Some(MAX_BLOCK_TEXT)
        );
    }

    #[test]
    fn cutting_never_splits_a_character() {
        let mut text = "é".repeat(100);
        truncate_to(&mut text, 51);
        assert_eq!(text.len(), 50, "a two-byte character was cut in half");
    }

    #[test]
    fn everything_belongs_to_some_part_even_before_the_first_heading() {
        // A book that opens with a preface and only then reaches "Chapter One"
        // would otherwise have a stretch at the front that nothing could
        // navigate to.
        let document = Document {
            blocks: vec![
                Block::Paragraph("A preface.".to_owned()),
                Block::Heading {
                    level: 1,
                    text: "Chapter One".to_owned(),
                },
                Block::Paragraph("It began.".to_owned()),
            ],
            ..Document::default()
        };
        assert_eq!(document.parts(), vec![0, 1]);
        assert_eq!(document.part_title(1), Some("Chapter One"));
        assert_eq!(document.part_title(0), None, "the preface has no name");
    }

    #[test]
    fn a_part_that_begins_with_a_file_break_is_named_by_what_follows_it() {
        // An EPUB chapter is a file, and the heading is the first thing in it.
        let document = Document {
            blocks: vec![
                Block::Paragraph("The end of the last one.".to_owned()),
                Block::Break,
                Block::Heading {
                    level: 1,
                    text: "Chapter Two".to_owned(),
                },
            ],
            ..Document::default()
        };
        // Two boundary blocks in a row, one seam.
        assert_eq!(document.parts(), vec![0, 1]);
        assert_eq!(document.part_title(1), Some("Chapter Two"));
    }

    #[test]
    fn a_heading_well_inside_a_part_does_not_rename_it() {
        let document = Document {
            blocks: vec![
                Block::Break,
                Block::Paragraph("One.".to_owned()),
                Block::Paragraph("Two.".to_owned()),
                Block::Heading {
                    level: 3,
                    text: "A section".to_owned(),
                },
            ],
            ..Document::default()
        };
        assert_eq!(document.part_title(0), None);
    }
}
