//! A book on the panel, and everything a reader does to one.
//!
//! # Why a position is a place in the book and never a page number
//!
//! Page 47 is not a location. Make the type larger and page 47 is somewhere
//! else; the same book on the same device with the same reader is suddenly
//! forty pages further on than it was a moment ago. Every stock reader ever
//! made has had to learn this, and the ones that got it wrong are the ones
//! that lose your place when you change the font.
//!
//! So everything remembered here (where you are, what you marked, what you
//! bookmarked) is a [`Locator`], which is an index into the parsed document.
//! Pages are derived from the document and the current type size, and are
//! thrown away and rebuilt whenever either changes. Changing the type size
//! repaginates and then goes back to the block that was at the top of the
//! page, so the words under your thumb are still there afterwards.
//!
//! # Why this paginates rather than calling `paginate`
//!
//! [`kobo_ui::paginate`] sets everything at body size, because it takes a
//! string and a string has no structure. A book does: a chapter heading is
//! larger, a list item is indented, and each of those is a different height.
//! Measuring them all as body text puts the last lines of a page below the
//! bottom of the panel: the layout engine drops whatever does not fit,
//! silently, and the reader sees a page that stops mid-sentence.
//!
//! # Why a marked paragraph is drawn as a quote
//!
//! A whole paragraph can be marked from a list of the page's paragraphs, which
//! is what a tap can address, and a marked paragraph is set as a depth-one
//! quote, indented, with a rule down the left. That is what a marked passage
//! looks like in a printed book, it needs nothing new from the renderer, and
//! because the paragraph is *paginated* at that depth as well, marking one
//! never pushes the foot of the page off the bottom.
//!
//! # How a run of words is highlighted without a cursor
//!
//! A hold needs no cursor. The panel reports which word was under the finger,
//! whole, so a word can be named without either of its ends being placed by
//! hand. That is enough to ask a dictionary about it, to highlight it and to
//! write a note beside it.
//!
//! A phrase has two ends, and neither needs placing more finely than a word
//! either. Where the application offers sweeps, a finger held on a word until
//! the word takes a wash can then be drawn on across the page, and the wash
//! follows it a word at a time; lifted, the run is kept as one highlight. The
//! runtime draws the wash, because only the runtime hears the finger move,
//! and a wash that arrives a moment late is still plainly under the finger,
//! where a caret placed between two letters would not be.

use std::collections::{BTreeMap, BTreeSet, VecDeque};

use kobo_doc::{Block, Document};
use kobo_sdk::{BannerLevel, Screen, ScreenBuilder};
use kobo_ui::TextScale;
use kobo_ui::{quote_offsets, wrap_text_in, DisplayMetrics, Face, FontSize, Glyph, ProseArea};
use unicode_segmentation::UnicodeSegmentation;

mod columns;
mod copy;
mod find;
mod front;
mod goto;
mod lines;
mod place;
mod word;
pub use lines::{hyphenation_for, LineEnds};

/// Where something is in a book, independent of how the book is set.
///
/// An index into [`Document::blocks`]. Deliberately not a page, not a
/// character offset into a rendering, and not a percentage: those all move
/// when the type size does, and a bookmark that moves is not a bookmark.
pub type Locator = u32;

/// A stable position inside the logical text of one document block.
#[derive(Clone, Copy, Debug, Default, Eq, Ord, PartialEq, PartialOrd)]
pub struct TextPosition {
    pub block: Locator,
    /// UTF-8 byte offset in the canonical block text, always on a grapheme
    /// boundary. It is independent of pages, fonts, margins and orientation.
    pub offset: u32,
}

/// A non-empty logical text range used by highlights, notes and lookups.
#[derive(Clone, Copy, Debug, Default, Eq, Ord, PartialEq, PartialOrd)]
pub struct TextRange {
    pub start: TextPosition,
    pub end: TextPosition,
}

pub type AnnotationId = u64;

/// Owner-authored marginalia attached to a logical text range.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Annotation {
    pub id: AnnotationId,
    pub range: TextRange,
    pub note: Option<String>,
}

pub const MAX_ANNOTATIONS: usize = 2_048;
pub const MAX_NOTE_BYTES: usize = 4_096;

/// The colours highlights take on a colour panel, in turn.
///
/// Light ones only, each a wash checked to keep ink readable over it, and in
/// an order that puts no two alike side by side, so the highlights a reader
/// makes on one page are told apart. Yellow first, because that is the colour
/// a highlighter is.
const HIGHLIGHT_TINTS: [kobo_ui::Accent; 5] = [
    kobo_ui::Accent::Amber,
    kobo_ui::Accent::Blue,
    kobo_ui::Accent::Green,
    kobo_ui::Accent::Red,
    kobo_ui::Accent::Purple,
];

/// The colour of the highlight with this identity, on a colour panel.
///
/// Worked out from the identity rather than kept beside it. A colour written
/// into the reading record would be a line an earlier Books does not write
/// itself, and an earlier Books refuses a record it cannot write back byte for
/// byte, so going back a version would cost a reader every place and mark they
/// have. Identities are handed out in turn, so highlights made one after
/// another come out in different colours all the same.
#[must_use]
pub fn highlight_tint(id: AnnotationId) -> kobo_ui::Accent {
    let turn = id.saturating_sub(1) % HIGHLIGHT_TINTS.len() as u64;
    HIGHLIGHT_TINTS[usize::try_from(turn).unwrap_or(0)]
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum AnnotationFault {
    MissingText,
    Reversed,
    NotGraphemeBoundary,
    TooMany,
    NoteTooLarge,
    NotFound,
}

/// The depth a highlight's rule is set in. One, because a highlight is not a
/// reply to anything, it just needs a margin to put the mark in.
const HIGHLIGHT_DEPTH: u8 = 1;

/// The first heading level set as a subhead; see [`Kind::Subhead`].
const SUBHEAD_LEVEL: u8 = 3;

/// How many of the largest spaces a chapter's name stands down from the top
/// of its page. A printed chapter opens part of the way down too, and it is
/// what tells the eye that something new begins here.
const CHAPTER_DROP: i32 = 2;

/// Whether a piece at the head of a page opens a chapter there.
///
/// A second-level heading does only where the book's own contents point at
/// it. A section that happens to fall at the top of a page is not a chapter,
/// and set down like one it would leave a hole in the reading. The leaf with
/// the book's title on it is set by itself; see [`Reader::title_leaf`].
fn opens_a_chapter(document: &Document, block: Locator, kind: Kind) -> bool {
    let at = index_of(block);
    if !document.is_epub
        || document
            .title_page
            .as_ref()
            .is_some_and(|leaf| leaf.contains(&at))
    {
        return false;
    }
    match kind {
        Kind::Heading(1) => true,
        Kind::Heading(2) => document.contents.iter().any(|entry| entry.block == at),
        _ => false,
    }
}

/// How far the first level of a list stands in from the margin, and how much
/// further each level inside it stands, in hundredths of an em.
///
/// An em and then a little more for each level. A list is read down its left
/// edge, so the step has to be wide enough to see at a glance on a page of
/// entries and no wider: on a six-inch panel the fifth level of a contents
/// page still has most of the line to say what it is.
const LIST_INDENT_EM: u16 = 100;
const LIST_STEP_EM: u16 = 120;

/// The fewest lines of a paragraph worth leaving by itself at a page edge.
///
/// Two: the ordinary widow-and-orphan rule. A single line of a paragraph
/// stranded at the foot or the head of a page reads as something having gone
/// wrong rather than as prose continuing.
const MIN_KEEP_LINES: usize = 2;

fn split_rules(rich: Option<&kobo_doc::RichBlock>) -> (usize, usize, bool) {
    rich.map_or((MIN_KEEP_LINES, MIN_KEEP_LINES, false), |r| {
        (
            usize::from(r.style.orphans.max(1)),
            usize::from(r.style.widows.max(1)),
            r.style.avoid_inside,
        )
    })
}

fn paragraph_take(
    rich: Option<&kobo_doc::RichBlock>,
    fits: usize,
    left: usize,
    fresh_page: bool,
) -> usize {
    if left <= fits {
        return left;
    }
    // On an empty page a taller-than-screen block has to split. Try the
    // publisher's edge counts first, then let the caller force progress.
    let (bottom, top, avoid) = split_rules(rich);
    if (avoid && !fresh_page) || fits < bottom || left < bottom + top {
        0
    } else {
        fits.min(left - top)
    }
}

/// The fewest lines of a section that must share the page with its heading.
///
/// A heading is a promise that something follows it, so a heading alone at the
/// foot of a page breaks the promise: the eye reaches the bottom having been
/// told a new section is starting and finds nothing of it, and the section
/// turns out to begin on the other side of a page turn.
///
/// Every typesetting system has this rule and they broadly agree on the
/// number. TeX hangs a large penalty on a break directly after a heading;
/// CSS calls it `break-after: avoid`; a page layout program calls it "keep
/// with next" and defaults to two or three lines. Two is the smallest number
/// that actually reads as a section having started.
const KEEP_WITH_HEADING: usize = 2;

/// The most pages a book is broken into.
///
/// A ceiling rather than a guess. Pagination allocates per page, and a
/// document that somehow produced millions of them would take the memory of a
/// device with 256 MB for everything.
const MAX_PAGES: usize = 16_384;
const MAX_NAVIGATION_HISTORY: usize = 64;
pub const MAX_SEARCH_RESULTS: usize = 256;

/// How near the foot of the downloaded text a chunk-in-flight is worth saying.
///
/// The reader is told when the next chunk was asked for; this is how close to
/// running out of book it has to be before that fact reaches the foot. It
/// mirrors the caller's own top-up window so the message appears exactly where
/// a page turn would otherwise stall in silence, and nowhere it would just be
/// noise over a book the reader is nowhere near the end of.
const NEAR_END_PAGES: usize = 2;

/// How much the front light moves per tap, out of a hundred.
///
/// Fine enough to find a comfortable level in a few taps, coarse enough that
/// finding it does not take twenty on a panel that flashes at every one.
const LIGHT_STEP: u8 = 10;

/// What the reader is looking at besides the book.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum Chrome {
    /// The book and nothing else. The default, and where a reader spends
    /// essentially all of their time.
    #[default]
    Hidden,
    /// Type size and the mark controls.
    Controls,
    /// The front light, on its own.
    ///
    /// Apart from the type controls rather than inside them: the panel that
    /// carries three sizes, a bookmark, a marking list and the notes covers
    /// most of the page, and a reader setting the brightness is judging it by
    /// the words underneath, which were the first thing hidden.
    Light,
    /// Everything marked in this book, in order, each one a way back to it.
    Highlights,
    /// Where this page points: footnotes, cross-references, notes back.
    Links,
    /// The book's own table of contents, each line a way into it.
    ///
    /// Only reachable for a book that published one. The parts worked out
    /// from headings are a fallback for paging, not something to offer as a
    /// contents list: a reader who opens one wants the chapters the author
    /// named, not every heading in the file.
    Contents,
    /// The paragraphs on this page, to choose one to mark.
    ///
    /// A separate screen, reached by a hold on anything that is not a word,
    /// so a whole paragraph can be marked with a tap rather than by drawing a
    /// finger across all of it.
    Marking,
    /// The word a finger was held on: what a dictionary says of it, and the
    /// ways to keep it.
    Word,
    /// Words picked out on the page, under a small menu of what can be done
    /// with them.
    ///
    /// The page stays where it is and the menu hangs off the words, because
    /// a reader who picked out a sentence is still reading it: a screen of
    /// its own took the sentence away to ask what to do with it.
    Selected,
    /// The field a note beside a highlighted word is typed into.
    Note,
    /// The field the words to find are typed into.
    Find,
    /// Where a link to the web leads, under the words that make it, and a way
    /// to open it.
    Visit,
    /// Where those words are in the book, each place a way to it.
    Found,
    /// The stepper through the book and the digits of a page, for going
    /// somewhere far from here.
    GoTo,
}

/// One piece of one block, as it lands on a page.
///
/// A long paragraph is cut across a page break, so a block can produce several
/// of these. `block` is the same for all of them, which is what lets a mark on
/// a paragraph survive being split.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Piece {
    pub block: Locator,
    pub text: String,
    kind: Kind,
    spans: Vec<kobo_ui::RichTextSpan>,
    /// The runs of this piece that are typeset formulas, as the name of the
    /// picture to draw and the half-open range of `text` it is drawn over.
    ///
    /// The words stay in `text`: they are the written form of the formula,
    /// and they are what a search matches, what a selection copies and what
    /// the reader sees if the picture never arrives.
    formulae: Vec<(usize, usize, String)>,
    presentation: kobo_ui::ParagraphPresentation,
    source_offset: Option<u32>,
    /// The cells of a table row, and what each column of its table wants to
    /// be. Empty for everything that is not a row.
    ///
    /// The widths are measured across the whole table when the first of its
    /// rows is reached, and carried on every row of it, so a table split over
    /// two pages keeps the same columns on both.
    row: Option<(Vec<String>, Vec<u16>)>,
    /// The tallest a picture is drawn on this page, in millimetres, when it
    /// was set smaller than it would otherwise be so as to stay on the page
    /// with the words before it. Nothing for a picture given its full room,
    /// and for everything that is not a picture.
    plate_mm: Option<u16>,
    /// Which half of a reflowable spread holds this fragment.
    right_leaf: Option<bool>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Kind {
    Heading(u8),
    /// A heading of the third level or below.
    ///
    /// The toolkit sets every heading under the first in one size and one
    /// weight, so a section and the subsection inside it were the same line
    /// twice and a reader could not tell which contained which. A heading
    /// this deep is set at the size of the text and in bold, which is how a
    /// printed book sets a run of subheads under a chapter title: the size
    /// says it belongs to the text, and the weight says it is not part of it.
    Subhead,
    Body,
    Marked,
    Quote,
    Preformatted,
    /// A listing: lines kept as written and set in the fixed-pitch face on
    /// a panel of their own, as against verse, which keeps its lines and is
    /// set in the face of the text.
    Listing,
    Item,
    Caption,
    /// Small print: a credit, a dateline, a note of where something came
    /// from. Set as a caption is, smaller and quieter than the text.
    Small,
    /// A picture the book set into its text.
    Picture,
    /// A printed contents entry and its resolved destination.
    Contents(Locator),
    /// One row of a table. Consecutive rows are drawn as one table.
    Row {
        header: bool,
    },
    Rule,
    Break,
}

impl Kind {
    const fn size(self) -> FontSize {
        match self {
            Kind::Heading(level) => FontSize::for_heading_level(level),
            Kind::Caption | Kind::Small => FontSize::Caption,
            _ => FontSize::Body,
        }
    }

    /// Whether a piece is drawn as quiet small type: a caption or small
    /// print. Both are set by the toolkit as a byline is, at its size, in
    /// its tone and with its air, so both are measured as one.
    const fn is_small(self) -> bool {
        matches!(self, Kind::Caption | Kind::Small)
    }

    /// How many rules a piece stands beside. An item of a list stands beside
    /// none: its place is its indent, which is the list's and not a
    /// quotation's.
    const fn depth(self) -> u8 {
        match self {
            Kind::Marked => HIGHLIGHT_DEPTH,
            Kind::Quote => 1,
            _ => 0,
        }
    }

    /// Whether a piece opens a part of the book, at whatever level.
    const fn is_heading(self) -> bool {
        matches!(self, Kind::Heading(_) | Kind::Subhead)
    }

    /// Whether this is something to look at rather than something to read.
    ///
    /// A picture is not here. Furniture takes one line and carries no words,
    /// and a picture takes as much room as it takes.
    const fn is_furniture(self) -> bool {
        matches!(self, Kind::Rule | Kind::Break)
    }
}

/// Everything about one book that has to survive the application closing.
///
/// Small enough for the ordinary key-value store: a position, a type size, a
/// light level, and two sorted sets of block indices. A book with a thousand
/// marks in it is still only a few kilobytes.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Memory {
    /// The block that was at the top of the page.
    pub at: Locator,
    /// How far into `at` the page began, in bytes of the block's text.
    ///
    /// Most pages of a novel open partway through a paragraph, and the block
    /// alone names the page that paragraph started on, so a book closed on
    /// page 87 came back on page 86. Zero is the start of the block, which is
    /// what a jump to a heading or a mark asks for and what a record written
    /// before this was kept reads as.
    pub within: u32,
    pub bookmarks: BTreeSet<Locator>,
    pub highlights: BTreeSet<Locator>,
    /// Version-1 range annotations. The legacy paragraph set above remains a
    /// migration input and is written until the platform annotation service
    /// has shipped to every supported installation.
    pub annotations: BTreeMap<AnnotationId, Annotation>,
    pub next_annotation_id: AnnotationId,
    pub scale: TextScale,
    /// `None` means the reader has never set one here, so the device's own
    /// level is left alone. Zero is a real setting and is not the same thing.
    pub light: Option<u8>,
    /// Whether the bar stays out of the way while reading.
    ///
    /// Off unless asked for, and asked for from the panel rather than guessed
    /// at: the bar is what teaches the middle-column tap, so a reader who has
    /// not yet learned the gesture must not be the one it is taken from.
    ///
    /// Kept here, so it belongs to this book the way the type size does. A
    /// reader who wants a bare page for a novel and the bar for a manual gets
    /// both; a reader who wants it everywhere asks for it once per book. An
    /// application-wide preference would be a better answer to the second
    /// reader and a worse one to the first, and this record is the only
    /// storage the reader itself has.
    pub full_page: bool,
}

impl Default for Memory {
    fn default() -> Self {
        Self {
            at: 0,
            within: 0,
            bookmarks: BTreeSet::new(),
            highlights: BTreeSet::new(),
            annotations: BTreeMap::new(),
            // The page is the whole panel, as on the stock reader: the bar
            // comes back with a touch at the top and goes with the next
            // touch on the page. A reader who wants it pinned asks once.
            full_page: true,
            next_annotation_id: 1,
            scale: TextScale::default(),
            light: None,
        }
    }
}

impl Memory {
    /// Writes this out for [`kobo_sdk::AppStore`].
    ///
    /// A line per field, not a struct dump. It is readable over the shell when
    /// somebody reports having lost their place, it survives a field being
    /// added, and a line that cannot be understood costs one field rather than
    /// the whole record, which matters, because the alternative to a partly
    /// understood record is a book that reopens at page one.
    #[must_use]
    pub fn encode(&self) -> Vec<u8> {
        use std::fmt::Write;
        let mut text = String::new();
        let _ = writeln!(text, "at {}", self.at);
        if self.within > 0 {
            let _ = writeln!(text, "within {}", self.within);
        }
        let _ = writeln!(text, "scale {}", self.scale.wire_value());
        if let Some(light) = self.light {
            let _ = writeln!(text, "light {light}");
        }
        // Written only when it departs from the default, so a book saved
        // before the default changed opens on the whole page too.
        if !self.full_page {
            let _ = writeln!(text, "full 0");
        }
        for bookmark in &self.bookmarks {
            let _ = writeln!(text, "mark {bookmark}");
        }
        for highlight in &self.highlights {
            let _ = writeln!(text, "high {highlight}");
        }
        for annotation in self.annotations.values().take(MAX_ANNOTATIONS) {
            let note = annotation.note.as_deref().unwrap_or_default();
            let _ = writeln!(
                text,
                "ann {} {} {} {} {} {}",
                annotation.id,
                annotation.range.start.block,
                annotation.range.start.offset,
                annotation.range.end.block,
                annotation.range.end.offset,
                hex_encode(note.as_bytes()),
            );
        }
        let _ = writeln!(text, "next-ann {}", self.next_annotation_id.max(1));
        text.into_bytes()
    }

    /// Reads one back. Anything unrecognised is skipped rather than fatal.
    #[must_use]
    pub fn decode(bytes: &[u8]) -> Self {
        let mut memory = Self::default();
        let Ok(text) = std::str::from_utf8(bytes) else {
            return memory;
        };
        for line in text.lines() {
            let Some((field, value)) = line.split_once(' ') else {
                continue;
            };
            match field {
                "at" => memory.at = value.parse().unwrap_or(0),
                "within" => memory.within = value.parse().unwrap_or(0),
                "scale" => {
                    if let Ok(wire) = value.parse::<u8>() {
                        memory.scale = TextScale::from_wire(wire).unwrap_or_default();
                    }
                }
                "light" => memory.light = value.parse().ok(),
                "full" => memory.full_page = value == "1",
                "mark" => {
                    if let Ok(at) = value.parse() {
                        memory.bookmarks.insert(at);
                    }
                }
                "high" => {
                    if let Ok(at) = value.parse() {
                        memory.highlights.insert(at);
                    }
                }
                "ann" if memory.annotations.len() < MAX_ANNOTATIONS => {
                    if let Some(annotation) = decode_annotation(value) {
                        memory.next_annotation_id = memory
                            .next_annotation_id
                            .max(annotation.id.saturating_add(1));
                        memory
                            .annotations
                            .entry(annotation.id)
                            .or_insert(annotation);
                    }
                }
                "next-ann" => {
                    // Never below what the annotations already read require.
                    // A truncated or hand-edited memory file that names a low
                    // identity would otherwise make the next new highlight
                    // collide with an existing one, and creation is
                    // idempotent by identity, so the new highlight would
                    // silently never appear.
                    memory.next_annotation_id = memory
                        .next_annotation_id
                        .max(value.parse().unwrap_or(1))
                        .max(1);
                }
                _ => {}
            }
        }
        memory
    }
}

fn hex_encode(bytes: &[u8]) -> String {
    const DIGITS: &[u8; 16] = b"0123456789abcdef";
    let mut out = String::with_capacity(bytes.len().saturating_mul(2));
    for byte in bytes.iter().take(MAX_NOTE_BYTES) {
        out.push(char::from(DIGITS[usize::from(byte >> 4)]));
        out.push(char::from(DIGITS[usize::from(byte & 0x0f)]));
    }
    out
}

fn hex_decode(value: &str) -> Option<Vec<u8>> {
    if value.len() > MAX_NOTE_BYTES * 2 || value.len() % 2 != 0 {
        return None;
    }
    value
        .as_bytes()
        .chunks_exact(2)
        .map(|pair| {
            let high = char::from(pair[0]).to_digit(16)?;
            let low = char::from(pair[1]).to_digit(16)?;
            u8::try_from((high << 4) | low).ok()
        })
        .collect()
}

fn decode_annotation(value: &str) -> Option<Annotation> {
    let mut fields = value.splitn(6, ' ');
    let id = fields.next()?.parse().ok()?;
    let start_block = fields.next()?.parse().ok()?;
    let start_offset = fields.next()?.parse().ok()?;
    let end_block = fields.next()?.parse().ok()?;
    let end_offset = fields.next()?.parse().ok()?;
    let note = String::from_utf8(hex_decode(fields.next().unwrap_or_default())?).ok()?;
    let range = TextRange {
        start: TextPosition {
            block: start_block,
            offset: start_offset,
        },
        end: TextPosition {
            block: end_block,
            offset: end_offset,
        },
    };
    // A stored range that does not select anything cannot be repaired, and
    // keeping it would hold an identity that a real highlight wants.
    if range.start >= range.end {
        return None;
    }
    Some(Annotation {
        id,
        range,
        note: (!note.is_empty()).then_some(note),
    })
}

fn bounded_note(note: Option<&str>) -> Result<Option<String>, AnnotationFault> {
    let note = note.map(str::trim).filter(|note| !note.is_empty());
    if note.is_some_and(|note| note.len() > MAX_NOTE_BYTES) {
        return Err(AnnotationFault::NoteTooLarge);
    }
    Ok(note.map(str::to_owned))
}

fn is_grapheme_boundary(text: &str, offset: usize) -> bool {
    offset <= text.len()
        && (offset == text.len()
            || text
                .grapheme_indices(true)
                .any(|(boundary, _)| boundary == offset))
}

/// The names a reader answers to.
///
/// Names rather than raw identifiers, because [`kobo_sdk::ActionId`] is a hash
/// and an application that compared the wrong two would find out at a reader's
/// expense rather than at a compiler's.
pub mod action {
    pub const FORWARD: &str = "reader-forward";
    pub const BACK: &str = "reader-back";
    /// Switch between EPUB navigation and type controls.
    pub const APPEARANCE: &str = "reader-appearance";
    /// Shows the controls, or puts them away again.
    pub const CONTROLS: &str = kobo_ui::PageTurns::READER_CONTROLS;
    /// Puts away whatever is over the page and goes back to reading.
    pub const BOOK: &str = "reader-book";
    /// Shows the front light on its own, or puts it away again.
    pub const LIGHT: &str = kobo_ui::PageTurns::READER_LIGHT;
    /// One per type size, suffixed with its step: 0 standard, 2 largest.
    pub const SIZE: &str = "reader-size-";
    pub const CLOSE: &str = kobo_ui::PageTurns::READER_CLOSE;
    pub const LARGER: &str = "reader-larger";
    pub const SMALLER: &str = "reader-smaller";
    pub const BRIGHTER: &str = "reader-brighter";
    pub const DIMMER: &str = "reader-dimmer";
    pub const BOOKMARK: &str = "reader-bookmark";
    pub const HIGHLIGHTS: &str = "reader-highlights";
    /// Opens the list of paragraphs on this page, to mark one.
    pub const MARKING: &str = "reader-marking";
    /// One per markable paragraph on the page, suffixed with its block index.
    pub const MARK: &str = "reader-mark-";
    /// One per stored mark, suffixed with its block index.
    pub const GO: &str = "reader-go-";
    /// One per bookmark, suffixed with its block index. Goes to the page that
    /// was bookmarked, which is not always where its paragraph starts.
    pub const PLACE: &str = "reader-place-";
    /// Turns the bar away while reading, or asks for it back.
    pub const FULL_PAGE: &str = "reader-full-page";
    /// Opens the book's own table of contents.
    pub const CONTENTS: &str = "reader-contents";
    pub const LANDMARKS: &str = "reader-landmarks";
    pub const PRINT_PAGES: &str = "reader-print-pages";
    pub const SUPPLEMENT: &str = "reader-supplement-";
    /// Opens the links the page being read points at.
    pub const LINKS: &str = "reader-links";
    /// One internal link target, distinct from a TOC/mark jump because it
    /// records an origin that Back can return to.
    pub const LINK: &str = "reader-link-";
    /// One link to the web, suffixed with its address, for an application
    /// that follows them itself. See [`super::Reader::visit`].
    pub const VISIT: &str = "reader-visit-";
    /// Opens the link whose address is being shown.
    pub const OPEN: &str = "reader-open";
    /// Puts the page being read among the owner's books. The application
    /// answers this one itself.
    pub const KEEP: &str = "reader-keep";
    /// Turns a list drawn over the book (the contents, the notes, the links
    /// on a page) back a page.
    pub const LIST_BACK: &str = "reader-list-back";
    /// Turns a list drawn over the book on a page.
    pub const LIST_NEXT: &str = "reader-list-next";
    /// Highlights the word that was held.
    pub const WORD_HIGHLIGHT: &str = "reader-word-highlight";
    /// Takes the highlight off the word that was held.
    pub const WORD_CLEAR: &str = "reader-word-clear";
    /// Opens the field a note on the held word is typed into.
    pub const WORD_NOTE: &str = "reader-word-note";
    /// Turns back to the definition before the one showing.
    pub const WORD_BACK: &str = "reader-word-back";
    /// Turns on to the definition after the one showing.
    pub const WORD_NEXT: &str = "reader-word-next";
    /// What every choice of line ends begins with.
    pub const LINES: &str = "reader-lines-";
    /// Prose set justified or ragged as the book set it.
    pub const LINES_PUBLISHED: &str = "reader-lines-published";
    /// Every paragraph of prose justified.
    pub const LINES_JUSTIFIED: &str = "reader-lines-justified";
    /// Every paragraph of prose ragged at the end edge.
    pub const LINES_RAGGED: &str = "reader-lines-ragged";
    /// A finger held on the page where sweeps are offered. On words it picks
    /// them out; anywhere else it does nothing, because a reader holding a
    /// heading or the margin has not asked for a screen of paragraphs.
    pub const HOLD: &str = "reader-hold";
    /// The words picked out on the page, which the menu over them hangs
    /// from. Tapping them again leaves the menu where it is.
    pub const SELECTED: &str = "reader-selected";
    pub const WORD_MENU: &str = "reader-word-menu";
    pub const WORD_FULL: &str = "reader-word-full";
    /// Ask the dictionaries about a single selected word.
    pub const SELECTED_LOOKUP: &str = "reader-selected-lookup";
    /// Looks for the words picked out everywhere else in the book.
    pub const SELECTED_FIND: &str = "reader-selected-find";
    /// Opens the search of this book: the places last found if there are
    /// any, the field to type in if not.
    pub const FIND: &str = "reader-find";
    /// Opens the field again to look for something else.
    pub const FIND_AGAIN: &str = "reader-find-again";
    /// One per place found, suffixed with its position in the results.
    pub const FOUND: &str = "reader-found-";
    /// Goes back to the page a link, a search or a jump was made from.
    pub const RETURN: &str = "reader-return";
    /// Opens the screen for going to another part of the book.
    pub const GO_TO: &str = "reader-go-to";
    /// Moves the place to go to a tenth of the book back.
    pub const GO_TO_LESS: &str = "reader-go-to-less";
    /// Moves the place to go to a tenth of the book on.
    pub const GO_TO_MORE: &str = "reader-go-to-more";
    /// Goes to the page the go-to screen names.
    pub const GO_TO_GO: &str = "reader-go-to-go";
    /// One per digit of a page number, suffixed with the digit.
    pub const GO_TO_DIGIT: &str = "reader-go-to-digit-";
    /// Takes the last pressed digit off.
    pub const GO_TO_DELETE: &str = "reader-go-to-delete";
    /// Asks for a copy of everything kept in this book, to be received on a
    /// computer. The reader only offers it; whatever owns the store makes it.
    pub const SAVE_COPY: &str = "reader-save-copy";
}

/// One bounded in-book search match.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct SearchHit {
    pub at: Locator,
    /// Byte offset of the match in the block's canonical text, on a character
    /// boundary. Lets a result be navigated to and marked exactly.
    pub offset: u32,
    /// How many bytes of the block the match covers, which is not the length
    /// of what was typed: folding case can change how long a letter is.
    pub length: u32,
    pub excerpt: String,
}

/// What an application still has to do about an action the reader handled.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Outcome {
    /// Nothing here answers that action.
    Elsewhere,
    /// Handled; repaint.
    Repaint,
    /// Handled, and something worth keeping changed. Repaint and save.
    Save,
    /// Handled; repaint, save, and set the front light to this.
    Light(u8),
    /// The reader asked to leave the book.
    Close,
}

/// A book, open.
#[derive(Clone, Debug)]
#[allow(
    clippy::struct_excessive_bools,
    reason = "separate facts about one open book, each read on its own"
)]
pub struct Reader {
    layout: Option<Box<LayoutJob>>,
    document: Document,
    memory: Memory,
    pages: Vec<Vec<Piece>>,
    // Shared by the decode passes for this pagination. Turning a page
    // changes distances, never the table of picture locations.
    picture_index: std::sync::OnceLock<std::sync::Arc<BTreeMap<String, usize>>>,
    page: usize,
    chrome: Chrome,
    index: &'static str,
    supplement: Option<Box<Reader>>,
    appearance: bool,
    /// Which page of the list in front of the book is showing, when one is.
    list_page: usize,
    /// How that list was last cut into pages. Laying out a long contents is
    /// the expensive part of showing it, and without this every turn of the
    /// list laid out all of it twice.
    list_paging: Option<Paging>,
    problem: Option<String>,
    /// How the line in `problem` is drawn. Reaching the last page is news,
    /// not trouble, so it is said quietly; a refusal is said as one.
    problem_level: BannerLevel,
    panel: DisplayMetrics,
    /// Whether the last page is the end of the book or merely where it stopped.
    ///
    /// A copy that arrived cut short, or one so long that pagination hit its
    /// ceiling, both end in exactly the same way: a page, and then nothing.
    /// Silence there reads as "the end", which is the one thing it is not.
    cut: bool,
    /// Whether the next chunk of the book has been asked for and not arrived.
    ///
    /// A reading app that pauses at a page turn feels broken. When the reader
    /// is near the foot of what has downloaded and the rest is still in the
    /// air, the foot says so rather than letting the last page look like the
    /// end of the book -- which is the exact confusion the `cut` banner exists
    /// to prevent, and would cause itself if it fired while more was coming.
    pending: bool,
    /// Whether whoever opened this reader advances its layout between taps.
    in_steps: bool,
    /// The pictures an application has handed over, by the name the book
    /// stored them under.
    ///
    /// Empty until something supplies them, which is the ordinary state for a
    /// caller that has not asked for pictures: the reader then draws each
    /// one's description instead, and every other part of the book is
    /// unaffected.
    pictures: BTreeMap<String, kobo_ui::TilePicture>,
    /// Publisher face installed by the application for this reading session.
    publisher_font: Option<kobo_ui::FontHandle>,
    faces: BookFaces,
    /// Origins of internal links/search jumps, newest last and session-only.
    ///
    /// Each is the block that was at the top of the page and how far into it
    /// the page began, the same two numbers a place is kept as. The block
    /// alone names the page its paragraph started on, so Back from a footnote
    /// used to land a page before the one that was left whenever that page
    /// opened part-way through a paragraph.
    navigation: Vec<(Locator, u32)>,
    /// The search of this book: what was asked for and where it was found.
    find: find::Find,
    /// The words a search has just taken the reader to, as a block and the
    /// bytes of it they cover, marked on the page until it is turned.
    found: Option<(Locator, u32, u32)>,
    /// The room kept at the foot of every page for the line that says where
    /// the reader is, and nothing when the page has the whole panel.
    foot: i32,
    /// How wide that line may be.
    foot_width: i32,
    /// The pages a chapter starts on, in order, for counting to the next.
    chapter_starts: Vec<usize>,
    /// Where the reader is thinking of going, while that screen is up.
    go_to: goto::GoTo,
    /// Whether the notes offer a copy of themselves.
    ///
    /// Off until whatever holds this reader says it can make one. Making a
    /// copy means writing to the application's store and waiting on its
    /// answers, which the reader cannot do, and a control that started
    /// something nothing would ever finish is worse than no control.
    offers_copy: bool,
    /// Whether a held word may be drawn out into a highlight; see
    /// [`Reader::offer_sweeps`].
    offers_sweeps: bool,
    /// Whether what somebody marks here is kept; see
    /// [`Reader::offer_marks`].
    offers_marks: bool,
    /// What following a link to the web is called, when that is the
    /// application's to do; see [`Reader::offer_visits`].
    visits: Option<&'static str>,
    /// The address of the link that was pressed, while it is being shown.
    visiting: Option<String>,
    /// The same destinations as on the page, including relative links.
    /// Built only for apps that follow links themselves.
    visit_targets: std::sync::OnceLock<BTreeMap<kobo_ui::ActionId, String>>,
    /// Whether the page can be put among the owner's books; see
    /// [`Reader::offer_keep`].
    offers_keep: bool,
    /// Only the public article address, never an app's API endpoint.
    web_source: Option<String>,
    /// For a book that is only shown and could be kept: whether it is.
    kept: Option<bool>,
    /// The word a finger is being held to account for, while its screen is up.
    word: Option<word::Held>,
    /// The field a note on that word is typed into.
    note: kobo_sdk::keyboard::TextEntry,
    /// How the lines of prose end, which the reader chooses for every book.
    line_ends: LineEnds,
    /// The patterns this book's language is hyphenated with, if any.
    hyphenation: Option<kobo_ui::Hyphenation>,
}

impl Reader {
    /// Opens a document wherever the last [`Memory`] left it.
    ///
    /// Pagination happens here, once: it is the expensive part, and doing it
    /// per repaint would put a whole novel through the wrapper every time
    /// somebody turned a page.
    #[must_use]
    pub fn open(document: Document, memory: Memory, panel: &DisplayMetrics) -> Self {
        Self::open_with_pictures(document, memory, panel, BTreeMap::new())
    }

    /// Opens with known picture sizes so the first layout is the final one.
    #[must_use]
    pub fn open_with_pictures(
        document: Document,
        memory: Memory,
        panel: &DisplayMetrics,
        pictures: BTreeMap<String, kobo_ui::TilePicture>,
    ) -> Self {
        let mut reader = Self::unmeasured(document, memory, panel, pictures);
        reader.repaginate(panel);
        reader
    }

    /// Lays out a small window at the saved location. The owner drives
    /// subsequent batches with [`Self::advance_layout`] between input events.
    #[must_use]
    pub fn open_incremental(
        document: Document,
        memory: Memory,
        panel: &DisplayMetrics,
        pictures: BTreeMap<String, kobo_ui::TilePicture>,
    ) -> Self {
        let mut reader = Self::unmeasured(document, memory, panel, pictures);
        reader.in_steps = true;
        reader.start_layout();
        reader
    }

    /// Lays a document out from its start as far as the saved place, and
    /// leaves the rest to [`Self::advance_layout`].
    ///
    /// [`Self::open_incremental`] starts at the place instead, which is what a
    /// long novel left near its end needs: laying out everything before it is
    /// most of the book. The page it cuts there is cut again once the pages
    /// before it are known, and in a book that happens once. A paper takes in
    /// its formulas a batch at a time as they are typeset, and starting at the
    /// place for each would move the words under the reader after every one.
    #[must_use]
    pub fn open_to_place(
        document: Document,
        memory: Memory,
        panel: &DisplayMetrics,
        pictures: BTreeMap<String, kobo_ui::TilePicture>,
    ) -> Self {
        let mut reader = Self::unmeasured(document, memory, panel, pictures);
        reader.in_steps = true;
        reader.lay_out_again(panel);
        reader
    }

    fn unmeasured(
        document: Document,
        memory: Memory,
        panel: &DisplayMetrics,
        pictures: BTreeMap<String, kobo_ui::TilePicture>,
    ) -> Self {
        Self {
            layout: None,
            pictures,
            publisher_font: None,
            faces: BookFaces::default(),
            navigation: Vec::new(),
            find: find::Find::default(),
            found: None,
            foot: 0,
            foot_width: 0,
            chapter_starts: Vec::new(),
            go_to: goto::GoTo::default(),
            offers_copy: false,
            offers_sweeps: false,
            offers_marks: true,
            visits: None,
            visiting: None,
            visit_targets: std::sync::OnceLock::new(),
            offers_keep: false,
            web_source: None,
            kept: None,
            word: None,
            note: kobo_sdk::keyboard::TextEntry::new(),
            line_ends: if document.is_epub
                && !document.rich.values().any(|r| r.style.authored_alignment)
            {
                LineEnds::Justified
            } else {
                LineEnds::AsPublished
            },
            hyphenation: lines::hyphenation_for(document.language.as_deref()),
            document,
            memory,
            pages: Vec::new(),
            picture_index: std::sync::OnceLock::new(),
            page: 0,
            chrome: Chrome::Hidden,
            index: action::CONTENTS,
            supplement: None,
            appearance: false,
            list_page: 0,
            list_paging: None,
            problem: None,
            problem_level: BannerLevel::Attention,
            panel: *panel,
            cut: false,
            pending: false,
            in_steps: false,
        }
    }

    /// Rebuilds the pages and goes back to the block that was at the top.
    ///
    /// Everything about type size and highlighting is built on this. Position
    /// first, pages second: the block index does not change when the setting
    /// does, which is the whole reason a position is stored the way it is.
    fn repaginate(&mut self, panel: &DisplayMetrics) {
        self.panel = *panel;
        self.layout = None;
        let (metrics, area) = self.layout_area(panel);
        let mut batch = Batch::default();
        let capped = self.measure_batch(&mut batch, &metrics, area, usize::MAX);
        self.pages = batch.pages;
        self.finish_pages(capped);
    }

    /// Lays the book out for a setting that has just changed: as far as the
    /// page being read now, and the rest between taps where the owner of this
    /// reader sees to that.
    ///
    /// A long novel takes over a second to lay out whole, and every press of
    /// Larger waited for all of it. It is laid out from its start and not
    /// from the place: a page cut from there would be cut again, somewhere
    /// else, once the pages before it were known, under whoever had begun to
    /// read it.
    fn lay_out_again(&mut self, panel: &DisplayMetrics) {
        if !self.in_steps {
            self.repaginate(panel);
            return;
        }
        self.panel = *panel;
        let (metrics, area) = self.layout_area(panel);
        self.picture_index.take();
        self.chapter_starts.clear();
        self.pages.clear();
        self.page = 0;
        self.layout = Some(Box::new(LayoutJob {
            metrics,
            area,
            batch: Batch::default(),
            resume: None,
            back: false,
        }));
        while self.layout_pending() {
            self.advance_by(12);
            let page = self.page_holding_place(self.memory.at, self.memory.within);
            // Certain once another follows it: until then the place could
            // still fall on a later page, a paragraph running on past what
            // has been laid out.
            if page + 1 < self.pages.len() {
                self.page = page;
                return;
            }
        }
    }

    fn layout_area(&mut self, panel: &DisplayMetrics) -> (DisplayMetrics, ProseArea) {
        // The panel measured at the size this reader is set to. A page
        // measured at one size and drawn at another loses its last lines, and
        // the layout engine drops them without saying anything.
        let mut metrics = *panel;
        metrics.text_scale = self.memory.scale;
        // A reading page has no bar and no arrows under it: the sides of the
        // page turn it, as on the stock reader. Measured without the bar when
        // the bar is out of sight: when it is called back it is drawn over
        // the page rather than above it. A page that keeps its bar keeps a
        // line at its foot for the place as well, and the room for that line
        // comes off the page here, before a word of the book is set.
        // The bar follows the interface size even when the book has its own size.
        let mut area = if self.document.is_epub || self.document.is_text_book {
            panel.epub_page_area(!self.memory.full_page)
        } else {
            panel.book_page_area(!self.memory.full_page)
        };
        self.foot = place::foot_room(panel, area);
        self.foot_width = area.width;
        area.height = area.height.saturating_sub(self.foot).max(1);
        if let Some(problem) = &self.problem {
            let notice = kobo_ui::with_text_scale(panel.text_scale, || {
                kobo_ui::banner_height(problem, area.width, panel)
            });
            area.height = area
                .height
                .saturating_sub(notice)
                .saturating_sub(area.gap)
                .max(1);
        }
        (metrics, area)
    }

    fn finish_pages(&mut self, capped: bool) {
        self.picture_index.take();
        self.chapter_starts = self.chapter_pages();
        self.cut = capped || self.document.truncated;
        self.page = self.page_holding_place(self.memory.at, self.memory.within);
    }

    /// Page counts and percentage jumps require the complete layout.
    #[must_use]
    pub fn layout_pending(&self) -> bool {
        self.layout.is_some()
    }

    fn start_layout(&mut self) {
        let panel = self.panel;
        let (metrics, area) = self.layout_area(&panel);
        let mut job = LayoutJob {
            metrics,
            area,
            batch: Batch::default(),
            resume: None,
            back: false,
        };
        if index_of(self.memory.at) >= self.document.blocks.len() {
            self.memory.at =
                u32::try_from(self.document.blocks.len().saturating_sub(1)).unwrap_or(u32::MAX);
            self.memory.within = 0;
        }
        self.picture_index.take();
        self.chapter_starts.clear();
        // advance_by appends to the current batch. A fresh layout (for
        // example after typesetting a formula) must start without old pages.
        self.pages.clear();
        self.page = 0;
        let at = index_of(self.memory.at);
        // A saved block and its byte offset are independent of page numbers.
        // Start there even if it is the last chapter of a very long book.
        if (at > 0 || self.memory.within > 0) && at < self.document.blocks.len() {
            let mut window = Batch {
                flow: Some(Flow {
                    start_within: index_of(self.memory.within),
                    ..Flow::new(&self.document, at)
                }),
                ..Batch::default()
            };
            self.measure_batch(&mut window, &metrics, area, 4);
            self.pages = std::mem::take(&mut window.pages);
            self.page = self.page_holding_place(self.memory.at, self.memory.within);
            if !self.pages.is_empty() {
                job.resume = Some(window);
                self.layout = Some(Box::new(job));
                return;
            }
        }
        self.layout = Some(Box::new(job));
        self.advance_by(3);
    }

    fn measure_batch(
        &self,
        batch: &mut Batch,
        metrics: &DisplayMetrics,
        area: ProseArea,
        limit: usize,
    ) -> bool {
        let first = batch.pages.len();
        let facing = !batch
            .facing
            .get_or_insert_with(|| columns::facing(&self.document, metrics, area))
            .is_empty();
        batch.stop = first.saturating_add(if facing {
            limit.saturating_mul(2)
        } else {
            limit
        });
        let capped = kobo_ui::with_reading_font(self.publisher_font, || {
            kobo_ui::with_reading_scale(self.memory.scale, || {
                paginate(
                    &self.document,
                    &self.memory.highlights,
                    &self.faces,
                    &self.pictures,
                    metrics,
                    area,
                    batch,
                )
            })
        });
        locate_pieces(
            &self.document,
            &mut batch.pages[first..],
            &mut batch.offsets,
        );
        if facing {
            columns::bind(batch, first, &self.document);
        }
        capped
    }

    /// Advances the book-wide layout.
    ///
    /// Returns true when the screen is worth drawing again: the exact page
    /// count has first become available, or a turn back that was waiting on
    /// the layout has landed. Nothing else here turns the visible page.
    pub fn advance_layout(&mut self) -> bool {
        self.advance_by(12)
    }

    fn advance_by(&mut self, limit: usize) -> bool {
        let Some(mut job) = self.layout.take() else {
            return false;
        };
        if job.resume.is_none() {
            job.batch.pages = std::mem::take(&mut self.pages);
        }
        let capped = self.measure_batch(&mut job.batch, &job.metrics, job.area, limit);
        if job.batch.flow.is_none() {
            self.pages = job.batch.pages;
            self.finish_pages(capped);
            if job.back {
                self.page = self.page.saturating_sub(1);
                self.remember_position();
            }
            return true;
        }
        if job.resume.is_none() {
            self.pages = std::mem::take(&mut job.batch.pages);
            self.picture_index.take();
            self.layout = Some(job);
            return false;
        }
        let landed = self.land_waiting_turn(&mut job);
        self.layout = Some(job);
        landed
    }

    /// Turns back from a resumed page as soon as the book-wide layout knows
    /// the page before it, rather than when it reaches the end of the book.
    ///
    /// A resumed book opens on a window laid out from the saved line, and that
    /// window has no page before its first. A turn back from there waits for
    /// the layout from the start of the book, and it used to wait for the
    /// whole of it: on the reader a long novel left at its last chapters took
    /// that long to answer a single Back, with the page unchanged the while.
    /// The page before is known once the layout has passed the page being
    /// read, so the window is given up for the pages counted so far there and
    /// then, and the layout carries on behind them as it does for a book
    /// opened at its start.
    ///
    /// Passed means a whole page laid out after the one holding the place:
    /// until then the place could still fall on a later page, a paragraph
    /// running on past what has been laid out.
    fn land_waiting_turn(&mut self, job: &mut LayoutJob) -> bool {
        if !job.back || job.resume.is_none() {
            return false;
        }
        let pages = &job.batch.pages;
        let (block, within) = (self.memory.at, self.memory.within);
        let page = page_holding_place_in(pages, block, within);
        let found = pages
            .get(page)
            .is_some_and(|on| on.iter().any(|piece| piece.block == block));
        if !found || page + 1 >= pages.len() {
            return false;
        }
        self.pages = std::mem::take(&mut job.batch.pages);
        job.resume = None;
        self.page = page.saturating_sub(1);
        job.back = false;
        self.picture_index.take();
        self.remember_position();
        true
    }

    /// Resolves the exact total for a jump that needs the whole book.
    pub fn complete_layout(&mut self) {
        self.advance_by(usize::MAX);
    }

    fn extend_window(&mut self) {
        if self.page + 1 < self.pages.len() {
            return;
        }
        let Some(mut job) = self.layout.take() else {
            return;
        };
        if let Some(window) = &mut job.resume {
            if window.flow.is_some() {
                window.pages = std::mem::take(&mut self.pages);
                self.measure_batch(window, &job.metrics, job.area, 3);
                self.pages = std::mem::take(&mut window.pages);
                self.picture_index.take();
            }
            self.layout = Some(job);
        } else {
            self.layout = Some(job);
            self.advance_by(3);
        }
    }

    /// Creates a range highlight or marginal note exactly once for an
    /// operation identifier supplied by the caller.
    ///
    /// # Errors
    ///
    /// Returns [`AnnotationFault`] when the range is invalid, the annotation
    /// limit is reached, or the note exceeds its bound.
    pub fn create_annotation(
        &mut self,
        operation: AnnotationId,
        range: TextRange,
        note: Option<&str>,
        _panel: &DisplayMetrics,
    ) -> Result<&Annotation, AnnotationFault> {
        if self.memory.annotations.contains_key(&operation) {
            return Ok(&self.memory.annotations[&operation]);
        }
        if self.memory.annotations.len() >= MAX_ANNOTATIONS {
            return Err(AnnotationFault::TooMany);
        }
        self.validate_range(range)?;
        let note = bounded_note(note)?;
        self.memory.next_annotation_id = self
            .memory
            .next_annotation_id
            .max(operation.saturating_add(1));
        self.memory.annotations.insert(
            operation,
            Annotation {
                id: operation,
                range,
                note,
            },
        );
        Ok(&self.memory.annotations[&operation])
    }

    /// Allocates a local operation identity and creates one annotation.
    ///
    /// # Errors
    ///
    /// Returns [`AnnotationFault`] when the range is invalid, the annotation
    /// limit is reached, or the note exceeds its bound.
    pub fn annotate(
        &mut self,
        range: TextRange,
        note: Option<&str>,
        panel: &DisplayMetrics,
    ) -> Result<AnnotationId, AnnotationFault> {
        // Creation is idempotent by identity, so a fresh annotation needs an
        // identity nothing else holds. Reusing one would quietly return the
        // annotation already there instead of marking the words just chosen.
        let id = self.next_annotation().ok_or(AnnotationFault::TooMany)?;
        self.create_annotation(id, range, note, panel)?;
        Ok(id)
    }

    /// What a finger held on the page can mark.
    ///
    /// Holding a finger on the page asks to mark something on it, which is
    /// what a hold does in every reader anyone has used. Held on a word of the
    /// prose, it is that word that is looked up and can be kept, or, where
    /// sweeps are offered, the first of a run the finger is drawn across. Held
    /// anywhere else, it opens the list of this page's paragraphs, except
    /// where sweeps are offered: there the run drawn across the page is the
    /// way to mark, and a hold that found no words does nothing.
    fn marking_by_hand(&self, screen: ScreenBuilder) -> ScreenBuilder {
        if self.markable().is_empty() {
            return screen;
        }
        if self.offers_sweeps {
            let action = if self.adjustable() {
                action::SELECTED
            } else {
                action::HOLD
            };
            return screen
                .hold(action)
                .sweep(self.next_annotation().map(highlight_tint));
        }
        screen.hold(action::MARKING)
    }

    /// The identity the next annotation made here will have.
    fn next_annotation(&self) -> Option<AnnotationId> {
        let mut id = self.memory.next_annotation_id.max(1);
        while self.memory.annotations.contains_key(&id) {
            id = id.checked_add(1)?;
        }
        Some(id)
    }

    /// Changes only an annotation's marginal note, never its selected words.
    ///
    /// # Errors
    ///
    /// Returns [`AnnotationFault::NotFound`] for an unknown identity or
    /// [`AnnotationFault::NoteTooLong`] when the replacement exceeds its bound.
    pub fn edit_annotation_note(
        &mut self,
        id: AnnotationId,
        note: Option<&str>,
    ) -> Result<(), AnnotationFault> {
        let note = bounded_note(note)?;
        let annotation = self
            .memory
            .annotations
            .get_mut(&id)
            .ok_or(AnnotationFault::NotFound)?;
        annotation.note = note;
        Ok(())
    }

    /// Removes one annotation without changing any other reader state.
    ///
    /// # Errors
    ///
    /// Returns [`AnnotationFault::NotFound`] for an unknown identity.
    pub fn remove_annotation(
        &mut self,
        id: AnnotationId,
        _panel: &DisplayMetrics,
    ) -> Result<Annotation, AnnotationFault> {
        let annotation = self
            .memory
            .annotations
            .remove(&id)
            .ok_or(AnnotationFault::NotFound)?;
        Ok(annotation)
    }

    /// Range annotations sorted by logical location and then stable identity.
    #[must_use]
    pub fn annotations(&self) -> Vec<&Annotation> {
        let mut annotations = self.memory.annotations.values().collect::<Vec<_>>();
        annotations.sort_by_key(|annotation| (annotation.range, annotation.id));
        annotations
    }

    /// Exact selected words, independent of their current page layout.
    #[must_use]
    pub fn text_in(&self, range: TextRange) -> Option<String> {
        self.validate_range(range).ok()?;
        let mut out = String::new();
        for block in range.start.block..=range.end.block {
            let text = self
                .document
                .blocks
                .get(usize::try_from(block).ok()?)?
                .text()?;
            let from = if block == range.start.block {
                usize::try_from(range.start.offset).ok()?
            } else {
                0
            };
            let to = if block == range.end.block {
                usize::try_from(range.end.offset).ok()?
            } else {
                text.len()
            };
            if !out.is_empty() {
                out.push('\n');
            }
            out.push_str(text.get(from..to)?);
        }
        Some(out)
    }

    fn validate_range(&self, range: TextRange) -> Result<(), AnnotationFault> {
        if range.start >= range.end {
            return Err(AnnotationFault::Reversed);
        }
        let start = self
            .document
            .blocks
            .get(usize::try_from(range.start.block).map_err(|_| AnnotationFault::MissingText)?)
            .and_then(Block::text)
            .ok_or(AnnotationFault::MissingText)?;
        let end = self
            .document
            .blocks
            .get(usize::try_from(range.end.block).map_err(|_| AnnotationFault::MissingText)?)
            .and_then(Block::text)
            .ok_or(AnnotationFault::MissingText)?;
        let start_at =
            usize::try_from(range.start.offset).map_err(|_| AnnotationFault::MissingText)?;
        let end_at = usize::try_from(range.end.offset).map_err(|_| AnnotationFault::MissingText)?;
        if !is_grapheme_boundary(start, start_at) || !is_grapheme_boundary(end, end_at) {
            return Err(AnnotationFault::NotGraphemeBoundary);
        }
        Ok(())
    }

    /// The page a block lands on.
    ///
    /// Never a panic and never page one for want of an answer: both lose a
    /// reader's place in a way they cannot undo. A block past the end (a
    /// re-download of a shorter edition, say) falls back to the nearest
    /// earlier one.
    fn page_holding(&self, block: Locator) -> usize {
        page_holding_in(&self.pages, block)
    }

    /// The page a remembered place is on: the last page on which `block` has
    /// reached `within`.
    ///
    /// At the size the place was kept at, that is the page that was left. At
    /// another size it is the page that now holds the words that were at the
    /// top, so the reader neither goes back to the paragraph's start nor
    /// skips past those words.
    fn page_holding_place(&self, block: Locator, within: u32) -> usize {
        page_holding_place_in(&self.pages, block, within)
    }

    /// The block at the top of the current page, which is what gets kept.
    fn top(&self) -> Locator {
        self.pages
            .get(self.page)
            .and_then(|page| page.first())
            .map_or(0, |piece| piece.block)
    }

    fn remember_position(&mut self) {
        let first = self.pages.get(self.page).and_then(|page| page.first());
        self.memory.at = first.map_or(0, |piece| piece.block);
        self.memory.within = first.and_then(|piece| piece.source_offset).unwrap_or(0);
    }

    /// Whether there is a page after this one.
    #[must_use]
    pub fn can_go_forward(&self) -> bool {
        self.page + 1 < self.pages.len()
            || self.layout.as_ref().is_some_and(|job| {
                job.resume
                    .as_ref()
                    .is_none_or(|window| window.flow.is_some())
            })
    }

    #[must_use]
    pub fn can_go_back(&self) -> bool {
        self.page > 0 || self.layout.as_ref().is_some_and(|job| job.resume.is_some())
    }

    /// Turns forward. Returns whether anything moved.
    pub fn forward(&mut self) -> bool {
        if let Some(job) = &mut self.layout {
            job.back = false;
        }
        self.extend_window();
        if self.page + 1 >= self.pages.len() {
            return false;
        }
        self.page += 1;
        self.found = None;
        self.remember_position();
        true
    }

    /// Turns back. Returns whether anything moved.
    pub fn backward(&mut self) -> bool {
        if self.page == 0 {
            let Some(job) = self.layout.as_mut().filter(|job| job.resume.is_some()) else {
                return false;
            };
            // A resume window starts at the saved line. Only the canonical
            // layout knows the preceding page. Queue the turn and let the
            // existing continuation finish it between input events.
            //
            // One turn, however many presses. Nothing on the panel answers a
            // press until the turn lands, so a second one is the first asked
            // again, and counting each used to carry the reader back as many
            // pages as they had pressed while waiting.
            job.back = true;
            self.found = None;
            self.advance_by(3);
            return true;
        }
        if !self.can_go_back() {
            return false;
        }
        self.page -= 1;
        self.found = None;
        self.remember_position();
        true
    }

    /// Goes to a block, and puts away whatever was open over the book.
    ///
    /// This is what a tapped mark does. The chrome closes because the reader
    /// asked to be taken somewhere, and leaving the list up over the place
    /// they asked for would need a second tap to see it.
    pub fn go_to(&mut self, block: Locator, panel: &DisplayMetrics) {
        self.memory.at = block;
        self.memory.within = 0;
        self.found = None;
        self.set_chrome(Chrome::Hidden, panel);
        if self.layout_pending() {
            self.panel = *panel;
            self.start_layout();
        } else if self.panel == *panel {
            // The pages are already cut for this panel, and the block is on
            // one of them. Cutting them again made a tap in the contents of
            // a long novel take as long as opening it.
            self.page = self.page_holding_place(block, 0);
        } else {
            self.repaginate(panel);
        }
    }

    /// Turns to the page on which `words` are written, and says whether that
    /// is another page than the one showing. `None` when they are nowhere in
    /// the document.
    ///
    /// For a page followed from somewhere else, such as a computer's screen,
    /// where the only thing both sides know about a place is what is written
    /// there. The two seldom hold the paragraph letter for letter, since one
    /// has a link or a note mark the other set apart, so fewer and fewer of
    /// the opening words are tried until some are found. Never fewer than
    /// four of a longer place, because three words are in most documents
    /// twice. A place of three is tried as it is: it is a heading, and all
    /// there was to see.
    ///
    /// Words written more than once are taken where they are nearest to the
    /// block `near`: a refrain is the one beside the place being read, not
    /// the first in the book.
    ///
    /// Unlike [`Self::follow`] this leaves no way back, because the reader
    /// did not press anything to come here.
    pub fn turn_to_words(
        &mut self,
        words: &str,
        near: Locator,
        panel: &DisplayMetrics,
    ) -> Option<bool> {
        let words: Vec<&str> = words.split_whitespace().collect();
        let hit = [12, 7, 4]
            .into_iter()
            .filter(|most| *most == 4 || *most <= words.len())
            .find_map(|most| {
                let opening = words.get(..most.min(words.len()))?.join(" ");
                self.search(&opening, MAX_SEARCH_RESULTS)
                    .into_iter()
                    .min_by_key(|hit| hit.at.abs_diff(near))
            })?;
        let page = self.page_holding_place(hit.at, hit.offset);
        // While the document is still being laid out, a place on a page that
        // is cut already is gone to there, under the title it stands under.
        // Any other is laid out from, as a book opened at it would be.
        let is_cut = page + 1 < self.pages.len()
            && self.pages[0]
                .first()
                .is_some_and(|first| first.block <= hit.at);
        if self.layout_pending() && !is_cut {
            self.memory.at = hit.at;
            self.memory.within = hit.offset;
            self.panel = *panel;
            self.start_layout();
            return Some(true);
        }
        let moved = page != self.page;
        if moved {
            self.page = page;
            self.found = None;
            self.remember_position();
        }
        Some(moved)
    }

    /// Goes to a linked/search result while preserving an exact logical way
    /// back. Page numbers are deliberately never stored here.
    pub fn follow(&mut self, block: Locator, panel: &DisplayMetrics) {
        self.leave_a_way_back();
        self.go_to(block, panel);
    }

    /// Remembers the page being left, so Back can return to it.
    fn leave_a_way_back(&mut self) {
        if self.navigation.len() >= MAX_NAVIGATION_HISTORY {
            self.navigation.remove(0);
        }
        let first = self.pages.get(self.page).and_then(|page| page.first());
        self.navigation.push((
            first.map_or(0, |piece| piece.block),
            first.and_then(|piece| piece.source_offset).unwrap_or(0),
        ));
    }

    /// Turns to the page holding a place, leaving a way back to this one.
    ///
    /// Nothing is measured again: the pages are already cut, and the place
    /// asked for is on one of them. Only the page shown changes, which is
    /// what makes a jump across a whole novel cost the same as a page turn.
    fn jump_to(&mut self, block: Locator, within: u32, panel: &DisplayMetrics) {
        self.leave_a_way_back();
        self.turn_to(block, within, panel);
    }

    /// Turns to the page holding a place and puts away whatever was open.
    fn turn_to(&mut self, block: Locator, within: u32, panel: &DisplayMetrics) {
        if self.layout_pending() {
            self.memory.at = block;
            self.memory.within = within;
            self.set_chrome(Chrome::Hidden, panel);
            self.panel = *panel;
            self.start_layout();
            return;
        }
        self.page = self.page_holding_place(block, within);
        // The place itself is what is remembered, not the top of the page it
        // happens to be on. A passage found near the foot of a page was kept
        // as that page's first line, so a larger type size, or the book
        // opened again, put the reader a page short of what they had gone
        // to. The next page turn remembers the top of the page as ever.
        self.memory.at = block;
        self.memory.within = within;
        self.set_chrome(Chrome::Hidden, panel);
    }

    /// The page Back would return to, once the book has been counted.
    fn way_back(&self) -> Option<usize> {
        if self.layout_pending() {
            return None;
        }
        let (block, within) = *self.navigation.last()?;
        Some(self.page_holding_place(block, within) + 1)
    }

    /// Returns from the most recent internal jump.
    pub fn return_from_link(&mut self, panel: &DisplayMetrics) -> bool {
        let Some((block, within)) = self.navigation.pop() else {
            return false;
        };
        self.found = None;
        self.turn_to(block, within, panel);
        true
    }

    /// Finds case-insensitive matches across the complete logical text.
    ///
    /// Results name blocks and offsets rather than derived pages, remain valid
    /// after reflow, never include markup, and are capped before a hostile
    /// query can make an unbounded result list.
    #[must_use]
    pub fn search(&self, query: &str, limit: usize) -> Vec<SearchHit> {
        let query = query.trim().to_lowercase();
        if query.is_empty() || query.len() > MAX_SEARCH_QUERY_BYTES || limit == 0 {
            return Vec::new();
        }
        let limit = limit.min(MAX_SEARCH_RESULTS);
        let mut hits = Vec::new();
        for index in 0..self.document.blocks.len() {
            if let Some(hit) = self.hit_in(index, &query) {
                hits.push(hit);
                if hits.len() >= limit {
                    break;
                }
            }
        }
        hits
    }

    /// The first place the already-lowercased `query` is written in one
    /// block, if it is there.
    fn hit_in(&self, index: usize, query: &str) -> Option<SearchHit> {
        let block = self.document.blocks.get(index)?;
        // A table row has no single string of its own -- that is the point
        // of it -- but a reader searching for a word does not care which
        // cell it sat in, so the row is joined for the search and for the
        // excerpt that names it.
        let joined = block.row_text();
        let text = joined.as_deref().or_else(|| block.text())?;
        let (from, to) = find_folded(text, query)?;
        Some(SearchHit {
            at: Locator::try_from(index).ok()?,
            offset: u32::try_from(from).ok()?,
            length: u32::try_from(to - from).ok()?,
            excerpt: search_excerpt(text, from, to),
        })
    }

    #[must_use]
    pub const fn page_number(&self) -> usize {
        self.page + 1
    }

    #[must_use]
    pub fn page_count(&self) -> usize {
        self.pages.len()
    }

    /// Records whether the next chunk of the book is on its way.
    ///
    /// The reader itself never fetches; it is told. Set true when a top-up has
    /// been asked for, false when that request failed, so the foot can say
    /// "still coming" without ever promising a chunk that is no longer on its
    /// way. A fresh copy repaginates through `open`, which clears this, so a
    /// chunk that lands cannot leave the flag stuck on.
    pub fn expect_more(&mut self, waiting: bool) {
        self.pending = waiting;
    }

    /// Whether the reader is near the foot of what has downloaded.
    ///
    /// Mirrors the caller's own top-up trigger: the message about a chunk in
    /// flight is only worth showing where a page turn is about to run out of
    /// book, not thirty pages earlier where it would just be clutter.
    fn near_downloaded_end(&self) -> bool {
        self.page_count().saturating_sub(self.page_number()) <= NEAR_END_PAGES
    }

    /// One step larger, if there is one. Returns whether anything changed.
    pub fn larger(&mut self, panel: &DisplayMetrics) -> bool {
        let Some(next) = self.memory.scale.larger() else {
            return false;
        };
        self.set_scale(next, panel);
        true
    }

    /// One step smaller, if there is one. Returns whether anything changed.
    pub fn smaller(&mut self, panel: &DisplayMetrics) -> bool {
        let Some(next) = self.memory.scale.smaller() else {
            return false;
        };
        self.set_scale(next, panel);
        true
    }

    fn set_scale(&mut self, scale: TextScale, panel: &DisplayMetrics) {
        // The remembered block is deliberately *not* re-read from the page
        // first. It is already the finest answer there is to where the reader
        // is, and the top of the current page is a coarser one: taking it
        // would walk somebody backwards through the book a little on every
        // single adjustment, which is exactly when they are pressing the
        // button repeatedly.
        self.memory.scale = scale;
        self.lay_out_again(panel);
    }

    #[must_use]
    pub const fn scale(&self) -> TextScale {
        self.memory.scale
    }

    /// Says the document stopped short of its own end.
    ///
    /// For a document fetched under a byte ceiling, where what arrived is
    /// every word that was sent and still not every word there is. The last
    /// page says so, which is the only place anybody could tell the difference
    /// between a document that ended and one that simply stopped.
    pub const fn mark_truncated(&mut self, truncated: bool) {
        self.document.truncated = truncated;
        if truncated {
            self.cut = true;
        }
    }

    /// Brightens the front light by one step, stopping at full.
    pub fn brighter(&mut self) -> u8 {
        let level = self
            .memory
            .light
            .unwrap_or(0)
            .saturating_add(LIGHT_STEP)
            .min(100);
        self.memory.light = Some(level);
        level
    }

    /// Dims it by one step, stopping at off.
    pub fn dimmer(&mut self) -> u8 {
        let level = self.memory.light.unwrap_or(0).saturating_sub(LIGHT_STEP);
        self.memory.light = Some(level);
        level
    }

    #[must_use]
    pub const fn light(&self) -> Option<u8> {
        self.memory.light
    }

    /// Records the level the device is already at, if this book has no view.
    ///
    /// A brightness panel that reads zero while the light is plainly on is
    /// worse than one that says nothing: the first step from it jumps to a
    /// level nobody asked for. A book that has been read before keeps its own
    /// setting, which is why this only fills a blank.
    pub const fn seed_light(&mut self, percent: u8) -> bool {
        if self.memory.light.is_some() {
            return false;
        }
        self.memory.light = Some(if percent > 100 { 100 } else { percent });
        true
    }

    /// Whether any of the words on this page are bookmarked.
    ///
    /// A mark sits on a *block*, not on a page, and asks whether this page is
    /// showing it -- rather than whether this page happens to *begin* with it.
    /// The difference is the whole feature: making the type larger moves a
    /// marked paragraph down into the middle of its page, and a mark that only
    /// counted at the top would silently come off exactly then. A reader would
    /// find their bookmarks gone and have no way to tell why.
    #[must_use]
    pub fn is_bookmarked(&self) -> bool {
        self.bookmark_here().is_some()
    }

    /// The page a bookmark on `block` stands for, counted from zero.
    ///
    /// A bookmark is kept on the paragraph at the top of the page, and that
    /// paragraph often began on the page before. The page that opens with it
    /// is the one that was bookmarked; at another type size there may be
    /// none, and then it is the first page it is on.
    fn bookmark_page(&self, block: Locator) -> Option<usize> {
        self.pages
            .iter()
            .position(|page| page.first().is_some_and(|piece| piece.block == block))
            .or_else(|| {
                self.pages
                    .iter()
                    .position(|page| page.iter().any(|piece| piece.block == block))
            })
    }

    /// Goes to the page a bookmark stands for, and puts the list away.
    fn go_to_bookmark(&mut self, block: Locator, panel: &DisplayMetrics) {
        let Some(page) = self.bookmark_page(block) else {
            self.go_to(block, panel);
            return;
        };
        self.page = page;
        self.remember_position();
        self.set_chrome(Chrome::Hidden, panel);
    }

    /// The bookmarked block on this page, if there is one.
    fn bookmark_here(&self) -> Option<Locator> {
        self.pages
            .get(self.page)?
            .iter()
            .map(|piece| piece.block)
            .find(|block| self.memory.bookmarks.contains(block))
    }

    /// Adds or removes this page's bookmark. Returns whether it is now on.
    ///
    /// Removing takes off whichever mark this page is showing, so the tap that
    /// lit the icon is the tap that puts it out -- even if the type size has
    /// changed since, and the mark is no longer on the first paragraph.
    pub fn toggle_bookmark(&mut self) -> bool {
        if let Some(existing) = self.bookmark_here() {
            self.memory.bookmarks.remove(&existing);
            false
        } else {
            let at = self.top();
            self.memory.bookmarks.insert(at);
            true
        }
    }

    /// Every bookmark, in reading order, with the words it sits on.
    #[must_use]
    pub fn bookmarks(&self) -> Vec<(Locator, String)> {
        self.opening_of(&self.memory.bookmarks)
    }

    /// Marks or unmarks one paragraph.
    ///
    /// Repaginates, because a marked paragraph is set narrower and so runs to
    /// more lines than it did a moment ago.
    pub fn toggle_highlight(&mut self, block: Locator, panel: &DisplayMetrics) -> bool {
        // The reader is anchored to the paragraph they just acted on, rather
        // than left where they were. Marking sets a paragraph narrower, so it
        // runs to more lines than it did a moment ago and can be pushed onto
        // the next page by its own mark -- taking with it both the
        // confirmation that anything happened and the only way to take the
        // mark off again.
        let on_screen = self.page().iter().any(|piece| piece.block == block);
        let on = if self.memory.highlights.remove(&block) {
            false
        } else {
            self.memory.highlights.insert(block);
            true
        };
        if on_screen {
            self.memory.at = block;
            self.memory.within = 0;
        }
        self.repaginate(panel);
        on
    }

    /// Every marked paragraph, in reading order, with the start of its text.
    #[must_use]
    pub fn highlights(&self) -> Vec<(Locator, String)> {
        self.opening_of(&self.memory.highlights)
    }

    fn opening_of(&self, blocks: &BTreeSet<Locator>) -> Vec<(Locator, String)> {
        blocks
            .iter()
            .filter_map(|block| {
                let text = self
                    .document
                    .blocks
                    .get(usize::try_from(*block).ok()?)?
                    .text()?;
                Some((*block, first_words(text)))
            })
            .collect()
    }

    /// The paragraphs on this page that can be marked, for building a picker.
    ///
    /// Furniture is left out: there is nothing to highlight about a rule, and
    /// offering it would put rows in the list that do nothing when tapped.
    #[must_use]
    pub fn markable(&self) -> Vec<(Locator, String)> {
        let mut seen: Vec<(Locator, String)> = Vec::new();
        for piece in self.page() {
            if piece.kind.is_furniture() || piece.text.trim().is_empty() {
                continue;
            }
            if seen.iter().any(|(block, _)| *block == piece.block) {
                continue;
            }
            seen.push((piece.block, first_words(&piece.text)));
        }
        seen
    }

    #[must_use]
    pub const fn chrome(&self) -> Chrome {
        self.chrome
    }

    /// Shows or puts away something over the book.
    pub fn set_chrome(&mut self, chrome: Chrome, panel: &DisplayMetrics) {
        if chrome == Chrome::Hidden {
            self.supplement = None;
        }
        if self.chrome == chrome {
            return;
        }
        // No repagination. The controls are a panel drawn over the page and
        // the other two screens replace it entirely, so nothing the reader can
        // open changes how much room the book has. This used to reserve a bar,
        // and opening the controls reflowed the book under the reader's
        // finger.
        self.chrome = chrome;
        self.appearance = false;
        if chrome == Chrome::Hidden {
            // Going back to the page lets go of the held word and of any
            // field half typed into, whichever way the reader left: a field
            // still open behind the page would take the next answer the
            // runtime gave for a field of its own.
            self.word = None;
            if self.note.is_open() {
                self.note.close();
            }
            self.find.put_away();
            self.go_to.put_away();
        }
        self.open_list(panel);
    }

    /// Opens the list for the chrome in force at the page of it the reader
    /// is on, measuring it once.
    fn open_list(&mut self, panel: &DisplayMetrics) {
        self.list_page = 0;
        let Some(list) = self.list() else {
            self.list_paging = None;
            return;
        };
        let paging = self.paging_of(&list, panel).into_owned();
        // A list opens where the reader is in it. For the contents that is
        // the chapter being read, which in a book of a hundred and thirty-five
        // chapters is a long way past the first page of them.
        self.list_page = paging
            .pages
            .iter()
            .position(|shown| shown.contains(&list.current))
            .unwrap_or(0);
        self.list_paging = Some(paging);
    }

    /// How `list` falls into pages on `panel`, measured again only when it
    /// has changed since it was last measured.
    fn paging_of(&self, list: &List, panel: &DisplayMetrics) -> std::borrow::Cow<'_, Paging> {
        let key = list.key(panel);
        match &self.list_paging {
            Some(paging) if paging.key == key && paging.covers(list.entries.len()) => {
                std::borrow::Cow::Borrowed(paging)
            }
            _ => std::borrow::Cow::Owned(list.paging(key, panel)),
        }
    }

    /// Says something went wrong, on the next repaint.
    pub fn report(&mut self, problem: impl Into<String>) {
        self.tell(BannerLevel::Attention, problem);
    }

    /// Says what is being done, in a line at the foot of the page, until the
    /// next thing the reader does.
    pub fn say(&mut self, words: impl Into<String>) {
        self.tell(BannerLevel::Info, words);
    }

    /// Says something on the next repaint at `level`.
    fn tell(&mut self, level: BannerLevel, problem: impl Into<String>) {
        self.problem = Some(problem.into());
        self.problem_level = level;
        let panel = self.panel;
        self.repaginate(&panel);
    }

    #[must_use]
    pub const fn memory(&self) -> &Memory {
        &self.memory
    }

    /// Says whether the notes may offer a copy of themselves.
    ///
    /// Called by whatever can make one, which answers
    /// [`action::SAVE_COPY`] itself: the reader only draws the control.
    pub const fn offer_copy(&mut self, offered: bool) {
        self.offers_copy = offered;
    }

    /// Says whether a finger held on a word may draw a highlight out across
    /// the words after it, as on a phone.
    ///
    /// Called by whatever forwards the runtime's sweeps to
    /// [`Reader::sweep`]. One that does not would show a reader their words
    /// marked and then forget them, so pages do not ask for sweeps until this
    /// is said.
    pub const fn offer_sweeps(&mut self, offered: bool) {
        self.offers_sweeps = offered;
    }

    /// Offers to keep a book that is gone once it is closed, or says that it
    /// has been kept. Whoever opened it answers [`action::KEEP`] before it
    /// reaches the reader, which has nowhere to put a book.
    pub const fn offer_keeping(&mut self, kept: bool) {
        self.kept = Some(kept);
    }

    /// Says whether bookmarks, highlights and notes may be made.
    ///
    /// They may unless this says otherwise. A page that is only passing
    /// through, such as one followed from a computer's screen, is gone when
    /// the next one comes, and a highlight made in it would go with it.
    pub const fn offer_marks(&mut self, offered: bool) {
        self.offers_marks = offered;
    }

    /// Says that links to the web are the application's to follow, and what
    /// the button that does it says.
    ///
    /// A link pressed is ordinarily opened in the reader's own browser, and an
    /// EPUB's are not offered at all, since a book is mostly read where there
    /// is nothing to open them with. An application that has somewhere better
    /// to take one says so here, and asks [`Reader::visit`] what was chosen.
    ///
    /// Pressing the words shows where they lead first. The sides of the page
    /// turn it, and on a page thick with links about one turn in twenty lands
    /// on one: that has to cost a tap beside the box and not the page.
    pub const fn offer_visits(&mut self, label: Option<&'static str>) {
        self.visits = label;
    }

    /// The address to open, when `action` chose one that is the application's
    /// to follow.
    #[must_use]
    pub fn visit(&self, action: kobo_ui::ActionId) -> Option<&str> {
        match self.chrome {
            Chrome::Visit if action == kobo_sdk::action_id(action::OPEN) => {
                self.visiting.as_deref()
            }
            // In the list the words are read before they are pressed.
            Chrome::Links => self.pressed_link(action),
            _ => None,
        }
    }

    fn pressed_link(&self, action: kobo_ui::ActionId) -> Option<&str> {
        self.visits?;
        self.visit_targets
            .get_or_init(|| {
                self.every_link()
                    .filter_map(|link| {
                        let name = self.link_action(link)?;
                        let target = name.strip_prefix(action::VISIT)?;
                        Some((kobo_sdk::action_id(&name), target.to_owned()))
                    })
                    .collect()
            })
            .get(&action)
            .map(String::as_str)
    }

    /// What pressing a link to the web opens, at its words: the address, and
    /// the button.
    fn visit_box(&self, screen: ScreenBuilder) -> ScreenBuilder {
        let address = self.visiting.as_deref().unwrap_or_default();
        screen.popover(format!("{}{address}", action::VISIT), |panel| {
            panel
                .secondary(address_in_brief(address))
                .button(action::OPEN, self.visits.unwrap_or_default())
        })
    }

    /// Says whether the page can be put among the owner's books. The
    /// application makes the copy, and answers [`action::KEEP`] itself.
    pub const fn offer_keep(&mut self, offered: bool) {
        self.offers_keep = offered;
    }

    fn toggle_panel(&mut self, wanted: Chrome, panel: &DisplayMetrics) -> Outcome {
        let next = if self.chrome == wanted {
            Chrome::Hidden
        } else {
            wanted
        };
        self.set_chrome(next, panel);
        Outcome::Repaint
    }

    /// Whether an action would make a mark where none are kept. A finger held
    /// beside the words asks for the list of what can be marked, whether or
    /// not the page has a control for it.
    fn refuses(&self, name: &str) -> bool {
        let marks = [action::BOOKMARK, action::MARKING, action::HIGHLIGHTS];
        !self.offers_marks && (marks.contains(&name) || name.starts_with(action::MARK))
    }

    /// Offer the original page under Links and resolve its relative anchors.
    pub fn set_web_source(&mut self, url: &str) {
        self.visit_targets.take();
        self.web_source = kobo_sdk::is_web_url(url).then(|| url.to_owned());
    }

    /// Puts a kept memory back into an open book.
    ///
    /// For the case where the book and the place it was left arrive
    /// separately, which is the ordinary one: the text comes over the radio
    /// and the position comes out of the store, and neither waits for the
    /// other. Reopening the whole reader instead would throw away however much
    /// of the book had already arrived.
    pub fn restore(&mut self, memory: Memory, panel: &DisplayMetrics) {
        self.memory = memory;
        self.repaginate(panel);
    }

    #[must_use]
    pub const fn document(&self) -> &Document {
        &self.document
    }

    /// The current page, for an application that wants to draw it itself.
    #[must_use]
    pub fn page(&self) -> &[Piece] {
        self.pages.get(self.page).map_or(&[], Vec::as_slice)
    }

    /// Applies one named action.
    pub fn act(&mut self, name: &str, panel: &DisplayMetrics) -> Outcome {
        if self.problem.take().is_some() {
            let at_end = !self.can_go_forward();
            self.repaginate(panel);
            if at_end {
                self.page = self.pages.len().saturating_sub(1);
            }
        }
        if let Some(outcome) = self.act_beyond_the_page(name, panel) {
            return outcome;
        }
        match name {
            action::FORWARD if self.forward() => Outcome::Save,
            action::BACK if self.backward() => Outcome::Save,
            // Leave the first and final lines in place. A banner would
            // repaginate the book just as the reader reaches its end.
            action::BACK => Outcome::Repaint,
            action::FORWARD => {
                if !self.document.is_epub && !self.document.is_text_book {
                    // Articles and feed items still signal completion. The
                    // notice can push the final lines onto another page.
                    self.tell(BannerLevel::Info, "This is the end.");
                    self.page = self.pages.len().saturating_sub(1);
                }
                Outcome::Repaint
            }
            action::CONTROLS => self.toggle_panel(Chrome::Controls, panel),
            action::LIGHT => self.toggle_panel(Chrome::Light, panel),
            _ if self.refuses(name) => Outcome::Repaint,
            action::CONTENTS | action::PRINT_PAGES | action::LANDMARKS => {
                self.index = self.index_for(name);
                if self.chrome == Chrome::Contents {
                    self.open_list(panel);
                } else {
                    self.set_chrome(Chrome::Contents, panel);
                }
                Outcome::Repaint
            }
            // Back to the book puts every panel away, the type panel too.
            action::BOOK | action::HIGHLIGHTS | action::LINKS | action::MARKING => {
                self.set_chrome(list_chrome(name), panel);
                Outcome::Repaint
            }
            action::HOLD => self.held_on_nothing(panel),
            action::APPEARANCE
                if self.chrome == Chrome::Controls
                    && (self.document.is_epub || self.document.is_text_book) =>
            {
                self.appearance = !self.appearance;
                Outcome::Repaint
            }
            action::FULL_PAGE => self.turn_full_page_over(panel),
            action::LIST_BACK => self.turn_list(false, panel),
            action::LIST_NEXT => self.turn_list(true, panel),
            action::LARGER => {
                let changed = self.larger(panel);
                self.resized(changed, "That is the largest size.")
            }
            _ if name.starts_with(action::SIZE) => {
                let Some(scale) = name
                    .strip_prefix(action::SIZE)
                    .and_then(|step| step.parse::<u8>().ok())
                    .and_then(TextScale::from_wire)
                else {
                    return Outcome::Elsewhere;
                };
                if scale == self.memory.scale {
                    return Outcome::Repaint;
                }
                self.set_scale(scale, panel);
                Outcome::Save
            }
            action::SMALLER => {
                let changed = self.smaller(panel);
                self.resized(changed, "That is the smallest size.")
            }
            action::BRIGHTER => Outcome::Light(self.brighter()),
            action::DIMMER => Outcome::Light(self.dimmer()),
            action::BOOKMARK => {
                self.toggle_bookmark();
                Outcome::Save
            }
            action::CLOSE => self.leave_page(panel),
            other => {
                if let Some(block) = target_of(other) {
                    if other.starts_with(action::MARK) {
                        self.toggle_highlight(block, panel);
                    } else if other.starts_with(action::PLACE) {
                        self.go_to_bookmark(block, panel);
                    } else if other.starts_with(action::LINK) {
                        self.follow(block, panel);
                    } else {
                        self.go_to(block, panel);
                    }
                    return Outcome::Save;
                }
                Outcome::Elsewhere
            }
        }
    }

    /// Applies an action that belongs to one of the screens drawn in place
    /// of the page: a held word, a search and the places it found.
    ///
    /// Apart from [`Self::act`] because each of those screens keeps its own
    /// state and answers its own names, and the one list of every name the
    /// reader knows had grown past what could be read in a sitting.
    fn act_beyond_the_page(&mut self, name: &str, panel: &DisplayMetrics) -> Option<Outcome> {
        if let Some(target) = name.strip_prefix(action::SUPPLEMENT) {
            let (file, id) = target.split_once('#').unwrap_or((target, ""));
            let doc = self.document.auxiliary.get(file)?;
            let at = if id.is_empty() {
                0
            } else {
                Locator::try_from(*doc.anchors.get(id)?).ok()?
            };
            let mut note = Self::open(
                doc.clone(),
                Memory {
                    at,
                    scale: self.memory.scale,
                    ..Memory::default()
                },
                panel,
            );
            note.offer_marks(false);
            self.set_chrome(Chrome::Links, panel);
            self.supplement = Some(Box::new(note));
            return Some(Outcome::Repaint);
        }
        // Nothing here finishes the layout of the book. Find, Saved and Links
        // used to, in this one callback, and on the reader a long novel
        // resumed near its end took that callback the whole of its layout to
        // answer, with the book frozen until it had. They open at once now and
        // leave out the page numbers they cannot know yet, as Contents does;
        // the layout carries on between taps and the next repaint after it
        // ends puts the numbers in.
        //
        // Go to is different: a page number and a count of pages is all that
        // screen is, so it waits for them, as the controls already do by not
        // offering it until the book is counted. A tap that reaches it anyway,
        // from a screen drawn before the counting began, is answered with the
        // controls as they are now.
        if self.layout_pending() && is_go_to(name) {
            if self.chrome == Chrome::GoTo {
                self.set_chrome(Chrome::Controls, panel);
            }
            return Some(Outcome::Repaint);
        }
        Some(match name {
            action::WORD_HIGHLIGHT
            | action::WORD_CLEAR
            | action::WORD_NOTE
            | action::WORD_BACK
            | action::WORD_NEXT
            | action::WORD_MENU
            | action::WORD_FULL
            | action::SELECTED
            | action::SELECTED_FIND => self.word_action(name, panel),
            action::FIND | action::FIND_AGAIN => self.find_action(name, panel),
            action::GO_TO
            | action::GO_TO_LESS
            | action::GO_TO_MORE
            | action::GO_TO_GO
            | action::GO_TO_DELETE => self.go_to_action(name, panel),
            _ if name.starts_with(action::GO_TO_DIGIT) => self.go_to_action(name, panel),
            action::RETURN => {
                if self.return_from_link(panel) {
                    Outcome::Save
                } else {
                    Outcome::Repaint
                }
            }
            _ if name.starts_with(action::FOUND) => self.go_to_found(name, panel),
            _ if name.starts_with(action::LINES) => self.line_action(name, panel),
            _ => return None,
        })
    }

    /// Turns the list in front of the book a page, stopping at either end.
    fn turn_list(&mut self, forward: bool, panel: &DisplayMetrics) -> Outcome {
        let Some(list) = self.list() else {
            return Outcome::Repaint;
        };
        let paging = self.paging_of(&list, panel).into_owned();
        // From the page showing in the list as it is now. One that has lost
        // pages since it opened (a larger type size, a mark taken off) still
        // remembers the old page, and turning back from there went through
        // pages that no longer exist before the screen changed at all.
        let final_page = paging.pages.len() - 1;
        let page = self.list_page.min(final_page);
        self.list_page = if forward {
            (page + 1).min(final_page)
        } else {
            page.saturating_sub(1)
        };
        self.list_paging = Some(paging);
        Outcome::Repaint
    }

    fn leave_page(&mut self, panel: &DisplayMetrics) -> Outcome {
        if self.navigation.is_empty() {
            return Outcome::Close;
        }
        self.set_chrome(Chrome::Hidden, panel);
        self.return_from_link(panel);
        Outcome::Save
    }

    /// Gives the page the panel, or gives the bar back.
    ///
    /// The panel goes away with it: the setting is about what the page looks
    /// like, and a reader cannot see what they changed through the panel that
    /// changed it. Saved rather than merely repainted, so the book reopens the
    /// way it was left.
    fn turn_full_page_over(&mut self, panel: &DisplayMetrics) -> Outcome {
        self.memory.full_page = !self.memory.full_page;
        // The page is a bar's height taller or shorter now.
        self.lay_out_again(panel);
        self.set_chrome(Chrome::Hidden, panel);
        Outcome::Save
    }

    fn note_action(&mut self, action: kobo_ui::ActionId, panel: &DisplayMetrics) -> Outcome {
        if let Some(note) = self.supplement.as_mut() {
            if (action == kobo_ui::ActionId::BACK
                && note.chrome == Chrome::Hidden
                && note.navigation.is_empty())
                || action == kobo_sdk::action_id(action::CLOSE)
            {
                self.set_chrome(Chrome::Hidden, panel);
            } else {
                note.act_on(action, panel);
            }
        }
        Outcome::Repaint
    }

    /// Whether Back has something to put away here before it leaves the book:
    /// a note, a panel, a definition, or the page a followed link came from.
    #[must_use]
    pub fn keeps_back(&self) -> bool {
        self.supplement.is_some() || self.chrome != Chrome::Hidden || !self.navigation.is_empty()
    }

    /// The same as [`Self::act`], for an application that is handed a hashed
    /// identifier rather than a name.
    ///
    /// Names are hashed on the way into a screen and the hash is what comes
    /// back, so there is no way to recover a name from one. The reader is the
    /// only thing that knows every name it might have put on a screen, so it
    /// is the only thing in a position to try them -- an application doing it
    /// would have to keep its own copy of that list in step, and the failure
    /// when it drifted would be a control that silently did nothing.
    pub fn act_on(&mut self, action: kobo_ui::ActionId, panel: &DisplayMetrics) -> Outcome {
        if self.supplement.is_some() {
            return self.note_action(action, panel);
        }
        // An open field is the runtime's while it is up, and what comes back
        // from it is an answer rather than a tap on anything drawn here.
        if let Some(outcome) = self.note_typed(action, panel) {
            return outcome;
        }
        if let Some(outcome) = self.find_typed(action, panel) {
            return outcome;
        }
        // A tap off an open panel arrives as Back from the scrim, and puts
        // the panel away. Passed on, it closed the book under the reader.
        // Back from anything else drawn over the page does the same: a
        // definition, a list or a field is somewhere the reader went from the
        // page, and the page is where Back from it leads.
        if action == kobo_ui::ActionId::BACK && self.chrome != Chrome::Hidden {
            self.set_chrome(Chrome::Hidden, panel);
            return Outcome::Repaint;
        }
        if action == kobo_ui::ActionId::BACK && !self.navigation.is_empty() {
            self.return_from_link(panel);
            return Outcome::Save;
        }
        if let Some(address) = self.pressed_link(action).map(str::to_owned) {
            self.set_chrome(Chrome::Visit, panel);
            self.visiting = Some(address);
            return Outcome::Repaint;
        }
        let mut names: Vec<String> = vec![
            action::FORWARD.into(),
            action::BACK.into(),
            action::CONTROLS.into(),
            action::APPEARANCE.into(),
            action::BOOK.into(),
            action::LIGHT.into(),
            action::FULL_PAGE.into(),
            action::CLOSE.into(),
            action::LARGER.into(),
            action::SMALLER.into(),
            action::BRIGHTER.into(),
            action::DIMMER.into(),
            action::BOOKMARK.into(),
            action::HIGHLIGHTS.into(),
            action::MARKING.into(),
            action::CONTENTS.into(),
            action::LANDMARKS.into(),
            action::PRINT_PAGES.into(),
            action::LINKS.into(),
            action::LIST_BACK.into(),
            action::LIST_NEXT.into(),
            action::WORD_HIGHLIGHT.into(),
            action::WORD_CLEAR.into(),
            action::WORD_NOTE.into(),
            action::WORD_MENU.into(),
            action::WORD_FULL.into(),
            action::WORD_BACK.into(),
            action::WORD_NEXT.into(),
            action::LINES_PUBLISHED.into(),
            action::LINES_JUSTIFIED.into(),
            action::LINES_RAGGED.into(),
            action::SELECTED.into(),
            action::SELECTED_FIND.into(),
            action::HOLD.into(),
            action::FIND.into(),
            action::FIND_AGAIN.into(),
            action::RETURN.into(),
            action::GO_TO.into(),
            action::GO_TO_LESS.into(),
            action::GO_TO_MORE.into(),
            action::GO_TO_GO.into(),
            action::GO_TO_DELETE.into(),
        ];
        if self.chrome == Chrome::GoTo {
            names.extend(Self::go_to_keys());
        }
        if self.chrome == Chrome::Found {
            for index in 0..self.find.count() {
                names.push(format!("{}{index}", action::FOUND));
            }
        }
        // Every size there is, rather than a hard-coded three. The stepper's
        // ends name the size either side of the one in force, so a range that
        // grew without this list growing with it left the two controls tapping
        // at nothing.
        for scale in kobo_ui::TextScale::STEPS {
            names.push(format!("{}{}", action::SIZE, scale.wire_value()));
        }
        self.add_destinations(&mut names);
        let Some(name) = names
            .into_iter()
            .find(|name| kobo_sdk::action_id(name) == action)
        else {
            return Outcome::Elsewhere;
        };
        self.act(&name, panel)
    }

    fn add_destinations(&self, names: &mut Vec<String>) {
        // Only the blocks that are actually on a screen right now, so this
        // stays a few dozen comparisons rather than one per block in a novel.
        for (block, _) in self.markable() {
            names.push(format!("{}{block}", action::MARK));
        }
        for block in &self.memory.highlights {
            names.push(format!("{}{block}", action::GO));
        }
        for block in &self.memory.bookmarks {
            names.push(format!("{}{block}", action::PLACE));
        }
        // A note leads back to where its passage starts, and that paragraph
        // need not be marked or bookmarked as well, so it is named here in its
        // own right. Left out, a note in the list was a row that did nothing.
        for annotation in self.memory.annotations.values() {
            names.push(format!("{}{}", action::GO, annotation.range.start.block));
        }
        for entry in self
            .document
            .contents
            .iter()
            .chain(&self.document.landmarks)
            .chain(&self.document.print_pages)
        {
            names.push(format!("{}{}", action::GO, entry.block));
        }
        for (_, name) in self.links_here() {
            names.push(name);
        }
    }

    fn resized(&mut self, possible: bool, refusal: &str) -> Outcome {
        if possible {
            Outcome::Save
        } else {
            self.report(refusal);
            Outcome::Repaint
        }
    }

    /// Draws whatever the reader should be looking at.
    #[must_use]
    pub fn screen(&self, title: &str) -> Screen {
        if let Some(note) = &self.supplement {
            return note.screen("Notes");
        }
        match self.chrome {
            Chrome::Word if self.inline_definition() => {
                let definition = self.book_screen(title);
                // Match the page behind the popover, which has no status band.
                return if fits_with(&definition, &self.panel, &kobo_ui::Chrome::with_back(true)) {
                    definition
                } else {
                    self.word_screen(title)
                };
            }
            Chrome::Word => return self.word_screen(title),
            Chrome::Note => return self.note_screen(title),
            Chrome::Find => return self.find_screen(title),
            Chrome::GoTo => return self.go_to_screen(title),
            Chrome::Found if self.is_searching() => return self.searching_screen(title),
            _ => {}
        }
        if let Some(list) = self.list() {
            list.screen(title, self.list_page, &self.paging_of(&list, &self.panel))
        } else {
            let mut screen = self.book_screen(title);
            screen.book_margins = self.document.is_epub || self.document.is_text_book;
            screen
        }
    }

    /// The list drawn in place of the page, when one is.
    fn list(&self) -> Option<List> {
        match self.chrome {
            Chrome::Highlights => Some(self.marks_list()),
            Chrome::Contents => Some(self.contents_list()),
            Chrome::Links => Some(self.links_list()),
            Chrome::Marking => Some(self.marking_list()),
            Chrome::Found if !self.is_searching() => Some(self.found_list()),
            Chrome::Controls
            | Chrome::Light
            | Chrome::Hidden
            | Chrome::Word
            | Chrome::Selected
            | Chrome::Visit
            | Chrome::Note
            | Chrome::Find
            | Chrome::Found
            | Chrome::GoTo => None,
        }
    }

    /// Which page of how many, for the controls and for the foot of a page
    /// that keeps one.
    ///
    /// It used to sit at the foot with an arrow either side, a strip of the
    /// panel a finger tall taken from every page to repeat what the sides of
    /// the page already do. The arrows are gone for good. What a page that
    /// keeps its bar carries now is one quiet line and no control, which the
    /// `place` module sets. One page has no place worth stating, so it says
    /// nothing rather than "1 of 1".
    fn place_in_book(&self) -> Option<(u16, u16)> {
        if self.layout_pending() {
            return None;
        }
        let pages = self.page_count();
        if pages <= 1 {
            return None;
        }
        let page = u16::try_from(self.page_number()).unwrap_or(u16::MAX);
        let total = u16::try_from(pages).unwrap_or(u16::MAX);
        Some((page, total))
    }

    fn page_content(&self, mut screen: ScreenBuilder) -> ScreenBuilder {
        let pieces = self.page();
        if pieces.first().is_some_and(|p| p.right_leaf.is_some()) {
            return self.facing_content(screen);
        }
        if self.spread() {
            return self.spread_content(screen);
        }
        if let Some(leaf) = self.title_leaf(&screen, pieces) {
            return leaf;
        }
        let mut at = 0;
        while let Some(piece) = pieces.get(at) {
            at += 1;
            // A figure, the caption under it and the paragraph after it were
            // separated by the one gap the layout puts between any two nodes,
            // so a plate and its three lines of caption ran together into a
            // single grey slab and none of it read as a thing set into the
            // page rather than more of the page. The group is given air on
            // both sides of it; the lines inside keep the gap they had.
            //
            // Nothing at the top or bottom of a page: the margin there is
            // already the separation, and a spacer would spend a line of
            // reading on saying so twice.
            if at > 1 && columns::vertical(&self.document, index_of(piece.block)).is_none() {
                if let Some(space) =
                    space_before(&self.document, &pieces[..at - 1], piece.block, piece.kind)
                {
                    screen = screen.spacer(space);
                }
            }
            if matches!(piece.kind, Kind::Contents(_)) {
                let start = at - 1;
                while pieces
                    .get(at)
                    .is_some_and(|p| matches!(p.kind, Kind::Contents(_)))
                {
                    at += 1;
                }
                screen = self.contents_on_paper(screen, &pieces[start..at]);
                continue;
            }
            // Rows are gathered back into the table they were cut out of.
            // Every row of it has to be handed over at once, because the
            // columns can only be lined up by something that can see all of
            // them -- which is the whole reason a table is not just prose.
            if let Kind::Row { .. } = piece.kind {
                let (rows, weights, next) = gather_table(&self.document, pieces, at - 1);
                at = next;
                screen = screen.table(rows, weights);
                continue;
            }
            screen = match piece.kind {
                Kind::Heading(level) => {
                    if at == 1 && opens_a_chapter(&self.document, piece.block, piece.kind) {
                        for _ in 0..CHAPTER_DROP {
                            screen = screen.spacer(kobo_ui::Space::Large);
                        }
                    }
                    self.display_heading(screen, piece, level, at == 1)
                }
                Kind::Subhead => self
                    .subhead(screen, piece)
                    .with_formulae(self.formulae_in(piece)),
                Kind::Marked | Kind::Quote => screen.quote(HIGHLIGHT_DEPTH, piece.text.clone()),
                // An item is a paragraph that stands where its list puts it,
                // and is set as one: its links are pressed and its words
                // held as a paragraph's are.
                Kind::Item | Kind::Body | Kind::Preformatted => self.prose(screen, piece),
                // In the fixed-pitch face, on the panel a command is set on:
                // the one place in the toolkit where a line is kept exactly
                // as written and broken only where a terminal would break
                // it. Set as prose, a listing lost the alignment that makes
                // it readable and its long lines were broken at hyphens and
                // slashes as though they were sentences.
                Kind::Listing => {
                    let role = self
                        .document
                        .rich
                        .get(&index_of(piece.block))
                        .and_then(|r| r.style.code_language.as_deref())
                        .and_then(kobo_ui::CodeSyntax::for_language)
                        .map_or(kobo_ui::QuoteRole::Command, kobo_ui::QuoteRole::Listing);
                    screen.quote_as(0, role, piece.text.clone())
                }
                // In the face of the book, a size down and in the quiet
                // tone. A caption was drawn in the interface face, so under
                // every picture the page changed typeface for a line, and it
                // was measured at one size and drawn at another.
                Kind::Caption | Kind::Small => screen.byline(0, piece.text.clone()),
                Kind::Picture => {
                    // The handle is the application's to supply, because
                    // handing pixels to the runtime needs a `Context` and this
                    // is a view over a document rather than an application.
                    // Until one arrives, or when the picture will not decode,
                    // what the book said the picture shows is better than a
                    // gap the reader cannot account for.
                    //
                    // No rule round it. A hairline box round a photograph is
                    // a second, greyer edge beside the photograph's own, and
                    // round a diagram on white it frames a rectangle of
                    // paper. The air a plate is given says where it stops.
                    let fixed = matches!(self.document.blocks.get(index_of(piece.block)),
                        Some(Block::Picture {name, ..}) if name.starts_with(kobo_doc::epub::FIXED_PREFIX));
                    match self.picture_for(piece.block) {
                        Some(drawn) if fixed && self.memory.full_page => {
                            self.cover_page(screen, drawn)
                        }
                        None if fixed && piece.text.is_empty() => screen.fill(),
                        Some(drawn)
                            if piece.block == 0
                                && pieces.len() == 1
                                && self.memory.full_page
                                && self.illustration_at(0)
                                && matches!(
                                    self.document.blocks.get(1),
                                    None | Some(Block::Break)
                                ) =>
                        {
                            self.cover_page(screen, drawn)
                        }
                        Some(drawn) => {
                            screen.unframed_picture(drawn, piece.plate_mm.unwrap_or(MAX_PICTURE_MM))
                        }
                        None if piece.text.is_empty() => screen,
                        // A figure's description is writing *about* the page
                        // and is set as such. A displayed formula's is the
                        // page: it is the mathematics, written out in a line
                        // instead of typeset, and setting it in the smaller
                        // grey of a caption would demote a sentence of the
                        // paper for the length of time its picture takes to
                        // arrive -- or permanently, on a build that cannot
                        // draw formulae at all.
                        None if !self.illustration_at(piece.block) => {
                            screen.text(piece.text.clone())
                        }
                        None => screen.secondary(piece.text.clone()),
                    }
                }
                Kind::Rule => screen.divider(),
                Kind::Break => screen.spacer(kobo_ui::Space::Small),
                Kind::Contents(_) | Kind::Row { .. } => screen,
            };
        }
        screen
    }

    /// Whether the page is one picture and nothing else, such as a cover.
    /// It is looked at, so nothing is written under it.
    pub(crate) fn is_a_plate(&self) -> bool {
        matches!(self.page(), [only] if only.kind == Kind::Picture)
    }

    fn page_notice(&self) -> Option<(BannerLevel, &str)> {
        if let Some(message) = &self.problem {
            Some((self.problem_level, message))
        } else if self.pending && self.near_downloaded_end() {
            // While another chunk is on its way this isn't a truncated book.
            Some((
                BannerLevel::Info,
                "The next part of the book is still downloading.",
            ))
        } else if self.cut && !self.can_go_forward() {
            Some((
                BannerLevel::Attention,
                "This copy is incomplete. The rest of the book is missing.",
            ))
        } else {
            None
        }
    }

    fn ordinary_screen(&self, title: &str) -> Screen {
        let mut screen = ScreenBuilder::new("reader")
            .reading(true)
            .owns_back(!self.navigation.is_empty())
            .text_scale(self.memory.scale)
            // The book's name, ellipsised if it must be. The place is said at
            // the foot, where a Kobo reader looks for it, which leaves the bar
            // for the one thing a top bar is for.
            .top_bar(title.to_owned())
            // A visible way in, as well as the middle column. A gesture nobody
            // is told about is a feature nobody has: every setting behind this
            // was built and shipped and could not be reached with a finger.
            //
            // The light is its own control rather than a row inside the type
            // panel. Brightness is judged against the page, and the type panel
            // is large enough to hide it.
            .top_bar_glyph(action::LIGHT, "Front light", kobo_ui::Glyph::Light)
            .top_bar_action(
                action::CONTROLS,
                if self.document.is_epub || self.document.is_text_book {
                    "Menu"
                } else {
                    "Aa"
                },
            );
        if let Some(font) = self.publisher_font {
            screen = screen.reading_font(font);
        }
        screen = self.page_content(screen);
        let notice = self.page_notice();
        if let Some((level, message)) = notice {
            screen = screen.banner(level, message.to_owned());
        }
        // Only the reader's own notices reserve room for both the
        // message and the place. A download warning replaces the place.
        if self.problem.is_some() || notice.is_none() {
            screen = self.with_place(screen);
        }
        // The gesture is what gets used; the bar is how anyone learns the
        // gesture is there. Tapping the side of the panel turns the page on
        // every Kobo ever made, and a reader holding one already knows that.
        // The middle column is the way to the controls, which is the only
        // thing on this screen a reader cannot otherwise get at.
        let (left, right) = if self.document.right_to_left == Some(true) {
            (action::FORWARD, action::BACK)
        } else {
            (action::BACK, action::FORWARD)
        };
        screen = screen
            .page_turns(left, right)
            .reading_menu(action::CONTROLS);
        screen = self.marking_by_hand(screen);
        if self.chrome == Chrome::Hidden {
            // No panel over the page: a book, the reader's own hands, and the
            // muted place at the foot when the bar is kept. This is the point
            // of the reading screen.
            // Every point in a contents row is a link. Leave a visible
            // Menu independent of the middle-column gesture on those pages.
            let rows = self
                .page()
                .iter()
                .any(|piece| matches!(piece.kind, Kind::Contents(_)));
            return screen
                .build()
                .with_auto_hidden_top_bar(self.memory.full_page && !rows);
        }
        // A panel over the page rather than a bar under it. A bar takes its
        // height out of the content, so opening the controls repaginated the
        // book and the page appeared to turn under the reader's finger: they
        // asked for the type size and got a different page. A popover is drawn
        // on top, so the words stay exactly where they were, which is the only
        // way to judge a change of size against them.
        //
        // It also holds more than five things, which the bar could not: the
        // bar dropped its sixth control silently.
        //
        // On a page measured without the bar, the bar the panel hangs from is
        // drawn over the page too. Laid out above it, it pushed the page down
        // and the last lines were cut off for as long as the panel was open.
        match self.chrome {
            Chrome::Light => screen.popover(action::LIGHT, |panel| Self::light_panel(self, panel)),
            Chrome::Selected => {
                screen.popover(action::SELECTED, |panel| self.selection_menu(panel))
            }
            Chrome::Word => screen.popover(action::SELECTED, |panel| self.definition_menu(panel)),
            Chrome::Visit => self.visit_box(screen),
            _ => screen.popover(action::CONTROLS, |panel| self.controls_panel(panel)),
        }
        .build()
        .with_auto_hidden_top_bar(self.memory.full_page)
    }

    /// What the light control opens: the front light and nothing else.
    fn light_panel(&self, panel: ScreenBuilder) -> ScreenBuilder {
        let light = self.memory.light.unwrap_or(0);
        panel
            .stepper(
                format!("Brightness  {light}%"),
                action::DIMMER,
                Glyph::Minus,
                action::BRIGHTER,
                Glyph::Plus,
            )
            .stepper_ends(light > 0, light < 100)
            .stepper_track(light)
    }

    /// Keep navigation close at hand while reading. EPUB layout settings
    /// share the same shelf and leave the underlying page in place.
    fn page_label(&self, page: u16, total: u16) -> String {
        let mut label = format!("Page {page} of {total}");
        if let Some(print) = self
            .document
            .print_pages
            .iter()
            .rev()
            .find(|entry| entry.block <= index_of(self.top()))
        {
            if print.title.chars().count() <= 8 && self.panel.width >= 900 {
                label.push_str(&format!("  ·  Print {}", print.title));
            }
        }
        label
    }

    fn controls_panel(&self, panel: ScreenBuilder) -> ScreenBuilder {
        let panel = if self.document.is_epub || self.document.is_text_book {
            if self.appearance {
                let panel = panel.inline_action(action::APPEARANCE, "Reading controls");
                return self.type_controls(panel).controls(1, [self.bar_control()]);
            }
            self.chapter_strip(panel)
        } else {
            panel
        };
        // The place is said on a line that is also the way to change it: a
        // reader who opens this panel to see how far in they are is the one
        // who then wants to be somewhere else, and the two belong together.
        // In words, because there is no picture for going to a page that
        // anybody would know without being told.
        let panel = match self.place_in_book() {
            Some((page, total)) => {
                type Slot = Box<dyn FnOnce(ScreenBuilder) -> ScreenBuilder>;
                let label = self.page_label(page, total);
                let place: Slot = Box::new(move |slot| slot.text(label));
                let go: Slot = Box::new(|slot| slot.inline_action(action::GO_TO, "Go to page"));
                panel.band(
                    kobo_ui::BandAlign::Middle,
                    [
                        (kobo_ui::SlotWidth::Fill, place),
                        (kobo_ui::SlotWidth::Natural, go),
                    ],
                )
            }
            None => panel,
        };
        // After a jump, the way back is said here in words as well as being
        // what Back does. A reader who followed a search across the book and
        // read on for a page has no bar in front of them to say Back still
        // leads to where they were, and this panel is where they look to find
        // out where they are.
        let panel = match self.way_back() {
            Some(page) => panel.inline_action(action::RETURN, format!("Back to page {page}")),
            None if !self.navigation.is_empty() => {
                panel.inline_action(action::RETURN, "Back to previous location")
            }
            None => panel,
        };
        let panel = if self.document.is_epub || self.document.is_text_book {
            panel
        } else {
            self.type_controls(panel)
        };

        // Keep the names short enough to read alongside one another. The
        // shelf gives the icon and its name the same touch target.
        let mut row = Vec::new();
        match self.kept {
            Some(false) => row.push((action::KEEP.to_owned(), "Save article", Glyph::Download)),
            Some(true) => row.push((action::KEEP.to_owned(), "In library", Glyph::Check)),
            None => {}
        }
        if self.offers_marks {
            row.push((
                action::BOOKMARK.to_owned(),
                if self.is_bookmarked() {
                    "Bookmarked"
                } else {
                    "Bookmark"
                },
                Glyph::Bookmark,
            ));
            if !self.markable().is_empty() {
                row.push((action::MARKING.to_owned(), "Mark text", Glyph::Tag));
            }
        }
        // Offered only for a book that published its own contents. A button
        // that opens an empty list is a dead end somebody has to back out of,
        // and the parts worked out from headings are not a contents list. Nor
        // is one with a single place in it, as an article has.
        let is_article = self.kept.is_some() && self.document.contents.len() < 2;
        if self.indexes().iter().any(|(_, _, items)| !items.is_empty()) && !is_article {
            row.push((action::CONTENTS.to_owned(), "Contents", Glyph::Book));
        }
        // Offered only where there is somewhere to go from, so the control
        // appears on the pages that have footnotes and stays out of the way
        // on the ones that do not.
        if !self.links_here().is_empty() {
            row.push((action::LINKS.to_owned(), "Links", Glyph::Globe));
        }
        if self.offers_marks {
            row.push((action::HIGHLIGHTS.to_owned(), "Saved", Glyph::Note));
        }
        if self.offers_keep && self.kept.is_none() {
            row.push((action::KEEP.to_owned(), "Save", Glyph::Download));
        }
        // A lens, which is what every search anywhere is drawn as. The words
        // to look for are typed, so this is the one control here that leads
        // to a keyboard, and it says nothing until it has been asked.
        row.push((action::FIND.to_owned(), "Find", Glyph::Search));
        if self.document.is_epub || self.document.is_text_book {
            row.push((action::APPEARANCE.to_owned(), "Layout", Glyph::Settings));
        } else {
            row.push(self.bar_control());
        }
        // Use a single line across the reading shelf when the panel allows.
        // The runtime wraps the row when its labels need more room.
        if self.document.is_epub || self.document.is_text_book {
            row.sort_by_key(|(name, _, _)| match name.as_str() {
                action::CONTENTS => 0,
                action::FIND => 1,
                action::MARKING => 2,
                action::BOOKMARK => 3,
                action::HIGHLIGHTS => 4,
                action::APPEARANCE => 6,
                _ => 5,
            });
        }
        let columns = u8::try_from(row.len()).unwrap_or(5);
        // A filled ribbon confirms the bookmark even on icon-only runtimes.
        panel
            .controls(columns, row)
            .control_on(action::BOOKMARK, self.is_bookmarked())
    }

    fn bar_control(&self) -> (String, &'static str, Glyph) {
        // Named rather than gestured. The bar is what teaches the tap that
        // opens this panel, so the reader who gives it up should be one who
        // has already found their way here and can read what they are turning
        // off. It says what the next tap does, not what is true now, which is
        // the one wording that never leaves somebody guessing which state they
        // are looking at.
        (
            action::FULL_PAGE.to_owned(),
            if self.memory.full_page {
                "Show bar"
            } else {
                "Full page"
            },
            Glyph::Reader,
        )
    }

    fn type_controls(&self, panel: ScreenBuilder) -> ScreenBuilder {
        // A stepper rather than the three named sizes this used to offer.
        // Naming them said where the reader was in one glance, which is worth
        // something, but it cost three full-width boxes stacked down the panel
        // and it fixed the range at three: somebody who found "Standard" a
        // shade too small had nowhere to go but a size half again as large.
        // Nine steps of ten percent, walked a notch at a time, is the shape
        // every other device gives this setting, and it fits on one line.
        let scale = self.memory.scale;
        let smaller = scale.smaller().unwrap_or(scale);
        let larger = scale.larger().unwrap_or(scale);
        let panel = panel
            .stepper(
                format!("Text size  {}%", scale.percent()),
                format!("{}{}", action::SIZE, smaller.wire_value()),
                Glyph::Minus,
                format!("{}{}", action::SIZE, larger.wire_value()),
                Glyph::Plus,
            )
            .stepper_ends(scale.smaller().is_some(), scale.larger().is_some())
            .stepper_track(
                u8::try_from(scale.step().saturating_mul(100) / (TextScale::STEPS.len() - 1))
                    .unwrap_or(100),
            );
        self.line_choices(panel)
    }

    /// Where this page points, each line a way there.
    ///
    /// The words themselves are tappable now, and this is still here: a
    /// footnote marker is a single character set above the line, and a finger
    /// on a reflective panel is a poor instrument for one. What the underlined
    /// run gives is a target the width of the words rather than the width of
    /// the marker; what this gives is every destination on the page at a size
    /// nobody has to aim at, which is the same answer the marking screen
    /// already gives for choosing a paragraph.
    fn links_list(&self) -> List {
        let entries: Vec<Entry> = self
            .links_here()
            .into_iter()
            .map(|(text, name)| {
                let target = target_of(&name);
                let mut entry = Entry::new(None, name, &text);
                match target {
                    // A page counted while the book is still being laid out
                    // is a page of the stretch laid out so far, not of the
                    // book. Said as nothing until the count is real.
                    Some(block) if !self.layout_pending() => {
                        entry.trailing = format!("Page {}", self.page_holding(block) + 1);
                    }
                    Some(_) => {}
                    None => entry.icon = Some(Glyph::Globe),
                }
                entry
            })
            .collect();
        List {
            name: "reader-links",
            heading: "Links on this page",
            intro: entries
                .is_empty()
                .then_some("There are no links on this page.".into()),
            entries,
            bar: Vec::new(),
            top: None,
            current: 0,
        }
    }

    /// The links the document makes, with those that leave it where somebody
    /// has said they can be followed.
    fn every_link(&self) -> impl Iterator<Item = &kobo_doc::Link> {
        let outside: &[kobo_doc::Link] = if self.visits.is_some() {
            &self.document.outside
        } else {
            &[]
        };
        self.document.links.iter().chain(outside)
    }

    fn link_action(&self, link: &kobo_doc::Link) -> Option<String> {
        if let Some(block) = self.document.destination(link) {
            return Some(format!("{}{block}", action::LINK));
        }
        let target = link.target.trim();
        let (file, id) = target.split_once('#').unwrap_or((target, ""));
        if let Some(doc) = self.document.auxiliary.get(file) {
            return (id.is_empty() || doc.anchors.contains_key(id))
                .then(|| format!("{}{target}", action::SUPPLEMENT));
        }
        let action_for = |url: String| {
            if self.visits.is_some() {
                format!("{}{url}", action::VISIT)
            } else {
                url
            }
        };
        if kobo_sdk::is_web_url(target) {
            return Some(action_for(target.to_owned()));
        }
        if target.is_empty() || target.starts_with('#') || target.contains('\\') {
            return None;
        }
        let mut url = kobo_doc::address::resolve(self.web_source.as_deref()?, target)?;
        // Fetching strips fragments. A link handed to Browse needs its anchor.
        if let Some((_, fragment)) = target.split_once('#') {
            url.push('#');
            url.push_str(fragment);
        }
        kobo_sdk::is_web_url(&url).then(|| action_for(url))
    }

    /// Where inside one paragraph the links are, and what each one answers.
    ///
    /// A link whose words cannot be found in this piece -- on the page after,
    /// or rewritten by the parser -- is simply left out, and the list under
    /// "Links on this page" still has it.
    fn links_in(&self, piece: &Piece) -> Vec<(String, usize, usize)> {
        let mut found: Vec<(String, usize, usize)> = Vec::new();
        for link in self.every_link() {
            if Locator::try_from(link.block) != Ok(piece.block) {
                continue;
            }
            let Some(name) = self.link_action(link) else {
                continue;
            };
            let Some((start, end)) = words_of(link, piece) else {
                continue;
            };
            // Two links over the same words would draw two underlines in the
            // same place and give the second one a target the first covers.
            if found.iter().any(|(_, from, to)| start < *to && *from < end) {
                continue;
            }
            found.push((name, start, end));
        }
        found
    }

    /// The links whose words are on the page being read, and where they go.
    fn links_here(&self) -> Vec<(String, String)> {
        let Some(page) = self.pages.get(self.page) else {
            return Vec::new();
        };
        // By the blocks that are on the page, and not by the first and the
        // last of them: a picture that waited for this page stands among
        // blocks that come after it in the book, so the two ends of a page
        // do not bound what is on it. Taken as a range, a page that ended
        // on such a picture's caption had its ends the wrong way round and
        // offered none of its links.
        let here: BTreeSet<Locator> = page.iter().map(|piece| piece.block).collect();
        let mut found: Vec<(String, String)> = Vec::new();
        if let Some(url) = &self.web_source {
            found.push(("Open original in Browse".into(), url.clone()));
        }
        for link in self.every_link() {
            let Ok(at) = Locator::try_from(link.block) else {
                continue;
            };
            if !here.contains(&at) {
                continue;
            }
            let Some(name) = self.link_action(link) else {
                continue;
            };
            // The original already has a dedicated entry above the page links.
            if self.web_source.as_ref() == Some(&name) {
                continue;
            }
            if !found
                .iter()
                .any(|(text, target)| *text == link.text && *target == name)
            {
                found.push((link.text.clone(), name));
            }
        }
        found
    }

    /// The book's own table of contents, each line a way into it.
    ///
    /// Nesting is drawn with an indent rather than a heading per level: a
    /// reference work nests three deep, and a heading for every part would
    /// leave a screen that is mostly headings.
    fn indexes(&self) -> [(&'static str, &'static str, &[kobo_doc::Contents]); 3] {
        [
            (action::CONTENTS, "Contents", &self.document.contents),
            (action::LANDMARKS, "Landmarks", &self.document.landmarks),
            (
                action::PRINT_PAGES,
                "Print pages",
                &self.document.print_pages,
            ),
        ]
    }

    fn index_for(&self, name: &str) -> &'static str {
        let available = || {
            self.indexes()
                .into_iter()
                .filter(|(_, _, items)| !items.is_empty())
        };
        available()
            .find(|(id, _, _)| *id == name)
            .or_else(|| available().next())
            .map_or(action::CONTENTS, |(id, _, _)| id)
    }

    fn contents_list(&self) -> List {
        let top = usize::try_from(self.top()).unwrap_or(usize::MAX);
        let indexes = self.indexes();
        let (_, heading, contents) = indexes
            .into_iter()
            .find(|(id, _, _)| *id == self.index)
            .unwrap_or(indexes[0]);
        let bar = indexes
            .into_iter()
            .filter(|(id, _, items)| *id != self.index && !items.is_empty())
            .map(|(id, label, _)| (id, label))
            .collect();
        let current = contents.iter().rposition(|entry| entry.block <= top);
        // Index the chapter starts in one pass. Looking for each chapter
        // separately would scan a long novel once per contents entry.
        let mut starts: BTreeMap<_, _> = contents.iter().map(|entry| (entry.block, None)).collect();
        for (page, pieces) in self.pages.iter().enumerate() {
            for piece in pieces {
                if let Some(start) = starts.get_mut(&index_of(piece.block)) {
                    start.get_or_insert(page + 1);
                }
            }
        }
        List {
            name: "reader-contents",
            heading,
            intro: None,
            entries: contents
                .iter()
                .enumerate()
                .map(|(index, chapter)| {
                    let indent = "\u{2003}".repeat(usize::from(chapter.depth.min(3)));
                    let mut entry = Entry::new(
                        None,
                        format!("{}{}", action::GO, chapter.block),
                        &format!("{indent}{}", chapter.title),
                    );
                    if Some(index) == current {
                        entry.icon = Some(Glyph::Book);
                    }
                    if let Some(page) = starts[&chapter.block].filter(|_| !self.layout_pending()) {
                        entry.trailing = format!("Page {page}");
                    }
                    entry
                })
                .collect(),
            bar,
            top: None,
            current: current.unwrap_or(0),
        }
    }

    fn marks_list(&self) -> List {
        let marks = self.highlights();
        let places = self.bookmarks();
        let annotations = self.annotations();
        let mut entries = Vec::new();
        for annotation in annotations {
            let selected = self.text_in(annotation.range).map_or_else(
                || "Unavailable passage".to_owned(),
                |text| first_words(&text),
            );
            let mut entry = Entry::new(
                Some("Highlights and notes"),
                format!("{}{}", action::GO, annotation.range.start.block),
                &selected,
            );
            entry.icon = Some(Glyph::Note);
            if let Some(note) = &annotation.note {
                entry.summary = kobo_ui::drawable_in(&first_words(note), Face::Text).into_owned();
            }
            entries.push(entry);
        }
        for (block, text) in marks {
            let mut entry = Entry::new(
                Some("Marked passages"),
                format!("{}{block}", action::GO),
                &text,
            );
            entry.icon = Some(Glyph::Quote);
            entries.push(entry);
        }
        for (block, text) in places {
            let mut entry = Entry::new(
                Some("Bookmarks"),
                format!("{}{block}", action::PLACE),
                &text,
            );
            entry.icon = Some(Glyph::Bookmark);
            // As in the contents: no page until the pages are all counted.
            if let Some(page) = self.bookmark_page(block).filter(|_| !self.layout_pending()) {
                entry.trailing = format!("Page {}", page + 1);
            }
            entries.push(entry);
        }
        let mut bar = vec![
            (action::BOOK, "Back to the book"),
            (
                action::BOOKMARK,
                if self.is_bookmarked() {
                    "Remove bookmark"
                } else {
                    "Bookmark this page"
                },
            ),
        ];
        if !self.markable().is_empty() {
            bar.push((action::MARKING, "Mark a paragraph"));
        }
        List {
            name: "reader-marks",
            heading: "Saved",
            intro: entries.is_empty().then_some(
                "Nothing is marked in this book yet. Mark a paragraph to keep the words, or bookmark a page to keep your place.".into(),
            ),
            entries,
            bar,
            // Offered where the reader is looking at what would be copied,
            // and only when there is something to copy and somebody able to
            // make the copy.
            top: (self.offers_copy && self.has_notes())
                .then_some((action::SAVE_COPY, "Save a copy")),
            current: 0,
        }
    }

    /// The paragraphs on this page, each a tap away from being marked.
    fn marking_list(&self) -> List {
        let entries = self
            .markable()
            .into_iter()
            .map(|(block, text)| {
                let mut entry = Entry::new(None, format!("{}{block}", action::MARK), &text);
                if self.memory.highlights.contains(&block) {
                    entry.icon = Some(Glyph::Check);
                    entry.trailing = "Marked".into();
                }
                entry
            })
            .collect();
        List {
            name: "reader-marking",
            heading: "Mark text",
            intro: Some("Tap a paragraph to mark it. Tap again to undo.".into()),
            entries,
            bar: vec![
                (action::BOOK, "Back to the book"),
                (action::HIGHLIGHTS, "Saved"),
            ],
            top: None,
            current: 0,
        }
    }
}

/// A list the reader draws in place of the page: the contents, the notes, the
/// links on a page, the paragraphs that can be marked.
///
/// Paged, because every one of them can outgrow the panel. Pride and
/// Prejudice lists sixty-three chapters, and drawn as one screen the panel
/// showed nine and dropped the other fifty-four without a word: the chapters
/// past the fold were in the book and could not be reached from here.
struct List {
    name: &'static str,
    heading: &'static str,
    /// Said above the entries, on every page of them.
    intro: Option<std::borrow::Cow<'static, str>>,
    entries: Vec<Entry>,
    bar: Vec<(&'static str, &'static str)>,
    /// One more thing to do with the whole list, set in the bar above it
    /// because the band below holds three and those are taken.
    top: Option<(&'static str, &'static str)>,
    /// The entry the list opens showing.
    current: usize,
}

/// One line of a [`List`].
struct Entry {
    /// The heading it sits under, said again at the top of a page the
    /// section spills onto: a page of bookmarks under no heading reads as
    /// more of whatever the last page was.
    section: Option<&'static str>,
    action: String,
    label: String,
    summary: String,
    trailing: String,
    /// A meaningful state or kind replaces the ordinal when one is available.
    icon: Option<Glyph>,
}

impl Entry {
    fn new(section: Option<&'static str>, action: String, label: &str) -> Self {
        Self {
            section,
            action,
            label: kobo_ui::drawable_in(label, Face::Reading).into_owned(),
            summary: String::new(),
            trailing: String::new(),
            icon: None,
        }
    }
}

/// How a [`List`] falls into pages on one panel.
#[derive(Clone, Debug)]
struct Paging {
    /// What it was measured from: the entries, what is drawn round them and
    /// the panel. A list with the same key measures the same, so turning a
    /// page does not lay every entry out again.
    key: u64,
    /// Never empty: a list with nothing in it is one page saying so.
    pages: Vec<std::ops::Range<usize>>,
    /// Labels cut short to fit a page on their own, by entry.
    shortened: BTreeMap<usize, String>,
}

impl Paging {
    /// Whether these pages are of a list of `count` entries, which a list
    /// whose key happened to match one of a different length would not be.
    fn covers(&self, count: usize) -> bool {
        self.pages.last().is_some_and(|shown| shown.end == count)
    }
}

impl List {
    /// Page `page` of this list as `paging` cut it, or its last page when
    /// there are fewer.
    fn screen(&self, title: &str, page: usize, paging: &Paging) -> Screen {
        let page = page.min(paging.pages.len() - 1);
        let position = (paging.pages.len() > 1).then_some((page, paging.pages.len()));
        self.build(
            title,
            paging.pages[page].clone(),
            position,
            &paging.shortened,
        )
    }

    /// What [`Self::paging`] depends on.
    fn key(&self, panel: &DisplayMetrics) -> u64 {
        use std::hash::{Hash, Hasher};
        let mut hasher = std::hash::DefaultHasher::new();
        self.name.hash(&mut hasher);
        self.heading.hash(&mut hasher);
        self.intro.hash(&mut hasher);
        self.bar.hash(&mut hasher);
        self.top.hash(&mut hasher);
        for entry in &self.entries {
            entry.section.hash(&mut hasher);
            entry.action.hash(&mut hasher);
            entry.label.hash(&mut hasher);
            entry.icon.hash(&mut hasher);
            entry.summary.hash(&mut hasher);
            entry.trailing.hash(&mut hasher);
        }
        panel.hash(&mut hasher);
        hasher.finish()
    }

    fn build(
        &self,
        title: &str,
        shown: std::ops::Range<usize>,
        position: Option<(usize, usize)>,
        shortened: &BTreeMap<usize, String>,
    ) -> Screen {
        // The book's title is the book's words too.
        let mut screen = ScreenBuilder::new(self.name)
            .reading(true)
            .top_bar(kobo_ui::drawable_in(title, Face::Text))
            .heading(self.heading);
        if let Some((name, label)) = self.top {
            screen = screen.top_bar_action(name, label);
        }
        if let Some(intro) = &self.intro {
            screen = screen.secondary(intro.as_ref());
        }
        // A single target spans the excerpt and its page number. Keep a
        // section heading with its rows, repeating it after a page turn.
        let mut start = shown.start;
        while start < shown.end {
            let section = self.entries[start].section;
            let end = start
                + self.entries[start..shown.end]
                    .iter()
                    .take_while(|entry| entry.section == section)
                    .count();
            if let Some(heading) = section {
                screen = screen.section(heading);
            }
            screen = screen.rows_with_trailing((start..end).map(|index| {
                let entry = &self.entries[index];
                let label = shortened.get(&index).unwrap_or(&entry.label);
                let lead = entry.icon.map_or_else(
                    || kobo_ui::RowLead::Number(u16::try_from(index + 1).unwrap_or(u16::MAX)),
                    kobo_ui::RowLead::Icon,
                );
                (
                    &entry.action,
                    label.as_str(),
                    entry.summary.as_str(),
                    lead,
                    entry.trailing.as_str(),
                )
            }));
            start = end;
        }
        if let Some((page, of)) = position {
            screen = screen
                .page_turns(action::LIST_BACK, action::LIST_NEXT)
                .page_position(
                    u16::try_from(page + 1).unwrap_or(u16::MAX),
                    u16::try_from(of).unwrap_or(u16::MAX),
                );
        }
        if !self.bar.is_empty() {
            screen = screen.action_bar(self.bar.iter().copied());
        }
        screen.build()
    }

    /// The entries, cut into pages that each show whole. Never empty.
    ///
    /// Measured by laying the screen out rather than by adding up heights, so
    /// a heading repeated at the top of a page, a label that wraps and the
    /// strip that says which page this is are all counted the way they are
    /// drawn. `key` is [`Self::key`], passed in by a caller that has already
    /// worked it out to see whether this was needed.
    fn paging(&self, key: u64, panel: &DisplayMetrics) -> Paging {
        let count = self.entries.len();
        let mut shortened = BTreeMap::new();
        if count == 0 || self.fits(0..count, None, panel, &shortened) {
            return Paging {
                key,
                pages: std::iter::once(0..count).collect(),
                shortened,
            };
        }
        // Measured with the strip from here on. Two pages is enough to give
        // it its widest number for any list a reader will page through.
        let strip = Some((0, 2));
        let mut pages = Vec::new();
        let mut start = 0;
        while start < count {
            // Every other entry can wait for the next page, but one taller
            // than a page by itself has nowhere else to go: drawn whole, it
            // ran off the foot and its destination could not be tapped. It is
            // cut short until it fits.
            let after = start + 1;
            if !self.fits(start..after, strip, panel, &shortened) {
                if let Some(label) = self.shortened_to_fit(start, strip, panel) {
                    shortened.insert(start, label);
                }
            }
            // At least one entry a page, whatever it measures, because the
            // alternative is an entry that can never be reached. Then the end
            // is found by doubling and halving: a page holds a dozen entries
            // and a contents can hold hundreds, so trying every end in turn
            // would lay the same page out a dozen times.
            let mut fit = after;
            let mut over = None;
            let mut step = 1;
            while fit < count {
                let end = (fit + step).min(count);
                if self.fits(start..end, strip, panel, &shortened) {
                    fit = end;
                    step *= 2;
                } else {
                    over = Some(end);
                    break;
                }
            }
            if let Some(mut over) = over {
                while over - fit > 1 {
                    let middle = fit + (over - fit) / 2;
                    if self.fits(start..middle, strip, panel, &shortened) {
                        fit = middle;
                    } else {
                        over = middle;
                    }
                }
            }
            pages.push(start..fit);
            start = fit;
        }
        Paging {
            key,
            pages,
            shortened,
        }
    }

    /// An opening of entry `index`'s label short enough to fit a page on its
    /// own, found by halving, or `None` when not even a word of it does.
    fn shortened_to_fit(
        &self,
        index: usize,
        position: Option<(usize, usize)>,
        panel: &DisplayMetrics,
    ) -> Option<String> {
        let label = &self.entries[index].label;
        let after = index + 1;
        let mut most = label.chars().count();
        while most > 1 {
            most /= 2;
            let trial = BTreeMap::from([(index, opening(label, most))]);
            if self.fits(index..after, position, panel, &trial) {
                return trial.into_values().next();
            }
        }
        None
    }

    fn fits(
        &self,
        shown: std::ops::Range<usize>,
        position: Option<(usize, usize)>,
        panel: &DisplayMetrics,
        shortened: &BTreeMap<usize, String>,
    ) -> bool {
        shown.len() <= kobo_ui::MAX_ROWS
            && shows_whole(&self.build("", shown, position, shortened), panel)
    }
}

/// Whether `screen` is drawn on `panel` with nothing cut, clipped or pushed
/// where a finger cannot reach it.
///
/// Asked of the layout itself rather than worked out from heights, because
/// the layout is what drops a line that does not fit and it does so without
/// a word. A paragraph that lost its last lines counts: the node is still on
/// the panel, so nothing else reports it, and a definition that stops in the
/// middle of a clause was drawn that way before this asked.
fn shows_whole(screen: &Screen, panel: &DisplayMetrics) -> bool {
    fits_with(screen, panel, &kobo_ui::Chrome::measuring(true))
}

fn fits_with(screen: &Screen, panel: &DisplayMetrics, chrome: &kobo_ui::Chrome) -> bool {
    kobo_ui::with_text_scale(panel.text_scale, || screen.diagnostics(panel, chrome))
        .issues
        .iter()
        .all(|issue| {
            !matches!(
                issue.kind,
                kobo_ui::LayoutIssueKind::ContentOverflow { .. }
                    | kobo_ui::LayoutIssueKind::InteractiveOffscreen
                    | kobo_ui::LayoutIssueKind::Clipped
                    | kobo_ui::LayoutIssueKind::TextOverflow
            )
        })
}

/// The panel a list action opens, and none for Back to the book.
fn list_chrome(name: &str) -> Chrome {
    match name {
        action::HIGHLIGHTS => Chrome::Highlights,
        action::CONTENTS => Chrome::Contents,
        action::LINKS => Chrome::Links,
        action::MARKING => Chrome::Marking,
        _ => Chrome::Hidden,
    }
}

/// The part of `piece` that is the words of `link`.
///
/// By where the book says they are, when both that and where the piece begins
/// are known. A paragraph cut by a page break may have the words on the other
/// page, or half of them on each, and may say them a second time where they
/// are no link at all. What was put together some other way is searched for
/// the words, as whole words if there are any.
fn words_of(link: &kobo_doc::Link, piece: &Piece) -> Option<(usize, usize)> {
    let offset = piece
        .source_offset
        .and_then(|offset| usize::try_from(offset).ok());
    if let (Some(at), Some(offset)) = (link.at, offset) {
        let from = at.max(offset);
        let to = (at + link.text.len()).min(offset + piece.text.len());
        if from >= to {
            return None;
        }
        let here = piece.text.get(from - offset..to - offset);
        if here.is_some() && here == link.text.get(from - at..to - at) {
            return Some((from - offset, to - offset));
        }
    }
    let is_whole = |start: usize| {
        let before = piece.text[..start].chars().next_back();
        let after = piece.text[start + link.text.len()..].chars().next();
        !before.is_some_and(char::is_alphanumeric) && !after.is_some_and(char::is_alphanumeric)
    };
    let mut places = piece.text.match_indices(&link.text).map(|(start, _)| start);
    let start = places
        .find(|start| is_whole(*start))
        .or_else(|| piece.text.find(&link.text))?;
    Some((start, start + link.text.len()))
}

/// An address as somebody would say it: without the scheme, and cut where it
/// would run past a line.
fn address_in_brief(address: &str) -> String {
    const MOST: usize = 44;
    let plain = address
        .split_once("://")
        .map_or(address, |(_, rest)| rest)
        .trim_start_matches("www.")
        .trim_end_matches('/');
    if plain.chars().count() <= MOST {
        return plain.to_owned();
    }
    let start: String = plain.chars().take(MOST).collect();
    format!("{start}\u{2026}")
}

/// The block a `reader-mark-`, `reader-go-` or `reader-place-` action
/// refers to.
#[must_use]
pub fn target_of(name: &str) -> Option<Locator> {
    name.strip_prefix(action::MARK)
        .or_else(|| name.strip_prefix(action::GO))
        .or_else(|| name.strip_prefix(action::PLACE))
        .or_else(|| name.strip_prefix(action::LINK))
        .and_then(|rest| rest.parse().ok())
}

/// [`Reader::page_holding`], over any run of pages.
///
/// Apart from the reader so the pages a layout is still counting can be
/// asked the same question as the pages on show.
fn page_holding_in(pages: &[Vec<Piece>], block: Locator) -> usize {
    pages
        .iter()
        .position(|page| page.iter().any(|piece| piece.block == block))
        .or_else(|| {
            pages
                .iter()
                .rposition(|page| page.iter().any(|piece| piece.block <= block))
        })
        .unwrap_or(0)
}

/// [`Reader::page_holding_place`], over any run of pages.
fn page_holding_place_in(pages: &[Vec<Piece>], block: Locator, within: u32) -> usize {
    let first = page_holding_in(pages, block);
    if within == 0 {
        return first;
    }
    pages
        .iter()
        .enumerate()
        .skip(first)
        .take_while(|(_, page)| page.iter().any(|piece| piece.block == block))
        .filter(|(_, page)| {
            page.iter().any(|piece| {
                piece.block == block && piece.source_offset.is_some_and(|from| from <= within)
            })
        })
        .map(|(index, _)| index)
        .last()
        .unwrap_or(first)
}

/// Whether an action belongs to the go-to screen: opening it, or one of the
/// controls on it.
///
/// Named one by one rather than by a shared prefix, because `reader-go-` is
/// also how a tapped mark names the block it goes to, and those taps are
/// nothing to do with this screen.
fn is_go_to(name: &str) -> bool {
    matches!(
        name,
        action::GO_TO
            | action::GO_TO_LESS
            | action::GO_TO_MORE
            | action::GO_TO_GO
            | action::GO_TO_DELETE
    ) || name.starts_with(action::GO_TO_DIGIT)
}

/// The opening of a paragraph, for a list that has to fit on one row.
fn first_words(text: &str) -> String {
    opening(text, 60)
}

/// At most `most` characters from the start of `text`, and an ellipsis when
/// that is not all of it.
fn opening(text: &str, most: usize) -> String {
    let trimmed = text.trim();
    if trimmed.chars().count() <= most {
        return trimmed.to_owned();
    }
    let mut out: String = trimmed.chars().take(most).collect();
    // Cut at a word rather than mid-syllable, unless there is no space late
    // enough to cut at -- which is what a long URL looks like.
    if let Some(space) = out.rfind(' ') {
        if space > most / 2 {
            out.truncate(space);
        }
    }
    out.push('\u{2026}');
    out
}

/// The longest query the in-book scanner will run.
///
/// The scan is proportional to query length, so this is what keeps a hostile
/// query from turning a page turn into a long walk over the whole book.
pub const MAX_SEARCH_QUERY_BYTES: usize = 128;

/// The bounds in `text` of the first match of the already-lowercased `query`.
///
/// The book's own characters are folded as the scan walks them rather than
/// searching a lowercased copy of the block: case folding can change a
/// string's length, and an offset taken from the copy would not name the same
/// words. A match that would end part-way through a character is not
/// reported, so a result can never cut a character in half.
fn find_folded(text: &str, query: &str) -> Option<(usize, usize)> {
    if query.is_empty() {
        return None;
    }
    'start: for (at, _) in text.char_indices() {
        let mut needle = query.chars();
        let mut end = at;
        for character in text[at..].chars() {
            for folded in character.to_lowercase() {
                match needle.next() {
                    Some(wanted) if wanted == folded => {}
                    // Lowercasing a whole query can produce final sigma,
                    // while a single capital sigma always becomes σ.
                    Some('ς') if folded == 'σ' => {}
                    Some('σ') if folded == 'ς' => {}
                    // The characters differ, or the query would end inside
                    // this one. Neither is a match starting here.
                    _ => continue 'start,
                }
            }
            end += character.len_utf8();
            if needle.clone().next().is_none() {
                return Some((at, end));
            }
        }
    }
    None
}

/// Context around one match, with the matched words inside it.
///
/// A result is context rather than a second copy of a paragraph, and it is
/// the words that were searched for that a reader is looking to recognise, so
/// the window is placed around the match rather than at the start of the
/// block. Cuts are on character boundaries, and on words where there is one
/// close enough to cut at.
fn search_excerpt(text: &str, from: usize, to: usize) -> String {
    const BEFORE: usize = 24;
    const AFTER: usize = 48;

    let mut start = from;
    for (offset, _) in text[..from].char_indices().rev().take(BEFORE) {
        start = offset;
    }
    // Begin at a word, unless that would eat into the match itself.
    if start > 0 {
        if let Some(space) = text[start..from].find(' ') {
            start += space + 1;
        }
    }
    let mut end = to;
    for (offset, character) in text[to..].char_indices().take(AFTER) {
        end = to + offset + character.len_utf8();
    }
    if end < text.len() {
        if let Some(space) = text[to..end].rfind(' ') {
            end = to + space;
        }
    }
    let mut excerpt = String::new();
    if start > 0 {
        excerpt.push('\u{2026}');
    }
    excerpt.push_str(text[start..end].trim());
    if end < text.len() {
        excerpt.push('\u{2026}');
    }
    excerpt
}

/// Breaks a document into pages that fit, at their real sizes.
///
/// Returns the pages, and whether it stopped at the ceiling with book left --
/// which the caller has to say out loud rather than present as an ending.
impl Reader {
    /// Selects a publisher font already installed in the SDK and runtime.
    ///
    /// Pagination is rebuilt immediately because a different face changes
    /// line widths even at the same nominal size.
    pub fn set_publisher_font(
        &mut self,
        font: Option<kobo_ui::FontHandle>,
        panel: &DisplayMetrics,
    ) {
        if self.publisher_font == font {
            return;
        }
        self.publisher_font = font;
        self.repaginate(panel);
    }

    /// Register only cuts requested by this book. Reflow once after loading.
    pub fn load_book_fonts(&mut self, context: &mut kobo_sdk::Context) -> Vec<kobo_ui::FontHandle> {
        let wanted: BTreeSet<_> = self
            .document
            .rich
            .values()
            .flat_map(|block| {
                block
                    .style
                    .font_family
                    .as_deref()
                    .map(kobo_doc::FamilyKey::of)
                    .into_iter()
                    .chain(block.spans.iter().filter_map(|span| span.style.family))
            })
            .collect();
        let mut handles = Vec::new();
        for (name, font) in &self.document.fonts {
            let Some(family) = font.family.as_deref().map(kobo_doc::FamilyKey::of) else {
                continue;
            };
            if !wanted.contains(&family) || !is_outline_font(&font.bytes) || handles.len() >= 8 {
                continue;
            }
            let cut = usize::from(font.bold) * 2 + usize::from(font.italic);
            let slots = self.faces.0.entry(family).or_default();
            if slots[cut].is_some() {
                continue;
            }
            let handle = kobo_ui::FontHandle(u32::try_from(handles.len() + 1).unwrap_or(1));
            if let Some(held) = context.put_font(handle, name.clone(), font.bytes.clone()) {
                slots[cut] = Some(held);
                handles.push(held);
            }
        }
        if !handles.is_empty() {
            self.repaginate(&context.metrics());
        }
        handles
    }

    /// The first usable TrueType/OpenType face embedded by the publisher.
    ///
    /// The map is deterministic, so the same book chooses the same face in
    /// the simulator and on-device. Web fonts are unpacked on import.
    #[must_use]
    pub fn preferred_publisher_font(&self) -> Option<(&str, &[u8])> {
        let requested = self
            .document
            .rich
            .values()
            .find_map(|rich| rich.style.font_family.as_deref());
        self.document
            .fonts
            .iter()
            .filter(|(_, font)| is_outline_font(&font.bytes))
            .find(|(_, font)| {
                requested.is_some_and(|requested| {
                    font.family
                        .as_deref()
                        .is_some_and(|family| family.eq_ignore_ascii_case(requested))
                })
            })
            .or_else(|| {
                self.document
                    .fonts
                    .iter()
                    .filter(|(_, font)| is_outline_font(&font.bytes))
                    .find(|(_, font)| font.family.is_some())
            })
            .or_else(|| {
                self.document
                    .fonts
                    .iter()
                    .find(|(_, font)| is_outline_font(&font.bytes))
            })
            .map(|(name, font)| (name.as_str(), font.bytes.as_slice()))
    }

    /// Hands over the pictures this book's text refers to.
    ///
    /// Keyed by the name the book stored each one under, which is what a
    /// [`Block::Picture`] carries. Supplying pixels needs a runtime handle and
    /// a handle needs a `Context`, so the work of decoding an image and giving
    /// it to the runtime belongs to the application; this only draws what it
    /// is given. A name with nothing against it draws its description instead,
    /// so an application may supply as few as it likes -- which is what makes
    /// it possible to decode only the pictures on the page being read rather
    /// than four hundred engravings at the moment a book opens.
    ///
    /// The panel is taken rather than deferred to a later call because pages
    /// have to be measured again the moment pictures arrive. A plate stands in
    /// as a single line of its own description until it is handed over and
    /// takes ninety millimetres afterwards, so pages measured before and drawn
    /// after hold several times what fits: on the panel, "The Tale of Peter
    /// Rabbit" came out nine pages long with every illustration running off the
    /// bottom edge and through the strip that says which page it is.
    pub fn set_pictures(
        &mut self,
        pictures: BTreeMap<String, kobo_ui::TilePicture>,
        panel: &DisplayMetrics,
    ) {
        self.pictures = pictures;
        self.repaginate(panel);
    }

    /// Reflow late formula and diagram sizes without blocking the event loop.
    pub fn set_pictures_incremental(
        &mut self,
        pictures: BTreeMap<String, kobo_ui::TilePicture>,
        panel: &DisplayMetrics,
    ) {
        self.pictures = pictures;
        self.panel = *panel;
        // The go-to screen is nothing but the page count, and the count it
        // was opened on is about to stop being true. It gives way to the
        // controls, which leave Go to out until the book is counted again.
        if self.chrome == Chrome::GoTo {
            self.set_chrome(Chrome::Controls, panel);
        }
        self.start_layout();
    }

    /// Reflow late formula and diagram sizes as far as the page being read.
    ///
    /// The pages up to this one are certain when it returns, so what is drawn
    /// next stays where it is while the rest is counted.
    ///
    /// Somebody on the go-to screen is typing a page number against the count
    /// in front of them. That count is kept true for them, at the price of
    /// laying the whole document out at once.
    pub fn set_pictures_to_place(
        &mut self,
        pictures: BTreeMap<String, kobo_ui::TilePicture>,
        panel: &DisplayMetrics,
    ) {
        self.pictures = pictures;
        if self.chrome == Chrome::GoTo {
            self.repaginate(panel);
        } else {
            self.lay_out_again(panel);
        }
    }

    /// Every picture the book refers to, in the order it refers to them.
    ///
    /// What an application asks in order to know what to decode.
    #[must_use]
    pub fn pictures_wanted(&self) -> Vec<&str> {
        Self::document_pictures(&self.document)
    }

    /// Names of plates and inline formulae, available before layout.
    #[must_use]
    pub fn document_pictures(document: &Document) -> Vec<&str> {
        let mut wanted = Vec::new();
        let mut seen = BTreeSet::new();
        for block in &document.blocks {
            if let Block::Picture { name, .. } = block {
                if seen.insert(name.as_str()) {
                    wanted.push(name.as_str());
                }
            }
        }
        // A formula standing inside a sentence is a picture the book refers
        // to just as much as a plate is; it is simply referred to from inside
        // a run of prose rather than from a block of its own.
        for rich in document.rich.values() {
            for span in &rich.spans {
                if let Some(name) = &span.formula {
                    if seen.insert(name.as_str()) {
                        wanted.push(name.as_str());
                    }
                }
            }
        }
        wanted
    }

    /// Every picture the page being read refers to, in the order it does.
    ///
    /// The subset of [`Self::pictures_wanted`] that is actually on screen, and
    /// what an application decodes first. A book of plates is a book of
    /// hundred-millisecond decodes, and doing all of them before the first page
    /// appears is how opening one froze the panel for three seconds; the page
    /// being looked at needs one or two of them and nothing else needs to be
    /// waited for.
    #[must_use]
    pub fn pictures_on_page(&self) -> Vec<&str> {
        self.pictures_drawn_on(self.page())
    }

    /// The page each picture is first drawn on, counted from nought.
    ///
    /// What an application asks in order to know which pictures are near the
    /// page being read and which are far from it. The runtime holds only so
    /// many of an application's pictures, and a long read with two dozen
    /// photographs in it is more than that: the ones worth holding are the
    /// ones a page turn or two away, and the ones worth letting go are at the
    /// other end of the article. A picture the measured book does not draw
    /// anywhere is not in the map.
    #[must_use]
    pub fn picture_pages(&self) -> BTreeMap<&str, usize> {
        let mut pages = BTreeMap::new();
        for (index, page) in self.pages.iter().enumerate() {
            for name in self.pictures_drawn_on(page) {
                pages.entry(name).or_insert(index);
            }
        }
        pages
    }

    /// The picture locations, shared until the next change in pagination.
    #[must_use]
    pub fn picture_index(&self) -> std::sync::Arc<BTreeMap<String, usize>> {
        self.picture_index
            .get_or_init(|| {
                std::sync::Arc::new(
                    self.picture_pages()
                        .into_iter()
                        .map(|(name, page)| (name.to_owned(), page))
                        .collect(),
                )
            })
            .clone()
    }

    /// Every picture one measured page refers to, in the order it does.
    fn pictures_drawn_on<'a>(&'a self, page: &'a [Piece]) -> Vec<&'a str> {
        let mut wanted = Vec::new();
        for piece in page {
            let Some(at) = usize::try_from(piece.block).ok() else {
                continue;
            };
            if let Some(Block::Picture { name, .. }) = self.document.blocks.get(at) {
                if !wanted.contains(&name.as_str()) {
                    wanted.push(name.as_str());
                }
            }
            for (_, _, name) in &piece.formulae {
                if !wanted.contains(&name.as_str()) {
                    wanted.push(name.as_str());
                }
            }
        }
        wanted
    }

    /// The picture handed over under a name, if one was.
    ///
    /// What an application asks in order to fill a picture in later. The room
    /// a plate takes is settled when the book is measured; the pixels can
    /// arrive against the same handle afterwards, and this is how the caller
    /// finds out which handle that is.
    #[must_use]
    pub fn picture_named(&self, name: &str) -> Option<kobo_ui::TilePicture> {
        self.pictures.get(name).copied()
    }

    fn display_heading(
        &self,
        screen: kobo_sdk::ScreenBuilder,
        piece: &Piece,
        level: u8,
        opening: bool,
    ) -> kobo_sdk::ScreenBuilder {
        let authored = self
            .document
            .rich
            .get(&index_of(piece.block))
            .is_some_and(|r| r.style.authored_alignment);
        let styled = authored
            || piece
                .spans
                .iter()
                .any(|s| s.presentation.book_font.is_some());
        if !self.document.is_epub || !styled || piece.spans.is_empty() {
            return screen.heading_at_level(level, piece.text.clone());
        }
        let mut spans = piece.spans.clone();
        spans[0].presentation.cell_alignment = if !authored && opening {
            kobo_ui::ParagraphAlignment::Center
        } else {
            piece.presentation.alignment
        };
        screen.coloured_heading_at_level(level, piece.text.clone(), spans)
    }

    /// A heading of the third level or below, at the size of the text and
    /// in bold; see [`Kind::Subhead`].
    fn subhead(&self, screen: kobo_sdk::ScreenBuilder, piece: &Piece) -> kobo_sdk::ScreenBuilder {
        let minor = self.document.is_text_book
            && matches!(
                self.document.blocks.get(index_of(piece.block)),
                Some(Block::Heading { level: 4.., .. })
            );
        screen.rich_text(
            piece.text.clone(),
            vec![kobo_ui::RichTextSpan {
                start: 0,
                end: piece.text.len(),
                presentation: kobo_ui::TextPresentation {
                    strong: !minor,
                    emphasis: minor,
                    ..kobo_ui::TextPresentation::default()
                },
            }],
            kobo_ui::ParagraphPresentation {
                line_height_percent: piece.presentation.line_height_percent,
                alignment: piece.presentation.alignment,
                ..kobo_ui::ParagraphPresentation::PLAIN
            },
        )
    }

    // An annotation changes ink only. Keep the measured pages and any ongoing
    // pagination intact, and apply the current ranges when drawing this page.
    fn marked_spans(&self, piece: &Piece, offset: u32) -> Vec<kobo_ui::RichTextSpan> {
        if self.memory.annotations.is_empty() {
            return piece.spans.clone();
        }
        let start = index_of(offset);
        let runs = if piece.text.contains('\n') {
            self.document
                .blocks
                .get(index_of(piece.block))
                .and_then(Block::text)
                .and_then(|source| runs_in_source(source, start, &piece.text, Some(start)))
                .unwrap_or_default()
        } else {
            vec![Run {
                within: 0,
                source: start,
                length: piece.text.len(),
            }]
        };
        let mut washes = Vec::new();
        for annotation in self.memory.annotations.values() {
            let range = annotation.range;
            if piece.block < range.start.block || piece.block > range.end.block {
                continue;
            }
            let from = if piece.block == range.start.block {
                index_of(range.start.offset)
            } else {
                0
            };
            let to = if piece.block == range.end.block {
                index_of(range.end.offset)
            } else {
                usize::MAX
            };
            for run in &runs {
                let start = from.max(run.source);
                let end = to.min(run.source + run.length);
                if start < end {
                    washes.push(kobo_ui::Wash {
                        start: run.within + (start - run.source),
                        end: run.within + (end - run.source),
                        tint: Some(highlight_tint(annotation.id)),
                    });
                }
            }
        }
        if washes.is_empty() {
            piece.spans.clone()
        } else {
            kobo_ui::washed_spans(&piece.spans, &piece.text, &washes)
        }
    }

    /// One paragraph of the book, with whatever is set into it.
    fn prose(&self, screen: kobo_sdk::ScreenBuilder, piece: &Piece) -> kobo_sdk::ScreenBuilder {
        let formulae = self.formulae_in(piece);
        let presentation = if piece.kind == Kind::Body {
            let mut presentation = self.typeset(piece.presentation);
            if let Some(rich) = self.document.rich.get(&index_of(piece.block)) {
                let style = &rich.style;
                if presentation.alignment == kobo_ui::ParagraphAlignment::Justify
                    && (style.hyphens != kobo_doc::Hyphens::Auto || style.language.is_some())
                {
                    presentation.wrapping = hyphenation_for(style.language.as_deref())
                        .filter(|_| style.hyphens == kobo_doc::Hyphens::Auto)
                        .map_or(
                            kobo_ui::Wrapping::WholeParagraph,
                            kobo_ui::Wrapping::Hyphenated,
                        );
                }
            }
            presentation
        } else {
            piece.presentation
        };
        if let Some(offset) = piece.source_offset {
            let (spans, links) = self.showing_selection(
                piece,
                offset,
                self.spans_showing_found(piece, offset, self.marked_spans(piece, offset)),
                self.links_in(piece),
            );
            screen
                .selectable_rich_text_linking(
                    piece.text.clone(),
                    spans,
                    presentation,
                    u64::from(piece.block),
                    offset,
                    links,
                )
                .with_formulae(formulae)
        } else {
            // Every paragraph goes through the same node, including the plain
            // ones. A page is measured with the book's line spacing, and a
            // plain text node is measured with the interface's: the tail of a
            // paragraph split across a page break came out as the one node on
            // the page whose lines were taller than the room the paginator had
            // reserved for them, so its last line was dropped and the renderer
            // refused the screen.
            screen
                .rich_text_linking(
                    piece.text.clone(),
                    piece.spans.clone(),
                    presentation,
                    self.links_in(piece),
                )
                .with_formulae(formulae)
        }
    }

    /// The typeset formulas of a piece, for those whose pictures have landed.
    ///
    /// A formula whose picture has not been handed over is simply left out:
    /// the written form of it is already in the piece's text, so the sentence
    /// reads either way and the difference is typesetting rather than
    /// meaning.
    fn formulae_in(&self, piece: &Piece) -> Vec<kobo_ui::InlineFormula> {
        piece
            .formulae
            .iter()
            .take(kobo_ui::MAX_INLINE_FORMULAE)
            .filter_map(|(start, end, name)| {
                let drawn = self.pictures.get(name.as_str())?;
                Some(kobo_ui::InlineFormula {
                    start: *start,
                    end: *end,
                    handle: drawn.handle,
                    source: drawn.source,
                })
            })
            .collect()
    }

    // Only a standalone opening illustration owns the panel. Give the
    // cached thumbnail and the decoded plate the same frame. The margins
    // are the page's own paper, so no border is baked into the picture.
    fn cover_page(
        &self,
        screen: ScreenBuilder,
        mut picture: kobo_ui::TilePicture,
    ) -> ScreenBuilder {
        let (w, h) = picture.source;
        let width = u64::try_from(self.panel.width).unwrap_or(0) * 9 / 10;
        // A fixed page cannot reflow around an end-of-book notice. Fit
        // the artwork into the remaining band before centring it.
        let mut height = self.panel.height.saturating_mul(9) / 10;
        if let Some((_, message)) = self.page_notice() {
            let area = self.panel.epub_page_area(false);
            let banner = kobo_ui::with_text_scale(self.panel.text_scale, || {
                kobo_ui::banner_height(message, area.width, &self.panel)
            });
            height = height.min(area.height - banner - 3 * area.gap);
        }
        let height = u64::try_from(height.max(1)).unwrap_or(1);
        let (w, h) = (u64::from(w.max(1)), u64::from(h.max(1)));
        let fitted = (width.min(w * height / h), height.min(h * width / w));
        picture.source = (
            u32::try_from(fitted.0).unwrap_or(1).max(1),
            u32::try_from(fitted.1).unwrap_or(1).max(1),
        );
        let dpi = u64::try_from(self.panel.pixels_per_inch)
            .unwrap_or(300)
            .max(1);
        let mm = u16::try_from((height * 254).div_ceil(dpi * 10)).unwrap_or(u16::MAX);
        screen.fill().unframed_picture(picture, mm).fill()
    }

    /// Whether a block is an illustration rather than a drawn piece of text.
    ///
    /// Asked when there is no picture to draw, which is exactly when
    /// [`Self::picture_for`] cannot answer it.
    fn illustration_at(&self, block: Locator) -> bool {
        usize::try_from(block)
            .ok()
            .and_then(|at| self.document.blocks.get(at))
            .is_some_and(|block| {
                matches!(
                    block,
                    Block::Picture {
                        illustration: true,
                        ..
                    }
                )
            })
    }

    /// The picture to draw for a block, when one has been handed over.
    fn picture_for(&self, block: Locator) -> Option<kobo_ui::TilePicture> {
        let at = usize::try_from(block).ok()?;
        let Block::Picture { name, .. } = self.document.blocks.get(at)? else {
            return None;
        };
        self.pictures.get(name).copied()
    }
}

#[cfg(test)]
mod grouping_tests {
    use super::{Memory, Reader};
    use kobo_doc::{Block, Document};
    use std::collections::BTreeMap;

    fn panel() -> kobo_ui::DisplayMetrics {
        kobo_ui::CLARA_BW_METRICS
    }

    /// A figure and its caption are set apart from the reading around them.
    ///
    /// Every node on a reading screen used to be separated by the one gap the
    /// layout puts between any two of them, so a plate, the three lines of
    /// caption under it and the paragraph after it ran together: the caption
    /// stood as far from the figure it belongs to as from the body text it
    /// does not, and a page carrying a figure read as one undifferentiated
    /// column. The group gets air on both sides of it and keeps the tighter
    /// gap inside.
    #[test]
    fn a_figure_and_its_caption_are_set_apart_from_the_prose_around_them() {
        let document = Document {
            blocks: vec![
                Block::Paragraph("Before the figure.".into()),
                Block::Picture {
                    name: "plate.png".into(),
                    alt: "A plot".into(),
                    illustration: true,
                },
                Block::Caption("Figure 1: a plot.".into()),
                Block::Paragraph("After the figure.".into()),
            ],
            ..Document::default()
        };
        let mut reader = Reader::open(document, Memory::default(), &panel());
        reader.set_pictures(
            [(
                "plate.png".to_owned(),
                kobo_ui::TilePicture::new(kobo_ui::PictureHandle(1), 400, 300),
            )]
            .into_iter()
            .collect::<BTreeMap<_, _>>(),
            &panel(),
        );

        let kinds: Vec<&'static str> = reader
            .screen("A Paper")
            .nodes
            .iter()
            .map(|node| match node {
                kobo_sdk::Node::Spacer { .. } => "space",
                kobo_sdk::Node::Picture { .. } => "picture",
                kobo_sdk::Node::Quote {
                    role: kobo_sdk::QuoteRole::Byline,
                    ..
                } => "caption",
                _ => "prose",
            })
            .collect();
        assert_eq!(
            kinds,
            vec!["prose", "space", "picture", "caption", "space", "prose"],
            "the figure group was not set apart from the prose"
        );
    }

    /// A displayed formula is told apart from its paragraph without being
    /// lifted out of it: it is a sentence of the paper, not an illustration.
    #[test]
    fn a_displayed_formula_is_told_apart_from_the_paragraph_it_interrupts() {
        let document = Document {
            blocks: vec![
                Block::Paragraph("We write".into()),
                Block::Picture {
                    name: "formula:0".into(),
                    alt: "V = U V^(j)".into(),
                    illustration: false,
                },
                Block::Paragraph("for the union.".into()),
            ],
            ..Document::default()
        };
        let mut reader = Reader::open(document, Memory::default(), &panel());
        reader.set_pictures(
            [(
                "formula:0".to_owned(),
                kobo_ui::TilePicture::new(kobo_ui::PictureHandle(1), 300, 60),
            )]
            .into_iter()
            .collect::<BTreeMap<_, _>>(),
            &panel(),
        );

        let spaces: Vec<i32> = reader
            .screen("A Paper")
            .nodes
            .iter()
            .filter_map(|node| match node {
                kobo_sdk::Node::Spacer { space, .. } => Some(panel().space(*space)),
                _ => None,
            })
            .collect();
        assert_eq!(spaces.len(), 2, "the formula was not set apart at all");
        assert!(
            spaces
                .iter()
                .all(|space| *space < panel().space(kobo_ui::Space::Small)),
            "a formula was given the air an illustration gets: {spaces:?}"
        );
    }
}

/// What a piece of a page is, as far as the space around it is concerned.
///
/// Five kinds rather than the dozen [`Kind`] has, because this is only ever
/// asked in order to find the seam between a figure or a list and the
/// reading around it.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Set {
    /// Prose, headings, quotes, rows: the body of the document.
    Prose,
    /// A section opens above a tight group of paragraphs.
    Section,
    /// An item of a list.
    Item,
    /// An illustration.
    Plate,
    /// The caption under an illustration.
    Caption,
    /// A formula set on a line of its own.
    Formula,
}

/// What kind of thing a piece of a block is, for deciding what stands around
/// it.
fn set_of(document: &Document, block: Locator, kind: Kind) -> Set {
    let illustration = usize::try_from(block)
        .ok()
        .and_then(|at| document.blocks.get(at))
        .is_some_and(|block| {
            matches!(
                block,
                Block::Picture {
                    illustration: true,
                    ..
                }
            )
        });
    match kind {
        Kind::Caption => Set::Caption,
        Kind::Picture if illustration => Set::Plate,
        Kind::Picture => Set::Formula,
        Kind::Item => Set::Item,
        Kind::Heading(_) | Kind::Subhead if document.is_text_book => Set::Section,
        _ => Set::Prose,
    }
}

/// The air owed at the seam between two kinds of piece, if any.
///
/// A caption stands close under its own picture and apart from the next
/// one. A picture and its caption used to be one kind, so two figures in a
/// row had nothing between them: the second picture stood as close under
/// the first one's caption as that caption stood under its own picture, and
/// two pictures with no captions touched.
///
/// The end of a list is a seam too. The items of a list stand close, as
/// they should, and what came after the last of them stood as close: a
/// heading under a list read as one more item of it, and a paragraph as the
/// rest of the last one. A list is led into by the sentence above it, which
/// brings its own space or none, so nothing is added before the first item.
fn between(before: Set, after: Set) -> Option<kobo_ui::Space> {
    let figure = |set| matches!(set, Set::Plate | Set::Caption);
    match (before, after) {
        (Set::Section, _) | (Set::Plate, Set::Caption) | (Set::Prose, Set::Item) => None,
        (_, Set::Section | Set::Plate) => Some(kobo_ui::Space::Small),
        _ if before == after => None,
        _ if figure(before) || figure(after) => Some(kobo_ui::Space::Small),
        _ => Some(kobo_ui::Space::Tight),
    }
}

/// The air owed between two pieces that follow each other on a page.
///
/// Only at the seam between a group and what is not in it. A plate asks
/// for more than a formula does: it is an illustration, a thing set into
/// the text, and the caption belongs to it rather than to the prose. A
/// displayed formula asks for less, because it *is* the text -- a
/// sentence of the paper, set as mathematics -- and wants to be told apart
/// from the paragraph it interrupts rather than lifted out of it.
///
/// A chapter's name at the head of its page is given air under it as well as
/// over it, so it stands by itself and not on the first line of the story.
fn space_before(
    document: &Document,
    page: &[Piece],
    block: Locator,
    kind: Kind,
) -> Option<kobo_ui::Space> {
    let previous = page.last()?;
    if page.len() == 1
        && !kind.is_heading()
        && opens_a_chapter(document, previous.block, previous.kind)
    {
        return Some(kobo_ui::Space::Medium);
    }
    between(
        set_of(document, previous.block, previous.kind),
        set_of(document, block, kind),
    )
}

/// The room the seam before a piece takes on the page: the spacer the screen
/// puts there and the gap the layout leaves after it.
///
/// Charged when the page is packed because the screen draws it. Left out,
/// a page with a picture in the middle of it held two seams' worth more
/// prose than the panel could show, and the renderer refused the page rather
/// than cut its last lines.
fn seam_height(
    document: &Document,
    page: &[Piece],
    block: Locator,
    kind: Kind,
    metrics: &kobo_ui::DisplayMetrics,
    gap: i32,
) -> i32 {
    space_before(document, page, block, kind)
        .map_or(0, |space| metrics.space(space).saturating_add(gap))
}

fn is_outline_font(bytes: &[u8]) -> bool {
    bytes.starts_with(b"\0\x01\0\0")
        || bytes.starts_with(b"OTTO")
        || bytes.starts_with(b"true")
        || bytes.starts_with(b"typ1")
}

/// The tallest a picture inside the text may be drawn, in millimetres.
///
/// An illustration is part of the page rather than the whole of it: a plate
/// that fills the panel turns every page turn around it into a page of white,
/// and on a screen this size two thirds of the height is already generous. A
/// picture smaller than this is drawn at its own size rather than stretched,
/// because enlarging a woodcut printed at three hundred pixels only makes the
/// grain visible.
const MAX_PICTURE_MM: u16 = 90;

/// The page being packed, handed to something that needs to add to it.
struct Placing<'a> {
    pages: &'a mut Vec<Vec<Piece>>,
    page: &'a mut Vec<Piece>,
    used: &'a mut i32,
    gap: i32,
    /// The room the seam before the picture takes, if it goes on this page.
    seam: i32,
    /// The room the opening of the picture's caption takes under it, which
    /// has to be on the page the picture is on.
    caption: i32,
    /// Whether the picture may be drawn smaller to stay on this page. Not
    /// when it is mathematics, which is set to the size of the words and
    /// would be the one line on the page in smaller, greyer type.
    shrinks: bool,
}

/// A picture put off until the page has turned, with the captions under it.
///
/// The blocks from the picture up to `end`, which is the first block that
/// is not part of it.
#[derive(Clone, Debug)]
struct Waiting {
    picture: usize,
    end: usize,
}

impl Waiting {
    /// The picture at `picture` and every caption that follows it directly.
    fn of(document: &Document, picture: usize) -> Self {
        let captions = document
            .blocks
            .iter()
            .skip(picture.saturating_add(1))
            .take_while(|block| matches!(block, Block::Caption(_)))
            .count();
        Self {
            picture,
            end: picture.saturating_add(1).saturating_add(captions),
        }
    }

    fn blocks(&self) -> std::ops::Range<usize> {
        self.picture..self.end
    }
}

/// A block the page turned in the middle of while a picture waited, to be
/// taken up again once the picture is on the new page.
#[derive(Clone, Debug)]
struct BrokenOff {
    block: usize,
    /// How many of its lines are on the pages before.
    placed: usize,
    /// How far into the block its styled runs have been handed out.
    source_at: usize,
}

/// Whether the piece about to be placed comes under a piece of another
/// block, and so is set apart from it as the seam between the two asks.
///
/// The first lines of a block do, and so does the rest of a block taken up
/// again under a picture that waited for this page: the layout draws the
/// air between a caption and the words under it, so the page has to be
/// charged for it.
fn follows_another(last: Option<&Piece>, block: Locator, placed: usize) -> bool {
    placed == 0 || last.is_some_and(|last| last.block != block)
}

/// Whether the block at `at` is prose that may be read on into while a
/// picture waits for the next page.
///
/// Paragraphs, quoted passages, list items and listings are. A heading is
/// not, because the picture belongs to the section it was in; nor is a
/// table, whose rows a picture must not come between, another picture,
/// which would otherwise overtake this one, a rule or the seam between two
/// files, or anything the book starts a page at. A formula drawn on its own
/// line is text and never waits, so it is never asked about here.
fn runs_on(document: &Document, opens_chapter: &BTreeSet<usize>, at: usize) -> bool {
    let prose = matches!(
        document.blocks.get(at),
        Some(Block::Paragraph(_) | Block::Quote(_) | Block::Item { .. } | Block::Preformatted(_))
    );
    prose
        && !opens_chapter.contains(&at)
        && !document
            .rich
            .get(&at)
            .is_some_and(|rich| rich.style.page_break_before)
}

/// Whether a picture `height` tall has to leave a page of which `taken` is
/// spoken for, counting the opening of its caption: it does not fit, and
/// not set smaller either.
fn goes_over(height: i32, taken: i32, metrics: &kobo_ui::DisplayMetrics, area: ProseArea) -> bool {
    taken.saturating_add(height) > area.height
        && shrunk_plate(height, area.height.saturating_sub(taken), metrics).is_none()
}

/// Puts a picture on the page, or on the next one when it will not fit.
///
/// Whole or not at all: there is no half of a picture to leave behind, which
/// is the one way it differs from the prose around it.
fn place_picture(
    drawn: kobo_ui::TilePicture,
    mut piece: Piece,
    placing: &mut Placing<'_>,
    metrics: &kobo_ui::DisplayMetrics,
    area: ProseArea,
) {
    let mut height = picture_height(drawn, metrics, area);
    // With the start of its caption, or not on this page. A picture at the
    // foot of one page and the line that says what it is at the head of the
    // next is a picture nobody is told about until they have stopped looking
    // at it.
    if !placing.page.is_empty()
        && *placing.used + placing.gap + placing.seam + height + placing.caption > area.height
    {
        let room = area.height - *placing.used - placing.gap - placing.seam - placing.caption;
        let smaller = shrunk_plate(height, room, metrics).filter(|_| placing.shrinks);
        if let Some((plate_mm, shrunk)) = smaller {
            piece.plate_mm = Some(plate_mm);
            height = shrunk;
        } else {
            placing.pages.push(std::mem::take(placing.page));
            *placing.used = 0;
        }
    }
    *placing.used += if placing.page.is_empty() {
        height
    } else {
        placing.gap + placing.seam + height
    };
    placing.page.push(piece);
}

/// Packs `text` onto the page as plain paragraphs of the reading face, as
/// many lines to a page as fit.
///
/// For words that have no paragraph of their own in the book: the cells of
/// a table row too tall to be drawn as a row.
fn place_lines(text: &str, block: Locator, placing: &mut Placing<'_>, area: ProseArea) {
    let line = FontSize::Body.line_height_in(area.face).max(1);
    let lines = wrap_text_in(text, area.width.max(1), FontSize::Body, area.face);
    let offsets = line_offsets(text, &lines);
    let mut placed = 0;
    while placed < lines.len() {
        let lead = if placing.page.is_empty() {
            0
        } else if placed == 0 {
            placing.gap + placing.seam
        } else {
            placing.gap
        };
        let fits = usize::try_from((area.height - *placing.used - lead) / line).unwrap_or(0);
        if fits == 0 && !placing.page.is_empty() {
            placing.pages.push(std::mem::take(placing.page));
            *placing.used = 0;
            continue;
        }
        let take = fits.clamp(1, lines.len() - placed);
        *placing.used += lead + lines_high(take, line);
        placing.page.push(Piece {
            block,
            text: rejoined(text, &lines, offsets.as_deref(), placed, placed + take),
            kind: Kind::Body,
            spans: Vec::new(),
            formulae: Vec::new(),
            presentation: kobo_ui::ParagraphPresentation::default(),
            source_offset: None,
            row: None,
            plate_mm: None,
            right_leaf: None,
        });
        placed += take;
    }
}

/// The least of its height a picture may be set at to stay on a page: two
/// thirds, as a fraction.
const LEAST_PLATE: (i32, i32) = (2, 3);

/// The shortest a picture is ever shrunk to, in millimetres. Under this a
/// photograph on a six inch panel is a thumbnail, and is better whole on the
/// next page.
const MIN_SHRUNK_PLATE_MM: u16 = 30;

/// How a picture that does not fit in `room` is set smaller to stay on the
/// page: the ceiling to draw it under, in millimetres, and the height that
/// comes to. Nothing when that would be less than [`LEAST_PLATE`] of it.
///
/// A picture is placed whole or not at all, and one that missed the foot of
/// a page by a few lines used to go over whole, leaving a third of the page
/// white behind it. On an article with a picture every few paragraphs that
/// was a hole on every other page. A plate drawn a little smaller, still
/// with the start of its caption under it, wastes nothing and loses nothing
/// a reader would miss; one that would have to lose a third of its height
/// still goes over, because a picture squeezed into a corner is worse than
/// the white.
fn shrunk_plate(height: i32, room: i32, metrics: &kobo_ui::DisplayMetrics) -> Option<(u16, i32)> {
    if room < least_plate(height, metrics) {
        return None;
    }
    (MIN_SHRUNK_PLATE_MM..MAX_PICTURE_MM).rev().find_map(|mm| {
        let ceiling = metrics.tenth_mm(i32::from(mm) * 10);
        (ceiling <= room).then_some((mm, ceiling))
    })
}

/// The least height a picture `height` tall may be set at to stay on a
/// page: [`LEAST_PLATE`] of it and never under [`MIN_SHRUNK_PLATE_MM`], or
/// all of it when it is shorter than that already.
fn least_plate(height: i32, metrics: &kobo_ui::DisplayMetrics) -> i32 {
    let (least, of) = LEAST_PLATE;
    let floor = metrics.tenth_mm(i32::from(MIN_SHRUNK_PLATE_MM) * 10);
    (height.saturating_mul(least) / of.max(1))
        .max(floor)
        .min(height)
}

/// The room the opening of a picture's caption needs under the picture at
/// `at`: the air between them and the caption's first lines, or nothing when
/// no caption follows.
///
/// The first two lines, or all of a caption that is not much longer, by the
/// rule a paragraph is broken by: enough to say what the picture is, and
/// never one line left to go over alone.
fn caption_opening(
    document: &Document,
    at: usize,
    metrics: &kobo_ui::DisplayMetrics,
    area: ProseArea,
    gap: i32,
) -> i32 {
    let Some(Block::Caption(text)) = document.blocks.get(at.saturating_add(1)) else {
        return 0;
    };
    let size = Kind::Caption.size();
    let lines = wrap_text_in(text, area.width, size, area.face).len();
    let kept = if lines < MIN_KEEP_LINES.saturating_mul(2) {
        lines
    } else {
        MIN_KEEP_LINES
    };
    i32::try_from(kept)
        .unwrap_or(i32::MAX)
        .saturating_mul(small_line(area.face))
        .saturating_add(metrics.space(kobo_ui::Space::Small))
        .saturating_add(gap.saturating_mul(2))
}

/// What one line of a caption or of small print costs a page.
///
/// The toolkit sets these as a byline: the lines, and a sixth of their
/// height in air above and below. Charged as a third of a line more on each
/// line, rounded up, which is never less than the layout spends however the
/// lines are divided between two pages.
fn small_line(face: Face) -> i32 {
    let line = FontSize::Caption.line_height_in(face).max(1);
    line.saturating_add((line + 2) / 3)
}

/// How tall a picture will be drawn, so a page can be packed around it.
///
/// The same arithmetic the layout will do: fit it to the column when it is
/// wider than one, never enlarge it past its own size, and cap it so that no
/// single illustration takes the page. Working it out here rather than asking
/// the renderer keeps pagination a pure function of the document, which is
/// what stops a preview from disagreeing with the panel.
fn picture_height(
    picture: kobo_ui::TilePicture,
    metrics: &kobo_ui::DisplayMetrics,
    area: ProseArea,
) -> i32 {
    let (source_width, source_height) = picture.source;
    let width = i32::try_from(source_width).unwrap_or(i32::MAX).max(1);
    let height = i32::try_from(source_height).unwrap_or(i32::MAX).max(1);
    let fitted = if width > area.width {
        height.saturating_mul(area.width) / width
    } else {
        height
    };
    fitted.min(tallest_picture(metrics, area)).max(1)
}

/// The tallest a picture is ever drawn on a page of this shape.
///
/// For whoever makes the pictures: mathematics typeset taller than this is
/// scaled down to it, and comes out grey for the trouble.
#[must_use]
pub fn tallest_picture(metrics: &kobo_ui::DisplayMetrics, area: ProseArea) -> i32 {
    metrics
        .tenth_mm(i32::from(MAX_PICTURE_MM) * 10)
        .min(area.height)
}

/// Where the book itself says a chapter begins.
///
/// A chapter starting halfway down the page, under the last paragraph of the
/// one before it, is the tell of something that reflows text rather than sets
/// a book. It is the difference a reader notices first, and the book already
/// stated where the boundaries are.
fn chapter_starts_of(document: &Document) -> BTreeSet<usize> {
    document
        .contents
        .iter()
        .map(|entry| entry.block)
        .filter(|&block| !inside_title(document, block))
        .collect()
}

/// Keep each navigation target addressable without treating a subtitle
/// or author credit as a new chapter.
fn inside_title(document: &Document, block: usize) -> bool {
    document
        .title_page
        .as_ref()
        .is_some_and(|leaf| leaf.contains(&block) && block != leaf.start)
}

/// The contents entries inside a file that open a chapter, and so a page.
///
/// A book that keeps several chapters in one file names each by an anchor,
/// and those start a page the way a file of their own would. An entry for a
/// section within a chapter does not: the contents of a manual or of
/// Moby-Dick's Etymology point at a paragraph or a minor heading partway
/// down a page, and breaking there scattered one page of reading over
/// several. A top-level entry is a chapter, and so is one at a first level
/// heading, which is the book's own word for where something starts.
///
/// A second level heading under a deeper entry was counted as one too, and
/// it is the level most books set their sections at. A book of summaries
/// that lists every section of every chapter, 1,489 of them with a third of
/// a page each, was given a page for each: a title and a byline alone on
/// one, then three quarters of a page, then white. A book that wants a page
/// before its second level headings says so in its stylesheet, and that is
/// still honoured.
fn chapters_inside_files(document: &Document) -> BTreeSet<usize> {
    document
        .contents
        .iter()
        .filter(|entry| {
            entry.depth == 0
                || document
                    .blocks
                    .get(entry.block)
                    .is_some_and(|block| matches!(block, Block::Heading { level: 1, .. }))
        })
        .filter(|entry| !inside_title(document, entry.block))
        .map(|entry| entry.block)
        .collect()
}

/// Whether the file that begins at `next` opens on a page of its own.
///
/// Every chapter of an EPUB is a file, but not every file is a chapter: a
/// converter that splits a long chapter at a size limit leaves a seam partway
/// through its paragraphs, and breaking there drops a field of white into the
/// middle of the chapter. So a seam only starts a page when
/// the book says something starts there: the contents name the file, the
/// file opens with a heading (after any ornament above it), or its first
/// block asks for a page break. A seam that carries none of those is a
/// continuation and keeps flowing.
///
/// This replaced a rule that a page had to be a quarter full before a seam
/// could end it, which was there for the one-line notice at the front of a
/// Project Gutenberg book. It also kept the last few lines of every chapter
/// on the page with the next chapter's title, so a dedication sat above
/// part one and a Contents tap landed under the tail of the chapter before.
fn seam_starts_a_page(document: &Document, chapter_starts: &BTreeSet<usize>, next: usize) -> bool {
    if chapter_starts.contains(&next) {
        return true;
    }
    if document
        .rich
        .get(&next)
        .is_some_and(|rich| rich.style.page_break_before)
    {
        return true;
    }
    document
        .blocks
        .get(next..)
        .unwrap_or_default()
        .iter()
        .find(|block| !matches!(block, Block::Picture { .. }))
        .is_some_and(|block| matches!(block, Block::Heading { .. }))
}

/// Ends a non-empty page: the publisher asked for a break, or a chapter
/// starts here.
///
/// A page break with nothing above it is not a break, it is a blank page, and
/// a book whose first chapter is listed in its contents would otherwise open
/// on one.
fn force_page_break(pages: &mut Vec<Vec<Piece>>, page: &mut Vec<Piece>, used: &mut i32) {
    if !page.is_empty() {
        pages.push(std::mem::take(page));
        *used = 0;
    }
}

/// Where `text` first is in `source`, looked for first where it nearly always
/// is: at the start, after the spaces the line before it was broken at.
///
/// Preparing a search costs more than the comparison that answers it, and it
/// is asked of every line of the book.
fn find_next(source: &str, text: &str) -> Option<usize> {
    let rest = source.trim_start();
    if !text.is_empty() && !text.starts_with(char::is_whitespace) && rest.starts_with(text) {
        return Some(source.len() - rest.len());
    }
    source.find(text)
}

/// A stretch of a piece's text that is a stretch of its block as written.
struct Run {
    /// Where it starts in the piece's text.
    within: usize,
    /// Where it starts in the block.
    source: usize,
    length: usize,
}

/// Where the words of a piece are in the block they came from, looking
/// forward from `from`.
///
/// Prose is one stretch: the piece is the block's own text between two
/// offsets. A piece packed as lines (`lines` says where it starts) is one
/// stretch for each line, because the line breaks in it are not the
/// block's. Nothing when a stretch is not found, which means the piece did
/// not come from this text as it stands.
fn runs_in_source(source: &str, from: usize, text: &str, lines: Option<usize>) -> Option<Vec<Run>> {
    if lines.is_none() {
        let start = from + find_next(source.get(from..)?, text)?;
        return Some(vec![Run {
            within: 0,
            source: start,
            length: text.len(),
        }]);
    }
    let mut at = from;
    let mut within = 0;
    let mut runs = Vec::new();
    for line in text.split('\n') {
        let start = at + find_next(source.get(at..)?, line)?;
        runs.push(Run {
            within,
            source: start,
            length: line.len(),
        });
        at = start + line.len();
        within += line.len() + 1;
    }
    Some(runs)
}

fn locate_pieces(
    document: &Document,
    pages: &mut [Vec<Piece>],
    cursors: &mut BTreeMap<Locator, usize>,
) {
    for piece in pages.iter_mut().flat_map(|page| page.iter_mut()) {
        let Some(source) = document
            .blocks
            .get(usize::try_from(piece.block).unwrap_or(usize::MAX))
            .and_then(Block::text)
        else {
            continue;
        };
        let cursor = cursors.entry(piece.block).or_default();
        // A piece that was told where it starts when it was packed is a
        // listing's: its lines are the book's words, but the breaks between
        // them are the wrapper's, so the piece as a whole is nowhere in the
        // block to be found. Each of its lines is, from where it starts.
        let known = piece
            .source_offset
            .and_then(|start| usize::try_from(start).ok());
        let Some(runs) = runs_in_source(source, known.unwrap_or(*cursor), &piece.text, known)
        else {
            // This piece could not be placed in its block. Leaving the cursor
            // where it is would let a later piece match text this one already
            // covered, which puts a highlight on the wrong words. Retiring the
            // block instead costs selection on the rest of it and keeps every
            // offset that is reported truthful.
            *cursor = source.len();
            continue;
        };
        let (Some(first), Some(last)) = (runs.first(), runs.last()) else {
            continue;
        };
        let (piece_from, piece_to) = (first.source, last.source + last.length);
        *cursor = piece_to;
        piece.source_offset = u32::try_from(piece_from).ok();
    }
}

/// The runs a piece is drawn in with `highlights` washed in grey over the
/// runs it already has, a found match among them. Grey on every panel, so a
/// match is not mistaken for one of the reader's own coloured highlights.
fn highlighted_spans(
    publisher: &[kobo_ui::RichTextSpan],
    text: &str,
    highlights: &[(usize, usize)],
) -> Vec<kobo_ui::RichTextSpan> {
    let washes = highlights
        .iter()
        .map(|&(start, end)| kobo_ui::Wash {
            start,
            end,
            tint: None,
        })
        .collect::<Vec<_>>();
    kobo_ui::washed_spans(publisher, text, &washes)
}

fn cell_runs(
    style: Option<&kobo_doc::RichBlock>,
    cell: &str,
    header: bool,
) -> Vec<kobo_ui::RichTextSpan> {
    let Some(style) = style else {
        return Vec::new();
    };
    let (mut spans, _, paragraph) =
        piece_presentation(&BookFaces::default(), Some(style), cell, &mut 0);
    spans.truncate(kobo_ui::MAX_RICH_TEXT_SPANS);
    for span in &mut spans {
        span.presentation.cell_alignment = paragraph.alignment;
        span.presentation.strong |= header;
    }
    spans
}

/// Gathers the run of rows starting at `from` back into the one table they
/// were cut out of.
///
/// Returns the rows, the widths their columns were measured at, and the index
/// of the first piece after them.
fn gather_table(
    document: &Document,
    pieces: &[Piece],
    from: usize,
) -> (Vec<kobo_ui::TableRow>, Vec<u16>, usize) {
    let mut rows = Vec::new();
    let mut weights = Vec::new();
    let mut at = from;
    while let Some(piece) = pieces.get(at) {
        let (Kind::Row { header }, Some((cells, columns))) = (piece.kind, &piece.row) else {
            break;
        };
        if weights.is_empty() {
            weights.clone_from(columns);
        }
        rows.push(kobo_ui::TableRow {
            header,
            cells: cells.clone(),
            spans: document
                .table_styles
                .get(&index_of(piece.block))
                .map_or_else(Vec::new, |styles| {
                    cells
                        .iter()
                        .enumerate()
                        .map(|(column, cell)| cell_runs(styles.get(column), cell, header))
                        .collect()
                }),
        });
        at += 1;
    }
    (rows, weights, at)
}

/// Back to a plain index, for looking at the blocks around one.
fn index_of(locator: Locator) -> usize {
    usize::try_from(locator).unwrap_or(usize::MAX)
}

/// How much room the start of the section after a heading needs.
///
/// Enough of whatever follows the heading to show that the section has begun:
/// [`KEEP_WITH_HEADING`] lines of prose, or the whole of a shorter block. A
/// second heading immediately under the first is its subtitle and needs to
/// come with it rather than be measured as a section of its own, so it is
/// followed through -- but only for a couple of steps, because a document can
/// be nothing but headings and this is measuring a page, not walking a book.
fn following_height(
    document: &Document,
    after: usize,
    pictures: &BTreeMap<String, kobo_ui::TilePicture>,
    metrics: &kobo_ui::DisplayMetrics,
    area: ProseArea,
    gap: i32,
) -> i32 {
    let mut total = 0;
    let mut at = after.saturating_add(1);
    for _ in 0..3 {
        let Some(block) = document.blocks.get(at) else {
            // Nothing follows, so nothing has to fit: a heading at the very
            // end of a document is the one that is allowed to stand alone.
            return total;
        };
        let kind = kind_of(block, document.rich.get(&at), false);
        if matches!(kind, Kind::Break | Kind::Rule) {
            // A rule or a seam is not the section starting.
            return total;
        }
        let size = kind.size();
        let height = if kind.is_small() {
            small_line(area.face)
        } else {
            size.line_height_in(area.face).max(1)
        };
        let (_, width) = quote_offsets(metrics, area.width, kind.depth());
        let width = item_indents(block, kind, area.face)
            .map_or(width, |hung| hung.width_in(area.width, area.face));
        // A picture that has been handed over is as tall as it is, and is
        // placed whole: a heading over one belongs on the page the picture is
        // on. Asked for a line's worth, "Illustrations" was left at the foot
        // of a page whose picture had gone overleaf.
        if let Block::Picture { name, .. } = block {
            if let Some(drawn) = pictures.get(name.as_str()) {
                // And the opening of its caption, which the picture will
                // not be placed without.
                // At the least it may be set at: a picture is drawn smaller
                // to stay on a page, so what introduces it has to ask for no
                // more than that. Asked for the whole height, the rule under
                // an article's headline went over with its lead picture and
                // left the first page a headline over white, when the
                // picture a little smaller would have kept both.
                return total
                    .saturating_add(least_plate(picture_height(*drawn, metrics, area), metrics))
                    .saturating_add(metrics.space(kobo_ui::Space::Small))
                    .saturating_add(gap.saturating_mul(2))
                    .saturating_add(caption_opening(document, at, metrics, area, gap));
            }
        }
        // A picture nobody has drawn yet cannot be measured, and a table row
        // is a shape rather than prose. Asking for one line's worth is enough
        // to keep the heading honest.
        let Some(text) = block.text() else {
            return total.saturating_add(height).saturating_add(gap);
        };
        let lines = wrap_text_in(text, width, size, area.face);
        // How much of the block has to fit before any of it may be placed.
        // Usually the opening couple of lines, but a block short enough that
        // splitting it would strand a widow cannot be split at all, so for
        // those the answer is the whole thing. Asking for two lines of a
        // three-line paragraph reserves room the paragraph will refuse to
        // use, and the heading is stranded anyway.
        let (bottom, top, avoid) = split_rules(document.rich.get(&at));
        let wanted = if avoid || lines.len() < bottom + top {
            lines.len()
        } else {
            KEEP_WITH_HEADING.max(bottom)
        };
        total = total.saturating_add(gap).saturating_add(
            i32::try_from(wanted)
                .unwrap_or(i32::MAX)
                .saturating_mul(height),
        );
        if !kind.is_heading() {
            return total;
        }
        at = at.saturating_add(1);
    }
    total
}

/// What each column of the table starting at `from` wants to be.
///
/// Measured over every row of the table at once, and in pixels, because that
/// is the only unit both this and the layout agree on. The layout squeezes
/// these to fit the panel; the point of measuring them here is that a table
/// split across two pages is squeezed by the same amounts on both.
/// Whether a table's first row names the columns of figures under it.
///
/// A first row of words only names columns when there is something else
/// beneath it. A book's contents is a table of words from top to bottom, and
/// reading its first row as a heading greyed out "Chapter I" and drew a rule
/// under it, as though the first chapter were the title of the rest.
fn names_figures(blocks: &[Block], first: usize, cells: &[String]) -> bool {
    kobo_ui::row_names_the_columns(cells)
        && blocks
            .get(first + 1..)
            .unwrap_or_default()
            .iter()
            .map_while(|block| match block {
                Block::Row { cells, .. } => Some(cells),
                _ => None,
            })
            .any(|cells| !kobo_ui::row_names_the_columns(cells))
}

fn table_columns(
    document: &Document,
    from: usize,
    metrics: &DisplayMetrics,
    area: ProseArea,
) -> Vec<u16> {
    let mut wants: Vec<u16> = Vec::new();
    // The widest thing in each column that a line cannot be broken inside.
    let mut words: Vec<i32> = Vec::new();
    let blocks = &document.blocks;
    for block in &blocks[from.min(blocks.len())..] {
        let Block::Row { cells, .. } = block else {
            break;
        };
        for (column, cell) in cells.iter().take(kobo_ui::MAX_TABLE_COLUMNS).enumerate() {
            let width = kobo_ui::measure_text_in(cell, FontSize::Body, area.face)
                .0
                .clamp(0, i32::from(u16::MAX));
            let width = u16::try_from(width).unwrap_or(u16::MAX);
            match wants.get_mut(column) {
                Some(want) => *want = (*want).max(width),
                None => wants.push(width),
            }
            let word = widest_word(&loosened(cell), area);
            match words.get_mut(column) {
                Some(widest) => *widest = (*widest).max(word),
                None => words.push(word),
            }
        }
    }
    if document.table_styles.contains_key(&from) && !wants.is_empty() {
        let count = i32::try_from(wants.len()).unwrap_or(1);
        let used = wants.iter().map(|&w| i32::from(w)).sum::<i32>()
            + (count - 1) * metrics.space(kobo_ui::Space::Small);
        if used < area.width {
            let extra = u16::try_from((area.width - used) / count).unwrap_or_default();
            for width in &mut wants {
                *width = width.saturating_add(extra);
            }
        }
    }
    share_columns(&wants, &words, metrics, area).unwrap_or(wants)
}

/// How wide the longest unbroken run of a cell is.
fn widest_word(cell: &str, area: ProseArea) -> i32 {
    cell.split_whitespace()
        .map(|word| kobo_ui::measure_text_in(word, FontSize::Body, area.face).0)
        .max()
        .unwrap_or(0)
}

/// Shares a page's width between columns that want more of it than there is.
///
/// The layout shares it in proportion to what each column asked for beyond a
/// bare minimum. That takes a little from every column, and a little is
/// enough to break `40001+3500` or `IAUGKS` across two lines in a column a
/// letter too narrow, beside a column of sentences with room to spare. So the
/// short columns are given what they asked for here and the long ones divide
/// what is left, and no column is made narrower than its longest word.
///
/// Where even the longest words do not all fit, the shorter ones do and the
/// longest are broken: one ragged column instead of a table of them.
///
/// `None` leaves it to the layout: everything fits, or nothing sensible does.
/// The widths handed back fit the page as they are, so the layout uses them
/// unchanged and every runtime draws the table that was measured.
fn share_columns(
    wants: &[u16],
    words: &[i32],
    metrics: &DisplayMetrics,
    area: ProseArea,
) -> Option<Vec<u16>> {
    let count = i32::try_from(wants.len()).ok().filter(|count| *count > 0)?;
    let between = metrics
        .space(kobo_ui::Space::Small)
        .saturating_mul(count - 1);
    let usable = area.width - between;
    let minimum = metrics.tenth_mm(kobo_ui::MIN_TABLE_COLUMN_TENTH_MM);
    let columns: Vec<(i32, i32)> = wants
        .iter()
        .zip(words)
        .map(|(want, word)| {
            let want = i32::from(*want);
            ((*word).max(minimum).min(want), want)
        })
        .collect();
    let sum = |width: &dyn Fn(i32, i32) -> i32| -> i32 {
        columns
            .iter()
            .map(|(least, want)| width(*least, *want))
            .fold(0, i32::saturating_add)
    };
    if sum(&|_, want| want) <= usable || sum(&|least, _| least.min(minimum)) > usable {
        return None;
    }
    let words_fit = sum(&|least, _| least) <= usable;
    let width = |level: i32, least: i32, want: i32| {
        if words_fit {
            level.clamp(least, want)
        } else {
            level.max(minimum).min(least)
        }
    };
    // The widest any column may be for all of them to fit.
    let (mut low, mut high) = (0, usable);
    while low < high {
        let middle = low + (high - low + 1) / 2;
        if sum(&|least, want| width(middle, least, want)) <= usable {
            low = middle;
        } else {
            high = middle - 1;
        }
    }
    columns
        .iter()
        .map(|(least, want)| u16::try_from(width(low, *least, *want)).ok())
        .collect()
}

/// A measurement written so that a line can end inside it.
///
/// `(3.71±5.12)×10⁹` is one unbroken word, and in a column too narrow for it
/// the line ended wherever it ran out: `×1` on one line and `0⁹` under it,
/// which reads as another number. With room round its signs it ends at one.
fn loosened(cell: &str) -> std::borrow::Cow<'_, str> {
    if !cell.contains(['±', '×']) {
        return std::borrow::Cow::Borrowed(cell);
    }
    let mut out = String::with_capacity(cell.len() + 8);
    for (at, character) in cell.char_indices() {
        if matches!(character, '±' | '×') {
            // Nothing to its left means it belongs to what follows.
            if at > 0 && !out.ends_with([' ', '(']) {
                out.push(' ');
            }
            out.push(character);
            if at > 0 && !cell[at + character.len_utf8()..].starts_with([' ', ')']) {
                out.push(' ');
            }
        } else {
            out.push(character);
        }
    }
    std::borrow::Cow::Owned(out)
}

/// The cells of a row as they are set, given the columns they go in.
fn set_cells(cells: &[String], widths: &[i32], stacked: bool, area: ProseArea) -> Vec<String> {
    cells
        .iter()
        .enumerate()
        .map(|(column, cell)| {
            let fits = stacked
                || widths
                    .get(column)
                    .is_none_or(|width| widest_word(cell, area) <= *width);
            if fits {
                cell.clone()
            } else {
                loosened(cell).into_owned()
            }
        })
        .collect()
}

/// The width the layout will give each column of a table, and whether it
/// gave up on columns and stacked the cells instead.
///
/// This repeats the layout's arithmetic rather than asking it, for the same
/// reason [`picture_height`] repeats the picture's: pagination has to be a
/// pure function of the document, or the page a row lands on depends on what
/// happened to be drawn before it.
fn column_widths(columns: &[u16], metrics: &DisplayMetrics, area: ProseArea) -> (Vec<i32>, bool) {
    let count = columns.len().min(kobo_ui::MAX_TABLE_COLUMNS);
    if count == 0 {
        return (Vec::new(), true);
    }
    let gap = metrics.space(kobo_ui::Space::Small);
    let between = gap.saturating_mul(i32::try_from(count).unwrap_or(1) - 1);
    let usable = (area.width - between).max(0);
    let minimum = metrics.tenth_mm(kobo_ui::MIN_TABLE_COLUMN_TENTH_MM);
    let wants: Vec<i32> = columns[..count]
        .iter()
        .map(|want| i32::from(*want))
        .collect();
    kobo_ui::table_column_widths(&wants, usable, minimum)
}

/// One row of a table, ready to be put on a page.
fn row_piece(block: usize, kind: Kind, cells: &[String], columns: &[u16]) -> Piece {
    Piece {
        block: Locator::try_from(block).unwrap_or(Locator::MAX),
        text: String::new(),
        kind,
        spans: Vec::new(),
        formulae: Vec::new(),
        presentation: kobo_ui::ParagraphPresentation::default(),
        source_offset: None,
        row: Some((cells.to_vec(), columns.to_vec())),
        plate_mm: None,
        right_leaf: None,
    }
}

/// How tall a row will be drawn, so a page can be packed around it.
///
/// `labels` is the row that names the table's columns and `index` where this
/// row sits under it, because a stacked cell is drawn with its heading
/// written beside it and a label nobody measured is a line nobody counted.
fn row_height(
    styles: Option<&Vec<kobo_doc::RichBlock>>,
    cells: &[String],
    columns: &[u16],
    labels: &[String],
    index: usize,
    metrics: &DisplayMetrics,
    area: ProseArea,
) -> i32 {
    let line = FontSize::Body.line_height_in(area.face).max(1);
    let (widths, stacked) = column_widths(columns, metrics, area);
    if widths.is_empty() {
        return line;
    }
    // Past its floor the layout stops drawing columns and sets each cell as
    // its own full-width lines, so the row is as tall as all of them
    // together rather than as tall as the tallest of them.
    if stacked {
        let mut height = metrics.space(kobo_ui::Space::Small);
        for (column, cell) in cells.iter().take(widths.len()).enumerate() {
            if cell.trim().is_empty() {
                continue;
            }
            let labelled = kobo_ui::stacked_cell(labels, index, column, cell);
            let runs = cell_runs(styles.and_then(|row| row.get(column)), cell, false);
            let shifted = kobo_ui::stacked_runs(
                &runs,
                labelled.as_deref().map_or(0, |s| s.len() - cell.len()),
            );
            let cell = labelled.as_deref().unwrap_or(cell);
            let lines = kobo_ui::wrap_indented_text(
                cell,
                &shifted,
                area.width.max(1),
                0,
                FontSize::Body,
                area.face,
                &[],
                line,
            );
            height = height.saturating_add(lines_high(lines.len(), line));
        }
        return height.max(line);
    }
    let mut tallest = line;
    for (column, cell) in cells.iter().take(widths.len()).enumerate() {
        let width = widths.get(column).copied().unwrap_or(0).max(1);
        let runs = cell_runs(styles.and_then(|row| row.get(column)), cell, false);
        let lines = kobo_ui::wrap_indented_text(
            cell,
            &runs,
            width,
            0,
            FontSize::Body,
            area.face,
            &[],
            line,
        );
        tallest = tallest.max(lines_high(lines.len(), line));
    }
    tallest
}

/// How much of the page a row takes as the layout draws it: the cells, and
/// under a column of cells the half gap that spaces it from the next row.
///
/// A heading row is also ruled off, with a gap around the rule. The pages
/// used to be packed as if every row were spaced like a paragraph, which was
/// close for a table with one heading row and short for one whose every row
/// is a heading, as a list of labelled facts is. A page of such rows ran
/// past the foot, and with a banner under it the screen was refused.
/// Stacked rows carry their own spacing in [`row_height`].
fn row_drawn(cells: i32, header: bool, stacked: bool, metrics: &DisplayMetrics) -> i32 {
    if stacked {
        return cells;
    }
    let gap = metrics.space(kobo_ui::Space::Small);
    let rule = if header {
        gap.saturating_add(metrics.rule_thickness())
    } else {
        0
    };
    cells.saturating_add(gap / 2).saturating_add(rule)
}

fn lines_high(lines: usize, line: i32) -> i32 {
    i32::try_from(lines)
        .unwrap_or(1)
        .max(1)
        .saturating_mul(line)
}

#[derive(Clone, Debug)]
struct LayoutJob {
    metrics: DisplayMetrics,
    area: ProseArea,
    batch: Batch,
    // Only needed on resume. The local window stays interactive while the
    // canonical pagination advances independently from the start.
    resume: Option<Batch>,
    /// Whether a turn back from the first page of the resume window is
    /// waiting for the layout to reach the page before it.
    back: bool,
}

#[derive(Clone, Debug, Default)]
struct Batch {
    pages: Vec<Vec<Piece>>,
    flow: Option<Flow>,
    offsets: BTreeMap<Locator, usize>,
    stop: usize,
    facing: Option<Vec<bool>>,
    pending_leaf: Vec<Piece>,
}

/// Everything crossing a yield belongs to the current layout. No prefix is
/// re-wrapped, even across a table, a deferred plate or a paragraph seam.
#[derive(Clone, Debug, Default)]
struct Flow {
    page: Vec<Piece>,
    used: i32,
    chapter_starts: BTreeSet<usize>,
    contents_rows: BTreeMap<usize, front::ContentsRow>,
    opens_chapter: BTreeSet<usize>,
    file_has_words: bool,
    columns: Vec<u16>,
    head: Option<(usize, Vec<String>)>,
    row_index: usize,
    waiting: Option<(Waiting, usize)>,
    due: VecDeque<usize>,
    broken_off: Option<BrokenOff>,
    next: usize,
    start_within: usize,
}

impl Flow {
    fn new(document: &Document, next: usize) -> Self {
        let chapter_starts = chapter_starts_of(document);
        Self {
            contents_rows: front::contents_rows(document, &chapter_starts),
            chapter_starts,
            opens_chapter: chapters_inside_files(document),
            next,
            ..Self::default()
        }
    }
}

// A packing loop: measure, place, and break when the page is full. Splitting
// it would mean handing the same six pieces of state to each half, and the
// hand-off is where an off-by-one in a page break would hide.
#[allow(clippy::too_many_lines)]
fn paginate(
    document: &Document,
    highlights: &BTreeSet<Locator>,
    faces: &BookFaces,
    pictures: &BTreeMap<String, kobo_ui::TilePicture>,
    metrics: &kobo_ui::DisplayMetrics,
    area: ProseArea,
    batch: &mut Batch,
) -> bool {
    if area.width <= 0 || area.height <= 0 {
        batch.flow = None;
        return !document.blocks.is_empty();
    }
    let mut pages = std::mem::take(&mut batch.pages);
    let gap = area.gap;
    let row_gap = metrics.space(kobo_ui::Space::Small);
    let mut capped = false;
    let Flow {
        mut page,
        mut used,
        chapter_starts,
        contents_rows,
        opens_chapter,
        mut file_has_words,
        mut columns,
        mut head,
        mut row_index,
        mut waiting,
        mut due,
        mut broken_off,
        mut next,
        mut start_within,
    } = batch.flow.take().unwrap_or_else(|| Flow::new(document, 0));

    'blocks: loop {
        if pages.len() >= batch.stop && pages.len() < MAX_PAGES {
            batch.flow = Some(Flow {
                page,
                used,
                chapter_starts,
                contents_rows,
                opens_chapter,
                file_has_words,
                columns,
                head,
                row_index,
                waiting,
                due,
                broken_off,
                next,
                start_within,
            });
            batch.pages = pages;
            return false;
        }
        // A picture that waited is set once the page has turned, and before
        // anything that the words around it must not be carried across: a
        // heading, a table, another picture, the end of the book.
        if let Some((figure, since)) = waiting.take() {
            if pages.len() > since || !runs_on(document, &opens_chapter, next) {
                due.extend(figure.blocks());
            } else {
                waiting = Some((figure, since));
            }
        }
        let (index, late, resumed) = match (due.pop_front(), broken_off.take()) {
            (Some(index), unfinished) => {
                broken_off = unfinished;
                (index, true, None)
            }
            (None, Some(part)) => (part.block, true, Some(part)),
            (None, None) => (next, false, None),
        };
        let Some(block) = document.blocks.get(index) else {
            break;
        };
        let within = std::mem::take(&mut start_within);
        if !late {
            next += 1;
        }
        let rich = document.rich.get(&index);
        let Ok(index) = Locator::try_from(index) else {
            break;
        };
        if pages.len() >= MAX_PAGES {
            capped = true;
            break;
        }
        // Pre-paginated resources occupy exactly one page, even before the
        // renderer supplies a handle. Blank leaves still have a real locator.
        if let Block::Picture { name, alt, .. } = block {
            if name.starts_with(kobo_doc::epub::FIXED_PREFIX) {
                force_page_break(&mut pages, &mut page, &mut used);
                if pages.len() >= MAX_PAGES {
                    capped = true;
                    break;
                }
                let mut leaves = vec![columns::plate(index, alt)];
                if !batch.paired(index_of(index))
                    && !late
                    && columns::pair(document, index_of(index), metrics.width > metrics.height)
                {
                    if let Some(Block::Picture { alt, .. }) = document.blocks.get(next + 1) {
                        leaves.push(columns::plate(index + 2, alt));
                        next += 2;
                    }
                }
                pages.push(leaves);
                file_has_words = false;
                continue;
            }
        }
        let paired = batch.paired(index_of(index));
        if page
            .last()
            .is_some_and(|p| batch.paired(index_of(p.block)) != paired)
        {
            force_page_break(&mut pages, &mut page, &mut used);
        }
        let mut area = area;
        if paired {
            area.width = kobo_ui::book::column_width(area.width, area.gap);
        }
        let vertical = columns::vertical(document, index_of(index));
        if page
            .last()
            .and_then(|p| columns::vertical(document, index_of(p.block)))
            != vertical
        {
            force_page_break(&mut pages, &mut page, &mut used);
        }
        let kind = kind_of(block, rich, highlights.contains(&index));
        // A seam is a new page when the book marks a start there, or when the
        // file before it held only pictures: a cover or a plate is a page,
        // and the words of the next file drawn under it are not.
        if kind == Kind::Break {
            let next = index_of(index) + 1;
            if !file_has_words
                || seam_starts_a_page(document, &chapter_starts, next)
                || (batch.paired(next) && document.spine_sides.contains_key(&next))
            {
                force_page_break(&mut pages, &mut page, &mut used);
            }
            file_has_words = false;
            continue;
        }
        // A chapter the contents name starts a page wherever it is in its
        // file, so going to it never lands under the end of the one before.
        // Decorative captions preceding the title in a text-only edition
        // belong with it. Giving them a page strands a line or two between
        // the cover and the title.
        // A printed contents heading and its links belong together, even
        // when they follow the credits in the same XHTML document.
        let starts_contents = contents_rows.contains_key(&(index_of(index) + 1))
            && !contents_rows.contains_key(&index_of(index))
            && (matches!(kind, Kind::Heading(_)) || rich.is_some_and(|r| r.style.contents_entry));
        if starts_contents
            || (opens_chapter.contains(&index_of(index))
                && !page.iter().all(|p| p.kind == Kind::Caption))
        {
            force_page_break(&mut pages, &mut page, &mut used);
        }
        file_has_words |= !matches!(block, Block::Picture { .. });
        if rich.is_some_and(|rich| rich.style.page_break_before)
            && !inside_title(document, index_of(index))
        {
            force_page_break(&mut pages, &mut page, &mut used);
        }
        let kind = if document.is_epub
            && matches!(kind, Kind::Heading(_))
            && ((page.is_empty()
                && (opens_chapter.contains(&index_of(index))
                    || rich.is_some_and(|r| r.style.page_break_before)))
                || matches!(page.as_slice(), [caption] if caption.kind == Kind::Caption
                    && opens_chapter.contains(&index_of(caption.block))))
        {
            Kind::Heading(1)
        } else {
            kind
        };
        if let (Some(text), Some(format)) = (
            block.text(),
            columns::format(document, index_of(index), 0, usize::MAX),
        ) {
            let (extent, capacity) = if vertical.is_some() {
                (area.height, area.width)
            } else {
                (area.width, area.height)
            };
            let pitch = format.pitch(area.face);
            let emphasis = rich.map_or_else(Vec::new, |r| block_emphasis(r, faces));
            let lines = format.ranges(text, &emphasis, extent, area.face);
            let mut placed = lines.iter().position(|&(_, end)| end > within).unwrap_or(0);
            let mut source_at = 0;
            while placed < lines.len() {
                let seam = if page.is_empty() || vertical.is_some() {
                    0
                } else {
                    gap
                };
                let room = (capacity - used - seam) / pitch;
                if room < 1 && !page.is_empty() {
                    force_page_break(&mut pages, &mut page, &mut used);
                    continue;
                }
                if pages.len() >= MAX_PAGES {
                    capped = true;
                    break 'blocks;
                }
                let take = usize::try_from(room.max(1))
                    .unwrap_or(1)
                    .min(lines.len() - placed);
                let from = lines[placed].0;
                let to = lines[placed + take - 1].1;
                let fragment = &text[from..to];
                source_at = source_at.max(from);
                let (spans, formulae, presentation) =
                    piece_presentation(faces, rich, fragment, &mut source_at);
                page.push(Piece {
                    block: index,
                    text: fragment.to_owned(),
                    kind: Kind::Body,
                    spans,
                    formulae,
                    presentation,
                    source_offset: u32::try_from(from).ok(),
                    row: None,
                    plate_mm: None,
                    right_leaf: None,
                });
                used += seam + lines_high(take, pitch);
                placed += take;
            }
            if rich.is_some_and(|r| r.style.page_break_after) {
                force_page_break(&mut pages, &mut page, &mut used);
            }
            continue;
        }
        let size = kind.size();
        // A heading is drawn by the toolkit in the interface face, whatever
        // face the book asked for, and at the size its level is set at, so
        // that is what it has to be measured at here. Measuring it as the
        // book's own type set a two-line heading that was drawn as three,
        // and the line that made was drawn over the page number.
        let heading = matches!(kind, Kind::Heading(_));
        let wrap_size = if let Kind::Heading(level) = kind {
            kobo_ui::FontSize::for_heading_level(level)
        } else {
            size
        };
        let wrap_face = if heading {
            kobo_ui::Face::default()
        } else {
            area.face
        };
        let natural_height = wrap_size.line_height_in(wrap_face);
        // A publisher face reports its own metrics, and a structurally valid
        // font whose ascent, descent and line gap are all zero would make this
        // a divisor of zero further down. A book must not be able to choose
        // the panic, so a line is at least one pixel tall.
        let natural_height = natural_height.max(1);
        // The toolkit sets a heading's lines solid; only prose is given the
        // book's line spacing, so only prose may be charged for it.
        // Small type likewise: it is set solid, with air of its own.
        let line_percent = rich.filter(|_| !heading && !kind.is_small()).map(|rich| {
            reading_line_percent(
                rich.style.line_height_percent,
                wrap_size.em_in(wrap_face),
                natural_height,
            )
        });
        let height = if kind.is_small() {
            small_line(wrap_face)
        } else {
            line_percent
                .map_or(natural_height, |percent| {
                    natural_height.saturating_mul(i32::from(percent)) / 100
                })
                .max(1)
        };
        let (_, mut width) = quote_offsets(metrics, area.width, kind.depth());
        // An item is set in from the margin by its level in the list, with
        // its mark hung out to the left of its words, and wrapped in the room
        // that leaves.
        let hung = item_indents(block, kind, area.face);
        if let Some(hung) = hung {
            width = hung.width_in(area.width, area.face);
        }
        let rich_layout = rich.filter(|_| matches!(kind, Kind::Body | Kind::Preformatted));
        let extra_height = rich_layout.map_or(0, |rich| {
            natural_height.saturating_mul(i32::from(
                rich.style
                    .margin_before_em
                    .saturating_add(rich.style.margin_after_em),
            )) / 100
        });
        let first_indent = rich_layout.map_or(0, |rich| {
            kobo_ui::measure_text_in("M", kobo_ui::FontSize::Body, area.face)
                .0
                .saturating_mul(i32::from(rich.style.first_line_indent_em))
                / 100
        });

        // Furniture takes a line's worth of room and carries no words, so it
        // is placed rather than wrapped -- and never left alone at the top of
        // a page, where a rule with nothing above it reads as a mistake.
        if kind.is_furniture() {
            if page.is_empty() {
                continue;
            }
            let seam = seam_height(document, &page, index, kind, metrics, gap);
            // A rule goes with what it introduces, as a heading does. Left
            // at the foot of a page with nothing under it, it closes the
            // page like the end of the book, and the line it was ruling
            // off stands alone at the top of the next.
            let introduced = if kind == Kind::Rule {
                let whole =
                    following_height(document, index_of(index), pictures, metrics, area, gap);
                // A picture under the rule that can wait for the next page
                // does not hold the rule to its own height: the words after
                // it are what the rule will stand over on this page, so it
                // is their opening that has to fit.
                let figure = Waiting::of(document, index_of(index) + 1);
                let may_wait = matches!(
                    document.blocks.get(figure.picture),
                    Some(Block::Picture {
                        illustration: true,
                        ..
                    })
                ) && waiting.is_none()
                    && runs_on(document, &opens_chapter, figure.end);
                if may_wait {
                    whole.min(following_height(
                        document,
                        figure.end - 1,
                        pictures,
                        metrics,
                        area,
                        gap,
                    ))
                } else {
                    whole
                }
            } else {
                0
            };
            if used + gap + seam + height + introduced > area.height {
                pages.push(std::mem::take(&mut page));
                used = 0;
                continue;
            }
            used += gap + seam + height;
            page.push(Piece {
                block: index,
                text: String::new(),
                kind,
                spans: Vec::new(),
                formulae: Vec::new(),
                presentation: kobo_ui::ParagraphPresentation::default(),
                source_offset: None,
                row: None,
                plate_mm: None,
                right_leaf: None,
            });
            continue;
        }

        if let Some(&row) = contents_rows.get(&index_of(index)) {
            let target = row.target;
            if let Some((title, entry)) = front::entry(block, document, row, metrics, area)
                .filter(|(_, height)| *height <= area.height)
            {
                // Rows have a gap on each side of their separator.
                let separator = match page.last().map(|p| p.kind) {
                    None => 0,
                    Some(Kind::Contents(_)) => 2 * metrics.tenth_mm(2),
                    _ => {
                        gap + seam_height(
                            document,
                            &page,
                            index,
                            Kind::Contents(target),
                            metrics,
                            gap,
                        )
                    }
                };
                // The menu on a contents page stays visible. A runtime
                // status strip sits above it when the clock is enabled.
                let bar = area
                    .height
                    .saturating_sub(metrics.epub_page_area(true).height)
                    .max(0)
                    .saturating_add(metrics.status_band_height());
                let reserve = if page.iter().any(|p| matches!(p.kind, Kind::Contents(_))) {
                    0
                } else {
                    bar
                };
                if used + separator + entry + reserve > area.height
                    || page.len() >= kobo_ui::MAX_ROWS
                {
                    force_page_break(&mut pages, &mut page, &mut used);
                    used = bar;
                } else {
                    used += separator + reserve;
                }
                used += entry;
                page.push(Piece {
                    block: index,
                    kind: Kind::Contents(target),
                    text: title,
                    spans: Vec::new(),
                    formulae: Vec::new(),
                    presentation: kobo_ui::ParagraphPresentation::PLAIN,
                    source_offset: None,
                    row: None,
                    plate_mm: None,
                    right_leaf: None,
                });
                continue;
            }
        }

        // A table row is placed whole. Its cells are laid out side by side,
        // so unlike prose there is no first half of it that reads correctly
        // on its own: half a row is the top half of several columns at once.
        if let Block::Row { cells, header } = block {
            if columns.is_empty() {
                columns = table_columns(document, index_of(index), metrics, area);
                // A row the book marked as the heading is one, whatever is
                // under it; only an unmarked row is judged by what follows.
                head = (*header || names_figures(&document.blocks, index_of(index), cells))
                    .then(|| (index_of(index), cells.clone()));
                row_index = 0;
            }
            let labels = head.as_ref().map_or(&[][..], |(_, cells)| cells.as_slice());
            let (widths, stacked) = column_widths(&columns, metrics, area);
            let cells = &set_cells(cells, &widths, stacked, area);
            // Marked as the heading it is, whatever the markup called it:
            // LaTeXML writes every cell as data, and the layout has to know
            // which row names the others before it can say so beside them.
            let kind = if row_index == 0 && head.is_some() {
                Kind::Row { header: true }
            } else {
                kind
            };
            let header = matches!(kind, Kind::Row { header: true });
            let next_row = match document.blocks.get(index_of(index) + 1) {
                Some(Block::Row { cells, .. }) => Some(set_cells(cells, &widths, stacked, area)),
                _ => None,
            };
            // Stacked, the heading row is not drawn at all: its headings are
            // written beside the values instead, so it takes no room. Unless
            // it is the whole table, when there are no values to write them
            // beside and it is read as the one row it is.
            let under = next_row.map(|next| {
                row_drawn(
                    row_height(
                        document.table_styles.get(&(index_of(index) + 1)),
                        &next,
                        &columns,
                        labels,
                        1,
                        metrics,
                        area,
                    ),
                    false,
                    stacked,
                    metrics,
                )
            });
            let unseen = stacked
                && row_index == 0
                && !labels.is_empty()
                && under.is_some_and(|under| under <= area.height);
            let labels = if row_index == 0 && !unseen {
                &[][..]
            } else {
                labels
            };
            let height = if unseen {
                0
            } else {
                row_drawn(
                    row_height(
                        document.table_styles.get(&index_of(index)),
                        cells,
                        &columns,
                        labels,
                        row_index,
                        metrics,
                        area,
                    ),
                    header,
                    stacked,
                    metrics,
                )
            };
            // A row taller than the page cannot be placed whole on any page.
            // It used to be placed anyway and drawn off the foot of the
            // panel, which the renderer refuses, so a book that keeps a
            // chapter in one cell of a table, as pages laid out with tables
            // do, could not be read past that point. Its cells are set as
            // the paragraphs they are instead, one under the other.
            let heading_again = match &head {
                Some((at, cells)) if *at != index_of(index) && !stacked => row_drawn(
                    row_height(
                        document.table_styles.get(at),
                        cells,
                        &columns,
                        &[],
                        0,
                        metrics,
                        area,
                    ),
                    true,
                    false,
                    metrics,
                ),
                _ => 0,
            };
            if height > area.height - heading_again {
                for (column, cell) in cells.iter().enumerate() {
                    if cell.trim().is_empty() {
                        continue;
                    }
                    let labelled = kobo_ui::stacked_cell(labels, row_index, column, cell);
                    place_lines(
                        labelled.as_deref().unwrap_or(cell),
                        index,
                        &mut Placing {
                            seam: seam_height(document, &page, index, Kind::Body, metrics, gap),
                            caption: 0,
                            pages: &mut pages,
                            page: &mut page,
                            used: &mut used,
                            gap,
                            shrinks: true,
                        },
                        area,
                    );
                }
                if pages.len() >= MAX_PAGES {
                    batch.pages = pages;
                    return true;
                }
                // The rows after it are a table of their own, measured and
                // headed afresh: the layout sees them apart from the rows
                // before, and has to be told the same thing this was.
                columns.clear();
                head = None;
                row_index = 0;
                continue;
            }
            // The row that names the columns goes with the first row under
            // it, as a heading goes with its section. Alone at the foot of a
            // page it named nothing, and stacked, where it is not drawn, it
            // left a table on that page with nothing in it to draw, which
            // the renderer refused.
            let introduced = under
                .filter(|_| row_index == 0 && head.is_some())
                .map_or(0, |under| under + if stacked { row_gap } else { 0 });
            let introduced = if height + introduced > area.height {
                0
            } else {
                introduced
            };
            // Rows in a run are one table on the screen, spaced by the table
            // itself; only the first is set apart from what comes before it.
            let follows_row = page
                .last()
                .is_some_and(|piece| matches!(piece.kind, Kind::Row { .. }));
            let lead = if page.is_empty() {
                0
            } else if follows_row {
                if stacked {
                    row_gap
                } else {
                    0
                }
            } else {
                gap + seam_height(document, &page, index, kind, metrics, gap)
            };
            if !page.is_empty() && used + lead + height + introduced > area.height {
                pages.push(std::mem::take(&mut page));
                used = 0;
                // The heading row goes at the top of the continuation, drawn
                // and charged for exactly as the layout will draw it.
                if let Some((at, cells)) = head.clone().filter(|(at, _)| *at != index_of(index)) {
                    if !stacked {
                        used += row_drawn(
                            row_height(
                                document.table_styles.get(&at),
                                &cells,
                                &columns,
                                &[],
                                0,
                                metrics,
                                area,
                            ),
                            true,
                            false,
                            metrics,
                        );
                    }
                    page.push(row_piece(at, Kind::Row { header: true }, &cells, &columns));
                }
                used += height;
            } else {
                used += lead + height;
            }
            page.push(row_piece(index_of(index), kind, cells, &columns));
            row_index += 1;
            continue;
        }
        // Anything that is not a row ends the table before it, so the next
        // one is measured afresh.
        columns.clear();
        head = None;
        row_index = 0;

        // A listing is packed by its own lines, which are not the lines
        // prose would wrap to: it is set in another face, inside a panel,
        // and broken only where a terminal would break it. Each piece is a
        // panel of its own, so a listing longer than the page goes over it
        // as two panels rather than as one cut off at the foot.
        if kind == Kind::Listing {
            let Some(text) = block.text() else { continue };
            let lines = kobo_ui::command_lines(text, area.width, metrics);
            // Where each line starts in the listing as the book wrote it.
            // The lines are not the book's: a long one is broken, the spaces
            // it broke at are dropped, and so the piece made of them cannot
            // be looked for in the block afterwards as prose is. Its place
            // is written down here, where it is known.
            let starts = line_offsets(text, &lines);
            let mut placed = resumed.as_ref().map_or_else(
                || saved_line(starts.as_deref(), within).unwrap_or(0),
                |part| part.placed,
            );
            while placed < lines.len() {
                let seam = if follows_another(page.last(), index, placed) {
                    seam_height(document, &page, index, kind, metrics, gap)
                } else {
                    0
                };
                let lead = if page.is_empty() { 0 } else { gap + seam };
                let left = lines.len() - placed;
                let fits = kobo_ui::command_lines_within(area.height - used - lead, metrics);
                let mut take = paragraph_take(rich, fits, left, page.is_empty());
                if take == 0 && page.is_empty() {
                    // Taller than a whole page, or a page too small for the
                    // rule about lines left alone: as much as there is room
                    // for, and never nothing.
                    take = kobo_ui::command_lines_within(area.height, metrics).clamp(1, left);
                }
                let take = if placed == 0
                    && take < left
                    && rich_layout.is_some_and(|r| usize::from(r.style.initial_lines) > take)
                {
                    0
                } else {
                    take
                };
                if take == 0 {
                    pages.push(std::mem::take(&mut page));
                    used = 0;
                    if pages.len() >= MAX_PAGES {
                        batch.pages = pages;
                        return true;
                    }
                    if let Some((figure, _)) = waiting.take() {
                        due.extend(figure.blocks());
                        broken_off = Some(BrokenOff {
                            block: index_of(index),
                            placed,
                            source_at: 0,
                        });
                        continue 'blocks;
                    }
                    continue;
                }
                used += lead + kobo_ui::command_block_height(take, metrics);
                page.push(Piece {
                    block: index,
                    text: lines[placed..placed + take].join("\n"),
                    kind,
                    spans: Vec::new(),
                    formulae: Vec::new(),
                    presentation: kobo_ui::ParagraphPresentation::default(),
                    source_offset: starts
                        .as_deref()
                        .and_then(|starts| starts.get(placed))
                        .and_then(|(start, _)| u32::try_from(*start).ok()),
                    row: None,
                    plate_mm: None,
                    right_leaf: None,
                });
                placed += take;
            }
            continue;
        }

        // A picture is placed whole or moved to the next page: there is no
        // half of one to leave behind, which is what the line-by-line packing
        // below does for prose. A picture nobody has handed over yet falls
        // through to that packing with its description standing in for it.
        let described;
        let text = if let Block::Picture {
            name,
            alt,
            illustration,
        } = block
        {
            if let Some(drawn) = pictures.get(name.as_str()) {
                let seam = seam_height(document, &page, index, kind, metrics, gap);
                let caption = caption_opening(document, index_of(index), metrics, area, gap);
                let figure = Waiting::of(document, index_of(index));
                if *illustration
                    && !late
                    && waiting.is_none()
                    && !page.is_empty()
                    && runs_on(document, &opens_chapter, figure.end)
                    && goes_over(
                        picture_height(*drawn, metrics, area),
                        used + gap + seam + caption,
                        metrics,
                        area,
                    )
                {
                    next = figure.end;
                    waiting = Some((figure, pages.len()));
                    continue;
                }
                place_picture(
                    *drawn,
                    Piece {
                        block: index,
                        text: alt.clone(),
                        kind,
                        spans: Vec::new(),
                        formulae: Vec::new(),
                        presentation: kobo_ui::ParagraphPresentation::default(),
                        source_offset: None,
                        row: None,
                        plate_mm: None,
                        right_leaf: None,
                    },
                    &mut Placing {
                        seam,
                        caption,
                        pages: &mut pages,
                        page: &mut page,
                        used: &mut used,
                        gap,
                        shrinks: !name.starts_with(kobo_doc::FORMULA_PICTURE_PREFIX),
                    },
                    metrics,
                    area,
                );
                continue;
            }
            if alt.is_empty() {
                continue;
            }
            described = alt.clone();
            described.as_str()
        } else {
            let Some(text) = block.text() else { continue };
            text
        };
        // Wrapped against the pictures rather than the words they stand for
        // when both are known, because a page counted one way and drawn the
        // other is a page with a line too many on it.
        // And in the cut each run is drawn in: a passage in italic sets
        // narrower than the same words upright.
        let lines = match rich
            .filter(|_| {
                heading && document.is_epub
                    || rich_layout.is_some()
                    || matches!(kind, Kind::Item | Kind::Subhead)
            })
            .map(|rich| (block_formulae(rich, pictures), block_emphasis(rich, faces)))
        {
            Some((_, emphasis)) if heading => {
                kobo_ui::wrap_rich_text(text, &emphasis, width, wrap_size, wrap_face, &[], height)
            }
            Some((formulae, emphasis))
                if formulae.is_empty()
                    && kind == Kind::Body
                    && rich_layout.is_some_and(|r| r.style.initial_lines > 1) =>
            {
                kobo_ui::wrap_with_initial(
                    text,
                    &emphasis,
                    paragraph_presentation(&rich_layout.unwrap().style),
                    width,
                    area.face,
                    height,
                    first_indent,
                )
            }
            Some((formulae, emphasis))
                if first_indent > 0 || !formulae.is_empty() || !emphasis.is_empty() =>
            {
                kobo_ui::wrap_indented_text(
                    text,
                    &emphasis,
                    width,
                    first_indent,
                    size,
                    area.face,
                    &formulae,
                    height,
                )
            }
            _ => wrap_text_in(text, width, wrap_size, wrap_face),
        };
        if lines.is_empty() {
            continue;
        }

        // A heading goes over to the next page rather than sit alone at the
        // foot of this one. Measured rather than guessed: the heading's own
        // lines plus the opening lines of whatever follows it have to fit, or
        // the page ends here and the section starts whole overleaf.
        let keep = rich.is_some_and(|r| r.style.keep_next)
            || document
                .rich
                .get(&(index_of(index) + 1))
                .is_some_and(|r| r.style.keep_previous);
        if (kind.is_heading() || keep) && !page.is_empty() {
            let wanted = i32::try_from(lines.len())
                .unwrap_or(i32::MAX)
                .saturating_mul(height)
                .saturating_add(gap)
                .saturating_add(seam_height(document, &page, index, kind, metrics, gap))
                .saturating_add(following_height(
                    document,
                    index_of(index),
                    pictures,
                    metrics,
                    area,
                    gap,
                ));
            if used.saturating_add(wanted) > area.height
                && (kind.is_heading() || wanted <= area.height)
            {
                pages.push(std::mem::take(&mut page));
                used = 0;
            }
        }

        if page.is_empty() && opens_a_chapter(document, index, kind) {
            used += CHAPTER_DROP * (metrics.space(kobo_ui::Space::Large) + gap);
        }
        let offsets = line_offsets(text, &lines);
        let (mut placed, mut source_at) = resumed
            .as_ref()
            .map_or((0, 0), |part| (part.placed, part.source_at));
        if let Some(line) = saved_line(offsets.as_deref(), within) {
            placed = line;
            source_at = within;
            batch.offsets.insert(index, within);
        }
        while placed < lines.len() {
            let seam = if follows_another(page.last(), index, placed) {
                seam_height(document, &page, index, kind, metrics, gap)
            } else {
                0
            };
            let room = area.height - used - seam - if page.is_empty() { 0 } else { gap };
            // What the margin above shrinks to against the paragraph before
            // it, counted before deciding how much fits rather than after.
            let shared = if placed == 0 {
                rich_layout.zip(page.last()).map_or(0, |(rich, previous)| {
                    if previous.kind == Kind::Body {
                        natural_height.saturating_mul(i32::from(
                            rich.style
                                .margin_before_em
                                .min(previous.presentation.margin_after_em),
                        )) / 100
                    } else {
                        0
                    }
                })
            } else {
                0
            };
            // Only the paragraph's first piece is drawn with the margin above
            // it, and only its last with the margin below. A piece that goes
            // on overleaf was charged the margin below as well, so a page
            // ended a line early whenever a paragraph crossed its foot.
            let (above, below) = rich_layout.map_or((0, 0), |rich| {
                let margin = |em: u16| natural_height.saturating_mul(i32::from(em)) / 100;
                let above = if placed == 0 {
                    margin(rich.style.margin_before_em).saturating_sub(shared)
                } else {
                    0
                };
                (above, margin(rich.style.margin_after_em))
            });
            let left = lines.len() - placed;
            let whole = i32::try_from(left)
                .unwrap_or(i32::MAX)
                .saturating_mul(height)
                .saturating_add(above)
                .saturating_add(below);
            let fits = if room >= whole {
                left
            } else if room < height.saturating_add(above) {
                0
            } else {
                // Short of the whole paragraph, so the piece taken here ends
                // without the margin below.
                usize::try_from((room - above) / height)
                    .unwrap_or(usize::MAX)
                    .min(left.saturating_sub(1))
            };
            let take = paragraph_take(rich, fits, left, page.is_empty());
            if take == 0 {
                if page.is_empty() {
                    // One paragraph taller than the whole page. Cutting it
                    // anywhere beats looping forever, and the reader would far
                    // rather see the words than an empty panel.
                    let forced = usize::try_from(
                        area.height.saturating_sub(extra_height).max(height) / height,
                    )
                    .unwrap_or(1)
                    .max(1);
                    let end = (placed + forced).min(lines.len());
                    let text = rejoined(text, &lines, offsets.as_deref(), placed, end);
                    let (spans, formulae, presentation) =
                        piece_presentation(faces, rich, text.as_str(), &mut source_at);
                    let presentation =
                        fragment_presentation(presentation, placed == 0, end == lines.len());
                    let presentation = drawn_line_spacing(presentation, line_percent);
                    let presentation = hung_presentation(presentation, hung, placed == 0);
                    page.push(Piece {
                        block: index,
                        text,
                        kind,
                        spans,
                        formulae,
                        presentation,
                        source_offset: None,
                        row: None,
                        plate_mm: None,
                        right_leaf: None,
                    });
                    placed = end;
                }
                pages.push(std::mem::take(&mut page));
                used = 0;
                if pages.len() >= MAX_PAGES {
                    batch.pages = pages;
                    return true;
                }
                if placed < lines.len() {
                    if let Some((figure, _)) = waiting.take() {
                        due.extend(figure.blocks());
                        broken_off = Some(BrokenOff {
                            block: index_of(index),
                            placed,
                            source_at,
                        });
                        continue 'blocks;
                    }
                }
                continue;
            }
            if !page.is_empty() {
                used += gap + seam;
            }
            let text = rejoined(text, &lines, offsets.as_deref(), placed, placed + take);
            let (spans, formulae, presentation) =
                piece_presentation(faces, rich, text.as_str(), &mut source_at);
            let presentation =
                fragment_presentation(presentation, placed == 0, placed + take == lines.len());
            let presentation = drawn_line_spacing(presentation, line_percent);
            let presentation = collapsed_after(page.last(), presentation);
            let presentation = hung_presentation(presentation, hung, placed == 0);
            // Only prose is drawn with the book's margins. A heading, a quote,
            // an item or a caption is set by the toolkit with its own spacing,
            // so charging it the margins its stylesheet asked for counted room
            // the page never spent. Standard Ebooks gives every chapter heading
            // three ems above and three below, and each page a chapter opened
            // on ended six heading lines early.
            let margins = if rich_layout.is_some() {
                presentation_height(presentation, natural_height)
            } else {
                0
            };
            used += i32::try_from(take)
                .unwrap_or(i32::MAX)
                .saturating_mul(height)
                .saturating_add(margins);
            page.push(Piece {
                block: index,
                text,
                kind,
                spans,
                formulae,
                presentation,
                source_offset: None,
                row: None,
                plate_mm: None,
                right_leaf: None,
            });
            placed += take;
        }
        if rich.is_some_and(|rich| rich.style.page_break_after) {
            force_page_break(&mut pages, &mut page, &mut used);
        }
    }
    if !page.is_empty() {
        pages.push(page);
    }
    batch.pages = pages;
    capped
}

// Only a line boundary in the current wrapping is safe to resume from.
// A saved search hit, for instance, may be in the middle of a word.
fn saved_line(offsets: Option<&[(usize, usize)]>, within: usize) -> Option<usize> {
    if within == 0 {
        return None;
    }
    offsets?.iter().position(|&(from, _)| from == within)
}

/// Where each wrapped line sits in the paragraph it was wrapped from.
///
/// The wrapper hands back slices of the paragraph, in order, so each is found
/// by looking forward from the end of the one before. `None` if one cannot be
/// found, which would mean the lines did not come from this text.
fn line_offsets(text: &str, lines: &[String]) -> Option<Vec<(usize, usize)>> {
    let mut at = 0;
    lines
        .iter()
        .map(|line| {
            let start = at + find_next(text.get(at..)?, line)?;
            at = start + line.len();
            Some((start, at))
        })
        .collect()
}

/// Lines `from..to` of a paragraph as they were written.
///
/// They used to be joined with a space. A line the wrapper broke after a
/// hyphen has no space after it in the book, so "daisy-chain" broken across
/// two lines came back as "daisy- chain", and once the text no longer matched
/// the paragraph its italics could not be found in it either.
fn rejoined(
    text: &str,
    lines: &[String],
    offsets: Option<&[(usize, usize)]>,
    from: usize,
    to: usize,
) -> String {
    match offsets {
        Some(offsets) if from < to && to <= offsets.len() => {
            text[offsets[from].0..offsets[to - 1].1].to_owned()
        }
        _ => lines[from..to].join(" "),
    }
}

/// Where an item of a list stands: how far in its words are, and how far
/// back out its mark is hung.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
struct Hung {
    /// How far every line's words stand in from the margin, in hundredths
    /// of an em.
    start_em: u16,
    /// How far left of that the first line starts, which is the width of
    /// the mark, so the mark sits in the indent and the words line up
    /// under each other.
    hang_em: u16,
}

impl Hung {
    /// The room left for the item's words. The layout's own arithmetic,
    /// repeated: it turns hundredths of an em into pixels by the width of an
    /// M in the face and rounds down, and an item measured a pixel wider than
    /// it is drawn would put a word on a line the page was never charged for.
    fn width_in(self, column: i32, face: Face) -> i32 {
        let em = kobo_ui::measure_text_in("M", FontSize::Body, face).0.max(1);
        let indent = em.saturating_mul(i32::from(self.start_em.min(2000))) / 100;
        column.saturating_sub(indent).max(1)
    }
}

/// How an item of a list is set in, or nothing for a block that is not one.
///
/// A highlighted item is drawn as every highlighted block is, beside the
/// highlight's rule, so it is not hung either.
fn item_indents(block: &Block, kind: Kind, face: Face) -> Option<Hung> {
    let Block::Item { depth, text, .. } = block else {
        return None;
    };
    if kind != Kind::Item {
        return None;
    }
    let level = u16::from((*depth).clamp(1, kobo_doc::MAX_LIST_DEPTH));
    let em = kobo_ui::measure_text_in("M", FontSize::Body, face).0.max(1);
    let mark = text
        .get(..kobo_doc::item_mark_len(text))
        .unwrap_or_default();
    let hang = if mark.is_empty() {
        0
    } else {
        kobo_ui::measure_text_in(mark, FontSize::Body, face)
            .0
            .max(0)
    };
    // Rounded up, so the words of the first line never start left of where
    // the lines under them do.
    let hang_em = u16::try_from((hang.saturating_mul(100) + em - 1) / em).unwrap_or(0);
    Some(Hung {
        start_em: LIST_INDENT_EM
            .saturating_add(LIST_STEP_EM.saturating_mul(level - 1))
            .saturating_add(hang_em),
        hang_em,
    })
}

/// A piece of an item set where the item stands.
///
/// Only the first piece hangs its mark. The rest of an item that went over
/// the page has no mark to hang, and starts where its other lines do. An
/// item takes nothing else of a paragraph's setting: the margins a
/// stylesheet gives a list item were never charged to the page, so drawing
/// them would push the last line of the page off it.
fn hung_presentation(
    presentation: kobo_ui::ParagraphPresentation,
    hung: Option<Hung>,
    first: bool,
) -> kobo_ui::ParagraphPresentation {
    let Some(hung) = hung else {
        return presentation;
    };
    kobo_ui::ParagraphPresentation {
        line_height_percent: presentation.line_height_percent,
        start_indent_em: hung.start_em,
        first_line_indent_em: if first {
            -i16::try_from(hung.hang_em).unwrap_or(0)
        } else {
            0
        },
        ..kobo_ui::ParagraphPresentation::PLAIN
    }
}

fn kind_of(block: &Block, rich: Option<&kobo_doc::RichBlock>, marked: bool) -> Kind {
    if marked && block.text().is_some() {
        return Kind::Marked;
    }
    // Only rich text can carry baseline-aligned formulae. A paper title
    // with indices uses the bold prose heading, and mathematical captions
    // keep their equations at the same size as the surrounding prose.
    let mathematical = rich.is_some_and(|r| r.spans.iter().any(|s| s.formula.is_some()));
    match block {
        Block::Heading { .. } if mathematical => Kind::Subhead,
        Block::Caption(_) | Block::Paragraph(_) if mathematical => Kind::Body,
        Block::Heading { level, .. } if *level >= SUBHEAD_LEVEL => Kind::Subhead,
        Block::Heading { level, .. } => Kind::Heading(*level),
        Block::Paragraph(_) if rich.is_some_and(|rich| rich.style.small_print) => Kind::Small,
        Block::Paragraph(_) => Kind::Body,
        Block::Quote(_) => Kind::Quote,
        Block::Preformatted(_) if rich.is_some_and(|rich| rich.style.fixed_pitch) => Kind::Listing,
        Block::Preformatted(_) => Kind::Preformatted,
        Block::Item { .. } => Kind::Item,
        Block::Caption(_) => Kind::Caption,
        Block::Picture { .. } => Kind::Picture,
        Block::Row { header, .. } => Kind::Row { header: *header },
        Block::Rule => Kind::Rule,
        Block::Break => Kind::Break,
    }
}

type PiecePresentation = (
    Vec<kobo_ui::RichTextSpan>,
    Vec<(usize, usize, String)>,
    kobo_ui::ParagraphPresentation,
);

fn piece_presentation(
    faces: &BookFaces,
    rich: Option<&kobo_doc::RichBlock>,
    piece: &str,
    source_at: &mut usize,
) -> PiecePresentation {
    let Some(rich) = rich else {
        return (
            Vec::new(),
            Vec::new(),
            kobo_ui::ParagraphPresentation::default(),
        );
    };
    let whole: String = rich.spans.iter().map(|span| span.text.as_str()).collect();
    let Some(relative) = whole.get(*source_at..).and_then(|rest| rest.find(piece)) else {
        // Retire the block rather than leave the cursor behind: a later piece
        // that matched earlier text would be given another piece's emphasis.
        *source_at = whole.len();
        return (Vec::new(), Vec::new(), paragraph_presentation(&rich.style));
    };
    let from = *source_at + relative;
    let to = from + piece.len();
    *source_at = to;
    let mut spans = Vec::new();
    let mut formulae = Vec::new();
    let mut cursor = 0usize;
    for span in &rich.spans {
        let span_from = cursor;
        let span_to = cursor + span.text.len();
        cursor = span_to;
        let start = span_from.max(from);
        let end = span_to.min(to);
        if start >= end {
            continue;
        }
        // Only a formula that survived the split whole. Half a picture drawn
        // over half a formula is worse than the written form of it, which is
        // what the words left in the text already are. Without the spaces
        // either side, which belong to the sentence: a picture drawn over
        // those would close the gap between the formula and its neighbour.
        if let Some(name) = &span.formula {
            // A page boundary trims the leading space carried by the
            // first span. Test the mathematical content against the page,
            // otherwise it reverts to wider linear text after pagination.
            let ink_start = span_from + span.text.len() - span.text.trim_start().len();
            let ink_end = span_to - (span.text.len() - span.text.trim_end().len());
            if ink_start < ink_end && ink_start >= from && ink_end <= to {
                formulae.push((ink_start - from, ink_end - from, name.clone()));
            }
        }
        faces.append(
            &mut spans,
            &rich.style,
            span.style,
            piece,
            start - from,
            end - from,
        );
    }
    (spans, formulae, paragraph_presentation(&rich.style))
}

/// The runs of a block set in emphasis, as offsets into the block's own text
/// the way [`block_formulae`] gives its formulae.
fn block_emphasis(rich: &kobo_doc::RichBlock, faces: &BookFaces) -> Vec<kobo_ui::RichTextSpan> {
    let mut runs = Vec::new();
    let mut start = 0;
    for span in &rich.spans {
        if span.style.emphasis
            || span.style.superscript
            || span.style.subscript
            || span.style.small_caps
            || span.style.code
            || span.style.task.is_some()
            || span.style.family.is_some()
            || rich.style.font_family.is_some()
        {
            let first = runs.len();
            faces.append(
                &mut runs,
                &rich.style,
                span.style,
                &span.text,
                0,
                span.text.len(),
            );
            for run in &mut runs[first..] {
                run.start += start;
                run.end += start;
            }
        }
        start += span.text.len();
    }
    runs
}

#[derive(Clone, Debug, Default)]
struct BookFaces(BTreeMap<kobo_doc::FamilyKey, [Option<kobo_ui::FontHandle>; 4]>);

impl BookFaces {
    fn append(
        &self,
        out: &mut Vec<kobo_ui::RichTextSpan>,
        block: &kobo_doc::BlockStyle,
        style: kobo_doc::InlineStyle,
        text: &str,
        from: usize,
        to: usize,
    ) {
        let mut run = kobo_ui::TextPresentation {
            code: style.code,
            strikethrough: style.strikethrough,
            task: style.task,
            strong: style.strong,
            emphasis: style.emphasis,
            underline: style.underline,
            superscript: style.superscript,
            subscript: style.subscript,
            ..Default::default()
        };
        if let Some(slots) = style.family.and_then(|key| self.0.get(&key)).or_else(|| {
            block
                .font_family
                .as_deref()
                .and_then(|family| self.0.get(&kobo_doc::FamilyKey::of(family)))
        }) {
            let cut = usize::from(style.strong) * 2 + usize::from(style.emphasis);
            if let Some(face) = slots[cut] {
                run.book_font = Some(face);
                run.strong = false;
                run.emphasis = false;
            } else {
                run.book_font = slots[0];
            }
        }
        // Normalized spans carry the gap before the first word. Keep that
        // gap in prose so it gets neither a code cell nor a strike through it.
        let from = if (style.code || style.strikethrough) && text[from..to].starts_with(' ') {
            from + 1
        } else {
            from
        };
        let mut start = from;
        if style.small_caps {
            for (offset, ch) in text[from..to].char_indices() {
                let lower = ch.is_lowercase();
                let end = from + offset;
                if end > start && run.small_caps != lower {
                    out.push(kobo_ui::RichTextSpan {
                        start,
                        end,
                        presentation: run,
                    });
                    start = end;
                }
                run.small_caps = lower;
            }
        }
        if start < to {
            out.push(kobo_ui::RichTextSpan {
                start,
                end: to,
                presentation: run,
            });
        }
    }
}

/// Every formula in a block, as the pictures they are drawn as.
///
/// The offsets are into the block's own text -- the spans joined end to end,
/// which is what pagination wraps -- so that the line breaks it chooses are
/// the ones the page will actually be drawn with.
fn block_formulae(
    rich: &kobo_doc::RichBlock,
    pictures: &BTreeMap<String, kobo_ui::TilePicture>,
) -> Vec<kobo_ui::InlineFormula> {
    if pictures.is_empty() {
        return Vec::new();
    }
    let mut formulae = Vec::new();
    let mut cursor = 0usize;
    for span in &rich.spans {
        let from = cursor;
        cursor += span.text.len();
        let Some(name) = &span.formula else { continue };
        let Some(drawn) = pictures.get(name.as_str()) else {
            continue;
        };
        // Without the spaces either side, which belong to the sentence
        // rather than to the formula, exactly as the drawn piece does it.
        let head = span.text.len() - span.text.trim_start().len();
        let tail = span.text.len() - span.text.trim_end().len();
        if head + tail >= span.text.len() {
            continue;
        }
        formulae.push(kobo_ui::InlineFormula {
            start: from + head,
            end: cursor - tail,
            handle: drawn.handle,
            source: drawn.source,
        });
        if formulae.len() >= kobo_ui::MAX_INLINE_FORMULAE {
            break;
        }
    }
    formulae
}

/// How far apart a paragraph's lines are set, as a share of the face's own
/// line height, which is what the toolkit multiplies.
///
/// A stylesheet's `line-height` is a multiple of the font size: `1.7` is
/// 1.7 ems from one baseline to the next. It was taken as a multiple of the
/// face's line instead, which already carries the face's own leading, so a
/// news page asking for 1.7 was set nearly three ems apart and read as if
/// double spaced. Never closer than the face sets its lines by itself: a
/// book asking for less gets the reading face's own spacing, which is what
/// it gets with no stylesheet at all.
fn reading_line_percent(css_percent: u16, em: i32, natural: i32) -> u16 {
    let natural = natural.max(1);
    let wanted = em
        .max(1)
        .saturating_mul(i32::from(css_percent.clamp(80, 250)))
        .saturating_add(natural / 2)
        / natural;
    u16::try_from(wanted.clamp(100, 250)).unwrap_or(100)
}

/// A piece drawn with the line spacing it was measured with.
fn drawn_line_spacing(
    mut presentation: kobo_ui::ParagraphPresentation,
    line_percent: Option<u16>,
) -> kobo_ui::ParagraphPresentation {
    if let Some(percent) = line_percent {
        presentation.line_height_percent = percent;
    }
    presentation
}

fn paragraph_presentation(style: &kobo_doc::BlockStyle) -> kobo_ui::ParagraphPresentation {
    kobo_ui::ParagraphPresentation {
        right_to_left: style.right_to_left,
        alignment: match style.alignment {
            kobo_doc::TextAlignment::Start => kobo_ui::ParagraphAlignment::Start,
            kobo_doc::TextAlignment::Center => kobo_ui::ParagraphAlignment::Center,
            kobo_doc::TextAlignment::End => kobo_ui::ParagraphAlignment::End,
            kobo_doc::TextAlignment::Justify => kobo_ui::ParagraphAlignment::Justify,
        },
        initial_lines: style.initial_lines,
        line_height_percent: style.line_height_percent,
        margin_before_em: style.margin_before_em,
        margin_after_em: style.margin_after_em,
        first_line_indent_em: style.first_line_indent_em,
        ..kobo_ui::ParagraphPresentation::default()
    }
}

fn fragment_presentation(
    mut presentation: kobo_ui::ParagraphPresentation,
    first: bool,
    last: bool,
) -> kobo_ui::ParagraphPresentation {
    if !first {
        presentation.margin_before_em = 0;
        presentation.first_line_indent_em = 0;
        presentation.initial_lines = 0;
    }
    if !last {
        presentation.margin_after_em = 0;
        presentation.continues = true;
    }
    presentation
}

/// The margin above a paragraph once it has met the margin below the one
/// before it.
///
/// Two margins that meet collapse to the larger of them, as they do in every
/// browser and every reader that follows CSS. They were added instead, so a
/// book asking for a quarter of an em above and below each paragraph got half
/// an em between every pair, and an indented novel read as a list of
/// separate blocks.
fn collapsed_after(
    previous: Option<&Piece>,
    mut presentation: kobo_ui::ParagraphPresentation,
) -> kobo_ui::ParagraphPresentation {
    if let Some(previous) = previous.filter(|previous| previous.kind == Kind::Body) {
        let shared = presentation
            .margin_before_em
            .min(previous.presentation.margin_after_em);
        presentation.margin_before_em -= shared;
    }
    presentation
}

fn presentation_height(presentation: kobo_ui::ParagraphPresentation, natural_height: i32) -> i32 {
    natural_height.saturating_mul(i32::from(
        presentation
            .margin_before_em
            .saturating_add(presentation.margin_after_em),
    )) / 100
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The panel of a Clara BW, which is the device this is written for.
    fn panel() -> DisplayMetrics {
        DisplayMetrics::default()
    }

    pub(super) fn book(paragraphs: usize) -> Document {
        let mut blocks = vec![Block::Heading {
            level: 1,
            text: "Chapter I".into(),
        }];
        for index in 0..paragraphs {
            blocks.push(Block::Paragraph(format!(
                "Paragraph number {index}. It is a truth universally acknowledged, that a single \
                 man in possession of a good fortune, must be in want of a wife. However little \
                 known the feelings or views of such a man may be on his first entering a \
                 neighbourhood, this truth is so well fixed in the minds of the surrounding \
                 families, that he is considered as the rightful property of some one or other of \
                 their daughters."
            )));
        }
        Document {
            title: Some("Pride and Prejudice".into()),
            author: Some("Jane Austen".into()),
            blocks,
            truncated: false,
            ..Document::default()
        }
    }

    #[test]
    fn opening_work_is_bounded_and_turns_can_overtake_pagination() {
        let open =
            |n| Reader::open_incremental(book(n), Memory::default(), &panel(), BTreeMap::new());
        let mut small = open(100);
        let large = open(10_000);
        let measured = |r: &Reader| r.layout.as_ref().unwrap().batch.flow.as_ref().unwrap().next;
        assert_eq!(measured(&small), measured(&large));
        assert!(measured(&large) < 30);
        assert_eq!(small.pages, large.pages);
        assert_eq!(small.place_in_book(), None);
        let mut reference = reader(100);
        for _ in 0..10 {
            assert!(small.forward());
            assert!(reference.forward());
            assert_eq!(small.page(), reference.page());
        }
        while small.layout_pending() {
            small.advance_layout();
        }
        assert_eq!(small.pages, reference.pages);
        assert_eq!(small.page_number(), reference.page_number());
    }

    /// The page shown the moment a setting changes is the page it stays on:
    /// nothing moves under the reader when the rest of the book is counted.
    #[test]
    fn a_new_type_size_shows_its_final_page_before_the_book_is_laid_out_whole() {
        for at in [0, 37, 300, 999] {
            for change in [action::LARGER, action::SMALLER, action::FULL_PAGE] {
                let memory = Memory {
                    at,
                    ..Memory::default()
                };
                let mut r =
                    Reader::open_incremental(book(1000), memory.clone(), &panel(), BTreeMap::new());
                r.complete_layout();
                let mut whole = Reader::open(book(1000), memory, &panel());
                assert_eq!(r.act(change, &panel()), Outcome::Save);
                assert_eq!(whole.act(change, &panel()), Outcome::Save);
                assert_eq!(r.page(), whole.page(), "{change} at {at}");
                assert_eq!(r.page, whole.page, "{change} at {at}");
                assert_eq!(r.layout_pending(), at < 900, "{change} at {at}");
                while r.layout_pending() {
                    r.advance_layout();
                    assert_eq!(r.page(), whole.page(), "{change} at {at} moved");
                }
                assert_eq!(r.pages, whole.pages);
                assert_eq!(r.page_number(), whole.page_number());
            }
        }
    }

    #[test]
    fn back_and_contents_do_not_complete_a_long_resume_in_the_input_handler() {
        let memory = Memory {
            at: 600,
            ..Memory::default()
        };
        let mut r = Reader::open_incremental(book(1000), memory.clone(), &panel(), BTreeMap::new());
        assert!(r.backward());
        assert!(r.layout_pending());
        let mut reference = Reader::open(book(1000), memory, &panel());
        assert!(reference.backward());
        while r.layout_pending() {
            r.advance_layout();
        }
        assert_eq!(r.page(), reference.page());
        let mut r = Reader::open_incremental(
            book(1000),
            Memory {
                at: 600,
                ..Memory::default()
            },
            &panel(),
            BTreeMap::new(),
        );
        r.act(action::CONTENTS, &panel());
        assert!(r.layout_pending());
        r.go_to(700, &panel());
        assert!(r.layout_pending());
        assert_eq!(r.top(), 700);
    }

    /// A long book opened near its end, with the layout from its start still
    /// to do, and a bookmark and a link on the page it opens at.
    fn resumed_long_book() -> Reader {
        let mut document = book(1000);
        document.links.push(kobo_doc::Link {
            block: 600,
            at: None,
            text: "Paragraph number 599".into(),
            target: "far-on".into(),
        });
        document.anchors.insert("far-on".into(), 900);
        let mut memory = Memory {
            at: 600,
            ..Memory::default()
        };
        memory.bookmarks.insert(600);
        let reader = Reader::open_incremental(document, memory, &panel(), BTreeMap::new());
        assert!(reader.layout_pending());
        reader
    }

    #[test]
    fn a_link_keeps_the_return_location_without_guessing_its_page() {
        let mut r = resumed_long_book();
        r.act(action::LINKS, &panel());
        r.act(&format!("{}900", action::LINK), &panel());
        assert_eq!(r.top(), 900);
        assert!(r.layout_pending());
        assert_eq!(r.way_back(), None);
        assert_eq!(r.navigation.last().unwrap().0, 600);
        r.complete_layout();
        let page = r.way_back().unwrap();
        assert!(page > 1);
        assert!(r.return_from_link(&panel()));
        assert_eq!(r.page_number(), page);
    }

    #[test]
    fn find_saved_and_links_open_at_once_while_a_long_book_is_still_being_laid_out() {
        for (name, chrome) in [
            (action::FIND, Chrome::Find),
            (action::HIGHLIGHTS, Chrome::Highlights),
            (action::LINKS, Chrome::Links),
        ] {
            let mut r = resumed_long_book();
            assert_eq!(r.act(name, &panel()), Outcome::Repaint);
            assert_eq!(r.chrome(), chrome, "{name} did not open");
            assert!(
                r.layout_pending(),
                "{name} laid out the rest of the book before it answered"
            );
            assert_eq!(r.top(), 600, "{name} moved the page under it");
        }
    }

    #[test]
    fn a_paper_opened_as_far_as_its_place_shows_the_page_it_will_still_be_on_once_counted() {
        let memory = Memory {
            at: 600,
            ..Memory::default()
        };
        let whole = Reader::open(book(1000), memory.clone(), &panel());
        let mut r = Reader::open_to_place(book(1000), memory, &panel(), BTreeMap::new());
        assert!(r.layout_pending(), "the whole paper was laid out");
        assert_eq!(r.page(), whole.page());
        assert_eq!(r.page_number(), whole.page_number());

        // The page before is known too, so a turn back does not wait.
        assert_eq!(r.act(action::BACK, &panel()), Outcome::Save);
        assert_eq!(r.page_number(), whole.page_number() - 1);
        assert_eq!(r.act(action::FORWARD, &panel()), Outcome::Save);

        while r.layout_pending() {
            r.advance_layout();
            assert_eq!(r.page(), whole.page(), "the page moved while counting");
        }
        assert_eq!(r.pages, whole.pages);
    }

    #[test]
    fn pictures_that_arrive_late_move_no_page_that_is_already_being_read() {
        let mut document = book(1000);
        for at in [300, 900] {
            document.blocks[at] = Block::Picture {
                name: format!("formula:{at}"),
                alt: "x".into(),
                illustration: false,
            };
        }
        let memory = Memory {
            at: 600,
            ..Memory::default()
        };
        let mut r =
            Reader::open_to_place(document.clone(), memory.clone(), &panel(), BTreeMap::new());
        let pictures: BTreeMap<_, _> = [300_u32, 900]
            .into_iter()
            .map(|at| {
                let picture = kobo_ui::TilePicture::new(kobo_ui::PictureHandle(at), 400, 300);
                (format!("formula:{at}"), picture)
            })
            .collect();
        let whole = Reader::open_with_pictures(document, memory, &panel(), pictures.clone());

        r.set_pictures_to_place(pictures.clone(), &panel());
        assert!(r.layout_pending());
        assert_eq!(r.page(), whole.page());
        assert_eq!(r.page_number(), whole.page_number());
        while r.layout_pending() {
            r.advance_layout();
        }
        assert_eq!(r.pages, whole.pages);

        // A page number is being typed against the count on the screen, so
        // the count is not taken away in the middle of it.
        r.act(action::CONTROLS, &panel());
        r.act(action::GO_TO, &panel());
        assert_eq!(r.chrome(), Chrome::GoTo);
        r.set_pictures_to_place(pictures, &panel());
        assert_eq!(r.chrome(), Chrome::GoTo);
        assert_eq!(r.page_count(), whole.page_count());
        assert!(!r.layout_pending());
    }

    #[test]
    fn saved_and_links_name_no_page_until_the_pages_are_counted_and_then_the_right_one() {
        let mut r = resumed_long_book();
        let bookmark = |r: &Reader| {
            r.marks_list()
                .entries
                .into_iter()
                .find(|entry| entry.action.starts_with(action::PLACE))
                .expect("the bookmark is listed")
                .trailing
        };
        let link = |r: &Reader| {
            r.links_list()
                .entries
                .into_iter()
                .find(|entry| entry.action.starts_with(action::LINK))
                .expect("the link is listed")
                .trailing
        };
        // Counted from the stretch laid out so far, both would have said a
        // page in the single digits of a book hundreds of pages long.
        assert_eq!(bookmark(&r), "");
        assert_eq!(link(&r), "");
        while r.layout_pending() {
            r.advance_layout();
        }
        let reference = Reader::open(r.document().clone(), r.memory().clone(), &panel());
        assert_eq!(r.pages, reference.pages);
        assert_eq!(
            bookmark(&r),
            format!("Page {}", reference.bookmark_page(600).unwrap() + 1)
        );
        assert_eq!(
            link(&r),
            format!("Page {}", reference.page_holding(900) + 1)
        );
    }

    #[test]
    fn a_search_lists_its_chapters_at_once_and_its_pages_once_the_book_is_counted() {
        let mut document = book(1000);
        document.contents = vec![kobo_doc::Contents {
            title: "Chapter I".into(),
            block: 0,
            depth: 0,
        }];
        let memory = Memory {
            at: 600,
            ..Memory::default()
        };
        let mut r = Reader::open_incremental(document, memory, &panel(), BTreeMap::new());
        r.act(action::FIND, &panel());
        r.begin_search("Paragraph number 950.", &panel());
        while r.is_searching() {
            r.search_on(std::time::Duration::ZERO, &panel());
        }
        assert!(r.layout_pending());
        let summary = |r: &Reader| r.found_list().entries[0].summary.clone();
        assert_eq!(summary(&r), "Chapter I");
        while r.layout_pending() {
            r.advance_layout();
        }
        assert_eq!(
            summary(&r),
            format!("Page {} \u{b7} Chapter I", r.page_holding(951) + 1)
        );
    }

    #[test]
    fn go_to_waits_for_the_page_count_without_counting_the_book_in_the_input_handler() {
        let mut r = resumed_long_book();
        r.act(action::CONTROLS, &panel());
        // A tap from a screen drawn before the counting began.
        assert_eq!(r.act(action::GO_TO, &panel()), Outcome::Repaint);
        assert!(r.layout_pending());
        assert_eq!(r.chrome(), Chrome::Controls);
        // Each key of the screen is answered the same way, and none of them
        // is taken for a tap on a mark that goes to a block.
        let digit = format!("{}7", action::GO_TO_DIGIT);
        for name in [action::GO_TO_GO, action::GO_TO_MORE, digit.as_str()] {
            assert_eq!(r.act(name, &panel()), Outcome::Repaint, "{name}");
            assert_eq!(r.top(), 600, "{name} went somewhere");
        }
        assert!(r.layout_pending());
        while r.layout_pending() {
            r.advance_layout();
        }
        r.act(action::GO_TO, &panel());
        assert_eq!(r.chrome(), Chrome::GoTo, "once counted, Go to opens");
    }

    #[test]
    fn a_late_formula_replaces_the_first_layout_without_repeating_the_page() {
        let doc = kobo_doc::markdown::parse("# Soundings\n\nThe formula is $d = vt / 2$.");
        let mut reader =
            Reader::open_incremental(doc, Memory::default(), &panel(), BTreeMap::new());
        let name = reader.pictures_wanted()[0].to_owned();
        let tile = kobo_ui::TilePicture::new(kobo_ui::PictureHandle(1), 140, 44);
        for _ in 0..2 {
            reader.set_pictures_incremental(BTreeMap::from([(name.clone(), tile)]), &panel());
            while reader.layout_pending() {
                reader.advance_layout();
            }
            assert_eq!(reader.page_count(), 1);
            assert!(!reader.forward());
        }
    }

    #[test]
    fn the_go_to_screen_gives_way_when_late_pictures_mean_the_book_is_counted_again() {
        let mut r = Reader::open(book(200), Memory::default(), &panel());
        r.act(action::GO_TO, &panel());
        assert_eq!(r.chrome(), Chrome::GoTo);
        r.set_pictures_incremental(BTreeMap::new(), &panel());
        assert!(r.layout_pending());
        assert_eq!(r.chrome(), Chrome::Controls);
    }

    #[test]
    fn a_turn_back_from_a_resumed_page_lands_once_the_layout_passes_that_page() {
        let memory = Memory {
            at: 600,
            ..Memory::default()
        };
        let mut r = Reader::open_incremental(book(1000), memory.clone(), &panel(), BTreeMap::new());
        let mut reference = Reader::open(book(1000), memory, &panel());
        assert!(reference.backward());
        assert!(r.backward());
        let mut passes = 0;
        while !r.advance_layout() {
            passes += 1;
            assert!(passes < 10_000, "the turn never landed");
        }
        assert!(
            r.layout_pending(),
            "the turn waited for the end of the book rather than for its own page"
        );
        assert_eq!(r.page(), reference.page());
        assert_eq!(r.page_number(), reference.page_number());
        // Back again is an ordinary turn now, among pages already counted.
        assert!(r.backward());
        assert!(reference.backward());
        assert_eq!(r.page(), reference.page());
        while r.layout_pending() {
            r.advance_layout();
        }
        assert_eq!(r.page(), reference.page());
        assert_eq!(r.pages, reference.pages);
    }

    #[test]
    fn back_pressed_again_while_a_turn_back_waits_asks_for_one_page_not_several() {
        let memory = Memory {
            at: 600,
            ..Memory::default()
        };
        let mut r = Reader::open_incremental(book(1000), memory.clone(), &panel(), BTreeMap::new());
        for _ in 0..4 {
            assert!(r.backward());
        }
        let mut reference = Reader::open(book(1000), memory, &panel());
        assert!(reference.backward());
        while r.layout_pending() {
            r.advance_layout();
        }
        assert_eq!(r.page_number(), reference.page_number());
    }

    #[test]
    fn a_shorter_edition_starts_at_the_last_surviving_passage() {
        let mut r = Reader::open_incremental(
            book(200),
            Memory {
                at: 600,
                ..Memory::default()
            },
            &panel(),
            BTreeMap::new(),
        );
        assert_eq!(r.top(), 200);
        r.complete_layout();
        assert!(r.page().iter().any(|p| p.block == 200));
    }

    #[test]
    fn opening_at_a_saved_line_preserves_the_passage_across_completion() {
        let mut reference = reader(200);
        reference.page = reference
            .pages
            .iter()
            .enumerate()
            .rev()
            .skip(6)
            .find(|(_, p)| p[0].source_offset.unwrap_or(0) > 0)
            .unwrap()
            .0;
        reference.remember_position();
        let mut resumed = Reader::open_incremental(
            book(200),
            reference.memory().clone(),
            &panel(),
            BTreeMap::new(),
        );
        assert!(resumed.layout_pending());
        assert_eq!(resumed.page(), reference.page());
        assert!(resumed.forward());
        assert!(reference.forward());
        assert_eq!(resumed.page(), reference.page());
        resumed.complete_layout();
        assert_eq!(resumed.page_number(), reference.page_number());
        assert_eq!(resumed.pages, reference.pages);
    }

    fn reader(paragraphs: usize) -> Reader {
        Reader::open(book(paragraphs), Memory::default(), &panel())
    }

    /// Everything behind the reading bar (type size, front light, bookmarks,
    /// marked passages) was written, tested and shipped while being
    /// A book whose second chapter is named in its contents.
    ///
    /// Short enough that both chapters would sit on one page if nothing put
    /// them apart, which is the whole point of the test.
    fn two_chapters() -> Document {
        Document {
            title: Some("A Book".into()),
            blocks: {
                let mut blocks = vec![Block::Heading {
                    level: 1,
                    text: "Chapter One".into(),
                }];
                // Enough to fill its page, so the test is about the contents
                // rather than about a short page.
                blocks.extend((0..14).map(|n| {
                    Block::Paragraph(format!("Paragraph {n} of the first chapter, at length."))
                }));
                blocks.push(Block::Heading {
                    level: 1,
                    text: "Chapter Two".into(),
                });
                blocks.push(Block::Paragraph("So begins the second.".into()));
                blocks
            },
            contents: vec![
                kobo_doc::Contents {
                    title: "Chapter One".into(),
                    block: 0,
                    depth: 0,
                },
                kobo_doc::Contents {
                    title: "Chapter Two".into(),
                    block: 15,
                    depth: 0,
                },
            ],
            ..Document::default()
        }
    }

    fn illustrated() -> Document {
        Document {
            blocks: vec![
                Block::Paragraph("Before the plate.".into()),
                Block::Picture {
                    name: "plate.png".into(),
                    alt: "A cathedral tower at dawn".into(),
                    illustration: true,
                },
                Block::Paragraph("After the plate.".into()),
            ],
            ..Document::default()
        }
    }

    #[test]
    fn fixed_pages_stay_still_at_both_edges_and_fit_download_warnings() {
        let name = format!("{}0", kobo_doc::epub::FIXED_PREFIX);
        let document = Document {
            is_epub: true,
            right_to_left: Some(true),
            blocks: vec![Block::Picture {
                name: name.clone(),
                alt: String::new(),
                illustration: true,
            }],
            ..Document::default()
        };
        let metrics = kobo_ui::CLARA_BW_METRICS;
        let picture = kobo_ui::TilePicture::new(kobo_ui::PictureHandle(1), 600, 837);
        let mut reader = Reader::open_with_pictures(
            document,
            Memory::default(),
            &metrics,
            BTreeMap::from([(name, picture)]),
        );
        for turn in [action::BACK, action::FORWARD] {
            let before = reader.screen("Fixed");
            assert_eq!(reader.act(turn, &metrics), Outcome::Repaint);
            assert_eq!(reader.screen("Fixed"), before);
        }
        reader.cut = true;
        for pending in [false, true] {
            reader.expect_more(pending);
            for chrome in [super::Chrome::Hidden, super::Chrome::Controls] {
                reader.chrome = chrome;
                let screen = reader.screen("Fixed");
                assert_eq!(banners(&screen).len(), 1);
                // A full-page book hides the system status strip.
                assert!(super::fits_with(
                    &screen,
                    &metrics,
                    &kobo_ui::Chrome::with_back(true)
                ));
            }
            reader.chrome = super::Chrome::Hidden;
            assert_eq!(reader.page_count(), 1);
        }
    }

    #[test]
    fn a_standalone_cover_fits_nine_tenths_of_the_panel_without_cropping() {
        for (width, height) in [(1072, 1448), (1264, 1680), (1680, 1264), (1440, 1920)] {
            let metrics = DisplayMetrics {
                width,
                height,
                ..panel()
            };
            for (w, h) in [(310, 465), (1200, 1800), (1800, 1200), (900, 900)] {
                let document = Document {
                    blocks: vec![
                        Block::Picture {
                            name: "cover".into(),
                            alt: "Cover".into(),
                            illustration: true,
                        },
                        Block::Break,
                        Block::Paragraph("Chapter one".into()),
                    ],
                    ..Document::default()
                };
                let picture = kobo_ui::TilePicture::new(kobo_ui::PictureHandle(1), w, h);
                let mut reader = Reader::open_incremental(
                    document,
                    Memory::default(),
                    &metrics,
                    BTreeMap::from([("cover".to_owned(), picture)]),
                );
                let screen = reader.screen("Cover");
                assert!(screen.validate(&metrics).is_empty());
                let layout = screen.layout_for(&metrics);
                let rect = layout
                    .nodes
                    .iter()
                    .find(|node| matches!(node.kind, kobo_ui::LayoutKind::Picture(_)))
                    .unwrap()
                    .rect;
                assert!((2 * rect.x + rect.width - width).abs() <= 1, "{rect:?}");
                assert!((2 * rect.y + rect.height - height).abs() <= 2, "{rect:?}");
                assert!(
                    rect.width == width * 9 / 10 || rect.height == height * 9 / 10,
                    "{rect:?}"
                );
                assert!(
                    (i64::from(rect.width) * i64::from(h) - i64::from(rect.height) * i64::from(w))
                        .abs()
                        <= i64::from(w.max(h))
                );
                assert!(reader.forward());
                assert_eq!(reader.page()[0].text, "Chapter one");
            }
        }
    }

    #[test]
    fn a_picture_nobody_has_handed_over_reads_as_what_it_shows() {
        // The ordinary state for an application that has not asked for
        // pictures, and the state for one whose picture would not decode. A
        // gap the reader cannot account for is worse than a description.
        let reader = Reader::open(illustrated(), Memory::default(), &panel());
        let words: Vec<&str> = reader
            .page()
            .iter()
            .map(|piece| piece.text.as_str())
            .collect();
        assert!(
            words.iter().any(|text| text.contains("cathedral tower")),
            "{words:?}"
        );
    }

    #[test]
    fn a_picture_and_the_prose_around_it_share_a_page() {
        // An illustrated book is prose with plates set into it, not plates on
        // pages of their own: Peter Rabbit puts twenty-eight of them beside
        // the sentences they illustrate. Nothing here asserted that the two
        // ever land on the same page, so a picture that pushed every line off
        // its page would have passed every test in this file.
        let mut blocks = vec![Block::Paragraph(
            "Once upon a time there were four little rabbits.".into(),
        )];
        blocks.push(Block::Picture {
            name: "plate.png".into(),
            alt: "Four rabbits under a fir tree".into(),
            illustration: true,
        });
        blocks.push(Block::Paragraph(
            "They lived with their mother in a sand-bank.".into(),
        ));
        let document = Document {
            blocks,
            ..Document::default()
        };
        let mut reader = Reader::open(document, Memory::default(), &panel());
        let mut pictures = BTreeMap::new();
        // Short enough to leave room for the sentences on either side, which
        // is the case worth pinning: a full-height plate legitimately takes
        // the page to itself.
        pictures.insert(
            "plate.png".to_owned(),
            kobo_ui::TilePicture::new(kobo_ui::PictureHandle(1), 400, 300),
        );
        reader.set_pictures(pictures, &panel());
        // The screen rather than the page: a described picture and a drawn one
        // are the same `Kind::Picture` piece carrying the same alt text, and
        // only the screen distinguishes them -- one becomes a picture node and
        // the other a line of secondary prose. Asserting on the page passes
        // whether or not a picture was ever handed over.
        let screen = reader.screen("The Tale of Peter Rabbit");
        assert!(
            screen
                .nodes
                .iter()
                .any(|node| matches!(node, kobo_sdk::Node::Picture { .. })),
            "the plate was described rather than drawn"
        );
        let lines: Vec<String> = screen
            .layout_with(&panel(), &kobo_ui::Chrome::with_back(true))
            .nodes
            .iter()
            .flat_map(|node| node.text_lines.clone())
            .collect();
        assert!(
            lines
                .iter()
                .any(|line| line.contains("four little rabbits")),
            "the prose before the plate left the page: {lines:?}"
        );
        assert!(
            lines.iter().any(|line| line.contains("sand-bank")),
            "the prose after the plate left the page: {lines:?}"
        );
    }

    /// A reader over `blocks` with one plate, 600 by 500, handed over.
    fn with_a_plate(blocks: Vec<Block>) -> Reader {
        let mut reader = Reader::open(
            Document {
                blocks,
                ..Document::default()
            },
            Memory::default(),
            &panel(),
        );
        let mut pictures = BTreeMap::new();
        pictures.insert(
            "plate.png".to_owned(),
            kobo_ui::TilePicture::new(kobo_ui::PictureHandle(1), 600, 500),
        );
        reader.set_pictures(pictures, &panel());
        reader
    }

    /// The page each block starts on.
    fn page_of(reader: &Reader, block: usize) -> usize {
        reader
            .pages
            .iter()
            .position(|page| {
                page.iter()
                    .any(|piece| usize::try_from(piece.block) == Ok(block))
            })
            .unwrap_or_else(|| panic!("block {block} is on no page"))
    }

    #[test]
    fn a_picture_is_never_at_the_foot_of_one_page_with_its_caption_at_the_head_of_the_next() {
        let plate = || Block::Picture {
            name: "plate.png".into(),
            alt: "The lock".into(),
            illustration: true,
        };
        let line = "The keeper wrote the day down in the lock book as he did every day. ";
        // However much prose stands before the plate, and so wherever on a
        // page it would fall, the caption opens on the page the plate is on.
        for sentences in 1..40 {
            let reader = with_a_plate(vec![
                Block::Paragraph(line.repeat(sentences)),
                plate(),
                Block::Caption("The bottom gates of the lock, from the towpath.".into()),
                Block::Paragraph("And the book went on.".into()),
            ]);
            assert_eq!(
                page_of(&reader, 1),
                page_of(&reader, 2),
                "after {sentences} sentences the caption left its picture"
            );
        }
    }

    #[test]
    fn a_heading_is_never_left_on_the_page_before_the_picture_it_is_over() {
        let line = "The keeper wrote the day down in the lock book as he did every day. ";
        for sentences in 1..40 {
            let reader = with_a_plate(vec![
                Block::Paragraph(line.repeat(sentences)),
                Block::Heading {
                    level: 2,
                    text: "Illustrations".into(),
                },
                Block::Picture {
                    name: "plate.png".into(),
                    alt: "The lock".into(),
                    illustration: true,
                },
                Block::Caption("The bottom gates.".into()),
            ]);
            assert_eq!(
                page_of(&reader, 1),
                page_of(&reader, 2),
                "after {sentences} sentences the heading was left behind"
            );
        }
    }

    #[test]
    fn a_picture_that_was_handed_over_takes_the_room_it_needs() {
        // The description stops being drawn once there is a picture to draw
        // in its place, and the page has to be packed around the picture's
        // real height rather than a line of text's.
        // Padded until a page is nearly full, because a picture is capped at
        // ninety millimetres and an otherwise empty page has room for one, and
        // a page with two thirds of that left keeps it by setting it smaller.
        let mut blocks: Vec<Block> = (0..20)
            .map(|n| {
                Block::Paragraph(format!(
                    "Paragraph number {n} of the chapter before the plate."
                ))
            })
            .collect();
        blocks.push(Block::Picture {
            name: "plate.png".into(),
            alt: "A cathedral tower at dawn".into(),
            illustration: true,
        });
        let document = Document {
            blocks,
            ..Document::default()
        };
        let mut reader = Reader::open(document, Memory::default(), &panel());
        let plain = reader.page_count();
        let mut pictures = BTreeMap::new();
        pictures.insert(
            "plate.png".to_owned(),
            kobo_ui::TilePicture::new(kobo_ui::PictureHandle(1), 600, 4000),
        );
        // No repaginating here on purpose. Handing pictures over is itself the
        // thing that has to remeasure: when it did not, an illustrated book
        // kept the page count it had when every plate was one line of alt text,
        // and drew the plates off the bottom of the panel.
        reader.set_pictures(pictures, &panel());
        assert!(
            reader.page_count() > plain,
            "a picture took no more room than the line of text standing in for it"
        );
    }

    #[test]
    fn a_book_says_which_pictures_it_wants() {
        let reader = Reader::open(illustrated(), Memory::default(), &panel());
        assert_eq!(reader.pictures_wanted(), vec!["plate.png"]);
    }

    #[test]
    fn a_footnote_marker_on_the_page_is_somewhere_a_reader_can_go() {
        // The words stayed and the going there did not: every link in an
        // EPUB was flattened to plain text, so a footnote marker was a
        // superscript number that did nothing.
        let document = Document {
            blocks: vec![
                Block::Paragraph("A sentence with a note.".into()),
                Block::Paragraph("The note itself.".into()),
            ],
            anchors: [("note-1".to_owned(), 1usize)].into_iter().collect(),
            links: vec![kobo_doc::Link {
                block: 0,
                at: None,
                text: "1".into(),
                target: "note-1".into(),
            }],
            ..Document::default()
        };
        let mut reader = Reader::open(document, Memory::default(), &panel());
        assert_eq!(reader.act(action::LINKS, &panel()), Outcome::Repaint);
        let names = reader
            .screen("A Book")
            .layout_with(&panel(), &kobo_ui::Chrome::with_back(true))
            .nodes
            .iter()
            .flat_map(|node| node.text_lines.clone())
            .collect::<Vec<_>>();
        assert!(names.iter().any(|text| text == "1"), "{names:?}");
        assert_eq!(
            reader.act(&format!("{}1", action::GO), &panel()),
            Outcome::Save
        );
    }

    /// The words of a cross-reference answer a finger put on them.
    ///
    /// A book's own links were set into the paragraph exactly like the prose
    /// around them and did nothing at all: reaching one meant opening the
    /// controls and finding it in a list. A tap on the words themselves is
    /// what a link is for.
    #[test]
    fn a_tap_on_the_words_of_a_link_goes_where_the_link_goes() {
        let document = Document {
            blocks: vec![
                Block::Paragraph("As set out in the appendix, rabbits are numerous.".into()),
                Block::Paragraph("The appendix itself.".into()),
            ],
            anchors: [("appendix".to_owned(), 1usize)].into_iter().collect(),
            links: vec![kobo_doc::Link {
                block: 0,
                at: None,
                text: "the appendix".into(),
                target: "appendix".into(),
            }],
            ..Document::default()
        };
        let reader = Reader::open(document, Memory::default(), &panel());
        let layout = reader
            .screen("A Book")
            .layout_with(&panel(), &kobo_ui::Chrome::with_back(true));
        let run = layout
            .nodes
            .iter()
            .find(|node| matches!(node.kind, kobo_ui::LayoutKind::InlineLink(_)))
            .expect("the words of the link were not given a target");
        assert!(
            run.rect.width > 0 && run.rect.height > 0,
            "a target with no area is not one: {:?}",
            run.rect
        );

        // A finger in the middle of the words, and the same action the list
        // under the controls would have sent.
        let touched = layout
            .hit_test(
                run.rect.x + run.rect.width / 2,
                run.rect.y + run.rect.height / 2,
            )
            .expect("the tap fell through to the page turn underneath");
        assert_eq!(touched, kobo_sdk::action_id(&format!("{}1", action::LINK)));

        // And the prose either side of it still turns the page, which is the
        // thing a hit target over a whole paragraph would have taken away.
        let elsewhere = layout.hit_test(layout.content.x + layout.content.width - 4, run.rect.y);
        assert_eq!(elsewhere, Some(kobo_sdk::action_id(action::FORWARD)));
    }

    /// A book that cites a page on the web, on its first page.
    fn citing() -> Document {
        Document {
            blocks: vec![Block::Paragraph(
                "As the survey found, rabbits are numerous.".into(),
            )],
            outside: vec![kobo_doc::Link {
                block: 0,
                at: None,
                text: "the survey".into(),
                target: "https://example.org/survey?year=2026#rabbits".into(),
            }],
            ..Document::default()
        }
    }

    #[test]
    fn a_link_out_of_a_book_is_offered_only_where_something_can_follow_it() {
        let mut reader = Reader::open(citing(), Memory::default(), &panel());
        assert!(reader.links_here().is_empty());
        reader.offer_visits(Some("Open there"));
        let (words, name) = reader.links_here().remove(0);
        assert_eq!(words, "the survey");
        // Under a name of its own, or the runtime would open the address in
        // the reader's browser before the application was asked.
        assert!(!kobo_sdk::is_web_url(&name));
        reader.set_chrome(Chrome::Links, &panel());
        assert_eq!(
            reader.visit(kobo_sdk::action_id(&name)),
            Some("https://example.org/survey?year=2026#rabbits")
        );
    }

    #[test]
    fn pressing_a_link_out_of_the_book_shows_where_it_leads_and_a_tap_beside_it_stays() {
        let mut reader = Reader::open(citing(), Memory::default(), &panel());
        reader.offer_visits(Some("Open there"));
        let link = kobo_sdk::action_id(&reader.links_here()[0].1);
        let open = kobo_sdk::action_id(action::OPEN);
        assert_eq!(reader.visit(link), None, "a press alone goes nowhere");
        assert_eq!(reader.act_on(link, &panel()), Outcome::Repaint);
        let shown = reader.screen("A Book");
        let layout = shown.layout_with(&panel(), &kobo_ui::Chrome::with_back(true));
        let says = |words: &str| {
            let mut lines = layout.nodes.iter().flat_map(|node| &node.text_lines);
            lines.any(|line| line.contains(words))
        };
        assert!(says("example.org/survey?year=2026"));
        assert_eq!(
            reader.visit(open),
            Some("https://example.org/survey?year=2026#rabbits")
        );
        let beside = reader.act_on(kobo_ui::ActionId::BACK, &panel());
        assert_eq!(beside, Outcome::Repaint);
        assert_eq!(reader.chrome(), Chrome::Hidden);
        assert_eq!(reader.visit(open), None);
    }

    #[test]
    fn a_link_is_drawn_on_its_own_words_and_not_where_they_are_said_first() {
        let words = "The Eurasian kingfisher is found across Eurasia, and a kingfisher eats fish.";
        let at = words.find("Eurasia,").expect("the place");
        let document = Document {
            blocks: vec![Block::Paragraph(words.into())],
            outside: vec![kobo_doc::Link {
                block: 0,
                at: Some(at),
                text: "Eurasia".into(),
                target: "https://example.org/eurasia".into(),
            }],
            ..Document::default()
        };
        let mut reader = Reader::open(document.clone(), Memory::default(), &panel());
        reader.offer_visits(Some("Open there"));
        let links = reader.links_in(&reader.pages[0][0]);
        assert_eq!((links[0].1, links[0].2), (at, at + "Eurasia".len()));
        // One that does not say where it is goes by whole words.
        let mut unplaced = document;
        unplaced.outside[0].at = None;
        let mut reader = Reader::open(unplaced, Memory::default(), &panel());
        reader.offer_visits(Some("Open there"));
        assert_eq!(reader.links_in(&reader.pages[0][0])[0].1, at);
    }

    #[test]
    fn a_link_cut_by_the_end_of_a_page_is_drawn_on_both_sides_of_it() {
        let link = kobo_doc::Link {
            block: 0,
            at: Some(10),
            text: "the morning ferry".into(),
            target: "https://example.org/ferry".into(),
        };
        let reader = Reader::open(citing(), Memory::default(), &panel());
        let mut piece = reader.pages[0][0].clone();
        piece.source_offset = Some(0);
        piece.text = "Going out the morning".into();
        assert_eq!(words_of(&link, &piece), Some((10, 21)));
        piece.source_offset = Some(22);
        piece.text = "ferry, and the morning ferry again".into();
        assert_eq!(words_of(&link, &piece), Some((0, 5)));
        piece.source_offset = Some(29);
        piece.text = "and the morning ferry again".into();
        assert_eq!(words_of(&link, &piece), None, "it was on the page before");
    }

    #[test]
    fn an_address_is_said_without_its_scheme_and_cut_to_a_line() {
        assert_eq!(address_in_brief("https://www.example.org/"), "example.org");
        let long = format!("https://example.org/{}", "a".repeat(80));
        let brief = address_in_brief(&long);
        assert!(brief.chars().count() == 45 && brief.ends_with('\u{2026}'));
    }

    /// A contents page a book sets into its own text is a list, every entry
    /// of it a link, and a list was drawn with no targets at all: the titles
    /// were on the page and none of them answered a finger.
    #[test]
    fn a_tap_on_an_entry_of_a_contents_list_goes_to_what_it_names() {
        let entry = |text: &str| Block::Item {
            ordered: true,
            text: text.into(),
            depth: 1,
        };
        let document = Document {
            blocks: vec![
                Block::Heading {
                    level: 1,
                    text: "Contents".into(),
                },
                entry("The Wealth of Nations"),
                entry("Book II: capital"),
                Block::Break,
                Block::Paragraph("Smith asks why some nations are rich.".into()),
                Block::Paragraph("Stock and capital.".into()),
            ],
            anchors: [
                ("OEBPS/book001.xhtml".to_owned(), 4usize),
                ("OEBPS/book001.xhtml#s4".to_owned(), 5usize),
            ]
            .into_iter()
            .collect(),
            links: vec![
                kobo_doc::Link {
                    block: 1,
                    at: None,
                    text: "The Wealth of Nations".into(),
                    target: "OEBPS/book001.xhtml".into(),
                },
                kobo_doc::Link {
                    block: 2,
                    at: None,
                    text: "Book II: capital".into(),
                    target: "OEBPS/book001.xhtml#s4".into(),
                },
            ],
            ..Document::default()
        };
        let reader = Reader::open(document, Memory::default(), &panel());
        let layout = reader
            .screen("A Book")
            .layout_with(&panel(), &kobo_ui::Chrome::with_back(true));
        let runs: Vec<_> = layout
            .nodes
            .iter()
            .filter(|node| matches!(node.kind, kobo_ui::LayoutKind::InlineLink(_)))
            .collect();
        assert_eq!(runs.len(), 2, "each entry is somewhere to press");
        for (run, block) in runs.iter().zip([4, 5]) {
            let touched = layout
                .hit_test(
                    run.rect.x + run.rect.width / 2,
                    run.rect.y + run.rect.height / 2,
                )
                .expect("the tap fell through to the page turn underneath");
            assert_eq!(
                touched,
                kobo_sdk::action_id(&format!("{}{block}", action::LINK))
            );
        }
        // An entry stands in from the edge as a list's entries do, and not
        // out at the margin with the paragraphs.
        assert!(
            runs[0].rect.x > layout.content.x,
            "the entry was set at the margin: {:?} in {:?}",
            runs[0].rect,
            layout.content
        );
    }

    /// The runs of text a page was laid out as, top to bottom: where each
    /// starts and what it says.
    fn runs_of(reader: &Reader) -> Vec<(i32, i32, String)> {
        let layout = reader
            .screen("A Book")
            .layout_with(&panel(), &kobo_ui::Chrome::with_back(true));
        let mut runs: Vec<(i32, i32, String)> = layout
            .nodes
            .iter()
            // The page, and not the bar above it.
            .filter(|node| node.rect.y >= layout.content.y)
            .filter(|node| !node.text_lines.is_empty() && node.rect.width > 0)
            .map(|node| (node.rect.y, node.rect.x, node.text_lines.concat()))
            .collect();
        runs.sort();
        runs
    }

    #[test]
    fn an_items_mark_hangs_to_the_left_of_its_words_and_its_lines_stand_under_them() {
        let words = "a sentence long enough to run on to a second line of even a wide page, and then a little further to be sure of it";
        let document = Document {
            blocks: vec![Block::Item {
                ordered: false,
                text: format!("\u{2022} {words}"),
                depth: 1,
            }],
            ..Document::default()
        };
        let reader = Reader::open(document, Memory::default(), &panel());
        let runs = runs_of(&reader);
        assert!(runs.len() >= 2, "the item did not wrap: {runs:?}");
        let (_, first_x, first) = &runs[0];
        let (_, second_x, _) = &runs[1];
        assert!(first.starts_with('\u{2022}'), "{first:?}");
        let mark = kobo_ui::with_reading_scale(Memory::default().scale, || {
            kobo_ui::measure_text_in("\u{2022} ", FontSize::Body, Face::Reading).0
        });
        // The second line starts where the first line's words do, to within
        // the pixel that hundredths of an em round to.
        assert!(
            (first_x + mark - second_x).abs() <= 1,
            "mark at {first_x}, {mark} wide, and the next line at {second_x}"
        );
    }

    #[test]
    fn a_list_inside_a_list_stands_further_in_at_every_level() {
        let item = |depth: u8, text: &str| Block::Item {
            ordered: false,
            text: text.into(),
            depth,
        };
        let document = Document {
            blocks: vec![
                Block::Paragraph("Before the list.".into()),
                item(1, "Part One"),
                item(2, "Chapter One"),
                item(3, "A section"),
                item(1, "Part Two"),
            ],
            ..Document::default()
        };
        let reader = Reader::open(document, Memory::default(), &panel());
        let runs = runs_of(&reader);
        let x_of = |words: &str| {
            runs.iter().find(|(_, _, text)| text == words).map_or_else(
                || panic!("{words:?} was not drawn: {runs:?}"),
                |(_, x, _)| *x,
            )
        };
        let margin = x_of("Before the list.");
        assert!(margin < x_of("Part One"), "a list stands in from the text");
        assert!(x_of("Part One") < x_of("Chapter One"));
        assert!(x_of("Chapter One") < x_of("A section"));
        assert_eq!(x_of("Part One"), x_of("Part Two"));
    }

    #[test]
    fn an_item_that_goes_over_the_page_does_not_hang_a_mark_it_does_not_have() {
        let long = "word ".repeat(900);
        let document = Document {
            blocks: vec![Block::Item {
                ordered: true,
                text: format!("1. {long}"),
                depth: 1,
            }],
            ..Document::default()
        };
        let mut reader = Reader::open(document, Memory::default(), &panel());
        assert!(reader.page_count() > 1);
        let first = reader.page()[0].presentation;
        assert!(
            first.first_line_indent_em < 0,
            "the first piece hangs its mark"
        );
        reader.act(action::FORWARD, &panel());
        let second = reader.page()[0].presentation;
        assert_eq!(second.first_line_indent_em, 0);
        assert_eq!(second.start_indent_em, first.start_indent_em);
    }

    #[test]
    fn a_heading_three_levels_down_is_set_bold_at_the_size_of_the_text() {
        let document = Document {
            blocks: vec![
                Block::Heading {
                    level: 2,
                    text: "Book II: capital".into(),
                },
                Block::Heading {
                    level: 3,
                    text: "Banks and paper money".into(),
                },
                Block::Paragraph("Where capital goes.".into()),
            ],
            ..Document::default()
        };
        let reader = Reader::open(document, Memory::default(), &panel());
        let screen = reader.screen("A Book");
        let headings = screen
            .nodes
            .iter()
            .filter(|node| matches!(node, kobo_ui::Node::Heading { .. }))
            .count();
        assert_eq!(headings, 1, "the second level is still a heading");
        let bold = screen.nodes.iter().any(|node| match node {
            kobo_ui::Node::RichText { text, spans, .. } => {
                text == "Banks and paper money"
                    && spans
                        .iter()
                        .any(|span| span.presentation.strong && span.end == text.len())
            }
            _ => false,
        });
        assert!(bold, "the third level was not set in bold");
    }

    /// A list of links must take exactly the room it was measured to take.
    /// It is measured as a list and drawn as paragraphs, and a page drawn a
    /// line taller than it was measured loses its last line.
    #[test]
    fn a_page_of_linked_entries_is_drawn_in_the_room_it_was_measured_for() {
        let titles: Vec<String> = (1..=60)
            .map(|n| {
                format!("Chapter {n}: a title long enough to run on to a second line of the page")
            })
            .collect();
        let mut blocks: Vec<Block> = titles
            .iter()
            .map(|title| Block::Item {
                ordered: true,
                text: title.clone(),
                depth: 1,
            })
            .collect();
        blocks.push(Block::Break);
        blocks.push(Block::Paragraph("The first chapter.".into()));
        let target = blocks.len() - 1;
        let document = Document {
            links: titles
                .iter()
                .enumerate()
                .map(|(block, title)| kobo_doc::Link {
                    block,
                    at: None,
                    text: title.clone(),
                    target: "chapter".into(),
                })
                .collect(),
            anchors: [("chapter".to_owned(), target)].into_iter().collect(),
            blocks,
            ..Document::default()
        };
        let reader = Reader::open(document, Memory::default(), &panel());
        assert!(reader.page_count() > 2, "the list runs over several pages");
        let layout = reader
            .screen("A Book")
            .layout_with(&panel(), &kobo_ui::Chrome::with_back(true));
        let foot = layout.content.y + layout.content.height;
        for node in &layout.nodes {
            if matches!(node.kind, kobo_ui::LayoutKind::InlineLink(_)) {
                assert!(
                    node.rect.y + node.rect.height <= foot,
                    "a line of the list was set below the page: {:?} past {foot}",
                    node.rect
                );
            }
        }
        let on_page = reader.page().len();
        let drawn = reader
            .screen("A Book")
            .nodes
            .iter()
            .filter(|node| matches!(node, kobo_ui::Node::RichText { .. }))
            .count();
        assert_eq!(drawn, on_page, "every entry on the page was drawn");
    }

    #[test]
    fn a_web_link_is_available_inline_and_in_the_page_links_list() {
        let target = "https://example.com/article#part";
        let document = Document {
            blocks: vec![Block::Paragraph("A sentence citing the website.".into())],
            links: vec![kobo_doc::Link {
                block: 0,
                at: None,
                text: "the website".into(),
                target: target.into(),
            }],
            ..Document::default()
        };
        let reader = Reader::open(document, Memory::default(), &panel());
        assert_eq!(
            reader.links_here(),
            vec![("the website".to_string(), target.to_string())]
        );
        let list = reader.links_list();
        assert_eq!(list.entries[0].icon, Some(kobo_ui::Glyph::Globe));
        assert!(list.entries[0].trailing.is_empty());
        let screen = reader.screen("A Book");
        let action = kobo_sdk::action_id(target);
        assert_eq!(screen.web_links, vec![(action, target.to_string())]);
        assert!(screen.layout_for(&panel()).rect_of_action(action).is_some());

        let mut article = reader;
        article.set_web_source(target);
        assert_eq!(
            article.links_here(),
            vec![("Open original in Browse".to_owned(), target.to_owned())]
        );
        assert!(article
            .screen("Article")
            .layout_for(&panel())
            .rect_of_action(action)
            .is_some());
    }

    #[test]
    fn article_links_keep_their_fragments_and_do_not_invent_a_source_for_books() {
        let doc = kobo_doc::html::parse(
            r#"<p><a href="../notes#top">See</a>
            <a href="/other">See</a> <a href="javascript:alert(1)">bad</a>
            <a href="//user:pass@example.org/">private</a></p>"#,
        );
        let mut reader = Reader::open(doc, Memory::default(), &panel());
        assert!(reader.links_here().is_empty());
        reader.set_web_source("https://news.example/a/story");
        let links = reader.links_here();
        assert_eq!(links.len(), 3);
        assert_eq!(links[1].1, "https://news.example/notes#top");
        assert_eq!(links[2].1, "https://news.example/other");
        reader.set_web_source("file:///tmp/secret");
        assert!(reader.links_here().is_empty());
    }

    #[test]
    fn visits_resolve_relative_article_links_before_offering_them() {
        let doc = kobo_doc::html::parse(r#"<p><a href="../notes#top">See</a></p>"#);
        let mut reader = Reader::open(doc, Memory::default(), &panel());
        reader.set_web_source("https://news.example/a/story");
        reader.offer_visits(Some("Open there"));
        let name = reader.links_here()[1].1.clone();
        assert!(!kobo_sdk::is_web_url(&name));
        let link = kobo_sdk::action_id(&name);
        let target = Some("https://news.example/notes#top");
        assert_eq!(reader.act_on(link, &panel()), Outcome::Repaint);
        assert_eq!(reader.visit(kobo_sdk::action_id(action::OPEN)), target);
        reader.set_chrome(Chrome::Links, &panel());
        assert_eq!(reader.visit(link), target);
        reader.set_web_source("https://other.example/a/story");
        assert_eq!(reader.visit(link), None);
        reader.offer_visits(None);
        assert_eq!(reader.links_here()[1].1, "https://other.example/notes#top");
    }

    #[test]
    fn a_fragment_does_not_claim_a_page_of_its_own() {
        // Every Project Gutenberg book opens with a single sentence saying an
        // illustrated edition exists, in a file of its own. Breaking after it
        // turned the first page of every one of them into a notice and a
        // field of white.
        let document = Document {
            blocks: vec![
                Block::Paragraph("There is an illustrated edition of this title.".into()),
                Block::Break,
                Block::Paragraph("Chapter one begins here, and runs on at length.".into()),
            ],
            ..Document::default()
        };
        let reader = Reader::open(document, Memory::default(), &panel());
        assert_eq!(
            reader.page_count(),
            1,
            "two lines and a seam took a page to themselves"
        );
    }

    #[test]
    fn a_chapter_begins_on_a_page_of_its_own() {
        // Both chapters fit on one page with room to spare, so anything that
        // does not deliberately break between them will run them together --
        // which is what a reader sees as "this is not a book".
        let reader = Reader::open(two_chapters(), Memory::default(), &panel());
        assert_eq!(reader.page_count(), 2, "the chapters shared a page");
        let first: Vec<&str> = reader
            .page()
            .iter()
            .map(|piece| piece.text.as_str())
            .collect();
        assert!(
            first.iter().any(|text| text.contains("first chapter")),
            "{first:?}"
        );
        assert!(
            !first.iter().any(|text| text.contains("Chapter Two")),
            "the second chapter started on the first chapter's page: {first:?}"
        );
    }

    /// A chapter's last few lines, a seam, and the file that follows it.
    ///
    /// Short enough that the tail and the next file share a page unless
    /// something deliberately puts them apart.
    fn tail_then(next: Vec<Block>) -> Document {
        let mut blocks: Vec<Block> = (0..2)
            .map(|n| Block::Paragraph(format!("Line {n} of the end of the chapter before.")))
            .collect();
        blocks.push(Block::Break);
        blocks.extend(next);
        Document {
            blocks,
            ..Document::default()
        }
    }

    fn first_words_of_page(reader: &Reader, page: usize) -> String {
        reader.pages[page]
            .first()
            .map(|piece| piece.text.clone())
            .unwrap_or_default()
    }

    #[test]
    fn a_seam_a_converter_left_inside_a_chapter_keeps_the_prose_flowing() {
        // A converter splits a long chapter into files at a size limit, and
        // the seam it leaves names nothing, opens on no heading and asks for
        // no break. Breaking there put a field of white mid-chapter.
        let mut blocks: Vec<Block> = (0..14)
            .map(|n| Block::Paragraph(format!("Paragraph {n} of the chapter before the seam.")))
            .collect();
        blocks.push(Block::Break);
        blocks.push(Block::Paragraph("And the chapter goes on.".into()));
        let document = Document {
            blocks,
            ..Document::default()
        };
        let reader = Reader::open(document, Memory::default(), &panel());
        assert_eq!(reader.page_count(), 1, "a mid-chapter split broke the page");
    }

    #[test]
    fn a_file_that_opens_on_a_heading_starts_a_page_however_short_the_one_before() {
        // A dedication of one line, then the part title "1 GENESIS": the
        // quarter-page rule ran both into chapter one.
        let reader = Reader::open(
            tail_then(vec![
                Block::Heading {
                    level: 1,
                    text: "1 GENESIS".into(),
                },
                Block::Paragraph("There were no windows in the facility.".into()),
            ]),
            Memory::default(),
            &panel(),
        );
        assert_eq!(reader.page_count(), 2);
        assert_eq!(first_words_of_page(&reader, 1), "1 GENESIS");
    }

    #[test]
    fn a_heading_under_an_ornament_still_starts_a_page() {
        // Plenty of books set a small device above each chapter title, and
        // the file still opens on that title as far as a reader can tell.
        let reader = Reader::open(
            tail_then(vec![
                Block::Picture {
                    name: "fleuron.png".into(),
                    alt: String::new(),
                    illustration: false,
                },
                Block::Heading {
                    level: 2,
                    text: "Chapter Two".into(),
                },
            ]),
            Memory::default(),
            &panel(),
        );
        assert_eq!(reader.page_count(), 2);
        assert_eq!(first_words_of_page(&reader, 1), "Chapter Two");
    }

    #[test]
    fn centered_epub_headings_keep_their_alignment_inside_a_page() {
        let mut doc = kobo_doc::html::parse(
            r#"<p>The tide rose.</p><h2 style="text-align:center">Water</h2><p>Night fell.</p>"#,
        );
        doc.is_epub = true;
        let reader = Reader::open(doc, Memory::default(), &panel());
        let screen = reader.screen("A book");
        let layout = screen.layout_for(&panel());
        let line = layout
            .nodes
            .iter()
            .find(|node| node.text_lines == ["Water"])
            .expect("heading line");
        assert!(
            (line.rect.x * 2 + line.rect.width - panel().width).abs() <= 2,
            "{:?}",
            line.rect
        );
    }

    #[test]
    fn a_chapter_opening_on_a_caption_keeps_its_display_heading() {
        let mut doc = kobo_doc::html::parse(
            r#"<h2><span class="caption">A pier.</span><br/>Chapter III</h2><p>The sea.</p>"#,
        );
        doc.is_epub = true;
        doc.contents.push(kobo_doc::Contents {
            block: 0,
            title: "Chapter III".into(),
            depth: 0,
        });
        let reader = Reader::open(doc, Memory::default(), &panel());
        assert_eq!(reader.page()[0].kind, Kind::Caption);
        assert_eq!(reader.page()[1].kind, Kind::Heading(1));
    }

    #[test]
    fn a_file_the_contents_name_starts_a_page_even_without_a_heading() {
        // A title page or a synopsis opens on a logo or plain prose, and the
        // contents are what say it is a place of its own. Going there from
        // Contents landed under the tail of what came before.
        let mut document = tail_then(vec![Block::Paragraph("Adrian Tchaikovsky".into())]);
        document.contents = vec![kobo_doc::Contents {
            title: "Children of Time".into(),
            block: 3,
            depth: 0,
        }];
        let reader = Reader::open(document, Memory::default(), &panel());
        assert_eq!(reader.page_count(), 2);
        assert_eq!(first_words_of_page(&reader, 1), "Adrian Tchaikovsky");
    }

    #[test]
    fn a_chapter_the_contents_name_inside_a_file_starts_a_page_after_a_short_tail() {
        // One file holding several chapters names each by an anchor, with
        // no seam between them to break at.
        let document = Document {
            blocks: vec![
                Block::Paragraph("The last line of chapter one.".into()),
                Block::Paragraph("Chapter two starts here.".into()),
            ],
            contents: vec![kobo_doc::Contents {
                title: "Chapter Two".into(),
                block: 1,
                depth: 0,
            }],
            ..Document::default()
        };
        let reader = Reader::open(document, Memory::default(), &panel());
        assert_eq!(reader.page_count(), 2);
        assert_eq!(first_words_of_page(&reader, 1), "Chapter two starts here.");
    }

    #[test]
    fn a_section_the_contents_name_inside_a_chapter_keeps_its_page() {
        // Moby-Dick's Etymology lists a word of it in the contents, a
        // paragraph partway down the page, and it is not a chapter.
        let document = Document {
            blocks: vec![
                Block::Heading {
                    level: 1,
                    text: "ETYMOLOGY.".into(),
                },
                Block::Paragraph("WHALE, English.".into()),
                Block::Heading {
                    level: 3,
                    text: "A minor section".into(),
                },
            ],
            contents: vec![
                kobo_doc::Contents {
                    title: "WHALE".into(),
                    block: 1,
                    depth: 1,
                },
                kobo_doc::Contents {
                    title: "A minor section".into(),
                    block: 2,
                    depth: 1,
                },
            ],
            ..Document::default()
        };
        let reader = Reader::open(document, Memory::default(), &panel());
        assert_eq!(reader.page_count(), 1);
    }

    #[test]
    fn a_section_the_contents_list_under_a_chapter_shares_the_chapters_page() {
        // A book of summaries lists every section of a chapter under it, and
        // sets each at the second level. The chapter's title and byline were
        // left alone on a page, and every section after them started another.
        let document = Document {
            blocks: vec![
                Block::Heading {
                    level: 1,
                    text: "The Wealth of Nations".into(),
                },
                Block::Paragraph("Adam Smith, 1776.".into()),
                Block::Heading {
                    level: 2,
                    text: "What the book is about".into(),
                },
                Block::Paragraph("Why some nations are rich and others poor.".into()),
                Block::Heading {
                    level: 2,
                    text: "Book II: capital".into(),
                },
                Block::Paragraph("Capital is the stock a country has saved.".into()),
            ],
            contents: vec![
                kobo_doc::Contents {
                    title: "The Wealth of Nations".into(),
                    block: 0,
                    depth: 1,
                },
                kobo_doc::Contents {
                    title: "What the book is about".into(),
                    block: 2,
                    depth: 2,
                },
                kobo_doc::Contents {
                    title: "Book II: capital".into(),
                    block: 4,
                    depth: 2,
                },
            ],
            ..Document::default()
        };
        let reader = Reader::open(document, Memory::default(), &panel());
        assert_eq!(reader.page_count(), 1, "each section took a page");
    }

    #[test]
    fn a_first_level_heading_the_contents_list_under_a_part_starts_a_page() {
        // A part that keeps its chapters in one file names each under itself,
        // and a chapter set at the first level is one wherever it is listed.
        let document = Document {
            blocks: vec![
                Block::Heading {
                    level: 1,
                    text: "Part One".into(),
                },
                Block::Paragraph("The last line of chapter one.".into()),
                Block::Heading {
                    level: 1,
                    text: "Chapter Two".into(),
                },
                Block::Paragraph("Chapter two starts here.".into()),
            ],
            contents: vec![
                kobo_doc::Contents {
                    title: "Part One".into(),
                    block: 0,
                    depth: 0,
                },
                kobo_doc::Contents {
                    title: "Chapter Two".into(),
                    block: 2,
                    depth: 1,
                },
            ],
            ..Document::default()
        };
        let reader = Reader::open(document, Memory::default(), &panel());
        assert_eq!(reader.page_count(), 2);
        assert_eq!(first_words_of_page(&reader, 1), "Chapter Two");
    }

    #[test]
    fn publisher_split_limits_yield_to_oversized_paragraphs() {
        let mut block = kobo_doc::RichBlock::default();
        block.style.widows = 3;
        block.style.orphans = 1;
        assert_eq!(paragraph_take(Some(&block), 3, 4, false), 1);
        block.style.avoid_inside = true;
        assert_eq!(paragraph_take(Some(&block), 4, 8, false), 0);
        assert_eq!(paragraph_take(Some(&block), 4, 8, true), 4);
        assert_eq!(paragraph_take(Some(&block), 4, 4, false), 4);
        assert_eq!(paragraph_take(None, 3, 4, false), 2);
    }

    #[test]
    fn a_file_that_asks_for_a_page_break_before_it_gets_one() {
        let document = kobo_doc::html::parse(
            r#"<p>The last line before.</p><p style="page-break-before: always">To Portia</p>"#,
        );
        let mut blocks = vec![document.blocks[0].clone(), Block::Break];
        blocks.push(document.blocks[1].clone());
        let rich = document
            .rich
            .get(&1)
            .cloned()
            .map(|rich| (2, rich))
            .into_iter()
            .collect();
        let reader = Reader::open(
            Document {
                blocks,
                rich,
                ..Document::default()
            },
            Memory::default(),
            &panel(),
        );
        assert_eq!(reader.page_count(), 2);
        assert_eq!(first_words_of_page(&reader, 1), "To Portia");
    }

    #[test]
    fn a_cover_that_is_a_file_of_its_own_keeps_its_page() {
        // The synopsis after a cover carries no sign of starting a page, and
        // flowing it would draw the blurb under the cover picture.
        let document = Document {
            blocks: vec![
                Block::Picture {
                    name: "cover.jpg".into(),
                    alt: "Cover".into(),
                    illustration: true,
                },
                Block::Break,
                Block::Paragraph("A race for survival among the stars.".into()),
            ],
            ..Document::default()
        };
        let mut reader = Reader::open(document, Memory::default(), &panel());
        reader.set_pictures(
            BTreeMap::from([(
                "cover.jpg".to_owned(),
                kobo_ui::TilePicture::new(kobo_ui::PictureHandle(1), 400, 300),
            )]),
            &panel(),
        );
        assert_eq!(reader.page_count(), 2);
        assert_eq!(
            first_words_of_page(&reader, 1),
            "A race for survival among the stars."
        );
    }

    #[test]
    fn a_saved_place_comes_back_to_the_same_words_after_chapters_move() {
        // Pages moved when seams changed meaning; a place is kept as a block
        // and an offset into it, so it still names the same words.
        let mut document = tail_then(vec![
            Block::Heading {
                level: 1,
                text: "Part Two".into(),
            },
            Block::Paragraph("Where the reader stopped.".into()),
        ]);
        document.contents = Vec::new();
        let memory = Memory {
            at: 4,
            ..Memory::default()
        };
        let reader = Reader::open(document, memory, &panel());
        assert!(
            reader
                .page()
                .iter()
                .any(|piece| piece.text == "Where the reader stopped."),
            "{:?}",
            reader.page()
        );
    }

    /// unreachable: the reading screen carries nothing at the foot, and the
    /// whole content area answered a tap with a page turn. This is the way in.
    #[test]
    fn a_tap_in_the_middle_of_the_page_asks_for_the_controls() {
        let reader = reader(40);
        let panel = panel();
        let screen = reader.screen("Pride and Prejudice");
        let layout = screen.layout_with(&panel, &kobo_ui::Chrome::with_back(true));
        let content = layout.content;
        let middle = content.x + content.width / 2;
        let row = content.y + content.height / 2;

        let controls = kobo_sdk::action_id(action::CONTROLS);
        let forward = kobo_sdk::action_id(action::FORWARD);
        let back = kobo_sdk::action_id(action::BACK);

        assert_eq!(
            layout.hit_test(middle, row),
            Some(controls),
            "the middle column"
        );
        assert_eq!(
            layout.hit_test(content.x + content.width / 6, row),
            Some(back),
            "the left column still turns back"
        );
        assert_eq!(
            layout.hit_test(content.x + content.width * 5 / 6, row),
            Some(forward),
            "the right column still turns forward"
        );
    }

    /// The gesture is invisible, so there is also a control that is not.
    #[test]
    fn the_reading_bar_is_also_reachable_without_knowing_the_gesture() {
        let reader = reader(40);
        let screen = reader.screen("Pride and Prejudice");
        let layout = screen.layout_with(&panel(), &kobo_ui::Chrome::with_back(true));
        let controls = kobo_sdk::action_id(action::CONTROLS);
        let found = layout
            .nodes
            .iter()
            .find(|node| node.kind == kobo_ui::LayoutKind::BarAction(controls))
            .expect("a visible way to the reading controls");
        assert_eq!(
            layout.hit_test(
                found.rect.x + found.rect.width / 2,
                found.rect.y + found.rect.height / 2
            ),
            Some(controls)
        );
    }

    /// A reader wants to know how far through they are, and the stock reader
    /// tells them when its menu is opened rather than under every page. The
    /// controls say which page of how many; the page itself carries no place.
    #[test]
    fn the_controls_say_where_in_the_book_this_page_is() {
        let mut reader = reader(40);
        let pages = reader.page_count();
        assert!(reader.forward());
        let screen = reader.screen("Pride and Prejudice");
        assert_eq!(
            screen.page_turns.and_then(|turns| turns.position),
            None,
            "the page carries no place of its own"
        );
        assert_eq!(
            screen.top_bar.map(|bar| bar.title),
            Some("Pride and Prejudice".to_owned())
        );
        reader.act(action::CONTROLS, &panel());
        let layout = reader
            .screen("Pride and Prejudice")
            .layout_with(&panel(), &kobo_ui::Chrome::with_back(true));
        let place = format!("Page 2 of {pages}");
        assert!(
            layout
                .nodes
                .iter()
                .any(|node| node.text_lines.iter().any(|line| *line == place)),
            "the controls do not say {place}"
        );
        // A book of one page has no place worth stating.
        let mut short = Reader::open(
            Document {
                title: None,
                author: None,
                blocks: vec![Block::Paragraph("Short.".into())],
                truncated: false,
                ..Document::default()
            },
            Memory::default(),
            &panel(),
        );
        short.act(action::CONTROLS, &panel());
        let layout = short
            .screen("Short")
            .layout_with(&panel(), &kobo_ui::Chrome::with_back(true));
        assert!(!layout
            .nodes
            .iter()
            .any(|node| node.text_lines.iter().any(|line| line.starts_with("Page "))));
    }

    /// The page is the words and one quiet line under them. A strip with the
    /// page number and an arrow either side used to take the foot of every
    /// page, and the sides of the page already turn it.
    #[test]
    fn a_page_has_no_strip_under_it_and_its_words_stop_at_the_margin() {
        let mut reader = reader(40);
        assert!(reader.page_count() > 1, "one page proves nothing here");
        let panel = panel();
        let floor = panel.height - panel.screen_margin();
        for page in 0..reader.page_count() {
            while reader.page_number() < page + 1 {
                assert!(reader.forward());
            }
            let layout = reader
                .screen("Pride and Prejudice")
                .layout_with(&panel, &kobo_ui::Chrome::with_back(true));
            assert!(
                !layout.nodes.iter().any(|node| matches!(
                    node.kind,
                    kobo_ui::LayoutKind::PagePosition
                        | kobo_ui::LayoutKind::PagePrevious(_)
                        | kobo_ui::LayoutKind::PageNext(_)
                )),
                "page {} still draws the strip",
                page + 1
            );
            let bottom = text_bottom_on_page(&reader, &panel);
            assert!(bottom <= floor, "page {} runs past the margin", page + 1);
        }
    }

    /// The front light is judged against the page, so it has a control of its
    /// own rather than a row buried in a panel that covers the page. Its panel
    /// carries the level and the two steps, and nothing else.
    #[test]
    fn the_front_light_opens_a_panel_of_its_own() {
        let mut reader = reader(40);
        reader.act(action::LIGHT, &panel());
        assert_eq!(reader.chrome(), Chrome::Light);
        let screen = reader.screen("Pride and Prejudice");
        let overlay = screen.overlay.as_ref().expect("a panel over the page");
        assert!(
            matches!(overlay.kind, kobo_ui::OverlayKind::Popover { anchor }
                if anchor == kobo_sdk::action_id(action::LIGHT)),
            "the panel is not attached to the light control"
        );
        let layout = screen.layout_with(&panel(), &kobo_ui::Chrome::with_back(true));
        let on_panel = |name: &str| {
            let wanted = kobo_sdk::action_id(name);
            layout.nodes.iter().any(|node| {
                matches!(
                    node.kind,
                    kobo_ui::LayoutKind::Button(found, ..)
                        | kobo_ui::LayoutKind::Cell(found, ..)
                        | kobo_ui::LayoutKind::StepperControl(found, ..)
                        | kobo_ui::LayoutKind::ChoiceOption(found, _)
                    if found == wanted
                )
            })
        };
        assert!(on_panel(action::DIMMER), "dimmer is not on the light panel");
        assert!(
            on_panel(action::BRIGHTER),
            "brighter is not on the light panel"
        );
        // The type panel's contents are not dragged along behind it.
        assert!(
            !on_panel(action::BOOKMARK) && !on_panel(action::HIGHLIGHTS),
            "the light panel carries the type panel's controls too"
        );
    }

    /// A book that has never been read takes the level the room is already at.
    /// Without this the panel opened saying nought per cent under a lit panel,
    /// and the first step from it took the light somewhere nobody asked for.
    #[test]
    fn a_book_with_no_setting_takes_the_light_the_device_is_at() {
        let mut reader = reader(40);
        assert!(reader.light().is_none());
        assert!(reader.seed_light(35));
        assert_eq!(reader.light(), Some(35));
        // A book that has been read before keeps what it was read at.
        assert!(!reader.seed_light(90));
        assert_eq!(reader.light(), Some(35));
    }

    /// Opening the controls used to take their height out of the page, so the
    /// book repaginated and the words moved: a reader who asked for the type
    /// size got what looked like a page turn. The panel is drawn over the page
    /// instead, and the page underneath is untouched.
    #[test]
    fn opening_the_controls_does_not_move_the_page() {
        let mut reader = reader(40);
        assert!(reader.forward());
        let before = reader.page().to_vec();
        let place = reader.page_number();
        reader.act(action::CONTROLS, &panel());
        assert_eq!(reader.chrome(), Chrome::Controls);
        assert_eq!(reader.page(), before.as_slice(), "the page reflowed");
        assert_eq!(reader.page_number(), place);
    }

    /// The panel is what the controls are, so everything a reader can do to a
    /// book has to be on it. The bar it replaced carried five things and
    /// dropped the sixth without saying so.
    #[test]
    fn a_page_is_the_whole_panel_until_the_bar_is_pinned() {
        // As on the stock reader, the bar is out of sight until a touch at
        // the top calls it back, and the page is measured for the room it
        // leaves.
        let mut reader = reader(40);
        assert!(reader.memory().full_page);
        assert!(reader.screen("Pride and Prejudice").auto_hide_top_bar);
        let whole = reader.page_count();

        reader.act(action::CONTROLS, &panel());
        let outcome = reader.act(action::FULL_PAGE, &panel());
        assert_eq!(
            outcome,
            Outcome::Save,
            "the book has to reopen the way it was left, so it is written down"
        );
        assert!(!reader.memory().full_page);
        let screen = reader.screen("Pride and Prejudice");
        assert!(!screen.auto_hide_top_bar, "the bar is pinned now");
        assert!(
            screen.overlay.is_none(),
            "the panel that changed the page cannot be what covers it"
        );
        assert!(
            reader.page_count() >= whole,
            "a page under a pinned bar holds no more than a whole one"
        );

        // Written and read back by name, and a book saved before the default
        // changed opens on the whole page.
        let carried = Memory::decode(&reader.memory().encode());
        assert!(!carried.full_page);
        assert!(Memory::decode(b"at 0\n").full_page);

        // And it is a setting, not a trap: the same control hides it again.
        reader.act(action::CONTROLS, &panel());
        reader.act(action::FULL_PAGE, &panel());
        assert!(reader.memory().full_page);
        assert!(reader.screen("Pride and Prejudice").auto_hide_top_bar);
    }

    #[test]
    fn the_type_panel_covers_only_the_intersecting_line_of_a_long_paragraph() {
        let metrics = panel();
        let document = Document {
            blocks: vec![Block::Paragraph(
                "The road winds along the river. ".repeat(150),
            )],
            is_epub: true,
            ..Document::default()
        };
        let mut reader = Reader::open(document, Memory::default(), &metrics);
        reader.act(action::CONTROLS, &metrics);
        let layout = reader
            .screen("The road")
            .layout_with(&metrics, &kobo_ui::Chrome::with_back(true));
        let shelf = layout
            .nodes
            .iter()
            .find(|node| node.kind == kobo_ui::LayoutKind::Overlay)
            .unwrap()
            .rect;
        let lines = layout.nodes.iter().filter(|node| {
            !node.text_lines.is_empty()
                && matches!(
                    node.kind,
                    kobo_ui::LayoutKind::RichText(_) | kobo_ui::LayoutKind::JustifiedText(..)
                )
        });
        assert!(
            lines
                .clone()
                .any(|line| line.rect.y + line.rect.height <= shelf.y),
            "{shelf:?}"
        );
        assert!(!lines
            .clone()
            .any(|line| line.rect.y < shelf.y && line.rect.y + line.rect.height > shelf.y));
    }

    #[test]
    fn controls_keep_complete_lines_of_a_long_paragraph_visible() {
        use kobo_ui::LayoutKind;
        let mut reader = Reader::open(
            Document {
                blocks: vec![Block::Paragraph("Words that span the page. ".repeat(180))],
                ..Document::default()
            },
            Memory::default(),
            &panel(),
        );
        let before = reader.page_number();
        reader.act(action::CONTROLS, &panel());
        let layout = reader
            .screen("Book")
            .layout_with(&panel(), &kobo_ui::Chrome::with_back(true));
        let edge = layout
            .nodes
            .iter()
            .find(|n| matches!(n.kind, LayoutKind::Overlay))
            .unwrap()
            .rect
            .y;
        assert!(edge > panel().height / 3, "shelf covered the paragraph");
        for node in &layout.nodes {
            if matches!(
                node.kind,
                LayoutKind::RichText(_) | LayoutKind::JustifiedText(..)
            ) && !node.text_lines.is_empty()
                && node.rect.y < edge
            {
                assert!(node.rect.y + node.rect.height <= edge);
            }
        }
        assert_eq!(reader.page_number(), before);
    }

    #[test]
    fn the_controls_panel_carries_every_reading_control() {
        let mut reader = reader(40);
        reader.act(action::CONTROLS, &panel());
        let screen = reader.screen("Pride and Prejudice");
        let overlay = screen.overlay.as_ref().expect("a panel over the page");
        let layout = screen.layout_with(&panel(), &kobo_ui::Chrome::with_back(true));
        let shelf = layout
            .nodes
            .iter()
            .find(|n| matches!(n.kind, kobo_ui::LayoutKind::Overlay))
            .unwrap()
            .rect;
        assert_eq!(
            (shelf.x, shelf.width, shelf.y + shelf.height),
            (0, panel().width, panel().height)
        );
        for name in [action::BOOKMARK, action::HIGHLIGHTS, action::MARKING] {
            let action = kobo_sdk::action_id(name);
            assert!(
                layout.nodes.iter().any(|node| matches!(
                    node.kind,
                    kobo_ui::LayoutKind::Button(found, ..)
                        | kobo_ui::LayoutKind::Cell(found, ..)
                        | kobo_ui::LayoutKind::StepperControl(found, ..)
                        | kobo_ui::LayoutKind::ChoiceOption(found, _)
                    if found == action
                )),
                "{name} is not on the panel"
            );
        }
        assert!(
            matches!(overlay.kind, kobo_ui::OverlayKind::Popover { anchor }
                if anchor == kobo_sdk::action_id(action::CONTROLS)),
            "the panel is not attached to the control that opens it"
        );
        assert!(
            screen.validate(&panel()).is_empty(),
            "{:?}",
            screen.validate(&panel())
        );
    }

    #[test]
    fn reading_tool_icons_and_names_open_the_same_action() {
        use kobo_ui::LayoutKind;
        let mut doc = two_chapters();
        doc.anchors.insert("second".into(), 15);
        doc.links.push(kobo_doc::Link {
            block: 1,
            at: None,
            text: "Paragraph".into(),
            target: "second".into(),
        });
        for (width, height, dpi) in [
            (758, 1024, 212),
            (1072, 1448, 300),
            (1264, 1680, 300),
            (1448, 1072, 300),
        ] {
            for scale in TextScale::STEPS {
                let panel = DisplayMetrics::for_panel(width, height, dpi, scale);
                let mut reader = Reader::open(doc.clone(), Memory::default(), &panel);
                reader.act(action::CONTROLS, &panel);
                reader.act(action::BOOKMARK, &panel);
                let screen = reader.screen("A Book");
                let layout = screen.layout_with(&panel, &kobo_ui::Chrome::with_back(true));
                for (name, label) in [
                    (action::BOOKMARK, "Bookmarked"),
                    (action::MARKING, "Mark text"),
                    (action::CONTENTS, "Contents"),
                    (action::LINKS, "Links"),
                    (action::HIGHLIGHTS, "Saved"),
                    (action::FIND, "Find"),
                    (action::FULL_PAGE, "Show bar"),
                ] {
                    let action = kobo_sdk::action_id(name);
                    let caption = layout
                        .nodes
                        .iter()
                        .find(|node| {
                            node.kind == LayoutKind::TileLabel && node.text_lines == [label]
                        })
                        .unwrap_or_else(|| panic!("missing {label} on {panel:?}"));
                    let icon = layout
                        .nodes
                        .iter()
                        .find(|node| {
                            matches!(
                                node.kind,
                                LayoutKind::InlineGlyph(..) | LayoutKind::HeldGlyph(_)
                            ) && caption
                                .rect
                                .contains(node.rect.x + node.rect.width / 2, caption.rect.y)
                                && node.rect.y + node.rect.height <= caption.rect.y
                                && caption.rect.y - node.rect.y < panel.touch_target_default()
                        })
                        .expect("icon above the name");
                    for rect in [icon.rect, caption.rect] {
                        assert_eq!(
                            layout.hit_test(rect.x + rect.width / 2, rect.y + rect.height / 2),
                            Some(action),
                            "{label} on {panel:?}"
                        );
                    }
                    assert_ne!(reader.clone().act_on(action, &panel), Outcome::Elsewhere);
                }
            }
        }
    }

    /// Every control the two panels draw is one the reader answers.
    ///
    /// The defect this covers: the reverse lookup from a tapped identifier to
    /// a name listed three type sizes, and the stepper offers nine. Both of
    /// its ends hashed to something the list did not contain, so the panel
    /// drew a working control that did nothing at all when tapped -- and the
    /// same silence would have swallowed the contents and links buttons.
    #[test]
    fn every_control_on_a_panel_is_one_the_reader_answers() {
        for chrome in [Chrome::Controls, Chrome::Light] {
            for scale in kobo_ui::TextScale::STEPS {
                let mut reader = reader(40);
                reader.set_scale(scale, &panel());
                reader.set_chrome(chrome, &panel());
                let screen = reader.screen("Pride and Prejudice");
                let layout = screen.layout_with(&panel(), &kobo_ui::Chrome::with_back(true));
                let offered = layout
                    .nodes
                    .iter()
                    .filter_map(|node| node.kind.acts_on())
                    // The runtime owns its own back and overlay-close marks.
                    .filter(|action| !action.is_reserved())
                    .collect::<Vec<_>>();
                assert!(
                    !offered.is_empty(),
                    "{chrome:?} at {scale:?} drew no controls at all"
                );
                for action in offered {
                    let mut reader = reader.clone();
                    assert_ne!(
                        reader.act_on(action, &panel()),
                        Outcome::Elsewhere,
                        "{chrome:?} at {scale:?} draws {action:?}, which the reader does not answer"
                    );
                }
            }
        }
    }

    /// The panel steps the size a notch at a time and says where the reader
    /// has got to. Naming three sizes was one tap to any of them, which is
    /// worth something, but it fixed the range at three and stacked three
    /// full-width boxes down a panel drawn over the page to do it.
    #[test]
    fn the_size_is_stepped_a_notch_at_a_time_and_the_panel_says_where_it_is() {
        let mut reader = reader(40);
        reader.act(action::CONTROLS, &panel());
        assert_eq!(reader.scale(), TextScale::Default);

        let step_up = format!("{}{}", action::SIZE, TextScale::Medium.wire_value());
        let outcome = reader.act(&step_up, &panel());
        assert_eq!(outcome, Outcome::Save);
        assert_eq!(reader.scale(), TextScale::Medium);

        let screen = reader.screen("Pride and Prejudice");
        let overlay = screen.overlay.as_ref().expect("a panel");
        let stepper = overlay
            .nodes
            .iter()
            .find_map(|node| match node {
                kobo_ui::Node::Stepper {
                    label, less, more, ..
                } => Some((label.clone(), less.action, more.action)),
                _ => None,
            })
            .expect("a type size stepper");
        assert_eq!(
            stepper.0,
            format!("Text size  {}%", TextScale::Medium.percent()),
            "the panel did not say the size in force"
        );
        // The ends name the neighbouring sizes rather than a verb, so a tap is
        // a size and the panel keeps no state of its own to know which.
        assert_eq!(
            stepper.1,
            kobo_sdk::action_id(&format!(
                "{}{}",
                action::SIZE,
                TextScale::Default.wire_value()
            ))
        );
        assert_eq!(
            stepper.2,
            kobo_sdk::action_id(&format!(
                "{}{}",
                action::SIZE,
                TextScale::Large.wire_value()
            ))
        );

        // Asking for the size it is already at is not a change to save, and it
        // is not somebody else's action either. That is what the ends do once
        // the reader has reached one end of the range.
        assert_eq!(reader.act(&step_up, &panel()), Outcome::Repaint);
        assert_eq!(
            reader.act("reader-size-nonsense", &panel()),
            Outcome::Elsewhere
        );
    }

    #[test]
    fn a_book_breaks_into_more_than_one_page() {
        let reader = reader(40);
        assert!(
            reader.page_count() > 5,
            "forty long paragraphs fitted in {} pages",
            reader.page_count()
        );
        assert!(!reader.page().is_empty());
    }

    #[test]
    fn a_table_of_words_has_no_heading_row_but_one_of_figures_does() {
        let row = |cells: &[&str]| Block::Row {
            cells: cells.iter().map(|cell| (*cell).to_owned()).collect(),
            header: false,
        };
        let contents = vec![
            row(&["CHAPTER I.", "Down the Rabbit-Hole"]),
            row(&["CHAPTER II.", "The Pool of Tears"]),
        ];
        assert!(!super::names_figures(
            &contents,
            0,
            &["CHAPTER I.".into(), "Down the Rabbit-Hole".into()]
        ));
        let results = vec![row(&["Model", "Score"]), row(&["1", "0.93"])];
        assert!(super::names_figures(
            &results,
            0,
            &["Model".into(), "Score".into()]
        ));
    }

    #[test]
    fn the_margins_between_two_paragraphs_collapse_to_the_larger() {
        let spaced = kobo_ui::ParagraphPresentation {
            margin_before_em: 25,
            margin_after_em: 25,
            ..kobo_ui::ParagraphPresentation::default()
        };
        let previous = Piece {
            block: 0,
            text: "One.".into(),
            kind: Kind::Body,
            spans: Vec::new(),
            formulae: Vec::new(),
            presentation: spaced,
            source_offset: None,
            row: None,
            plate_mm: None,
            right_leaf: None,
        };
        let next = super::collapsed_after(Some(&previous), spaced);
        assert_eq!(next.margin_before_em, 0, "a quarter em, not half of one");
        assert_eq!(next.margin_after_em, 25);
        let wider = kobo_ui::ParagraphPresentation {
            margin_before_em: 100,
            ..spaced
        };
        assert_eq!(
            super::collapsed_after(Some(&previous), wider).margin_before_em,
            75
        );
        assert_eq!(super::collapsed_after(None, spaced).margin_before_em, 25);
    }

    #[test]
    fn a_heading_row_the_book_marked_is_kept_over_a_table_of_words() {
        // A table of words is not given a heading row by inference, but one
        // the book marked keeps it: repeated at the top of every page the
        // table spills onto.
        let mut blocks = vec![Block::Row {
            cells: vec!["Name".into(), "Role".into()],
            header: true,
        }];
        for index in 0..120 {
            blocks.push(Block::Row {
                cells: vec![format!("Person {index}"), "Somebody".into()],
                header: false,
            });
        }
        let document = Document {
            title: None,
            author: None,
            blocks,
            truncated: false,
            ..Document::default()
        };
        let reader = Reader::open(document, Memory::default(), &panel());
        assert!(reader.pages.len() > 1, "the table has to spill");
        let top = &reader.pages[1][0];
        assert_eq!(top.kind, Kind::Row { header: true });
        assert_eq!(
            top.block, 0,
            "the continuation does not repeat the heading row"
        );
    }

    #[test]
    fn a_line_broken_after_a_hyphen_comes_back_without_a_space() {
        let text = "the pleasure of making a daisy-chain would be worth";
        let lines = vec![
            "the pleasure of making a daisy-".to_owned(),
            "chain would be worth".to_owned(),
        ];
        let offsets = super::line_offsets(text, &lines);
        assert_eq!(
            super::rejoined(text, &lines, offsets.as_deref(), 0, 2),
            text
        );
        assert_eq!(
            super::rejoined(text, &lines, offsets.as_deref(), 1, 2),
            "chain would be worth"
        );
    }

    #[test]
    fn lines_that_did_not_come_from_the_text_are_still_joined() {
        let lines = vec!["one".to_owned(), "two".to_owned()];
        let offsets = super::line_offsets("something else", &lines);
        assert!(offsets.is_none());
        assert_eq!(
            super::rejoined("something else", &lines, offsets.as_deref(), 0, 2),
            "one two"
        );
    }

    #[test]
    fn every_block_lands_on_exactly_one_stretch_of_pages() {
        // Nothing may be dropped and nothing repeated: a book missing a
        // paragraph reads as a book, which is why this is asserted rather
        // than eyeballed.
        let document = book(30);
        let reader = Reader::open(document.clone(), Memory::default(), &panel());
        let mut seen: Vec<Locator> = Vec::new();
        for page in 0..reader.page_count() {
            let mut at = reader.clone();
            at.page = page;
            for piece in at.page() {
                if seen.last() != Some(&piece.block) {
                    assert!(
                        !seen.contains(&piece.block),
                        "block {} came back after another block",
                        piece.block
                    );
                    seen.push(piece.block);
                }
            }
        }
        let expected: Vec<Locator> = (0..u32::try_from(document.blocks.len()).unwrap()).collect();
        assert_eq!(seen, expected, "a block was lost or reordered");
    }

    #[test]
    fn making_the_type_larger_keeps_the_reader_where_they_were() {
        // The whole reason a position is a block index. If this ever fails,
        // every reader loses their place the first time they touch A+.
        let mut reader = reader(60);
        for _ in 0..7 {
            reader.forward();
        }
        let before = reader.page().first().unwrap().block;
        let pages_before = reader.page_count();

        assert!(reader.larger(&panel()));
        assert!(
            reader.page().iter().any(|piece| piece.block == before),
            "the reader was moved off the words they were on by a change of type size"
        );
        assert!(
            reader.page_count() > pages_before,
            "larger type did not make more pages: {} then {}",
            pages_before,
            reader.page_count()
        );

        assert!(reader.smaller(&panel()));
        assert!(reader.page().iter().any(|piece| piece.block == before));
        assert_eq!(reader.page_count(), pages_before);
    }

    #[test]
    fn the_type_size_stops_at_both_ends_rather_than_wrapping() {
        let mut reader = reader(10);
        // Walked from the middle to the top and back to the bottom, so that
        // both ends are found by stepping rather than by naming them.
        let above = TextScale::STEPS.len() - TextScale::Default.step() - 1;
        for step in 0..above {
            assert!(reader.larger(&panel()), "no size above step {step}");
        }
        assert!(
            !reader.larger(&panel()),
            "there was a size above the largest"
        );
        assert_eq!(reader.scale(), TextScale::Largest);
        for step in 0..TextScale::STEPS.len() - 1 {
            assert!(reader.smaller(&panel()), "no size below step {step}");
        }
        assert!(
            !reader.smaller(&panel()),
            "there was a size below the smallest"
        );
        assert_eq!(reader.scale(), TextScale::Smallest);
    }

    #[test]
    fn showing_the_controls_takes_no_room_off_the_page() {
        // The controls used to be a bar under the book, which meant opening
        // them repaginated it: the words moved, and asking for the type size
        // looked like turning a page. They are a panel over the book now, so
        // the page is exactly as it was and a change of size can be judged
        // against the words that were already there.
        let mut reader = reader(60);
        for _ in 0..4 {
            reader.forward();
        }
        let before = reader.page().to_vec();
        let pages_before = reader.page_count();
        reader.set_chrome(Chrome::Controls, &panel());
        assert_eq!(reader.page_count(), pages_before);
        assert_eq!(reader.page(), before.as_slice());
    }

    #[test]
    fn a_bookmark_is_still_on_the_same_words_at_another_type_size() {
        let mut reader = reader(60);
        for _ in 0..6 {
            reader.forward();
        }
        assert!(reader.toggle_bookmark());
        assert!(reader.is_bookmarked());
        let marked = reader.page().first().unwrap().block;

        reader.larger(&panel());
        assert!(
            reader.is_bookmarked(),
            "the bookmark came off when the type changed"
        );
        assert!(reader.page().iter().any(|piece| piece.block == marked));

        assert!(!reader.toggle_bookmark());
        assert!(!reader.is_bookmarked());
    }

    #[test]
    fn a_highlight_sets_its_paragraph_narrower_and_still_holds_the_place() {
        let mut reader = reader(60);
        for _ in 0..5 {
            reader.forward();
        }
        let top = reader.page().first().unwrap().block;
        let target = reader.markable().last().expect("something to mark").0;

        assert!(reader.toggle_highlight(target, &panel()));
        assert!(
            reader.page().iter().any(|piece| piece.block == top),
            "marking a paragraph moved the reader off their words"
        );
        assert_eq!(
            reader.highlights().first().map(|(block, _)| *block),
            Some(target)
        );

        assert!(!reader.toggle_highlight(target, &panel()));
        assert!(reader.highlights().is_empty());
    }

    #[test]
    fn a_marked_paragraph_is_drawn_as_a_quote() {
        let mut reader = reader(20);
        let target = reader.markable().last().expect("something to mark").0;
        reader.toggle_highlight(target, &panel());
        let at = reader.page_holding(target);
        let mut showing = reader.clone();
        showing.page = at;
        assert!(
            showing
                .page()
                .iter()
                .any(|piece| piece.block == target && piece.kind == Kind::Marked),
            "the marked paragraph is set like every other one"
        );
    }

    #[test]
    fn tapping_a_mark_goes_to_it_and_puts_the_list_away() {
        let mut reader = reader(80);
        for _ in 0..12 {
            reader.forward();
        }
        let target = reader.markable().first().expect("something to mark").0;
        reader.toggle_highlight(target, &panel());
        for _ in 0..20 {
            reader.forward();
        }
        reader.set_chrome(Chrome::Highlights, &panel());

        let outcome = reader.act(&format!("{}{target}", action::GO), &panel());
        assert_eq!(outcome, Outcome::Save);
        assert_eq!(reader.chrome(), Chrome::Hidden);
        assert!(
            reader.page().iter().any(|piece| piece.block == target),
            "going to a mark did not land on it"
        );
    }

    #[test]
    fn the_reading_screen_carries_no_bar_or_panel_at_the_foot() {
        // A book, the reader's hands, and the muted place. No bar and no
        // panel: the controls are a deliberate step away from that, not the
        // resting state, and the place rides on the page turns rather than in
        // a bar of its own.
        let mut reader = reader(20);
        let bare = reader.screen("Pride and Prejudice");
        assert!(bare.nav_bar.is_none(), "the plain reading page had a bar");
        assert!(bare.overlay.is_none(), "the plain reading page had a panel");
        reader.set_chrome(Chrome::Controls, &panel());
        let asked = reader.screen("Pride and Prejudice");
        assert!(
            asked.nav_bar.is_none(),
            "the controls took room off the page"
        );
        assert!(asked.overlay.is_some(), "the controls did not open");
    }

    #[test]
    fn a_turn_at_a_partial_books_end_keeps_the_download_or_truncation_warning() {
        let mut document = book(20);
        document.is_epub = true;
        document.truncated = true;
        let mut reader = Reader::open(document, Memory::default(), &panel());
        while reader.forward() {}
        for pending in [true, false] {
            reader.expect_more(pending);
            let before = reader.screen("Book");
            assert_eq!(banners(&before).len(), 1);
            assert_eq!(reader.act(action::FORWARD, &panel()), Outcome::Repaint);
            assert_eq!(reader.screen("Book"), before);
        }
    }

    #[test]
    fn a_chunk_still_on_its_way_is_said_at_the_foot_rather_than_stalling() {
        // A truncated copy ends in a page and then nothing, which reads as the
        // end of the book. When the rest is still downloading, the foot says
        // so, rather than letting the last page look like the ending or the
        // page turn stall in silence.
        let mut reader = Reader::open(
            Document {
                title: None,
                author: None,
                blocks: (0..40)
                    .map(|index| Block::Paragraph(format!("Paragraph {index}.")))
                    .collect(),
                truncated: true,
                ..Document::default()
            },
            Memory::default(),
            &panel(),
        );
        while reader.forward() {}
        reader.expect_more(true);
        let waiting = texts(&reader.screen("A Book"));
        assert!(
            waiting
                .iter()
                .any(|text| text.contains("still downloading")),
            "the foot did not say the next part was coming: {waiting:?}"
        );
        assert!(
            !waiting
                .iter()
                .any(|text| text.contains("This copy is incomplete")),
            "the last-page banner claimed the end while more was on its way"
        );
        // Once nothing more is expected, the truncation is the honest thing to
        // say on the last page.
        reader.expect_more(false);
        let stalled = texts(&reader.screen("A Book"));
        assert!(
            stalled
                .iter()
                .any(|text| text.contains("This copy is incomplete")),
            "a genuinely cut copy did not say so: {stalled:?}"
        );
    }

    #[test]
    fn the_front_light_moves_in_steps_and_stops_at_both_ends() {
        let mut reader = reader(4);
        assert_eq!(reader.light(), None, "a light level was invented");
        assert_eq!(reader.act(action::BRIGHTER, &panel()), Outcome::Light(10));
        for _ in 0..20 {
            reader.brighter();
        }
        assert_eq!(reader.light(), Some(100));
        for _ in 0..20 {
            reader.dimmer();
        }
        assert_eq!(reader.light(), Some(0), "off is a setting, not an absence");
    }

    #[test]
    fn a_memory_survives_being_written_and_read() {
        let mut reader = reader(60);
        for _ in 0..9 {
            reader.forward();
        }
        reader.toggle_bookmark();
        let target = reader.markable().first().unwrap().0;
        reader.toggle_highlight(target, &panel());
        for _ in 0..4 {
            reader.larger(&panel());
        }
        reader.brighter();

        let kept = Memory::decode(&reader.memory().encode());
        assert_eq!(&kept, reader.memory());

        // And reopening lands on the same words, which is what all of it is for.
        let reopened = Reader::open(book(60), kept, &panel());
        assert_eq!(
            reopened.page().first().unwrap().block,
            reader.page().first().unwrap().block
        );
        assert_eq!(reopened.scale(), TextScale::ExtraLarge);
        assert!(reopened.is_bookmarked());
    }

    /// Every word a screen puts on the panel, in order.
    fn texts(screen: &kobo_ui::Screen) -> Vec<String> {
        fn walk(nodes: &[kobo_ui::Node], out: &mut Vec<String>) {
            for node in nodes {
                match node {
                    kobo_ui::Node::Heading { text, .. }
                    | kobo_ui::Node::Text { text, .. }
                    | kobo_ui::Node::Secondary { text, .. }
                    | kobo_ui::Node::Quote { text, .. }
                    | kobo_ui::Node::Banner { text, .. } => out.push(text.clone()),
                    kobo_ui::Node::Button { label, .. } => out.push(label.clone()),
                    kobo_ui::Node::Section { title, .. } => out.push(title.clone()),
                    kobo_ui::Node::Rows { rows, .. } => {
                        for row in rows {
                            out.push(row.title.clone());
                            out.extend(row.trailing.iter().cloned());
                        }
                    }
                    kobo_ui::Node::Card { children, .. } => walk(children, out),
                    _ => {}
                }
            }
        }
        let mut out = Vec::new();
        walk(&screen.nodes, &mut out);
        out
    }

    /// The action names a screen offers, buttons and bar alike.
    fn named_actions(screen: &kobo_ui::Screen) -> Vec<String> {
        // Names are hashed into identifiers on the way in, so the only way to
        // ask which action a row carries is to hash the name being looked for
        // and compare. Candidates are enumerated rather than guessed.
        let mut candidates: Vec<String> = vec![
            action::FORWARD.into(),
            action::BACK.into(),
            action::CONTROLS.into(),
            action::CLOSE.into(),
            action::LARGER.into(),
            action::SMALLER.into(),
            action::BRIGHTER.into(),
            action::DIMMER.into(),
            action::BOOKMARK.into(),
            action::HIGHLIGHTS.into(),
            action::MARKING.into(),
        ];
        for block in 0..200u32 {
            candidates.push(format!("{}{block}", action::MARK));
            candidates.push(format!("{}{block}", action::GO));
            candidates.push(format!("{}{block}", action::PLACE));
        }
        let mut present = Vec::new();
        for name in candidates {
            let wanted = kobo_sdk::action_id(&name);
            let on_bar = screen
                .nav_bar
                .as_ref()
                .is_some_and(|bar| bar.destinations.iter().any(|item| item.action == wanted));
            if on_bar || screen.nodes.iter().any(|node| holds(node, wanted)) {
                present.push(name);
            }
        }
        present
    }

    fn holds(node: &kobo_ui::Node, wanted: kobo_ui::ActionId) -> bool {
        match node {
            kobo_ui::Node::Button { action, .. } => *action == wanted,
            kobo_ui::Node::Rows { rows, .. } => rows.iter().any(|row| row.action == wanted),
            kobo_ui::Node::Card { children, .. } => {
                children.iter().any(|child| holds(child, wanted))
            }
            _ => false,
        }
    }

    #[test]
    fn a_paragraph_can_be_picked_off_a_list_because_a_finger_cannot_select_text() {
        let mut reader = reader(60);
        for _ in 0..3 {
            reader.forward();
        }
        assert_eq!(reader.act(action::HIGHLIGHTS, &panel()), Outcome::Repaint);
        assert_eq!(reader.act(action::MARKING, &panel()), Outcome::Repaint);
        // Read after the controls are up, because they take room off the page
        // and so change which paragraphs are on it. The list has to be of the
        // page the reader is actually looking at.
        let choices = reader.markable();
        assert!(!choices.is_empty(), "nothing on the page could be marked");
        let picker = reader.screen("Pride and Prejudice");
        let rows = named_actions(&picker);
        for (block, _) in &choices {
            assert!(
                rows.contains(&format!("{}{block}", action::MARK)),
                "paragraph {block} was on the page but not on the list"
            );
        }

        let target = choices.first().unwrap().0;
        assert_eq!(
            reader.act(&format!("{}{target}", action::MARK), &panel()),
            Outcome::Save
        );
        assert_eq!(
            reader.highlights().first().map(|(block, _)| *block),
            Some(target)
        );

        // And the list says so, so somebody can see what they have done
        // without going back to the page.
        let ticked = reader.screen("Pride and Prejudice");
        assert!(
            texts(&ticked).iter().any(|line| line == "Marked"),
            "the marked paragraph was not shown as marked"
        );

        // And tapping it again takes the mark off, from the same row.
        assert_eq!(
            reader.act(&format!("{}{target}", action::MARK), &panel()),
            Outcome::Save
        );
        assert!(
            reader.highlights().is_empty(),
            "the mark could not be undone"
        );
    }

    #[test]
    fn the_notes_screen_keeps_passages_and_places_apart() {
        let mut reader = reader(60);
        for _ in 0..4 {
            reader.forward();
        }
        reader.toggle_bookmark();
        let marked = reader.markable().first().unwrap().0;
        reader.toggle_highlight(marked, &panel());

        reader.act(action::HIGHLIGHTS, &panel());
        let screen = reader.screen("Pride and Prejudice");
        let lines = texts(&screen);
        assert!(
            lines.iter().any(|line| line == "Marked passages"),
            "no heading for passages: {lines:?}"
        );
        assert!(
            lines.iter().any(|line| line == "Bookmarks"),
            "no heading for bookmarks: {lines:?}"
        );

        // Both are a way back into the book.
        let rows = named_actions(&screen);
        assert!(rows.iter().any(|name| name.starts_with(action::GO)));
    }

    #[test]
    fn an_empty_notes_screen_offers_no_way_to_mark_nothing() {
        // With no page under it there is nothing markable, and a button that
        // leads to an empty list is a dead end somebody has to back out of.
        let mut reader = Reader::open(
            Document {
                title: None,
                author: None,
                blocks: Vec::new(),
                truncated: false,
                ..Document::default()
            },
            Memory::default(),
            &panel(),
        );
        reader.act(action::HIGHLIGHTS, &panel());
        let rows = named_actions(&reader.screen("Nothing"));
        assert!(!rows.iter().any(|name| name == action::MARKING));
    }

    #[test]
    fn every_control_the_reader_offers_reaches_the_panel() {
        // A bar is clamped to what the panel can physically carry and the rest
        // is dropped without a word, so a control that is declared is not
        // necessarily a control that exists. This is the check that the two
        // are the same number on every screen the reader draws.
        let mut reader = reader(60);
        reader.forward();
        let marked = reader.markable().first().unwrap().0;
        reader.toggle_highlight(marked, &panel());
        reader.toggle_bookmark();

        for chrome in [
            Chrome::Hidden,
            Chrome::Controls,
            Chrome::Highlights,
            Chrome::Marking,
        ] {
            reader.set_chrome(chrome, &panel());
            let screen = reader.screen("Pride and Prejudice");
            let Some(bar) = &screen.nav_bar else {
                continue;
            };
            assert_eq!(
                bar.visible(&panel()).len(),
                bar.destinations.len(),
                "{chrome:?} declared {} controls and the panel shows {}",
                bar.destinations.len(),
                bar.visible(&panel()).len()
            );
        }
    }

    #[test]
    fn holding_a_finger_on_the_page_asks_to_mark_a_paragraph() {
        // A hold is what marks a passage in every reader anyone has used, and
        // this one had no gesture for it at all: the only way in was three
        // taps through a panel, which is not something a reader does mid
        // sentence.
        let mut reader = reader(60);
        let screen = reader.screen("Pride and Prejudice");
        assert_eq!(screen.hold, Some(kobo_sdk::action_id(action::MARKING)));
        assert_eq!(
            reader.act(action::MARKING, &panel()),
            Outcome::Repaint,
            "the hold reached nothing"
        );
        assert_eq!(reader.chrome(), Chrome::Marking);
    }

    /// A heading is a promise that a section follows it. Left alone at the
    /// foot of a page it breaks the promise, and the reader turns over to find
    /// out what the heading was for.
    #[test]
    fn a_heading_is_never_left_alone_at_the_foot_of_a_page() {
        // Enough prose to fill several pages, with a heading dropped in at
        // every point where one could land badly. One of these is guaranteed
        // to fall at the bottom of a page without the rule.
        let mut blocks = Vec::new();
        for section in 0..12 {
            blocks.push(Block::Heading {
                level: 2,
                text: format!("Section {section}"),
            });
            for paragraph in 0..3 {
                blocks.push(Block::Paragraph(format!(
                    "Section {section} paragraph {paragraph}. {}",
                    "The quick brown fox jumps over the lazy dog. ".repeat(4)
                )));
            }
            // Varying the run length walks the heading through every offset
            // in the page, so this does not depend on one lucky arrangement.
            for filler in 0..section {
                blocks.push(Block::Paragraph(format!(
                    "Filler {filler}. {}",
                    "Words to take up a line or two of the page. ".repeat(2)
                )));
            }
        }
        let count = blocks.len();
        let reader = Reader::open(
            Document {
                title: None,
                author: None,
                blocks,
                truncated: false,
                ..Document::default()
            },
            Memory::default(),
            &panel(),
        );

        let pages = reader.page_count();
        assert!(pages > 4, "the test did not make enough pages: {pages}");
        let mut checked = 0;
        for number in 0..pages {
            let Some(last) = reader.pages[number].last() else {
                continue;
            };
            if !matches!(last.kind, Kind::Heading(_)) {
                continue;
            }
            // The only heading allowed to end a page is one that ends the
            // book, because nothing follows it to be stranded from.
            assert_eq!(
                index_of(last.block),
                count - 1,
                "page {number} ends with a heading and the section starts overleaf"
            );
            checked += 1;
        }
        assert!(
            checked <= 1,
            "more than one heading ended a page, so the rule is not being applied"
        );
    }

    /// The rule must not do its job by emptying pages instead.
    #[test]
    fn keeping_a_heading_with_its_section_does_not_leave_a_blank_page() {
        let mut blocks = Vec::new();
        for section in 0..8 {
            blocks.push(Block::Heading {
                level: 2,
                text: format!("Section {section}"),
            });
            blocks.push(Block::Paragraph(
                "The quick brown fox jumps over the lazy dog. ".repeat(6),
            ));
        }
        let reader = Reader::open(
            Document {
                title: None,
                author: None,
                blocks,
                truncated: false,
                ..Document::default()
            },
            Memory::default(),
            &panel(),
        );
        for number in 0..reader.page_count() {
            assert!(
                !reader.pages[number].is_empty(),
                "page {number} came out blank"
            );
        }
    }

    #[test]
    fn a_page_with_nothing_to_mark_asks_for_no_hold() {
        // A gesture that can only ever answer "there is nothing here" is worse
        // than no gesture: it teaches the reader the panel ignores them.
        let reader = Reader::open(
            Document {
                title: None,
                author: None,
                blocks: vec![Block::Rule],
                truncated: false,
                ..Document::default()
            },
            Memory::default(),
            &panel(),
        );
        assert!(reader.markable().is_empty());
        assert_eq!(reader.screen("Nothing").hold, None);
    }

    #[test]
    fn the_marked_passages_can_be_reached_from_the_book() {
        // The defect this covers: the reading bar declared six controls, the
        // panel carries five, and the one dropped was the way to the notes.
        let mut reader = reader(60);
        reader.set_chrome(Chrome::Controls, &panel());
        let screen = reader.screen("Pride and Prejudice");
        let overlay = screen.overlay.as_ref().expect("a panel");
        assert!(
            overlay.nodes.iter().any(|node| match node {
                kobo_ui::Node::Grid { cells, .. } => cells
                    .iter()
                    .any(|cell| cell.action == kobo_sdk::action_id(action::HIGHLIGHTS)),
                _ => false,
            }),
            "there is no way from the book to the marks"
        );
    }

    #[test]
    fn a_book_that_arrived_cut_short_says_so_instead_of_ending() {
        let mut document = book(20);
        document.truncated = true;
        let mut reader = Reader::open(document, Memory::default(), &panel());

        // Not on the way there: a warning on every page is a warning nobody
        // reads by the time it matters.
        assert!(
            !texts(&reader.screen("Cut"))
                .iter()
                .any(|line| line.contains("The rest of the book is missing")),
            "the warning was shown before the end"
        );

        while reader.forward() {}
        assert!(
            texts(&reader.screen("Cut"))
                .iter()
                .any(|line| line.contains("The rest of the book is missing")),
            "a cut book ended in silence, which reads as the end"
        );
    }

    #[test]
    fn a_whole_book_ends_without_a_warning() {
        let mut reader = reader(20);
        while reader.forward() {}
        assert!(!texts(&reader.screen("Whole"))
            .iter()
            .any(|line| line.contains("The rest of the book is missing")));
    }

    #[test]
    fn a_damaged_memory_costs_a_field_rather_than_the_book() {
        // A record that cannot be read at all means reopening at page one,
        // which is the failure this format exists to avoid.
        let kept = Memory::decode(b"at 42\nnonsense\nscale banana\nmark 7\nlight \nhigh 9\n");
        assert_eq!(kept.at, 42);
        assert_eq!(kept.scale, TextScale::Default);
        assert_eq!(kept.light, None);
        assert!(kept.bookmarks.contains(&7));
        assert!(kept.highlights.contains(&9));
    }

    #[test]
    fn a_book_closed_on_a_page_that_opens_partway_through_a_paragraph_reopens_on_that_page() {
        let mut reader = Reader::open(book(40), Memory::default(), &panel());
        while reader
            .page()
            .first()
            .and_then(|piece| piece.source_offset)
            .unwrap_or(0)
            == 0
        {
            assert!(
                reader.forward(),
                "no page of the book opens partway through a paragraph"
            );
        }
        let left = reader.page_number();
        let kept = Memory::decode(&reader.memory().encode());
        assert!(
            kept.within > 0,
            "the place inside the paragraph was not kept"
        );
        let reopened = Reader::open(book(40), kept, &panel());
        assert_eq!(
            reopened.page_number(),
            left,
            "the book came back on the page its paragraph started on"
        );
    }

    #[test]
    fn a_position_past_the_end_lands_near_it_rather_than_at_the_beginning() {
        // A shorter edition of the same book. Sending the reader back to
        // page one would be the one thing they cannot undo.
        let memory = Memory {
            at: 5_000,
            ..Memory::default()
        };
        let reader = Reader::open(book(20), memory, &panel());
        assert_eq!(
            reader.page_number(),
            reader.page_count(),
            "a position past the end did not land on the last page"
        );
    }

    #[test]
    fn a_paragraph_taller_than_the_page_still_gets_drawn() {
        // Not hypothetical: a Gutenberg text with no blank lines in a section
        // arrives as one enormous block, and looping forever on it would hang
        // the application at the moment the book opened.
        let giant = "word ".repeat(20_000);
        let document = Document {
            title: None,
            author: None,
            blocks: vec![Block::Paragraph(giant)],
            truncated: false,
            ..Document::default()
        };
        let reader = Reader::open(document, Memory::default(), &panel());
        assert!(reader.page_count() > 1);
        assert!(!reader.page().is_empty());
    }

    #[test]
    fn an_empty_document_opens_rather_than_panicking() {
        let document = Document {
            title: None,
            author: None,
            blocks: Vec::new(),
            truncated: false,
            ..Document::default()
        };
        let mut reader = Reader::open(document, Memory::default(), &panel());
        assert_eq!(reader.page_count(), 0);
        assert!(reader.page().is_empty());
        assert!(!reader.forward());
        assert!(!reader.backward());
        assert!(reader.markable().is_empty());
        let _ = reader.screen("Nothing");
    }

    #[test]
    fn an_opening_is_cut_at_a_word_and_marked_as_cut() {
        let long = first_words(
            "It is a truth universally acknowledged, that a single man in possession of a good \
             fortune, must be in want of a wife.",
        );
        assert!(long.ends_with('\u{2026}'));
        assert!(long.chars().count() <= 61);
        assert!(
            !long.contains("acknowledge\u{2026}"),
            "cut mid-word: {long}"
        );

        // Nothing to cut at is not a reason to fail.
        let unbroken = first_words(&"x".repeat(200));
        assert!(unbroken.ends_with('\u{2026}'));

        // Short enough is left exactly alone.
        assert_eq!(first_words("  Chapter I  "), "Chapter I");
    }

    #[test]
    fn an_action_that_is_not_the_readers_is_left_for_the_application() {
        let mut reader = reader(4);
        assert_eq!(
            reader.act("gutenbird-library", &panel()),
            Outcome::Elsewhere
        );
        assert_eq!(
            reader.act("reader-mark-notanumber", &panel()),
            Outcome::Elsewhere
        );
    }

    #[test]
    fn a_targets_block_is_read_back_off_its_action_name() {
        assert_eq!(target_of("reader-mark-17"), Some(17));
        assert_eq!(target_of("reader-go-17"), Some(17));
        assert_eq!(target_of("reader-link-17"), Some(17));
        assert_eq!(target_of("reader-forward"), None);
        assert_eq!(target_of("reader-go--3"), None);
    }

    #[test]
    fn search_returns_bounded_logical_locations_without_markup() {
        let document = Document {
            blocks: vec![
                Block::Paragraph("A paper lantern at the beginning.".into()),
                Block::Picture {
                    name: "lantern.png".into(),
                    alt: "paper lantern".into(),
                    illustration: true,
                },
                Block::Paragraph("The PAPER LANTERN at the end.".into()),
            ],
            ..Document::default()
        };
        let reader = Reader::open(document, Memory::default(), &panel());
        let hits = reader.search("paper lantern", 1);
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].at, 0);
        assert!(!hits[0].excerpt.contains('<'));
        assert!(reader.search("paper lantern", 0).is_empty());
    }

    /// Twenty chapters under the same two-word heading, each long enough that
    /// no two of them share a page.
    fn followed() -> Reader {
        let blocks = (0..20)
            .flat_map(|n| {
                let long = "The path goes on by the water and past the mill. ".repeat(30);
                [
                    Block::Heading {
                        level: 2,
                        text: "The mill".into(),
                    },
                    Block::Paragraph(format!(
                        "In chapter {n} the keeper wrote[{n}] of a boat that came by. {long}"
                    )),
                ]
            })
            .collect();
        let document = Document {
            blocks,
            ..Document::default()
        };
        Reader::open(document, Memory::default(), &panel())
    }

    #[test]
    fn words_that_go_on_differently_still_turn_to_the_page_they_begin_on() {
        let mut reader = followed();
        // The screen being followed has no note mark in the sentence.
        let words = "In chapter 9 the keeper wrote of a boat that came by. The path goes on";
        assert_eq!(reader.turn_to_words(words, 0, &panel()), Some(true));
        assert_eq!(reader.page, reader.page_holding_place(19, 0));
        assert_eq!(reader.turn_to_words(words, 0, &panel()), Some(false));
        assert_eq!(
            reader.turn_to_words("Nobody wrote this down here", 0, &panel()),
            None
        );
        assert_eq!(reader.page, reader.page_holding_place(19, 0));
    }

    #[test]
    fn a_heading_used_again_and_again_is_the_one_nearest_the_place_being_read() {
        let mut reader = followed();
        assert_eq!(reader.turn_to_words("The mill", 24, &panel()), Some(true));
        let page = reader.page;
        assert_eq!(reader.turn_to_words("The mill", 38, &panel()), Some(true));
        assert!(reader.page > page);
    }

    #[test]
    fn a_search_result_shows_the_words_that_were_searched_for() {
        let filler = "word ".repeat(80);
        let document = Document {
            blocks: vec![Block::Paragraph(format!(
                "{filler}the paper lantern was lit{filler}"
            ))],
            ..Document::default()
        };
        let reader = Reader::open(document, Memory::default(), &panel());
        let hits = reader.search("PAPER LANTERN", 4);
        assert_eq!(hits.len(), 1);
        // The match is deep inside the block, so an excerpt taken from the
        // start of the paragraph would not contain it.
        assert!(
            hits[0].excerpt.to_lowercase().contains("paper lantern"),
            "excerpt was {:?}",
            hits[0].excerpt
        );
        let offset = usize::try_from(hits[0].offset).expect("an offset");
        assert_eq!(offset, filler.len() + "the ".len());
    }

    #[test]
    fn a_search_offset_names_the_matched_words_exactly() {
        let document = Document {
            blocks: vec![Block::Paragraph("A Café au lait, please.".into())],
            ..Document::default()
        };
        let reader = Reader::open(document, Memory::default(), &panel());
        let hits = reader.search("café", 4);
        assert_eq!(hits.len(), 1);
        let at = usize::try_from(hits[0].offset).expect("an offset");
        let text = "A Café au lait, please.";
        assert_eq!(&text[at..at + "Café".len()], "Café");
    }

    #[test]
    fn greek_search_matches_both_forms_of_sigma_at_the_original_byte_offsets() {
        let document = Document {
            blocks: vec![
                Block::Paragraph("→ ΚΟΣΜΟΣ".into()),
                Block::Paragraph("→ κοσμος".into()),
            ],
            ..Document::default()
        };
        let reader = Reader::open(document, Memory::default(), &panel());
        for query in ["ΚΟΣΜΟΣ", "κοσμος", "κοσμοσ"] {
            let hits = reader.search(query, 4);
            assert_eq!(hits.len(), 2, "{query}");
            for hit in hits {
                assert_eq!(hit.offset, 4);
                assert_eq!(hit.length, 12);
            }
        }
    }

    #[test]
    fn a_query_longer_than_its_bound_is_refused_rather_than_walked() {
        let document = Document {
            blocks: vec![Block::Paragraph("Short.".into())],
            ..Document::default()
        };
        let reader = Reader::open(document, Memory::default(), &panel());
        let query = "a".repeat(MAX_SEARCH_QUERY_BYTES + 1);
        assert!(reader.search(&query, 8).is_empty());
    }

    #[test]
    fn a_stale_annotation_offset_inside_a_character_still_draws() {
        // The stored range names byte 2, which is inside the 'é' of "café"
        // once the edition behind it has changed. A span cut there is refused
        // by the wire encoding, so it must never reach one.
        let document = Document {
            blocks: vec![Block::Paragraph("café au lait".into())],
            ..Document::default()
        };
        let memory = Memory::decode(b"ann 1 0 2 0 7 \nnext-ann 2\n");
        assert_eq!(memory.annotations.len(), 1);
        let reader = Reader::open(document, memory, &panel());
        let screen = reader.screen("Book");
        let (text, spans) = screen
            .nodes
            .iter()
            .find_map(|node| match node {
                kobo_sdk::Node::RichText { text, spans, .. } => Some((text, spans)),
                _ => None,
            })
            .unwrap();
        assert!(!spans.is_empty());
        for span in spans {
            assert!(text.is_char_boundary(span.start), "start {}", span.start);
            assert!(text.is_char_boundary(span.end), "end {}", span.end);
        }
    }

    #[test]
    fn a_reversed_stored_annotation_is_dropped_rather_than_kept() {
        let memory = Memory::decode(b"ann 1 0 9 0 3 \nnext-ann 2\n");
        assert!(memory.annotations.is_empty());
    }

    #[test]
    fn a_memory_naming_a_stale_next_identity_still_creates_new_annotations() {
        let document = Document {
            blocks: vec![Block::Paragraph("The words of the book.".into())],
            ..Document::default()
        };
        // `next-ann` names an identity an annotation already holds, which is
        // what a truncated or hand-edited memory file looks like.
        let memory = Memory::decode(b"ann 7 0 0 0 3 \nnext-ann 1\n");
        assert_eq!(memory.next_annotation_id, 8);
        let mut reader = Reader::open(document, memory, &panel());
        let id = reader
            .annotate(
                TextRange {
                    start: TextPosition {
                        block: 0,
                        offset: 4,
                    },
                    end: TextPosition {
                        block: 0,
                        offset: 9,
                    },
                },
                None,
                &panel(),
            )
            .expect("a new annotation");
        assert_ne!(id, 7);
        assert_eq!(reader.annotations().len(), 2);
    }

    #[test]
    fn range_annotations_keep_exact_unicode_words_across_repagination_and_restart() {
        let combined = "Cafe\u{301}";
        let document = Document {
            blocks: vec![Block::Paragraph(format!(
                "{combined} and tea by the window."
            ))],
            ..Document::default()
        };
        let mut reader = Reader::open(document.clone(), Memory::default(), &panel());
        let range = TextRange {
            start: TextPosition {
                block: 0,
                offset: 0,
            },
            end: TextPosition {
                block: 0,
                offset: u32::try_from(combined.len()).expect("short fixture"),
            },
        };
        let id = reader
            .annotate(range, Some("Remember the accent ☕"), &panel())
            .expect("annotation");
        assert_eq!(reader.text_in(range).as_deref(), Some(combined));
        reader.set_scale(TextScale::ExtraLarge, &panel());
        assert_eq!(reader.annotations()[0].range, range);

        let encoded = reader.memory().encode();
        let reopened = Reader::open(document, Memory::decode(&encoded), &panel());
        let annotation = reopened.annotations()[0];
        assert_eq!(annotation.id, id);
        assert_eq!(annotation.range, range);
        assert_eq!(annotation.note.as_deref(), Some("Remember the accent ☕"));
        assert_eq!(
            reopened.text_in(annotation.range).as_deref(),
            Some(combined)
        );
    }

    #[test]
    fn annotation_operations_are_idempotent_and_note_edits_cannot_move_the_range() {
        let document = Document {
            blocks: vec![Block::Paragraph("one two three".into())],
            ..Document::default()
        };
        let mut reader = Reader::open(document, Memory::default(), &panel());
        let range = TextRange {
            start: TextPosition {
                block: 0,
                offset: 4,
            },
            end: TextPosition {
                block: 0,
                offset: 7,
            },
        };
        reader
            .create_annotation(42, range, None, &panel())
            .expect("first delivery");
        reader
            .create_annotation(42, range, Some("duplicate"), &panel())
            .expect("duplicate delivery");
        assert_eq!(reader.annotations().len(), 1);
        assert_eq!(reader.annotations()[0].note, None);
        reader
            .edit_annotation_note(42, Some("my note"))
            .expect("edit note");
        assert_eq!(reader.annotations()[0].range, range);
        assert_eq!(reader.annotations()[0].note.as_deref(), Some("my note"));
        assert_eq!(
            reader
                .remove_annotation(42, &panel())
                .expect("remove")
                .range,
            range
        );
        assert!(reader.annotations().is_empty());
    }

    #[test]
    fn a_range_highlight_marks_only_the_selected_words_on_the_page() {
        let document = Document {
            blocks: vec![Block::Paragraph("one two three".into())],
            ..Document::default()
        };
        let mut reader = Reader::open(document, Memory::default(), &panel());
        reader
            .annotate(
                TextRange {
                    start: TextPosition {
                        block: 0,
                        offset: 4,
                    },
                    end: TextPosition {
                        block: 0,
                        offset: 7,
                    },
                },
                None,
                &panel(),
            )
            .expect("highlight");
        let screen = reader.screen("Book");
        let (text, spans) = screen
            .nodes
            .iter()
            .find_map(|node| match node {
                kobo_sdk::Node::RichText { text, spans, .. } => Some((text, spans)),
                _ => None,
            })
            .expect("rich highlighted paragraph");
        let highlighted = spans
            .iter()
            .filter(|span| span.presentation.highlighted)
            .map(|span| &text[span.start..span.end])
            .collect::<String>();
        assert_eq!(highlighted, "two");
    }

    #[test]
    fn selection_endpoints_never_split_a_grapheme() {
        let document = Document {
            blocks: vec![Block::Paragraph("e\u{301}lan".into())],
            ..Document::default()
        };
        let mut reader = Reader::open(document, Memory::default(), &panel());
        let split_combining_sequence = TextRange {
            start: TextPosition {
                block: 0,
                offset: 0,
            },
            end: TextPosition {
                block: 0,
                offset: 1,
            },
        };
        assert_eq!(
            reader.annotate(split_combining_sequence, None, &panel()),
            Err(AnnotationFault::NotGraphemeBoundary)
        );
    }

    #[test]
    fn xhtml_emphasis_and_paragraph_style_reach_the_reading_screen() {
        let document = kobo_doc::html::parse(
            r#"<p style="text-align:center; line-height:140%">plain <strong><em>styled</em></strong></p>"#,
        );
        let reader = Reader::open(document, Memory::default(), &panel());
        let screen = reader.screen("Book");
        let rich = screen.nodes.iter().find_map(|node| match node {
            kobo_sdk::Node::RichText {
                spans,
                presentation,
                ..
            } => Some((spans, presentation)),
            _ => None,
        });
        let (spans, presentation) = rich.expect("rich text node");
        assert_eq!(presentation.alignment, kobo_ui::ParagraphAlignment::Center);
        assert_eq!(presentation.line_height_percent, 140);
        assert!(spans
            .iter()
            .any(|span| { span.presentation.strong && span.presentation.emphasis }));
    }

    #[test]
    fn an_explicit_publisher_page_break_is_not_discarded_as_a_short_page() {
        let document = kobo_doc::html::parse(
            r#"<p style="page-break-after: always">A short title page.</p><p>The chapter.</p>"#,
        );
        let reader = Reader::open(document, Memory::default(), &panel());
        assert_eq!(reader.page_count(), 2);
        assert_eq!(reader.pages[0][0].text, "A short title page.");
        assert_eq!(reader.pages[1][0].text, "The chapter.");
    }

    #[test]
    fn publisher_spacing_does_not_push_paginated_prose_off_the_panel() {
        let source = r#"<p style="margin-top: 1em; margin-bottom: 1em; line-height: 150%">A paragraph has enough words to wrap across the reading column.</p>"#
            .repeat(80);
        let reader = Reader::open(kobo_doc::html::parse(&source), Memory::default(), &panel());
        for page in 0..reader.page_count() {
            let mut on_page = reader.clone();
            on_page.page = page;
            let screen = on_page.screen("Book");
            assert!(
                screen.validate(&panel()).is_empty(),
                "page {page}: {:?}",
                screen.validate(&panel())
            );
        }
    }

    #[test]
    fn fixed_and_blank_pages_retain_positions_at_large_type() {
        let panel = panel();
        let mut book = Document {
            is_epub: true,
            right_to_left: Some(true),
            ..Default::default()
        };
        for i in 0..3 {
            if i != 0 {
                book.blocks.push(Block::Break);
            }
            book.blocks.push(Block::Picture {
                name: format!("{}{i}", kobo_doc::epub::FIXED_PREFIX),
                alt: String::new(),
                illustration: true,
            });
        }
        book.blocks.push(Block::Break);
        book.blocks
            .push(Block::Paragraph("Reflowable appendix".into()));
        let mut reader = Reader::open(book, Memory::default(), &panel);
        assert_eq!(reader.page_count(), 4);
        assert!(reader.forward());
        reader.act(action::LARGER, &panel);
        assert_eq!(reader.page_number(), 2);
        assert_eq!(reader.page()[0].block, 2);
        assert!(reader.screen("Book").validate(&panel).is_empty());
        assert!(reader.backward());
        assert_eq!(reader.page_number(), 1);
    }

    #[test]
    fn markdown_table_preserves_runs_and_column_alignment() {
        let doc = kobo_doc::markdown::parse(
            "|Route|Time|Miles|\n|---|:---:|---:|\n|~~West~~|`08:30`|**4**|",
        );
        let reader = Reader::open(doc, Memory::default(), &panel());
        let screen = reader.screen("Book");
        let rows = screen
            .nodes
            .iter()
            .find_map(|node| match node {
                kobo_sdk::Node::Table { rows, .. } => Some(rows),
                _ => None,
            })
            .unwrap();
        let cells = &rows[1].spans;
        assert!(cells[0][0].presentation.strikethrough);
        assert!(cells[1][0].presentation.code);
        assert_eq!(
            cells[1][0].presentation.cell_alignment,
            kobo_ui::ParagraphAlignment::Center
        );
        assert!(cells[2][0].presentation.strong);
        assert_eq!(
            cells[2][0].presentation.cell_alignment,
            kobo_ui::ParagraphAlignment::End
        );
    }

    #[test]
    fn markdown_and_text_share_book_margins_and_chapter_navigation() {
        let panel = panel();
        let markdown = kobo_doc::markdown::parse(
            "# Field notes\n\nRead the `log`.\n\n## First walk\n\nAlong the harbour.",
        );
        assert_eq!(markdown.contents[1].depth, 1);
        let text = kobo_doc::text::parse(
            "COASTAL WALKS\n\nCHAPTER 1. THE HEADLAND\n\nThe light shines over the harbour.",
        );
        assert_eq!(text.title_page, Some(0..1));
        for document in [markdown, text] {
            let target = document.contents[1].block;
            let mut reader = Reader::open(document, Memory::default(), &panel);
            let screen = reader.screen("Book");
            assert!(screen.book_margins);
            if reader.document.contents[1].depth == 1 {
                assert!(screen.nodes.iter().any(|node| matches!(node,
                    kobo_sdk::Node::RichText { spans, .. } if spans.iter().any(|span| span.presentation.code)
                )));
            }
            reader.act(action::CONTENTS, &panel);
            let list = reader.contents_list();
            let jump = list.entries[1].action.clone();
            reader.act(&jump, &panel);
            reader.act(action::LARGER, &panel);
            assert!(reader
                .page()
                .iter()
                .any(|piece| piece.block as usize == target));
            assert!(reader.screen("Book").validate(&panel).is_empty());
        }
    }

    #[test]
    fn auxiliary_notes_keep_the_page_and_indexes_survive_a_type_change() {
        let panel = panel();
        let mut book =
            kobo_doc::html::parse(r#"<p>Read this <a href="extra#note">note</a>.</p><p>Next</p>"#);
        book.is_epub = true;
        book.auxiliary.insert(
            "extra".into(),
            kobo_doc::html::parse(r#"<p id="note">Outside the spine</p>"#),
        );
        book.landmarks.push(kobo_doc::Contents {
            title: "Start".into(),
            block: 0,
            depth: 0,
        });
        book.print_pages.push(kobo_doc::Contents {
            title: "iv".into(),
            block: 1,
            depth: 0,
        });
        let mut reader = Reader::open(book, Memory::default(), &panel);
        let before = reader.memory().clone();
        let action = reader.link_action(&reader.document.links[0]).unwrap();
        assert_eq!(
            reader.act_on(kobo_sdk::action_id(&action), &panel),
            Outcome::Repaint
        );
        assert_eq!(
            reader.supplement.as_ref().unwrap().page()[0].text,
            "Outside the spine"
        );
        reader.act_on(kobo_ui::ActionId::BACK, &panel);
        assert_eq!(reader.memory(), &before);
        assert!(reader.supplement.is_none());
        reader.act(action::LARGER, &panel);
        reader.act(action::CONTENTS, &panel);
        assert_eq!(reader.contents_list().heading, "Landmarks");
        reader.act_on(kobo_sdk::action_id(action::PRINT_PAGES), &panel);
        let list = reader.contents_list();
        assert_eq!(list.entries[0].label, "iv");
        assert_eq!(list.entries[0].action, format!("{}1", action::GO));
    }

    #[test]
    fn the_font_family_requested_by_the_book_wins_over_filename_order() {
        let mut document =
            kobo_doc::html::parse(r#"<p style="font-family: Intended">Publisher prose.</p>"#);
        document.fonts.insert(
            "a-wrong.otf".into(),
            kobo_doc::EmbeddedFont {
                bold: false,
                italic: false,
                media_type: "font/otf".into(),
                family: Some("Other".into()),
                bytes: b"OTTOfirst".to_vec(),
            },
        );
        document.fonts.insert(
            "z-intended.otf".into(),
            kobo_doc::EmbeddedFont {
                bold: false,
                italic: false,
                media_type: "font/otf".into(),
                family: Some("Intended".into()),
                bytes: b"OTTOsecond".to_vec(),
            },
        );
        let reader = Reader::open(document, Memory::default(), &panel());
        assert_eq!(
            reader.preferred_publisher_font().map(|(name, _)| name),
            Some("z-intended.otf")
        );
    }

    #[test]
    fn paragraph_fragments_only_keep_spacing_at_the_real_edges() {
        let whole = kobo_ui::ParagraphPresentation {
            alignment: kobo_ui::ParagraphAlignment::Justify,
            line_height_percent: 140,
            margin_before_em: 75,
            margin_after_em: 50,
            first_line_indent_em: 125,
            ..kobo_ui::ParagraphPresentation::PLAIN
        };

        let first = fragment_presentation(whole, true, false);
        assert_eq!(first.margin_before_em, 75);
        assert_eq!(first.first_line_indent_em, 125);
        assert_eq!(first.margin_after_em, 0);

        let middle = fragment_presentation(whole, false, false);
        assert_eq!(middle.margin_before_em, 0);
        assert_eq!(middle.first_line_indent_em, 0);
        assert!(first.continues && middle.continues);
        assert_eq!(middle.margin_after_em, 0);

        let last = fragment_presentation(whole, false, true);
        assert!(!last.continues);
        assert_eq!(last.margin_before_em, 0);
        assert_eq!(last.first_line_indent_em, 0);
        assert_eq!(last.margin_after_em, 50);
        assert_eq!(last.alignment, kobo_ui::ParagraphAlignment::Justify);
        assert_eq!(last.line_height_percent, 140);
    }

    #[test]
    fn visible_back_leaves_the_book_while_a_tap_on_the_page_dismisses_controls() {
        for opener in [action::CONTROLS, action::LIGHT] {
            for full_page in [true, false] {
                let mut reader = reader(40);
                reader.memory.full_page = full_page;
                reader.act(opener, &panel());
                let layout = reader
                    .screen("Book")
                    .layout_with(&panel(), &kobo_ui::Chrome::with_back(true));
                let back = layout
                    .nodes
                    .iter()
                    .find(|n| n.kind == kobo_ui::LayoutKind::Back)
                    .unwrap()
                    .rect;
                let miss = layout
                    .hit_test(panel().width / 2, panel().height / 2)
                    .unwrap();
                assert_eq!(reader.clone().act_on(miss, &panel()), Outcome::Repaint);
                let tap = layout
                    .hit_test(back.x + back.width / 2, back.y + back.height / 2)
                    .unwrap();
                assert_eq!(reader.act_on(tap, &panel()), Outcome::Close);
            }
        }
    }

    #[test]
    fn a_tap_off_an_open_panel_puts_it_away_and_keeps_the_book_open() {
        for opener in [action::CONTROLS, action::LIGHT] {
            let mut reader = reader(40);
            reader.act(opener, &panel());
            assert_ne!(reader.chrome(), Chrome::Hidden);
            assert_eq!(
                reader.act_on(kobo_ui::ActionId::BACK, &panel()),
                Outcome::Repaint,
                "the tap off {opener} was passed on and closed the book"
            );
            assert_eq!(reader.chrome(), Chrome::Hidden);
        }
    }

    #[test]
    fn following_a_footnote_and_back_preserves_the_logical_origin() {
        let mut document = book(40);
        document.anchors.insert("note".into(), 30);
        document.links.push(kobo_doc::Link {
            block: 1,
            at: None,
            text: "footnote".into(),
            target: "note".into(),
        });
        let mut reader = Reader::open(document, Memory::default(), &panel());
        reader.go_to(1, &panel());
        let origin = reader.top();

        assert_eq!(reader.act("reader-link-30", &panel()), Outcome::Save);
        assert_ne!(reader.top(), origin);
        assert!(reader.screen("Book").owns_back);
        let mut with_controls = reader.clone();
        with_controls.act(action::CONTROLS, &panel());
        assert_eq!(with_controls.act(action::CLOSE, &panel()), Outcome::Save);
        assert_eq!(with_controls.top(), origin);
        assert_eq!(with_controls.chrome(), Chrome::Hidden);
        assert_eq!(
            reader.act_on(kobo_ui::ActionId::BACK, &panel()),
            Outcome::Save
        );
        assert_eq!(reader.top(), origin);
        assert!(!reader.screen("Book").owns_back);
    }

    fn table_of(rows: &[(bool, &[&str])]) -> Document {
        let blocks = rows
            .iter()
            .map(|(header, cells)| Block::Row {
                header: *header,
                cells: cells.iter().map(|cell| (*cell).to_string()).collect(),
            })
            .collect();
        Document {
            blocks,
            ..Document::default()
        }
    }

    #[test]
    fn a_table_reaches_the_screen_as_one_node_with_all_of_its_rows() {
        let document = table_of(&[
            (true, &["Model", "Top-1", "Params"]),
            (false, &["Small", "71.2", "5M"]),
            (false, &["Large", "84.6", "300M"]),
        ]);
        let reader = Reader::open(document, Memory::default(), &panel());
        let screen = reader.screen("Paper");

        let tables: Vec<_> = screen
            .nodes
            .iter()
            .filter_map(|node| match node {
                kobo_ui::Node::Table { rows, weights, .. } => Some((rows, weights)),
                _ => None,
            })
            .collect();
        assert_eq!(tables.len(), 1, "three rows are one table, not three");
        let (rows, weights) = tables[0];
        assert_eq!(rows.len(), 3);
        assert!(rows[0].header);
        assert!(!rows[1].header);
        assert_eq!(rows[1].cells, vec!["Small", "71.2", "5M"]);
        assert_eq!(weights.len(), 3, "one measured width per column");
    }

    /// The area of a book's page and the widths these cells would be given.
    fn widths_of(rows: &[&[&str]]) -> (super::ProseArea, Vec<i32>) {
        let panel = panel();
        let area = panel.book_page_area(true);
        let blocks: Vec<Block> = rows
            .iter()
            .map(|cells| Block::Row {
                header: false,
                cells: cells.iter().map(|cell| (*cell).to_owned()).collect(),
            })
            .collect();
        let columns = super::table_columns(
            &Document {
                blocks,
                ..Default::default()
            },
            0,
            &panel,
            area,
        );
        (area, super::column_widths(&columns, &panel, area).0)
    }

    #[test]
    fn a_short_column_is_not_broken_to_make_room_beside_a_long_one() {
        let long = "secure over the air updates with signed firmware and rollback support";
        let rows: [&[&str]; 2] = [
            &["Steps", "Method", "Notes"],
            &["40001+3500", "IAUGKS", long],
        ];
        let (area, widths) = widths_of(&rows);
        for (column, cell) in rows[1][..2].iter().enumerate() {
            let wanted = super::widest_word(cell, area);
            assert!(
                widths[column] >= wanted,
                "{cell} is {wanted} wide in a column of {}",
                widths[column]
            );
        }
    }

    #[test]
    fn a_measurement_too_wide_for_its_column_breaks_at_a_sign() {
        assert_eq!(super::loosened("(3.71±5.12)×10⁹"), "(3.71 ± 5.12) × 10⁹");
        assert_eq!(super::loosened("±0.2"), "±0.2");
        assert_eq!(super::loosened("plain"), "plain");
        let panel = panel();
        let area = panel.book_page_area(true);
        let cells = ["70.31±9.03".to_owned()];
        let wide = super::set_cells(&cells, &[area.width], false, area);
        assert_eq!(wide, cells, "a cell with room for it is left as written");
        let narrow = super::set_cells(&cells, &[1], false, area);
        assert_eq!(narrow, ["70.31 ± 9.03"]);
    }

    #[test]
    fn a_crowded_table_is_drawn_the_way_it_was_measured() {
        let cells = |row: usize| -> Vec<String> {
            [
                "restart-rand",
                "(3.71±5.12)×10⁹",
                "5.92±0.40",
                "0.94±0.01",
                "characteristics",
            ]
            .iter()
            .map(|cell| format!("{cell}{row}"))
            .collect()
        };
        let mut reader = Reader::open(
            Document {
                blocks: (0..60)
                    .map(|row| Block::Row {
                        header: row == 0,
                        cells: cells(row),
                    })
                    .collect(),
                ..Document::default()
            },
            Memory::default(),
            &panel(),
        );
        no_cell_falls_off_a_page(&reader);
        reader.act("reader-next", &panel());
        no_cell_falls_off_a_page(&reader);
    }

    #[test]
    fn a_table_split_over_two_pages_keeps_the_same_columns_on_both() {
        let mut rows: Vec<(bool, Vec<String>)> = vec![(true, vec!["Model".into(), "Score".into()])];
        for index in 0..200 {
            rows.push((false, vec![format!("Row {index}"), format!("{index}.5")]));
        }
        let blocks = rows
            .iter()
            .map(|(header, cells)| Block::Row {
                header: *header,
                cells: cells.clone(),
            })
            .collect();
        let mut reader = Reader::open(
            Document {
                blocks,
                ..Document::default()
            },
            Memory::default(),
            &panel(),
        );
        assert!(reader.page_count() > 1, "200 rows do not fit on one page");

        let first = columns_on_page(&reader);
        assert!(!first.is_empty(), "the columns were never measured");
        assert!(first.iter().all(|width| *width > 0));
        reader.act("reader-next", &panel());
        let second = columns_on_page(&reader);
        assert_eq!(
            first, second,
            "columns measured per page would shift on a turn"
        );
        no_cell_falls_off_a_page(&reader);
    }

    /// Checks every page against the layout that will actually draw it.
    ///
    /// Pagination guesses how tall a row comes out; only the layout knows.
    /// A page that agrees with its own wrong guess still pours cells off the
    /// bottom of the panel, so the guess is never what is measured here.
    fn no_cell_falls_off_a_page(reader: &Reader) {
        let panel = panel();
        let floor = panel.height - panel.screen_margin();
        let mut turned = reader.clone();
        turned.go_to(0, &panel);
        for number in 0..reader.page_count() {
            let bottom = turned
                .screen("Paper")
                .layout_for(&panel)
                .nodes
                .iter()
                .filter(|node| {
                    matches!(
                        node.kind,
                        kobo_ui::LayoutKind::TableCell | kobo_ui::LayoutKind::TableHeaderCell
                    )
                })
                .map(|node| node.rect.y + node.rect.height)
                .max()
                .unwrap_or(0);
            assert!(
                bottom <= floor,
                "page {number} sets a cell down to {bottom}, past the {floor} the page ends at"
            );
            turned.act("reader-next", &panel);
        }
    }

    /// The lowest pixel any text on the page is set down to.
    fn text_bottom_on_page(reader: &Reader, panel: &DisplayMetrics) -> i32 {
        reader
            .screen("Paper")
            .layout_for(panel)
            .nodes
            .iter()
            .filter(|node| {
                matches!(
                    node.kind,
                    kobo_ui::LayoutKind::Text
                        | kobo_ui::LayoutKind::RichText(_)
                        | kobo_ui::LayoutKind::Heading(_)
                )
            })
            .map(|node| node.rect.y + node.rect.height)
            .max()
            .unwrap_or(0)
    }

    fn no_words_fall_off_a_page(reader: &Reader) {
        let panel = panel();
        let floor = panel.height - panel.screen_margin();
        let mut turned = reader.clone();
        turned.go_to(0, &panel);
        for number in 0..reader.page_count() {
            let bottom = text_bottom_on_page(&turned, &panel);
            assert!(
                bottom <= floor,
                "page {number} sets words down to {bottom}, past the {floor} the page ends at"
            );
            turned.act("reader-next", &panel);
        }
    }

    // An article with its picture in the middle of a page. The screen sets
    // the picture apart with a space above and below it, and the pages were
    // packed without counting those spaces, so the paragraph after the
    // picture ran two lines past the foot and the panel refused the page.
    #[test]
    fn a_page_with_a_picture_in_the_middle_holds_only_what_the_panel_shows() {
        let opening =
            "Each day a different picture of the sky is shown with a few lines about it. ";
        let explanation = "It is time to say goodbye to an observatory that served for years. ";
        let document = Document {
            blocks: vec![
                Block::Paragraph("Picture of the day".to_owned()),
                Block::Paragraph(opening.repeat(2)),
                Block::Picture {
                    name: "telescope.jpg".to_owned(),
                    alt: "The observatory".to_owned(),
                    illustration: true,
                },
                Block::Heading {
                    level: 1,
                    text: "A farewell".to_owned(),
                },
                Block::Paragraph(explanation.repeat(14)),
            ],
            ..Document::default()
        };
        let panel = panel();
        let mut reader = Reader::open(document, Memory::default(), &panel);
        reader.set_pictures(
            BTreeMap::from([(
                "telescope.jpg".to_owned(),
                kobo_ui::TilePicture::new(kobo_ui::PictureHandle(1), 2048, 1460),
            )]),
            &panel,
        );
        assert!(
            reader.page_count() > 1,
            "the explanation has to go overleaf"
        );
        reader.go_to(0, &panel);
        let issues = reader
            .screen("Article")
            .diagnostics(&panel, &kobo_ui::Chrome::default())
            .issues;
        assert!(
            !issues
                .iter()
                .any(|issue| issue.kind == kobo_ui::LayoutIssueKind::TextOverflow),
            "{issues:?}"
        );
    }

    // A paragraph that runs over the foot of a page is drawn there without
    // the margin below it, which belongs to its last line overleaf. Charged
    // it anyway, a book with a generous margin under each paragraph ended
    // every such page a line or more early.
    #[test]
    fn a_paragraph_that_goes_on_overleaf_fills_the_page_it_starts_on() {
        let sentence = "The rabbit-hole went straight on like a tunnel for some way. ";
        let document = Document {
            blocks: vec![Block::Paragraph(sentence.repeat(80))],
            rich: std::iter::once((
                0,
                kobo_doc::RichBlock {
                    spans: Vec::new(),
                    style: kobo_doc::BlockStyle {
                        margin_after_em: 250,
                        ..kobo_doc::BlockStyle::default()
                    },
                },
            ))
            .collect(),
            ..Document::default()
        };
        let panel = panel();
        let reader = Reader::open(document, Memory::default(), &panel);
        assert!(
            reader.page_count() > 1,
            "the paragraph has to go on overleaf"
        );
        no_words_fall_off_a_page(&reader);
        // The line that says the page keeps the room under the words.
        let floor = panel.height - panel.screen_margin() - reader.foot;
        let natural = kobo_ui::FontSize::Body.line_height_in(kobo_ui::Face::Reading);
        let left = floor - text_bottom_on_page(&reader, &panel);
        assert!(
            left < 2 * natural,
            "the first page stopped {left} short of its foot, room for another line"
        );
    }

    // A heading is drawn by the toolkit at one size in its own face, whatever
    // level it is and whatever face the book asked for. Measured as the
    // book's own type instead, this heading came out two lines where three
    // were drawn, and the line that made was drawn over the page number.
    #[test]
    fn a_heading_is_not_charged_margins_it_is_not_drawn_with() {
        let opening = |margins: u16| {
            let mut document = book(20);
            document.rich.insert(
                0,
                kobo_doc::RichBlock {
                    spans: Vec::new(),
                    style: kobo_doc::BlockStyle {
                        margin_before_em: margins,
                        margin_after_em: margins,
                        ..kobo_doc::BlockStyle::default()
                    },
                },
            );
            let reader = Reader::open(document, Memory::default(), &panel());
            no_words_fall_off_a_page(&reader);
            reader
                .page()
                .iter()
                .map(|piece| piece.text.len())
                .sum::<usize>()
        };
        assert_eq!(
            opening(300),
            opening(0),
            "the heading's margins took room from the page it opened"
        );
    }

    #[test]
    fn a_heading_is_measured_at_the_size_it_is_drawn() {
        let mut blocks = Vec::new();
        let mut rich = std::collections::BTreeMap::new();
        for index in 0..10 {
            // A paper styles its headings like everything else, and a
            // heading is set solid however wide the book opens its prose:
            // charging it the book's line spacing counts room the page will
            // not use, and charging the prose the heading's counts room it
            // needs twice.
            rich.insert(
                blocks.len(),
                kobo_doc::RichBlock {
                    spans: Vec::new(),
                    style: kobo_doc::BlockStyle {
                        line_height_percent: 220,
                        ..kobo_doc::BlockStyle::default()
                    },
                },
            );
            blocks.push(Block::Heading {
                level: 3,
                text: format!(
                    "{index}.2 Estimating Question Difficulty for Compute-Optimal Scaling"
                ),
            });
            blocks.push(Block::Paragraph(format!(
                "Paragraph {index}: the quick brown fox jumps over the lazy dog and runs on. \
                 The quick brown fox jumps over the lazy dog and runs on again."
            )));
        }
        let reader = Reader::open(
            Document {
                blocks,
                rich,
                ..Document::default()
            },
            Memory::default(),
            &panel(),
        );

        no_words_fall_off_a_page(&reader);
        assert_eq!(
            reader.page_count(),
            2,
            "the headings were kept room the page does not spend on them"
        );
    }

    // Seen on a reader: a news page asked for `line-height: 1.7` and Daily
    // Brief set its story nearly three ems apart, because the 1.7 multiplied
    // the reading face's line, which already carries its own leading.
    #[test]
    fn a_stylesheet_line_height_is_a_multiple_of_the_font_size() {
        // The reading face on a Clara BW at the default size: type set at
        // 40 px on lines 64 px apart.
        let (em, natural) = (40, 64);

        // Nothing asked for: the face's own spacing, as before.
        assert_eq!(super::reading_line_percent(100, em, natural), 100);
        // Asking for less than the face gives on its own never crowds it.
        assert_eq!(super::reading_line_percent(80, em, natural), 100);
        // 1.7 and 2.5 ems apart, as a stylesheet means them, within a pixel.
        for css in [170_u16, 250] {
            let percent = super::reading_line_percent(css, em, natural);
            let drawn = natural * i32::from(percent) / 100;
            let wanted = em * i32::from(css) / 100;
            assert!(
                (drawn - wanted).abs() <= 1,
                "{css}%: {drawn} px, wanted {wanted}"
            );
        }
        // It was 1.7 of the face's own lines: 108 px, nearly three ems.
        assert!(natural * 170 / 100 > 2 * em + em / 2);
    }

    #[test]
    fn prose_is_drawn_with_the_line_spacing_it_was_measured_with() {
        let mut blocks = Vec::new();
        let mut rich = std::collections::BTreeMap::new();
        for index in 0..30 {
            rich.insert(
                blocks.len(),
                kobo_doc::RichBlock {
                    spans: Vec::new(),
                    style: kobo_doc::BlockStyle {
                        line_height_percent: 170,
                        ..kobo_doc::BlockStyle::default()
                    },
                },
            );
            blocks.push(Block::Paragraph(format!(
                "Paragraph {index}: the quick brown fox jumps over the lazy dog and runs on. \
                 The quick brown fox jumps over the lazy dog and runs on again."
            )));
        }
        let reader = Reader::open(
            Document {
                blocks,
                rich,
                ..Document::default()
            },
            Memory::default(),
            &panel(),
        );
        no_words_fall_off_a_page(&reader);
        let face = kobo_ui::Face::Reading;
        let expected = super::reading_line_percent(
            170,
            kobo_ui::FontSize::Body.em_in(face),
            kobo_ui::FontSize::Body.line_height_in(face),
        );
        for piece in reader.page() {
            assert_eq!(piece.presentation.line_height_percent, expected);
        }
    }

    // Pagination once wrapped the written-out form of a formula while the
    // page drew the picture, and a picture is far wider than the handful of
    // characters standing in for it. The lines pagination had not counted
    // were drawn anyway, over the foot of the page.
    #[test]
    fn a_formula_is_measured_as_the_picture_it_is_drawn_as() {
        let mut blocks = Vec::new();
        let mut rich = std::collections::BTreeMap::new();
        let mut pictures = BTreeMap::new();
        for index in 0..12u32 {
            let name = format!("formula-{index}");
            let mut spans = Vec::new();
            let mut text = String::new();
            for step in 0..6u32 {
                let word = format!("The estimate for step {step} is ");
                text.push_str(&word);
                spans.push(kobo_doc::InlineSpan {
                    text: word,
                    ..kobo_doc::InlineSpan::default()
                });
                text.push_str("x, ");
                spans.push(kobo_doc::InlineSpan {
                    text: "x, ".into(),
                    formula: Some(name.clone()),
                    ..kobo_doc::InlineSpan::default()
                });
            }
            pictures.insert(
                name,
                kobo_ui::TilePicture::new(kobo_ui::PictureHandle(index), 240, 40),
            );
            rich.insert(
                blocks.len(),
                kobo_doc::RichBlock {
                    spans,
                    style: kobo_doc::BlockStyle::default(),
                },
            );
            blocks.push(Block::Paragraph(text));
        }

        let mut reader = Reader::open(
            Document {
                blocks,
                rich,
                ..Document::default()
            },
            Memory::default(),
            &panel(),
        );
        reader.set_pictures(pictures, &panel());

        no_words_fall_off_a_page(&reader);
    }

    /// A book face that sets half as wide as the interface one.
    ///
    /// Real faces differ; the fallback bitmap does not, so a test that wants
    /// to see a face confused for another has to bring one that can be told
    /// apart.
    struct NarrowBookFace;

    impl kobo_ui::Typesetter for NarrowBookFace {
        fn measure(&self, text: &str, size: kobo_ui::FontSize, face: kobo_ui::Face) -> (i32, i32) {
            let width = i32::try_from(text.chars().count()).unwrap_or(i32::MAX)
                * size.line_height()
                / if face == kobo_ui::Face::Reading { 4 } else { 2 };
            (width, self.line_height(size, face))
        }

        fn line_height(&self, size: kobo_ui::FontSize, _face: kobo_ui::Face) -> i32 {
            size.line_height()
        }

        fn draw(
            &self,
            _text: &str,
            _x: i32,
            _y: i32,
            _size: kobo_ui::FontSize,
            _face: kobo_ui::Face,
            _plot: &mut dyn FnMut(i32, i32, u8),
        ) {
        }
    }

    // A section heading inside a paper used to be drawn as display type, the
    // same size the paper's own title was set at, so a page carrying one had
    // two titles on it and no hierarchy at all. The level a heading sits at
    // now reaches the toolkit, and the toolkit sets the deeper ones smaller.
    #[test]
    fn a_section_heading_is_set_smaller_than_the_title_above_it() {
        let title = "Estimating Question Difficulty for Compute-Optimal Scaling";
        let page_of = |level: u8| {
            let reader = Reader::open(
                Document {
                    blocks: vec![Block::Heading {
                        level,
                        text: title.to_owned(),
                    }],
                    ..Document::default()
                },
                Memory::default(),
                &panel(),
            );
            text_bottom_on_page(&reader, &panel())
        };
        let title_deep = page_of(1);
        let section_deep = page_of(2);
        assert!(
            section_deep < title_deep,
            "a section heading took {section_deep} px, as much as the title's {title_deep} px"
        );
    }

    // Pagination once wrapped a heading in the face the book had asked for
    // while the toolkit drew it in the interface face. A book face that sets
    // narrower than the interface one then bought the heading fewer lines
    // than were drawn, and the lines nobody had counted went over the edge.
    #[test]
    fn a_heading_is_measured_in_the_face_it_is_drawn_in() {
        let handle = kobo_ui::FontHandle(0xBEEF);
        kobo_ui::put_book_typesetter(handle, Box::new(NarrowBookFace));

        let mut blocks = Vec::new();
        for index in 0..12 {
            blocks.push(Block::Heading {
                level: 3,
                text: format!(
                    "{index}.2 Estimating Question Difficulty for Compute-Optimal Scaling"
                ),
            });
            blocks.push(Block::Paragraph(format!(
                "Paragraph {index}: the quick brown fox jumps over the lazy dog and runs on."
            )));
        }
        let mut reader = Reader::open(
            Document {
                blocks,
                ..Document::default()
            },
            Memory::default(),
            &panel(),
        );
        reader.set_publisher_font(Some(handle), &panel());

        no_words_fall_off_a_page(&reader);
        kobo_ui::drop_book_typesetter(handle);
    }

    /// A results table that spilled onto a second page left its headings on
    /// the first, so a page of a paper read as a ladder of bare numbers with
    /// nothing saying which column any of them came from. Every value carries
    /// the heading it sat under, on whichever page it lands on.
    #[test]
    fn a_stacked_table_names_its_values_on_every_page_it_runs_onto() {
        let mut rows: Vec<(bool, Vec<String>)> = vec![(
            false,
            [
                "Scaffold builder",
                "BigToM",
                "Hi-ToM",
                "MMToM",
                "MuMA",
                "Avg.",
                "R",
                "Delta",
            ]
            .map(str::to_owned)
            .to_vec(),
        )];
        for index in 0..24 {
            rows.push((
                false,
                std::iter::once(format!("Opus-4.7 (x-high) run {index}"))
                    .chain((1..8).map(|c| format!("0.{index}{c}5 \u{b1} 0.0{c}6")))
                    .collect(),
            ));
        }
        let blocks = rows
            .iter()
            .map(|(header, cells)| Block::Row {
                header: *header,
                cells: cells.clone(),
            })
            .collect();
        let mut reader = Reader::open(
            Document {
                blocks,
                ..Document::default()
            },
            Memory::default(),
            &panel(),
        );

        let panel = panel();
        let pages = reader.page_count();
        assert!(pages > 1, "the table was meant to run onto a second page");
        reader.go_to(0, &panel);
        for number in 0..pages {
            let drawn: Vec<String> = reader
                .screen("Paper")
                .layout_for(&panel)
                .nodes
                .iter()
                .flat_map(|node| node.text_lines.clone())
                .collect();
            assert!(
                drawn.iter().any(|line| line.contains("BigToM: ")),
                "page {number} of the table says nowhere which column a \
                 value came from: {drawn:?}"
            );
            reader.forward();
        }
        no_cell_falls_off_a_page(&reader);
    }

    fn columns_on_page(reader: &Reader) -> Vec<u16> {
        reader
            .screen("Paper")
            .nodes
            .iter()
            .find_map(|node| match node {
                kobo_ui::Node::Table { weights, .. } => Some(weights.clone()),
                _ => None,
            })
            .expect("a table on the page")
    }

    #[test]
    fn a_word_inside_a_cell_is_still_found_by_search() {
        let document = table_of(&[
            (true, &["Model", "Top-1"]),
            (false, &["Chinchilla", "70.1"]),
        ]);
        let reader = Reader::open(document, Memory::default(), &panel());

        let hits = reader.search("chinchilla", 8);
        assert_eq!(hits.len(), 1);
        assert!(hits[0].excerpt.contains("Chinchilla"));
    }

    // Nine columns cannot be drawn nine columns wide, so the layout stacks
    // them. Pagination has to know that, or it packs each row as one line
    // tall and pours nine lines of it off the bottom of the panel.
    #[test]
    fn a_table_too_wide_for_columns_is_paginated_as_the_stack_it_becomes() {
        let blocks = (0..30)
            .map(|index| Block::Row {
                header: false,
                cells: (0..9)
                    .map(|column| format!("cell {index} column {column} with words"))
                    .collect(),
            })
            .collect();
        let reader = Reader::open(
            Document {
                blocks,
                ..Document::default()
            },
            Memory::default(),
            &panel(),
        );

        assert!(reader.page_count() > 1, "thirty stacked rows need pages");
        // Measured against what the layout actually does, not against the
        // same guess pagination made: a page that agrees with its own wrong
        // arithmetic still pours words off the panel.
        no_cell_falls_off_a_page(&reader);
    }

    #[test]
    fn a_place_jumped_to_is_still_on_the_page_when_the_type_grows() {
        let panel = kobo_ui::CLARA_BW_METRICS;
        let sentence = "Saturn disappears from view when the Moon moves in front. ".repeat(3);
        let mut html = String::new();
        for number in 0..80 {
            html.push_str("<p>Paragraph ");
            html.push_str(&number.to_string());
            html.push_str(". ");
            html.push_str(&sentence);
            html.push_str("</p>");
        }
        let mut reader = Reader::open(kobo_doc::html::parse(&html), Memory::default(), &panel);
        // A paragraph that is not the first on its page, and well into the
        // book: the top of its page is some other paragraph.
        let target = (20..80)
            .find(|block| {
                let page = reader.page_holding_place(*block, 0);
                reader.pages[page].first().map(|piece| piece.block) != Some(*block)
            })
            .expect("a paragraph below the top of its page");
        reader.jump_to(target, 0, &panel);
        assert_eq!((reader.memory().at, reader.memory().within), (target, 0));
        let holds = |reader: &Reader| {
            reader.pages[reader.page]
                .iter()
                .any(|piece| piece.block == target)
        };
        assert!(holds(&reader));
        // Twice larger: every page holds fewer paragraphs, and the page the
        // reader is put back on has to be the one with the place on it.
        reader.act(action::LARGER, &panel);
        reader.act(action::LARGER, &panel);
        assert!(holds(&reader), "the place jumped to left the page");
    }

    /// Turning past the end again and again, as a thumb resting on the edge
    /// does. With the bar kept, the notice costs the last page enough room
    /// to spill a line onto a new page, and the reader stayed where it was:
    /// "This is the end." under a paragraph that was not the last one.
    #[test]
    fn the_end_is_said_on_the_last_page_however_often_the_page_is_turned_past_it() {
        let panel = kobo_ui::CLARA_BW_METRICS;
        let paragraph =
            "Saturn disappears from view when the Moon moves in front of it. ".repeat(12);
        let html = format!(
            "<h2>Saturn</h2>{}<p>The last words of all.</p>",
            format!("<p>{paragraph}</p>").repeat(14)
        );
        for full_page in [true, false] {
            let memory = Memory {
                full_page,
                ..Memory::default()
            };
            let mut reader = Reader::open(kobo_doc::html::parse(&html), memory, &panel);
            while reader.forward() {}
            for turn in 0..6 {
                reader.act(action::FORWARD, &panel);
                assert_eq!(
                    reader.page + 1,
                    reader.page_count(),
                    "full page {full_page}, turn {turn}: not on the last page"
                );
                let screen = reader.screen("Article");
                assert_eq!(
                    banners(&screen),
                    vec![(BannerLevel::Info, "This is the end.".to_owned())],
                    "full page {full_page}, turn {turn}"
                );
                assert!(
                    format!("{screen:?}").contains("The last words of all."),
                    "full page {full_page}, turn {turn}: the end of the text is not on the page"
                );
                let problems = screen.validate(&panel);
                assert!(problems.is_empty(), "{problems:?}");
            }
        }
    }

    /// The facts under a NASA picture of the day: a table whose every row is
    /// a heading, as a list of labels and values is. Each is ruled off, and
    /// the pages used to be packed as if none were, so a page that ended in
    /// one ran past the foot; with "This is the end." under it the screen was
    /// refused and the reader never said it.
    #[test]
    fn a_table_of_labelled_rows_fits_its_page_with_or_without_a_banner() {
        let panel = kobo_ui::CLARA_BW_METRICS;
        let table = "<table><tbody>\
            <tr><th scope=\"row\">Date</th><td>November 10, 2026</td></tr>\
            <tr><th scope=\"row\">Credit &amp; Copyright</th><td>Roberto Ortu</td></tr>\
            <tr><th scope=\"row\">Authors &amp; editors:</th><td>Robert Nemiroff, Jerry Bonnell, Cecilia Chirenti, Keighley Rockcliffe</td></tr>\
            <tr><th scope=\"row\">A service of:</th><td>ASD at NASA / GSFC,<br/>NASA Science Activation &amp; Michigan Tech. U.</td></tr>\
            </tbody></table><p>Yesterday's Image</p>";
        let sentence = "Saturn disappears from view when the Moon moves in front. ";
        for words in (10..2_400).step_by(10) {
            let prose: String = sentence
                .repeat(words / 10 + 1)
                .chars()
                .take(words)
                .collect();
            let html = format!("<h2>Saturn Behind the Moon</h2><p>{prose}</p>{table}");
            let mut reader = Reader::open(kobo_doc::html::parse(&html), Memory::default(), &panel);
            for page in 0..reader.page_count() {
                let mut on_page = reader.clone();
                on_page.page = page;
                let problems = on_page.screen("Article").validate(&panel);
                assert!(
                    problems.is_empty(),
                    "{words} letters, page {page}: {problems:?}"
                );
            }
            while reader.forward() {}
            reader.act(action::FORWARD, &panel);
            assert_eq!(
                banners(&reader.screen("Article")),
                vec![(BannerLevel::Info, "This is the end.".to_owned())]
            );
            let problems = reader.screen("Article").validate(&panel);
            assert!(
                problems.is_empty(),
                "{words} letters, at the end: {problems:?}"
            );
        }
    }

    /// A long table with one heading row, which the layout rules off once and
    /// repeats at the top of each page it runs onto.
    #[test]
    fn a_long_table_with_a_heading_row_fits_every_page_it_runs_onto() {
        let panel = kobo_ui::CLARA_BW_METRICS;
        let mut rows = String::new();
        for index in 0..120 {
            rows.push_str(&format!(
                "<tr><td>Site {index}</td><td>{} lines of the log</td></tr>",
                index * 7
            ));
        }
        let html = format!(
            "<p>The stations, and how much each sent.</p><table><tr><th>Station</th><th>Readings</th></tr>{rows}</table>"
        );
        let reader = Reader::open(kobo_doc::html::parse(&html), Memory::default(), &panel);
        let mut window = Reader::open_incremental(
            kobo_doc::html::parse(&html),
            Memory::default(),
            &panel,
            BTreeMap::new(),
        );
        while window.layout_pending() {
            window.advance_by(1);
        }
        assert_eq!(window.pages, reader.pages);
        assert!(
            reader.page_count() > 2,
            "a hundred and twenty rows need pages"
        );
        for page in 0..reader.page_count() {
            let mut on_page = reader.clone();
            on_page.page = page;
            let problems = on_page.screen("Log").validate(&panel);
            assert!(problems.is_empty(), "page {page}: {problems:?}");
        }
    }

    #[test]
    fn a_row_is_never_cut_in_half_by_a_page_break() {
        let blocks = (0..400)
            .map(|index| Block::Row {
                header: false,
                cells: vec![format!("Left {index}"), format!("Right {index}")],
            })
            .collect();
        let reader = Reader::open(
            Document {
                blocks,
                ..Document::default()
            },
            Memory::default(),
            &panel(),
        );

        for page in 0..reader.page_count() {
            let mut seen = Vec::new();
            for piece in &reader.pages[page] {
                if let Some((cells, _)) = &piece.row {
                    seen.push(cells.len());
                }
            }
            assert!(
                seen.iter().all(|count| *count == 2),
                "page {page} holds a row missing a cell"
            );
        }
        no_cell_falls_off_a_page(&reader);
    }

    /// A book of a hundred and forty chapters, each named in its contents.
    fn long_contents() -> Document {
        let mut blocks = Vec::new();
        let mut contents = Vec::new();
        for chapter in 0..140 {
            contents.push(kobo_doc::Contents {
                title: format!("Chapter {chapter:03}"),
                block: blocks.len(),
                depth: 0,
            });
            blocks.push(Block::Heading {
                level: 1,
                text: format!("Chapter {chapter:03}"),
            });
            blocks.push(Block::Paragraph(format!(
                "The whole of chapter {chapter}, which is long enough to be a page of its own."
            )));
        }
        Document {
            title: Some("Moby-Dick".into()),
            blocks,
            contents,
            ..Document::default()
        }
    }

    fn row_titles(screen: &Screen) -> Vec<String> {
        screen
            .nodes
            .iter()
            .filter_map(|node| match node {
                kobo_ui::Node::Rows { rows, .. } => Some(rows),
                _ => None,
            })
            .flatten()
            .map(|row| row.title.clone())
            .collect()
    }

    /// Whether the layout engine dropped or cut anything on this screen.
    fn overflows(screen: &Screen) -> bool {
        screen
            .diagnostics(&panel(), &kobo_ui::Chrome::measuring(true))
            .issues
            .iter()
            .any(|issue| {
                matches!(
                    issue.kind,
                    kobo_ui::LayoutIssueKind::ContentOverflow { .. }
                        | kobo_ui::LayoutIssueKind::InteractiveOffscreen
                        | kobo_ui::LayoutIssueKind::Clipped
                )
            })
    }

    /// Every chapter of a long book can be reached from its contents.
    ///
    /// Moby-Dick's contents run to a hundred and forty-five entries. Drawn as
    /// one screen, the panel showed the first few and dropped the rest without
    /// a word, so most of the book could only be reached by turning to it a
    /// page at a time.
    #[test]
    fn every_chapter_of_a_long_book_can_be_reached_from_its_contents() {
        let mut reader = Reader::open(long_contents(), Memory::default(), &panel());
        reader.act(action::CONTENTS, &panel());

        let mut seen = Vec::new();
        let mut pages = 0;
        loop {
            let screen = reader.screen("Moby-Dick");
            assert!(
                !overflows(&screen),
                "page {pages} of the contents overflows"
            );
            let shown = row_titles(&screen);
            assert!(!shown.is_empty(), "page {pages} of the contents is empty");
            if seen.last() == shown.last() {
                break;
            }
            seen.extend(shown);
            pages += 1;
            assert_eq!(reader.act(action::LIST_NEXT, &panel()), Outcome::Repaint);
        }
        let expected: Vec<String> = (0..140)
            .map(|chapter| format!("Chapter {chapter:03}"))
            .collect();
        assert_eq!(seen, expected);
        assert!(
            pages > 1,
            "a hundred and forty chapters fitted on one screen"
        );
    }

    #[test]
    fn a_contents_title_and_its_page_number_are_one_target_after_resizing() {
        use kobo_ui::{LayoutKind, Node};
        for scale in TextScale::STEPS {
            let panel = DisplayMetrics::for_panel(1072, 1448, 300, scale);
            let mut book = two_chapters();
            book.contents[1].depth = 1;
            let mut reader = Reader::open(book, Memory::default(), &panel);
            reader.set_scale(scale, &panel);
            let page = reader.page_holding(15) + 1;
            reader.act(action::CONTENTS, &panel);
            let screen = reader.screen("A Book");
            assert!(!screen
                .nodes
                .iter()
                .any(|node| matches!(node, Node::Button { .. })));
            let layout = screen.layout_with(&panel, &kobo_ui::Chrome::with_back(true));
            let mut titles = layout
                .nodes
                .iter()
                .filter(|node| node.kind == LayoutKind::RowTitle);
            let parent = titles.next().unwrap().rect;
            let child = titles.next().unwrap().rect;
            assert!(child.x > parent.x);
            let id = kobo_sdk::action_id(&format!("{}15", action::GO));
            for (kind, text) in [
                (LayoutKind::RowTitle, "Chapter Two".to_owned()),
                (LayoutKind::RowTrailing, format!("Page {page}")),
            ] {
                let rect = layout
                    .nodes
                    .iter()
                    .find(|n| n.kind == kind && n.text_lines.join(" ") == text)
                    .unwrap_or_else(|| panic!("missing {text} at {scale:?}"))
                    .rect;
                let tap = layout.hit_test(rect.x + rect.width / 2, rect.y + rect.height / 2);
                assert_eq!(tap, Some(id));
                let mut tapped = reader.clone();
                assert_eq!(tapped.act_on(tap.unwrap(), &panel), Outcome::Save);
                assert_eq!(tapped.page_number(), page);
            }
        }
    }

    /// An entry too long for a page of its own is shortened, not lost.
    ///
    /// Every other entry can be pushed to the next page, but one that is
    /// taller than the panel by itself has nowhere to go: drawn whole, it ran
    /// off the foot and its destination could not be tapped at all.
    #[test]
    fn a_contents_entry_taller_than_the_panel_can_still_be_tapped() {
        let mut document = long_contents();
        document.contents.truncate(3);
        document.contents[1].title = "an endless chapter title ".repeat(200);
        let target = document.contents[1].block;
        let mut reader = Reader::open(document, Memory::default(), &panel());
        reader.act(action::CONTENTS, &panel());

        let go = kobo_sdk::action_id(&format!("{}{target}", action::GO));
        let mut reached = false;
        for _ in 0..3 {
            let screen = reader.screen("Moby-Dick");
            assert!(!overflows(&screen), "a page of the contents overflows");
            let layout = screen.layout_with(&panel(), &kobo_ui::Chrome::measuring(true));
            if let Some(rect) = layout.rect_of_action(go) {
                assert!(
                    rect.y >= layout.content.y
                        && rect.y + rect.height <= layout.content.y + layout.content.height,
                    "the long entry is drawn past the content area"
                );
                reached = true;
            }
            reader.act(action::LIST_NEXT, &panel());
        }
        assert!(reached, "the long entry was never tappable");
    }

    fn bookmarked(count: Locator) -> Memory {
        Memory {
            bookmarks: (0..count).map(|chapter| chapter * 2 + 1).collect(),
            ..Memory::default()
        }
    }

    /// A list that lost pages while it was open turns back from the page it
    /// is showing, not from the one it used to be on.
    #[test]
    fn a_list_that_shrank_while_open_turns_back_at_once() {
        let mut reader = Reader::open(long_contents(), bookmarked(80), &panel());
        reader.act(action::HIGHLIGHTS, &panel());
        for _ in 0..40 {
            reader.act(action::LIST_NEXT, &panel());
        }
        // The kept place arrives from the store with fewer bookmarks in it,
        // the way it does when another copy of the book was read since.
        reader.restore(bookmarked(20), &panel());
        let before = row_titles(&reader.screen("Moby-Dick"));
        reader.act(action::LIST_BACK, &panel());
        assert_ne!(
            row_titles(&reader.screen("Moby-Dick")),
            before,
            "turning back stayed on the same page"
        );
    }

    /// Turning a list goes by the pages already measured.
    ///
    /// Laying out a long contents is the expensive part of showing it, and
    /// measuring it again on every tap made reading through it quadratic.
    #[test]
    fn turning_a_list_goes_by_the_pages_already_measured() {
        let mut reader = Reader::open(long_contents(), Memory::default(), &panel());
        reader.act(action::CONTENTS, &panel());
        // Cut by hand into pages the measurement would never make, so a
        // screen drawn from a fresh measurement cannot pass.
        let paging = reader.list_paging.as_mut().expect("measured on opening");
        paging.pages = vec![0..1, 1..2, 2..140];
        reader.act(action::LIST_NEXT, &panel());

        assert_eq!(row_titles(&reader.screen("Moby-Dick")), ["Chapter 001"]);
    }

    /// The contents open on the chapter being read, not on the first one.
    #[test]
    fn the_contents_open_where_the_reader_is() {
        let mut reader = Reader::open(long_contents(), Memory::default(), &panel());
        let chapter_100 = reader.document().contents[100].block;
        reader.act(&format!("{}{chapter_100}", action::GO), &panel());
        reader.act(action::CONTENTS, &panel());

        assert!(
            row_titles(&reader.screen("Moby-Dick")).contains(&"Chapter 100".to_owned()),
            "the contents opened somewhere other than chapter 100"
        );
        // And the way back to the start is still there.
        for _ in 0..20 {
            reader.act(action::LIST_BACK, &panel());
        }
        assert_eq!(
            row_titles(&reader.screen("Moby-Dick"))
                .first()
                .map(String::as_str),
            Some("Chapter 000")
        );
    }

    /// A heading is said again at the top of a page its section spills onto.
    #[test]
    fn a_long_list_of_bookmarks_keeps_its_heading_on_every_page() {
        let mut reader = Reader::open(long_contents(), bookmarked(80), &panel());
        reader.act(action::HIGHLIGHTS, &panel());

        let first = reader.screen("Moby-Dick");
        assert!(!overflows(&first));
        reader.act(action::LIST_NEXT, &panel());
        let second = reader.screen("Moby-Dick");
        assert!(!overflows(&second));
        assert_ne!(
            row_titles(&first),
            row_titles(&second),
            "the notes did not turn"
        );
        assert!(
            second.nodes.iter().any(|node| matches!(
                node,
                kobo_ui::Node::Section { title, .. } if title == "Bookmarks"
            )),
            "the second page of bookmarks is under no heading"
        );
    }

    /// A note leads back to its passage even when nothing else marks it.
    ///
    /// An application handed hashed identifiers goes through `act_on`, which
    /// only answers names it was told about. Notes were never among them, so
    /// a note on an unmarked paragraph was a row that did nothing.
    #[test]
    fn a_note_on_an_unmarked_paragraph_can_be_followed() {
        let mut reader = Reader::open(long_contents(), Memory::default(), &panel());
        let passage = TextPosition {
            block: 101,
            offset: 0,
        };
        reader
            .create_annotation(
                1,
                TextRange {
                    start: passage,
                    end: TextPosition {
                        block: 101,
                        offset: 9,
                    },
                },
                Some("Ahab"),
                &panel(),
            )
            .expect("a note");
        reader.act(action::HIGHLIGHTS, &panel());

        let go = kobo_sdk::action_id(&format!("{}101", action::GO));
        assert_eq!(reader.act_on(go, &panel()), Outcome::Save);
        assert!(
            reader.page().iter().any(|piece| piece.block == 101),
            "the note did not lead to its passage"
        );
    }

    fn banners(screen: &kobo_ui::Screen) -> Vec<(BannerLevel, String)> {
        screen
            .nodes
            .iter()
            .filter_map(|node| match node {
                kobo_ui::Node::Banner { level, text, .. } => Some((*level, text.clone())),
                _ => None,
            })
            .collect()
    }

    #[test]
    fn the_last_page_says_it_is_the_end_quietly_and_without_calling_it_a_book() {
        // The same reader shows articles, papers and feed items. Reaching
        // the end of one is news, not trouble, and it is not a book.
        let mut reader = reader(20);
        while reader.forward() {}
        reader.act(action::FORWARD, &panel());
        let said = banners(&reader.screen("An article"));
        assert_eq!(
            said,
            vec![(BannerLevel::Info, "This is the end.".to_owned())]
        );
        reader.go_to(0, &panel());
        reader.act(action::BACK, &panel());
        assert!(banners(&reader.screen("An article")).is_empty());
    }

    #[test]
    fn extra_page_turns_leave_the_first_and_last_book_screens_unchanged() {
        let mut epub = book(20);
        epub.is_epub = true;
        let prose = "The light shone across the water.\n\n".repeat(60);
        for document in [
            epub,
            kobo_doc::markdown::parse(&prose),
            kobo_doc::text::parse(&prose),
        ] {
            for full_page in [true, false] {
                let memory = Memory {
                    full_page,
                    ..Memory::default()
                };
                let mut reader = Reader::open(document.clone(), memory, &panel());
                assert!(reader.page_count() > 1);
                for turn in [action::BACK, action::FORWARD] {
                    if turn == action::FORWARD {
                        while reader.forward() {}
                    }
                    let before = reader.screen("Book");
                    let place = reader.memory().clone();
                    for _ in 0..3 {
                        assert_eq!(reader.act(turn, &panel()), Outcome::Repaint);
                        assert_eq!(reader.screen("Book"), before);
                        assert_eq!(reader.memory(), &place);
                    }
                }
            }
        }
    }

    #[test]
    fn a_refusal_is_still_said_as_a_warning() {
        let mut reader = reader(20);
        reader.report("That is the largest size.");
        let said = banners(&reader.screen("A book"));
        assert_eq!(said[0].0, BannerLevel::Attention);
    }

    #[test]
    fn each_bookmark_in_the_notes_names_the_page_it_goes_to() {
        // Two bookmarks under the same heading read alike by their words
        // alone, so each row says its page as well.
        let mut reader = reader(200);
        reader.forward();
        reader.forward();
        reader.toggle_bookmark();
        let third = reader.page_number();
        reader.forward();
        reader.forward();
        reader.toggle_bookmark();
        let fifth = reader.page_number();
        reader.act(action::HIGHLIGHTS, &panel());
        let rows = texts(&reader.screen("A book"));
        for page in [third, fifth] {
            assert!(
                rows.iter().any(|row| row == &format!("Page {page}")),
                "no row for the bookmark on page {page}: {rows:?}"
            );
        }
        // And the row goes to that page, not to where its paragraph began.
        let block = *reader.memory().bookmarks.iter().next().unwrap();
        let go = kobo_sdk::action_id(&format!("{}{block}", action::PLACE));
        assert_eq!(reader.act_on(go, &panel()), Outcome::Save);
        assert_eq!(reader.page_number(), third);
        assert_eq!(reader.chrome(), Chrome::Hidden);
    }

    #[test]
    fn back_to_the_book_from_the_notes_or_the_marking_list_puts_every_panel_away() {
        // It used to open the type panel, which left the page keys dead
        // until the reader found a second way to close it.
        for list in [action::HIGHLIGHTS, action::MARKING] {
            let mut reader = reader(40);
            reader.act(action::CONTROLS, &panel());
            reader.act(list, &panel());
            assert_ne!(reader.chrome(), Chrome::Hidden);
            let back = kobo_sdk::action_id(action::BOOK);
            assert_eq!(reader.act_on(back, &panel()), Outcome::Repaint);
            assert_eq!(reader.chrome(), Chrome::Hidden, "from {list}");
            assert!(reader.screen("A book").overlay.is_none(), "from {list}");
        }
    }

    #[test]
    fn the_bookmark_control_shows_whether_this_page_is_bookmarked() {
        // The ribbon and its label both follow the saved state.
        let bookmark_cell = |reader: &Reader| {
            let screen = reader.screen("A book");
            let overlay = screen.overlay.expect("the controls are open");
            overlay
                .nodes
                .iter()
                .find_map(|node| match node {
                    kobo_ui::Node::Grid { cells, .. } => cells
                        .iter()
                        .find(|cell| cell.action == kobo_sdk::action_id(action::BOOKMARK))
                        .cloned(),
                    _ => None,
                })
                .expect("a bookmark control")
        };
        let mut reader = reader(40);
        reader.act(action::CONTROLS, &panel());
        assert!(!bookmark_cell(&reader).selected);
        reader.act(action::BOOKMARK, &panel());
        assert!(bookmark_cell(&reader).selected);
        reader.act(action::BOOKMARK, &panel());
        assert!(!bookmark_cell(&reader).selected);
    }
}

/// What a web article sent to the reader asks of it: listings, small print,
/// figures one after another, tables, and pictures that nearly fit.
#[cfg(test)]
mod article_tests {
    use super::{Kind, Locator, Memory, Piece, Reader};
    use kobo_doc::{Block, BlockStyle, Document, RichBlock};
    use std::collections::BTreeMap;

    fn panel() -> kobo_ui::DisplayMetrics {
        kobo_ui::CLARA_BW_METRICS
    }

    fn styled(style: BlockStyle) -> RichBlock {
        RichBlock {
            spans: Vec::new(),
            style,
        }
    }

    fn paragraphs(count: usize) -> Vec<Block> {
        (0..count)
            .map(|n| Block::Paragraph(format!("Paragraph number {n} of the story.")))
            .collect()
    }

    fn plate(name: &str) -> Block {
        Block::Picture {
            name: name.into(),
            alt: "A harbour".into(),
            illustration: true,
        }
    }

    fn with_pictures(document: Document, sizes: &[(&str, u32, u32)]) -> Reader {
        let mut reader = Reader::open(document, Memory::default(), &panel());
        let pictures: BTreeMap<String, kobo_ui::TilePicture> = sizes
            .iter()
            .zip(1..)
            .map(|((name, width, height), handle)| {
                (
                    (*name).to_owned(),
                    kobo_ui::TilePicture::new(kobo_ui::PictureHandle(handle), *width, *height),
                )
            })
            .collect();
        reader.set_pictures(pictures, &panel());
        reader
    }

    /// Every page of the book, each checked to be one the renderer draws.
    fn pages_drawn(reader: &mut Reader) -> Vec<Vec<Piece>> {
        let mut pages = Vec::new();
        loop {
            let problems = reader.screen("An article").validate(&panel());
            assert!(
                problems.is_empty(),
                "page {}: {problems:?}",
                pages.len() + 1
            );
            pages.push(reader.page().to_vec());
            if !reader.forward() {
                return pages;
            }
        }
    }

    /// The nodes the document itself is drawn with, without the line at the
    /// foot of the page that says where it is.
    fn shown(reader: &Reader) -> Vec<&'static str> {
        reader
            .screen("An article")
            .nodes
            .iter()
            .take_while(|node| !matches!(node, kobo_sdk::Node::Flex { .. }))
            .map(|node| match node {
                kobo_sdk::Node::Spacer { .. } => "space",
                kobo_sdk::Node::Picture { .. } => "picture",
                kobo_sdk::Node::Divider { .. } => "rule",
                kobo_sdk::Node::Table { .. } => "table",
                kobo_sdk::Node::Quote {
                    role: kobo_sdk::QuoteRole::Byline,
                    ..
                } => "small",
                kobo_sdk::Node::Quote {
                    role: kobo_sdk::QuoteRole::Command | kobo_sdk::QuoteRole::Listing(_),
                    ..
                } => "listing",
                _ => "prose",
            })
            .collect()
    }

    #[test]
    fn a_listing_is_set_in_a_panel_of_fixed_pitch_and_goes_over_a_page_as_two_panels() {
        let listing = (0..120)
            .map(|line| format!("let line_{line} = {line};"))
            .collect::<Vec<_>>()
            .join("\n");
        let document = Document {
            blocks: vec![
                Block::Paragraph("Before the listing.".into()),
                Block::Preformatted(listing),
                Block::Preformatted("A verse\n  set as written".into()),
            ],
            rich: std::iter::once((
                1,
                styled(BlockStyle {
                    fixed_pitch: true,
                    ..BlockStyle::default()
                }),
            ))
            .collect(),
            ..Document::default()
        };
        let mut reader = Reader::open(document, Memory::default(), &panel());
        assert_eq!(shown(&reader), ["prose", "listing"]);
        let pages = pages_drawn(&mut reader);
        assert!(pages.len() > 1, "the listing has to go over a page");
        let lines: usize = pages
            .iter()
            .flatten()
            .filter(|piece| piece.kind == Kind::Listing)
            .map(|piece| piece.text.lines().count())
            .sum();
        assert_eq!(lines, 120, "every line of the listing is on some page");
        assert!(
            pages
                .iter()
                .flatten()
                .any(|piece| piece.kind == Kind::Preformatted),
            "text that only keeps its line breaks is not a listing"
        );
    }

    #[test]
    fn a_paragraph_of_small_print_is_set_small_and_charged_for_the_room_it_takes() {
        let mut blocks = vec![Block::Paragraph("The Harbour Gazette".into())];
        blocks.extend(paragraphs(3));
        let mut rich: BTreeMap<usize, RichBlock> = BTreeMap::new();
        rich.insert(
            0,
            styled(BlockStyle {
                small_print: true,
                ..BlockStyle::default()
            }),
        );
        // A page of nothing but small print, so a line charged short of
        // what is drawn would run the last of them off the foot.
        for at in 4..90 {
            blocks.push(Block::Paragraph(format!(
                "Saved line {at} of the small print."
            )));
            rich.insert(
                at,
                styled(BlockStyle {
                    small_print: true,
                    ..BlockStyle::default()
                }),
            );
        }
        let document = Document {
            blocks,
            rich,
            ..Document::default()
        };
        let mut reader = Reader::open(document, Memory::default(), &panel());
        assert_eq!(shown(&reader)[..2], ["small", "prose"]);
        let pages = pages_drawn(&mut reader);
        assert!(pages.len() > 1);
    }

    #[test]
    fn two_figures_in_a_row_are_set_apart_and_each_caption_stays_close_under_its_own() {
        let document = Document {
            blocks: vec![
                Block::Paragraph("Before.".into()),
                plate("one.jpg"),
                Block::Caption("The first.".into()),
                plate("two.jpg"),
                plate("three.jpg"),
                Block::Caption("The third.".into()),
                Block::Paragraph("After.".into()),
            ],
            ..Document::default()
        };
        let reader = with_pictures(
            document,
            &[
                ("one.jpg", 600, 200),
                ("two.jpg", 600, 200),
                ("three.jpg", 600, 200),
            ],
        );
        assert_eq!(
            shown(&reader),
            [
                "prose", "space", "picture", "small", "space", "picture", "space", "picture",
                "small", "space", "prose"
            ]
        );
    }

    #[test]
    fn a_picture_that_misses_the_foot_of_a_page_by_a_little_is_set_smaller_and_stays() {
        // Twelve short paragraphs leave more than two thirds of the room a
        // full plate wants and less than all of it.
        let mut blocks = paragraphs(12);
        blocks.push(plate("tall.jpg"));
        blocks.push(Block::Caption("A cathedral tower at dawn.".into()));
        blocks.push(Block::Paragraph("After.".into()));
        let mut reader = with_pictures(
            Document {
                blocks,
                ..Document::default()
            },
            &[("tall.jpg", 600, 4000)],
        );
        let pages = pages_drawn(&mut reader);
        let first = &pages[0];
        let picture = first
            .iter()
            .find(|piece| piece.kind == Kind::Picture)
            .expect("the picture stayed on the first page");
        assert!(
            picture
                .plate_mm
                .is_some_and(|mm| (super::MIN_SHRUNK_PLATE_MM..super::MAX_PICTURE_MM).contains(&mm)),
            "{:?}",
            picture.plate_mm
        );
        assert!(
            first.iter().any(|piece| piece.kind == Kind::Caption),
            "and its caption with it"
        );
    }

    #[test]
    fn an_equation_that_misses_the_foot_of_a_page_goes_over_at_its_own_size() {
        // The same page as above, where a photograph would have been set
        // smaller. An equation is already the size of the words.
        let name = format!("{}0", kobo_doc::FORMULA_PICTURE_PREFIX);
        let mut blocks = paragraphs(12);
        blocks.push(Block::Picture {
            name: name.clone(),
            alt: "a = b".into(),
            illustration: false,
        });
        blocks.push(Block::Paragraph("After.".into()));
        let mut reader = with_pictures(
            Document {
                blocks,
                ..Document::default()
            },
            &[(&name, 600, 4000)],
        );
        let pages = pages_drawn(&mut reader);
        let equation = |page: &[Piece]| {
            page.iter()
                .find(|piece| piece.kind == Kind::Picture)
                .map(|piece| piece.plate_mm)
        };
        assert_eq!(equation(&pages[0]), None, "not on the first page");
        assert_eq!(equation(&pages[1]), Some(None), "and whole on the next");
    }

    #[test]
    fn a_picture_that_would_lose_a_third_of_itself_goes_over_whole() {
        let mut blocks = paragraphs(20);
        blocks.push(plate("tall.jpg"));
        let mut reader = with_pictures(
            Document {
                blocks,
                ..Document::default()
            },
            &[("tall.jpg", 600, 4000)],
        );
        let pages = pages_drawn(&mut reader);
        assert!(pages[0].iter().all(|piece| piece.kind != Kind::Picture));
        let picture = pages[1].first().expect("a second page");
        assert_eq!(picture.kind, Kind::Picture);
        assert_eq!(picture.plate_mm, None);
    }

    #[test]
    fn the_rule_under_a_headline_is_followed_by_its_picture_or_by_the_story() {
        let (mut smaller, mut waited) = (0, 0);
        for lines in 1..30 {
            let mut blocks = vec![Block::Heading {
                level: 1,
                text: "A headline long enough to run over three lines of the panel it is set on"
                    .into(),
            }];
            blocks.extend(paragraphs(lines));
            blocks.push(Block::Rule);
            blocks.push(plate("lead.jpg"));
            blocks.push(Block::Caption("The harbour at low water.".into()));
            blocks.extend(paragraphs(3));
            let mut reader = with_pictures(
                Document {
                    blocks,
                    ..Document::default()
                },
                &[("lead.jpg", 1072, 579)],
            );
            let pages = pages_drawn(&mut reader);
            for page in &pages {
                let kinds: Vec<Kind> = page.iter().map(|piece| piece.kind).collect();
                let Some(rule) = kinds.iter().position(|kind| *kind == Kind::Rule) else {
                    continue;
                };
                match kinds.get(rule + 1) {
                    Some(Kind::Picture) if page[rule + 1].plate_mm.is_some() => smaller += 1,
                    Some(Kind::Picture) => {}
                    Some(Kind::Body) => waited += 1,
                    other => panic!("{lines} paragraphs above, {other:?} under the rule"),
                }
            }
        }
        assert!(smaller > 0, "some opening sets its picture smaller to stay");
        assert!(
            waited > 0,
            "and some opening starts the story under the rule"
        );
    }

    /// The kinds on each page and the blocks they came from, in the order
    /// they are read.
    fn read_in_order(pages: &[Vec<Piece>]) -> Vec<(Kind, Locator)> {
        let mut read: Vec<(Kind, Locator)> = Vec::new();
        for piece in pages.iter().flatten() {
            if read.last() != Some(&(piece.kind, piece.block)) {
                read.push((piece.kind, piece.block));
            }
        }
        read
    }

    #[test]
    fn a_picture_with_no_room_waits_for_the_next_page_and_the_story_fills_this_one() {
        let mut blocks = paragraphs(20);
        blocks.push(plate("tall.jpg"));
        blocks.push(Block::Caption("A cathedral tower at dawn.".into()));
        blocks.extend(paragraphs(30));
        let count = blocks.len();
        let mut reader = with_pictures(
            Document {
                blocks,
                ..Document::default()
            },
            &[("tall.jpg", 600, 4000)],
        );
        let pages = pages_drawn(&mut reader);
        assert!(pages[0].iter().all(|piece| piece.kind != Kind::Picture));
        assert!(
            pages[0].iter().any(|piece| piece.block > 20),
            "the paragraphs after the picture carry on under the ones before it"
        );
        let second: Vec<Kind> = pages[1].iter().map(|piece| piece.kind).collect();
        let picture = second
            .iter()
            .position(|kind| *kind == Kind::Picture)
            .expect("the picture is on the page after the one it had no room on");
        assert_eq!(second.get(picture + 1), Some(&Kind::Caption));
        assert_eq!(pages[1][picture].plate_mm, None, "at its own size");
        // Every block is read once, the picture and its caption included.
        let mut blocks: Vec<Locator> = read_in_order(&pages)
            .iter()
            .map(|(_, block)| *block)
            .collect();
        blocks.sort_unstable();
        blocks.dedup();
        assert_eq!(blocks.len(), count);
    }

    #[test]
    fn a_picture_does_not_wait_past_a_heading_a_table_or_another_picture() {
        let stops = [
            Block::Heading {
                level: 2,
                text: "The next section".into(),
            },
            Block::Row {
                cells: vec!["Tide".into(), "Height".into()],
                header: false,
            },
            plate("other.jpg"),
            Block::Rule,
        ];
        for stop in stops {
            let mut blocks = paragraphs(20);
            blocks.push(plate("tall.jpg"));
            blocks.push(Block::Caption("A cathedral tower at dawn.".into()));
            blocks.push(stop.clone());
            blocks.extend(paragraphs(30));
            let mut reader = with_pictures(
                Document {
                    blocks,
                    ..Document::default()
                },
                &[("tall.jpg", 600, 4000), ("other.jpg", 600, 300)],
            );
            let read: Vec<Locator> = read_in_order(&pages_drawn(&mut reader))
                .iter()
                .map(|(_, block)| *block)
                .collect();
            assert_eq!(
                read[..=21],
                (0..=21).collect::<Vec<Locator>>(),
                "up to {stop:?} the book is read in its own order"
            );
        }
    }

    #[test]
    fn a_formula_on_its_own_line_never_waits() {
        let mut blocks = paragraphs(20);
        blocks.push(Block::Picture {
            name: "formula.png".into(),
            alt: "x squared".into(),
            illustration: false,
        });
        blocks.extend(paragraphs(30));
        let mut reader = with_pictures(
            Document {
                blocks,
                ..Document::default()
            },
            &[("formula.png", 600, 4000)],
        );
        let read: Vec<Locator> = read_in_order(&pages_drawn(&mut reader))
            .iter()
            .map(|(_, block)| *block)
            .collect();
        assert!(read.windows(2).all(|pair| pair[0] < pair[1]), "{read:?}");
    }

    /// A listing of `lines` lines, each too long for the column, so that
    /// the wrapper breaks every one of them.
    fn long_lined_listing(lines: usize) -> String {
        (0..lines)
            .map(|line| {
                format!(
                    "let reading_{line} = tide_gauge.height_at(station_{line}, hour_{line}) \
                     + correction_for(pressure_{line}, wind_{line});"
                )
            })
            .collect::<Vec<_>>()
            .join("\n")
    }

    fn fixed_pitch_at(block: usize) -> BTreeMap<usize, RichBlock> {
        std::iter::once((
            block,
            styled(BlockStyle {
                fixed_pitch: true,
                ..BlockStyle::default()
            }),
        ))
        .collect()
    }

    /// Twenty paragraphs, a picture with no room under them and its
    /// caption, then `after`: the picture is block 20 and `after` starts at
    /// block 22.
    fn story_with_a_picture_that_waits(after: Vec<Block>) -> Vec<Block> {
        let mut blocks = paragraphs(20);
        blocks.push(plate("tall.jpg"));
        blocks.push(Block::Caption("A cathedral tower at dawn.".into()));
        blocks.extend(after);
        blocks
    }

    #[test]
    fn a_picture_that_waits_heads_the_next_page_though_the_paragraph_after_it_runs_on_for_pages() {
        let long = (0..1500)
            .map(|word| format!("word{word}"))
            .collect::<Vec<_>>()
            .join(" ");
        let mut after = vec![Block::Paragraph(long.clone())];
        after.extend(paragraphs(3));
        let mut reader = with_pictures(
            Document {
                blocks: story_with_a_picture_that_waits(after),
                ..Document::default()
            },
            &[("tall.jpg", 600, 4000)],
        );
        let pages = pages_drawn(&mut reader);
        let holding: Vec<usize> = pages
            .iter()
            .enumerate()
            .filter(|(_, page)| page.iter().any(|piece| piece.block == 22))
            .map(|(number, _)| number)
            .collect();
        assert!(
            holding.len() >= 3 && holding[0] == 0,
            "the paragraph starts under the story and runs over several pages: {holding:?}"
        );
        let kinds: Vec<(Kind, Locator)> = pages[1]
            .iter()
            .map(|piece| (piece.kind, piece.block))
            .collect();
        assert_eq!(
            kinds[..3],
            [(Kind::Picture, 20), (Kind::Caption, 21), (Kind::Body, 22)],
            "the picture heads the page after the one it had no room on"
        );
        // And the paragraph it came into the middle of is all there, once
        // and in order.
        let read: Vec<&str> = pages
            .iter()
            .flatten()
            .filter(|piece| piece.block == 22)
            .flat_map(|piece| piece.text.split_whitespace())
            .collect();
        assert_eq!(read, long.split_whitespace().collect::<Vec<_>>());
    }

    #[test]
    fn a_picture_that_waits_heads_the_next_page_though_the_listing_after_it_runs_on_for_pages() {
        let listing = (0..150)
            .map(|line| format!("let line_{line} = {line};"))
            .collect::<Vec<_>>()
            .join("\n");
        let mut reader = with_pictures(
            Document {
                blocks: story_with_a_picture_that_waits(vec![Block::Preformatted(listing)]),
                rich: fixed_pitch_at(22),
                ..Document::default()
            },
            &[("tall.jpg", 600, 4000)],
        );
        let pages = pages_drawn(&mut reader);
        assert!(
            pages[0].iter().any(|piece| piece.block == 22),
            "the listing starts under the story"
        );
        assert!(pages.len() >= 4, "and runs over several pages");
        let kinds: Vec<(Kind, Locator)> = pages[1]
            .iter()
            .map(|piece| (piece.kind, piece.block))
            .collect();
        assert_eq!(
            kinds[..3],
            [
                (Kind::Picture, 20),
                (Kind::Caption, 21),
                (Kind::Listing, 22)
            ],
            "the picture heads the page after the one it had no room on"
        );
        let lines: Vec<&str> = pages
            .iter()
            .flatten()
            .filter(|piece| piece.block == 22)
            .flat_map(|piece| piece.text.lines())
            .collect();
        assert_eq!(lines.len(), 150, "every line of the listing, once");
        assert!(
            lines
                .iter()
                .enumerate()
                .all(|(line, text)| *text == format!("let line_{line} = {line};")),
            "and in order"
        );
    }

    /// A story whose picture waits, with a link in an early paragraph, in
    /// the picture's caption, in the paragraph after it and in a late one.
    fn story_with_links() -> Reader {
        let link = |block: usize, text: &str| kobo_doc::Link {
            block,
            at: None,
            text: text.into(),
            target: format!("note-{block}"),
        };
        let mut after = vec![Block::Paragraph(
            "The first reading is in the appendix.".into(),
        )];
        after.extend(paragraphs(40));
        let mut blocks = story_with_a_picture_that_waits(after);
        blocks[21] = Block::Caption("A cathedral tower at dawn, from the survey.".into());
        let document = Document {
            links: vec![
                link(3, "number 3"),
                link(21, "the survey"),
                link(22, "the appendix"),
                link(40, "number 17"),
            ],
            anchors: [3, 21, 22, 40]
                .into_iter()
                .map(|block| (format!("note-{block}"), 60))
                .collect(),
            blocks,
            ..Document::default()
        };
        with_pictures(document, &[("tall.jpg", 600, 4000)])
    }

    fn links_offered(reader: &Reader) -> Vec<String> {
        reader
            .links_here()
            .into_iter()
            .map(|(text, _)| text)
            .collect()
    }

    #[test]
    fn a_page_offers_the_links_of_the_blocks_on_it_and_of_no_block_it_read_past() {
        let mut reader = story_with_links();
        // The first page reads on past the picture, which is not on it, so
        // neither is the link in its caption.
        assert_eq!(links_offered(&reader), ["number 3", "the appendix"]);
        assert!(reader.forward());
        assert!(
            links_offered(&reader).contains(&"the survey".to_owned()),
            "the caption's link is offered on the page the caption is on"
        );
    }

    #[test]
    fn a_page_whose_last_block_comes_before_its_first_in_the_book_still_offers_its_links() {
        let mut reader = story_with_links();
        // Prose, then the picture that waited and its caption.
        let piece = |block: Locator| {
            reader
                .pages
                .iter()
                .flatten()
                .find(|piece| piece.block == block)
                .cloned()
                .expect("the block is on some page")
        };
        reader.pages = vec![vec![piece(22), piece(20), piece(21)]];
        reader.page = 0;
        assert_eq!(links_offered(&reader), ["the survey", "the appendix"]);
    }

    #[test]
    fn a_place_in_a_listing_whose_lines_were_broken_is_kept_through_closing_and_resizing() {
        let listing = long_lined_listing(60);
        let document = Document {
            blocks: vec![
                Block::Paragraph("Before the listing.".into()),
                Block::Preformatted(listing.clone()),
                Block::Paragraph("After the listing.".into()),
            ],
            rich: fixed_pitch_at(1),
            ..Document::default()
        };
        let mut reader = Reader::open(document.clone(), Memory::default(), &panel());
        let pages = pages_drawn(&mut reader);
        let fragments: Vec<&Piece> = pages
            .iter()
            .flatten()
            .filter(|piece| piece.kind == Kind::Listing)
            .collect();
        assert!(fragments.len() >= 3, "the listing runs over several pages");
        assert!(
            fragments
                .iter()
                .any(|piece| piece.text.lines().count() > piece.text.matches("let ").count()),
            "its lines are broken to fit the column"
        );
        // Every fragment knows where in the listing it starts.
        let mut before = None;
        for piece in &fragments {
            let start = piece
                .source_offset
                .and_then(|start| usize::try_from(start).ok())
                .expect("a fragment of the listing knows where it starts");
            let first = piece.text.lines().next().unwrap_or_default();
            assert!(listing[start..].starts_with(first), "{start}: {first}");
            assert!(before < Some(start), "each starts after the one before");
            before = Some(start);
        }

        // Left on the third page of it, the book opens there again.
        let mut reader = Reader::open(document.clone(), Memory::default(), &panel());
        assert!(reader.forward() && reader.forward());
        let left = reader.page().to_vec();
        let memory = reader.memory().clone();
        assert_eq!((memory.at, left[0].kind), (1, Kind::Listing));
        assert!(memory.within > 0, "the place is inside the listing");
        let reopened = Reader::open(document.clone(), memory.clone(), &panel());
        assert_eq!(reopened.page(), left.as_slice());

        // And at a larger size it opens on the page that holds those lines,
        // which is not the first page of the listing.
        let larger = Reader::open(
            document,
            Memory {
                scale: kobo_ui::TextScale::Large,
                ..memory.clone()
            },
            &panel(),
        );
        let shown = larger
            .page()
            .iter()
            .find(|piece| piece.kind == Kind::Listing)
            .and_then(|piece| piece.source_offset)
            .expect("a page of the listing");
        assert!(
            shown > 0 && shown <= memory.within,
            "{shown} against {}",
            memory.within
        );
    }

    #[test]
    fn a_highlight_in_a_listing_lands_on_its_words_in_the_broken_lines() {
        // The wrapper broke the line at the run of spaces and dropped them.
        let source = "alpha beta   gamma delta";
        let runs = super::runs_in_source(source, 0, "alpha beta\ngamma delta", Some(0))
            .expect("both lines are in the listing");
        let placed: Vec<(usize, usize, usize)> = runs
            .iter()
            .map(|run| (run.within, run.source, run.length))
            .collect();
        assert_eq!(placed, [(0, 0, 10), (11, 13, 11)]);
        assert!(
            super::runs_in_source(source, 0, "alpha beta\ngamma delta", None).is_none(),
            "looked for as one stretch of prose, the piece is not there"
        );
    }

    #[test]
    fn a_rule_is_never_left_at_the_foot_of_a_page_with_what_it_introduces_overleaf() {
        for before in 10..40 {
            let mut blocks = paragraphs(before);
            blocks.push(Block::Rule);
            blocks.push(Block::Paragraph("Saved from example.org/the-story".into()));
            let mut reader = Reader::open(
                Document {
                    blocks,
                    ..Document::default()
                },
                Memory::default(),
                &panel(),
            );
            for page in pages_drawn(&mut reader) {
                assert_ne!(
                    page.last().map(|piece| piece.kind),
                    Some(Kind::Rule),
                    "after {before} paragraphs the rule closed a page"
                );
            }
        }
    }

    fn row(header: bool, cells: &[&str]) -> Block {
        Block::Row {
            header,
            cells: cells.iter().map(|cell| (*cell).to_owned()).collect(),
        }
    }

    #[test]
    fn the_row_that_names_a_tables_columns_is_never_left_alone_at_the_foot_of_a_page() {
        let wide = [
            "Maker",
            "Model",
            "Intro year",
            "Screen size",
            "Self-lit",
            "Screen type",
            "Weight",
            "Screen pixels",
            "Pixel density",
            "Touch screen",
            "Page-turn buttons",
            "Storage",
        ];
        let values = [
            "Harbour Works",
            "Reader Six",
            "2016",
            "6 in",
            "Yes",
            "Electrophoretic",
            "180 g",
            "1072 by 1448",
            "300 ppi",
            "Yes",
            "None",
            "8 GB",
        ];
        // Stacked, where the heading row is not drawn, and in columns.
        for (head, cells) in [(&wide[..], &values[..]), (&wide[..3], &values[..3])] {
            for before in 0..30 {
                let mut blocks = paragraphs(before);
                blocks.push(row(true, head));
                blocks.extend((0..6).map(|_| row(false, cells)));
                let mut reader = Reader::open(
                    Document {
                        blocks,
                        ..Document::default()
                    },
                    Memory::default(),
                    &panel(),
                );
                for page in pages_drawn(&mut reader) {
                    assert_ne!(
                        page.last().map(|piece| piece.kind),
                        Some(Kind::Row { header: true }),
                        "after {before} paragraphs the heading row closed a page"
                    );
                }
            }
        }
    }

    #[test]
    fn a_table_that_is_only_its_heading_row_is_drawn_as_that_row() {
        let cells: Vec<String> = (0..12)
            .map(|column| format!("Column heading number {column}"))
            .collect();
        let document = Document {
            blocks: vec![
                Block::Paragraph("Before.".into()),
                Block::Row {
                    header: true,
                    cells,
                },
                Block::Paragraph("After.".into()),
            ],
            ..Document::default()
        };
        let mut reader = Reader::open(document, Memory::default(), &panel());
        assert_eq!(shown(&reader), ["prose", "table", "prose"]);
        pages_drawn(&mut reader);
    }

    #[test]
    fn a_row_taller_than_the_page_is_set_as_paragraphs_and_the_rows_after_it_as_a_table() {
        let chapter = "The tide comes in twice a day, pulled by the moon. ".repeat(160);
        let document = Document {
            blocks: vec![
                Block::Paragraph("Before.".into()),
                row(false, &[&chapter, "Other pages"]),
                row(false, &["North", "4 m"]),
                row(false, &["South", "2 m"]),
                Block::Paragraph("After.".into()),
            ],
            ..Document::default()
        };
        let mut reader = Reader::open(document, Memory::default(), &panel());
        let pages = pages_drawn(&mut reader);
        assert!(pages.len() > 2, "the chapter runs over several pages");
        let words: usize = pages
            .iter()
            .flatten()
            .filter(|piece| piece.block == 1)
            .map(|piece| piece.text.split_whitespace().count())
            .sum();
        assert_eq!(
            words,
            chapter.split_whitespace().count() + 2,
            "every word of both cells is on some page"
        );
        assert!(pages
            .iter()
            .flatten()
            .filter(|piece| piece.block == 1)
            .all(|piece| piece.kind == Kind::Body));
        assert_eq!(
            pages
                .iter()
                .flatten()
                .filter(|piece| matches!(piece.kind, Kind::Row { .. }))
                .count(),
            2
        );
    }

    #[test]
    fn what_follows_a_list_is_set_apart_from_its_last_item_and_nothing_else_about_it_moves() {
        let item = |text: &str| Block::Item {
            ordered: false,
            text: format!("\u{2022} {text}"),
            depth: 0,
        };
        let mut reader = with_pictures(
            Document {
                blocks: vec![
                    Block::Paragraph("In this article:".into()),
                    item("The quay"),
                    item("The slip"),
                    Block::Heading {
                        level: 3,
                        text: "The quay".into(),
                    },
                    Block::Paragraph("It was rebuilt in the dry summer.".into()),
                    item("A course at a time"),
                    Block::Paragraph("And then it rained.".into()),
                ],
                ..Document::default()
            },
            &[],
        );
        pages_drawn(&mut reader);
        assert_eq!(
            shown(&reader),
            ["prose", "prose", "prose", "space", "prose", "prose", "prose", "space", "prose"]
        );
    }
}
