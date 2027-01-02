//! One reading surface, shared by every application that puts a document on
//! the panel.
//!
//! [`kobo_doc`] turns a file into a [`Document`], and [`kobo_read`] turns a
//! `Document` into pages, a place that survives the book being closed, a table
//! of contents, highlights and a dictionary. Between the two sits a stretch of
//! work that is neither parsing nor reading, and that every application was
//! expected to write for itself: reserving room for the illustrations before
//! any of them have been decoded, decoding them slowly enough that the panel's
//! watchdog stays asleep, handing the pixels to the runtime under the handle
//! the page reserved, and giving all of it back when the book is closed.
//!
//! That stretch is about two hundred and fifty lines, and the first
//! application to need it wrote them. The second application to need it --
//! arXiv, whose papers are HTML with figures in them -- would have written
//! them again, slightly differently, and the device would have had two
//! readers that behaved almost alike. This crate is the seam that stops that:
//! applications hold a [`BookView`], hand it bytes, and get the reader
//! everything else on the device already has.
//!
//! # What it opens
//!
//! Whatever [`kobo_doc::read`] opens, which today is EPUB, HTML, Markdown and
//! plain text, sniffed from the name and the leading bytes. A format added
//! there arrives here without this crate changing; PDF is the one people ask
//! for and the one that has no backend yet, so [`BookView::open_bytes`] on a
//! PDF fails the same way an unreadable EPUB does rather than pretending.
//!
//! # Pictures that are not in the file
//!
//! An EPUB carries its illustrations inside the container, so a book opens
//! with every plate already in hand. A web page does not: `<img src="x1.png">`
//! is a promise to fetch something, and [`kobo_doc::html`] leaves
//! [`Document::images`] empty because a parser is not allowed to touch the
//! network. Such a document opens immediately with its figures standing in as
//! their own descriptions, and the application fetches the names
//! [`BookView::missing_pictures`] gives it, hands each one back through
//! [`BookView::provide_picture`], and calls [`BookView::settle_pictures`] when
//! the batch is done. The book is measured once more at that point, and the
//! reader stays on the block they were reading rather than the page number
//! that block used to be on.

use std::collections::{BTreeMap, VecDeque};
use std::time::{Duration, Instant};

pub mod comic;
#[cfg(feature = "raster")]
mod diagrams;
mod figures;
pub mod illustrations;
pub mod offline;
pub mod pdf;
pub mod positions;
mod preview;
pub use figures::shrunk_photo;
#[cfg(feature = "raster")]
mod vectors;

use kobo_doc::{epub::FIXED_PREFIX, Block, Document, FORMULA_PICTURE_EM, FORMULA_PICTURE_PREFIX};
use kobo_read::{Memory, Outcome, Reader};
use kobo_sdk::{
    Context, DisplayMetrics, PictureHandle, Screen, Task, TaskId, TaskOutcome, TilePicture,
};

/// The most pictures one document may have room reserved for.
///
/// Every one costs a handle in the runtime and a decode on a processor that
/// takes about a quarter of a second over each. An illustrated children's book
/// is a few dozen; a paper is a dozen. A container that names four hundred is
/// either a gallery or a mistake, and either way the sixty-fifth plate is not
/// the thing standing between somebody and the page they wanted.
pub const MAX_PICTURES: usize = 64;

/// The handle illustrations are numbered from.
///
/// An application draws other things through the same runtime -- a shelf of
/// covers, an icon strip -- and those hold handles of their own. Book plates
/// start high enough to leave room underneath, and an application that already
/// numbers its own pictures past this can move them with
/// [`BookView::numbered_from`].
pub const PICTURE_HANDLE_BASE: u32 = 1_000;

/// The most a single fetch can carry. Large PNGs arrive in bounded
/// byte ranges and are reduced by scanline, independently of this limit.
pub const MAX_PICTURE_BYTES: u32 = 4 * 1024 * 1024;

/// Compressed figures stay in memory for page turns. Bound their combined
/// cost too, since one document can name dozens of print-sized plates.
const MAX_FIGURE_SOURCES: usize = 80 * 1024 * 1024;

/// The longest a picture's address may be.
const MAX_PICTURE_NAME: usize = 512;

/// How long one pass may spend typesetting formulae.
///
/// Chosen by subtraction from the runtime's 250 ms callback deadline. A pass
/// that spends its budget still finishes the formula it is on, which is 4.7 ms
/// on a Clara BW; a pass that empties the queue then measures the batch, which
/// is one repagination -- 4.8 ms here for a 73-page paper, and about twenty
/// times that on the reader. Sixty milliseconds of drawing leaves a third of
/// the deadline unspent in the worst of those.
///
/// Lower would be safer and slower: a whole paper's mathematics is around a
/// second of typesetting on that machine, and every millisecond taken off this
/// is another round trip through the runtime to get through it.
const FORMULA_PASS: Duration = Duration::from_millis(60);

/// How long one pass may spend reading the book for a word.
///
/// The same sixty milliseconds a pass of formulae is given, for the same
/// reason: it is a third of the deadline spent, with the rest left for the
/// block the pass was in the middle of when the clock ran out. A megabyte of
/// novel is read through in about one of these on the reader, so most
/// searches are a single pass and the budget only matters for the long books
/// it exists for.
const FIND_PASS: Duration = Duration::from_millis(60);

/// One formula of the open document, kept for as long as the document is.
///
/// The source and not only the picture, because the picture is drawn for one
/// size of type. A reader who enlarges the words has to get the mathematics
/// enlarged with them, and that means setting it again.
#[cfg_attr(
    not(feature = "raster"),
    allow(dead_code, reason = "only the rasteriser reads formula sources")
)]
#[derive(Debug)]
struct Formula {
    latex: String,
    /// The same formula written out from its markup, for when the source
    /// leans on macros of the author's own.
    alternate: Option<String>,
    /// Whether it shares a line with words.
    inline: bool,
}

/// The type a formula is set to match.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
struct FormulaType {
    em: u32,
    line: u32,
    baseline: u32,
    column: u32,
    /// The tallest the page draws a picture.
    page: u32,
}

impl FormulaType {
    /// The type `reader` is setting its words in on this panel.
    fn of(reader: &Reader, metrics: &DisplayMetrics) -> Self {
        use kobo_ui::{Face::Reading, FontSize::Body};
        let area = if reader.document().is_epub {
            metrics.epub_page_area(true)
        } else {
            metrics.book_page_area(true)
        };
        let pixels = |length: i32| u32::try_from(length).unwrap_or(1).max(1);
        kobo_ui::with_reading_scale(reader.scale(), || {
            let (em, line) = (Body.em_in(Reading), Body.line_height_in(Reading));
            Self {
                em: pixels(em),
                line: pixels(line),
                // Where a serif's baseline falls when nothing can say: the
                // middle of the line, and three tenths of the type below it.
                baseline: pixels(
                    Body.ascent_in(Reading)
                        .unwrap_or_else(|| line / 2 + em * 3 / 10),
                ),
                column: pixels(area.width),
                page: pixels(kobo_read::tallest_picture(metrics, area)),
            }
        })
    }
}

/// Typesets one formula, or nothing when this build cannot draw.
///
/// Without the feature there is no rasteriser and no fonts to draw with, and
/// every formula stays the line of text the document already carries for it.
#[cfg(feature = "raster")]
#[allow(clippy::cast_precision_loss)]
fn draw_formula(formula: &Formula, kind: FormulaType) -> Option<Vec<u8>> {
    let room = kobo_doc::FormulaRoom {
        em: kind.em as f32,
        width: kind.column,
        height: kind.page,
        line: formula.inline.then_some(kobo_doc::FormulaLine {
            height: kind.line,
            baseline: kind.baseline,
        }),
    };
    std::iter::once(&formula.latex)
        .chain(&formula.alternate)
        .find_map(|latex| kobo_doc::draw_formula_in(latex, &room))
}

#[cfg(not(feature = "raster"))]
#[allow(clippy::missing_const_for_fn)]
fn draw_formula(_formula: &Formula, _kind: FormulaType) -> Option<Vec<u8>> {
    None
}

/// The width a plate is fitted into, in millimetres.
const PLATE_WIDTH_MM: u16 = 80;

/// The height a plate is fitted into, in millimetres.
///
/// The ceiling `kobo-read` draws pictures at. Fitted before the pixels are
/// handed over rather than after, because a plate scanned at print resolution
/// is several megabytes the panel has no way to show.
const PLATE_HEIGHT_MM: u16 = 90;

/// How much of the runtime's room for this application's pictures a document
/// may fill with pictures that are not on the page being read.
///
/// The runtime holds eight megabytes of an application's pictures and lets
/// the least recently drawn fall out to make room for a new one, without
/// telling the application it has. A long read clipped from a newspaper
/// carried twenty-four photographs, fourteen megabytes of greys once fitted
/// to the plate's box, and every one was sent the moment it was decoded: the
/// last dozen pushed out the first dozen, and the first pages of the article
/// showed white frames over their captions for as long as it stayed open.
///
/// So the view keeps its own count of what it has handed over and gives back
/// the pictures furthest from the page before the runtime has to choose. Half
/// leaves the other half for whatever else the application draws -- a shelf
/// of covers is still there when the book is closed -- and is four
/// photographs the width of the panel, or six the shape of a newspaper's,
/// which is the page being read and a few turns either side of it.
const PLATE_SHARE: usize = kobo_ui::DEFAULT_PICTURE_BUDGET / 2;

/// How many bytes of words make a web page long enough to lay out in steps.
///
/// Laying out the whole of a 60 page paper takes a Clara BW 390 milliseconds,
/// and it was done again for each batch of formulas that arrived. At this
/// length it is about a hundred, which nobody waits for, and a page laid out
/// whole knows its count from the first.
const LONG_PAGE_TEXT: usize = 64 * 1024;

fn layout_for_page(document: &Document) -> LayoutMode {
    let words: usize = document
        .blocks
        .iter()
        .filter_map(kobo_doc::Block::text)
        .map(str::len)
        .sum();
    if words > LONG_PAGE_TEXT {
        LayoutMode::ToPlace
    } else {
        LayoutMode::Complete
    }
}

/// What a step of the picture pipeline left behind.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Step {
    /// The step was not this view's to take.
    Elsewhere,
    /// Work happened, and nothing on the page in front of anybody changed.
    ///
    /// A plate twenty pages ahead is not a reason to flash an E Ink panel, and
    /// an illustrated book has two dozen of them.
    Quiet,
    /// A picture on the page being read arrived. Draw it.
    Repaint,
}

#[derive(Debug, Default, PartialEq, Eq, Clone, Copy)]
enum LayoutMode {
    #[default]
    Complete,
    Incremental,
    /// From the start as far as the page being read, and the rest between
    /// events. See [`Reader::open_to_place`].
    ToPlace,
}

/// A document, open, with everything it costs the device accounted for.
///
/// Created with [`BookView::new`], filled with [`BookView::open`] or
/// [`BookView::open_bytes`], drawn with [`BookView::screen`], driven with
/// [`BookView::act`] and [`BookView::woke`], and emptied with
/// [`BookView::close`]. A view with no document in it is not an error state:
/// it is what an application holds while somebody is browsing, and every
/// method says so rather than panicking.
#[derive(Debug, Default)]
#[allow(
    clippy::struct_excessive_bools,
    reason = "separate facts about one view, each read on its own"
)]
pub struct BookView {
    layout_task: Option<TaskId>,
    layout_mode: LayoutMode,
    reader: Option<Reader>,
    book_fonts: Vec<kobo_ui::FontHandle>,
    /// The room claimed for each picture, by name.
    ///
    /// Kept rather than handed straight to the reader because a picture that
    /// arrives late has to be merged into what was reserved at open, and the
    /// reader takes the whole map or none of it.
    reserved: BTreeMap<String, TilePicture>,
    /// Source bytes for every picture with room reserved, by name.
    ///
    /// Kept for as long as the document is open rather than thrown away once
    /// a picture has been sent, because the runtime cannot hold every picture
    /// a long article carries and the view lets the far ones go: a picture
    /// given back is decoded again from these when the reader comes near it.
    /// They are the file's own compressed bytes, a fraction of the greys they
    /// become, and every one of them was already held at once while the
    /// document opened.
    sources: BTreeMap<String, Vec<u8>>,
    /// The pictures the runtime is holding for this document, with the bytes
    /// each was charged.
    ///
    /// The runtime never says when it lets a picture go, so this is the
    /// view's own count, kept under [`PLATE_SHARE`] so that the runtime never
    /// has to choose.
    held: BTreeMap<String, usize>,
    /// Every formula of the open document this view typesets, by name.
    formulae: BTreeMap<String, Formula>,
    /// The type the formulae were last set to match.
    formula_type: Option<FormulaType>,
    /// The formulae nothing has typeset yet at the size of the words, in the
    /// order the text refers to them.
    ///
    /// A formula costs 4.7 ms to typeset on the reader and a paper carries
    /// hundreds, so they are drawn here, a few per pass, rather than by the
    /// parser: two hundred formulae is a second of work, and a second spent
    /// inside one callback is a second in which nothing repaints, no touch is
    /// read, and the watchdog counts.
    unset: VecDeque<String>,
    /// A plate read and fitted, waiting for its greys.
    dithering: Option<(String, kobo_image::Picture)>,
    /// The task carrying the pipeline forward, if one is in flight.
    plating: Option<TaskId>,
    /// Bytes handed over for pictures the document could not supply itself,
    /// waiting for [`BookView::settle_pictures`] to measure them.
    offered: BTreeMap<String, Vec<u8>>,
    /// Every handle the runtime is holding pixels against for this document.
    handles: Vec<PictureHandle>,
    /// Whether the last settle changed what is on the page.
    settled: bool,
    /// The next handle to reserve against.
    next_handle: u32,
    /// The handle plates are numbered from.
    base: u32,
    /// Where the open document was fetched from, when it came off the web.
    ///
    /// Every picture it names is resolved against this, and only pictures that
    /// resolve to the same host are asked for, unless [`Self::picture_hosts`]
    /// says otherwise.
    origin: Option<String>,
    /// Where the open document's pictures may come from.
    picture_hosts: PictureHosts,
    /// Pictures named by the document that have still to be asked for.
    wanted: VecDeque<String>,
    /// The fetch in flight, and what it is for.
    fetching: Option<(TaskId, String)>,
    transfer: figures::Transfer,
    diagrams: VecDeque<(String, Vec<u8>)>,
    reducing: Option<(String, figures::Large)>,
    /// An expression exceeded the budget or neither spelling could be drawn.
    formulae_as_text: bool,
    /// The task carrying a search of the book forward, if one is in flight.
    searching: Option<TaskId>,
    /// Whether the application has said it forwards what a copy needs.
    copies: bool,
    /// How the lines of prose end, which every book opened here is given.
    line_ends: Option<kobo_read::LineEnds>,
    /// Whether the application has said it forwards sweeps.
    sweeps: bool,
    /// Whether what is open is gone when the next thing comes.
    passing: bool,
    /// What following a link to the web is called, when the application does
    /// that itself.
    visits: Option<&'static str>,
    /// Whether the application can put the page among the owner's books.
    keeps: bool,
    /// The copy of the reader's notes being made for a computer, while its
    /// screen is up.
    copy: Option<kobo_sdk::exports::Export>,
    /// The title the page was last drawn under.
    ///
    /// A file that does not name itself is known by what its shelf calls it,
    /// and the shelf's name reaches this view only as the title each screen
    /// is drawn with. It is kept so a copy of the notes can be called after
    /// the book rather than after nothing.
    titled: std::cell::RefCell<String>,
}

impl BookView {
    /// An empty view, numbering its plates from [`PICTURE_HANDLE_BASE`].
    #[must_use]
    pub fn new() -> Self {
        Self::numbered_from(PICTURE_HANDLE_BASE)
    }

    /// An empty view, numbering its plates from `base`.
    ///
    /// For an application whose own pictures would otherwise collide with the
    /// book's.
    #[must_use]
    pub fn numbered_from(base: u32) -> Self {
        Self {
            base,
            next_handle: base,
            ..Self::default()
        }
    }

    /// The same view, offering a copy of the reader's notes from the notes
    /// list.
    ///
    /// For an application that forwards its `on_save` answers to
    /// [`BookView::saved`] and its `on_shelf` answers to
    /// [`BookView::shelved`]. A copy is written to the application's own
    /// shelf and offered to a paired computer only once the runtime has
    /// acknowledged it, and those acknowledgements arrive at the application.
    /// One that does not pass them on would leave the copy saying it was
    /// being saved for ever, so the control is not drawn until this is asked
    /// for.
    #[must_use]
    pub fn keeping_copies(mut self) -> Self {
        self.copies = true;
        if let Some(reader) = &mut self.reader {
            reader.offer_copy(true);
        }
        self
    }

    /// The same view, letting a finger held on a word draw a highlight out
    /// across the words after it.
    ///
    /// For an application that forwards `on_text_sweep` to
    /// [`BookView::sweep`]. One that does not would see its reader's words
    /// washed and then forgotten, so pages do not ask for sweeps until this
    /// is asked for.
    #[must_use]
    pub fn sweeping(mut self) -> Self {
        self.sweeps = true;
        if let Some(reader) = &mut self.reader {
            reader.offer_sweeps(true);
        }
        self
    }

    /// The same view, for pages that come and go and are not kept.
    ///
    /// They are read as a book is, without the bookmarks, highlights and
    /// notes a book would have kept. Those would go with the page.
    #[must_use]
    pub fn passing(mut self) -> Self {
        self.passing = true;
        if let Some(reader) = &mut self.reader {
            reader.offer_marks(false);
        }
        self
    }

    /// Says that links to the web are the application's to follow, with what
    /// its button for that says, or that they are not.
    ///
    /// What was chosen is asked of [`Reader::visit`], before the press is
    /// handed on to [`BookView::act`].
    pub fn offer_visits(&mut self, label: Option<&'static str>) {
        self.visits = label;
        if let Some(reader) = &mut self.reader {
            reader.offer_visits(label);
        }
    }

    /// Says whether the application can put what is open among the owner's
    /// books. It answers [`kobo_read::action::KEEP`] itself.
    pub fn offer_keep(&mut self, offered: bool) {
        self.keeps = offered;
        if let Some(reader) = &mut self.reader {
            reader.offer_keep(offered);
        }
    }

    /// A view holding a document somebody else opened.
    ///
    /// For an application that already has a [`Reader`] in hand. Nothing is
    /// reserved and nothing is queued: a document arriving this way draws its
    /// figures as their own descriptions until pictures are offered through
    /// [`BookView::provide_picture`].
    #[must_use]
    pub fn holding(reader: Reader) -> Self {
        Self {
            reader: Some(reader),
            ..Self::new()
        }
    }

    /// Opens whatever `bytes` turn out to be.
    ///
    /// The name is what decides the format when the bytes are ambiguous, so it
    /// is worth passing the real one; `kobo_doc` sniffs the leading bytes
    /// either way. An error here is a file this device cannot read, and the
    /// view is left holding nothing.
    ///
    /// # Errors
    ///
    /// Returns the parse fault when the bytes are not a document this device
    /// knows how to open.
    pub fn open_bytes(
        &mut self,
        context: &mut Context,
        name: &str,
        bytes: &[u8],
        memory: Memory,
    ) -> Result<(), kobo_doc::epub::Fault> {
        let document = kobo_doc::read(name, bytes)?;
        self.open(context, document, memory);
        Ok(())
    }

    /// Opens a document that has already been parsed.
    ///
    /// The pictures the container carried are taken off the document rather
    /// than left on it: the reader owns the document from here, and holding
    /// the scanned bytes as well as the decoded greyscale meant every plate
    /// was paid for twice.
    pub fn open(&mut self, context: &mut Context, document: Document, memory: Memory) {
        self.open_document(context, document, memory, LayoutMode::Complete);
    }

    /// Shows the reading window before measuring the rest of the book.
    pub fn open_incremental(&mut self, context: &mut Context, document: Document, memory: Memory) {
        self.open_document(context, document, memory, LayoutMode::Incremental);
    }

    fn open_document(
        &mut self,
        context: &mut Context,
        mut document: Document,
        memory: Memory,
        layout_mode: LayoutMode,
    ) {
        self.formulae_as_text = false;
        // Whatever the last document handed over is about to be replaced, so
        // it goes back first. Without this, a book reopened from the shelf
        // left its first set decoded in the runtime with nothing left that
        // could name it.
        self.release(context);
        let mut images = std::mem::take(&mut document.images);
        // The words for each formula are already in the text. Builds without
        // the rasteriser never need its source or a turn in the drawing queue.
        #[cfg(not(feature = "raster"))]
        {
            document.formulae.clear();
            document.presented_formulae.clear();
        }
        #[cfg(feature = "raster")]
        let mut formulae = std::mem::take(&mut document.formulae);
        #[cfg(feature = "raster")]
        let mut alternatives = std::mem::take(&mut document.presented_formulae);
        #[cfg(feature = "raster")]
        let displayed: std::collections::BTreeSet<&str> = document
            .blocks
            .iter()
            .filter_map(|block| match block {
                Block::Picture { name, .. } => Some(name.as_str()),
                _ => None,
            })
            .collect();
        let metrics = context.metrics();
        // Before the page count is read, because the sizes are what an
        // illustrated document is measured at.
        //
        // Counted separately from the plates. Both used to come out of one
        // allowance of sixty-four, in the order the document happened to
        // mention them, so a paper whose formulae outnumbered that lost its
        // last few to its first three figures -- silently, because a formula
        // with no picture reads as text and looks like a formula nobody chose
        // to draw. They are different pictures with different costs: a plate
        // is a megabyte off the radio, a formula is three kilobytes this
        // machine already has everything it needs to make.
        for name in Reader::document_pictures(&document) {
            #[cfg(feature = "raster")]
            if let Some(latex) = formulae.remove(name) {
                if self.formulae.len() < kobo_doc::MAX_FORMULA_PICTURES {
                    self.unset.push_back(name.to_owned());
                    self.formulae.insert(
                        name.to_owned(),
                        Formula {
                            latex,
                            alternate: alternatives.remove(name),
                            inline: !displayed.contains(name),
                        },
                    );
                }
                continue;
            }
            if self.room_for(name) {
                // Taken rather than copied, so that opening a book of
                // photographs does not hold every one of them twice.
                if let Some(bytes) = images.remove(name) {
                    if name.starts_with(kobo_doc::DIAGRAM_PREFIX) {
                        self.diagrams.push_back((name.to_owned(), bytes));
                    } else {
                        self.reserve(name, bytes, &metrics);
                    }
                }
            }
        }
        self.layout_mode = layout_mode;
        let reserved = self.reserved.clone();
        let mut reader = match layout_mode {
            LayoutMode::Complete => {
                Reader::open_with_pictures(document, memory, &metrics, reserved)
            }
            LayoutMode::Incremental => {
                Reader::open_incremental(document, memory, &metrics, reserved)
            }
            LayoutMode::ToPlace => Reader::open_to_place(document, memory, &metrics, reserved),
        };
        self.book_fonts = reader.load_book_fonts(context);
        reader.offer_copy(self.copies);
        if let Some(ends) = self.line_ends {
            reader.set_line_ends(ends);
        }
        reader.offer_sweeps(self.sweeps);
        self.formula_type = Some(FormulaType::of(&reader, &metrics));
        reader.offer_marks(!self.passing);
        reader.offer_visits(self.visits);
        reader.offer_keep(self.keeps);
        self.reader = Some(reader);
        // Give the runtime the first page before decoding pictures or
        // measuring the remaining chapters.
        self.kick(context);
        self.schedule_layout(context);
        self.match_light(context);
    }

    /// Puts the light panel and the hardware into agreement, both ways round.
    ///
    /// The panel used to be seeded from the device only when the book had no
    /// remembered level, which left the other case wrong in a way nobody could
    /// see until they were in the dark: a book last read at eighty percent
    /// opened saying eighty while the lamp was still at ten from the book
    /// before it, and the first tap on "dimmer" jumped the room to seventy.
    ///
    /// So a book that has a level of its own now asserts it, and a book that
    /// has none takes whatever the lamp is already at. Either way the number
    /// under the reader's thumb is the number the hardware is holding.
    fn match_light(&mut self, context: &mut Context) {
        match self.reader.as_ref().and_then(Reader::light) {
            Some(level) => context.device().set_frontlight(level),
            None => context.device().read_frontlight(),
        }
    }

    /// Takes a front light reading back from the device.
    ///
    /// Returns whether the panel changed and is worth redrawing. Applications
    /// pass every [`kobo_sdk::DeviceResult::Frontlight`] here rather than
    /// filtering first: a reading that arrives for a document already closed,
    /// or that says what the panel already said, is quietly ignored.
    pub fn took_light(&mut self, percent: u8) -> bool {
        self.reader
            .as_mut()
            .is_some_and(|reader| reader.seed_light(percent))
    }

    /// Opens a web page, and fetches the pictures it names.
    ///
    /// This is the whole of what an application has to do to put a page on the
    /// panel: hand over the markup and the address it came from. The markup is
    /// parsed into the page's own structure -- its headings, its emphasis, its
    /// figures and their captions -- rather than flattened into a wall of
    /// text, and the pictures, which arrived as addresses and not as pixels,
    /// are asked for one at a time behind the words. The reader is legible
    /// from the first paint and fills in as they land.
    ///
    /// It used to be the application's job, and the application it was written
    /// in got it subtly wrong in ways nothing else could see: a paper left
    /// without going back through the door it came in leaked every figure it
    /// was holding, and the pipeline it left running never started again.
    /// There is one copy of it now, here, where the document already is.
    ///
    /// `origin` is the address the markup was fetched from. Pictures are
    /// resolved against it, and a picture that resolves anywhere else is not
    /// asked for -- see [`picture_url`] for exactly what that admits and why.
    ///
    /// Returns whether anything readable came out of the markup. `false` is a
    /// page with no prose in it at all, and the view is left holding nothing.
    /// Lets pictures of documents opened from now on come from the hosts
    /// given, rather than only the page's own: see [`PictureHosts`].
    pub fn set_picture_hosts(&mut self, hosts: PictureHosts) {
        self.picture_hosts = hosts;
    }

    pub fn open_html(
        &mut self,
        context: &mut Context,
        html: &str,
        origin: &str,
        memory: Memory,
    ) -> bool {
        let (document, formulae_as_text) = kobo_doc::html::parse_noting_formula_fallback(html);
        if document.blocks.is_empty() {
            return false;
        }
        let layout_mode = layout_for_page(&document);
        self.open_document(context, document, memory, layout_mode);
        self.formulae_as_text = formulae_as_text;
        self.origin = Some(origin.to_owned());
        self.wanted = self.missing_pictures().into_iter().collect();
        self.fetch_next(context);
        true
    }

    /// Identify the public page separately from the server used to fetch pictures.
    pub fn set_web_source(&mut self, url: &str) {
        if let Some(reader) = self.reader_mut() {
            reader.set_web_source(url);
        }
    }

    /// Offers to keep a book that is only shown, or says that it has been. See
    /// [`kobo_read::Reader::offer_keeping`].
    pub fn offer_keeping(&mut self, kept: bool) {
        if let Some(reader) = self.reader_mut() {
            reader.offer_keeping(kept);
        }
    }

    /// Says in the open book that something has gone wrong.
    pub fn say(&mut self, problem: &str) {
        if let Some(reader) = self.reader_mut() {
            reader.report(problem);
        }
    }

    /// Opens a web page fetched from a link, cut to the article in it.
    ///
    /// For a page somebody else's site serves, where the article is a minority
    /// of the markup: the menus, share buttons and footers are taken away
    /// before the reader measures anything, so the first page is the first
    /// page of the article. See [`kobo_doc::web::main_content`] for what
    /// is cut. Pictures are fetched as [`BookView::open_html`] fetches them.
    pub fn open_article(
        &mut self,
        context: &mut Context,
        html: &str,
        origin: &str,
        memory: Memory,
    ) -> bool {
        let opened = self.open_html(context, &kobo_doc::web::main_content(html), origin, memory);
        if opened {
            self.set_web_source(origin);
        }
        opened
    }

    /// Opens an article kept on the device, with the pictures kept beside it.
    ///
    /// Nothing is asked of the network for a picture the file carries. One it
    /// does not carry, because it did not fit or would not come when the
    /// article was kept, is asked for the way an open page asks, and simply
    /// stays a caption when the reader is offline.
    pub fn open_kept(
        &mut self,
        context: &mut Context,
        kept: offline::Kept,
        memory: Memory,
    ) -> bool {
        let (document, formulae_as_text) =
            kobo_doc::html::parse_noting_formula_fallback(&kept.html);
        if document.blocks.is_empty() {
            return false;
        }
        let layout_mode = layout_for_page(&document);
        self.open_document(context, document, memory, layout_mode);
        self.formulae_as_text = formulae_as_text;
        for (name, bytes) in kept.pictures {
            self.provide_picture(&name, bytes);
        }
        self.settle_pictures(context);
        self.set_web_source(&kept.origin);
        self.origin = Some(kept.origin);
        self.wanted = self.missing_pictures().into_iter().collect();
        self.fetch_next(context);
        true
    }

    /// Whether a formula exceeded the budget or could not be typeset.
    #[must_use]
    pub const fn formulae_as_text(&self) -> bool {
        self.formulae_as_text
    }

    /// Says the document stopped short of its own end.
    ///
    /// For a page fetched under a byte ceiling. The reader says so on the last
    /// page, which is the only place it matters and the only place somebody is
    /// looking when it does.
    pub fn mark_truncated(&mut self, truncated: bool) {
        if let Some(reader) = &mut self.reader {
            reader.mark_truncated(truncated);
        }
    }

    /// Asks for the next picture the document named.
    ///
    /// One at a time. A page with thirty plots is thirty fetches, and asking
    /// for all of them at once is how an application uses up every lane the
    /// runtime has and leaves nothing for whatever the reader does next. The
    /// nearest to the page being read comes first, so somebody who went
    /// straight to the results does not wait for the figures before them.
    fn fetch_next(&mut self, context: &mut Context) {
        if self.page_has_its_pictures() && self.settle_pictures(context) {
            self.settled = true;
        }
        if self.fetching.is_some() {
            return;
        }
        let Some(origin) = self.origin.clone() else {
            return;
        };
        while let Some(name) = self.take_nearest_wanted() {
            let Some(url) = picture_url_from(&origin, &name, self.picture_hosts) else {
                continue;
            };
            // Not retried: a picture is worth one attempt. The page is already
            // readable without it, and a plot that will not come is not a
            // reason to spend the connection on it three times.
            if let Some(task) = context.spawn(Task::Fetch {
                url,
                offset: self.transfer.offset(),
                max_bytes: MAX_PICTURE_BYTES,
                credential: None,
                headers: Vec::new(),
            }) {
                self.fetching = Some((task, name));
                return;
            }
            // No lane free. What is left stays queued, and the next page turn
            // asks again.
            self.wanted.push_front(name);
            return;
        }
        // Nothing left to ask for, so whatever did arrive is measured in. A
        // paper still typesetting its formulas has more coming, and they are
        // measured together once it is done: this is asked on every page
        // turn, and taking in what there was so far laid a long paper out
        // again before each page could be shown.
        if self.unset.is_empty() && self.settle_pictures(context) {
            self.settled = true;
        }
    }

    /// Whether pictures for the page being read have arrived, and none of its
    /// others is still to come.
    ///
    /// Taking pictures in moves the text below them, which is why they are
    /// taken in together and not one at a time. The page being looked at does
    /// not wait for the rest of the document's: those pictures are what the
    /// reader is waiting for.
    fn page_has_its_pictures(&self) -> bool {
        let Some(reader) = self.reader.as_ref().filter(|_| !self.offered.is_empty()) else {
            return false;
        };
        let here = reader.pictures_on_page();
        let coming = |name: &str| {
            self.wanted.iter().any(|wanted| wanted == name)
                || self
                    .fetching
                    .as_ref()
                    .is_some_and(|(_, on_its_way)| on_its_way == name)
        };
        here.iter().any(|name| self.offered.contains_key(*name))
            && !here.iter().any(|name| coming(name))
    }

    /// Takes the picture nearest the page being read off the list of those to
    /// ask for: the first of them where several are as near.
    ///
    /// One that has come in part is finished first, wherever it is.
    fn take_nearest_wanted(&mut self) -> Option<String> {
        if self.transfer.offset() > 0 {
            return self.wanted.pop_front();
        }
        let near = self.nearness();
        let (at, _) = self
            .wanted
            .iter()
            .enumerate()
            .min_by_key(|(_, name)| near.distance(name))?;
        self.wanted.remove(at)
    }

    /// Gives back everything the open document was costing.
    ///
    /// Leaving a book used to release nothing, so an owner who read one
    /// illustrated book and went back to browsing carried the whole of it --
    /// parsed document, source bytes and every decoded plate -- for the rest
    /// of the session.
    pub fn close(&mut self, context: &mut Context) {
        self.release(context);
        self.reader = None;
    }

    /// Whether there is a document open.
    #[must_use]
    pub const fn is_open(&self) -> bool {
        self.reader.is_some()
    }

    /// The reader, for the parts of it this view does not wrap.
    #[must_use]
    pub const fn reader(&self) -> Option<&Reader> {
        self.reader.as_ref()
    }

    /// The reader, mutably, for the parts of it this view does not wrap.
    pub fn reader_mut(&mut self) -> Option<&mut Reader> {
        self.reader.as_mut()
    }

    /// Puts a document back to a place that arrived after it opened.
    ///
    /// A document and the place it was left at come from different places --
    /// the text over the radio or off the shelf, the position out of the
    /// store -- and neither waits for the other. Usually the position wins,
    /// because the store is on the same machine, and `open` takes it. When it
    /// does not, this is how it still counts, rather than an owner being put
    /// back to page one of something they were halfway through.
    ///
    /// Answers whether there was a document to put back.
    pub fn restore(&mut self, context: &Context, memory: Memory) -> bool {
        let metrics = context.metrics();
        match self.reader.as_mut() {
            Some(reader) => {
                reader.restore(memory, &metrics);
                true
            }
            None => false,
        }
    }

    /// Re-measure an open document after a panel or orientation change.
    /// Reading position, annotations and book-specific type size are retained.
    /// Returns false when no document is open.
    pub fn reflow(&mut self, metrics: &DisplayMetrics) -> bool {
        let Some(reader) = &mut self.reader else {
            return false;
        };
        let memory = reader.memory().clone();
        reader.restore(memory, metrics);
        true
    }

    /// Where the reader had got to, for saving.
    #[must_use]
    pub fn memory(&self) -> Option<&Memory> {
        self.reader.as_ref().map(Reader::memory)
    }

    /// How the lines of prose end, as last chosen in the open book or given
    /// to this view.
    #[must_use]
    pub fn line_ends(&self) -> kobo_read::LineEnds {
        self.reader
            .as_ref()
            .map_or_else(|| self.line_ends.unwrap_or_default(), Reader::line_ends)
    }

    /// Gives every book opened here, and the one open now, these line ends.
    pub fn set_line_ends(&mut self, ends: kobo_read::LineEnds) {
        self.line_ends = Some(ends);
        if let Some(reader) = &mut self.reader {
            reader.set_line_ends(ends);
        }
    }

    /// How many plates are still waiting to become pixels.
    ///
    /// For an application that logs what opening a document cost. A plate
    /// given back to make room for nearer ones is waiting again until the
    /// reader comes near it.
    #[must_use]
    pub fn queued(&self) -> usize {
        self.sources
            .keys()
            .filter(|name| !self.held.contains_key(*name))
            .count()
    }

    /// Whether Back has something of the book's own to put away before it
    /// leaves the book.
    #[must_use]
    pub fn keeps_back(&self) -> bool {
        self.copy.is_some() || self.reader.as_ref().is_some_and(Reader::keeps_back)
    }

    /// An image-only cover has nothing to show until its pixels arrive.
    /// Only wait when a callback is scheduled to finish the work.
    #[must_use]
    pub fn preparing_cover(&self) -> bool {
        self.plating.is_some()
            && self.reader.as_ref().is_some_and(|reader| {
                reader.page_number() == 1
                    && reader.chrome() == kobo_read::Chrome::Hidden
                    && reader.page().len() == 1
                    && reader.pictures_on_page().iter().any(|&name| {
                        self.sources.contains_key(name) && !self.held.contains_key(name)
                    })
            })
    }

    /// The page to draw, titled.
    #[must_use]
    pub fn screen(&self, title: &str) -> Option<Screen> {
        let reader = self.reader.as_ref()?;
        title.clone_into(&mut self.titled.borrow_mut());
        Some(match &self.copy {
            Some(copy) => copy.screen(),
            None => reader.screen(title),
        })
    }

    /// Offers an action to the open document.
    ///
    /// `None` when nothing is open or the reader does not answer that action,
    /// which is the application's cue to handle it itself. Carrying the
    /// picture pipeline forward is part of this: a page turn is also the
    /// moment a plate on the page turned to is wanted, and an application that
    /// only ever decoded on a timer would stop decoding the moment the runtime
    /// had no room for one.
    pub fn act(&mut self, context: &mut Context, action: kobo_ui::ActionId) -> Option<Outcome> {
        let metrics = context.metrics();
        if let Some(outcome) = self.copy_action(context, action) {
            return Some(outcome);
        }
        if action == kobo_sdk::action_id(kobo_read::action::SELECTED_LOOKUP) {
            let reader = self.reader.as_mut()?;
            let word = reader.lookup_selection(&metrics)?;
            return Some(Self::lookup(context, reader, &word));
        }
        let outcome = match self.reader.as_mut()?.act_on(action, &metrics) {
            Outcome::Elsewhere => return None,
            handled => handled,
        };
        // A new type size, or a page with more or less room, lays out only as
        // far as the page being read.
        self.schedule_layout(context);
        self.match_type(&metrics);
        // Asked again after every turn, and not only while a pass is due: a
        // document with more pictures than the runtime holds comes to rest
        // with the far ones undecoded, and the turn that brings the reader
        // near them is what makes them worth decoding.
        if self.plating.is_none() && !self.counting_first() && self.has_work(context) {
            self.decode_more(context);
        }
        // A page turn is also the moment the pictures on the page turned to
        // are wanted, and a lane may have come free since the last one was
        // asked for.
        self.fetch_next(context);
        self.carry_search(context);
        Some(outcome)
    }

    /// Answers the taps that belong to a copy of the notes: the one that asks
    /// for it, and everything on its screen while that is up.
    fn copy_action(&mut self, context: &mut Context, action: kobo_ui::ActionId) -> Option<Outcome> {
        let reader = self.reader.as_mut()?;
        if let Some(copy) = &mut self.copy {
            if action == kobo_ui::ActionId::BACK {
                // Back to the notes it was asked for from. A copy already
                // acknowledged stays ready for the computer; one that was
                // not is simply not offered.
                self.copy = None;
            } else if action == kobo_sdk::action_id("export-confirm")
                || action == kobo_sdk::action_id("export-retry")
            {
                copy.begin(context);
            }
            // Nothing else on the panel is the reader's while this is up, so
            // a page key pressed now does not turn a page nobody can see.
            return Some(Outcome::Repaint);
        }
        if action != kobo_sdk::action_id(kobo_read::action::SAVE_COPY) || !self.copies {
            return None;
        }
        let title = self.titled.borrow().clone();
        let text = reader.notes_markdown(&title)?;
        let named = reader
            .document()
            .title
            .clone()
            .filter(|named| !named.trim().is_empty())
            .unwrap_or(title);
        // Begun at once: the owner asked for the copy by name, and a second
        // screen asking whether they meant it would only be in the way.
        if let Ok(mut copy) = kobo_sdk::exports::Export::new(
            &copy_title(&named),
            kobo_sdk::exports::Format::Markdown,
            text.into_bytes(),
        ) {
            copy.begin(context);
            self.copy = Some(copy);
        }
        Some(Outcome::Repaint)
    }

    /// Takes the runtime's answer to a save, for a copy being made.
    ///
    /// Returns whether the answer was the copy's and its screen is worth
    /// drawing again. An application passes every `on_save` answer here
    /// before treating it as its own.
    pub fn saved(
        &mut self,
        context: &mut Context,
        key: &str,
        result: &kobo_sdk::StoreResult,
    ) -> bool {
        self.copy
            .as_mut()
            .is_some_and(|copy| copy.on_save(context, key, result))
    }

    /// Takes the runtime's answer about a file on the application's shelf,
    /// for a copy being made. As [`BookView::saved`], for `on_shelf`.
    pub fn shelved(
        &mut self,
        context: &mut Context,
        name: &str,
        result: &kobo_sdk::StoreResult,
    ) -> bool {
        self.copy
            .as_mut()
            .is_some_and(|copy| copy.on_shelf(context, name, result))
    }

    /// Asks the runtime to call back so a search of the book can go on, if
    /// one is under way and nothing is already carrying it.
    ///
    /// Asked again on every action as well as after every pass: a search
    /// started when the runtime had no lane to spare would otherwise sit
    /// saying it was searching for as long as the reader cared to watch.
    fn carry_search(&mut self, context: &mut Context) {
        if self.searching.is_none() && self.reader.as_ref().is_some_and(Reader::is_searching) {
            self.searching = context.spawn(Task::Sleep { seconds: 0 });
        }
    }

    /// Takes a finger held on the page.
    ///
    /// What an application forwards from `on_text_hold`, and all it has to do
    /// to give its reader a dictionary, a highlight on one word and a note
    /// beside it. A hold that landed on a word of the book opens that word's
    /// screen and asks the runtime's dictionaries about it; any other hold is
    /// offered to the reader as the plain action it also is, which is how the
    /// list of paragraphs to mark is still reached from a heading or a quote.
    ///
    /// `None` when nothing is open or the hold was not the reader's, exactly
    /// as [`BookView::act`] answers, so the application treats the two alike.
    pub fn hold(
        &mut self,
        context: &mut Context,
        action: kobo_ui::ActionId,
        hit: kobo_sdk::TextHit,
    ) -> Option<Outcome> {
        let metrics = context.metrics();
        let reader = self.reader.as_mut()?;
        if action == kobo_sdk::action_id(kobo_read::action::HOLD) {
            // A held word is picked out under the same small menu a run
            // drawn across the page gets, rather than opening a screen.
            match reader.select_word(hit, &metrics) {
                Outcome::Elsewhere => {}
                outcome => return Some(outcome),
            }
        } else if action == kobo_sdk::action_id(kobo_read::action::MARKING) {
            if let Some(word) = reader.hold(hit, &metrics) {
                return Some(Self::lookup(context, reader, &word));
            }
        }
        self.act(context, action)
    }

    fn lookup(context: &mut Context, reader: &mut Reader, word: &str) -> Outcome {
        // A refused request has no answer on its way.
        if !context
            .device()
            .lookup_word(word.to_owned(), None::<String>)
        {
            reader.define(word, Vec::new());
        }
        Outcome::Repaint
    }

    /// Takes a run of words a held finger was drawn across, keeps it as a
    /// highlight, and hangs the menu of what else to do with it off it.
    ///
    /// What an application forwards from `on_text_sweep`. `None` when nothing
    /// is open or the sweep was not the reader's, as [`BookView::hold`]
    /// answers.
    pub fn sweep(
        &mut self,
        context: &mut Context,
        action: kobo_ui::ActionId,
        sweep: kobo_ui::TextSweep,
    ) -> Option<Outcome> {
        let metrics = context.metrics();
        let reader = self.reader.as_mut()?;
        if action == kobo_sdk::action_id(kobo_read::action::SELECTED) {
            return Some(reader.adjust_selection(sweep, &metrics));
        }
        (action == kobo_sdk::action_id(kobo_read::action::HOLD))
            .then(|| reader.sweep(sweep, &metrics))
    }

    /// Takes the runtime's answer to a word this view asked about.
    ///
    /// Returns whether the screen changed and is worth redrawing.
    /// Applications pass every device result here rather than filtering
    /// first, as they do for [`BookView::took_light`]: an answer to something
    /// else, or for a word the reader has already let go of, is ignored. A
    /// refusal counts as an answer with nothing in it, because the question
    /// is settled either way and the screen should stop saying it is looking.
    pub fn took_definition(
        &mut self,
        request: &kobo_sdk::DeviceRequest,
        result: &kobo_sdk::DeviceResult,
    ) -> bool {
        let kobo_sdk::DeviceRequest::LookupWord { word, .. } = request else {
            return false;
        };
        let entries = match result {
            kobo_sdk::DeviceResult::Dictionary { entries, .. } => entries.clone(),
            _ => Vec::new(),
        };
        self.reader
            .as_mut()
            .is_some_and(|reader| reader.define(word, entries))
    }

    /// Carries the picture pipeline forward when one of its tasks lands.
    ///
    /// An application passes every finished task here; a task that was not
    /// this view's comes back as [`Step::Elsewhere`] and costs three
    /// comparisons. Three kinds of task are this view's: the sleep that
    /// carries a plate from bytes to pixels a half-step at a time, the fetch
    /// of a picture a web page named but did not carry, and the sleep that
    /// carries a search of the book from one pass to the next.
    pub fn woke(&mut self, context: &mut Context, task: TaskId, outcome: &TaskOutcome) -> Step {
        if self.layout_task == Some(task) {
            self.layout_task = None;
            let changed = self.reader.as_mut().is_some_and(Reader::advance_layout);
            self.schedule_layout(context);
            self.kick(context);
            // The book counted at last, or a turn back that was waiting on
            // the count has landed. A resumed window may need to settle at a
            // chapter boundary. Identical screens are deduplicated by the
            // runtime.
            return if changed { Step::Repaint } else { Step::Quiet };
        }
        // A full queue at open can postpone the initial continuation.
        self.schedule_layout(context);
        if let Some((_, name)) = self.fetching.take_if(|(id, _)| *id == task) {
            // A picture that will not come is a picture the page reads
            // without: the reader draws what the caption said it shows, which
            // is what a document with a missing plate should look like.
            // Nothing is said on screen about it.
            if let TaskOutcome::Completed(bytes) = outcome {
                if let Some(file) = self.transfer.take(bytes) {
                    self.provide_picture(&name, file);
                } else {
                    self.wanted.push_front(name);
                }
            } else {
                self.transfer = figures::Transfer::default();
            }
            self.settled = false;
            self.fetch_next(context);
            return if self.settled {
                self.settled = false;
                Step::Repaint
            } else {
                Step::Quiet
            };
        }
        if self.searching == Some(task) {
            self.searching = None;
            let metrics = context.metrics();
            let changed = self
                .reader
                .as_mut()
                .is_some_and(|reader| reader.search_on(FIND_PASS, &metrics));
            self.carry_search(context);
            return if changed { Step::Repaint } else { Step::Quiet };
        }
        if self.plating != Some(task) {
            return Step::Elsewhere;
        }
        self.plating = None;
        let step = self.decode_more(context);
        // Which may have been waiting for that picture.
        self.schedule_layout(context);
        step
    }

    /// Whether a picture on the page being read is still being made.
    ///
    /// A book shows its words at once and each picture when it is ready. A
    /// page that has just taken the place of another one is better drawn
    /// once: on this panel a second drawing is a flash, and it takes longer
    /// than most pictures do to make.
    #[must_use]
    pub fn is_drawing(&self) -> bool {
        // Nothing is being made that no pass has been asked for.
        if self.plating.is_none() {
            return false;
        }
        let Some(reader) = &self.reader else {
            return false;
        };
        reader.pictures_on_page().into_iter().any(|name| {
            (self.sources.contains_key(name) && !self.held.contains_key(name))
                || self.unset.iter().any(|unset| unset == name)
                || self.diagrams.iter().any(|(diagram, _)| diagram == name)
        })
    }

    /// Every picture the document refers to and could not supply.
    ///
    /// Empty for a container that carries its own illustrations. For a web
    /// page these are the `src` attributes, exactly as they were written, so
    /// an application resolves them against wherever it fetched the page from.
    #[must_use]
    pub fn missing_pictures(&self) -> Vec<String> {
        let Some(reader) = &self.reader else {
            return Vec::new();
        };
        reader
            .pictures_wanted()
            .into_iter()
            // A formula names no file anywhere. It is drawn from the LaTeX the
            // document carries, so asking the web for one turns `formula:12`
            // into an address beside the paper and spends a fetch, and the
            // reader's only connection, discovering there is nothing there.
            .filter(|name| {
                !name.starts_with(FORMULA_PICTURE_PREFIX)
                    && !name.starts_with(kobo_doc::DIAGRAM_PREFIX)
            })
            .take(MAX_PICTURES)
            .filter(|name| !self.reserved.contains_key(*name))
            .map(str::to_owned)
            .collect()
    }

    /// Hands over the bytes for a picture the document could not supply.
    ///
    /// Held, not measured: measuring is what changes where the page breaks
    /// fall, and doing that once per figure as a dozen of them arrive would
    /// move the text under somebody who is reading it. The whole batch is
    /// taken in by [`BookView::settle_pictures`].
    ///
    /// Returns whether the picture was wanted; bytes for a name the document
    /// never mentioned are dropped rather than held.
    pub fn provide_picture(&mut self, name: &str, bytes: Vec<u8>) -> bool {
        if bytes.is_empty() || self.reserved.contains_key(name) {
            return false;
        }
        // Plates only, counted against the plate ceiling: this is for bytes
        // that came off the radio, and a formula never does.
        if name.starts_with(FORMULA_PICTURE_PREFIX) || name.starts_with(FIXED_PREFIX) {
            return false;
        }
        let plates = self
            .reserved
            .keys()
            .chain(self.offered.keys())
            .filter(|held| {
                !held.starts_with(FORMULA_PICTURE_PREFIX) && !held.starts_with(FIXED_PREFIX)
            })
            .count();
        let stored: usize = self
            .sources
            .values()
            .chain(self.offered.values())
            .map(Vec::len)
            .sum();
        if plates >= MAX_PICTURES || bytes.len() > MAX_FIGURE_SOURCES.saturating_sub(stored) {
            return false;
        }
        let wanted = self
            .reader
            .as_ref()
            .is_some_and(|reader| reader.pictures_wanted().contains(&name));
        if !wanted {
            return false;
        }
        self.offered.insert(name.to_owned(), bytes);
        true
    }

    /// Measures everything handed over since the document opened.
    ///
    /// One repagination for the batch. The reader keeps its place across it:
    /// where somebody is is remembered as a block, not a page number, so the
    /// words they were looking at are still the words in front of them even
    /// though there are now figures above them.
    ///
    /// Returns whether anything changed, which is whether to repaint.
    pub fn settle_pictures(&mut self, context: &mut Context) -> bool {
        if self.offered.is_empty() {
            return false;
        }
        let metrics = context.metrics();
        let mut offered = std::mem::take(&mut self.offered);
        // In the order the text refers to them rather than the order they
        // happened to arrive, so that a document with more pictures than the
        // ceiling loses its last ones rather than whichever arrived last.
        let order: Vec<String> = self.reader.as_ref().map_or_else(Vec::new, |reader| {
            reader
                .pictures_wanted()
                .into_iter()
                .map(str::to_owned)
                .collect()
        });
        let mut settled = false;
        for name in order {
            if let Some(bytes) = offered.remove(&name) {
                self.withdraw(context, &name);
                settled |= self.reserve(&name, bytes, &metrics);
            }
        }
        if !settled {
            return false;
        }
        let reserved = self.reserved.clone();
        if let Some(reader) = &mut self.reader {
            match self.layout_mode {
                LayoutMode::Complete => reader.set_pictures(reserved, &metrics),
                LayoutMode::Incremental => reader.set_pictures_incremental(reserved, &metrics),
                LayoutMode::ToPlace => reader.set_pictures_to_place(reserved, &metrics),
            }
            self.schedule_layout(context);
        }
        self.kick(context);
        true
    }

    /// Gives back what a picture was reserved against, before it is measured
    /// again at another size.
    fn withdraw(&mut self, context: &mut Context, name: &str) {
        let Some(old) = self.reserved.remove(name) else {
            return;
        };
        self.handles.retain(|handle| *handle != old.handle);
        self.held.remove(name);
        context.drop_picture(old.handle);
        if self.dithering.as_ref().is_some_and(|(at, _)| at == name) {
            self.dithering = None;
        }
    }

    /// Claims the room one picture will take, decoding none of it.
    ///
    /// A picture's header states its size in its first few dozen bytes, and
    /// that is all pagination needs. Opening a book used to decode, fit and
    /// dither every illustration before it returned, inside a callback with a
    /// two hundred and fifty millisecond deadline: twenty-eight plates came to
    /// two thousand seven hundred milliseconds, during which nothing drew, no
    /// control answered, and three watchdogs counted.
    ///
    /// A header that will not parse is a picture that will not decode, so it
    /// is left out here and the page reads its description instead -- which is
    /// what a document with a broken figure should look like.
    fn reserve(&mut self, name: &str, bytes: Vec<u8>, metrics: &DisplayMetrics) -> bool {
        if !self.room_for(name) {
            return false;
        }
        let Some((width, height)) = plate_box(metrics) else {
            return false;
        };
        let Some(source) = figures::dimensions(&bytes).or_else(|| kobo_image::size(&bytes).ok())
        else {
            return false;
        };
        // The size claimed here is the size the page is laid out at, so it has
        // to be the size the picture will actually be drawn at. A formula is
        // sized against the text it stands in rather than fitted to a plate's
        // box, and fitting one to the box instead leaves it at the pixels it
        // was drawn at -- half again as large as the words beside it, and
        // blurred, because the smaller bitmap that arrives later is stretched
        // back up to fill the rectangle claimed here. One this view typeset
        // itself was drawn for its place and is taken at the size it has.
        let (drawn_width, drawn_height) = if self.formulae.contains_key(name) {
            source
        } else if name.starts_with(FORMULA_PICTURE_PREFIX) {
            formula_box(source, metrics)
        } else {
            kobo_image::fitted_size(source, width, height)
        };
        if drawn_width == 0 || drawn_height == 0 {
            return false;
        }
        let handle = PictureHandle(self.next_handle);
        self.next_handle = self.next_handle.saturating_add(1);
        self.reserved.insert(
            name.to_owned(),
            TilePicture::new(handle, drawn_width, drawn_height),
        );
        self.handles.push(handle);
        self.sources.insert(name.to_owned(), bytes);
        true
    }

    /// Whether there is room for one more picture of the kind `name` is.
    ///
    /// Two ceilings, because the two kinds cost different things. A plate is
    /// a megabyte fetched over the radio and decoded from an arbitrary file,
    /// and sixty-four of them is as many as the runtime should be asked to
    /// hold. A formula is three and a half kilobytes this machine can make
    /// for itself, and a paper wants hundreds: measured over a 163-page paper
    /// carrying 231 of them, all of the mathematics together came to 764 KB.
    ///
    /// Sharing one ceiling meant a paper's figures and its formulae took
    /// slots from each other in whatever order the document mentioned them.
    fn room_for(&self, name: &str) -> bool {
        // Fixed pages are supplied at open time only. The parser already
        // bounds their combined bytes and spine length. Like formulae they
        // are rendered on demand, so page 65 still needs a reservation.
        if name.starts_with(FIXED_PREFIX) {
            return true;
        }
        let formula = name.starts_with(FORMULA_PICTURE_PREFIX);
        let most = if formula {
            kobo_doc::MAX_FORMULA_PICTURES
        } else {
            MAX_PICTURES
        };
        // Fewer pictures of both kinds than one kind may have. Telling them
        // apart reads every name held, and a paper hands over two thousand
        // formulas together: counting for each took the reader half a second.
        if self.reserved.len() < most {
            return true;
        }
        let held = self
            .reserved
            .keys()
            .filter(|held| {
                !held.starts_with(FIXED_PREFIX)
                    && held.starts_with(FORMULA_PICTURE_PREFIX) == formula
            })
            .count();
        held < most
    }

    /// Asks the runtime to carry the pipeline forward, if there is anything
    /// left to carry and nothing already carrying it.
    fn kick(&mut self, context: &mut Context) {
        if self.plating.is_some() || self.counting_first() || !self.has_work(context) {
            return;
        }
        self.plating = context.spawn(Task::Sleep { seconds: 0 });
    }

    /// Whether the pictures still to come should wait for the page count.
    ///
    /// Nobody is looking at them, the count takes a fraction of a second, and
    /// Go to is missing from the controls until it is known. The last step of
    /// the count sets the pictures going again.
    fn counting_first(&self) -> bool {
        self.layout_mode == LayoutMode::ToPlace
            && self.layout_task.is_some()
            && !self.page_wants_work()
    }

    /// Whether a picture on the page being read is not on the panel yet.
    fn page_wants_work(&self) -> bool {
        self.reader.as_ref().is_some_and(|reader| {
            reader.pictures_on_page().iter().any(|&name| {
                !self.held.contains_key(name)
                    && (self.sources.contains_key(name)
                        || self.unset.iter().any(|unset| unset == name))
            })
        })
    }

    /// Whether a pass of the pipeline would do anything.
    fn has_work(&self, context: &Context) -> bool {
        !self.diagrams.is_empty()
            || self.dithering.is_some()
            || self.reducing.is_some()
            || !self.unset.is_empty()
            || (self.sources.len() > self.held.len()
                && self
                    .next_plate(&self.nearness(), context.panel_shows_colour())
                    .is_some())
    }

    /// How far every picture is from the page being read, as things stand.
    fn nearness(&self) -> Nearness {
        self.reader
            .as_ref()
            .map_or_else(Nearness::default, Nearness::of)
    }

    /// The picture to decode next: the nearest to the page being read of
    /// those the runtime is not holding, if there is room for it.
    ///
    /// Room is counted as if everything held further away had already been
    /// given back, because that is what [`BookView::make_room`] will do when
    /// it arrives. A picture on the page always has room. One that does not
    /// fit even then is no nearer than everything already held, and neither
    /// is anything after it, so the pipeline comes to rest until a page turn
    /// moves the reader.
    fn next_plate(&self, near: &Nearness, colour: bool) -> Option<String> {
        let dithering = self.dithering.as_ref().map(|(name, _)| name.as_str());
        if let Some(name) = near.showing.iter().find(|name| {
            self.sources.contains_key(*name)
                && !self.held.contains_key(*name)
                && Some(name.as_str()) != dithering
        }) {
            return Some(name.clone());
        }
        let (name, distance) = self
            .sources
            .keys()
            .filter(|name| !self.held.contains_key(*name) && Some(name.as_str()) != dithering)
            .map(|name| (name, near.distance(name)))
            .filter(|(name, distance)| {
                // A single paper may carry thousands of tiny formulae.
                // Decode those within two turns, leaving the rest measured.
                *distance < usize::MAX
                    && (*distance <= 4
                        || !(name.starts_with(FORMULA_PICTURE_PREFIX)
                            || name.starts_with(FIXED_PREFIX)))
            })
            .min_by_key(|(_, distance)| *distance)?;
        if distance == 0 {
            return Some(name.clone());
        }
        let kept: usize = self
            .held
            .iter()
            .filter(|(held, _)| near.distance(held) <= distance)
            .map(|(_, bytes)| bytes)
            .sum();
        let wanted = self.reserved.get(name).map_or(0, |picture| {
            // A colour panel is charged for the colour plane and the grey one
            // the runtime derives from it, which is four bytes a pixel.
            let pixels = picture.source.0 as usize * picture.source.1 as usize;
            if colour {
                pixels * 4
            } else {
                pixels
            }
        });
        (kept + wanted <= PLATE_SHARE).then(|| name.clone())
    }

    /// Gives back the pictures furthest from the page until `bytes` more fit
    /// in this document's share, and answers whether they do.
    ///
    /// Only pictures further away than the one arriving are given back, so a
    /// photograph three pages on never pushes out the one on the next page.
    /// A picture on the page being read is always let in, even when the page
    /// alone is more than the share: a colour panel charges four bytes a
    /// pixel, and two photographs on one page are over it.
    fn make_room(
        &mut self,
        context: &mut Context,
        name: &str,
        bytes: usize,
        near: &Nearness,
    ) -> bool {
        let distance = near.distance(name);
        loop {
            if self.held.values().sum::<usize>() + bytes <= PLATE_SHARE {
                return true;
            }
            let furthest = self
                .held
                .keys()
                .map(|held| (near.distance(held), held))
                .max()
                .filter(|(furthest, _)| *furthest > distance)
                .map(|(_, held)| held.clone());
            let Some(furthest) = furthest else {
                return distance == 0;
            };
            self.held.remove(&furthest);
            if let Some(handle) = self.handed(&furthest) {
                context.drop_picture(handle);
            }
        }
    }

    /// Carries one plate one step further towards the panel, and asks to be
    /// called again while any step is left.
    ///
    /// One step, not as many as fit in a time budget. Nothing here can be
    /// interrupted half way, so a budget can only be checked before starting
    /// something, and the pass then runs for the budget plus however long that
    /// something takes: on the panel a hundred and twenty millisecond budget
    /// produced callbacks of 272, 293 and 311 milliseconds against a deadline
    /// of 250. One whole plate per pass was no better -- 250 to 311 -- because
    /// one whole plate is itself over the deadline on this processor.
    ///
    /// So a plate is taken in its two natural halves. Reading the file and
    /// fitting it is one; reducing a million pixels to the sixteen greys the
    /// panel can hold is the other, and on a development machine the two are
    /// two milliseconds and three, which on the reader is about a hundred and
    /// about a hundred and seventy. Either alone is comfortably inside the
    /// deadline.
    ///
    /// The page being looked at is decoded first, then the pages either side
    /// of it, nearest first, until this document's share of the runtime is
    /// full. Everything further away waits for the reader to come nearer.
    fn decode_more(&mut self, context: &mut Context) -> Step {
        let metrics = context.metrics();
        let Some((width, height)) = plate_box(&metrics) else {
            self.diagrams.clear();
            self.sources.clear();
            self.reducing = None;
            self.dithering = None;
            self.unset.clear();
            return Step::Quiet;
        };
        if let Some(step) = self.prepare_figure(context, (width, height)) {
            return step;
        }
        let near = self.nearness();
        // A page with a measured formula can already be shown. Do not
        // leave it waiting for the rest of a long paper to typeset.
        let visible_work = near
            .showing
            .iter()
            .any(|name| self.sources.contains_key(name) && !self.held.contains_key(name));
        // Formulae have their own pass. Typesetting one is a different
        // shape of work from turning a photograph into sixteen greys -- small
        // enough to do several of in the time one plate takes -- and mixing
        // the two would make every pass as long as the slower of them.
        if !self.unset.is_empty() && self.dithering.is_none() && !visible_work {
            let repaint = self.set_formulae(context, &near.showing);
            self.kick(context);
            return repaint;
        }
        let colour = context.panel_shows_colour();
        let mut on_this_page = false;
        if let Some((name, mut picture)) = self.dithering.take() {
            // The second half: the greys. The colour plane, when the panel
            // asked for one, is left as it was read and sent beside them.
            picture.dither(kobo_image::PANEL_GREYS);
            let (drawn_width, drawn_height) = (picture.width(), picture.height());
            let planes = if colour {
                picture.colour().map(<[u8]>::to_vec)
            } else {
                None
            };
            let bytes =
                drawn_width as usize * drawn_height as usize + planes.as_ref().map_or(0, Vec::len);
            if let Some(reserved) = self.handed(&name) {
                // A turn while this was being read may have taken the reader
                // away from it, and it waits until they come back rather than
                // pushing out something nearer.
                if self.make_room(context, &name, bytes, &near) {
                    if context
                        .put_picture_shown(
                            reserved,
                            drawn_width,
                            drawn_height,
                            picture.into_grey(),
                            planes,
                        )
                        .is_some()
                    {
                        on_this_page = near.showing.contains(&name);
                        self.held.insert(name, bytes);
                    } else {
                        // Refused for its size, which decoding it again
                        // would not change.
                        self.sources.remove(&name);
                    }
                }
            }
        } else {
            // The first half: the file. A plate that will not read costs
            // nothing, so this goes past it rather than spending a whole round
            // trip discovering there was nothing to draw, and stops on the
            // first one that works.
            let until = Instant::now().checked_add(FORMULA_PASS);
            let mut formulae = 0;
            while let Some(name) = self.next_plate(&near, colour) {
                if self.formulae.contains_key(&name) {
                    let Some(shown) = self.show_formula(context, &name, &near) else {
                        break;
                    };
                    on_this_page |= shown && near.showing.contains(&name);
                    formulae += 1;
                    if until.is_some_and(|until| Instant::now() >= until) {
                        break;
                    }
                    continue;
                }
                if formulae > 0 {
                    // A plate is a pass of its own, whatever time is left.
                    break;
                }
                let Some(bytes) = self.sources.get(&name) else {
                    break;
                };
                if let Some(reduction) = figures::Large::start(bytes, (width, height)) {
                    self.reducing = Some((name, reduction));
                    break;
                }
                let formula = name.starts_with(FORMULA_PICTURE_PREFIX).then_some(&metrics);
                match read_plate(bytes, colour, formula, (width, height)) {
                    Ok(picture) => {
                        self.dithering = Some((name, picture));
                        break;
                    }
                    // Never read again: it would fail the same way every
                    // time the reader came past it.
                    Err(_) => {
                        self.sources.remove(&name);
                    }
                }
            }
        }
        self.kick(context);
        if on_this_page {
            Step::Repaint
        } else {
            Step::Quiet
        }
    }

    /// Hands the runtime one typeset formula, and says whether it took it.
    ///
    /// `None` is a formula there is no room for, which is where a pass stops.
    ///
    /// A page of mathematics carries dozens of these and each is a few
    /// kilobytes, so they go over many to a pass. At two passes apiece, the
    /// way a plate travels, the page filled in one symbol at a time.
    ///
    /// The greys are handed over as they were drawn. Dithering is for tone:
    /// on the edge of a letter it trades the smooth step the eye reads as a
    /// curve for scattered dots, and the words either side of the formula are
    /// not drawn that way.
    fn show_formula(&mut self, context: &mut Context, name: &str, near: &Nearness) -> Option<bool> {
        let decoded = self
            .sources
            .get(name)
            .and_then(|bytes| kobo_image::decode(bytes).ok());
        let (Some(picture), Some(handle)) = (decoded, self.handed(name)) else {
            self.sources.remove(name);
            return Some(false);
        };
        let (width, height) = (picture.width(), picture.height());
        let bytes = width as usize * height as usize;
        if !self.make_room(context, name, bytes, near) {
            return None;
        }
        let taken = context
            .put_picture(handle, width, height, picture.into_grey())
            .is_some();
        if taken {
            self.held.insert(name.to_owned(), bytes);
        } else {
            self.sources.remove(name);
        }
        Some(taken)
    }

    fn prepare_figure(&mut self, context: &mut Context, bounds: (u32, u32)) -> Option<Step> {
        #[cfg(not(feature = "raster"))]
        let _ = bounds;
        #[cfg(feature = "raster")]
        if let Some((name, bytes)) = self.diagrams.pop_front() {
            if let Some(png) = diagrams::draw(&bytes, bounds) {
                self.offered.insert(name, png);
            }
            let repaint = self.diagrams.is_empty() && self.settle_pictures(context);
            self.kick(context);
            return Some(if repaint { Step::Repaint } else { Step::Quiet });
        }
        #[cfg(not(feature = "raster"))]
        self.diagrams.clear();
        if let Some((name, mut reduction)) = self.reducing.take() {
            match reduction.advance(
                context.panel_shows_colour(),
                self.reader.as_ref().map(Reader::document),
            ) {
                Ok(None) => self.reducing = Some((name, reduction)),
                Ok(Some(picture)) => self.dithering = Some((name, picture)),
                Err(()) => {
                    self.sources.remove(&name);
                }
            }
            self.kick(context);
            return Some(Step::Quiet);
        }
        None
    }

    /// Typesets as many formulae as fit in one pass, page being read first.
    ///
    /// Unlike a plate, a formula can be budgeted for by the clock. The
    /// objection to a time budget over there is that one plate is itself over
    /// the callback deadline, so a pass runs for the budget plus a whole
    /// plate; a formula is 4.7 ms on a Clara BW, so a pass that checks the
    /// clock before each one overruns by at most that.
    ///
    /// The batch is measured in one go rather than each formula on arrival,
    /// for the reason [`BookView::settle_pictures`] gives: measuring is what
    /// moves the text, and doing it two hundred times over would move the page
    /// under somebody who is reading it. Settling is left until the queue
    /// drains, unless something on the page in front of them was in the batch.
    fn set_formulae(&mut self, context: &mut Context, showing: &[String]) -> Step {
        self.wanted_first_unset(showing);
        let until = Instant::now().checked_add(FORMULA_PASS);
        let mut on_this_page = false;
        let Some(kind) = self.formula_type else {
            self.unset.clear();
            return Step::Quiet;
        };
        while until.is_none_or(|until| Instant::now() < until) {
            let Some(name) = self.unset.pop_front() else {
                break;
            };
            // A formula that will not typeset is not an error and is not
            // retried: the words it was written as are already in the text,
            // so the sentence reads either way.
            let Some(png) = self
                .formulae
                .get(&name)
                .and_then(|formula| draw_formula(formula, kind))
            else {
                self.formulae_as_text |= cfg!(feature = "raster");
                continue;
            };
            on_this_page |= showing.contains(&name);
            self.offered.insert(name, png);
        }
        // Measured when the queue runs dry, or as soon as the batch holds
        // something on the page in front of somebody. Everything else waits:
        // a formula sixty pages ahead is not worth moving the text for, and
        // measuring after every pass would move it a dozen times over.
        if !self.unset.is_empty() && !on_this_page {
            return Step::Quiet;
        }
        if self.settle_pictures(context) {
            Step::Repaint
        } else {
            Step::Quiet
        }
    }

    /// Has the mathematics set again when the size of the words has changed.
    ///
    /// The pictures already on the page stay until their replacements are
    /// measured. Taking them away first would turn every formula back into
    /// its written form for the moment in between, and move the page twice.
    fn match_type(&mut self, metrics: &DisplayMetrics) {
        let Some(reader) = &self.reader else {
            return;
        };
        let kind = FormulaType::of(reader, metrics);
        if self.formula_type == Some(kind) {
            return;
        }
        self.formula_type = Some(kind);
        self.unset = Reader::document_pictures(reader.document())
            .into_iter()
            .filter(|name| self.formulae.contains_key(*name))
            .map(str::to_owned)
            .collect();
    }

    /// Moves the formulae on the page being read to the front of the queue.
    fn wanted_first_unset(&mut self, names: &[String]) {
        if names.is_empty() {
            return;
        }
        let (wanted, rest): (VecDeque<_>, VecDeque<_>) =
            self.unset.drain(..).partition(|name| names.contains(name));
        self.unset = wanted.into_iter().chain(rest).collect();
    }

    /// The handle a plate was reserved against, if it was.
    fn handed(&self, name: &str) -> Option<PictureHandle> {
        self.reserved.get(name).map(|picture| picture.handle)
    }

    fn schedule_layout(&mut self, context: &mut Context) {
        // A page that has just been put up is drawn when its pictures are
        // ready, so measuring the rest of a long one is not done in between.
        if self.passing && self.is_drawing() {
            return;
        }
        if self.layout_task.is_none() && self.reader.as_ref().is_some_and(Reader::layout_pending) {
            self.layout_task = context.spawn(Task::Sleep { seconds: 0 });
        }
    }

    /// Stop continuations and release the previous document’s pictures.
    fn release(&mut self, context: &mut Context) {
        for font in self.book_fonts.drain(..) {
            context.drop_font(font);
        }
        if let Some(task) = self.layout_task.take() {
            context.cancel(task);
        }
        for handle in self.handles.drain(..) {
            context.drop_picture(handle);
        }
        self.diagrams.clear();
        self.sources.clear();
        self.transfer = figures::Transfer::default();
        self.reducing = None;
        self.held.clear();
        self.unset.clear();
        self.formulae.clear();
        self.formula_type = None;
        self.offered.clear();
        self.reserved.clear();
        self.dithering = None;
        if let Some(task) = self.plating.take() {
            context.cancel(task);
        }
        self.next_handle = self.base;
        self.origin = None;
        self.wanted.clear();
        self.settled = false;
        if let Some((task, _)) = self.fetching.take() {
            context.cancel(task);
        }
        if let Some(task) = self.searching.take() {
            context.cancel(task);
        }
        self.copy = None;
    }
}

/// How far each picture is from the page being read, taken once per pass.
#[derive(Debug, Default)]
struct Nearness {
    /// The page being read, counted from nought.
    here: usize,
    /// The pictures on it.
    showing: Vec<String>,
    /// The page each picture is first drawn on.
    pages: std::sync::Arc<BTreeMap<String, usize>>,
}

impl Nearness {
    fn of(reader: &Reader) -> Self {
        Self {
            here: reader.page_number().saturating_sub(1),
            showing: reader
                .pictures_on_page()
                .into_iter()
                .map(str::to_owned)
                .collect(),
            pages: reader.picture_index(),
        }
    }

    /// Nought for a picture on the page being read, and a larger number the
    /// more turns away it is.
    ///
    /// A page ahead counts as nearer than the same page behind, because
    /// reading goes forwards: of two photographs a turn away, the one the
    /// next turn shows is the one worth holding. A picture the book does not
    /// draw on any page is as far away as anything can be.
    fn distance(&self, name: &str) -> usize {
        if self.showing.iter().any(|showing| showing == name) {
            return 0;
        }
        match self.pages.get(name) {
            Some(&page) if page >= self.here => {
                (page - self.here).saturating_mul(2).saturating_sub(1)
            }
            Some(&page) => (self.here - page).saturating_mul(2),
            None => usize::MAX,
        }
    }
}

/// What a copy of a book's notes is called, which becomes its file name on
/// the computer that receives it.
///
/// The book's name and what the file is, cut to fit the offer and with
/// nothing in it a file name cannot carry.
fn copy_title(book: &str) -> String {
    const LONGEST: usize = 200;
    let clean: String = book
        .chars()
        .map(|character| {
            if character.is_control() {
                ' '
            } else {
                character
            }
        })
        .collect();
    let clean = clean.trim();
    let mut end = clean.len().min(LONGEST);
    while !clean.is_char_boundary(end) {
        end -= 1;
    }
    match clean[..end].trim() {
        "" => "Notes".to_owned(),
        name => format!("{name} notes"),
    }
}

/// Resolves a picture's address against the page that named it.
///
/// A web page is a web page before it is a document, and somebody else wrote
/// it. A picture that named another host would have the device announce itself
/// to whoever the author chose -- a read receipt saying this reader opened
/// this page at this moment -- or knock on whatever else answers at that
/// address on the reader's own network. So an absolute address is taken only
/// when it is the page's own host or a sub-domain of it, and everything else
/// has to be a name inside the page.
///
/// Explicit HTTPS ports are supported, but an absolute image must use the
/// document's effective port. Root-relative paths stay on that origin.
/// Parent traversal, credentials and protocol-relative URLs are refused.
///
/// An application that reads only what its owner chose to follow can widen
/// this with [`picture_url_from`].
#[must_use]
pub fn picture_url(origin: &str, name: &str) -> Option<String> {
    picture_url_from(origin, name, PictureHosts::OwnSite)
}

/// Where an article's pictures may be fetched from.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum PictureHosts {
    /// The page's own host and its sub-domains, and nowhere else: see
    /// [`picture_url`].
    #[default]
    OwnSite,
    /// Any public web host as well, on the standard HTTPS port.
    ///
    /// For a reader of feeds its owner chose to follow. Publishers keep their
    /// pictures on a separate image host far more often than not: every
    /// newsletter on one large platform does, so under [`Self::OwnSite`] its
    /// articles showed captions with nothing above them. The owner chose this
    /// knowing a picture can also be a publisher's read receipt. What stays
    /// refused is the reader's own network: an address written as numbers, a
    /// name with no dot in it, and the names only a home network answers.
    Public,
}

/// [`picture_url`], with the hosts a picture may come from given.
#[must_use]
pub fn picture_url_from(origin: &str, name: &str, hosts: PictureHosts) -> Option<String> {
    if name.is_empty() || name.len() > MAX_PICTURE_NAME {
        return None;
    }
    let home = kobo_net::parse(origin).ok()?;
    if name.starts_with("https://") {
        let target = kobo_net::parse(name).ok()?;
        let host = target.host.to_ascii_lowercase();
        let home_host = home.host.to_ascii_lowercase();
        let same = host == home_host || host.ends_with(&format!(".{home_host}"));
        if same && target.port == home.port {
            return Some(name.to_owned());
        }
        let public = hosts == PictureHosts::Public && target.port == 443 && is_public_name(&host);
        return public.then(|| name.to_owned());
    }
    if name.contains("://") || name.starts_with("//") || name.starts_with("data:") {
        return None;
    }
    let escaped = name.to_ascii_lowercase();
    if name.contains('\\')
        || escaped.contains("%2e")
        || escaped.contains("%2f")
        || name.split('/').any(|part| part == "..")
    {
        return None;
    }
    let authority = origin
        .strip_prefix("https://")?
        .split(['/', '?', '#'])
        .next()?;
    let resolved = if name.starts_with('/') {
        format!("https://{authority}{name}")
    } else {
        let path = home.path.split('?').next()?;
        let directory = path.rsplit_once('/').map_or("", |(directory, _)| directory);
        format!("https://{authority}{directory}/{name}")
    };
    kobo_net::parse(&resolved).ok()?;
    Some(resolved)
}

/// Whether a host is a name on the public web rather than something on the
/// reader's own network.
///
/// By its shape alone, since nothing is looked up here: an address written
/// as numbers is refused whatever it is, because a public picture has a
/// name and a router does not need one, and so are a bare name and the
/// suffixes home networks hand out.
fn is_public_name(host: &str) -> bool {
    const HOME: [&str; 7] = [
        ".local",
        ".lan",
        ".home",
        ".internal",
        ".intranet",
        ".localhost",
        ".home.arpa",
    ];
    let host = host.trim_end_matches('.');
    let numeric = host.starts_with('[')
        || host.contains(':')
        || host.parse::<std::net::Ipv4Addr>().is_ok()
        || host
            .rsplit('.')
            .next()
            .is_some_and(|last| last.chars().all(|c| c.is_ascii_digit()));
    !numeric && host.contains('.') && !HOME.iter().any(|suffix| host.ends_with(suffix))
}

/// Reads one plate and brings it down to `plate`, or to the box of a formula
/// when it is a picture of one that came with the book.
///
/// Read in colour only for a panel that will show it: a colour read costs
/// twice the memory of a grey one at its peak, and a greyscale reader draws
/// the same picture either way.
fn read_plate(
    bytes: &[u8],
    colour: bool,
    formula: Option<&DisplayMetrics>,
    plate: (u32, u32),
) -> Result<kobo_image::Picture, kobo_image::ImageError> {
    let picture = if colour {
        kobo_image::decode_colour(bytes)
    } else {
        kobo_image::decode(bytes)
    }?;
    let (width, height) = formula.map_or(plate, |metrics| {
        formula_box((picture.width(), picture.height()), metrics)
    });
    if !colour && bytes.starts_with(&[0xff, 0xd8]) {
        fit_grey_plate(picture, width, height)
    } else {
        picture.fit(width, height)
    }
}

/// Average each source footprint for large greyscale plates. The horizontal
/// weights repeat on every row. Keeping them as integer intervals avoids a
/// floating-point filter over millions of samples on the single-core reader.
fn fit_grey_plate(
    picture: kobo_image::Picture,
    width: u32,
    height: u32,
) -> Result<kobo_image::Picture, kobo_image::ImageError> {
    let (w, h) = kobo_image::fitted_size((picture.width(), picture.height()), width, height);
    if (w, h) == (picture.width(), picture.height()) {
        return Ok(picture);
    }
    if w == 0 || h == 0 {
        return Err(kobo_image::ImageError::EmptyBox);
    }
    let (sw, sh) = (picture.width() as usize, picture.height() as usize);
    let (tw, th) = (w as usize, h as usize);
    // Express each pixel edge in units of the other image's width. Source
    // weights sum to sw on each output column, sh on each row.
    let spans = |source: usize, target: usize| -> Vec<_> {
        (0..target)
            .map(|i| {
                let a = i * source;
                let b = a + source;
                (a / target, b.div_ceil(target), a, b)
            })
            .collect()
    };
    let cols = spans(sw, tw);
    let mut grey = Vec::with_capacity(tw * th);
    let samples = picture.grey();
    let area = (sw * sh) as u64;
    for (first, last, top, bottom) in spans(sh, th) {
        for &(begin, end, left, right) in &cols {
            let mut total = 0u64;
            for y in first..last {
                let wy = bottom.min((y + 1) * th) - top.max(y * th);
                let mut row = 0u64;
                for x in begin..end {
                    let wx = right.min((x + 1) * tw) - left.max(x * tw);
                    row += u64::from(samples[y * sw + x]) * wx as u64;
                }
                total += row * wy as u64;
            }
            grey.push(u8::try_from((total + area / 2) / area).unwrap_or(255));
        }
    }
    kobo_image::Picture::from_grey(w, h, grey)
}

/// The box an illustration is fitted into, in pixels.
///
/// `None` on a panel so small the box has no area, which is not a device this
/// runs on but is a shape the arithmetic can produce.
/// How big a formula's picture is drawn.
///
/// Not the plate box, which is a fraction of the panel: a formula is not an
/// illustration and must not be blown up to fill one. It was typeset at
/// [`FORMULA_PICTURE_EM`] pixels to the em, so scaling it by the ratio of the
/// reading face's em to that one sets it at exactly the size of the text it
/// belongs to. A wide displayed equation is then brought back to the column,
/// keeping its shape, because a formula that overhangs the margin is worse
/// than a small one.
fn formula_box(source: (u32, u32), metrics: &DisplayMetrics) -> (u32, u32) {
    let em = u32::try_from(kobo_ui::FontSize::Body.em_in(kobo_ui::Face::Reading))
        .unwrap_or(FORMULA_PICTURE_EM);
    let (mut width, mut height) = kobo_doc::formula_size(source, em);
    let column = u32::try_from(metrics.width.max(1)).unwrap_or(width);
    if width > column {
        height = (height * column / width.max(1)).max(1);
        width = column;
    }
    (width, height)
}

fn plate_box(metrics: &DisplayMetrics) -> Option<(u32, u32)> {
    let width = metrics.tenth_mm(i32::from(PLATE_WIDTH_MM) * 10);
    let height = metrics.tenth_mm(i32::from(PLATE_HEIGHT_MM) * 10);
    match (u32::try_from(width), u32::try_from(height)) {
        (Ok(width), Ok(height)) if width > 0 && height > 0 => Some((width, height)),
        _ => None,
    }
}

/// Every picture a document refers to, before it is opened.
///
/// What an application asks in order to know what to fetch when the document
/// is a web page whose figures live somewhere else. The same order
/// [`BookView::missing_pictures`] uses, and available without a reader.
#[must_use]
pub fn pictures_in(document: &Document) -> Vec<&str> {
    let mut wanted = Vec::new();
    for block in &document.blocks {
        if let Block::Picture { name, .. } = block {
            if !wanted.contains(&name.as_str()) && wanted.len() < MAX_PICTURES {
                wanted.push(name.as_str());
            }
        }
    }
    wanted
}

#[cfg(test)]
mod tests {

    /// A paper's figure is asked for whole.
    ///
    /// arXiv serves the diagrams in a machine learning paper at around two
    /// megabytes each. Under the old half-megabyte ceiling every one of them
    /// came back cut off, failed to decode, and left an empty frame with a
    /// caption underneath: a paper read with no pictures in it at all.
    #[test]
    fn a_figure_the_size_arxiv_serves_one_is_not_cut_off() {
        let arxiv_figure = 2_251_637;
        assert!(
            super::MAX_PICTURE_BYTES >= arxiv_figure,
            "a {arxiv_figure} byte figure does not fit under {} bytes",
            super::MAX_PICTURE_BYTES
        );
    }

    use super::{picture_url, picture_url_from, pictures_in, BookView, PictureHosts, Step};
    use kobo_doc::{Block, Document};
    use kobo_read::{Memory, Reader};
    use kobo_sdk::{Command, Context, PictureHandle, Task, TaskError, TaskId, TaskOutcome};
    use std::collections::BTreeMap;

    #[test]
    fn a_publisher_family_uses_both_cuts_and_releases_them_on_close() {
        let mut context = Context::default();
        let mut view = BookView::new();
        let mut book =
            kobo_doc::html::parse(r#"<p style="font-family:Ink">The <em>second</em> word.</p>"#);
        for (name, italic, bytes) in [
            ("regular.ttf", false, kobo_text::SERIF_FONT),
            ("italic.ttf", true, kobo_text::SERIF_ITALIC_FONT),
        ] {
            book.fonts.insert(
                name.into(),
                kobo_doc::EmbeddedFont {
                    italic,
                    family: Some("Ink".into()),
                    bytes: bytes.to_vec(),
                    ..Default::default()
                },
            );
        }
        view.open(&mut context, book, Memory::default());
        let screen = view.screen("A book").unwrap();
        let runs = screen
            .nodes
            .iter()
            .find_map(|node| {
                if let kobo_ui::Node::RichText { spans, .. } = node {
                    Some(spans)
                } else {
                    None
                }
            })
            .unwrap();
        assert!(runs[0].presentation.book_font.is_some());
        assert!(runs[1].presentation.book_font.is_some());
        assert_ne!(
            runs[0].presentation.book_font,
            runs[1].presentation.book_font
        );
        view.close(&mut context);
        assert_eq!(
            context
                .take_commands()
                .iter()
                .filter(|cmd| matches!(cmd, Command::DropFont(_)))
                .count(),
            2
        );
    }

    /// Opening a paper draws none of its mathematics.
    ///
    /// This is what the whole arrangement is for. Typesetting a formula costs
    /// 4.7 ms on a Clara BW, and it used to happen while the markup was being
    /// read -- inside the one callback that opens a document, which the
    /// runtime allows 250 ms in total. Two hundred formulae is most of a
    /// second there, so a paper of them was capped at sixty-four and the rest
    /// of the paper read as text no matter how long its reader sat with it.
    #[test]
    fn opening_a_paper_draws_none_of_its_mathematics() {
        let mut context = Context::default();
        let mut view = BookView::new();

        view.open(&mut context, mathematical(200), Memory::default());

        #[cfg(not(feature = "raster"))]
        assert!(view.formulae.is_empty() && view.unset.is_empty());
        assert!(
            handed(&context.take_commands()).is_empty(),
            "a formula was drawn while the paper was opening"
        );
        assert!(
            view.reader()
                .expect("a paper")
                .picture_named("formula:0")
                .is_none(),
            "a formula had a picture before anything had drawn one"
        );
    }

    /// A web page of `paragraphs`, each with a formula in it.
    #[cfg(feature = "raster")]
    fn long_page(paragraphs: usize) -> String {
        let paragraph = |index| {
            format!(
                "<p>Paragraph {index} goes on for long enough to be a paragraph of a paper, \
                 and takes <math alttext=\"x_{{{index}}}\"><mi>x</mi></math> as given before \
                 it says what follows from it.</p>"
            )
        };
        (0..paragraphs).map(paragraph).collect::<Vec<_>>().concat()
    }

    #[cfg(feature = "raster")]
    fn opened_page(context: &mut Context, html: &str) -> BookView {
        let mut view = BookView::new();
        assert!(view.open_html(
            context,
            html,
            "https://arxiv.org/html/2401.00001v2/",
            Memory::default(),
        ));
        view
    }

    /// Turning the page measures nothing that is not on it.
    ///
    /// Every turn asks whether a figure can be fetched, and a paper with none
    /// left to fetch took that for the end of its pictures: it measured in
    /// whatever formulas were typeset by then, and laid the whole paper out
    /// again before the page turned to could be shown. On a Clara BW a turn
    /// in a 60 page paper took half a second until the last formula was in.
    #[cfg(feature = "raster")]
    #[test]
    fn turning_a_page_does_not_measure_formulas_for_the_pages_after_it() {
        let mut context = Context::default();
        let mut view = opened_page(&mut context, &long_page(120));
        let far = view.unset.pop_back().expect("a formula to typeset");
        let drawn = super::draw_formula(
            &view.formulae[&far],
            view.formula_type.expect("the size of the words"),
        )
        .expect("a typeset formula");
        view.offered.insert(far.clone(), drawn);

        let _ = view.act(
            &mut context,
            kobo_sdk::action_id(kobo_read::action::FORWARD),
        );

        assert_eq!(view.reader().expect("a paper").page_number(), 2);
        assert!(
            view.offered.contains_key(&far),
            "a formula from the end of the paper was measured on the way to page 2"
        );
        drain(&mut view);
        assert!(
            view.reader()
                .expect("a paper")
                .picture_named(&far)
                .is_some(),
            "a formula that waited was never measured"
        );
    }

    /// A long web page answers before all of it is laid out, and the whole of
    /// it is still laid out and typeset in the end.
    #[cfg(feature = "raster")]
    #[test]
    fn a_long_web_page_is_laid_out_between_taps_and_finishes_its_formulas() {
        let mut context = Context::default();
        let short = opened_page(&mut context, &long_page(40));
        assert!(!short.reader().expect("a page").layout_pending());

        let mut view = opened_page(&mut context, &long_page(1_200));
        assert!(view.reader().expect("a paper").layout_pending());

        for _ in 0..3 {
            let _ = view.act(
                &mut context,
                kobo_sdk::action_id(kobo_read::action::FORWARD),
            );
        }
        let mut steps = 0;
        while let Some(task) = view.layout_task.or(view.plating) {
            let mut context = Context::default();
            let _ = view.woke(&mut context, task, &TaskOutcome::Completed(Vec::new()));
            steps += 1;
            assert!(steps < 20_000, "the paper never came to rest");
        }

        let reader = view.reader().expect("a paper");
        assert!(!reader.layout_pending());
        assert_eq!(reader.page_number(), 4, "the page moved under its reader");
        assert!(view.unset.is_empty() && view.offered.is_empty());
        let last = format!("{}1199", kobo_doc::FORMULA_PICTURE_PREFIX);
        assert!(reader.picture_named(&last).is_some());
        assert!(!view.page_wants_work());
    }

    /// And then every one of them is drawn, off the opening callback.
    ///
    /// Two hundred is over three times the sixty-four this used to stop at.
    #[cfg(feature = "raster")]
    #[test]
    fn every_formula_in_a_paper_is_typeset_by_the_pipeline() {
        let mut context = Context::default();
        let mut view = BookView::new();

        view.open(&mut context, mathematical(200), Memory::default());
        let _ = context.take_commands();
        drain(&mut view);

        let reader = view.reader().expect("a paper");
        let undrawn: Vec<String> = (0..200)
            .map(|index| format!("{}{index}", kobo_doc::FORMULA_PICTURE_PREFIX))
            .filter(|name| reader.picture_named(name).is_none())
            .collect();
        assert!(
            undrawn.is_empty(),
            "{} of two hundred formulae were never typeset: {:?}",
            undrawn.len(),
            &undrawn[..undrawn.len().min(5)]
        );
    }

    /// Enlarging the words enlarges the mathematics among them.
    ///
    /// The picture is drawn for one size of type, and once kept that size
    /// whatever the reader did next: a person who needed larger letters got
    /// them everywhere but in the equations.
    #[cfg(feature = "raster")]
    #[test]
    fn a_formula_grows_with_the_words_around_it() {
        let mut context = Context::default();
        let mut view = BookView::new();
        let name = format!("{}0", kobo_doc::FORMULA_PICTURE_PREFIX);
        view.open(&mut context, mathematical(3), Memory::default());
        drain(&mut view);
        let drawn = |view: &BookView| {
            let picture = view.reader().unwrap().picture_named(&name).unwrap();
            (picture.handle, picture.source.0)
        };
        let (handle, before) = drawn(&view);

        for _ in 0..3 {
            let _ = view.act(&mut context, kobo_sdk::action_id(kobo_read::action::LARGER));
        }
        let mut commands = context.take_commands();
        while let Some(task) = view.plating {
            // Some picture of it stands on the page throughout.
            let _ = drawn(&view);
            let mut context = Context::default();
            let _ = view.woke(&mut context, task, &TaskOutcome::Completed(Vec::new()));
            commands.extend(context.take_commands());
        }
        let dropped = commands
            .iter()
            .any(|command| matches!(command, Command::DropPicture(gone) if *gone == handle));
        let (replaced, after) = drawn(&view);
        assert!(after > before, "{before} wide at both sizes");
        assert_ne!(replaced, handle);
        assert!(dropped, "the smaller picture was left behind");
    }

    /// No pass of the pipeline may run for as long as the runtime allows a
    /// whole callback.
    ///
    /// This is the property that makes the ceiling above safe at any speed. A
    /// machine that cannot typeset two hundred formulae quickly does fewer of
    /// them per pass rather than holding the panel, so the assertion is the
    /// runtime's own deadline rather than a number chosen for this machine:
    /// where the budget matters, it is the budget that keeps this true.
    #[cfg(feature = "raster")]
    #[test]
    fn no_pass_of_the_pipeline_holds_the_panel_past_its_deadline() {
        let mut context = Context::default();
        let mut view = BookView::new();

        view.open(&mut context, mathematical(200), Memory::default());
        let _ = context.take_commands();
        let (passes, longest) = drain(&mut view);

        assert!(passes > 1, "the whole pipeline ran in a single pass");
        assert!(
            longest < kobo_sdk::CALLBACK_DEADLINE,
            "a pass ran for {longest:?}, against a {:?} deadline",
            kobo_sdk::CALLBACK_DEADLINE
        );
    }

    /// A formula is never asked for over the radio.
    ///
    /// It names no file anywhere: the document carries the LaTeX and the
    /// reader draws it. Asking for one turns `formula:0` into an address
    /// beside the paper and spends the device's only connection finding out
    /// there is nothing there.
    #[test]
    fn a_formula_is_never_fetched_from_the_web() {
        let mut context = Context::default();
        let mut view = BookView::new();

        assert!(view.open_html(
            &mut context,
            "<p>we take <math display=\"block\" alttext=\"x\"><mi>x</mi></math> as given.</p>\
             <img src=\"x1.png\">",
            "https://arxiv.org/html/2401.00001v2/",
            Memory::default(),
        ));

        assert_eq!(
            fetched(&context.take_commands()),
            vec!["https://arxiv.org/html/2401.00001v2/x1.png".to_owned()],
            "a formula was asked for over the radio"
        );
        assert!(
            !view
                .missing_pictures()
                .iter()
                .any(|name| name.starts_with(kobo_doc::FORMULA_PICTURE_PREFIX)),
            "a formula was listed as a picture the web could supply: {:?}",
            view.missing_pictures()
        );
    }

    /// A paper's figures and its formulae do not take room from each other.
    ///
    /// They used to share one allowance of sixty-four, filled in whatever
    /// order the document happened to mention them, so a paper with more
    /// mathematics than that lost its last few formulae to its first figure --
    /// silently, because a formula with no picture reads as text and looks
    /// like one nobody chose to draw.
    #[cfg(feature = "raster")]
    #[test]
    fn a_papers_figures_and_its_formulae_do_not_take_room_from_each_other() {
        let plate = plate_bytes();
        let mut context = Context::default();
        let mut view = BookView::new();

        let mut document = mathematical(super::MAX_PICTURES + 8);
        document.blocks.push(Block::Picture {
            name: "plate.png".to_owned(),
            alt: "A figure".to_owned(),
            illustration: true,
        });
        document
            .images
            .insert("plate.png".to_owned(), plate.clone());
        view.open(&mut context, document, Memory::default());
        let _ = context.take_commands();
        drain(&mut view);

        let reader = view.reader().expect("a paper");
        let last = format!(
            "{}{}",
            kobo_doc::FORMULA_PICTURE_PREFIX,
            super::MAX_PICTURES + 7
        );
        assert!(
            reader.picture_named(&last).is_some(),
            "the paper's last formula lost its room to a figure"
        );
        assert!(
            reader.picture_named("plate.png").is_some(),
            "the figure lost its room to the paper's formulae"
        );
    }

    /// A page can name anything at all, and most of it is not a picture this
    /// device is willing to go and get. The rule is the page's own host: what
    /// a document refers to is fetched from where the document came from.
    #[test]
    fn a_reader_of_followed_feeds_takes_pictures_from_public_hosts_and_never_the_home_network() {
        let origin = "https://www.slowboring.com/p/permitting";
        let cdn = "https://substackcdn.com/image/fetch/$s_!woHD!,w_1456,c_limit,f_auto/https%3A%2F%2Fexample.s3.amazonaws.com%2Fa.jpeg";
        assert_eq!(picture_url(origin, cdn), None);
        assert_eq!(
            picture_url_from(origin, cdn, PictureHosts::Public).as_deref(),
            Some(cdn)
        );
        for refused in [
            "https://192.168.1.1/a.png",
            "https://10.0.0.2/a.png",
            "https://[fe80::1]/a.png",
            "https://router/a.png",
            "https://printer.local/a.png",
            "https://nas.lan/a.png",
            "https://box.home.arpa/a.png",
            "https://images.example.com:8443/a.png",
            "http://images.example.com/a.png",
            "//images.example.com/a.png",
        ] {
            assert_eq!(
                picture_url_from(origin, refused, PictureHosts::Public),
                None,
                "{refused}"
            );
        }
        assert_eq!(
            picture_url_from(origin, "/img/a.png", PictureHosts::Public).as_deref(),
            Some("https://www.slowboring.com/img/a.png")
        );
    }

    #[test]
    fn a_picture_address_that_leaves_the_page_is_refused() {
        let origin = "https://arxiv.org/html/2401.00001v2/";
        assert_eq!(
            picture_url(origin, "x1.png").as_deref(),
            Some("https://arxiv.org/html/2401.00001v2/x1.png")
        );
        // A name beside a page whose address does not end in a slash resolves
        // against the directory it is in, which is what every browser does.
        assert_eq!(
            picture_url("https://example.org/a/page.html", "x1.png").as_deref(),
            Some("https://example.org/a/x1.png")
        );
        // The page's own host, and a sub-domain of it, are the page.
        assert_eq!(
            picture_url(origin, "https://arxiv.org/x1.png").as_deref(),
            Some("https://arxiv.org/x1.png")
        );
        assert_eq!(
            picture_url(origin, "https://static.arxiv.org/x1.png").as_deref(),
            Some("https://static.arxiv.org/x1.png")
        );
        assert_eq!(
            picture_url(origin, "/images/photo.png").as_deref(),
            Some("https://arxiv.org/images/photo.png")
        );
        assert_eq!(
            picture_url("https://example.org:8443/story", "/photo.png").as_deref(),
            Some("https://example.org:8443/photo.png")
        );
        assert_eq!(
            picture_url(
                "https://example.org:8443/story",
                "https://example.org:8443/photo.png"
            )
            .as_deref(),
            Some("https://example.org:8443/photo.png")
        );
        assert!(picture_url(
            "https://example.org:8443/story",
            "https://example.org/photo.png"
        )
        .is_none());
        assert!(picture_url(
            "https://example.org/story",
            "https://example.org:8443/photo.png"
        )
        .is_none());
        assert_eq!(
            picture_url("https://example.org", "photo.png").as_deref(),
            Some("https://example.org/photo.png")
        );
        for hostile in [
            "",
            "../../../secrets.png",
            "..%2f..%2fsecrets.png",
            "%2e%2e/secrets.png",
            "..\\secrets.png",
            "http://example.org/x1.png",
            "//example.org/x1.png",
            "data:image/png;base64,AAAA",
            // Another host is another host however it is spelled, and the page
            // is written by whoever wrote the page.
            "https://example.org/x1.png",
            "https://arxiv.org.example.org/x1.png",
            "https://evil.org/?a=arxiv.org",
        ] {
            assert!(
                picture_url(origin, hostile).is_none(),
                "{hostile:?} was allowed"
            );
        }
        // A page fetched from somewhere this device would not fetch from can
        // vouch for nothing, so nothing absolute resolves against it.
        assert!(picture_url("http://example.org/a/", "https://example.org/x.png").is_none());
        assert!(picture_url("https://user@arxiv.org/a/", "https://arxiv.org/x.png").is_none());
    }

    /// A formula claims the room it will actually be drawn in.
    ///
    /// The size claimed when a picture is reserved is the size the page is
    /// laid out at, and the size it is fitted to when it is decoded is the
    /// size of the pixels that arrive. A formula that reserved a plate's box
    /// and then arrived at the size of the text kept the larger rectangle:
    /// half again as large as the words beside it, and blurred, because the
    /// smaller bitmap was stretched back up to fill it.
    #[test]
    fn a_formula_reserves_the_room_it_is_drawn_in_rather_than_a_plate_box() {
        let mut context = Context::default();
        let mut view = BookView::new();
        // Far smaller than a plate's box, so a plate's fitting would leave it
        // at the pixels it was drawn at and the mistake would be visible.
        let source = (120, 60);
        let name = format!("{}0", kobo_doc::FORMULA_PICTURE_PREFIX);
        let mut blocks = prose(4);
        blocks.push(Block::Picture {
            name: name.clone(),
            alt: "\\sqrt{N}".to_owned(),
            illustration: false,
        });
        let document = Document {
            blocks,
            images: [(
                name.clone(),
                kobo_image::encode_png_grey(
                    source.0,
                    source.1,
                    &vec![128; (source.0 * source.1) as usize],
                )
                .expect("a png of a formula"),
            )]
            .into_iter()
            .collect(),
            ..Document::default()
        };
        view.open(&mut context, document, Memory::default());
        let claimed = view
            .reader()
            .and_then(|reader| reader.picture_named(&name))
            .expect("the formula was reserved")
            .source;

        let metrics = context.metrics();
        let em = u32::try_from(kobo_ui::FontSize::Body.em_in(kobo_ui::Face::Reading))
            .expect("a reading em");
        assert_ne!(
            kobo_doc::formula_size(source, em),
            kobo_image::fitted_size(
                source,
                super::plate_box(&metrics).expect("a plate box").0,
                super::plate_box(&metrics).expect("a plate box").1,
            ),
            "a plate's box and a formula's are the same size, so this proves nothing"
        );
        assert_eq!(
            claimed,
            kobo_doc::formula_size(source, em),
            "a formula reserved room that is not the room it is drawn in"
        );
    }

    /// A page of prose, so that the room a plate takes is the difference
    /// between one page and two.
    fn prose(blocks: usize) -> Vec<Block> {
        (0..blocks)
            .map(|_| {
                Block::Paragraph(
                    "Once upon a time there were four little rabbits, and their names were \
                     Flopsy, Mopsy, Cotton-tail and Peter."
                        .to_owned(),
                )
            })
            .collect()
    }

    fn plate_bytes() -> Vec<u8> {
        kobo_image::encode_png_grey(1200, 2000, &vec![128; 1200 * 2000]).expect("a png of a plate")
    }

    /// A paper of `count` formulae, each set on a line of its own.
    fn mathematical(count: usize) -> Document {
        let mut blocks = prose(2);
        let mut formulae = BTreeMap::new();
        for index in 0..count {
            let name = format!("{}{index}", kobo_doc::FORMULA_PICTURE_PREFIX);
            formulae.insert(name.clone(), "\\frac{6\\pi}{11}".to_owned());
            blocks.push(Block::Picture {
                name,
                alt: "(6 π)/11".to_owned(),
                illustration: false,
            });
        }
        Document {
            blocks,
            formulae,
            ..Document::default()
        }
    }

    /// Carries the pipeline to a standstill, answering every sleep it asks for.
    ///
    /// Returns how many passes it took and the longest any one of them ran,
    /// which is the number the runtime's callback deadline is about.
    ///
    /// A fresh context per pass, because a bare [`Context`] counts work out and
    /// never counts it back in: the lane a finished task occupied is freed by
    /// the runtime dispatching its answer, and there is no runtime here. Left
    /// on one context the pipeline stalls after four passes, which is a
    /// property of the harness and not of the view.
    #[cfg(feature = "raster")]
    fn drain(view: &mut BookView) -> (usize, std::time::Duration) {
        let mut passes = 0;
        let mut longest = std::time::Duration::ZERO;
        while let Some(task) = view.plating {
            let mut context = Context::default();
            let started = std::time::Instant::now();
            let _ = view.woke(&mut context, task, &TaskOutcome::Completed(Vec::new()));
            longest = longest.max(started.elapsed());
            passes += 1;
            assert!(passes < 10_000, "the pipeline never came to rest");
        }
        (passes, longest)
    }

    fn illustrated(plate: &[u8]) -> Document {
        illustrated_after(plate, 12)
    }

    /// A book of `paragraphs` paragraphs with one plate after them.
    fn illustrated_after(plate: &[u8], paragraphs: usize) -> Document {
        let mut blocks = prose(paragraphs);
        blocks.push(Block::Picture {
            name: "plate.png".to_owned(),
            alt: "Four rabbits".to_owned(),
            illustration: true,
        });
        Document {
            blocks,
            images: [("plate.png".to_owned(), plate.to_vec())]
                .into_iter()
                .collect(),
            ..Document::default()
        }
    }

    fn handed(commands: &[Command]) -> Vec<(PictureHandle, u32, u32)> {
        commands
            .iter()
            .filter_map(|command| match command {
                Command::PutPicture {
                    handle,
                    width,
                    height,
                    ..
                } => Some((*handle, *width, *height)),
                _ => None,
            })
            .collect()
    }

    fn fetched(commands: &[Command]) -> Vec<String> {
        commands
            .iter()
            .filter_map(|command| match command {
                Command::Spawn {
                    work: Task::Fetch { url, .. },
                    ..
                } => Some(url.clone()),
                _ => None,
            })
            .collect()
    }

    fn dropped(commands: &[Command]) -> Vec<PictureHandle> {
        commands
            .iter()
            .filter_map(|command| match command {
                Command::DropPicture(handle) => Some(*handle),
                _ => None,
            })
            .collect()
    }

    /// A page of markup opens the same reader a book does.
    ///
    /// This is the whole point of the shared surface: an application that has
    /// some HTML hands it over and is done, rather than flattening it to a
    /// string of its own and losing every heading, link and figure the page
    /// had. The pictures a page names live at addresses instead of inside a
    /// file, so opening one also starts going and getting them.
    #[test]
    fn a_page_of_markup_opens_the_reader_and_goes_after_what_it_names() {
        let mut context = Context::default();
        let mut view = BookView::new();

        assert!(view.open_html(
            &mut context,
            "<h1>A paper</h1><p>A body.</p><img src=\"x1.png\" alt=\"A plot\">",
            "https://arxiv.org/html/2401.00001v2/",
            Memory::default(),
        ));
        assert!(view.is_open(), "the page did not open the reader");

        let asked = fetched(&context.take_commands());
        assert_eq!(
            asked,
            vec!["https://arxiv.org/html/2401.00001v2/x1.png".to_owned()],
            "the figure was not asked for beside the page that names it"
        );
    }

    /// Markup with nothing in it is not a document, and opening the reader on
    /// it would leave somebody staring at a blank page with no way to tell
    /// that the fetch, rather than the paper, was the thing that was empty.
    #[test]
    fn a_page_with_nothing_in_it_does_not_open() {
        let mut context = Context::default();
        let mut view = BookView::new();

        assert!(!view.open_html(
            &mut context,
            "<html><head><style>p { color: red }</style></head><body></body></html>",
            "https://example.org/a/",
            Memory::default(),
        ));
        assert!(!view.is_open(), "an empty page opened the reader");
        assert!(fetched(&context.take_commands()).is_empty());
    }

    #[test]
    fn a_failed_continuation_does_not_move_the_next_picture_past_its_header() {
        let mut context = Context::default();
        let mut view = BookView::new();
        assert!(view.open_html(
            &mut context,
            r#"<p>A paper</p><img src="a.png"><img src="b.png">"#,
            "https://arxiv.org/html/2401.00001v2/",
            Memory::default(),
        ));
        let mut packet = vec![0; super::MAX_PICTURE_BYTES as usize];
        packet[..8].copy_from_slice(b"\x89PNG\r\n\x1a\n");
        for (outcome, file, start) in [
            (
                TaskOutcome::Completed(packet),
                "a.png",
                super::MAX_PICTURE_BYTES,
            ),
            (TaskOutcome::Failed(TaskError::Unreachable), "b.png", 0),
        ] {
            let task = view.fetching.as_ref().unwrap().0;
            let mut next = Context::default();
            let _ = view.woke(&mut next, task, &outcome);
            assert!(next.take_commands().iter().any(|command| matches!(command,
                Command::Spawn { work: Task::Fetch { url, offset, .. }, .. }
                if url.ends_with(file) && *offset == start
            )));
        }
    }

    /// Pictures are fetched one at a time, and a picture that will not come is
    /// not allowed to stop the ones behind it.
    #[test]
    fn pictures_are_asked_for_one_at_a_time_and_a_failure_does_not_stall_the_rest() {
        let mut context = Context::default();
        let mut view = BookView::new();

        assert!(view.open_html(
            &mut context,
            "<p>A body.</p><img src=\"x1.png\"><img src=\"https://evil.example/x2.png\">\
             <img src=\"x3.png\">",
            "https://arxiv.org/html/2401.00001v2/",
            Memory::default(),
        ));
        assert_eq!(
            fetched(&context.take_commands()),
            vec!["https://arxiv.org/html/2401.00001v2/x1.png".to_owned()],
            "more than one picture was asked for at once"
        );

        let first = view
            .fetching
            .as_ref()
            .expect("the first fetch was not remembered")
            .0;
        let _ = view.woke(
            &mut context,
            first,
            &TaskOutcome::Failed(TaskError::Unreachable),
        );
        // The second is another host's, so it is skipped without being asked
        // for at all and the third is what comes next.
        assert_eq!(
            fetched(&context.take_commands()),
            vec!["https://arxiv.org/html/2401.00001v2/x3.png".to_owned()],
            "a refused address stopped the pictures behind it"
        );
    }

    /// A figure on the page being read is asked for before those that come
    /// ahead of it in the document, and is on the page as soon as it is in.
    /// The others wait for one another, so the text moves once for them all.
    #[test]
    fn a_figure_on_the_page_being_read_comes_first_and_is_not_kept_waiting() {
        let words = "<p>Once upon a time there were four little rabbits, and their \
                     names were Flopsy, Mopsy, Cotton-tail and Peter.</p>"
            .repeat(60);
        let few = "<p>And then they went home again, all four of them.</p>".repeat(30);
        let html = format!(
            "<article>{words}<img src=\"far.png\" alt=\"Far\">{words}\
             <p>The results.</p><img src=\"here.png\" alt=\"Here\">\
             <img src=\"beside.png\" alt=\"Beside\">{few}\
             <img src=\"last.png\" alt=\"Last\"></article>"
        );
        let origin = "https://arxiv.org/html/2401.00001v2/";
        let results = kobo_doc::html::parse(&html)
            .blocks
            .iter()
            .position(|block| format!("{block:?}").contains("The results."))
            .expect("the paragraph is in the document");
        let mut context = Context::default();
        let mut view = BookView::new();
        let memory = Memory {
            at: u32::try_from(results).unwrap(),
            ..Memory::default()
        };
        assert!(view.open_html(&mut context, &html, origin, memory));
        let mut asked = Vec::new();
        let mut repainted = Vec::new();
        while let Some((task, name)) = view.fetching.clone() {
            // What a finished task gives back, the runtime's count included.
            let mut context = Context::default();
            let step = view.woke(&mut context, task, &TaskOutcome::Completed(plate_bytes()));
            if step == Step::Repaint {
                repainted.push(name.clone());
            }
            asked.push(name);
        }
        assert_eq!(asked, ["here.png", "beside.png", "last.png", "far.png"]);
        assert_eq!(repainted, ["beside.png", "far.png"]);
        assert!(view.missing_pictures().is_empty());
    }

    #[test]
    #[cfg(feature = "raster")]
    fn fixed_pages_keep_their_art_and_text_beyond_the_figure_limit() {
        let spine = r#"<itemref idref="a"/>"#.repeat(super::MAX_PICTURES + 1);
        let opf = format!(
            r#"<package><metadata><meta property="rendition:layout">pre-paginated</meta></metadata>
            <manifest><item id="a" href="page.xhtml"/><item id="b" href="blank.xhtml"/></manifest>
            <spine>{spine}<itemref idref="b"/></spine></package>"#
        );
        let xml = br#"<html><head><meta name="viewport" content="width=200,height=100"/><style>body > p {left:80px; top:10px; font-size:18px}</style></head>
            <body><img style="position:absolute; width:50px; height:50px" src="art.png"/>
            <svg width="200" height="100"><rect x="185" y="5" width="10" height="10"/></svg><p>Hello</p></body></html>"#;
        let bytes = kobo_doc::zip::stored(&[
            ("META-INF/container.xml".into(), br#"<container><rootfiles><rootfile full-path="book.opf"/></rootfiles></container>"#.to_vec()),
            ("book.opf".into(), opf.into_bytes()),
            ("page.xhtml".into(), xml.to_vec()),
            ("blank.xhtml".into(), b"<html><body/></html>".to_vec()),
            ("art.png".into(), kobo_image::encode_png_grey(2,2,&[0;4]).unwrap()),
        ]).unwrap();
        let doc = kobo_doc::epub::parse(&bytes).unwrap();
        let mut view = BookView::new();
        view.open(&mut Context::default(), doc, Memory::default());
        assert_eq!(
            view.reader.as_ref().unwrap().page_count(),
            super::MAX_PICTURES + 2
        );
        assert_eq!(view.reserved.len(), super::MAX_PICTURES + 1);
        let key = format!("{}{}", super::FIXED_PREFIX, super::MAX_PICTURES);
        let document = view.reader.as_ref().unwrap().document();
        assert_eq!(
            document.plate_art.len(),
            1,
            "all 65 pages share the same source"
        );
        let pixels =
            super::vectors::draw_with_fonts(&view.sources[&key], (200, 100), Some(document))
                .unwrap()
                .into_grey();
        assert!(pixels[20 * 200 + 20] < 20);
        assert!(pixels[10 * 200 + 190] < 20);
        assert!(pixels
            .chunks_exact(200)
            .take(40)
            .any(|row| row[80..160].iter().any(|&g| g < 100)));
        assert!(pixels[50 * 200..].iter().all(|&g| g == 255));
    }

    /// A plate is measured from its header and decoded later.
    ///
    /// Opening The Tale of Peter Rabbit on the panel decoded twenty-eight
    /// images inside a lifecycle callback and took 2,784 milliseconds doing
    /// it, against a deadline of 250. Reading the headers costs microseconds
    /// and answers the only question pagination has, so the book opens at the
    /// page count it will be read at and the pixels arrive afterwards.
    #[test]
    fn a_book_of_plates_is_measured_from_its_headers_and_decoded_afterwards() {
        let plate = plate_bytes();
        let mut context = Context::default();
        let metrics = context.metrics();

        // As many paragraphs as fill a page, so that the plate has nowhere
        // to go but another one. With room left under the words a plate is
        // set a little smaller to stay with them, and the count of pages
        // would then say nothing about whether it had been measured.
        let pages = |paragraphs| {
            let bare = Document {
                blocks: prose(paragraphs),
                ..Document::default()
            };
            Reader::open(bare, Memory::default(), &metrics).page_count()
        };
        let full = (1..200)
            .find(|paragraphs| pages(paragraphs + 1) > 1)
            .expect("no number of paragraphs filled a page");
        let without = pages(full);

        let mut view = BookView::new();
        view.open(
            &mut context,
            illustrated_after(&plate, full),
            Memory::default(),
        );

        assert_eq!(
            view.queued(),
            1,
            "the plate should be queued rather than decoded"
        );
        assert!(
            handed(&context.take_commands()).is_empty(),
            "a plate was decoded while the book was opening"
        );
        assert!(
            view.reader().expect("a book").page_count() > without,
            "the book was not measured around the room the plate takes"
        );
    }

    /// The room claimed from the header is the room the decoder asks for.
    #[test]
    fn the_room_claimed_from_a_header_is_the_room_the_decoder_wants() {
        let plate = plate_bytes();
        let mut context = Context::default();
        let metrics = context.metrics();
        let (width, height) = super::plate_box(&metrics).expect("a panel with room on it");

        let mut view = BookView::new();
        view.open(&mut context, illustrated(&plate), Memory::default());

        let decoded = kobo_image::decode(&plate)
            .expect("decode")
            .fit(width, height)
            .expect("fit");
        assert_eq!(
            view.reader()
                .and_then(|reader| reader.picture_named("plate.png"))
                .map(|picture| picture.source),
            Some((decoded.width(), decoded.height())),
            "the size claimed from the header is not the size the decoder produces"
        );
    }

    /// And the pixels, when they come, go into the room already reserved.
    #[test]
    fn a_queued_plate_is_handed_over_against_the_handle_it_was_measured_at() {
        let plate = plate_bytes();
        let mut context = Context::default();
        let mut view = BookView::new();
        let document = Document {
            blocks: vec![Block::Picture {
                name: "plate.png".to_owned(),
                alt: "Four rabbits".to_owned(),
                illustration: true,
            }],
            images: [("plate.png".to_owned(), plate)].into_iter().collect(),
            ..Document::default()
        };
        view.open(&mut context, document, Memory::default());
        assert!(view.preparing_cover());
        let claimed = view
            .reader()
            .and_then(|reader| reader.picture_named("plate.png"))
            .expect("the plate was reserved");
        let first_task = view.plating.expect("the queue was not started");
        let _ = context.take_commands();

        // The first pass reads the plate and asks for another; the second
        // reduces it to the panel's greys and hands it over. Neither half is
        // allowed to take as long as both would.
        let step = view.woke(&mut context, first_task, &TaskOutcome::Cancelled);
        assert!(
            handed(&context.take_commands()).is_empty(),
            "a plate was decoded and dithered in one callback"
        );
        assert_eq!(step, Step::Quiet, "a plate off screen asked for a repaint");
        assert!(
            view.dithering.is_some(),
            "the plate was not read out of the book"
        );
        assert!(view.preparing_cover());
        let next = view.plating.expect("another pass was not asked for");

        let step = view.woke(&mut context, next, &TaskOutcome::Cancelled);
        assert!(!view.preparing_cover());
        assert_eq!(
            handed(&context.take_commands()),
            vec![(claimed.handle, claimed.source.0, claimed.source.1)],
            "the plate did not fill the frame that was standing in for it"
        );
        assert_eq!(
            step,
            Step::Repaint,
            "the plate on the page arrived without asking to be drawn"
        );
        assert!(
            view.dithering.is_none(),
            "the decoded plate was kept after it was drawn"
        );
    }

    /// A sleep belonging to somebody else is not this view's to answer.
    #[test]
    fn a_task_that_was_not_the_pipelines_is_left_alone() {
        let mut context = Context::default();
        let mut view = BookView::new();
        assert_eq!(
            view.woke(&mut context, TaskId(7), &TaskOutcome::Cancelled),
            Step::Elsewhere,
            "an unrelated task was taken for a plate"
        );
    }

    /// Leaving a document gives back every handle the runtime was holding.
    ///
    /// The runtime frees pictures when an application exits, which is no help
    /// at all to one that stays open: a book of plates was costing the device
    /// several megabytes of decoded greyscale while its owner was back on the
    /// shelf looking at covers.
    #[test]
    fn leaving_a_document_gives_back_every_handle_the_runtime_was_holding() {
        let plate = plate_bytes();
        let mut context = Context::default();
        let mut view = BookView::new();
        view.open(&mut context, illustrated(&plate), Memory::default());
        let handle = view
            .reader()
            .and_then(|reader| reader.picture_named("plate.png"))
            .expect("the plate was reserved")
            .handle;
        let _ = context.take_commands();

        view.close(&mut context);

        assert_eq!(
            dropped(&context.take_commands()),
            vec![handle],
            "the runtime was left holding the plates"
        );
        assert!(!view.is_open(), "the parsed document was kept");
        assert_eq!(view.queued(), 0, "the queue outlived the document");
    }

    /// A web page names its figures and carries none of them.
    #[test]
    fn a_page_whose_figures_live_elsewhere_says_which_ones_it_wants() {
        let mut context = Context::default();
        let mut view = BookView::new();
        let document = kobo_doc::html::parse(
            "<article><p>A paper.</p><img src=\"x1.png\" alt=\"A figure\"></article>",
        );
        assert_eq!(pictures_in(&document), vec!["x1.png"]);

        view.open(&mut context, document, Memory::default());

        assert_eq!(
            view.missing_pictures(),
            vec!["x1.png".to_owned()],
            "a figure with no bytes was not asked for"
        );
        assert_eq!(view.queued(), 0, "a figure with no bytes was queued anyway");
    }

    /// And when they arrive, the page is measured around them.
    #[test]
    fn a_figure_fetched_afterwards_is_measured_in_and_keeps_the_readers_place() {
        kobo_text::install(kobo_sdk::DisplayMetrics::default()).expect("the bundled fonts");
        let plate = plate_bytes();
        let mut context = Context::default();
        let mut view = BookView::new();
        let mut html = String::from("<article>");
        for _ in 0..12 {
            html.push_str("<p>Once upon a time there were four little rabbits.</p>");
        }
        html.push_str("<img src=\"x1.png\" alt=\"A figure\"></article>");
        view.open(
            &mut context,
            kobo_doc::html::parse(&html),
            Memory::default(),
        );
        let without = view.reader().expect("a paper").page_count();

        assert!(
            view.provide_picture("x1.png", plate),
            "the figure the page asked for was refused"
        );
        assert_eq!(
            view.queued(),
            0,
            "an offered figure was queued before it was measured"
        );
        assert!(
            view.settle_pictures(&mut context),
            "measuring the offered figure changed nothing"
        );

        assert_eq!(view.queued(), 1, "the settled figure was not queued");
        assert!(
            view.missing_pictures().is_empty(),
            "the figure is still wanted"
        );
        assert!(
            view.reader().expect("a paper").page_count() > without,
            "the paper was not measured around the room the figure takes"
        );
    }

    /// Bytes for something the page never mentioned are not held.
    #[test]
    fn plain_markdown_and_html_keep_their_anchor_across_orientation_changes() {
        let prose =
            "A long paragraph keeps its place while the reader changes the view. ".repeat(12);
        for (name, source) in [
            (
                "chapter.txt",
                (0..30)
                    .map(|_| prose.clone())
                    .collect::<Vec<_>>()
                    .join("\n\n"),
            ),
            (
                "chapter.md",
                format!(
                    "# Chapter\n\n{}",
                    (0..30)
                        .map(|_| prose.clone())
                        .collect::<Vec<_>>()
                        .join("\n\n")
                ),
            ),
            (
                "chapter.html",
                format!(
                    "<article>{}</article>",
                    format!("<p>{prose}</p>").repeat(30)
                ),
            ),
        ] {
            let mut context = Context::default();
            let mut view = BookView::new();
            view.open_bytes(&mut context, name, source.as_bytes(), Memory::default())
                .expect("document");
            for _ in 0..3 {
                assert!(view.reader_mut().unwrap().forward());
            }
            let memory = view.memory().unwrap().clone();
            assert!(memory.at > 0, "fixture must leave the beginning");
            let portrait = context.metrics();
            let landscape = portrait.oriented(kobo_ui::Orientation::Landscape);
            assert!(view.reflow(&landscape));
            assert_eq!(view.memory(), Some(&memory));
            assert!(view
                .reader()
                .unwrap()
                .page()
                .iter()
                .any(|piece| piece.block == memory.at));
            assert!(view.reflow(&portrait));
            assert_eq!(view.memory(), Some(&memory));
            assert!(view
                .reader()
                .unwrap()
                .page()
                .iter()
                .any(|piece| piece.block == memory.at));
        }
    }

    #[test]
    fn a_picture_the_page_never_asked_for_is_refused() {
        let mut context = Context::default();
        let mut view = BookView::new();
        view.open(
            &mut context,
            kobo_doc::html::parse("<p>A paper with no figures.</p>"),
            Memory::default(),
        );
        assert!(!view.provide_picture("x1.png", plate_bytes()));
        assert!(!view.settle_pictures(&mut context));
    }

    /// Moby-Dick's Etymology page glosses "whale" in a dozen languages, and
    /// the first of them is Hebrew.
    fn etymology() -> Document {
        Document {
            title: Some("Moby-Dick".into()),
            blocks: vec![
                Block::Heading {
                    level: 1,
                    text: "ETYMOLOGY.".into(),
                },
                Block::Paragraph("\u{5d7}\u{5d5}, Hebrew.".into()),
                Block::Paragraph("WHALE, English.".into()),
            ],
            contents: vec![
                kobo_doc::Contents {
                    title: "ETYMOLOGY.".into(),
                    block: 0,
                    depth: 0,
                },
                kobo_doc::Contents {
                    title: "\u{5d7}\u{5d5}".into(),
                    block: 1,
                    depth: 1,
                },
            ],
            ..Document::default()
        }
    }

    /// A letter no installed face carries does not close the book.
    ///
    /// No face on the reader has a Hebrew letter, and turning to Moby-Dick's
    /// Etymology page stopped the application: the check that keeps an
    /// application's own labels drawable was applied to the author's words
    /// as well. The page, the contents that name it and the notes that quote
    /// it are all shown, with the letter as a box.
    #[test]
    fn a_letter_no_installed_face_carries_does_not_close_the_book() {
        let _ = kobo_text::install(kobo_sdk::DisplayMetrics::default());
        for face in [kobo_ui::Face::Text, kobo_ui::Face::Reading] {
            assert!(
                kobo_ui::undrawable_in("\u{5d7}", face).is_some(),
                "the {face:?} face can draw Hebrew now, so this no longer tests anything"
            );
        }
        let mut context = Context::default();
        let mut view = BookView::new();
        view.open(&mut context, etymology(), Memory::default());
        context.set_screen(view.screen("Moby-Dick").expect("a book"));

        let mark = format!("{}1", kobo_read::action::MARK);
        for name in [
            kobo_read::action::CONTENTS,
            kobo_read::action::MARKING,
            &mark,
            kobo_read::action::HIGHLIGHTS,
        ] {
            assert!(
                view.act(&mut context, kobo_sdk::action_id(name)).is_some(),
                "{name} was not answered"
            );
            let screen = view.screen("Moby-Dick").expect("a book");
            if name == kobo_read::action::CONTENTS {
                assert!(
                    format!("{screen:?}").contains('\u{25a1}'),
                    "the contents do not show the Hebrew entry as a box"
                );
            }
            context.set_screen(screen);
        }
    }

    #[cfg(feature = "raster")]
    #[test]
    fn later_equations_and_unknown_commands_are_measured() {
        use std::fmt::Write;
        let mut html = String::new();
        for index in 0..520 {
            write!(
                html,
                r#"<p><math alttext="{index}"><mn>{index}</mn></math></p>"#
            )
            .unwrap();
        }
        html.push_str(r#"<math display="block" alttext="\newOperator{x}"><mfrac><mi>x</mi><mn>2</mn></mfrac></math>"#);
        let mut ctx = Context::default();
        let mut view = BookView::new();
        assert!(view.open_html(
            &mut ctx,
            &html,
            "https://arxiv.org/html/example",
            Memory::default()
        ));
        assert!(!view.formulae_as_text());
        let _ = ctx.take_commands();
        drain(&mut view);
        assert!(view
            .reader()
            .unwrap()
            .picture_named("formula:520")
            .is_some());
        assert!(!view.formulae_as_text());
    }

    #[test]
    fn a_figure_inside_an_svg_frame_keeps_each_panel_and_skips_missing_urls() {
        let html = r#"<svg><foreignObject><img src="left.png"></foreignObject><foreignObject><img src="right.png"></foreignObject></svg>
            <img class="ltx_missing_image" src=""><figcaption>Figure 3</figcaption>"#;
        let doc = kobo_doc::html::parse(html);
        assert_eq!(super::pictures_in(&doc), ["left.png", "right.png"]);
        assert!(doc
            .blocks
            .iter()
            .any(|b| b.text().is_some_and(|t| t.contains("unavailable"))));
        assert!(doc.blocks.iter().any(|b| b.text() == Some("Figure 3")));
    }

    /// The runtime an application's pictures are handed to, as far as a
    /// picture's lifetime goes: the same bounded cache the reader keeps, with
    /// the same rule for what falls out of it, and nothing said to the
    /// application when something does.
    fn hand_over(runtime: &mut kobo_ui::PictureCache, commands: Vec<Command>) {
        for command in commands {
            match command {
                Command::PutPicture {
                    handle,
                    width,
                    height,
                    format,
                    pixels,
                } => {
                    let _ = runtime.put_report_with(handle, width, height, format, pixels);
                }
                Command::DropPicture(handle) => runtime.remove(handle),
                _ => {}
            }
        }
    }

    /// Carries the pipeline to a standstill against `runtime`, with a fresh
    /// context per pass for the reason [`drain`] gives, and answers how many
    /// pictures the view gave back on the way.
    fn settle_against(view: &mut BookView, runtime: &mut kobo_ui::PictureCache) -> usize {
        let mut passes = 0;
        let mut given_back = 0;
        while let Some(task) = view.plating {
            let mut context = Context::default();
            let _ = view.woke(&mut context, task, &TaskOutcome::Completed(Vec::new()));
            let commands = context.take_commands();
            given_back += dropped(&commands).len();
            hand_over(runtime, commands);
            passes += 1;
            assert!(passes < 10_000, "the pipeline never came to rest");
        }
        given_back
    }

    /// An article the way a newspaper's long read arrives: a photograph every
    /// few paragraphs, two dozen of them, each the width of the panel.
    fn photographed(photographs: usize) -> Document {
        let photograph = kobo_image::encode_png_grey(1072, 714, &vec![128; 1072 * 714])
            .expect("a png of a photograph");
        let mut blocks = prose(2);
        let mut images = BTreeMap::new();
        for index in 1..=photographs {
            let name = format!("images/{index}.jpg");
            blocks.push(Block::Picture {
                name: name.clone(),
                alt: "A photograph".to_owned(),
                illustration: true,
            });
            blocks.extend(prose(3));
            images.insert(name, photograph.clone());
        }
        Document {
            blocks,
            images,
            ..Document::default()
        }
    }

    /// The pictures on the page being read, and whether the runtime still
    /// holds each one, drawing them as the panel would.
    fn on_the_page(view: &BookView, runtime: &kobo_ui::PictureCache) -> Vec<(String, bool)> {
        use kobo_ui::Pictures;
        let reader = view.reader().expect("a book");
        reader
            .pictures_on_page()
            .into_iter()
            .map(|name| {
                let handle = reader
                    .picture_named(name)
                    .expect("the picture was reserved")
                    .handle;
                (name.to_owned(), runtime.get(handle).is_some())
            })
            .collect()
    }

    /// An article of two dozen photographs draws the ones on the page being
    /// read, forwards and back.
    ///
    /// The runtime holds eight megabytes of one application's pictures and
    /// lets the least recently drawn fall out without saying so. A long read
    /// clipped from a newspaper carried twenty-four photographs, which fitted
    /// to the plate's box come to fourteen megabytes of greys. Every one was
    /// decoded once, in the order the text named them, and its source thrown
    /// away; the later ones pushed the earlier ones out, nothing ever sent
    /// them again, and the article showed a white frame over every caption on
    /// the Clara BW for as long as anybody cared to turn its pages.
    #[test]
    fn an_article_of_two_dozen_photographs_draws_the_ones_on_the_page_being_read() {
        let mut runtime = kobo_ui::PictureCache::default();
        let mut context = Context::default();
        let mut view = BookView::new();
        view.open(&mut context, photographed(24), Memory::default());
        hand_over(&mut runtime, context.take_commands());
        settle_against(&mut view, &mut runtime);

        let mut seen = 0;
        let turn = |view: &mut BookView, runtime: &mut kobo_ui::PictureCache, name: &str| {
            let mut context = Context::default();
            assert!(
                view.act(&mut context, kobo_sdk::action_id(name)).is_some(),
                "{name} was not answered"
            );
            hand_over(runtime, context.take_commands());
            settle_against(view, runtime);
        };
        loop {
            let page = view.reader().expect("a book").page_number();
            for (name, held) in on_the_page(&view, &runtime) {
                seen += 1;
                assert!(held, "{name} on page {page} was left white");
            }
            if !view.reader().expect("a book").can_go_forward() {
                break;
            }
            turn(&mut view, &mut runtime, kobo_read::action::FORWARD);
        }
        assert_eq!(seen, 24, "not every photograph was on a page");
        while view.reader().expect("a book").page_number() > 1 {
            turn(&mut view, &mut runtime, kobo_read::action::BACK);
            let page = view.reader().expect("a book").page_number();
            for (name, held) in on_the_page(&view, &runtime) {
                assert!(held, "{name} on page {page} was left white on the way back");
            }
        }
    }

    /// And it holds no more of the runtime than its share while it does.
    ///
    /// Sending every photograph and letting the runtime sort it out is what
    /// lost them, and holding all of them on the application's side instead
    /// would be fourteen megabytes on a reader with half a gigabyte and no
    /// swap. The pictures far from the page are given back, by name, before
    /// the runtime ever has to choose one, and the ones on the next page are
    /// already there when the reader turns to it.
    #[test]
    fn an_article_of_photographs_holds_no_more_of_the_runtime_than_its_share() {
        let mut runtime = kobo_ui::PictureCache::default();
        let mut context = Context::default();
        let mut view = BookView::new();
        view.open(&mut context, photographed(24), Memory::default());
        hand_over(&mut runtime, context.take_commands());
        settle_against(&mut view, &mut runtime);
        assert!(
            runtime.len() < 24,
            "every photograph was decoded at once rather than the ones near the page"
        );

        let mut given_back = 0;
        while view.reader().expect("a book").can_go_forward() {
            assert!(
                runtime.bytes_held() <= super::PLATE_SHARE,
                "page {} left the runtime holding {} bytes of photographs",
                view.reader().expect("a book").page_number(),
                runtime.bytes_held()
            );
            let mut context = Context::default();
            view.act(
                &mut context,
                kobo_sdk::action_id(kobo_read::action::FORWARD),
            );
            let commands = context.take_commands();
            given_back += dropped(&commands).len();
            hand_over(&mut runtime, commands);
            // Drawn before the pipeline carries on, which is when the reader
            // looks: whatever is on the page has to be there already, or be
            // the one decode the turn itself started.
            let waiting = on_the_page(&view, &runtime)
                .into_iter()
                .filter(|(_, held)| !held)
                .count();
            assert!(
                waiting <= 1,
                "page {} turned to {waiting} photographs nobody had decoded",
                view.reader().expect("a book").page_number()
            );
            given_back += settle_against(&mut view, &mut runtime);
        }
        assert!(
            given_back > 0,
            "nothing was given back, so this article no longer tests the share"
        );
    }
}

#[cfg(test)]
mod plate_tests {
    use super::fit_grey_plate;
    use kobo_image::Picture;
    #[test]
    fn downsample_preserves_uniform_ink_and_averages_edges() {
        let flat = Picture::from_grey(13, 7, vec![97; 91]).unwrap();
        let page = fit_grey_plate(flat, 7, 4).unwrap();
        assert!(page.grey().iter().all(|&x| x == 97));
        let edge = Picture::from_grey(2, 2, vec![0, 0, 255, 255]).unwrap();
        assert_eq!(fit_grey_plate(edge, 1, 1).unwrap().grey(), &[128]);
    }
}
