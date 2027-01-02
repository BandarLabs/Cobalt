//! The bundled library: documents already on this device.
//!
//! Books is an included application. It lists files on the card (`/mnt/onboard`,
//! `/mnt/sd`, the books Cobalt applications keep) and titles from the stock
//! Kobo library. EPUB, Markdown, HTML and plain text open in the shared reader,
//! at the page and text size they were closed at. PDFs open one page at a time.
//! Kobo Store books stay on the Kobo reader shelf. A Kobo
//! Store title that has not been downloaded is listed and says so when opened.
//!
//! ## Why it opens on the book being read
//!
//! The stock reader's home is the book you are in the middle of, large, with
//! the way back into it one tap away, and the rest of the library as piles of
//! covers under it. Books used to open on a grid of every file in title order,
//! so the book somebody was halfway through was wherever its name sorted.
//! Now the last book opened is at the top with Continue reading, and the
//! library is three shelves under it: what opens here, what was opened
//! lately, and what opens in the Kobo reader.
//!
//! Web articles sent from the owner's computer have a shelf of their own,
//! Articles, kept apart from the books because they are read once and
//! thrown away. See [`articles`].
//!
//! ## Why it reads the books
//!
//! The runtime lists files; it does not open them. The covers, the real
//! titles of books kept under a blob's name, and the authors are inside the
//! books, so Books reads each one once, a few at a time while the shelf is on
//! the panel, and keeps what it learned. See [`covers`].

mod arrivals;
mod articles;
mod covers;
mod days;
mod held;
mod magazine;
mod pages;
mod printed;
mod ranges;
mod spread;
mod stats;

use articles::{Kept, Said};
use covers::{Cover, Described, Recent, Thumb, DESCRIBED};
use kobo_bookview::positions::{Progress, KEY as READING};
use kobo_bookview::{BookView, Step};
use kobo_read::Outcome;
use kobo_reading_stats::grouped;
use kobo_sdk::clock::Clock as _;
use kobo_sdk::keyboard::{TextEntry, Typing};
use kobo_sdk::places::{LibraryTabs, ALL_BOOKS, AUDIOBOOKS, LIBRARY};
use kobo_sdk::{
    action_id, document_preview, ActionId, BandAlign, BannerLevel, Context, DeviceRequest,
    DeviceResult, Glyph, KoboApp, LibraryEntry, PictureHandle, Position, Screen, ScreenBuilder,
    SlotWidth, Space, StoreResult, Task, TaskId, TaskOutcome, Tile, TilePicture, TileShape,
    MAX_STORE_VALUE,
};
use ranges::{Arrival, Assembly, Fault};
use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::process::ExitCode;

/// How many books one shelf page holds.
///
/// Three columns of portrait tiles, two rows deep, matching gutenbird: that
/// is what fits whole between the bars on this panel.
#[cfg(test)]
const SHELF_PAGE: usize = 6;

const PREVIOUS: &str = "previous";
const NEXT: &str = "next";
const BACK: &str = "back";
const RELIST: &str = "relist";
/// Leads somebody with no books to an app that has some.
const CLASSICS: &str = "free-classics";
/// Leads somebody with no articles to where they can save one.
const BROWSE: &str = "browse-for-articles";
/// How Home names what Books left there, before its number.
const LEFT_AT_HOME: &str = "home-";
const RETRY_SAVE: &str = "retry-save";
const CONTINUE: &str = "continue";
const SYNC: &str = "sync";
const ARCHIVED: &str = "archived";
const CANCEL_OPEN: &str = "cancel-open";
const OPEN_AGAIN: &str = "open-again";
const SEARCH: &str = "search";
const CLEAR_SEARCH: &str = "clear-search";

/// How long after one check Books leaves the computer alone when it comes
/// back to the panel. Opening Books asks; flicking in and out of it should
/// not ask every time.
const QUIET_CHECK_EVERY_MS: u64 = 5 * 60 * 1000;

/// Where to send an owner for anything Books cannot open itself.
const IN_KOBO_READER: &str =
    "To get there, tap Settings at the foot of the screen, then Return to the Kobo reader.";

/// Store key for the books opened or arrived most recently, newest first.
const RECENT: &str = "recent-v1";
/// Store key for the order the owner keeps the Library shelf in.
const ORDER: &str = "library-order-v1";
const KOBO_ORDER: &str = "kobo-order-v1";
const FILTER: &str = "shelf-filter";
const SORT: &str = "shelf-sort";
/// How many recently opened books are remembered.
const RECENT_LIMIT: usize = 24;
/// How many decoded covers are held in memory at once.
const HELD_COVERS: usize = 48;

/// The largest book the runtime hands over in one answer: the wire's own
/// limit on a whole library document.
///
/// A book up to this size is asked for whole, in one round trip, as it always
/// was. It is also every book Books can open under a runtime that does not
/// answer ranges; see [`Ranges`].
const LARGEST_WHOLE: u32 = 4 * 1024 * 1024;

/// From this size, a book asked for whole says it is opening.
///
/// The wait for a book is not its arrival, which is one round trip for any
/// book up to [`LARGEST_WHOLE`]. It is setting every page of it before the
/// first can be shown, on a reader with one slow core: a book of under a
/// megabyte that ran to 1,872 pages kept the shelf on the panel, unchanged,
/// long enough for its owner to tap it three times and conclude the tap had
/// been lost. Below this size the first page is up about as soon as a screen
/// saying so would be, and that screen would only be a flash before it.
const OPENING_SHOWN_FROM: u32 = 256 * 1024;

/// The largest book Books opens, read from the runtime a range at a time.
///
/// What this bounds is memory at the one moment a book costs the most. A
/// zip's directory is at its end, so the parser needs the whole file in hand
/// while it builds the document beside it. Out of any book, however large,
/// the parser keeps at most sixteen megabytes of text, eight of pictures and
/// four of publisher faces (the bounds in `kobo_doc`), so past a few
/// megabytes the only thing that still grows with the file is the file. At
/// this limit that moment is about sixty megabytes, and the file is let go
/// as soon as the first page is set. A larger book is listed, and says why it
/// does not open here rather than failing as if it were damaged.
///
/// Thirty-two is the most any application already holds as one file on this
/// hardware: the comic reader keeps an archive that size for a whole sitting,
/// where Books holds one for the moment it takes to open. The readers that
/// download their books stop at twelve and sixteen, and the runtime will not
/// list a document past sixty-four. The reader has under five hundred
/// megabytes for the runtime and every application it keeps alive, and the
/// cost of asking for more than is free is not a slow open: the kernel stops
/// the application that asked, and the owner is back at the launcher with
/// the book they were trying to read still closed.
///
/// It is also a wait. A megabyte is four round trips to the runtime, so a
/// book at the limit is a hundred and twenty-eight of them before its first
/// page, with the count on the panel. A book past it is nearly always
/// scanned pages, which the Kobo reader shows better than a reflowing one.
const LARGEST_OPENABLE: u32 = 32 * 1024 * 1024;

// The computer tells an owner whether a book will open before sending it,
// from the copy of this number the protocol carries.
const _: () = assert!(LARGEST_OPENABLE as usize == kobo_sdk::MAX_LIBRARY_OPENABLE_BYTES);

/// Whether the runtime under Books hands a book over a range at a time.
///
/// Books ships with the runtime, so the two are the same release except
/// between an update applied mid-session, which replaces Books on the card
/// while the old runtime is still running, and the next start. A runtime
/// from before ranges cannot read the request and ends the session of an
/// application that sends one, so Books never finds out by trying. It asks
/// the runtime which release it is, and uses ranges only under its own.
///
/// It asks the first time a listing holds a book too large to arrive whole,
/// because until then the answer changes nothing, and most libraries never
/// hold one.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Ranges {
    /// No listing has held a book that needs them.
    Unasked,
    /// Asked, and the answer is on its way. A large book is shown as one
    /// that opens, since under the release Books shipped with it does, and a
    /// tap on one waits for the answer.
    Asked,
    /// The runtime is the release Books shipped with.
    Answered,
    /// Another release, or one that would not say. Books reads a book whole
    /// or not at all, as it did before ranges.
    Refused,
}

/// How wide the open book's cover is drawn at the top of Books.
const HERO_MM: u16 = 28;
/// Picture handles: the open book, the three shelf piles, then the tiles.
const HERO_HANDLE: u32 = 1;
const PILE_HANDLE: u32 = 2;
const TILE_HANDLE: u32 = 16;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Kind {
    Epub,
    Markdown,
    Html,
    Text,
    Pdf,
    /// A Kobo Store book: listed with its real title, refused on a tap.
    Kepub,
}

impl Kind {
    const fn badge(self) -> &'static str {
        match self {
            Self::Epub => "epub",
            Self::Markdown => "md",
            Self::Html => "html",
            Self::Text => "txt",
            Self::Pdf => "pdf",
            Self::Kepub => "kepub",
        }
    }

    /// What the format is called in a book's details.
    const fn name(self) -> &'static str {
        match self {
            Self::Epub => "EPUB",
            Self::Markdown => "Markdown",
            Self::Html => "Web page",
            Self::Text => "Text",
            Self::Pdf => "PDF",
            Self::Kepub => "Kobo Store book",
        }
    }

    const fn is_readable(self) -> bool {
        !matches!(self, Self::Kepub)
    }

    /// Whether the book is a package with a cover and a title page to read.
    const fn is_packaged(self) -> bool {
        matches!(self, Self::Epub | Self::Kepub)
    }

    const fn filename(self) -> &'static str {
        match self {
            Self::Epub => "open-sea.epub",
            Self::Markdown => "notes.md",
            Self::Html => "streets.html",
            Self::Text => "letter.txt",
            Self::Pdf => "timetable.pdf",
            Self::Kepub => "purchase.kepub.epub",
        }
    }
}

#[derive(Clone, Debug)]
struct Document {
    id: String,
    title: String,
    /// What the runtime listed it as, before its own name replaced that.
    ///
    /// With its size, the only sign the file is still the one that was read:
    /// the listing says nothing else about it. A stock-database title or a
    /// package title changes with the book, so a file replaced by another of
    /// exactly the same size is still noticed.
    listed: String,
    /// From the book's own package, once it has been read.
    author: Option<String>,
    kind: Kind,
    /// Opening words, used as the tile for a document that is not a package.
    preview: String,
    on_card: bool,
    bytes: u32,
    /// Present only for in-process tests that never talk to the runtime.
    body: Option<String>,
}

impl Document {
    /// Whether it belongs on the shelf of things that open here, rather than
    /// the one of things that open in the Kobo reader.
    const fn belongs_here(&self) -> bool {
        self.on_card && self.kind.is_readable()
    }

    /// Whether tapping it opens it here rather than explaining why not,
    /// where `largest` is the most Books can open under this runtime.
    const fn opens_here(&self, largest: u32) -> bool {
        self.belongs_here() && (matches!(self.kind, Kind::Pdf) || self.bytes <= largest)
    }

    /// Whether it has to be asked for a range at a time.
    const fn in_ranges(&self) -> bool {
        self.bytes > LARGEST_WHOLE
    }

    /// Whether Books can read it for a cover and a title.
    const fn describable(&self, largest: u32) -> bool {
        self.on_card && self.kind.is_packaged() && self.bytes <= largest && self.body.is_none()
    }
}

#[cfg(test)]
fn fixtures() -> Vec<Document> {
    let document = |id: &str, title: &str, kind, preview: &str, body: &str| Document {
        id: id.to_owned(),
        title: title.to_owned(),
        listed: title.to_owned(),
        author: None,
        kind,
        preview: preview.to_owned(),
        on_card: true,
        bytes: 0,
        body: Some(body.to_owned()),
    };
    vec![
        document(
            "test/open-sea.epub",
            "The Open Sea",
            Kind::Epub,
            "The tide was already turning when the boat left the harbour.",
            "The tide was already turning when the boat left the harbour.",
        ),
        document(
            "test/notes.md",
            "Notes on a Rainy Afternoon",
            Kind::Markdown,
            "The rain started before the kettle boiled.",
            "# Notes on a Rainy Afternoon\n\nThe rain started before the kettle boiled.",
        ),
        document(
            "test/timetable.pdf",
            "Timetable",
            Kind::Pdf,
            "Northbound 06:12",
            "",
        ),
        document(
            "test/letter.txt",
            "A Letter Home",
            Kind::Text,
            "Dear M,",
            "Dear M,\n\nThe hill behind the house is still green in September.",
        ),
        document(
            "test/streets.html",
            "Index of Streets",
            Kind::Html,
            "Market Street runs east from the harbour.",
            "<h1>Index of Streets</h1>\n<p>Market Street runs east from the harbour.</p>",
        ),
    ]
}

/// Where the record of described books stands against the store.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Record {
    /// Not read back yet, so nothing is described: a book read now might
    /// already be in the record and would be read twice.
    Unread,
    /// The same as the store holds.
    Kept,
    /// Holds something the store does not have yet.
    Changed,
}

/// One of the piles under the book being read.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Shelf {
    /// Everything that opens here, recently opened first, but articles.
    Library,
    /// Web articles sent from the owner's computer, unread first.
    Articles,
    /// What was opened or arrived lately, newest first.
    Recent,
    /// Kobo Store books and titles not yet downloaded.
    KoboReader,
    /// Articles put away, reached from the Articles shelf rather than home.
    Archive,
}

impl Shelf {
    /// The piles on the home screen, in the order they stand.
    const ALL: [Self; 4] = [
        Self::Library,
        Self::Articles,
        Self::Recent,
        Self::KoboReader,
    ];

    const fn name(self) -> &'static str {
        match self {
            Self::Library => ALL_BOOKS,
            Self::Articles => "shelf-articles",
            Self::Recent => "shelf-recent",
            Self::KoboReader => "shelf-kobo-reader",
            Self::Archive => ARCHIVED,
        }
    }

    const fn title(self) -> &'static str {
        match self {
            Self::Library => "Library",
            Self::Articles => "Articles",
            Self::Recent => "Recent",
            Self::KoboReader => "Kobo reader",
            Self::Archive => "Archived articles",
        }
    }

    /// Whether the shelf is a list of articles rather than a grid of covers.
    const fn lists_articles(self) -> bool {
        matches!(self, Self::Articles | Self::Archive)
    }
}

/// The order the Library shelf stands in.
///
/// Recently opened first was the only one, and it is right for the handful
/// of books somebody is in the middle of. It is no way to find one book
/// among several hundred never opened, which stood in whatever order their
/// file names sorted. The choice is kept, because a shelf that forgets how
/// its owner arranged it is rearranged every morning.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
enum Order {
    #[default]
    Recent,
    Title,
    Author,
    Size,
}

impl Order {
    fn for_shelf(pile: Shelf) -> &'static [Self] {
        // The stock database listing does not supply a last-opened time.
        if pile == Shelf::KoboReader {
            &[Self::Title, Self::Author, Self::Size]
        } else {
            &[Self::Recent, Self::Title, Self::Author, Self::Size]
        }
    }

    /// The action that chooses it, which is also what is kept in the store.
    const fn name(self) -> &'static str {
        match self {
            Self::Recent => "order-recent",
            Self::Title => "order-title",
            Self::Author => "order-author",
            Self::Size => "order-size",
        }
    }

    const fn label(self) -> &'static str {
        match self {
            Self::Recent => "Recent",
            Self::Title => "Title",
            Self::Author => "Author",
            Self::Size => "Largest",
        }
    }

    /// The control on the shelf, which says what the shelf is doing without
    /// a word such as "Sort" in front of it.
    const fn chip(self) -> &'static str {
        match self {
            Self::Recent => "Recent first",
            Self::Title => "By title",
            Self::Author => "By author",
            Self::Size => "Largest first",
        }
    }
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
enum Filter {
    #[default]
    All,
    Reading,
    Epub,
    Documents,
    Downloaded,
    Cloud,
    Pdf,
}

impl Filter {
    fn for_shelf(pile: Shelf) -> &'static [Self] {
        if pile == Shelf::KoboReader {
            &[Self::All, Self::Downloaded, Self::Cloud]
        } else {
            &[
                Self::All,
                Self::Reading,
                Self::Epub,
                Self::Pdf,
                Self::Documents,
            ]
        }
    }

    const fn option(self) -> (&'static str, &'static str) {
        match self {
            Self::All => ("filter-all", "All"),
            Self::Reading => ("filter-reading", "Recent reads"),
            Self::Epub => ("filter-epub", "EPUB"),
            Self::Documents => ("filter-documents", "Documents"),
            Self::Downloaded => ("filter-downloaded", "Downloaded"),
            Self::Cloud => ("filter-cloud", "In cloud"),
            Self::Pdf => ("filter-pdf", "PDF"),
        }
    }

    /// The control on the shelf. "All" alone, on a control with nothing
    /// before it, does not say all of what.
    const fn chip(self) -> &'static str {
        match self {
            Self::All => "All books",
            _ => self.option().1,
        }
    }
}

/// What goes in one column of a band.
type Slot = Box<dyn FnOnce(ScreenBuilder) -> ScreenBuilder>;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum View {
    Home,
    Stats,
    Share,
    Shelf(Shelf),
    Opening(usize),
    Reading,
    Unreadable(usize),
    /// The documents printed to this reader. See [`printed`].
    Printed,
    /// One of them, open.
    PrintedPage,
}

#[allow(
    clippy::struct_excessive_bools,
    reason = "separate facts about the shelf, not states of one thing"
)]
struct Books {
    browse_prompt: kobo_sdk::places::BrowsePrompt,
    view: View,
    stats_export: Option<kobo_sdk::exports::Export>,
    /// Where Back from a book, or from a note about one, returns to.
    came_from: View,
    /// Whether what is open was opened from somewhere else, from Home or a
    /// notice, and Back leads out of Books to there.
    sent: bool,
    /// Whether the owner has touched nothing here since Books came forward.
    just_arrived: bool,
    /// Only a return from the background needs another scan of the card.
    was_away: bool,
    page: usize,
    documents: Vec<Document>,
    book: BookView,
    pdf: Option<kobo_bookview::pdf::Pdf>,
    open_title: Option<String>,
    // Reuse the exact title and picture handle already on the panel.
    opening_header: Option<ScreenBuilder>,
    opening_preview: Option<Screen>,
    /// Where every book was left, and at what size.
    ///
    /// Every open used to start from a blank record and nothing was ever
    /// written back, so closing a book lost the page, the text size, the
    /// bookmarks and the highlights. The shared record is the one Feeds and
    /// the other readers keep, which also gives a book opened for the first
    /// time the text size last chosen here.
    progress: Progress,
    /// The record the open book is kept under.
    reading_id: Option<String>,
    /// The library identifier of the open book.
    opened: Option<String>,
    /// Whether the last attempt to list the library failed, which is not the
    /// same thing as a library with nothing in it.
    library_failed: bool,
    /// Whether the runtime stopped listing before it ran out of books.
    truncated: bool,
    /// What reading each book once told the shelf, by library identifier.
    described: BTreeMap<String, Described>,
    record: Record,
    /// How many store values that record was last read from or kept in, so
    /// a shorter record empties the ones it no longer needs.
    described_parts: usize,
    /// The books opened or arrived most recently, newest first, with how far
    /// into each. One that has only arrived has no page; see
    /// [`Recent::arrived`].
    recent: Vec<Recent>,
    streak: Option<(i64, u32)>,
    /// What it takes to tell which books are new to the card; see
    /// [`arrivals`].
    arrivals: arrivals::Watch,
    /// Real covers in memory, by library identifier.
    covers: BTreeMap<String, Thumb>,
    /// Lettered covers for books with none, so they are drawn once, with the
    /// name they were lettered with.
    lettered: BTreeMap<String, (String, Thumb)>,
    /// Books on the panel whose covers have not been read yet.
    wanted: VecDeque<String>,
    /// The book being read for its cover, if one is.
    describing: Option<String>,
    /// The reader is getting ready to sleep, so no further book is asked for.
    going_to_sleep: bool,
    /// Books has just been opened and has not drawn a shelf yet; see
    /// [`Books::still_starting`].
    starting: bool,
    /// The store has answered the last thing Books asks it on starting. It
    /// answers in order, so everything asked before that is in hand too.
    store_answered: bool,
    /// Kept covers asked of the store, by store key, with their books.
    loading: BTreeMap<String, String>,
    /// The books whose covers the panel showed last, so memory keeps those.
    on_panel: BTreeSet<String>,
    /// What each picture handle holds now, so an unchanged picture is not
    /// sent to the runtime again on every repaint.
    placed: BTreeMap<u32, (String, TilePicture)>,
    /// What of the drawn Stats page turns on a dark screen.
    stats_turning: Vec<kobo_sdk::PictureLink>,
    /// A document the runtime asked to have opened, by its library id, held
    /// until a listing that names it arrives. An article announced a moment
    /// ago is newer than any listing already held.
    asked_to_open: Option<String>,
    /// The Printed pile: what was sent to the reader with Print.
    printed: printed::State,
    /// The Articles shelf: what is known about each article, and Sync.
    articles: articles::State,
    browser_help: bool,
    /// The book or article held down, its details and its delete. See
    /// [`held`].
    held: held::State,
    /// The Articles shelf as pages. See [`magazine`].
    magazine: magazine::State,
    /// The pages Books opens on. See [`pages`].
    pages: pages::State,
    /// How much was read on each day. See [`days`].
    days: days::Log,
    removed_read: bool,
    /// What a computer can fetch of the Reading stats. See [`stats`].
    card: stats::Card,
    /// The article being read for how many words are in it.
    counting: Option<String>,
    /// Independent saved orders and the current shelf’s search and filter.
    library: Arranged,
    /// Whether this runtime hands a large book over in ranges.
    ranges: Ranges,
    /// The large book on its way in, if one is. One at a time, because each
    /// is tens of megabytes held until it is whole, and a book being opened
    /// takes the place of one being read for its cover.
    fetching: Option<Fetch>,
    /// Whether the book last tried was replaced on the card while it was
    /// arriving, so the note about it says that rather than calling it
    /// damaged.
    replaced: bool,
}

/// Each book shelf remembers its order. Filters and search last for one visit.
#[derive(Debug, Default)]
struct Arranged {
    order: Order,
    kobo_order: Option<Order>,
    filter: Filter,
    menu: Option<&'static str>,
    /// The field a search is typed into.
    search: TextEntry,
    /// What the shelf is narrowed to, or empty for all of it.
    query: String,
}

/// A large book being put together, and what for.
#[derive(Debug)]
struct Fetch {
    assembly: Assembly,
    /// To be opened, rather than read for its cover and name.
    opening: bool,
    /// The tenth of the book the panel last showed as arrived. The panel is
    /// redrawn when this moves and not for every piece: a piece lands in a
    /// few milliseconds and E Ink takes a few hundred to say so.
    shown: u32,
}

impl Default for Books {
    fn default() -> Self {
        Self::empty()
    }
}

impl Books {
    #[cfg(test)]
    fn seeded() -> Self {
        let mut books = Self::empty();
        books.take_documents(fixtures());
        books
    }

    fn empty() -> Self {
        Self {
            browse_prompt: kobo_sdk::places::BrowsePrompt::default(),
            asked_to_open: None,
            printed: printed::State::default(),
            view: View::Home,
            stats_export: None,
            came_from: View::Home,
            sent: false,
            just_arrived: true,
            was_away: false,
            page: 0,
            documents: Vec::new(),
            // Books passes on the answers a copy of the reader's notes waits
            // for, in `on_save` and `on_shelf`, so the notes may offer one.
            pdf: None,
            book: BookView::new().keeping_copies().sweeping(),
            open_title: None,
            opening_header: None,
            opening_preview: None,
            progress: Progress::default(),
            reading_id: None,
            opened: None,
            library_failed: false,
            truncated: false,
            described: BTreeMap::new(),
            record: Record::Unread,
            described_parts: 0,
            recent: Vec::new(),
            streak: None,
            arrivals: arrivals::Watch::default(),
            covers: BTreeMap::new(),
            lettered: BTreeMap::new(),
            wanted: VecDeque::new(),
            describing: None,
            going_to_sleep: false,
            starting: false,
            store_answered: false,
            loading: BTreeMap::new(),
            on_panel: BTreeSet::new(),
            placed: BTreeMap::new(),
            stats_turning: Vec::new(),
            articles: articles::State::default(),
            browser_help: false,
            held: held::State::default(),
            magazine: magazine::State::default(),
            pages: pages::State::default(),
            days: days::Log::default(),
            removed_read: false,
            card: stats::Card::default(),
            counting: None,
            library: Arranged::default(),
            ranges: Ranges::Unasked,
            fetching: None,
            replaced: false,
        }
    }

    /// The largest book that opens here under the runtime Books is on.
    const fn largest(&self) -> u32 {
        match self.ranges {
            Ranges::Refused => LARGEST_WHOLE,
            Ranges::Unasked | Ranges::Asked | Ranges::Answered => LARGEST_OPENABLE,
        }
    }

    /// Puts what can be read here first, and gives each book the name and
    /// author its own package gave it, where it has been read.
    fn take_documents(&mut self, mut documents: Vec<Document>) {
        documents.sort_by_key(|document| !document.belongs_here());
        for document in &mut documents {
            self.name(document);
        }
        // A replacement can have the same library ID. Drop both old pixels
        // and any pending store replies before showing the new edition.
        let valid = |id: &str| {
            self.described.get(id).is_some_and(|known| {
                documents
                    .iter()
                    .any(|doc| doc.id == id && known.is_of(doc.bytes, &doc.listed))
            })
        };
        let before = self.covers.len();
        self.covers.retain(|id, _| valid(id));
        self.loading.retain(|_, id| valid(id));
        if self.covers.len() != before {
            self.placed.clear();
        }
        self.documents = documents;
    }

    /// The name and author a book's package gave it, when Books has read this
    /// version of it.
    fn name(&self, document: &mut Document) {
        let Some(known) = self.described.get(&document.id) else {
            return;
        };
        if !known.is_of(document.bytes, &document.listed) {
            return;
        }
        if let Some(title) = &known.title {
            document.title = drawable(title);
        }
        document.author = known.author.as_deref().map(drawable);
    }

    /// Whether what the shelves are drawn from is still on its way.
    ///
    /// The store answers before the card has been listed, so a shelf drawn
    /// from the first answers is one with no books on it: "No books yet", or
    /// a lone Articles tile where a computer is paired. Both are wrong, and
    /// on E Ink both stay up long enough to be read. Until everything is in
    /// hand Books draws nothing, and the launcher's own screen naming Books
    /// stays on the panel.
    fn still_starting(&mut self) -> bool {
        self.starting = self.starting
            && !(self.store_answered
                && self.record != Record::Unread
                && self.articles.loaded
                && !self.printed.reading_list()
                && (self.arrivals.listed || self.library_failed));
        self.starting
    }

    /// Draws the first shelf if the answer that just landed was the last one
    /// it waited for. For answers that change nothing on a shelf already up,
    /// and so do not draw it again themselves.
    fn show_once_started(&mut self, context: &mut Context) {
        if self.starting && matches!(self.view, View::Home | View::Shelf(_)) {
            self.show(context);
        }
    }

    fn show(&mut self, context: &mut Context) {
        let shelves = match self.view {
            View::Home | View::Shelf(_) => true,
            View::Opening(index) => !self.opening_is_shown(index),
            _ => false,
        };
        let was_starting = self.starting;
        if shelves && self.still_starting() {
            return;
        }
        // On the first visit to Books, what Home shows
        // may be from before this version or before the last book was sent.
        if was_starting && !self.starting {
            self.leave_for_home(context);
        }
        // The first of Library's tabs is what Books opens on. Somebody who
        // needs the laid out screens gets the piles there instead.
        if self.view == View::Home
            && self.may_draw(context)
            && !self.members(self.first_shelf()).is_empty()
        {
            self.view = View::Shelf(self.first_shelf());
        }
        self.on_panel.clear();
        self.settle_magazine(context);
        let elsewhere = match self.view {
            View::Shelf(pile) => self.shows_magazine(pile),
            View::Home | View::Opening(_) | View::Stats | View::Share | View::Unreadable(_) => {
                false
            }
            View::Reading | View::Printed | View::PrintedPage => true,
        };
        if elsewhere {
            self.put_away_page(context);
        }
        let screen = match self.view {
            View::Home => self.home(context),
            View::Stats => self.stats_screen(context),
            View::Share => self.stats_export.as_ref().map_or_else(
                || {
                    ScreenBuilder::new("stats-error")
                        .top_bar("Reading stats")
                        .owns_back(true)
                        .text("The image could not be prepared.")
                        .build()
                },
                kobo_sdk::exports::Export::screen,
            ),
            View::Shelf(pile @ (Shelf::Library | Shelf::KoboReader | Shelf::Recent))
                if self.library.search.is_open() =>
            {
                ScreenBuilder::new("books-search")
                    .top_bar(pile.title())
                    .text_entry_with_hint(
                        &self.library.search,
                        "Search the library",
                        "Part of a title or an author's name",
                        "Search",
                    )
                    .build()
            }
            View::Shelf(pile) => self.shelf(context, pile),
            View::Opening(index) if self.opening_is_shown(index) => self.arriving(context, index),
            View::Opening(_) => match self.came_from {
                View::Shelf(pile) => self.shelf(context, pile),
                _ => self.home(context),
            },
            // The runtime keeps Back for itself on a screen that does not
            // claim it, and leaves the application. The page claimed it only
            // while a followed link had a way back, so Back from any other
            // page left Books with the book still open, and Books opened that
            // book again the next time it came forward: the shelves could not
            // be reached at all. Back from a page closes the book.
            View::Reading => {
                // An image-only first page would otherwise be a blank panel
                // between the end of pagination and the cover decode.
                if let Some(header) = self
                    .opening_header
                    .as_ref()
                    .filter(|_| self.book.preparing_cover())
                {
                    self.opening_preview.clone().unwrap_or_else(|| {
                        header.clone().activity("Loading cover", Some(100)).build()
                    })
                } else {
                    self.opening_header = None;
                    self.opening_preview = None;
                    let leaves = self.sent && self.pdf.is_none() && !self.book.keeps_back();
                    self.reading().with_own_back(!leaves)
                }
            }
            View::Unreadable(index) => self.unreadable(index),
            View::PrintedPage => match self.printed.reading_screen() {
                Some(page) => page,
                None => self.printed_or_home(context),
            },
            View::Printed => self.printed_or_home(context),
        };
        // Local cache reads arrive separately. Keep the previous page up
        // until every visible hit is resolved. Never wait on EPUB reads.
        if !matches!(self.view, View::Home | View::Shelf(_)) || !self.waiting_for_covers() {
            context.set_screen(self.browse_prompt.over(screen));
        }
        self.read_next(context);
    }

    /// The Printed pile, or home once the pile has nothing left in it: a
    /// pile emptied while it was open has no tile to come back to either.
    fn printed_or_home(&mut self, context: &mut Context) -> Screen {
        if self.printed.count() == 0 && !self.printed.arriving() {
            self.view = View::Home;
            return self.home(context);
        }
        self.view = View::Printed;
        self.printed.list(context, CANCEL_OPEN, PREVIOUS, NEXT)
    }

    /// Leaves whatever is open for the Printed pile, the way Back would
    /// have left it: a book keeps its place, and one arriving is let go.
    fn go_to_printed(&mut self, context: &mut Context) {
        match self.view {
            View::Reading => {
                self.came_from = View::Home;
                self.close_reader(context);
            }
            View::Opening(_) => self.stop_fetching(),
            // Another printed document gives its pictures back first.
            View::PrintedPage => self.printed.close(context),
            _ => {}
        }
        self.view = View::Printed;
    }

    /// What the pile heard decides what the panel shows next.
    fn after_printed(&mut self, context: &mut Context, heard: printed::Heard) {
        match heard {
            printed::Heard::Elsewhere | printed::Heard::Quiet => {}
            printed::Heard::Listed => {
                // A document a notice asked for is on its way in.
                if self.printed.arriving() {
                    self.go_to_printed(context);
                }
                if matches!(self.view, View::Home | View::Printed) {
                    self.show(context);
                }
            }
            printed::Heard::Moved => {
                if matches!(self.view, View::Printed | View::PrintedPage) {
                    self.show(context);
                }
            }
            printed::Heard::Opened => {
                if self.view == View::Printed {
                    self.view = View::PrintedPage;
                    self.show(context);
                } else {
                    // Tapped, and left before it arrived.
                    self.printed.close(context);
                }
            }
            printed::Heard::Closed => {
                self.view = View::Printed;
                self.back_to_sender(context);
            }
        }
    }

    /// Taps on the Printed pile and in a document open from it. Returns
    /// whether the action was one of theirs.
    fn printed_action(&mut self, context: &mut Context, action: ActionId) -> bool {
        match self.view {
            View::PrintedPage => {
                let heard = self.printed.act(context, action);
                self.after_printed(context, heard);
                true
            }
            View::Printed => {
                let back = action == action_id(BACK) || action == ActionId::BACK;
                if self.printed.arriving() && (back || action == action_id(CANCEL_OPEN)) {
                    self.printed.give_up();
                } else if back {
                    self.view = View::Home;
                } else if action == action_id(NEXT) || action == action_id(PREVIOUS) {
                    self.printed.turn_list(action == action_id(NEXT));
                } else if let Some(row) = self.printed.row_of(action) {
                    self.printed.open_row(context, row);
                } else {
                    return false;
                }
                self.show(context);
                true
            }
            _ if action == action_id(printed::PILE) => {
                self.view = View::Printed;
                // Read again as it opens, so a document printed a moment
                // ago is in it.
                self.printed.refresh(context);
                self.show(context);
                true
            }
            _ => false,
        }
    }

    /// Whether the book being opened is arriving a range at a time.
    fn opening_in_ranges(&self) -> bool {
        self.fetching.as_ref().is_some_and(|fetch| fetch.opening)
    }

    /// Whether the book being opened has a screen of its own while it opens,
    /// in place of the shelf it was tapped on: one arriving in ranges, and
    /// one that arrives whole but takes long enough to set that the shelf
    /// would look as if it had ignored the tap. See [`OPENING_SHOWN_FROM`].
    fn opening_is_shown(&self, index: usize) -> bool {
        self.opening_in_ranges()
            || self.documents.get(index).is_some_and(|document| {
                document.body.is_none() && document.bytes >= OPENING_SHOWN_FROM
            })
    }

    /// A book on its way in: which book, how much of it has arrived, and a
    /// way to give up.
    ///
    /// A small book is on the panel before a screen saying so could be
    /// drawn, so it keeps the shelf under it. One that takes a hundred round
    /// trips, or arrives in one and then takes seconds to set, would leave
    /// the owner looking at a shelf that had ignored their tap.
    ///
    /// A book arriving whole has no amount to count and nothing to cancel:
    /// its bytes land in one answer and Books is then busy setting them until
    /// the first page is up, so a Cancel there would be a button that did
    /// nothing when pressed. For EPUBs the bar tracks spine entries until a page is ready.
    fn arriving(&mut self, context: &mut Context, index: usize) -> Screen {
        let (received, total) = self
            .fetching
            .as_ref()
            .map_or((0, None), |fetch| fetch.assembly.progress());
        let document = self.documents.get(index);
        // Until the first range says how long the file is, the listing's
        // word for it is the best there is.
        let total = total.or_else(|| document.map(|document| document.bytes));
        let screen = self.opening_heading(context, index);
        self.opening_header = Some(screen.clone());
        if self.opening_in_ranges() {
            screen
                .transfer("Opening", u64::from(received), total.map(u64::from))
                .cancellable(CANCEL_OPEN, "Cancel")
                .build()
        } else {
            screen.activity("Opening", Some(0)).build()
        }
    }

    fn opening_heading(&mut self, context: &mut Context, index: usize) -> ScreenBuilder {
        type Build = Box<dyn FnOnce(ScreenBuilder) -> ScreenBuilder>;
        let picture = self.cover(context, HERO_HANDLE, index);
        let document = self.documents.get(index);
        let title = document.map_or_else(String::new, |document| document.title.clone());
        let author = document.and_then(|document| document.author.clone());
        let about: Build = Box::new(move |slot: ScreenBuilder| {
            let slot = slot.heading_at_level(2, title);
            match author {
                Some(author) => slot.secondary(author),
                None => slot,
            }
        });
        let screen = ScreenBuilder::new("books-opening")
            .top_bar("Books")
            .owns_back(true);
        let screen = match picture {
            Some(picture) => {
                let cover: Build = Box::new(move |slot: ScreenBuilder| {
                    slot.picture(picture, HERO_MM.saturating_mul(2))
                });
                screen.band(
                    BandAlign::Top,
                    [
                        (SlotWidth::Fixed(HERO_MM.saturating_mul(10)), cover),
                        (SlotWidth::Fill, about),
                    ],
                )
            }
            None => about(screen),
        };
        screen.spacer(Space::Medium)
    }

    /// The splash for a library that could not be listed or is empty.
    fn nothing_to_show(&mut self, context: &mut Context, screen: ScreenBuilder) -> Option<Screen> {
        // Paired readers keep the Articles and Sync controls even before
        // anything arrives. Printed documents also have their own shelf.
        if !self.documents.is_empty()
            || (!self.library_failed
                && (self.articles.computer.is_some() || self.printed.count() > 0))
        {
            return None;
        }
        if self.may_draw(context) {
            if let Some(page) = self.drawn_empty(context) {
                return Some(page);
            }
        }
        if self.library_failed {
            return Some(
                screen
                    .splash(
                        Some(Glyph::Book),
                        "The library could not be read",
                        "Books could not list the files on this reader. Try again.",
                    )
                    .button(RELIST, "Try again")
                    .build(),
            );
        }
        Some(
            screen
                .splash(
                    Some(Glyph::Book),
                    "No books yet",
                    "You can copy EPUBs and PDFs over USB.",
                )
                .button(CLASSICS, "Get free classics")
                .button(kobo_sdk::places::SEND_GUIDE, "Send from computer")
                .build(),
        )
    }

    /// The book being read, large, and the library as piles under it.
    fn home(&mut self, context: &mut Context) -> Screen {
        let screen = ScreenBuilder::new("books")
            .top_bar(Shelf::Library.title())
            .places(kobo_sdk::Place::Library);
        if let Some(splash) = self.nothing_to_show(context, screen.clone()) {
            return splash;
        }
        let mut screen = self.notices(screen.top_bar_glyph("stats", "Reading stats", Glyph::Chart));
        let current = self.current();
        if let Some(index) = current {
            let picture = self.cover(context, HERO_HANDLE, index);
            screen = self.continuing(screen, index, picture);
        }
        let piles: Vec<_> = Shelf::ALL
            .into_iter()
            .enumerate()
            .filter_map(|(place, shelf)| {
                let members = self.members(shelf);
                let kept = shelf == Shelf::Articles
                    && (self.articles.computer.is_some()
                        || !self.members(Shelf::Archive).is_empty());
                if members.is_empty() && !kept {
                    return None;
                }
                let handle = PILE_HANDLE + u32::try_from(place).unwrap_or(0);
                let picture = if members.is_empty() {
                    None
                } else {
                    self.pile(context, handle, &members)
                };
                let count = if shelf == Shelf::Articles {
                    articles_word(&members, |index| self.is_unread(index))
                } else {
                    books_word(members.len())
                };
                let glyph = if shelf == Shelf::Articles {
                    Glyph::News
                } else {
                    Glyph::Book
                };
                Some((shelf.name(), shelf.title(), glyph, count, picture))
            })
            .collect();
        // Last, and only once something has been printed: a pile nobody
        // has used is not one of the reader's shelves.
        let printed = (self.printed.count() > 0).then(|| {
            (
                printed::PILE,
                printed::TITLE,
                Glyph::Note,
                printed::documents_word(self.printed.count()),
                None,
            )
        });
        screen = screen.section("Your books").tile_grid(
            TileShape::Square,
            piles
                .into_iter()
                .chain(printed)
                .map(|(name, title, glyph, count, picture)| {
                    (name, title, glyph, move |tile: Tile| {
                        let tile = tile.with_subtitle(count);
                        match picture {
                            Some(picture) => tile.with_picture(picture),
                            None => tile,
                        }
                    })
                }),
        );
        if current.is_none() {
            // Nothing has been opened yet, so there is no book to continue.
            // The first row of the library is the next best thing to offer.
            let columns = context.metrics().grid_columns(TileShape::Portrait);
            let first: Vec<_> = self
                .members(Shelf::Library)
                .into_iter()
                .take(columns)
                .collect();
            if !first.is_empty() {
                let tiles = self.tiles(context, &first);
                screen = screen
                    .section("Start reading")
                    .tile_grid(TileShape::Portrait, tiles);
            }
        }
        self.under_held(screen).build()
    }

    /// The book being read: its cover, and beside it how far in and the way
    /// back into it.
    ///
    /// Built from a band rather than the SDK's hero, because the hero's
    /// column holds a heading and facts and nothing else. A label reading
    /// "Read" against a value reading "Just started" was the closest it came
    /// to saying where the owner was, and the button went under the cover
    /// with the column beside it empty.
    fn continuing(
        &self,
        screen: ScreenBuilder,
        index: usize,
        picture: Option<TilePicture>,
    ) -> ScreenBuilder {
        type Build = Box<dyn FnOnce(ScreenBuilder) -> ScreenBuilder>;
        let document = &self.documents[index];
        let title = document.title.clone();
        let author = document.author.clone();
        let place = self
            .recent
            .iter()
            .find(|recent| recent.id == document.id && recent.opened())
            .cloned();
        let about: Build = Box::new(move |slot: ScreenBuilder| {
            // A level down from the page's own heading: the title of one book
            // beside its cover, not a headline over the whole page. At the
            // top level, a three-word title already took two lines.
            let slot = slot.heading_at_level(2, title);
            let slot = match author {
                Some(author) => slot.secondary(author),
                None => slot,
            };
            let finished = place
                .as_ref()
                .is_some_and(|book| book.pages > 0 && book.page >= book.pages);
            let slot = match place {
                Some(place) if place.page == 0 => slot.secondary("In progress"),
                Some(_) if finished => slot.secondary("Finished").progress(100),
                Some(place) => slot
                    .secondary(format!("Page {} of {}", place.page, place.pages))
                    .progress(place.percent()),
                None => slot,
            };
            slot.spacer(Space::Medium).outlined_button(
                CONTINUE,
                if finished {
                    "Open book"
                } else {
                    "Continue reading"
                },
            )
        });
        let Some(picture) = picture else {
            return about(screen);
        };
        let cover: Build =
            Box::new(move |slot: ScreenBuilder| slot.picture(picture, HERO_MM.saturating_mul(2)));
        screen.band(
            BandAlign::Top,
            [
                (SlotWidth::Fixed(HERO_MM.saturating_mul(10)), cover),
                (SlotWidth::Fill, about),
            ],
        )
    }

    /// One pile's books, as a grid of covers a page at a time.
    fn shelf(&mut self, context: &mut Context, pile: Shelf) -> Screen {
        if pile.lists_articles() {
            return self.article_shelf(context, pile);
        }
        // The bar opens this shelf directly. Keep the same retry, first
        // book, printed documents and paired reader paths as a direct launch.
        if pile == Shelf::Library && self.documents.is_empty() {
            return self.home(context);
        }
        let members = self.standing_on(pile);
        if members.is_empty() {
            let screen = self.shelf_prefix(context, pile, 0);
            let filtered = matches!(pile, Shelf::Library | Shelf::KoboReader)
                && self.library.filter != Filter::All;
            let screen = if filtered {
                screen
                    .splash(
                        Some(Glyph::Book),
                        "No matching books",
                        "Try another filter or show all books.",
                    )
                    .primary_button("reset-shelf", "Show all books")
            } else if matches!(pile, Shelf::Library | Shelf::KoboReader)
                && !self.library.query.is_empty()
            {
                screen.splash(
                    Some(Glyph::Book),
                    "Nothing found",
                    format!(
                        "No title or author on this shelf has {} in it.",
                        self.library.query
                    ),
                )
            } else {
                screen.splash(
                    Some(Glyph::Book),
                    "Nothing on this shelf",
                    "Books you add or open appear here.",
                )
            };
            return self.under_held(self.shelf_menu(screen, pile)).build();
        }
        let mut screen = self.shelf_prefix(context, pile, members.len());
        let pages = self.pages(context, pile, members.len());
        self.page = self.page.min(pages.len().saturating_sub(1));
        let page: Vec<usize> = pages
            .get(self.page)
            .cloned()
            .unwrap_or_default()
            .into_iter()
            .filter_map(|slot| members.get(slot).copied())
            .collect();
        if self.draws_shelf(context, pile) {
            if let Some(drawn) = self.drawn_shelf(
                context,
                pile,
                &page,
                members.len(),
                (self.page, pages.len()),
            ) {
                return drawn;
            }
        }
        let tiles = self.tiles(context, &page);
        screen = screen.tile_grid(TileShape::Portrait, tiles);
        let page_count = pages.len().max(1);
        if page_count > 1 {
            let page = u16::try_from(self.page + 1).unwrap_or(u16::MAX);
            let total = u16::try_from(page_count).unwrap_or(u16::MAX);
            screen = screen.page_turns(PREVIOUS, NEXT).page_position(page, total);
        }
        self.under_held(self.shelf_menu(screen, pile)).build()
    }

    fn order(&self, pile: Shelf) -> Order {
        if pile == Shelf::KoboReader {
            self.library.kobo_order.unwrap_or(Order::Title)
        } else {
            self.library.order
        }
    }

    // Measure just the persistent row. Opening a menu must not repaginate the shelf.
    fn shelf_prefix(&self, context: &Context, pile: Shelf, count: usize) -> ScreenBuilder {
        let screen = ScreenBuilder::new("books-shelf").owns_back(true);
        let screen = if pile == Shelf::Library {
            screen.places(kobo_sdk::Place::Library)
        } else {
            screen
        };
        if !matches!(pile, Shelf::Library | Shelf::KoboReader) {
            return self.notices(screen.top_bar(pile.title()));
        }
        let screen = if self.library.query.is_empty() {
            let screen =
                screen
                    .top_bar(pile.title())
                    .top_bar_glyph(SEARCH, "Search", Glyph::Search);
            // Another application's shelf, so it stands with the ways off
            // this one rather than among the controls that arrange it.
            if pile == Shelf::Library && context.plays_audio() {
                screen.top_bar_glyph(AUDIOBOOKS, "Audiobooks", Glyph::Headphones)
            } else {
                screen
            }
        } else {
            screen
                .top_bar(format!("Search: {}", self.library.query))
                .top_bar_action(CLEAR_SEARCH, "Clear")
        };
        // Which books, and in what order, on two outlined controls that hold
        // their current value; how many that comes to stands across from them
        // in the quiet voice, because it is an answer and not a control.
        let row: [(SlotWidth, Slot); 2] = [
            (
                SlotWidth::Fill,
                Box::new({
                    let filter = self.library.filter.chip();
                    let order = self.order(pile).chip();
                    move |slot| slot.chips([(FILTER, filter, false), (SORT, order, false)])
                }),
            ),
            (
                SlotWidth::Natural,
                Box::new(move |slot| slot.secondary(books_word(count))),
            ),
        ];
        self.notices(screen).band(BandAlign::Middle, row)
    }

    /// The values either control can take. The one that stands is on the
    /// control the list hangs from, so the list does not repeat it.
    fn shelf_menu(&self, screen: ScreenBuilder, pile: Shelf) -> ScreenBuilder {
        match self.library.menu {
            Some(FILTER) => screen.popover(FILTER, |menu| {
                Filter::for_shelf(pile).iter().fold(menu, |menu, filter| {
                    let (id, label) = filter.option();
                    menu.button(id, label)
                })
            }),
            Some(SORT) => screen.popover(SORT, |menu| {
                Order::for_shelf(pile)
                    .iter()
                    .fold(menu, |menu, order| menu.button(order.name(), order.label()))
            }),
            _ => screen,
        }
    }

    /// The shelf after applying its filter and title or author search.
    ///
    /// Kept apart from [`Self::members`], which the home screen counts and
    /// piles from: a search is of the shelf it was typed on and must not
    /// change how many books home says the library holds.
    fn standing_on(&self, pile: Shelf) -> Vec<usize> {
        let mut members = self.members(pile);
        if !matches!(pile, Shelf::Library | Shelf::KoboReader) {
            return members;
        }
        members.retain(|&index| {
            let doc = &self.documents[index];
            match self.library.filter {
                Filter::All => true,
                Filter::Reading => self.percent_read(&doc.id).is_some_and(|p| p < 100),
                Filter::Epub => doc.kind == Kind::Epub,
                Filter::Documents => matches!(doc.kind, Kind::Markdown | Kind::Text | Kind::Html),
                Filter::Downloaded => doc.on_card,
                Filter::Cloud => !doc.on_card,
                Filter::Pdf => doc.kind == Kind::Pdf,
            }
        });
        if self.library.query.is_empty() {
            return members;
        }
        let sought = folded(&self.library.query);
        let words: Vec<&str> = sought.split_whitespace().collect();
        members.retain(|&index| {
            let document = &self.documents[index];
            let about = folded(&format!(
                "{} {}",
                document.title,
                document.author.as_deref().unwrap_or_default()
            ));
            words.iter().all(|word| about.contains(word))
        });
        members
    }

    /// Book tiles for these documents: the cover, the author, how far in.
    fn tiles(
        &mut self,
        context: &mut Context,
        indices: &[usize],
    ) -> Vec<(String, String, Glyph, impl FnOnce(Tile) -> Tile)> {
        indices
            .iter()
            .enumerate()
            .filter_map(|(slot, &index)| {
                let handle = TILE_HANDLE + u32::try_from(slot).unwrap_or(0);
                let picture = self.cover(context, handle, index);
                let document = self.documents.get(index)?;
                let subtitle = if !document.on_card {
                    "Not downloaded".to_owned()
                } else if document.belongs_here() && !document.opens_here(self.largest()) {
                    "Too large to open here".to_owned()
                } else {
                    document.author.clone().unwrap_or_default()
                };
                let badge = self
                    .percent_read(&document.id)
                    .filter(|_| document.opens_here(self.largest()))
                    .map(|read| format!("{read}%"))
                    .unwrap_or_default();
                Some((
                    format!("book-{index}"),
                    document.title.clone(),
                    Glyph::Book,
                    move |tile: Tile| {
                        let tile = tile
                            .with_subtitle(subtitle)
                            .with_badge(badge)
                            .with_menu(action_id(&held::action(index)));
                        match picture {
                            Some(picture) => tile.with_picture(picture),
                            None => tile,
                        }
                    },
                ))
            })
            .collect()
    }

    /// The banners every list screen carries: a place not kept, and a list
    /// that stopped short.
    fn notices(&self, screen: ScreenBuilder) -> ScreenBuilder {
        let screen = self.delete_notice(self.place_notice(screen));
        if !self.truncated {
            return screen;
        }
        // The runtime stops for one of two reasons and says only that it
        // stopped. A listing as long as a listing can be stopped at the
        // count; a shorter one stopped at a folder it would not go into.
        let most = kobo_sdk::permissions::library::MAX_ENTRIES;
        if self.documents.len() >= most {
            screen.banner(
                BannerLevel::Info,
                format!("Only the first {} books are shown.", grouped(most)),
            )
        } else {
            screen.banner(
                BannerLevel::Info,
                "Books did not reach every folder on this reader. Some books are not shown.",
            )
        }
    }

    /// The page Library opens on: what was opened or sent lately, and the
    /// whole shelf where nothing was yet.
    fn first_shelf(&self) -> Shelf {
        if self.members(Shelf::Recent).is_empty() {
            Shelf::Library
        } else {
            Shelf::Recent
        }
    }

    /// The documents on a shelf, in the order the shelf shows them.
    fn members(&self, pile: Shelf) -> Vec<usize> {
        let opened: Vec<usize> = self
            .recent
            .iter()
            .filter_map(|recent| {
                self.documents
                    .iter()
                    .position(|document| document.id == recent.id)
            })
            .collect();
        match pile {
            Shelf::Recent => opened,
            Shelf::Library => {
                let shelved = |index: usize| {
                    let document = &self.documents[index];
                    document.belongs_here() && !articles::is_article(&document.id)
                };
                // Marked off as they are placed rather than looked for among
                // the ones already placed: with two thousand books on the
                // card that search was two million comparisons, each time
                // the shelf was drawn or a page was turned.
                let mut placed = vec![false; self.documents.len()];
                let mut members = Vec::new();
                for index in opened.into_iter().chain(0..self.documents.len()) {
                    if shelved(index) && !std::mem::replace(&mut placed[index], true) {
                        members.push(index);
                    }
                }
                self.sort_shelf(pile, &mut members);
                members
            }
            Shelf::Articles | Shelf::Archive => {
                let archived = pile == Shelf::Archive;
                let mut members: Vec<usize> = (0..self.documents.len())
                    .filter(|&index| {
                        let document = &self.documents[index];
                        articles::is_article(&document.id)
                            && self.kept(&document.id).archived == archived
                    })
                    .collect();
                members.sort_by_cached_key(|&index| {
                    let document = &self.documents[index];
                    articles::order(&self.kept(&document.id), &document.title)
                });
                members
            }
            Shelf::KoboReader => {
                let mut members: Vec<_> = (0..self.documents.len())
                    .filter(|&index| !self.documents[index].belongs_here())
                    .collect();
                self.sort_shelf(pile, &mut members);
                members
            }
        }
    }

    fn sort_shelf(&self, pile: Shelf, members: &mut [usize]) {
        let title = |index: usize| folded(&self.documents[index].title);
        match self.order(pile) {
            Order::Recent => {}
            Order::Size => members.sort_by_cached_key(|&index| {
                (std::cmp::Reverse(self.documents[index].bytes), title(index))
            }),
            Order::Title => members.sort_by_cached_key(|&index| title(index)),
            // A book that names no author, or has not been read for
            // one yet, stands after those that do rather than
            // before every A.
            Order::Author => members.sort_by_cached_key(|&index| {
                let author = self.documents[index].author.as_deref();
                (
                    author.is_none(),
                    author.map(folded).unwrap_or_default(),
                    title(index),
                )
            }),
        }
    }

    /// What Books knows about one article, or nothing yet.
    fn kept(&self, id: &str) -> Kept {
        self.articles.kept.get(id).cloned().unwrap_or_default()
    }

    fn is_unread(&self, index: usize) -> bool {
        self.documents
            .get(index)
            .is_some_and(|document| !self.kept(&document.id).read)
    }

    /// The Articles shelf, or the archive under it, as a list: a title, the
    /// site and when it arrived, and a menu on each row.
    ///
    /// A list rather than covers, because an article's cover is usually
    /// lettered from its title, and the title, the site and the day are what
    /// tell one from the next.
    fn article_shelf(&mut self, context: &mut Context, pile: Shelf) -> Screen {
        if self.shows_magazine(pile) {
            return self.magazine_page(context);
        }
        let members = self.members(pile);
        let screen = self.article_prefix(pile);
        if members.is_empty() {
            return self.no_articles(screen, pile);
        }
        if self.draws_shelf(context, pile) {
            let pages = self.drawn_pages(context, pile, members.len());
            self.page = self.page.min(pages.len().saturating_sub(1));
            let page: Vec<usize> = pages
                .get(self.page)
                .into_iter()
                .flatten()
                .filter_map(|&slot| members.get(slot).copied())
                .collect();
            if let Some(drawn) = self.drawn_articles(context, pile, &page, (self.page, pages.len()))
            {
                return drawn;
            }
        }
        let now = clock_now();
        let rows: Vec<(String, String)> = members
            .iter()
            .map(|&index| {
                let document = &self.documents[index];
                let kept = self.kept(&document.id);
                let when = kept
                    .saved
                    .zip(now)
                    .and_then(|(saved, now)| kobo_sdk::when::spoken(saved, now));
                let about = match (kept.site.as_deref(), when) {
                    (Some(site), Some(when)) => format!("{} · {when}", drawable(site)),
                    (Some(site), None) => drawable(site),
                    (None, Some(when)) => when,
                    (None, None) => String::new(),
                };
                (
                    context.clamped_row_with_menu(&document.title, 2, false),
                    context.one_line_row_with_menu(&about, false),
                )
            })
            .collect();
        let archived = self.archived_row(pile);
        let borrowed: Vec<(&str, &str)> = rows
            .iter()
            .map(|(title, about)| (title.as_str(), about.as_str()))
            .chain(
                archived
                    .as_ref()
                    .map(|(_, name, count, _)| (*name, count.as_str())),
            )
            .collect();
        let pages = context.paginate_rows_with_menu_under(
            &borrowed,
            pile == Shelf::Articles,
            Position::AtTheFoot,
            &self.article_prefix(pile).build(),
        );
        let pages = if pages.is_empty() {
            vec![Vec::new()]
        } else {
            pages
        };
        self.page = self.page.min(pages.len() - 1);
        let mut shown = pages[self.page].clone();
        // The archive is the last row, after every article, so it is a place
        // to go on to and never one of the things to read.
        let archived = archived.filter(|_| shown.last() == Some(&members.len()));
        shown.retain(|&row| row < members.len());
        // Rows are named by their place on the shelf, which is what a test
        // or a route can see; what they act on is settled by id.
        let mut screen = screen.rows_with_menu(shown.iter().map(|&row| {
            let index = members[row];
            (
                format!("article-{row}"),
                rows[row].0.clone(),
                rows[row].1.clone(),
                if self.is_unread(index) {
                    Glyph::News
                } else {
                    Glyph::Check
                },
                format!("article-menu-{row}"),
            )
        }));
        if let Some(row) = archived {
            screen = screen.rows([row]);
        }
        if pages.len() > 1 {
            screen = screen.page_turns(PREVIOUS, NEXT).page_position(
                u16::try_from(self.page + 1).unwrap_or(u16::MAX),
                u16::try_from(pages.len()).unwrap_or(u16::MAX),
            );
        }
        self.under_held(screen).build()
    }

    /// The way into the archive from the Articles list, once there is one.
    fn archived_row(&self, pile: Shelf) -> Option<(&'static str, &'static str, String, Glyph)> {
        let count = self.members(Shelf::Archive).len();
        (pile == Shelf::Articles && count > 0).then(|| {
            let count = if count == 1 {
                "1 article".to_owned()
            } else {
                format!("{count} articles")
            };
            (ARCHIVED, "Archived", count, Glyph::Folder)
        })
    }

    /// An Articles shelf, or its archive, with nothing on it.
    fn no_articles(&self, screen: ScreenBuilder, pile: Shelf) -> Screen {
        if pile == Shelf::Archive {
            return screen
                .splash(
                    Some(Glyph::News),
                    "No archived articles",
                    "Articles you archive appear here.",
                )
                .build();
        }
        let screen = match self.archived_row(pile) {
            Some(row) => screen.rows([row]),
            None => screen,
        };
        // One thing to type at a time: with a step already on the panel for
        // a sync that failed, how a first article is sent can wait until
        // that one is taken. The shelf still says it is empty, as a quiet
        // line: a heading with nothing under it read as a page that had
        // stopped half way.
        if self.says_what_to_run(pile) {
            return screen.secondary("No articles yet.").build();
        }
        if self.browser_help {
            return screen
                .heading("Browser shortcut")
                .text("To share from a browser, run this once on your computer:")
                .command("kobo clip install --all")
                .text("Then right-click a page in your computer's browser and choose Send to Kobo.")
                .button("browser-help", "Done")
                .build();
        }
        screen
            .splash(
                Some(Glyph::News),
                "No articles yet",
                "In Browse, choose Save article. On a computer, paste a link into Send to Kobo in the Cobalt app.",
            )
            .outlined_button(BROWSE, "View Browse in Store")
            .button("browser-help", "Set up a browser shortcut")
            .build()
    }

    /// The bar and the line under it, which the list is measured beneath.
    fn article_prefix(&self, pile: Shelf) -> ScreenBuilder {
        let mut screen = ScreenBuilder::new("books-articles").top_bar(pile.title());
        // The bar is the way out of a place. The archive is a page of one.
        screen = if pile == Shelf::Articles {
            screen.places(kobo_sdk::Place::Library)
        } else {
            screen.owns_back(true)
        };
        if pile == Shelf::Articles {
            screen = magazine::list_controls(screen, !self.members(pile).is_empty());
        }
        if self.held.failed.is_some() {
            screen = self.delete_notice(screen);
        } else if let Some(said) = self
            .articles
            .said
            .as_ref()
            .filter(|_| pile == Shelf::Articles)
        {
            let line = said.line();
            screen = screen.banner(
                if line.trouble {
                    BannerLevel::Error
                } else {
                    BannerLevel::Info
                },
                line.words,
            );
            if let Some((lead, command)) = line.next {
                screen = screen.text(lead).command(command);
            }
        }
        screen
    }

    /// Whether the shelf is showing a step to take on the computer, which
    /// an empty shelf makes room for by saying less itself.
    fn says_what_to_run(&self, pile: Shelf) -> bool {
        pile == Shelf::Articles
            && self.held.failed.is_none()
            && self
                .articles
                .said
                .as_ref()
                .is_some_and(|said| said.line().next.is_some())
    }

    /// Asks the paired computer for articles waiting there.
    ///
    /// `quiet` is the check Books makes as it opens: nothing is said unless
    /// articles arrive, because a computer that is off is the usual case and
    /// not news.
    fn sync(&mut self, context: &mut Context, quiet: bool) {
        if self.articles.syncing.is_some() {
            if !quiet {
                // The owner asked while a quiet check was out; its answer
                // is now theirs.
                self.articles.syncing = self.articles.syncing.map(|(task, _)| (task, false));
                self.articles.said = Some(Said::Checking);
            }
            return;
        }
        let Some((paired, code)) = self.articles.computer.clone() else {
            if !quiet {
                self.articles.said = Some(Said::NotPaired);
            }
            return;
        };
        let address = match self.articles.hosts.current() {
            "" => paired,
            host => host.to_owned(),
        };
        let body = kobo_json::ObjectBuilder::new()
            .set("token", code.as_str())
            .build()
            .to_json();
        let task = context.spawn(Task::Post {
            url: format!("https://{address}/articles/sync"),
            body,
            content_type: "application/json".to_owned(),
            credential: None,
            headers: Vec::new(),
            max_bytes: 16 * 1024,
        });
        let Some(task) = task else {
            if !quiet {
                self.articles.said = Some(Said::NotAnswering);
            }
            return;
        };
        self.articles.syncing = Some((task, quiet));
        self.articles.checked_at = now_millis();
        if !quiet {
            self.articles.said = Some(Said::Checking);
        }
    }

    /// The computer's answer. Articles it sent are already on the card, so
    /// the card is listed again for them to appear.
    fn synced(&mut self, context: &mut Context, quiet: bool, outcome: TaskOutcome) {
        let said = match outcome {
            TaskOutcome::Completed(bytes) => {
                articles::reply(&bytes).map_or(Said::Outdated, |reply| articles::outcome(&reply))
            }
            TaskOutcome::Failed(error) => articles::failure(error),
            TaskOutcome::Cancelled => return,
        };
        if matches!(said, Said::Arrived(_)) {
            context.device().list_library();
        }
        // The runtime's own notice says that articles arrived, so a quiet
        // check adds nothing to it.
        if !quiet {
            self.articles.said = Some(said);
        }
        if matches!(self.view, View::Home | View::Shelf(_)) {
            self.show(context);
        }
    }

    /// Changes one article's marks and keeps them.
    fn mark(&mut self, context: &mut Context, index: usize, change: impl FnOnce(&mut Kept)) {
        let Some(document) = self.documents.get(index) else {
            return;
        };
        if !articles::is_article(&document.id) {
            return;
        }
        let bytes = document.bytes;
        let kept = self
            .articles
            .kept
            .entry(document.id.clone())
            .or_insert_with(|| Kept {
                bytes,
                ..Kept::default()
            });
        change(kept);
        self.save_articles(context);
    }

    fn save_articles(&mut self, context: &mut Context) {
        // Until the record has been read, what is in hand is only part of it,
        // and saving that would drop every mark in the rest.
        if !self.articles.loaded {
            self.articles.changed = true;
            return;
        }
        // Save the totals before dropping the only copy of the read marks.
        if self.removed_read {
            if !self.days.is_loaded() {
                self.articles.changed = true;
                return;
            }
            if let Some(record) = self.days.record_due(true) {
                context.store().save(days::KEY, record);
            }
            self.removed_read = false;
        }
        // A record too large to keep stays marked as changed, so the next
        // save tries again, rather than being dropped.
        let Some(parts) = articles::encode(&self.articles.kept, MAX_STORE_VALUE) else {
            self.articles.changed = true;
            return;
        };
        let count = parts.len();
        for (index, part) in parts.into_iter().enumerate() {
            context.store().save(articles::part_key(index), part);
        }
        // Parts a larger record used before are emptied, which is also where
        // reading stops.
        for index in count..self.articles.parts_stored {
            context.store().save(articles::part_key(index), Vec::new());
        }
        self.articles.parts_stored = count;
        self.articles.changed = false;
    }

    /// Takes a listing's articles into the record: new ones are added to be
    /// read for their site and date, and ones gone from the card are let go,
    /// unless the listing stopped short and cannot say what is gone.
    ///
    /// The record and the listing arrive in either order. The record used to
    /// be compared with the library as soon as it was read, and one read
    /// first was compared with a library that looked empty: every article was
    /// let go, with whether it was read or archived, and then read again as
    /// new, which kept the first page of the magazine waiting for a minute.
    fn take_articles(&mut self, truncated: bool) {
        if !self.articles.loaded || !self.arrivals.listed {
            return;
        }
        let listed: BTreeMap<&str, u32> = self
            .documents
            .iter()
            .filter(|document| articles::is_article(&document.id))
            .map(|document| (document.id.as_str(), document.bytes))
            .collect();
        let before = self.articles.kept.len();
        if !truncated {
            let days = &mut self.days;
            self.articles.kept.retain(|id, kept| {
                let here = listed.contains_key(id.as_str());
                if !here && kept.read {
                    days.article_gone(kept.words.unwrap_or(0));
                    self.removed_read = true;
                }
                here
            });
        }
        let mut changed = self.articles.kept.len() != before;
        for (id, bytes) in listed {
            let kept = self.articles.kept.entry(id.to_owned()).or_default();
            if kept.bytes != bytes {
                // Known at another size, so a newer clip of the page has
                // replaced it under the same name, and the place kept in the
                // old text no longer names the same passage. A record with no
                // size is an article Books has not seen before.
                if kept.bytes != 0 {
                    self.articles.renewed.insert(id.to_owned());
                }
                // Replaced since it was read, or new: read it again.
                kept.bytes = bytes;
                kept.described = false;
                kept.picture = None;
                kept.words = None;
                changed = true;
            }
        }
        if changed {
            self.articles.changed = true;
        }
    }

    /// Sends every article a newer copy replaced back to its first page,
    /// once the record of reading places has been read. Until then they wait
    /// in [`articles::State::renewed`], and this is asked again when it is.
    fn restart_renewed(&mut self, context: &mut Context) {
        let renewed = std::mem::take(&mut self.articles.renewed);
        for id in renewed {
            if !self.progress.restart(context, &position_id(&id)) {
                self.articles.renewed.insert(id);
            }
        }
    }

    /// The record of reading places has been read: articles replaced while
    /// it was on its way can have their places reset now.
    fn reading_loaded(&mut self, context: &mut Context, result: StoreResult) {
        self.progress.load(result);
        if let Some(ends) = self.progress.line_ends() {
            self.book.set_line_ends(ends);
        }
        self.restart_renewed(context);
        self.show(context);
    }

    /// Queues every article not yet read for its site and date, wherever it
    /// is, because the shelf is sorted by them.
    fn want_articles(&mut self) {
        if !self.articles.loaded || self.record == Record::Unread {
            return;
        }
        let wanted: Vec<Document> = self
            .documents
            .iter()
            .filter(|document| {
                articles::is_article(&document.id) && !self.kept(&document.id).described
            })
            .cloned()
            .collect();
        for document in &wanted {
            self.queue(document);
        }
    }

    /// The book to offer to continue: the last one opened that still opens.
    /// One that has only arrived is not being read.
    fn current(&self) -> Option<usize> {
        self.recent
            .iter()
            .filter(|recent| recent.opened())
            .find_map(|recent| {
                self.documents.iter().position(|document| {
                    document.id == recent.id && document.opens_here(self.largest())
                })
            })
    }

    fn percent_read(&self, id: &str) -> Option<u8> {
        self.recent
            .iter()
            .find(|recent| recent.id == id && recent.opened())
            .map(Recent::percent)
    }

    fn reading(&self) -> Screen {
        if let Some(pdf) = &self.pdf {
            return pdf.screen();
        }
        let title = self.open_title.as_deref().unwrap_or("Reading");
        self.book.screen(title).unwrap_or_else(Self::missing_reader)
    }

    fn missing_reader() -> Screen {
        ScreenBuilder::new("books-unreadable")
            .top_bar("Books")
            .splash(
                Some(Glyph::Book),
                "This document",
                "This file could not be opened. It may be damaged or in a format Books cannot open.",
            )
            .button(BACK, "Back")
            .build()
    }

    /// Says where a book that does not open here can be read instead.
    ///
    /// "Not readable yet" left the owner holding a book with nowhere to take
    /// it. Each of these does open in the stock reader, so the screen says
    /// that, and how to get there.
    fn unreadable(&self, index: usize) -> Screen {
        let document = self.documents.get(index);
        let title = document.map_or("This document", |document| document.title.as_str());
        let reason = if document.is_some_and(|document| !document.on_card) {
            format!("This book is in your Kobo library but is not downloaded yet. Open it in the Kobo reader to download it. {IN_KOBO_READER}")
        } else if document.is_some_and(|document| document.kind == Kind::Kepub) {
            format!("Books from the Kobo Store open in the Kobo reader. {IN_KOBO_READER}")
        } else if let Some(document) = document.filter(|document| document.bytes > self.largest()) {
            format!(
                "Books can open files up to {} MB, and this one is {}. Open it in the app it came from or in the Kobo reader.",
                self.largest() / (1024 * 1024),
                megabytes(document.bytes)
            )
        } else if self.replaced {
            "This file changed on the card while Books was opening it. Open it again.".to_owned()
        } else {
            "This file could not be opened. It may be damaged or in a format Books cannot open."
                .to_owned()
        };
        // The bar's own back arrow returns to the shelf too. Without owning
        // it, that arrow left Books altogether from a screen that is only a
        // note about one book.
        let screen = ScreenBuilder::new("books-unreadable")
            .top_bar("Books")
            .owns_back(true)
            .splash(Some(Glyph::Book), title, reason);
        if self.replaced {
            screen.button(OPEN_AGAIN, "Open again").build()
        } else {
            screen.build()
        }
    }

    /// Says on the shelf that the last place was not kept, with the fix on
    /// the same banner.
    ///
    /// On the shelf no book is open, so nothing would try the write again
    /// until a book was opened and paged; Retry saving does it now. A full
    /// record of places is not mended by trying again, so that one is said
    /// without the control.
    fn place_notice(&self, screen: ScreenBuilder) -> ScreenBuilder {
        if !self.progress.failed {
            return screen;
        }
        if self.progress.out_of_room() {
            return screen.banner(
                BannerLevel::Error,
                "Books has no room left to save your place in another book.",
            );
        }
        screen
            .banner(
                BannerLevel::Error,
                "Books could not save your place in the last book.",
            )
            .banner_action(RETRY_SAVE, "Retry saving")
    }

    fn pages(&self, context: &Context, pile: Shelf, count: usize) -> Vec<Vec<usize>> {
        if self.draws_shelf(context, pile) {
            return self.drawn_pages(context, pile, count);
        }
        // Measured under the banners, so a notice with its action line takes
        // room from the grid's page rather than squeezing every tile.
        let placed = self.shelf_prefix(context, pile, count).build();
        let pages = context.paginate_tiles_under(count, TileShape::Portrait, false, &placed);
        if pages.is_empty() {
            vec![Vec::new()]
        } else {
            pages
        }
    }

    /// A book's cover at `handle`: its own, once read, or a stand-in.
    ///
    /// Asking for it is also what queues the book to be read, so the covers
    /// that are read first are the ones on the panel.
    fn cover(&mut self, context: &mut Context, handle: u32, index: usize) -> Option<TilePicture> {
        let document = self.documents.get(index)?.clone();
        self.on_panel.insert(document.id.clone());
        self.want(context, &document);
        if self.waiting_for_covers() {
            return None;
        }
        let (width, height) = tile_pixels(context);
        if let Some(thumb) = self.covers.get(&document.id) {
            let key = format!("cover:{}", document.id);
            let thumb = thumb.clone();
            return self.place(context, handle, key, || thumb);
        }
        if document.kind.is_packaged() || !document.on_card {
            let thumb = self.lettered(&document, width, height, context.panel_shows_colour());
            let key = format!(
                "lettered:{}:{}:{}",
                document.id,
                document.title,
                document.author.as_deref().unwrap_or_default()
            );
            return self.place(context, handle, key, || thumb);
        }
        let key = format!("preview:{}", document.id);
        // The first line is left blank because the tile's percent read sits
        // in that corner, and drawn over the opening words it hid the start
        // of the title. Every preview tile leaves it, read or not, so their
        // first lines still line up across a shelf.
        let preview = format!("\n{}", document.preview);
        self.place(context, handle, key, || Thumb {
            width,
            height,
            colour: None,
            grey: document_preview(&preview, document.kind.badge(), width, height),
        })
    }

    /// The covers of a shelf's first books, piled into one picture.
    fn pile(
        &mut self,
        context: &mut Context,
        handle: u32,
        members: &[usize],
    ) -> Option<TilePicture> {
        let (width, height) = context.metrics().tile_body(TileShape::Square);
        let (width, height) = (u32::try_from(width).ok()?, u32::try_from(height).ok()?);
        let (cover_width, cover_height) = tile_pixels(context);
        // Schedule the whole stack before drawing any temporary jackets.
        for &index in members.iter().take(3) {
            let document = self.documents[index].clone();
            self.on_panel.insert(document.id.clone());
            self.want(context, &document);
        }
        if self.waiting_for_covers() {
            return None;
        }
        let mut thumbs = Vec::new();
        let mut key = format!("pile:{width}x{height}");
        for (place, &index) in members.iter().take(3).enumerate() {
            let document = self.documents[index].clone();
            let thumb = match self.covers.get(&document.id) {
                Some(thumb) => {
                    key.push_str(&format!(":c{}", document.id));
                    Some(thumb.clone())
                }
                None if place > 0
                    && context.panel_shows_colour()
                    && (document.kind.is_packaged() || !document.on_card) =>
                {
                    key.push_str(&format!(":b{}", document.id));
                    Some(covers::board(&document.id))
                }
                None if place > 0 => {
                    key.push_str(":b");
                    None
                }
                None if document.kind.is_packaged() || !document.on_card => {
                    key.push_str(&format!(
                        ":l{}:{}:{}",
                        document.id,
                        document.title,
                        document.author.as_deref().unwrap_or_default()
                    ));
                    Some(self.lettered(
                        &document,
                        cover_width,
                        cover_height,
                        context.panel_shows_colour(),
                    ))
                }
                None => {
                    key.push_str(&format!(":p{}", document.id));
                    Some(Thumb {
                        width: cover_width,
                        height: cover_height,
                        colour: None,
                        grey: document_preview(
                            &document.preview,
                            document.kind.badge(),
                            cover_width,
                            cover_height,
                        ),
                    })
                }
            };
            thumbs.push(thumb);
        }
        let borrowed: Vec<Option<&Thumb>> = thumbs.iter().map(Option::as_ref).collect();
        self.place(context, handle, key, || {
            covers::stack(&borrowed, width, height)
        })
    }

    /// A lettered cover for a book that has none, drawn once.
    ///
    /// Drawn again when the book's name changes, which it does once the book
    /// has been read: the first lettering is of the file's name.
    fn lettered(&mut self, document: &Document, width: u32, height: u32, colour: bool) -> Thumb {
        let name = format!(
            "{}\n{}",
            document.title,
            document.author.as_deref().unwrap_or_default()
        );
        let stale = self
            .lettered
            .get(&document.id)
            .is_none_or(|(lettered, thumb)| {
                *lettered != name
                    || thumb.width != width
                    || thumb.height != height
                    || thumb.colour.is_some() != colour
            });
        if stale {
            if self.lettered.len() >= HELD_COVERS {
                self.lettered.clear();
            }
            let cover = kobo_ui::typographic_cover_on(
                &document.title,
                document.author.as_deref(),
                width,
                height,
                colour.then(|| covers::paper(&document.id)),
            );
            let thumb = Thumb {
                width,
                height,
                colour: cover.chroma,
                grey: cover.pixels,
            };
            self.lettered.insert(document.id.clone(), (name, thumb));
        }
        self.lettered[&document.id].1.clone()
    }

    /// Sends a picture to the runtime unless that handle already holds it.
    fn place(
        &mut self,
        context: &mut Context,
        handle: u32,
        key: String,
        picture: impl FnOnce() -> Thumb,
    ) -> Option<TilePicture> {
        if let Some((held, reference)) = self.placed.get(&handle) {
            if *held == key {
                return Some(*reference);
            }
        }
        let thumb = picture();
        let reference = context.put_picture_shown(
            PictureHandle(handle),
            thumb.width,
            thumb.height,
            thumb.grey,
            thumb.colour,
        )?;
        self.placed.insert(handle, (key, reference));
        Some(reference)
    }

    fn waiting_for_covers(&self) -> bool {
        self.loading.values().any(|id| self.on_panel.contains(id))
    }

    /// Queues a book on the panel to have its cover read or fetched.
    fn want(&mut self, context: &mut Context, document: &Document) {
        if self.covers.contains_key(&document.id) || self.record == Record::Unread {
            return;
        }
        match self.described.get(&document.id) {
            Some(known) if known.is_of(document.bytes, &document.listed) => match &known.cover {
                Cover::Kept(key) => {
                    if !self.loading.contains_key(key) {
                        self.loading.insert(key.clone(), document.id.clone());
                        context.store().load(key.clone());
                    }
                }
                Cover::Missing => {}
                Cover::Unkept => self.queue(document),
            },
            _ => self.queue(document),
        }
    }

    fn queue(&mut self, document: &Document) {
        if document.describable(self.largest())
            && self.describing.as_deref() != Some(document.id.as_str())
            && !self.wanted.contains(&document.id)
        {
            self.wanted.push_back(document.id.clone());
        }
    }

    /// Asks for the next queued book, one at a time and never while a book
    /// is open: reading a cover is the slowest thing Books does, and a page
    /// turn waiting behind it would be the owner's to notice.
    fn read_next(&mut self, context: &mut Context) {
        self.read_page(context);
        // Each file read asks for the next, and the reader cannot sleep while
        // an answer is owed: a folder of new articles held the power button
        // off until the last of them was read.
        if self.going_to_sleep {
            return;
        }
        if matches!(self.view, View::Reading | View::Opening(_)) {
            return;
        }
        self.leave_for_home(context);
        if self.describing.is_some() {
            return;
        }
        let largest = self.largest();
        while let Some(id) = self.wanted.pop_front() {
            // Articles are read wherever they are, because the shelf is
            // sorted by the date inside each one.
            if !self.on_panel.contains(&id)
                && !articles::is_article(&id)
                && !self.is_left_at_home(&id)
            {
                continue;
            }
            let Some(document) = self
                .documents
                .iter()
                .find(|document| document.id == id && document.describable(largest))
            else {
                continue;
            };
            if !document.in_ranges() {
                self.describing = Some(id.clone());
                context.device().read_library(id);
                return;
            }
            // A large book waits for the runtime to say it answers ranges.
            // Drawing the shelf again queues it again, and the answer draws
            // the shelf.
            if self.ranges == Ranges::Answered {
                self.describing = Some(id.clone());
                self.fetching = Some(Fetch {
                    assembly: Assembly::begin(context, id, LARGEST_OPENABLE),
                    opening: false,
                    shown: 0,
                });
                return;
            }
        }
        if self.count_next(context) {
            return;
        }
        if self.record == Record::Changed {
            self.save_described(context);
        }
        let counted = self.articles.changed;
        if counted {
            self.save_articles(context);
        }
        if counted || self.card == stats::Card::Unknown {
            self.keep_card(context);
        }
    }

    /// Reads a book's package for its name, author and cover, and keeps them.
    fn describe(&mut self, context: &mut Context, id: &str, bytes: &[u8]) {
        let Some(index) = self.documents.iter().position(|document| document.id == id) else {
            return;
        };
        let size = self.documents[index].bytes;
        let listed = self.documents[index].listed.clone();
        let description = kobo_doc::epub::describe(bytes).unwrap_or_default();
        if articles::is_article(id) {
            let kept = self.articles.kept.entry(id.to_owned()).or_default();
            kept.bytes = size;
            kept.site = description.publisher.as_deref().map(drawable);
            kept.saved = description
                .modified
                .as_deref()
                .and_then(kobo_sdk::when::stamp_millis);
            kept.described = true;
            kept.picture = Some(
                description
                    .cover
                    .as_deref()
                    .and_then(|cover| kobo_image::size(cover).ok())
                    .unwrap_or((0, 0)),
            );
            self.articles.changed = true;
        }
        let (width, height) = tile_pixels(context);
        let thumb = description.cover.as_deref().and_then(|cover| {
            covers::thumbnail(cover, width, height, context.panel_shows_colour())
        });
        // Keep reading positions and library state out of competition
        // with regenerable artwork. The runtime evicts the oldest cache keys.
        let cover = match &thumb {
            None => Cover::Missing,
            Some(thumb) => match covers::to_png(thumb).filter(|png| png.len() <= MAX_STORE_VALUE) {
                Some(png) => {
                    let key = covers::key(id, size, &listed);
                    context.store().save(key.clone(), png);
                    Cover::Kept(key)
                }
                None => Cover::Unkept,
            },
        };
        if let Some(thumb) = thumb {
            self.hold(id, thumb);
        }
        self.described.insert(
            id.to_owned(),
            Described {
                bytes: size,
                listed,
                title: description.title,
                author: description.author,
                cover,
            },
        );
        self.record = Record::Changed;
        let mut document = self.documents[index].clone();
        self.name(&mut document);
        self.documents[index] = document;
    }

    /// Keeps a decoded cover in memory, letting go of ones off the panel.
    fn hold(&mut self, id: &str, thumb: Thumb) {
        // Keep the same off-screen memory budget with four bytes per pixel.
        let limit = if thumb.colour.is_some() {
            HELD_COVERS / 4
        } else {
            HELD_COVERS
        };
        if self.covers.len() >= limit {
            // Retain neighbouring pages when making room for one more book.
            let away: Vec<String> = self
                .covers
                .keys()
                .filter(|held| !self.on_panel.contains(*held))
                .take(self.covers.len() + 1 - limit)
                .cloned()
                .collect();
            for held in away {
                self.covers.remove(&held);
            }
        }
        self.covers.insert(id.to_owned(), thumb);
    }

    fn save_described(&mut self, context: &mut Context) {
        // A record past all its parts is left as the store has it. What was
        // learned since is read out of the books again on the next start.
        if let Some(parts) = covers::encode_described(&self.described, MAX_STORE_VALUE) {
            let count = parts.len();
            for (index, part) in parts.into_iter().enumerate() {
                context.store().save(covers::described_key(index), part);
            }
            // Parts a longer record used before are emptied, which is also
            // where reading stops.
            for index in count..self.described_parts {
                context
                    .store()
                    .save(covers::described_key(index), Vec::new());
            }
            self.described_parts = count;
        }
        self.record = Record::Kept;
    }

    /// Moves the open book to the front of the recent ones, with how far in,
    /// and lets an article read to its end count as read.
    ///
    /// Run when the book is left, so the page recorded is the one the owner
    /// stopped on.
    fn note_reading(&mut self, context: &mut Context) {
        let Some((id, page, pages)) = self.open_place() else {
            return;
        };
        if articles::is_article(&id) && pages > 0 && page >= pages {
            // Read to the end: finished, so it moves down among the read.
            if let Some(index) = self.documents.iter().position(|document| document.id == id) {
                if self.is_unread(index) {
                    self.mark(context, index, |kept| kept.read = true);
                    if let Some(today) = today() {
                        self.days.finished_article(today);
                    }
                }
            }
        }
        self.note_place(context);
        self.keep_days(context, true);
    }

    /// Moves the open book to the front of the recent ones at the page it is
    /// on, every time the place in it is kept.
    ///
    /// Leaving the book used to be the only time this was written, and a
    /// reader that is switched off or runs flat never leaves: the page came
    /// back after a restart but home offered Start reading as if no book had
    /// been opened.
    ///
    /// It is written even when the list in memory already says the same: that
    /// list is what was asked for, not what the store acknowledged, so a save
    /// refused on a full card would otherwise never be tried again.
    fn note_place(&mut self, context: &mut Context) {
        let Some((id, page, pages)) = self.open_place() else {
            return;
        };
        // Keep only the last reading day and count here. How much was read
        // is counted apart, in `days`, and neither names anything.
        if let Some(today) = today() {
            // One page on, or two in a spread, is a page read. Any further
            // is a chapter chosen or a place gone back to. A book not listed
            // yet was opened at its first page, before there was a place.
            let turned = self
                .recent
                .iter()
                .find(|recent| recent.id == id && recent.opened())
                .map_or(page.saturating_sub(1), |before| {
                    page.saturating_sub(before.page)
                });
            let turned = if turned > 2 { 0 } else { turned };
            self.days.read(today, turned, !articles::is_article(&id));
            if self.streak.is_none_or(|(day, _)| day != today) {
                let count = self
                    .streak
                    .filter(|(day, _)| *day == today - 1)
                    .map_or(1, |(_, n)| n.saturating_add(1));
                self.streak = Some((today, count));
            }
        }
        // A book with no pages is still one that was opened.
        let place = Recent {
            id,
            page,
            pages: pages.max(1),
        };
        self.recent.retain(|recent| recent.id != place.id);
        self.recent.insert(0, place);
        covers::trim_recent(&mut self.recent, RECENT_LIMIT, arrivals::KEPT);
        context.store().save(RECENT, self.recent_record());
        self.keep_days(context, false);
    }

    /// Extra fields on the first row are ignored by older readers. Save
    /// both together so a refused write cannot advance the count by itself.
    fn recent_record(&self) -> Vec<u8> {
        let mut bytes = covers::encode_recent(&self.recent);
        if let (Some((day, count)), Some(i)) = (self.streak, bytes.iter().position(|b| *b == b'\n'))
        {
            bytes.splice(i..i, format!("\t{day}\t{count}").bytes());
        }
        bytes
    }

    /// The store answered for the recent books, with a list or with none.
    fn recent_loaded(&mut self, context: &mut Context, result: StoreResult) {
        if let StoreResult::Loaded {
            value: Some(bytes), ..
        } = result
        {
            self.recent = covers::decode_recent(&bytes);
            self.streak = std::str::from_utf8(&bytes).ok().and_then(|text| {
                let mut fields = text.lines().next()?.split('\t').skip(3);
                Some((fields.next()?.parse().ok()?, fields.next()?.parse().ok()?))
            });
        }
        self.arrivals.recent_read = true;
        self.note_arrivals(context);
        if matches!(self.view, View::Home | View::Shelf(_)) {
            self.show(context);
        }
    }

    /// The store said which books Books was shown before, or would not.
    ///
    /// Anything but an answer leaves it unread, and nothing is then
    /// concluded or written over for this session.
    fn seen_loaded(&mut self, context: &mut Context, result: StoreResult) {
        self.store_answered = true;
        let StoreResult::Loaded { value, .. } = result else {
            self.show_once_started(context);
            return;
        };
        self.arrivals.seen = match value {
            Some(bytes) => arrivals::Seen::Known(arrivals::decode(&bytes)),
            None => arrivals::Seen::Never,
        };
        let before = self.recent.len();
        self.note_arrivals(context);
        if self.recent.len() != before && matches!(self.view, View::Home | View::Shelf(_)) {
            self.show(context);
        } else {
            self.show_once_started(context);
        }
    }

    /// Puts the books that are new to the card at the front of the recent
    /// ones, once the listing, the recent books and the record of what was
    /// seen before are all in hand. See [`arrivals`].
    ///
    /// Articles are left out: they have a shelf that already puts the unread
    /// first. So is anything that does not open here.
    fn note_arrivals(&mut self, context: &mut Context) {
        if !self.arrivals.listed || !self.arrivals.recent_read {
            return;
        }
        let listed = self
            .documents
            .iter()
            .filter(|document| document.on_card && document.body.is_none())
            .map(|document| document.id.as_str());
        let seen = match &self.arrivals.seen {
            arrivals::Seen::Unread => return,
            arrivals::Seen::Never => {
                let (_, marks) = arrivals::since(&BTreeSet::new(), listed, true);
                context
                    .store()
                    .save(arrivals::SEEN, arrivals::encode(&marks));
                self.arrivals.seen = arrivals::Seen::Known(marks);
                return;
            }
            arrivals::Seen::Known(seen) => seen,
        };
        let (new, marks) = arrivals::since(seen, listed, !self.truncated);
        let largest = self.largest();
        let arrived: Vec<String> = new
            .into_iter()
            .filter(|id| !articles::is_article(id))
            .filter(|id| {
                self.documents
                    .iter()
                    .any(|document| document.id == *id && document.opens_here(largest))
            })
            .filter(|id| !self.recent.iter().any(|recent| recent.id == *id))
            .take(arrivals::KEPT)
            .map(str::to_owned)
            .collect();
        if &marks != seen {
            context
                .store()
                .save(arrivals::SEEN, arrivals::encode(&marks));
            self.arrivals.seen = arrivals::Seen::Known(marks);
        }
        if arrived.is_empty() {
            return;
        }
        // Put in from the last, so they stand in the order they were listed.
        for id in arrived.into_iter().rev() {
            self.recent.insert(0, Recent::arrived(id));
        }
        covers::trim_recent(&mut self.recent, RECENT_LIMIT, arrivals::KEPT);
        context.store().save(RECENT, self.recent_record());
    }

    /// The open book, with the page it is on and how many it has.
    fn open_place(&mut self) -> Option<(String, u32, u32)> {
        let id = self.opened.clone()?;
        if let Some(pdf) = &self.pdf {
            return pdf.position().map(|(page, pages)| (id, page, pages));
        }
        let (page, pages) = self.book.reader_mut().map_or((1, 1), |reader| {
            if reader.layout_pending() {
                // Until the pages are counted there is no page to name. The
                // paragraph the reader is on was written here once, and home
                // and the Reading sleep scene both print this pair as "Page
                // 600 of 1000", which for a book of 300 pages is a number the
                // owner never saw. The reading record keeps the true passage
                // either way, so this only decides what the line says.
                //
                // The last counted page stands instead, so a quick look into
                // a book does not wipe out where home said it was. A book
                // that was never counted, or was last counted as finished and
                // has been opened again, is kept at page zero: home already
                // reads that as "In progress", and the place is put right the
                // next time the pages are counted.
                return self
                    .recent
                    .iter()
                    .find(|place| place.id == id)
                    .filter(|place| place.page > 0 && place.page < place.pages)
                    .map_or((0, 1), |place| (place.page, place.pages));
            }
            (
                u32::try_from(reader.page_number()).unwrap_or(u32::MAX),
                u32::try_from(reader.page_count()).unwrap_or(u32::MAX),
            )
        });
        Some((id, page, pages))
    }

    fn open_document(&mut self, context: &mut Context, index: usize) {
        let Some(document) = self.documents.get(index).cloned() else {
            return;
        };
        // A second tap on a book that is already opening asked the runtime
        // for the whole of it again, and a third again, each one more file
        // to read before the first page.
        if self.view == View::Opening(index) {
            return;
        }
        if matches!(self.view, View::Home | View::Shelf(_)) {
            self.came_from = self.view;
        }
        self.replaced = false;
        if !document.opens_here(self.largest()) {
            self.book.close(context);
            self.open_title = None;
            self.view = View::Unreadable(index);
            self.show(context);
            return;
        }
        self.opening_header = None;
        self.opening_preview = None;
        if document.kind == Kind::Pdf {
            self.stop_fetching();
            let id = position_id(&document.id);
            // The PDF view restores both current and legacy offsets.
            let place = if self.progress.has_read(&id) == Some(true) {
                let memory = self.progress.memory(&id);
                (memory.at, memory.within)
            } else {
                let page = self
                    .recent
                    .iter()
                    .find(|r| r.id == document.id)
                    .map_or(0, |r| r.page.saturating_sub(1));
                (page, 0)
            };
            self.opened = Some(document.id.clone());
            self.reading_id = Some(id);
            self.pdf = Some(kobo_bookview::pdf::Pdf::resume(
                context,
                document.id,
                document.title,
                false,
                place,
            ));
            self.view = View::Reading;
            self.show(context);
            return;
        }
        if let Some(body) = document.body.as_ref() {
            let bytes = fixture_bytes(&document, body);
            self.finish_open(context, index, &document, &bytes, &mut |_| {});
            return;
        }
        self.view = View::Opening(index);
        // A large book being read for its cover gives way: two of them in
        // hand at once is twice the most Books means to hold, and the owner
        // is waiting on this one.
        self.stop_fetching();
        if document.in_ranges() {
            match self.ranges {
                Ranges::Answered => {
                    self.fetching = Some(Fetch {
                        assembly: Assembly::begin(context, document.id, LARGEST_OPENABLE),
                        opening: true,
                        shown: 0,
                    });
                }
                // The answer opens the book when it lands; see `on_identity`.
                Ranges::Unasked => self.ask_about_ranges(context),
                Ranges::Asked | Ranges::Refused => {}
            }
            self.show(context);
            return;
        }
        self.show(context);
        context.device().read_library(document.id);
    }

    /// Asks the runtime which release it is, once. See [`Ranges`].
    fn ask_about_ranges(&mut self, context: &mut Context) {
        if self.ranges == Ranges::Unasked {
            self.ranges = Ranges::Asked;
            context.device().read_identity();
        }
    }

    /// The runtime said which release it is, or would not.
    fn on_identity(&mut self, context: &mut Context, result: &DeviceResult) {
        if self.ranges != Ranges::Asked {
            return;
        }
        let shipped_together = matches!(
            result,
            DeviceResult::Identity(identity)
                if identity.runtime_version == env!("CARGO_PKG_VERSION")
        );
        self.ranges = if shipped_together {
            Ranges::Answered
        } else {
            Ranges::Refused
        };
        match self.view {
            // A large book tapped before the answer came is opened now, or
            // said to be too large for this runtime.
            View::Opening(index)
                if self.fetching.is_none()
                    && self.documents.get(index).is_some_and(Document::in_ranges) =>
            {
                self.view = self.came_from;
                self.open_document(context, index);
            }
            View::Home | View::Shelf(_) => self.show(context),
            _ => {}
        }
    }

    /// Lets go of a large book that was arriving. One being read for its
    /// cover goes back to the front of the queue, to be read when the shelf
    /// is next on the panel with nothing open.
    fn stop_fetching(&mut self) {
        let Some(fetch) = self.fetching.take() else {
            return;
        };
        if !fetch.opening && self.describing.as_deref() == Some(fetch.assembly.id()) {
            if let Some(id) = self.describing.take() {
                self.wanted.push_front(id);
            }
        }
    }

    /// One answer to a range Books asked for.
    fn on_range(
        &mut self,
        context: &mut Context,
        request: &DeviceRequest,
        result: &DeviceResult,
        progress: &mut dyn FnMut(Screen),
    ) {
        let Some(fetch) = self.fetching.as_mut() else {
            return;
        };
        match fetch.assembly.advance(context, request, result) {
            Arrival::Elsewhere => {}
            Arrival::Moving { done, total } => {
                let tenth = u32::try_from(u64::from(done) * 10 / u64::from(total.max(1)))
                    .unwrap_or(u32::MAX);
                if fetch.opening && tenth != fetch.shown {
                    fetch.shown = tenth;
                    if matches!(self.view, View::Opening(_)) {
                        self.show(context);
                    }
                }
            }
            Arrival::Done => {
                if let Some(fetch) = self.fetching.take() {
                    let id = fetch.assembly.id().to_owned();
                    let bytes = fetch.assembly.take();
                    self.on_document(context, &id, &bytes, progress);
                }
            }
            Arrival::Failed(fault) => {
                if let Some(fetch) = self.fetching.take() {
                    self.on_fetch_failed(context, &fetch, fault);
                }
            }
        }
    }

    /// A large book could not be put together.
    fn on_fetch_failed(&mut self, context: &mut Context, fetch: &Fetch, fault: Fault) {
        let id = fetch.assembly.id();
        if let Fault::TooLarge(size) = fault {
            // The listing was older than the file. The shelf and the note
            // both go by the length the runtime just gave.
            if let Some(document) = self.documents.iter_mut().find(|document| document.id == id) {
                document.bytes = size;
            }
        }
        if fetch.opening {
            self.replaced = fault == Fault::Changed;
        }
        self.on_document_refused(context, id);
        // A book the shelf offered to open is now one it says is too large.
        if matches!(fault, Fault::TooLarge(_)) && matches!(self.view, View::Home | View::Shelf(_)) {
            self.show(context);
        }
    }

    fn finish_open(
        &mut self,
        context: &mut Context,
        index: usize,
        document: &Document,
        bytes: &[u8],
        progress: &mut dyn FnMut(Screen),
    ) {
        // An EPUB is a zip. One that is not, a download cut short or a file
        // renamed by mistake, used to open as its own bytes set as prose.
        let not_a_book = document.kind == Kind::Epub && !bytes.starts_with(b"PK\x03\x04");
        if bytes.is_empty() || not_a_book {
            self.book.close(context);
            self.open_title = None;
            self.view = View::Unreadable(index);
            self.show(context);
            return;
        }
        let id = position_id(&document.id);
        let memory = self.progress.memory(&id);
        let header = self.opening_header.take();
        let parsed = if let Some(heading) = header.as_ref().filter(|_| document.kind == Kind::Epub)
        {
            let mut displayed = false;
            let held = self
                .placed
                .get(&HERO_HANDLE)
                .filter(|(key, _)| *key == format!("cover:{}", document.id));
            kobo_doc::epub::parse_with_opening(bytes, |stage| {
                use kobo_doc::epub::Opening;
                if displayed {
                    return;
                }
                let excerpt = match stage {
                    Opening::Progress(percent) => {
                        progress(heading.clone().activity("Opening", Some(percent)).build());
                        return;
                    }
                    Opening::Excerpt(excerpt) if memory.at == 0 && memory.within == 0 => *excerpt,
                    Opening::Excerpt(_) => return,
                };
                let mut pictures = std::collections::BTreeMap::new();
                if let [kobo_doc::Block::Picture { name, .. }] = excerpt.blocks.as_slice() {
                    let Some((_, picture)) = held else {
                        return;
                    };
                    pictures.insert(name.clone(), *picture);
                }
                let cover = !pictures.is_empty();
                let title = excerpt
                    .title
                    .as_deref()
                    .map_or_else(|| document.title.clone(), drawable);
                let mut first = kobo_read::Reader::open_incremental(
                    excerpt,
                    memory.clone(),
                    &context.metrics(),
                    pictures,
                );
                if let Some(ends) = self.progress.line_ends() {
                    first.set_line_ends(ends);
                }
                // A partial last page could still pick up the next spine item.
                if cover || first.page_count() > 1 {
                    let screen = first.screen(&title).with_own_back(true);
                    if cover {
                        self.opening_preview = Some(screen.clone());
                    }
                    displayed = true;
                    progress(screen);
                }
            })
        } else {
            // Markdown dialects share a shelf badge, but need the actual suffix.
            let name = if document.kind == Kind::Markdown
                && kobo_doc::sniff(&document.id, &[]) == kobo_doc::Format::Markdown
            {
                &document.id
            } else {
                document.kind.filename()
            };
            kobo_doc::read(name, bytes)
        };
        if let Ok(parsed) = parsed {
            self.count_words(&document.id, &parsed);
            let title = parsed
                .title
                .as_deref()
                .filter(|_| document.kind == Kind::Epub)
                .map(drawable);
            self.open_title = Some(title.unwrap_or_else(|| document.title.clone()));
            if document.body.is_none() {
                self.book.open_incremental(context, parsed, memory);
            } else {
                self.book.open(context, parsed, memory);
            }
            self.opened = Some(document.id.clone());
            self.reading_id = Some(id);
            if self.book.preparing_cover() {
                self.opening_header = header.or_else(|| Some(self.opening_heading(context, index)));
            }
            self.view = View::Reading;
        } else {
            self.book.close(context);
            self.open_title = None;
            self.view = View::Unreadable(index);
        }
        self.show(context);
    }

    fn close_reader(&mut self, context: &mut Context) {
        let sent = self.sent;
        self.leave_reader(context);
        self.sent = sent;
        self.back_to_sender(context);
    }

    /// Shows where Books is now, and goes on to Home where that is what the
    /// owner came from. Books is drawn all the same: it is what is there the
    /// next time it comes forward.
    fn back_to_sender(&mut self, context: &mut Context) {
        self.show(context);
        if std::mem::take(&mut self.sent) {
            kobo_sdk::Place::Home.open(context);
        }
    }

    fn leave_reader(&mut self, context: &mut Context) {
        self.keep_position(context);
        self.note_reading(context);
        if let Some(pdf) = self.pdf.take() {
            pdf.close(context);
        }
        self.book.close(context);
        self.opening_header = None;
        self.opening_preview = None;
        self.open_title = None;
        self.opened = None;
        self.reading_id = None;
        self.sent = false;
        self.view = self.came_from;
    }

    /// Writes down where the open book is, at what size, with its marks.
    ///
    /// A record that failed to save is tried again on the next page turn
    /// rather than given up on, because the usual cause is a write that
    /// collided with something else and will go through the next time.
    fn keep_position(&mut self, context: &mut Context) {
        let Some(id) = &self.reading_id else { return };
        let memory = if let Some(pdf) = &self.pdf {
            let Some((at, within)) = pdf.displayed_place() else {
                return;
            };
            kobo_read::Memory {
                at,
                within,
                scale: self.progress.text_scale(),
                ..Default::default()
            }
        } else if let Some(memory) = self.book.memory() {
            memory.clone()
        } else {
            return;
        };
        self.progress.keep(context, id.clone(), memory);
        if self.progress.failed {
            self.progress.retry(context);
        }
        self.note_place(context);
    }

    fn read_action(&mut self, context: &mut Context, action: ActionId) -> bool {
        if let Some(pdf) = &mut self.pdf {
            let before = pdf.displayed_place();
            if pdf.act(context, action) {
                self.close_reader(context);
            } else {
                // A prefetched page is displayed without another task reply.
                if pdf.displayed_place() != before {
                    self.keep_position(context);
                }
                self.show(context);
            }
            return true;
        }
        if !matches!(self.view, View::Reading) {
            return false;
        }
        // Only a choice in the type panel overrides the format default.
        // Opening a text file or turning a PDF page must not change EPUBs.
        let before = self.book.line_ends();
        if let Some(outcome) = self.book.act(context, action) {
            let ends = self.book.line_ends();
            if ends != before {
                self.book.set_line_ends(ends);
                self.progress.choose_line_ends(ends);
            }
            self.after_reader(context, outcome);
            return true;
        }
        if action == ActionId::BACK || action == action_id(BACK) {
            self.close_reader(context);
            return true;
        }
        false
    }

    /// Search, filter and sort on the two book shelves.
    fn library_action(&mut self, context: &mut Context, action: ActionId) -> bool {
        if action == action_id("add-books") || action == action_id("toggle-layout") {
            if action == action_id("add-books") {
                self.pages.adding = true;
            } else {
                self.pages.list = !self.pages.list;
                self.page = 0;
            }
            self.show(context);
            return true;
        }
        // Recent's magnifier searches all books. Stay on Recent if dismissed.
        let View::Shelf(pile @ (Shelf::Library | Shelf::KoboReader | Shelf::Recent)) = self.view
        else {
            return false;
        };
        if self.library.menu.take().is_some()
            && (action == action_id(BACK) || action == ActionId::BACK)
        {
            self.show(context);
            return true;
        }
        if action == action_id("reset-shelf") {
            self.library.query.clear();
            self.library.filter = Filter::All;
            self.page = 0;
            self.show(context);
            return true;
        }
        if let Some(menu) = [FILTER, SORT].into_iter().find(|n| action == action_id(n)) {
            self.library.menu = Some(menu);
            self.show(context);
            return true;
        }
        if let Some(filter) = Filter::for_shelf(pile)
            .iter()
            .copied()
            .find(|f| action == action_id(f.option().0))
        {
            if self.library.filter != filter {
                self.library.filter = filter;
                self.page = 0;
            }
            self.show(context);
            return true;
        }
        match self.library.search.handle(action) {
            Some(Typing::Submitted(words)) => {
                if pile == Shelf::Recent {
                    self.view = View::Shelf(Shelf::Library);
                    self.library.filter = Filter::All;
                }
                self.library.query = words;
                self.page = 0;
                self.show(context);
                return true;
            }
            // Backing out of the field leaves the shelf as it was, narrowed
            // or not.
            Some(_) => {
                self.show(context);
                return true;
            }
            None => {}
        }
        if action == action_id(SEARCH) {
            self.library.search.open();
            self.show(context);
            return true;
        }
        if action == action_id(CLEAR_SEARCH) {
            self.library.query.clear();
            self.page = 0;
            self.show(context);
            return true;
        }
        if let Some(order) = Order::for_shelf(pile)
            .iter()
            .copied()
            .find(|order| action == action_id(order.name()))
        {
            if order != self.order(pile) {
                let key = if pile == Shelf::KoboReader {
                    self.library.kobo_order = Some(order);
                    KOBO_ORDER
                } else {
                    self.library.order = order;
                    ORDER
                };
                self.page = 0;
                context.store().save(key, order.name().as_bytes().to_vec());
            }
            self.show(context);
            return true;
        }
        // Back undoes the nearest thing first: the search, and only then
        // the shelf.
        if (action == action_id(BACK) || action == ActionId::BACK) && !self.library.query.is_empty()
        {
            self.library.query.clear();
            self.page = 0;
            self.show(context);
            return true;
        }
        false
    }

    /// Does what the reader left for Books to do about something it handled.
    fn after_reader(&mut self, context: &mut Context, outcome: Outcome) {
        match outcome {
            Outcome::Close => self.close_reader(context),
            Outcome::Light(level) => {
                context.device().set_frontlight(level);
                self.keep_position(context);
                self.show(context);
            }
            Outcome::Save => {
                self.show(context);
                self.keep_position(context);
            }
            Outcome::Elsewhere | Outcome::Repaint => self.show(context),
        }
    }

    /// The order a shelf was left in, from its record.
    fn order_loaded(&mut self, context: &mut Context, key: &str, result: StoreResult) {
        let pile = if key == KOBO_ORDER {
            Shelf::KoboReader
        } else {
            Shelf::Library
        };
        if let StoreResult::Loaded {
            value: Some(bytes), ..
        } = result
        {
            // A name this build does not know, from a later one or a
            // damaged value, leaves the shelf as it was.
            if let Some(order) = Order::for_shelf(pile)
                .iter()
                .copied()
                .find(|order| order.name().as_bytes() == bytes.as_slice())
            {
                if pile == Shelf::KoboReader {
                    // A late load must not undo a choice made on this visit.
                    self.library.kobo_order.get_or_insert(order);
                } else {
                    self.library.order = order;
                }
            }
        }
        if matches!(self.view, View::Home | View::Shelf(_)) {
            self.show(context);
        }
    }

    /// The Articles shelf's taps. Returns whether the action was one.
    fn article_action(&mut self, context: &mut Context, action: ActionId) -> bool {
        if self.view == View::Shelf(Shelf::Articles) && action == action_id("browser-help") {
            self.browser_help = !self.browser_help;
            self.show(context);
            return true;
        }
        if self.browser_help {
            self.browser_help = false;
            if action == ActionId::BACK || action == action_id(BACK) {
                self.show(context);
                return true;
            }
        }
        if self.magazine_action(context, action) {
            return true;
        }
        if action == action_id(SYNC) {
            self.sync(context, false);
            self.show(context);
            return true;
        }
        if action == action_id(ARCHIVED) {
            self.page = 0;
            self.view = View::Shelf(Shelf::Archive);
            self.show(context);
            return true;
        }
        let View::Shelf(pile) = self.view else {
            return false;
        };
        if !pile.lists_articles() {
            return false;
        }
        if action == ActionId::BACK || action == action_id(BACK) {
            // Articles is a place on the bar like Library, and not a shelf
            // inside it, so Back from it goes where the bar begins.
            if pile == Shelf::Articles && self.may_draw(context) {
                kobo_sdk::Place::Home.open(context);
                return true;
            }
            self.view = if pile == Shelf::Archive {
                View::Shelf(Shelf::Articles)
            } else {
                View::Home
            };
            self.page = 0;
            self.show(context);
            return true;
        }
        let members = self.members(pile);
        let row_named = |name: &str| {
            (0..members.len()).find(|row| action == action_id(&format!("{name}-{row}")))
        };
        if let Some(row) = row_named("article") {
            self.open_document(context, members[row]);
            return true;
        }
        false
    }

    fn on_listing(&mut self, context: &mut Context, entries: Vec<LibraryEntry>, truncated: bool) {
        self.library_failed = false;
        self.truncated = truncated;
        self.take_documents(entries.into_iter().filter_map(from_entry).collect());
        self.arrivals.listed = true;
        self.note_arrivals(context);
        if self.documents.iter().any(Document::in_ranges) {
            self.ask_about_ranges(context);
        }
        self.take_articles(truncated);
        // Before an article asked for by its notice is opened below, so a
        // newer copy just delivered opens on its first page.
        self.restart_renewed(context);
        self.want_articles();
        if let Some(id) = self.asked_to_open.take() {
            // An article opened from its notice closes onto its own shelf.
            if articles::is_article(&id) {
                self.view = View::Shelf(Shelf::Articles);
            }
            // Gone since it was announced: the shelf is the honest answer.
            if let Some(index) = self.documents.iter().position(|document| document.id == id) {
                self.open_document(context, index);
                return;
            }
        }
        if matches!(self.view, View::Home | View::Shelf(_)) {
            self.show(context);
        }
    }

    fn on_document(
        &mut self,
        context: &mut Context,
        id: &str,
        bytes: &[u8],
        progress: &mut dyn FnMut(Screen),
    ) {
        self.page_read(context, id, Some(bytes));
        if self.counted(context, id, Some(bytes)) {
            return;
        }
        if self.describing.as_deref() == Some(id) {
            self.describing = None;
            self.describe(context, id, bytes);
            if matches!(self.view, View::Home | View::Shelf(_))
                && self.wanted.iter().any(|next| self.on_panel.contains(next))
            {
                self.read_next(context);
                if self
                    .describing
                    .as_ref()
                    .is_some_and(|next| self.on_panel.contains(next))
                {
                    return;
                }
            }
        }
        if let View::Opening(index) = self.view {
            if let Some(document) = self.documents.get(index).cloned() {
                if document.id == id {
                    self.finish_open(context, index, &document, bytes, progress);
                    return;
                }
            }
        }
        if matches!(self.view, View::Home | View::Shelf(_)) {
            self.show(context);
        } else {
            self.read_next(context);
        }
    }

    /// The runtime would not hand over `id`, whole or in ranges.
    ///
    /// The refusal is matched to what it was for. A book can be on its way
    /// for its cover while another is being opened, and a refusal used to be
    /// taken for both: a cover that could not be read closed the book the
    /// owner had just tapped.
    fn on_document_refused(&mut self, context: &mut Context, id: &str) {
        self.page_read(context, id, None);
        if self.counted(context, id, None) {
            return;
        }
        if self.describing.as_deref() == Some(id) {
            self.describing = None;
            // Not read, and not worth asking about again on every repaint.
            let (bytes, listed) = self
                .documents
                .iter()
                .find(|document| document.id == id)
                .map_or((0, String::new()), |document| {
                    (document.bytes, document.listed.clone())
                });
            if let Some(kept) = self.articles.kept.get_mut(id) {
                // Not asked about again on every listing either.
                kept.described = true;
                self.articles.changed = true;
            }
            self.described.insert(
                id.to_owned(),
                Described {
                    bytes,
                    listed,
                    title: None,
                    author: None,
                    cover: Cover::Missing,
                },
            );
            self.record = Record::Changed;
        }
        if let View::Opening(index) = self.view {
            let opening = self
                .documents
                .get(index)
                .is_some_and(|document| document.id == id);
            if opening {
                self.book.close(context);
                self.open_title = None;
                self.view = View::Unreadable(index);
                self.show(context);
                return;
            }
        }
        // The page it was read for may be ready now, and has no article on
        // the panel until it is shown.
        let magazine = matches!(self.view, View::Shelf(pile) if self.shows_magazine(pile));
        if magazine
            || matches!(self.view, View::Home | View::Shelf(_)) && self.on_panel.contains(id)
        {
            self.show(context);
        } else {
            self.read_next(context);
        }
    }

    fn on_cover(&mut self, context: &mut Context, key: &str, result: StoreResult) {
        let Some(id) = self.loading.remove(key) else {
            return;
        };
        let thumb = match result {
            StoreResult::Loaded {
                value: Some(bytes), ..
            } => covers::from_png(&bytes, context.panel_shows_colour()),
            _ => None,
        };
        if let Some(thumb) = thumb {
            self.hold(&id, thumb);
        } else if let Some(known) = self.described.get_mut(&id) {
            // Gone from the store, or unreadable: read the book again.
            known.cover = Cover::Unkept;
        }
        if matches!(self.view, View::Home | View::Shelf(_))
            && self.on_panel.contains(&id)
            && !self.waiting_for_covers()
        {
            self.show(context);
        }
    }
}

/// What opens another app, or an app's page in the Store. The Store opens the
/// app itself where it is already installed.
fn goes_elsewhere(context: &mut Context, action: ActionId, tabs: LibraryTabs) -> bool {
    if action == action_id(AUDIOBOOKS) && tabs.audiobooks {
        tabs.open_audiobooks(context);
    } else if action == action_id(BROWSE) {
        context.launch_at("store", "app-browser");
    } else if action == action_id(kobo_sdk::places::SEND_GUIDE) {
        context.launch_at("settings", kobo_sdk::places::LIBRARY_SEND_GUIDE);
    } else if action == action_id(CLASSICS) {
        context.launch_at("store", "app-gutenbird");
    } else {
        return false;
    }
    true
}

impl Books {
    fn shelf_action(&mut self, context: &mut Context, action: ActionId) -> bool {
        if let Some(shelf) = Shelf::ALL
            .into_iter()
            .find(|shelf| action == action_id(shelf.name()))
        {
            self.page = 0;
            self.library.query.clear();
            self.library.menu = None;
            self.held = held::State::default();
            self.library.filter = Filter::All;
            // Keep the startup store queue free for reading positions and covers.
            if shelf == Shelf::KoboReader && self.library.kobo_order.is_none() {
                context.store().load(KOBO_ORDER);
            }
            self.view = View::Shelf(shelf);
            self.show(context);
            return true;
        }
        false
    }
}

impl KoboApp for Books {
    /// The owner tapped a notice announcing this document. Listed afresh
    /// first, because the document arrived after any listing Books holds.
    fn on_open_document(&mut self, context: &mut Context, id: String) {
        // A notice can arrive while another document is still on screen.
        // Save its position before replacing the library or the reading id.
        if self.pdf.is_some() || self.book.is_open() {
            self.leave_reader(context);
        }
        // Printed pages are not in the library the runtime lists. Their
        // notice names a file in the runtime's own folder, which the pile
        // reads through the shelf.
        // A notice tapped over Books itself leads back to what was there.
        self.sent = self.just_arrived;
        if let Some(file) = kobo_sdk::printed::file_of(&id) {
            self.printed.ask_for(context, file);
            return;
        }
        self.asked_to_open = Some(id);
        context.device().list_library();
    }

    /// Another application's way into one of Books' own places.
    fn on_open_place(&mut self, context: &mut Context, place: &str) {
        self.browser_help = false;
        if self.browse_prompt.ask(place) {
            self.show(context);
            return;
        }
        if self.pdf.is_some() || self.book.is_open() {
            self.leave_reader(context);
        }
        let pile = Shelf::ALL.into_iter().find(|pile| pile.name() == place);
        self.stop_fetching();
        let left = place.strip_prefix(LEFT_AT_HOME);
        if let Some(nth) = left.and_then(|nth| nth.parse().ok()) {
            self.sent = true;
            self.open_from_home(context, nth);
            return;
        }
        match pile {
            Some(pile) => self.on_action(context, action_id(pile.name())),
            None if place == printed::PILE => self.on_action(context, action_id(place)),
            // The laid out screens have no tabs, and show every book instead.
            None if place == LIBRARY && !self.may_draw(context) => {
                self.on_action(context, action_id(ALL_BOOKS));
            }
            None => self.go_home(context),
        }
    }

    /// The platform's own blue: this screen is Cobalt itself rather than an
    /// application running on it, and it wears the colour of the logo.
    fn accent(&self) -> Option<kobo_sdk::Accent> {
        Some(kobo_sdk::Accent::Cobalt)
    }

    fn on_start(&mut self, context: &mut Context) {
        context.store().load(READING);
        context.store().load(DESCRIBED);
        context.store().load(RECENT);
        context.store().load(articles::RECORD);
        // The hosts before the pairing, so they are in hand when it arrives
        // and the quiet check goes out.
        context.store().load(articles::HOSTS);
        context.store().load(articles::PAIRING);
        context.store().load(ORDER);
        context.store().load(magazine::KEY);
        context.store().load(days::KEY);
        self.printed.refresh(context);
        context.store().load(arrivals::SEEN);
        if self.documents.is_empty() {
            self.starting = true;
            context.device().list_library();
        }
        self.show(context);
    }

    fn on_load(&mut self, context: &mut Context, key: &str, result: StoreResult) {
        match key {
            READING => self.reading_loaded(context, result),
            magazine::KEY => self.magazine_loaded(context, &result),
            kobo_sdk::on_home::WORDS => {
                if let Some(id) = self.left_loaded(&result) {
                    self.asked_to_open = Some(id);
                    context.device().list_library();
                }
            }
            days::KEY => self.days_loaded(context, &result),
            kobo_reading_stats::KEY => self.card_loaded(context, result),
            key if covers::described_part(key).is_some() => {
                let index = covers::described_part(key).unwrap_or_default();
                if index != self.described_parts || self.record != Record::Unread {
                    return;
                }
                if let StoreResult::Loaded {
                    value: Some(bytes), ..
                } = result
                {
                    if !bytes.is_empty() {
                        self.described.extend(covers::decode_described(&bytes));
                        self.described_parts = index + 1;
                        // Parts are read one after another, and the first
                        // empty or missing one is the end.
                        if index + 1 < covers::DESCRIBED_PARTS {
                            context.store().load(covers::described_key(index + 1));
                            return;
                        }
                    }
                }
                self.record = Record::Kept;
                let documents = std::mem::take(&mut self.documents);
                self.take_documents(documents);
                if matches!(self.view, View::Home | View::Shelf(_)) {
                    self.show(context);
                }
            }
            ORDER | KOBO_ORDER => self.order_loaded(context, key, result),
            RECENT => self.recent_loaded(context, result),
            arrivals::SEEN => self.seen_loaded(context, result),
            key if articles::part_of(key).is_some() => {
                let index = articles::part_of(key).unwrap_or_default();
                if index != self.articles.parts_stored || self.articles.loaded {
                    return;
                }
                if let StoreResult::Loaded {
                    value: Some(bytes), ..
                } = result
                {
                    if !bytes.is_empty() {
                        self.articles.kept.extend(articles::decode(&bytes));
                        self.articles.parts_stored = index + 1;
                        // Parts are read one after another, and the first
                        // empty or missing one is the end.
                        if index + 1 < articles::PARTS {
                            context.store().load(articles::part_key(index + 1));
                            return;
                        }
                    }
                }
                self.articles.loaded = true;
                self.take_articles(self.truncated);
                self.restart_renewed(context);
                self.want_articles();
                if matches!(self.view, View::Home | View::Shelf(_)) {
                    self.show(context);
                }
            }
            articles::HOSTS => self.articles.hosts_loaded(result),
            articles::PAIRING => {
                if let StoreResult::Loaded {
                    value: Some(bytes), ..
                } = result
                {
                    self.articles.computer = articles::pairing(&bytes);
                }
                self.articles.know_hosts();
                // Opening Books asks the computer, without a word unless
                // something arrives.
                if self.articles.checked_at.is_none() {
                    self.sync(context, true);
                }
                if matches!(self.view, View::Home | View::Shelf(_)) {
                    self.show(context);
                }
            }
            _ => self.on_cover(context, key, result),
        }
    }

    /// A copy of the open book's notes is written to the shelf before it is
    /// offered to a computer, and the answers about that file are the
    /// reader's.
    fn on_shelf(&mut self, context: &mut Context, name: &str, result: StoreResult) {
        if self
            .stats_export
            .as_mut()
            .is_some_and(|copy| copy.on_shelf(context, name, &result))
        {
            if self.view == View::Share {
                self.show(context);
            }
            return;
        }
        let heard = self.printed.on_shelf(context, name, &result);
        if heard != printed::Heard::Elsewhere {
            self.after_printed(context, heard);
            self.show_once_started(context);
            return;
        }
        if self.book.shelved(context, name, &result) && matches!(self.view, View::Reading) {
            self.show(context);
        }
    }

    fn on_save(&mut self, context: &mut Context, key: &str, result: StoreResult) {
        if key == kobo_reading_stats::KEY {
            self.card_saved(&result);
            return;
        }
        if self
            .stats_export
            .as_mut()
            .is_some_and(|copy| copy.on_save(context, key, &result))
        {
            if self.view == View::Share {
                self.show(context);
            }
            return;
        }
        if self.book.saved(context, key, &result) {
            if matches!(self.view, View::Reading) {
                self.show(context);
            }
            return;
        }
        if key == READING {
            self.progress.saved(context, result);
            if matches!(self.view, View::Home | View::Shelf(_)) {
                self.show(context);
            }
            return;
        }
        if key.starts_with("cache.cover-") && !matches!(result, StoreResult::Saved { .. }) {
            // The cover did not fit. It is read from the book again next time.
            for known in self.described.values_mut() {
                if known.cover == Cover::Kept(key.to_owned()) {
                    known.cover = Cover::Unkept;
                    self.record = Record::Changed;
                }
            }
        }
    }

    /// Lists the card again when the shelf comes back into view, so a book
    /// copied on while Books was in the background is there without a
    /// restart.
    fn on_foreground(&mut self, context: &mut Context) {
        self.just_arrived = true;
        // The first Foreground follows Start, which already asked for the
        // card, printed pages and pairing. Even a quick trip away while the
        // scan is pending must still pick up deliveries on return.
        if !std::mem::take(&mut self.was_away) && self.starting {
            return;
        }
        if matches!(self.view, View::Home | View::Shelf(_)) {
            context.device().list_library();
        }
        // Pages may have been printed while Books was away.
        if matches!(self.view, View::Home | View::Shelf(_) | View::Printed) {
            self.printed.refresh(context);
        }
        // The pairing may have been written while Books was away, and the
        // computer may have something by now.
        context.store().load(articles::HOSTS);
        context.store().load(articles::PAIRING);
        let due = match (self.articles.checked_at, now_millis()) {
            (Some(then), Some(now)) => now.saturating_sub(then) >= QUIET_CHECK_EVERY_MS,
            _ => true,
        };
        if due {
            self.articles.checked_at = None;
        }
    }

    /// Keeps the place before the panel goes elsewhere, because an
    /// application in the background can be stopped without another word.
    fn on_background(&mut self, context: &mut Context) {
        self.was_away = true;
        self.browser_help = false;
        self.keep_position(context);
        self.note_reading(context);
        self.leave_for_home(context);
        if self.record == Record::Changed {
            self.save_described(context);
        }
        if self.articles.changed {
            self.save_articles(context);
        }
    }

    fn on_suspend(&mut self, context: &mut Context) {
        self.going_to_sleep = true;
        // A large book on its way for its cover comes in many pieces. It is
        // asked for again, from the start, once the reader is awake.
        if self.fetching.as_ref().is_some_and(|fetch| !fetch.opening) {
            self.fetching = None;
            if let Some(id) = self.describing.take() {
                self.wanted.push_front(id);
            }
        }
        self.keep_position(context);
        self.note_reading(context);
    }

    fn on_resume(&mut self, context: &mut Context) {
        self.going_to_sleep = false;
        self.read_next(context);
    }

    fn on_exit(&mut self, context: &mut Context) {
        self.keep_position(context);
        self.note_reading(context);
        self.leave_for_home(context);
        if self.record == Record::Changed {
            self.save_described(context);
        }
        if self.articles.changed {
            self.save_articles(context);
        }
    }

    /// Pick out the word and offer the reader's selection menu.
    fn on_text_hold(&mut self, context: &mut Context, action: ActionId, hit: kobo_sdk::TextHit) {
        if matches!(self.view, View::Reading) {
            if let Some(outcome) = self.book.hold(context, action, hit) {
                self.after_reader(context, outcome);
                return;
            }
        }
        self.on_action(context, action);
    }

    /// A finger held on a word and drawn on across the page highlights the
    /// words it was drawn over. The runtime washed them as the finger moved;
    /// the shared reader keeps them.
    fn on_text_sweep(
        &mut self,
        context: &mut Context,
        action: ActionId,
        sweep: kobo_sdk::TextSweep,
    ) {
        if matches!(self.view, View::Reading) {
            if let Some(outcome) = self.book.sweep(context, action, sweep) {
                self.after_reader(context, outcome);
                return;
            }
        }
        // Not the page it was drawn on any more: draw what is up now, which
        // takes the wash off.
        self.show(context);
    }

    fn on_action(&mut self, context: &mut Context, action: ActionId) {
        if let Some(get) = self.browse_prompt.answer(action) {
            self.show(context);
            if get {
                context.launch_at("store", kobo_sdk::places::GET_BROWSER);
            }
            return;
        }
        self.just_arrived = false;
        if matches!(self.view, View::Home | View::Shelf(_) | View::Stats) {
            self.sent = false;
        }
        if self.pages.adding {
            self.pages.adding = false;
            self.show(context);
            if action != action_id(CLASSICS) && action != action_id(kobo_sdk::places::SEND_GUIDE) {
                return;
            }
        }
        if goes_elsewhere(context, action, self.tabs(context)) {
            return;
        }
        if self.place_action(context, action)
            || self.stats_action(context, action)
            || self.read_action(context, action)
            || self.printed_action(context, action)
            || self.held_action(context, action)
            || self.article_action(context, action)
            || self.library_action(context, action)
            || self.shelf_action(context, action)
        {
            return;
        }
        if action == action_id(RELIST) {
            self.library_failed = false;
            context.device().list_library();
            return;
        }
        if action == action_id(RETRY_SAVE) {
            self.progress.retry(context);
            self.show(context);
            return;
        }
        if action == action_id(CONTINUE) {
            if let Some(index) = self.current() {
                self.open_document(context, index);
            }
            return;
        }
        if let View::Unreadable(index) = self.view {
            if action == action_id(OPEN_AGAIN) {
                self.view = self.came_from;
                self.open_document(context, index);
                return;
            }
        }
        // Giving up on a large book returns to where it was tapped, as Back
        // from the book itself would have.
        let opening_shown =
            matches!(self.view, View::Opening(index) if self.opening_is_shown(index));
        let giving_up = opening_shown
            && (action == action_id(CANCEL_OPEN)
                || action == action_id(BACK)
                || action == ActionId::BACK);
        if giving_up {
            self.stop_fetching();
            self.view = self.came_from;
            self.back_to_sender(context);
            return;
        }
        if action == action_id(BACK) || action == ActionId::BACK {
            // The library drawn as covers is where Books starts, so Back from
            // what was looked for in it takes away the looking.
            if matches!(self.view, View::Shelf(pile) if self.draws_shelf(context, pile)) {
                self.go_home(context);
                return;
            }
            self.view = match self.view {
                View::Unreadable(_) | View::Stats => self.came_from,
                _ => View::Home,
            };
            self.back_to_sender(context);
            return;
        }
        if let View::Shelf(shelf) = self.view {
            if action == action_id(NEXT) || action == action_id(PREVIOUS) {
                let count = self.standing_on(shelf).len();
                let pages = self.pages(context, shelf, count).len().max(1);
                self.page = if action == action_id(NEXT) {
                    (self.page + 1).min(pages - 1)
                } else {
                    self.page.saturating_sub(1)
                };
                self.show(context);
                return;
            }
        }
        if let Some(index) =
            (0..self.documents.len()).find(|index| action == action_id(&format!("book-{index}")))
        {
            self.open_document(context, index);
        }
    }

    fn on_held(&mut self, context: &mut Context, orientation: Option<kobo_sdk::Orientation>) {
        if self
            .pdf
            .as_mut()
            .is_some_and(|pdf| pdf.held(context, orientation))
        {
            self.keep_position(context);
            self.show(context);
        }
    }

    fn on_task(&mut self, context: &mut Context, task: TaskId, outcome: TaskOutcome) {
        if let Some(paint) = self
            .pdf
            .as_mut()
            .and_then(|pdf| pdf.woke(context, task, &outcome))
        {
            if paint {
                self.keep_position(context);
                self.show(context);
            }
            return;
        }
        if self.printed.woke(context, task, &outcome) {
            return;
        }
        if let Some((syncing, quiet)) = self.articles.syncing {
            if syncing == task {
                self.articles.syncing = None;
                match &outcome {
                    // A computer not at this host may be at the other one,
                    // asked at once in the same voice.
                    TaskOutcome::Failed(error) if self.articles.hosts.failed(*error) => {
                        self.sync(context, quiet);
                        return;
                    }
                    TaskOutcome::Completed(_) => {
                        if let Some(record) = self.articles.hosts.answered() {
                            self.articles.hosts_record = Some(record.clone().into_bytes());
                            context.store().save(articles::HOSTS, record);
                        }
                    }
                    _ => {}
                }
                self.synced(context, quiet, outcome);
                return;
            }
        }
        match self.book.woke(context, task, &outcome) {
            Step::Repaint => self.show(context),
            // A failed decode may finish quietly. Never strand the reader
            // on the opening screen when no further work is scheduled.
            Step::Quiet
                if self.view == View::Reading
                    && self.opening_header.is_some()
                    && !self.book.preparing_cover() =>
            {
                self.show(context);
            }
            Step::Quiet | Step::Elsewhere => {}
        }
    }

    fn on_device_result(
        &mut self,
        context: &mut Context,
        request: DeviceRequest,
        result: DeviceResult,
    ) {
        self.on_device_result_with_progress(context, request, result, &mut |_| {});
    }

    fn on_device_result_with_progress(
        &mut self,
        context: &mut Context,
        request: DeviceRequest,
        result: DeviceResult,
        progress: &mut dyn FnMut(Screen),
    ) {
        if request == DeviceRequest::ReadFrontlight {
            if let DeviceResult::Frontlight { percent } = result {
                if self.book.took_light(percent) {
                    self.show(context);
                }
            }
            return;
        }
        if let DeviceRequest::LookupWord { .. } = request {
            if self.book.took_definition(&request, &result) && matches!(self.view, View::Reading) {
                self.show(context);
            }
            return;
        }
        if request == DeviceRequest::ListLibrary {
            match result {
                DeviceResult::Library { entries, truncated } => {
                    self.on_listing(context, entries, truncated);
                }
                DeviceResult::Denied(_) | DeviceResult::Failed(_) => {
                    self.library_failed = true;
                    if matches!(self.view, View::Home | View::Shelf(_)) {
                        self.show(context);
                    }
                }
                _ => {}
            }
            return;
        }
        if let DeviceRequest::RemoveDocument { id } = request {
            self.removed(context, &id, &result);
            return;
        }
        if request == DeviceRequest::ReadIdentity {
            self.on_identity(context, &result);
            return;
        }
        if let DeviceRequest::ReadLibraryRange { .. } = request {
            self.on_range(context, &request, &result, progress);
            return;
        }
        if let DeviceRequest::ReadLibrary { id: asked } = request {
            match result {
                DeviceResult::LibraryDocument { id, bytes } => {
                    self.on_document(context, &id, &bytes, progress);
                }
                DeviceResult::Denied(_) | DeviceResult::Failed(_) => {
                    self.on_document_refused(context, &asked);
                }
                _ => {}
            }
        }
    }

    fn on_page_turn(&mut self, context: &mut Context, forward: bool) {
        if self.view == View::PrintedPage {
            if self.printed.turn(context, forward) {
                self.show(context);
            }
            return;
        }
        if matches!(self.view, View::Reading) {
            let action = if forward {
                kobo_read::action::FORWARD
            } else {
                kobo_read::action::BACK
            };
            let _ = self.read_action(context, action_id(action));
        }
    }
}

fn books_word(count: usize) -> String {
    if count == 1 {
        "1 book".to_owned()
    } else {
        format!("{count} books")
    }
}

/// What the Articles pile says under its name: how many are unread, or how
/// many there are once all are read.
fn articles_word(members: &[usize], unread: impl Fn(usize) -> bool) -> String {
    let waiting = members.iter().filter(|&&index| unread(index)).count();
    match (members.len(), waiting) {
        (0, _) => "No articles".to_owned(),
        (_, 0) if members.len() == 1 => "1 article".to_owned(),
        (count, 0) => format!("{count} articles"),
        (_, waiting) => format!("{waiting} unread"),
    }
}

fn clock_now() -> Option<kobo_sdk::clock::Snapshot> {
    kobo_sdk::clock::SystemClock::reader().now().ok()
}

fn now_millis() -> Option<u64> {
    kobo_sdk::clock::SystemClock::reader()
        .now()
        .ok()
        .map(|now| now.unix_millis)
}

/// A name as a search compares it: in lower case and without its accents.
///
/// The reader's keyboard types plain letters far more easily than marked
/// ones, and nobody searching for Bronte should have to find the diaeresis
/// first. Covers the Latin letters European names are written in, as a
/// table, because that is what a title on this shelf and a query from that
/// keyboard are made of. A name in another script is compared as it is,
/// which is still an exact match. Marks written as separate characters
/// after their letter, as some files carry them, are dropped.
fn folded(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for letter in text.chars().flat_map(char::to_lowercase) {
        let plain = match letter {
            '\u{0300}'..='\u{036f}' => "",
            'à'..='å' | 'ā' | 'ă' | 'ą' => "a",
            'ç' | 'ć' | 'ĉ' | 'ċ' | 'č' => "c",
            'ď' | 'đ' | 'ð' => "d",
            'è'..='ë' | 'ē' | 'ĕ' | 'ė' | 'ę' | 'ě' => "e",
            'ĝ' | 'ğ' | 'ġ' | 'ģ' => "g",
            'ĥ' | 'ħ' => "h",
            'ì'..='ï' | 'ĩ' | 'ī' | 'ĭ' | 'į' | 'ı' => "i",
            'ĵ' => "j",
            'ķ' => "k",
            'ĺ' | 'ļ' | 'ľ' | 'ŀ' | 'ł' => "l",
            'ñ' | 'ń' | 'ņ' | 'ň' => "n",
            'ò'..='ö' | 'ø' | 'ō' | 'ŏ' | 'ő' => "o",
            'ŕ' | 'ŗ' | 'ř' => "r",
            'ś' | 'ŝ' | 'ş' | 'š' => "s",
            'ţ' | 'ť' | 'ŧ' => "t",
            'ù'..='ü' | 'ũ' | 'ū' | 'ŭ' | 'ů' | 'ű' | 'ų' => "u",
            'ŵ' => "w",
            'ý' | 'ÿ' | 'ŷ' => "y",
            'ź' | 'ż' | 'ž' => "z",
            'ß' => "ss",
            'æ' => "ae",
            'œ' => "oe",
            'þ' => "th",
            other => {
                out.push(other);
                continue;
            }
        };
        out.push_str(plain);
    }
    out
}

/// A count as it is written for a person: 2,000 rather than 2000.
/// Today on the reader's own calendar, in days since 1970.
fn today() -> Option<i64> {
    kobo_sdk::clock::SystemClock::reader()
        .now()
        .ok()
        .and_then(kobo_sdk::clock::Snapshot::local_day)
}

fn megabytes(bytes: u32) -> String {
    format!("{:.1} MB", f64::from(bytes) / (1024.0 * 1024.0))
}

/// The record a book's place is kept under.
///
/// The shared record names an article by the SHA-256 of something that
/// identifies it, and only that, so a library path never reaches the file.
/// The prefix keeps a book from ever sharing a record with anything else
/// that might one day be kept in the same file.
/// A book's name as the shelf can draw it.
///
/// Titles and authors come from whoever made the file, in whatever script
/// they wrote in. A letter no installed face carries is put as a box, the way
/// the page draws it, rather than refusing the shelf that lists the book.
fn drawable(text: &str) -> String {
    kobo_sdk::drawable(text).into_owned()
}

fn position_id(document: &str) -> String {
    kobo_bookview::positions::identity(&format!("books:{document}"))
}

fn from_entry(entry: LibraryEntry) -> Option<Document> {
    let kind = match entry.kind {
        1 => Kind::Epub,
        2 => Kind::Markdown,
        3 => Kind::Html,
        4 => Kind::Text,
        5 => Kind::Pdf,
        6 => Kind::Kepub,
        _ => return None,
    };
    Some(Document {
        id: entry.id,
        preview: entry.title.clone(),
        listed: entry.title.clone(),
        title: kobo_ui::on_home::readable_title(&drawable(&entry.title)),
        author: None,
        kind,
        on_card: entry.on_card,
        bytes: entry.bytes,
        body: None,
    })
}

fn fixture_bytes(document: &Document, body: &str) -> Vec<u8> {
    match document.kind {
        Kind::Epub => kobo_doc::epub::write(
            &document.title,
            Some("A. Mariner"),
            &[kobo_doc::epub::Chapter {
                title: "Leaving harbour".to_owned(),
                body: body.to_owned(),
            }],
        )
        .unwrap_or_default(),
        // Neither is handed to a reader, so neither needs bytes.
        Kind::Pdf | Kind::Kepub => Vec::new(),
        Kind::Markdown | Kind::Html | Kind::Text => body.as_bytes().to_vec(),
    }
}

fn tile_pixels(context: &Context) -> (u32, u32) {
    let (width, height) = context.metrics().tile_body(TileShape::Portrait);
    (
        u32::try_from(width.max(1)).unwrap_or(1),
        u32::try_from(height.max(1)).unwrap_or(1),
    )
}

fn main() -> ExitCode {
    // Books in any language, cut into pages by the letters the runtime draws.
    kobo_text::enable_every_script();
    match kobo_sdk::run("books", Books::default()) {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("books: {error}");
            ExitCode::FAILURE
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{
        articles, covers, fixtures, magazine, Books, Document, Kind, Shelf, View, CONTINUE,
        DESCRIBED, READING, RECENT, SHELF_PAGE,
    };
    use kobo_sdk::prelude::*;
    use kobo_sdk::{
        document_preview, DeviceResult, LibraryEntry, StoreRequest, StoreResult, TaskId,
        TaskOutcome, CLARA_BW_METRICS,
    };
    use kobo_ui::{Chrome, LayoutKind, Tile, TileShape};

    fn has_link(screen: &Screen, name: &str) -> bool {
        screen.nodes.iter().any(|node| {
            matches!(node, kobo_ui::Node::Picture { links, .. }
                if links.iter().any(|link| link.action == action_id(name)))
        })
    }

    #[test]
    fn the_library_tab_keeps_empty_and_failed_listings_distinct() {
        for failed in [false, true] {
            for audio in [false, true] {
                let mut books = Books::empty();
                books.pages.drawn_in_tests = true;
                let mut runner = AppRunner::new(books).playing_audio(audio);
                runner.start();
                answer_start(&mut runner, None, None, None);
                let initial = shown(if failed {
                    runner.device_result(DeviceResult::Failed(DeviceError::Backend))
                } else {
                    nothing_listed(&mut runner)
                });
                runner.forget_displayed();
                let screen = shown(runner.open_document("place:shelf-library".into()));
                assert_eq!(screen, initial);
                assert!(screen.nav_bar.is_some());
                assert_eq!(has_link(&screen, super::RELIST), failed);
                assert_eq!(has_link(&screen, super::CLASSICS), !failed);
                assert_eq!(has_link(&screen, super::AUDIOBOOKS), audio);
                if failed {
                    assert!(runner
                        .action(action_id(super::RELIST))
                        .iter()
                        .any(|c| matches!(c, Command::Device(DeviceRequest::ListLibrary))));
                }
            }
        }
    }

    #[test]
    fn the_laid_out_library_respects_sound_support_and_keeps_the_bar() {
        for audio in [false, true] {
            let mut runner = AppRunner::new(Books::seeded()).playing_audio(audio);
            runner.start();
            let screen = shown(runner.open_document("place:shelf-library".into()));
            assert!(screen.nav_bar.is_some());
            assert_eq!(
                screen
                    .top_bar
                    .expect("Library")
                    .actions
                    .iter()
                    .any(|a| a.action == action_id(super::AUDIOBOOKS)),
                audio
            );
        }
    }

    #[test]
    fn recent_searches_all_books_and_dismissing_browse_keeps_recent() {
        let mut books = Books::seeded();
        books.pages.drawn_in_tests = true;
        books.recent = vec![super::Recent {
            id: books.documents[0].id.clone(),
            page: 1,
            pages: 10,
        }];
        books.view = View::Shelf(Shelf::Recent);
        let mut runner = AppRunner::new(books);
        let start = runner.start();
        let screen = turn_the_pages(&mut runner, start, true);
        assert!(has_link(&screen, super::SEARCH));
        let question = shown(runner.open_document("place:ask-browser".into()));
        assert!(question.overlay.is_some());
        assert_eq!(question.nodes, screen.nodes);
        assert_eq!(shown(runner.action(action_id("browse-later"))), screen);
        runner.action(action_id(super::SEARCH));
        assert!(runner.app().library.search.is_open());
        runner.type_text("River");
        assert_eq!(runner.app().view, View::Shelf(Shelf::Library));
        assert_eq!(runner.app().library.query, "River");
    }

    #[test]
    fn library_opens_on_what_was_read_last_and_on_every_book_before_that() {
        for read in [false, true] {
            let mut books = Books::seeded();
            books.pages.drawn_in_tests = true;
            if read {
                books.recent = vec![super::Recent {
                    id: books.documents[0].id.clone(),
                    page: 1,
                    pages: 10,
                }];
            }
            let mut runner = AppRunner::new(books);
            runner.start();
            let first = if read { Shelf::Recent } else { Shelf::Library };
            runner.open_document("place:shelf-library".into());
            assert_eq!(runner.app().view, View::Shelf(first));
            // The tab of every book is a page of its own from everywhere.
            runner.open_document("place:shelf-books".into());
            assert_eq!(runner.app().view, View::Shelf(Shelf::Library));
            runner.action(ActionId::BACK);
            assert_eq!(runner.app().view, View::Shelf(first));
        }
    }

    #[test]
    fn archived_articles_only_offer_the_views_they_support() {
        let mut books = with_articles();
        books.pages.drawn_in_tests = true;
        books.view = View::Shelf(Shelf::Archive);
        books
            .articles
            .kept
            .get_mut("0/Articles/old.epub")
            .unwrap()
            .archived = true;
        let mut runner = AppRunner::new(books);
        let start = runner.start();
        let screen = turn_the_pages(&mut runner, start, true);
        assert!(!has_link(&screen, magazine::PAGES));
        assert!(has_link(&screen, super::SYNC));
    }

    fn shown(commands: Vec<Command>) -> Screen {
        commands
            .into_iter()
            .rev()
            .find_map(|command| match command {
                Command::SetScreen(screen) => Some(screen),
                _ => None,
            })
            .expect("a screen")
    }

    fn words(screen: &Screen) -> String {
        let layout = screen.layout_with(&CLARA_BW_METRICS, &Chrome::with_back(true));
        layout
            .nodes
            .iter()
            .flat_map(|node| &node.text_lines)
            .cloned()
            .collect::<Vec<_>>()
            .join(" ")
    }

    fn portrait_tiles(screen: &Screen) -> Vec<Tile> {
        screen
            .nodes
            .iter()
            .find_map(|node| match node {
                Node::TileGrid {
                    shape: TileShape::Portrait,
                    tiles,
                    ..
                } => Some(tiles.clone()),
                _ => None,
            })
            .unwrap_or_default()
    }

    fn open(runner: &mut AppRunner<Books>, kind: Kind) -> Screen {
        let index = runner
            .app()
            .documents
            .iter()
            .position(|document| document.kind == kind)
            .expect("a document of that kind");
        shown(runner.action(action_id(&format!("book-{index}"))))
    }

    fn entry(id: &str, title: &str, kind: u8, bytes: u32, on_card: bool) -> LibraryEntry {
        LibraryEntry {
            id: id.to_owned(),
            title: title.to_owned(),
            kind,
            bytes,
            on_card,
        }
    }

    /// A plain text book long enough to turn several pages.
    fn long_book() -> Document {
        let body = (1..=400)
            .map(|line| format!("Line {line} of a letter that runs on for page after page."))
            .collect::<Vec<_>>()
            .join("\n\n");
        Document {
            id: "0/long-letter.txt".to_owned(),
            title: "A Long Letter".to_owned(),
            listed: "A Long Letter".to_owned(),
            author: None,
            kind: Kind::Text,
            preview: "Line 1".to_owned(),
            on_card: true,
            bytes: 0,
            body: Some(body),
        }
    }

    /// Answers the records Books asks for as it starts, in the order it
    /// asks: the store answers in order, whatever key a result names.
    fn answer_start(
        runner: &mut AppRunner<Books>,
        reading: Option<Vec<u8>>,
        described: Option<Vec<u8>>,
        recent: Option<Vec<u8>>,
    ) -> Vec<Command> {
        // Not an answer to a load, so Books concludes nothing about which
        // books are new and writes nothing about it: the tests that start
        // this way are about something else.
        answer_start_seen(
            runner,
            reading,
            described,
            recent,
            StoreResult::Keys(Vec::new()),
        )
    }

    /// The last thing Books asks as it starts, left without an answer. See
    /// [`answer_start`].
    fn seen_left_unread(runner: &mut AppRunner<Books>) -> Vec<Command> {
        runner.store_result(StoreResult::Keys(Vec::new()))
    }

    /// [`answer_start`], with the store's answer about the books seen before.
    fn answer_start_seen(
        runner: &mut AppRunner<Books>,
        reading: Option<Vec<u8>>,
        described: Option<Vec<u8>>,
        recent: Option<Vec<u8>>,
        seen: StoreResult,
    ) -> Vec<Command> {
        let mut commands = Vec::new();
        // A record that was kept is followed by a question about its next
        // part, which Books asks on reading the first and so is answered
        // after everything it asked as it started.
        let more = described.as_ref().is_some_and(|record| !record.is_empty());
        for (key, value) in [
            (READING, reading),
            (DESCRIBED, described),
            (RECENT, recent),
            (articles::RECORD, None),
            (articles::HOSTS, None),
            (articles::PAIRING, None),
            (super::ORDER, None),
            (magazine::KEY, None),
            (super::days::KEY, None),
        ] {
            commands.extend(runner.store_result(StoreResult::Loaded {
                key: key.into(),
                value,
            }));
        }
        commands.extend(nothing_printed(runner));
        commands.extend(runner.store_result(seen));
        if more {
            commands.extend(runner.store_result(StoreResult::Loaded {
                key: covers::described_key(1),
                value: None,
            }));
        }
        commands
    }

    /// Answers the list of printed documents Books reads as it starts, last
    /// of what it asks the store: an empty list, as on a reader nothing has
    /// been printed to.
    fn nothing_printed(runner: &mut AppRunner<Books>) -> Vec<Command> {
        runner.store_result(StoreResult::ShelfRead {
            name: "printed.index".to_owned(),
            offset: 0,
            bytes: Vec::new(),
            size: 0,
        })
    }

    /// The card listed with nothing on it.
    fn nothing_listed(runner: &mut AppRunner<Books>) -> Vec<Command> {
        runner.device_result(DeviceResult::Library {
            entries: Vec::new(),
            truncated: false,
        })
    }

    /// Books started fresh, with its saved records handed back the way the
    /// store hands them back after a restart.
    fn started_with(record: Option<Vec<u8>>, recent: Option<Vec<u8>>) -> AppRunner<Books> {
        let mut books = Books::empty();
        books.take_documents(vec![long_book()]);
        let mut runner = AppRunner::new(books);
        runner.start();
        answer_start(&mut runner, record, None, recent);
        runner
    }

    fn saved(commands: &[Command], wanted: &str) -> Option<Vec<u8>> {
        commands.iter().find_map(|command| match command {
            Command::Store(StoreRequest::Save { key, value }) if key == wanted => {
                Some(value.clone())
            }
            _ => None,
        })
    }

    /// An EPUB whose package names a cover picture, as Standard Ebooks and
    /// most publishers write one.
    fn a_book_with_a_cover() -> Vec<u8> {
        a_book_with_a_cover_and(0)
    }

    /// The same book carrying `padding` bytes nothing in it refers to, so it
    /// takes several ranges to arrive without taking any longer to parse.
    fn a_book_with_a_cover_and(padding: usize) -> Vec<u8> {
        let cover = kobo_image::encode_png_rgb(200, 300, &[160, 40, 90].repeat(200 * 300))
            .expect("a cover picture");
        let members = [
            ("mimetype", b"application/epub+zip".to_vec()),
            (
                "META-INF/container.xml",
                br#"<container><rootfiles><rootfile full-path="OEBPS/book.opf"/></rootfiles></container>"#
                    .to_vec(),
            ),
            (
                "OEBPS/book.opf",
                br#"<package version="3.0"><metadata>
                    <dc:title>The Open Sea</dc:title><dc:creator>A. Mariner</dc:creator>
                  </metadata><manifest>
                    <item id="one" href="one.xhtml" media-type="application/xhtml+xml"/>
                    <item id="art" href="cover.png" media-type="image/png" properties="cover-image"/>
                  </manifest><spine><itemref idref="one"/></spine></package>"#
                    .to_vec(),
            ),
            ("OEBPS/one.xhtml", b"<p>The tide was turning.</p>".to_vec()),
            ("OEBPS/cover.png", cover),
        ];
        let mut members: Vec<(String, Vec<u8>)> = members
            .into_iter()
            .map(|(name, bytes)| (name.to_owned(), bytes))
            .collect();
        if padding > 0 {
            members.push(("OEBPS/plates.bin".to_owned(), vec![0x55; padding]));
        }
        kobo_doc::zip::stored(&members).expect("a book")
    }

    const ATLAS: &str = "0/Atlas of the Coast.epub";
    /// What the listing says the large book weighs: more than one answer
    /// carries. The file the tests serve is smaller, which a listing older
    /// than the file can be, and keeps them quick.
    const LISTED_LARGE: u32 = 6 * 1024 * 1024;

    /// Tells Books it is under the runtime it shipped with, and returns what
    /// it did about it.
    fn runner_identity(runner: &mut AppRunner<Books>) -> Vec<Command> {
        runner.device_result(this_runtime())
    }

    fn runtime(version: &str) -> DeviceResult {
        DeviceResult::Identity(kobo_sdk::DeviceIdentity {
            runtime_version: version.to_owned(),
            ..kobo_sdk::DeviceIdentity::default()
        })
    }

    fn this_runtime() -> DeviceResult {
        runtime(env!("CARGO_PKG_VERSION"))
    }

    fn requests(commands: &[Command]) -> Vec<DeviceRequest> {
        commands
            .iter()
            .filter_map(|command| match command {
                Command::Device(request) => Some(request.clone()),
                _ => None,
            })
            .collect()
    }

    fn ranges_asked(commands: &[Command]) -> Vec<u32> {
        requests(commands)
            .iter()
            .filter_map(|request| match request {
                DeviceRequest::ReadLibraryRange { offset, .. } => Some(*offset),
                _ => None,
            })
            .collect()
    }

    /// Answers every device request in `commands`, and every request those
    /// answers lead to, in the order they were made: ranges from `card`,
    /// which is asked for the file and its stamp each time so a test can
    /// change the file part-way, and the light a book asks about when it
    /// opens. Returns everything Books did along the way.
    fn serve(
        runner: &mut AppRunner<Books>,
        commands: Vec<Command>,
        card: &mut dyn FnMut(&DeviceRequest) -> DeviceResult,
    ) -> Vec<Command> {
        let mut seen = Vec::new();
        let mut waiting: std::collections::VecDeque<Command> = commands.into();
        let mut answered = 0;
        while let Some(command) = waiting.pop_front() {
            if let Command::Device(request) = &command {
                answered += 1;
                assert!(answered < 2_000, "Books never stopped asking");
                let result = match request {
                    DeviceRequest::ReadLibraryRange { .. } => card(request),
                    DeviceRequest::ReadFrontlight | DeviceRequest::SetFrontlight { .. } => {
                        DeviceResult::Frontlight { percent: 20 }
                    }
                    other => panic!("a request the test has no answer for: {other:?}"),
                };
                waiting.extend(runner.device_result(result));
            }
            seen.push(command);
        }
        seen
    }

    /// Books started on a card holding one large book, with the records it
    /// keeps answered and the listing in, up to the point where it has asked
    /// the runtime which release it is.
    fn started_with_a_large_book() -> (AppRunner<Books>, Vec<Command>) {
        let mut runner = AppRunner::new(Books::empty());
        runner.start();
        answer_start(&mut runner, None, None, None);
        let commands = runner.device_result(DeviceResult::Library {
            entries: vec![entry(ATLAS, "atlas", 1, LISTED_LARGE, true)],
            truncated: false,
        });
        (runner, commands)
    }

    #[test]
    fn the_first_screen_fits_a_clara() {
        let mut runner = AppRunner::new(Books::seeded());
        let screen = shown(runner.start());
        assert!(screen.validate(&CLARA_BW_METRICS).is_empty());
    }

    #[test]
    fn an_empty_library_says_so() {
        let mut runner = AppRunner::new(Books::empty());
        runner.start();
        answer_start(&mut runner, None, None, None);
        let screen = shown(nothing_listed(&mut runner));
        let text = words(&screen);
        assert!(
            text.contains("No books yet"),
            "an empty library did not say it was empty: {text}"
        );
        assert!(
            portrait_tiles(&screen).is_empty(),
            "an empty library still drew a shelf"
        );
    }

    #[test]
    fn a_card_listing_puts_each_title_on_the_shelf_it_opens_from() {
        let mut runner = AppRunner::new(Books::empty());
        runner.start();
        answer_start(&mut runner, None, None, None);
        let home = shown(runner.device_result(DeviceResult::Library {
            entries: vec![
                entry("n/uuid-piranesi", "Piranesi", 1, 0, false),
                entry("0/notes.md", "Notes on a Rainy Afternoon", 2, 80, true),
            ],
            truncated: false,
        }));
        let text = words(&home);
        assert!(text.contains("Notes on a Rainy Afternoon"), "{text}");
        assert!(text.contains("Kobo reader"), "{text}");
        assert!(
            !text.contains("The Open Sea"),
            "the fixture shelf came back instead of the card"
        );
        let elsewhere = words(&shown(runner.action(action_id("shelf-kobo-reader"))));
        assert!(elsewhere.contains("Piranesi"), "{elsewhere}");
        assert!(elsewhere.contains("Not downloaded"), "{elsewhere}");
    }

    #[test]
    fn a_store_title_that_is_not_on_the_card_says_so() {
        let mut runner = AppRunner::new(Books::empty());
        runner.start();
        runner.device_result(DeviceResult::Library {
            entries: vec![entry("n/uuid-piranesi", "Piranesi", 1, 0, false)],
            truncated: false,
        });
        let screen = shown(runner.action(action_id("book-0")));
        let text = words(&screen);
        assert!(
            text.contains("not downloaded yet") && text.contains("Kobo reader"),
            "opening an undownloaded title did not say why: {text}"
        );
        assert!(
            matches!(runner.app().view, View::Unreadable(_)),
            "an undownloaded title was opened as if the file were here"
        );
    }

    #[test]
    fn the_library_shelf_is_portrait_covers_of_what_opens_here() {
        let mut runner = AppRunner::new(Books::seeded());
        runner.start();
        let screen = shown(runner.action(action_id("shelf-books")));
        let tiles = portrait_tiles(&screen);
        let here = fixtures()
            .iter()
            .filter(|document| document.belongs_here())
            .count();
        assert_eq!(tiles.len(), here.min(SHELF_PAGE));
        assert!(
            tiles.iter().all(|tile| tile.picture.is_some()),
            "a document was left on a generic glyph"
        );
        let text = words(&screen);
        assert!(text.contains("The Open Sea"), "{text}");
        assert!(text.contains("Notes on a Rainy Afternoon"), "{text}");
        assert!(text.contains("Timetable"), "{text}");
    }

    #[test]
    fn a_generated_jacket_keeps_its_paper_when_the_book_supplies_its_title() {
        let mut books = Books::empty();
        let mut doc = fixtures()
            .into_iter()
            .find(|doc| doc.kind == Kind::Epub)
            .unwrap();
        let first = books.lettered(&doc, 240, 360, true);
        doc.title = "River".into();
        let second = books.lettered(&doc, 240, 360, true);
        assert_ne!(first.grey, second.grey);
        for thumb in [first, second] {
            let rgb = thumb.colour.unwrap();
            assert_eq!(&rgb[..3], &covers::paper(&doc.id));
            assert!(rgb.chunks_exact(3).any(|pixel| pixel == [0; 3]));
        }
        let mono = books.lettered(&doc, 240, 360, false);
        assert!(mono.colour.is_none());
        assert_eq!(
            mono.grey,
            kobo_sdk::typographic_cover(&doc.title, doc.author.as_deref(), 240, 360)
        );
    }

    #[test]
    fn a_coverless_tile_is_the_first_lines_not_a_glyph() {
        let notes = fixtures()
            .into_iter()
            .find(|document| document.kind == Kind::Markdown)
            .expect("a markdown document");
        let grey = document_preview(&notes.preview, notes.kind.badge(), 180, 280);
        assert!(
            grey.iter().any(|pixel| *pixel < 40),
            "the first lines left no ink"
        );
        assert!(
            notes.preview.contains("The rain started"),
            "the preview was not the document"
        );
        assert_eq!(notes.kind.badge(), "md");
    }

    #[test]
    fn cached_covers_arrive_as_one_screen_and_survive_a_return_to_home() {
        let mut described = std::collections::BTreeMap::new();
        let mut entries = Vec::new();
        for name in ["Alpha", "Beta", "Gamma", "Delta"] {
            let id = format!("0/{name}.epub");
            entries.push(entry(&id, name, 1, 4096, true));
            described.insert(
                id.clone(),
                covers::Described {
                    bytes: 4096,
                    listed: name.to_owned(),
                    title: Some(name.to_owned()),
                    author: None,
                    cover: covers::Cover::Kept(covers::key(&id, 4096, name)),
                },
            );
        }
        let mut runner = AppRunner::new(Books::empty());
        runner.start();
        answer_start(
            &mut runner,
            None,
            covers::encode_described(&described, kobo_sdk::MAX_STORE_VALUE)
                .map(|mut parts| parts.remove(0)),
            None,
        );
        let commands = runner.device_result(DeviceResult::Library {
            entries,
            truncated: false,
        });
        let asked: Vec<_> = commands
            .iter()
            .filter_map(|cmd| match cmd {
                Command::Store(StoreRequest::Load { key }) if key.contains("cover-") => {
                    Some(key.clone())
                }
                _ => None,
            })
            .collect();
        assert!(asked.len() >= 2);
        let screens = |commands: &[Command]| {
            commands
                .iter()
                .filter(|c| matches!(c, Command::SetScreen(_)))
                .count()
        };
        assert_eq!(screens(&commands), 0);
        let png = covers::to_png(&covers::board("Alpha")).unwrap();
        for (idx, key) in asked.iter().rev().enumerate() {
            let result = runner.store_result(StoreResult::Loaded {
                key: key.clone(),
                value: Some(png.clone()),
            });
            assert_eq!(screens(&result), usize::from(idx + 1 == asked.len()));
        }
        let mut docs = runner.app().documents.clone();
        let first_id = runner.app().covers.keys().next().unwrap().clone();
        runner.app_mut().take_documents(docs.clone());
        assert!(runner.app().covers.contains_key(&first_id));
        let book = docs.iter_mut().find(|doc| doc.id == first_id).unwrap();
        book.bytes += 1;
        runner.app_mut().take_documents(docs);
        assert!(!runner.app().covers.contains_key(&first_id));
    }
    #[test]
    fn a_shelf_of_unread_covers_does_not_hold_up_a_sleep() {
        let book = a_book_with_a_cover();
        let size = u32::try_from(book.len()).expect("a small book");
        let ids = ["0/a.epub", "0/b.epub", "0/c.epub", "0/d.epub"];
        let read = |commands: &[Command]| {
            commands.iter().find_map(|command| match command {
                Command::Device(DeviceRequest::ReadLibrary { id }) => Some(id.clone()),
                _ => None,
            })
        };
        let ready = |commands: &[Command]| {
            commands
                .iter()
                .any(|command| matches!(command, Command::SuspendReady { ready: true, .. }))
        };
        let settle = |runner: &mut AppRunner<Books>, mut commands: Vec<Command>| {
            let mut answered = ready(&commands);
            for _ in 0..64 {
                let saves: Vec<_> = commands
                    .iter()
                    .filter_map(|command| match command {
                        Command::Store(StoreRequest::Save { key, .. }) => Some(key.clone()),
                        _ => None,
                    })
                    .collect();
                if saves.is_empty() {
                    break;
                }
                commands = saves
                    .into_iter()
                    .flat_map(|key| runner.store_result(StoreResult::Saved { key }))
                    .collect();
                answered |= ready(&commands);
            }
            answered
        };
        let mut runner = AppRunner::new(Books::empty());
        runner.start();
        answer_start(&mut runner, None, None, None);
        let asked = runner.device_result(DeviceResult::Library {
            entries: ids
                .iter()
                .map(|id| entry(id, "sea", 1, size, true))
                .collect(),
            truncated: false,
        });
        let first = read(&asked).expect("a cover to read");
        // What Home is left is written down before anything is asked to sleep.
        settle(&mut runner, asked);

        // The power button, with one book on its way and three to come.
        assert!(!ready(&runner.prepare_suspend(1)));
        let commands = runner.device_result(DeviceResult::LibraryDocument {
            id: first.clone(),
            bytes: book,
        });
        assert_eq!(read(&commands), None, "another book was asked for");
        assert!(settle(&mut runner, commands), "Books never got ready");

        // Awake again, the rest of the shelf is read.
        let woken = runner.resume();
        let next = read(&woken).expect("the shelf was left without its covers");
        assert_ne!(next, first);
    }

    #[test]
    fn a_book_on_the_panel_is_read_once_for_its_cover_name_and_author_and_they_are_kept() {
        let book = a_book_with_a_cover();
        let size = u32::try_from(book.len()).expect("a small book");
        let mut runner = AppRunner::new(Books::empty());
        runner.start();
        answer_start(&mut runner, None, None, None);
        let asked = runner.device_result(DeviceResult::Library {
            entries: vec![entry("0/sea.epub", "sea", 1, size, true)],
            truncated: false,
        });
        assert!(
            asked.iter().any(|command| matches!(
                command,
                Command::Device(DeviceRequest::ReadLibrary { id }) if id == "0/sea.epub"
            )),
            "the book on the panel was not read for its cover"
        );
        let commands = runner.device_result(DeviceResult::LibraryDocument {
            id: "0/sea.epub".to_owned(),
            bytes: book,
        });
        let key = covers::key("0/sea.epub", size, "sea");
        let kept = saved(&commands, &key).expect("the cover was kept in the store");
        assert!(
            covers::from_png(&kept, false).is_some(),
            "the kept cover reads back"
        );
        let text = words(&shown(commands.clone()));
        assert!(text.contains("The Open Sea"), "the package's title: {text}");
        assert!(text.contains("A. Mariner"), "the package's author: {text}");

        // What was learned is written down once nothing else is waiting to
        // be read, so the next start does not read the book again.
        let record = saved(&commands, DESCRIBED).expect("the record of described books");
        let mut runner = AppRunner::new(Books::empty());
        runner.start();
        answer_start(&mut runner, None, Some(record), None);
        let asked = runner.device_result(DeviceResult::Library {
            entries: vec![entry("0/sea.epub", "sea", 1, size, true)],
            truncated: false,
        });
        assert!(
            !asked.iter().any(|command| matches!(
                command,
                Command::Device(DeviceRequest::ReadLibrary { .. })
            )),
            "a described book was read again"
        );
        assert!(
            asked.iter().any(|command| matches!(
                command,
                Command::Store(StoreRequest::Load { key: asked }) if *asked == key
            )),
            "the kept cover was not asked for"
        );
    }

    #[test]
    fn a_colour_reader_refreshes_a_grey_cover_once_and_reuses_the_rgb_copy() {
        let book = a_book_with_a_cover();
        let size = u32::try_from(book.len()).unwrap();
        let id = "0/sea.epub";
        let key = covers::key(id, size, "sea");
        let start = |colour, record| {
            let mut runner = AppRunner::new(Books::empty()).showing_colour(colour);
            runner.start();
            answer_start(&mut runner, None, record, None);
            runner.device_result(DeviceResult::Library {
                entries: vec![entry(id, "sea", 1, size, true)],
                truncated: false,
            });
            runner
        };
        let document = || DeviceResult::LibraryDocument {
            id: id.to_owned(),
            bytes: book.clone(),
        };
        let grey = start(false, None).device_result(document());
        let record = saved(&grey, DESCRIBED).unwrap();
        let mut colour = start(true, Some(record.clone()));
        let reload = colour.store_result(StoreResult::Loaded {
            key: key.clone(),
            value: saved(&grey, &key),
        });
        assert!(reload.iter().any(|command| matches!(command,
            Command::Device(DeviceRequest::ReadLibrary { id: requested }) if requested == id
        )));
        let refreshed = colour.device_result(document());
        let rgb = saved(&refreshed, &key).unwrap();
        let cached = start(true, Some(record)).store_result(StoreResult::Loaded {
            key,
            value: Some(rgb),
        });
        assert!(!cached
            .iter()
            .any(|command| matches!(command, Command::Device(DeviceRequest::ReadLibrary { .. }))));
        for commands in [refreshed, cached] {
            assert!(commands.iter().any(|command| matches!(command,
                Command::PutPicture { format: kobo_sdk::PictureFormat::Rgb, pixels, .. }
                if pixels.chunks_exact(3).any(|pixel| pixel == [160, 40, 90])
            )));
        }
    }

    #[test]
    fn a_book_replaced_by_another_of_the_same_size_is_read_again() {
        let mut described = std::collections::BTreeMap::new();
        described.insert(
            "0/book.epub".to_owned(),
            covers::Described {
                bytes: 4096,
                listed: "The First Book".to_owned(),
                title: Some("The First Book".to_owned()),
                author: None,
                cover: covers::Cover::Missing,
            },
        );
        let mut runner = AppRunner::new(Books::empty());
        runner.start();
        answer_start(
            &mut runner,
            None,
            covers::encode_described(&described, kobo_sdk::MAX_STORE_VALUE)
                .map(|mut parts| parts.remove(0)),
            None,
        );
        let asked = runner.device_result(DeviceResult::Library {
            entries: vec![entry("0/book.epub", "The Second Book", 1, 4096, true)],
            truncated: false,
        });
        assert!(
            asked.iter().any(|command| matches!(
                command,
                Command::Device(DeviceRequest::ReadLibrary { id }) if id == "0/book.epub"
            )),
            "a different book at the same path and size kept the first one's record"
        );
        assert_eq!(runner.app().documents[0].title, "The Second Book");
    }

    /// A book named in a script no installed face carries is still shelved.
    ///
    /// The name is the file's, not the application's, so the check that
    /// refuses a symbol an application chose for itself has no business
    /// refusing it: the shelf shows the letters it cannot draw as boxes, as
    /// the page does, and every other book on it stays in reach.
    #[test]
    fn a_book_named_in_a_script_no_face_carries_is_still_shelved() {
        let mut runner = AppRunner::new(Books::empty());
        runner.start();
        answer_start(&mut runner, None, None, None);
        assert!(
            kobo_ui::undrawable_in("\u{5d7}", kobo_ui::Face::Text).is_some(),
            "the face can draw Hebrew now, so this no longer tests anything"
        );
        runner.device_result(DeviceResult::Library {
            entries: vec![
                entry("0/whale.epub", "\u{5d7}\u{5d5}", 1, 4096, true),
                entry("0/pride.epub", "Pride and Prejudice", 1, 4096, true),
            ],
            truncated: false,
        });
        let titles: Vec<&str> = runner
            .app()
            .documents
            .iter()
            .map(|document| document.title.as_str())
            .collect();
        assert!(titles.contains(&"\u{25a1}\u{25a1}"), "{titles:?}");
        assert!(titles.contains(&"Pride and Prejudice"), "{titles:?}");
    }

    #[test]
    fn an_epub_opens_in_the_shared_reader() {
        let mut runner = AppRunner::new(Books::seeded());
        runner.start();
        let screen = open(&mut runner, Kind::Epub);
        assert_eq!(runner.app().view, View::Reading);
        assert!(
            runner.app().book.is_open(),
            "the EPUB tap did not hold a reader"
        );
        let text = words(&screen);
        assert!(
            text.contains("The tide was already turning"),
            "the shared reader did not show the EPUB: {text}"
        );
        assert!(
            portrait_tiles(&screen).is_empty(),
            "the EPUB tap left the shelf on the panel"
        );
        assert!(screen.validate(&CLARA_BW_METRICS).is_empty());
    }

    #[test]
    fn epub_justification_is_the_default_until_the_reader_chooses_a_setting() {
        use kobo_read::{action, LineEnds};
        let mut runner = AppRunner::new(Books::seeded());
        runner.start();
        answer_start(&mut runner, None, None, None);
        open(&mut runner, Kind::Text);
        assert_eq!(runner.app().book.line_ends(), LineEnds::AsPublished);
        runner.action(ActionId::BACK);
        assert!(runner.app().progress.line_ends().is_none());
        let screen = open(&mut runner, Kind::Epub);
        assert!(screen.book_margins);
        assert_eq!(runner.app().book.line_ends(), LineEnds::Justified);
        for (choice, ends) in [
            (action::LINES_PUBLISHED, LineEnds::AsPublished),
            (action::LINES_RAGGED, LineEnds::Ragged),
            (action::LINES_JUSTIFIED, LineEnds::Justified),
        ] {
            runner.action(action_id(action::CONTROLS));
            runner.action(action_id(choice));
            assert_eq!(runner.app().progress.line_ends(), Some(ends));
            runner.action(ActionId::BACK);
            if runner.app().book.is_open() {
                runner.action(ActionId::BACK);
            }
            assert!(!runner.app().book.is_open());
            open(&mut runner, Kind::Epub);
            assert_eq!(runner.app().book.line_ends(), ends);
        }
    }

    #[test]
    fn markdown_opens_in_the_shared_reader() {
        let mut runner = AppRunner::new(Books::seeded());
        runner.start();
        let screen = open(&mut runner, Kind::Markdown);
        assert_eq!(runner.app().view, View::Reading);
        assert!(runner.app().book.is_open());
        let text = words(&screen);
        assert!(
            text.contains("The rain started"),
            "the shared reader did not show the Markdown: {text}"
        );
    }

    #[test]
    fn plain_text_opens_in_the_shared_reader() {
        let mut runner = AppRunner::new(Books::seeded());
        runner.start();
        let screen = open(&mut runner, Kind::Text);
        assert_eq!(runner.app().view, View::Reading);
        assert!(runner.app().book.is_open());
        let text = words(&screen);
        assert!(
            text.contains("Dear M"),
            "the shared reader did not show the text file: {text}"
        );
    }

    #[test]
    fn html_opens_in_the_shared_reader() {
        let mut runner = AppRunner::new(Books::seeded());
        runner.start();
        let screen = open(&mut runner, Kind::Html);
        assert_eq!(runner.app().view, View::Reading);
        assert!(runner.app().book.is_open());
        let text = words(&screen);
        assert!(
            text.contains("Market Street"),
            "the shared reader did not show the HTML: {text}"
        );
    }

    /// A file called .epub that is not a zip is a download cut short or a
    /// file renamed by mistake. It says it could not be opened rather than
    /// showing its bytes set as prose.
    #[test]
    fn an_epub_that_is_not_a_zip_says_it_could_not_be_opened() {
        let mut runner = AppRunner::new(Books::empty());
        runner.start();
        answer_start(&mut runner, None, None, None);
        let bytes = b"Chapter one\nIt was not a book at all.".to_vec();
        let size = u32::try_from(bytes.len()).expect("a small file");
        let _listed = runner.device_result(DeviceResult::Library {
            entries: vec![entry("0/odd.epub", "odd", 1, size, true)],
            truncated: false,
        });
        let _described = runner.device_result(DeviceResult::LibraryDocument {
            id: "0/odd.epub".to_owned(),
            bytes: bytes.clone(),
        });
        let _opening = runner.action(action_id("book-0"));
        let screen = shown(runner.device_result(DeviceResult::LibraryDocument {
            id: "0/odd.epub".to_owned(),
            bytes,
        }));
        assert_eq!(runner.app().view, View::Unreadable(0));
        let text = words(&screen);
        assert!(text.contains("could not be opened"), "{text}");
        assert!(!text.contains("not a book at all"), "{text}");
    }

    /// Back to the book, from the marking list, puts the controls away too,
    /// so the next page key turns the page. It used to come back with the
    /// Aa panel open over the page.
    #[test]
    fn back_to_the_book_from_the_marking_list_leaves_the_page_bare() {
        let mut runner = AppRunner::with_metrics(Books::seeded(), CLARA_BW_METRICS);
        runner.start();
        let _reading = open(&mut runner, Kind::Epub);
        let _controls = runner.action(action_id(kobo_read::action::CONTROLS));
        let _marking = runner.action(action_id(kobo_read::action::MARKING));
        assert_eq!(
            runner.app().book.reader().map(kobo_read::Reader::chrome),
            Some(kobo_read::Chrome::Marking)
        );
        // The list's own Back to the book, which the shared reader names
        // apart from the control that opens the Aa panel.
        let _back = runner.action(action_id(kobo_read::action::BOOK));
        assert_eq!(
            runner.app().book.reader().map(kobo_read::Reader::chrome),
            Some(kobo_read::Chrome::Hidden),
            "Back to the book opened the controls"
        );
    }

    /// The first word the page would report a held finger on.
    fn a_word_on(screen: &Screen) -> kobo_sdk::TextHit {
        let layout = screen.layout_with(&CLARA_BW_METRICS, &Chrome::with_back(true));
        (0..CLARA_BW_METRICS.height)
            .step_by(8)
            .find_map(|y| layout.hit_text(CLARA_BW_METRICS.width / 4, y))
            .expect("a page of prose has a word under a finger")
    }

    #[test]
    fn adjusting_a_passage_keeps_its_note_and_restores_the_menu_even_without_a_change() {
        use kobo_read::action;
        let mut runner = started_with(None, None);
        let page = shown(runner.action(action_id("book-0")));
        runner.device_result(DeviceResult::Frontlight { percent: 20 });
        let layout = page.layout_with(&CLARA_BW_METRICS, &Chrome::with_back(true));
        let run = layout.sweep_between(1, 4).unwrap();
        let menu = shown(runner.text_sweep(action_id(action::HOLD), run));
        let handles = menu
            .layout_for(&CLARA_BW_METRICS)
            .selection_handles
            .unwrap();
        assert_eq!(handles.action, action_id(action::SELECTED));
        let restored = shown(runner.text_sweep(handles.action, run));
        assert_eq!(menu, restored);
        let passage = {
            let reader = runner.app().book.reader().unwrap();
            reader.text_in(reader.annotations()[0].range).unwrap()
        };
        let editing = runner.action(action_id(action::WORD_NOTE));
        assert!(editing.iter().any(|command| matches!(command,
            Command::Device(DeviceRequest::TypeText { hint, .. }) if hint.contains(&passage))));
        runner.type_text("Revisit this passage");
        let id = runner.app().book.reader().unwrap().annotations()[0].id;
        let menu = shown(runner.text_hold(action_id(action::HOLD), layout.text_hits[2].1));
        assert!(words(&menu).contains("Edit note"));
        let longer = layout.sweep_between(1, 6).unwrap();
        runner.text_sweep(handles.action, longer);
        // The initial save is still in flight. Its acknowledgement releases
        // the current range and note together.
        let changed = runner.store_result(StoreResult::Saved {
            key: READING.into(),
        });
        let record = saved(&changed, READING).expect("the latest selection was written");
        let memory = runner.app().book.memory().unwrap();
        assert_eq!(memory.annotations.len(), 1);
        let mark = &memory.annotations[&id];
        assert_eq!(mark.range.end.offset, longer.end.offset);
        assert_eq!(mark.note.as_deref(), Some("Revisit this passage"));
        let editing = runner.action(action_id(action::WORD_NOTE));
        assert!(editing.iter().any(|command| matches!(command,
            Command::Device(DeviceRequest::TypeText { initial, .. }) if initial == "Revisit this passage")));
        runner.cancel_text();
        assert_eq!(
            runner.app().book.memory().unwrap().annotations[&id]
                .note
                .as_deref(),
            Some("Revisit this passage")
        );
        let mut reopened = started_with(Some(record), None);
        reopened.action(action_id("book-0"));
        assert_eq!(
            &reopened.app().book.memory().unwrap().annotations[&id],
            &runner.app().book.memory().unwrap().annotations[&id]
        );
    }

    #[test]
    fn holding_a_word_in_a_book_looks_it_up_and_a_highlight_made_there_is_kept_with_the_place() {
        let mut runner = started_with(None, None);
        let page = shown(runner.action(action_id("book-0")));
        let menu = shown(runner.text_hold(action_id(kobo_read::action::HOLD), a_word_on(&page)));
        assert!(menu.validate(&CLARA_BW_METRICS).is_empty());
        let commands = runner.action(action_id(kobo_read::action::SELECTED_LOOKUP));
        let asked = commands
            .iter()
            .find_map(|command| match command {
                Command::Device(DeviceRequest::LookupWord { word, .. }) => Some(word.clone()),
                _ => None,
            })
            .expect("the held word was asked about");
        assert!(
            asked.chars().all(char::is_alphanumeric),
            "a whole word and nothing round it is looked up, not {asked:?}"
        );
        assert!(words(&shown(commands)).contains("Looking up"));

        // The light reading asked for when the book opened is answered first,
        // as the runtime answers in the order it was asked.
        runner.device_result(DeviceResult::Frontlight { percent: 20 });
        let defined = runner.device_result(DeviceResult::Dictionary {
            word: asked.clone(),
            entries: vec![kobo_sdk::DictionaryEntry {
                dictionary: "Pocket English".into(),
                language: "en".into(),
                headword: asked.clone(),
                definition: "What the word means.".into(),
            }],
        });
        let definition = shown(defined);
        assert!(definition.overlay.is_some());
        assert!(words(&definition).contains("What the word means."));
        assert!(definition.validate(&CLARA_BW_METRICS).is_empty());

        let menu = shown(runner.action(action_id(kobo_read::action::WORD_MENU)));
        assert!(menu
            .layout_for(&CLARA_BW_METRICS)
            .selection_handles
            .is_some());
        let kept = runner.action(action_id(kobo_read::action::WORD_HIGHLIGHT));
        assert!(
            saved(&kept, READING).is_some(),
            "the highlight was not written down with the place"
        );
        let memory = runner.app().book.memory().cloned().expect("a book is open");
        assert_eq!(memory.annotations.len(), 1);
        assert_eq!(runner.app().view, View::Reading);
    }

    #[test]
    fn a_word_no_dictionary_has_says_how_to_add_one_and_back_returns_to_the_page() {
        let mut runner = started_with(None, None);
        let page = shown(runner.action(action_id("book-0")));
        runner.text_hold(action_id(kobo_read::action::MARKING), a_word_on(&page));
        runner.device_result(DeviceResult::Frontlight { percent: 20 });
        let missing =
            shown(runner.device_result(DeviceResult::Denied(kobo_sdk::DenyReason::Unsupported)));
        let text = words(&missing);
        assert!(text.contains("No dictionary on this reader has this word."));
        assert!(text.contains("kobo dict install"));
        assert!(missing.validate(&CLARA_BW_METRICS).is_empty());

        runner.action(ActionId::BACK);
        assert_eq!(
            runner.app().view,
            View::Reading,
            "Back from a definition closed the book"
        );
        assert_eq!(
            runner.app().book.reader().map(kobo_read::Reader::chrome),
            Some(kobo_read::Chrome::Hidden)
        );
    }

    /// Lets every task the application has asked for run to its end, in the
    /// order it asked, and gives back the last screen that came of it.
    fn run_tasks(runner: &mut AppRunner<Books>, mut commands: Vec<Command>) -> Option<Screen> {
        let mut last = None;
        for _ in 0..10_000 {
            let tasks: Vec<TaskId> = commands
                .iter()
                .filter_map(|command| match command {
                    Command::Spawn { task, .. } => Some(*task),
                    _ => None,
                })
                .collect();
            if tasks.is_empty() {
                return last;
            }
            commands = Vec::new();
            for task in tasks {
                let answered = runner.task_outcome(task, TaskOutcome::Completed(Vec::new()));
                if answered
                    .iter()
                    .any(|command| matches!(command, Command::SetScreen(_)))
                {
                    last = Some(shown(answered.clone()));
                }
                commands.extend(answered);
            }
        }
        panic!("the application never stopped asking for more time");
    }

    #[test]
    fn finding_words_in_a_book_lists_where_they_are_and_back_returns_from_one_of_them() {
        let mut runner = started_with(None, None);
        runner.action(action_id("book-0"));
        runner.page_turn(true);
        runner.store_result(StoreResult::Saved {
            key: READING.into(),
        });
        let left = runner
            .app()
            .book
            .reader()
            .map(kobo_read::Reader::page_number);

        runner.action(action_id(kobo_read::action::CONTROLS));
        let field = shown(runner.action(action_id(kobo_read::action::FIND)));
        assert!(words(&field).contains("Find"));
        let searching = runner.type_text("Line 250 ");
        assert!(
            words(&shown(searching.clone())).contains("Searching for"),
            "the book is read through after the screen says so, not before"
        );
        let found = run_tasks(&mut runner, searching).expect("the results were drawn");
        let text = words(&found);
        assert!(text.contains("is in 1 passage."), "{text}");
        assert!(text.contains("Line 250 of a letter"), "{text}");
        assert!(found.validate(&CLARA_BW_METRICS).is_empty());

        // The words found are marked on the page, so they are set as a run
        // of their own and the line is looked for by what follows them.
        let kept = runner.action(action_id("reader-found-0"));
        let page = words(&shown(kept.clone()));
        assert!(page.contains("250") && page.contains("Line 251 of a letter"));
        assert!(
            saved(&kept, READING).is_some(),
            "the place the search led to was not written down"
        );
        runner.action(ActionId::BACK);
        assert_eq!(
            runner.app().view,
            View::Reading,
            "Back from a place found closed the book"
        );
        assert_eq!(
            runner
                .app()
                .book
                .reader()
                .map(kobo_read::Reader::page_number),
            left,
            "Back did not return to the page the search was made from"
        );
    }

    #[test]
    fn a_page_pressed_on_go_to_is_turned_to_and_kept_and_back_returns_from_it() {
        let mut runner = started_with(None, None);
        runner.action(action_id("book-0"));
        let pages = runner
            .app()
            .book
            .reader()
            .map(kobo_read::Reader::page_count)
            .expect("a book is open");
        assert!(pages > 6, "a letter of several pages");

        runner.action(action_id(kobo_read::action::CONTROLS));
        let screen = shown(runner.action(action_id(kobo_read::action::GO_TO)));
        assert!(words(&screen).contains(&format!("You are on page 1 of {pages}.")));
        assert!(screen.validate(&CLARA_BW_METRICS).is_empty());

        // As many nines as the last page has digits: the largest number the
        // keys will take, and past the end of a letter this long.
        let past_the_end = "9".repeat(pages.to_string().len());
        assert!(past_the_end.parse::<usize>().is_ok_and(|page| page > pages));
        let digit = |digit: char| action_id(&format!("{}{digit}", kobo_read::action::GO_TO_DIGIT));
        let mut refused = None;
        for pressed in past_the_end.chars() {
            refused = Some(shown(runner.action(digit(pressed))));
        }
        let refused = refused.expect("a digit was pressed");
        assert!(
            words(&refused).contains(&format!("The pages run from 1 to {pages}.")),
            "a page the book does not have was not said to be one"
        );
        runner.action(action_id(kobo_read::action::GO_TO_GO));
        assert_eq!(
            runner
                .app()
                .book
                .reader()
                .map(kobo_read::Reader::page_number),
            Some(1)
        );

        for _ in past_the_end.chars() {
            runner.action(action_id(kobo_read::action::GO_TO_DELETE));
        }
        runner.action(digit('5'));
        let kept = runner.action(action_id(kobo_read::action::GO_TO_GO));
        assert_eq!(
            runner
                .app()
                .book
                .reader()
                .map(kobo_read::Reader::page_number),
            Some(5)
        );
        assert!(
            saved(&kept, READING).is_some(),
            "the page gone to was not written down as the place"
        );
        runner.action(ActionId::BACK);
        assert_eq!(runner.app().view, View::Reading);
        assert_eq!(
            runner
                .app()
                .book
                .reader()
                .map(kobo_read::Reader::page_number),
            Some(1),
            "Back did not return to the page that was left"
        );
    }

    /// Answers every storage request in `commands`, and in whatever those
    /// answers lead to, from a store and a shelf kept in `folder`, the way
    /// the runtime would. Gives back the last screen that came of it.
    fn store_everything(
        runner: &mut AppRunner<Books>,
        commands: Vec<Command>,
        folder: &std::path::Path,
    ) -> Option<Screen> {
        use kobo_sdk::permissions::{shelf::Shelf, store::Store};
        let shelf = Shelf::new(folder.join("data"));
        let store = Store::new(folder.join("state"));
        let mut waiting: std::collections::VecDeque<Command> = commands.into();
        let mut last = None;
        while let Some(command) = waiting.pop_front() {
            match command {
                Command::SetScreen(screen) => last = Some(screen),
                Command::Store(request) => {
                    let result = shelf
                        .handle(&request)
                        .unwrap_or_else(|| store.handle(&request));
                    waiting.extend(runner.store_result(result));
                }
                _ => {}
            }
        }
        last
    }

    #[test]
    fn a_copy_of_a_books_notes_is_offered_to_a_computer_as_markdown_once_the_reader_has_kept_it() {
        let folder = std::env::temp_dir().join(format!("books-notes-copy-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&folder);
        std::fs::create_dir_all(&folder).expect("a folder to keep the copy in");

        let mut runner = started_with(None, None);
        let opened = runner.action(action_id("book-0"));
        store_everything(&mut runner, opened, &folder);
        // With nothing kept there is nothing to copy, and no control for it.
        runner.action(action_id(kobo_read::action::CONTROLS));
        let empty = shown(runner.action(action_id(kobo_read::action::HIGHLIGHTS)));
        let offers = |screen: &Screen| {
            screen.top_bar.as_ref().is_some_and(|bar| {
                bar.actions
                    .iter()
                    .any(|action| action.label == "Save a copy")
            })
        };
        assert!(
            !offers(&empty),
            "an empty notes list offered a copy of itself"
        );

        runner.action(action_id(kobo_read::action::MARKING));
        let marked = runner.action(action_id("reader-mark-0"));
        store_everything(&mut runner, marked, &folder);
        let notes = shown(runner.action(action_id(kobo_read::action::HIGHLIGHTS)));
        assert!(offers(&notes), "the notes did not offer a copy");
        assert!(notes.validate(&CLARA_BW_METRICS).is_empty());

        let asked = runner.action(action_id(kobo_read::action::SAVE_COPY));
        assert!(
            words(&shown(asked.clone())).contains("Saving and checking the copy"),
            "the copy was not begun as soon as it was asked for"
        );
        let ready = store_everything(&mut runner, asked, &folder).expect("the copy's screen");
        let text = words(&ready);
        assert!(text.contains("A Long Letter notes"), "{text}");
        assert!(text.contains("Ready for your computer."), "{text}");

        let offer = kobo_sdk::exports::Offer::restore(
            &std::fs::read(folder.join("state").join(kobo_sdk::exports::OFFER_KEY))
                .expect("an offer was written"),
        )
        .expect("a readable offer");
        assert_eq!(offer.title, "A Long Letter notes");
        assert_eq!(offer.format, kobo_sdk::exports::Format::Markdown);
        let copy = std::fs::read_to_string(folder.join("data").join(&offer.digest))
            .expect("the copy is on the shelf");
        assert_eq!(
            copy,
            "# A Long Letter\n\n> Line 1 of a letter that runs on for page after page.\n"
        );

        // Back from the copy returns to the notes, not out of the book.
        let back = shown(runner.action(ActionId::BACK));
        assert!(words(&back).contains("Marked passages"));
        assert_eq!(runner.app().view, View::Reading);
        let _ = std::fs::remove_dir_all(&folder);
    }

    #[test]
    fn only_an_open_pdf_follows_the_orientation_sensor() {
        use kobo_sdk::Orientation;
        let mut runner = AppRunner::new(Books::seeded());
        runner.start();
        runner.action(action_id("shelf-books"));
        open(&mut runner, Kind::Pdf);
        let landscape = runner.held(Some(Orientation::Landscape));
        assert!(landscape.contains(&Command::SetOrientation(Orientation::Landscape)));
        assert!(landscape.iter().any(|command| matches!(command,
            Command::Spawn {
                work: kobo_sdk::Task::PdfPage { width, height, .. }, ..
            } if width > height
        )));
        let close = runner.action(ActionId::BACK);
        assert!(close.contains(&Command::WatchOrientation(false)));
        assert!(close.contains(&Command::SetOrientation(Orientation::Portrait)));
        assert!(runner.held(Some(Orientation::Landscape)).is_empty());
    }

    #[test]
    fn a_document_notice_closes_the_previous_pdf_before_opening_an_article() {
        let mut runner = AppRunner::new(Books::seeded());
        runner.start();
        runner.action(action_id("shelf-books"));
        open(&mut runner, Kind::Pdf);
        assert!(runner.app().pdf.is_some());
        runner.open_document("0/Articles/river.epub".to_owned());
        assert!(runner.app().pdf.is_none());
        assert!(runner.app().reading_id.is_none());
        let opened = runner.device_result(DeviceResult::Library {
            entries: vec![entry("0/Articles/river.epub", "river", 1, 100, true)],
            truncated: false,
        });
        assert!(opened.iter().any(|command| matches!(command,
            Command::Device(DeviceRequest::ReadLibrary { id }) if id == "0/Articles/river.epub"
        )));
    }

    #[test]
    fn a_pdf_resumes_its_column_without_a_recent_entry() {
        let mut books = Books::seeded();
        let index = books
            .documents
            .iter()
            .position(|doc| doc.kind == Kind::Pdf)
            .unwrap();
        let id = super::position_id(&books.documents[index].id);
        books.progress.load(StoreResult::Loaded {
            key: READING.into(),
            value: None,
        });
        books.progress.keep(
            &mut Context::default(),
            id.clone(),
            kobo_read::Memory {
                at: 9,
                within: 2,
                ..Default::default()
            },
        );
        books.recent.clear();
        let mut runner = AppRunner::new(books);
        runner.start();
        let commands = runner.action(action_id(&format!("book-{index}")));
        let proof = commands
            .into_iter()
            .find_map(|cmd| match cmd {
                Command::Spawn {
                    task,
                    work:
                        kobo_sdk::Task::PdfPage {
                            page: 9, pane: 0, ..
                        },
                } => Some(task),
                _ => None,
            })
            .expect("measure the saved page");
        let mut data: Vec<_> = [20_u32, 100, 150, 1]
            .into_iter()
            .flat_map(u32::to_be_bytes)
            .collect();
        data.resize(16 + 15000, 255);
        let region = |commands: Vec<Command>| {
            commands
                .into_iter()
                .find_map(|cmd| match cmd {
                    Command::Spawn {
                        task,
                        work: kobo_sdk::Task::PdfRegion { page: 9, edges, .. },
                    } => Some((task, edges)),
                    _ => None,
                })
                .expect("render the selected column")
        };
        let (task, left) = region(runner.task_outcome(proof, TaskOutcome::Completed(data.clone())));
        assert_eq!((left[0], left[3]), (0, 10_000));
        assert_eq!(runner.app().progress.memory(&id).within, 2);
        let (ahead, right) =
            region(runner.task_outcome(task, TaskOutcome::Completed(data.clone())));
        assert_eq!((right[1], right[2]), (0, 10_000));
        let saved = runner.app().progress.memory(&id).within;
        runner.task_outcome(ahead, TaskOutcome::Completed(data));
        assert_eq!(runner.app().progress.memory(&id).within, saved);
        runner.action(action_id(kobo_read::action::FORWARD));
        assert_ne!(runner.app().progress.memory(&id).within, saved);
        runner.action(ActionId::BACK);
        let commands = runner.action(action_id(&format!("book-{index}")));
        assert!(commands.iter().any(|cmd| matches!(
            cmd,
            Command::Spawn {
                work: kobo_sdk::Task::PdfPage { page: 9, .. },
                ..
            }
        )));
    }

    #[test]
    fn pdf_opens_from_the_library_and_returns_to_its_shelf() {
        let mut runner = AppRunner::new(Books::seeded());
        runner.start();
        runner.action(action_id("shelf-books"));
        open(&mut runner, Kind::Pdf);
        assert!(runner.app().pdf.is_some());
        assert!(!runner.app().book.is_open());
        runner.action(ActionId::BACK);
        assert_eq!(runner.app().view, View::Shelf(super::Shelf::Library));
        assert!(runner.app().pdf.is_none());
    }

    #[test]
    fn the_two_limits_are_the_wires_and_sit_inside_what_the_runtime_lists() {
        assert_eq!(
            usize::try_from(super::LARGEST_WHOLE).ok(),
            Some(kobo_sdk::MAX_LIBRARY_DOCUMENT_BYTES),
            "a book this size is asked for whole, and the runtime must agree it can be"
        );
        assert!(
            u64::from(super::LARGEST_OPENABLE)
                <= kobo_sdk::permissions::library::MAX_DOCUMENT_BYTES,
            "Books would offer to open a book the runtime never lists"
        );
    }

    #[test]
    fn a_listing_with_a_large_book_asks_the_runtime_which_release_it_is_and_nothing_else() {
        let (mut runner, asked) = started_with_a_large_book();
        assert_eq!(requests(&asked), [DeviceRequest::ReadIdentity]);
        // A second listing does not ask a second time.
        let again = runner.device_result(this_runtime());
        assert!(!requests(&again).contains(&DeviceRequest::ReadIdentity));

        // A library with nothing that large never asks at all.
        let mut runner = AppRunner::new(Books::empty());
        runner.start();
        answer_start(&mut runner, None, None, None);
        let asked = runner.device_result(DeviceResult::Library {
            entries: vec![entry("0/notes.md", "Notes", 2, 80, true)],
            truncated: false,
        });
        assert!(requests(&asked).is_empty(), "{:?}", requests(&asked));
    }

    #[test]
    fn an_image_only_opening_page_reuses_the_cover_until_full_pixels_arrive() {
        let source = a_book_with_a_cover_and(300_000);
        let archive = kobo_doc::zip::Archive::open(&source).expect("test EPUB");
        let members: Vec<_> = archive
            .names()
            .map(|name| {
                let bytes = if name == "oebps/one.xhtml" {
                    br#"<p><img src="cover.png" alt="The sea"/></p>"#.to_vec()
                } else {
                    archive.read(name).expect("EPUB member")
                };
                (name.to_owned(), bytes)
            })
            .collect();
        let book = kobo_doc::zip::stored(&members).expect("illustrated EPUB");
        let (mut runner, _) = started_with_a_large_book();
        let mut card = |request: &DeviceRequest| super::ranges::tests::answer(request, &book, 1);
        let answered = runner_identity(&mut runner);
        serve(&mut runner, answered, &mut card);
        let opening = runner.action(action_id("book-0"));
        let commands = serve(&mut runner, opening, &mut card);
        assert!(runner.app().book.preparing_cover());
        let preview = shown(commands.clone());
        assert!(preview.nodes.iter().any(|node| matches!(node,
            Node::Picture { handle, .. } if *handle == kobo_ui::PictureHandle(super::HERO_HANDLE)
        )));
        let waiting = words(&preview);
        assert!(!waiting.contains("Loading cover"), "{waiting}");
        assert!(waiting.contains("The Open Sea"), "{waiting}");
        assert!(!waiting.contains("Cancel"), "{waiting}");
        let cover = run_tasks(&mut runner, commands).expect("cover was painted");
        assert!(!runner.app().book.preparing_cover());
        assert!(!words(&cover).contains("Loading cover"));
        assert_eq!(runner.app().view, View::Reading);
    }

    #[test]
    fn a_large_book_arrives_in_ranges_with_its_progress_on_the_panel_and_opens() {
        let book = a_book_with_a_cover_and(700_000);
        let (mut runner, _asked) = started_with_a_large_book();
        // The shelf reads the book for its cover first, in ranges as well.
        let answered = runner_identity(&mut runner);
        let described = serve(&mut runner, answered, &mut |request| {
            super::ranges::tests::answer(request, &book, 1)
        });
        assert_eq!(ranges_asked(&described), [0, 262_144, 524_288]);
        assert!(
            words(&shown(described)).contains("The Open Sea"),
            "the package's title was not read out of a book that arrived in ranges"
        );

        let opening = runner.action(action_id("book-0"));
        assert_eq!(
            ranges_asked(&opening),
            [0],
            "one range is asked for at a time"
        );
        assert!(
            !requests(&opening)
                .iter()
                .any(|request| matches!(request, DeviceRequest::ReadLibrary { .. })),
            "a book too large for one answer was asked for whole"
        );
        let first = shown(opening.clone());
        let text = words(&first);
        assert!(text.contains("Opening"), "{text}");
        assert!(text.contains("The Open Sea"), "{text}");
        assert!(text.contains("Cancel"), "{text}");
        assert!(first.validate(&CLARA_BW_METRICS).is_empty());

        let rest = serve(&mut runner, opening, &mut |request| {
            super::ranges::tests::answer(request, &book, 1)
        });
        assert_eq!(ranges_asked(&rest), [0, 262_144, 524_288]);
        let screens = rest
            .iter()
            .filter(|command| matches!(command, Command::SetScreen(_)))
            .count();
        assert!(
            (2..=12).contains(&screens),
            "{screens} screens for three pieces: progress is drawn by the tenth, not by the piece"
        );
        assert_eq!(runner.app().view, View::Reading);
        assert!(runner.app().fetching.is_none(), "the file was kept in hand");
        let page = words(&shown(rest));
        assert!(page.contains("The tide was turning"), "{page}");
    }

    #[test]
    fn under_another_release_of_the_runtime_books_reads_whole_or_not_at_all() {
        for other in [
            runtime("0.0.1"),
            DeviceResult::Denied(kobo_sdk::DenyReason::Unsupported),
            DeviceResult::Failed(kobo_sdk::DeviceError::Backend),
        ] {
            let small = a_book_with_a_cover();
            let size = u32::try_from(small.len()).expect("a small book");
            let mut runner = AppRunner::new(Books::empty());
            runner.start();
            answer_start(&mut runner, None, None, None);
            let asked = runner.device_result(DeviceResult::Library {
                entries: vec![
                    entry(ATLAS, "Atlas", 1, LISTED_LARGE, true),
                    entry("0/sea.epub", "sea", 1, size, true),
                ],
                truncated: false,
            });
            // The small book is read for its cover the way it always was,
            // and that request is ahead of the question in the queue.
            assert_eq!(
                requests(&asked),
                [
                    DeviceRequest::ReadIdentity,
                    DeviceRequest::ReadLibrary {
                        id: "0/sea.epub".to_owned()
                    }
                ]
            );
            let mut said = runner.device_result(other.clone());
            said.extend(runner.device_result(DeviceResult::LibraryDocument {
                id: "0/sea.epub".to_owned(),
                bytes: small.clone(),
            }));
            let shelf = words(&shown(runner.action(action_id("shelf-books"))));
            assert!(
                shelf.contains("Too large to open here"),
                "{other:?}: {shelf}"
            );

            let atlas = runner
                .app()
                .documents
                .iter()
                .position(|document| document.id == ATLAS)
                .expect("listed");
            let tapped = runner.action(action_id(&format!("book-{atlas}")));
            let text = words(&shown(tapped.clone()));
            assert!(text.contains("6.0 MB"), "{other:?}: {text}");
            assert!(text.contains("up to 4 MB"), "{other:?}: {text}");
            said.extend(tapped);
            runner.action(ActionId::BACK);

            // A book that fits one answer still opens, whole.
            let sea = runner
                .app()
                .documents
                .iter()
                .position(|document| document.id == "0/sea.epub")
                .expect("listed");
            let opening = runner.action(action_id(&format!("book-{sea}")));
            assert_eq!(
                requests(&opening),
                [DeviceRequest::ReadLibrary {
                    id: "0/sea.epub".to_owned()
                }]
            );
            said.extend(runner.device_result(DeviceResult::LibraryDocument {
                id: "0/sea.epub".to_owned(),
                bytes: small,
            }));
            assert_eq!(runner.app().view, View::Reading, "{other:?}");
            assert!(
                ranges_asked(&said).is_empty(),
                "{other:?}: a range was asked of a runtime that would end the session over it"
            );
        }
    }

    #[test]
    fn a_large_book_tapped_before_the_runtime_has_answered_opens_when_it_does() {
        let book = a_book_with_a_cover_and(300_000);
        let (mut runner, _asked) = started_with_a_large_book();
        let tapped = runner.action(action_id("book-0"));
        assert!(
            requests(&tapped).is_empty(),
            "asked for a range before knowing the runtime reads the request"
        );
        assert!(matches!(runner.app().view, View::Opening(_)));
        let answered = runner_identity(&mut runner);
        let opened = serve(&mut runner, answered, &mut |request| {
            super::ranges::tests::answer(request, &book, 1)
        });
        assert_eq!(ranges_asked(&opened), [0, 262_144]);
        assert_eq!(runner.app().view, View::Reading);

        // And under another release the same tap ends at the note.
        let (mut runner, _asked) = started_with_a_large_book();
        runner.action(action_id("book-0"));
        let text = words(&shown(runner.device_result(runtime("0.0.1"))));
        assert!(text.contains("up to 4 MB"), "{text}");
        assert!(matches!(runner.app().view, View::Unreadable(_)));
    }

    #[test]
    fn a_book_replaced_on_the_card_while_it_arrives_says_so_and_opens_on_a_second_try() {
        let first = a_book_with_a_cover_and(700_000);
        let second = a_book_with_a_cover_and(900_000);
        let (mut runner, _asked) = started_with_a_large_book();
        // Described under the first copy, so the shelf is quiet afterwards.
        let answered = runner_identity(&mut runner);
        serve(&mut runner, answered, &mut |request| {
            super::ranges::tests::answer(request, &first, 1)
        });
        let opening = runner.action(action_id("book-0"));
        let mut asked = 0;
        let failed = serve(&mut runner, opening, &mut |request| {
            asked += 1;
            if asked == 1 {
                super::ranges::tests::answer(request, &first, 1)
            } else {
                super::ranges::tests::answer(request, &second, 2)
            }
        });
        assert_eq!(asked, 2, "kept asking after the file changed");
        assert!(matches!(runner.app().view, View::Unreadable(_)));
        assert!(runner.app().fetching.is_none());
        let note = shown(failed);
        let text = words(&note);
        assert!(text.contains("changed on the card"), "{text}");
        assert!(text.contains("Open again"), "{text}");
        assert!(!text.contains("damaged"), "{text}");
        assert!(note.validate(&CLARA_BW_METRICS).is_empty());

        let again = runner.action(action_id(super::OPEN_AGAIN));
        assert_eq!(
            ranges_asked(&again),
            [0],
            "the second try began at the start"
        );
        let opened = serve(&mut runner, again, &mut |request| {
            super::ranges::tests::answer(request, &second, 2)
        });
        assert_eq!(runner.app().view, View::Reading);
        assert!(words(&shown(opened)).contains("The tide was turning"));
    }

    #[test]
    fn giving_up_on_a_large_book_returns_to_its_shelf_and_stops_asking() {
        let book = a_book_with_a_cover_and(700_000);
        for leave in [action_id(super::CANCEL_OPEN), ActionId::BACK] {
            let (mut runner, _asked) = started_with_a_large_book();
            let answered = runner_identity(&mut runner);
            serve(&mut runner, answered, &mut |request| {
                super::ranges::tests::answer(request, &book, 1)
            });
            runner.action(action_id("shelf-books"));
            let opening = runner.action(action_id("book-0"));
            let first = requests(&opening).remove(0);
            let left = runner.action(leave);
            assert_eq!(runner.app().view, View::Shelf(Shelf::Library));
            assert!(words(&shown(left)).contains("The Open Sea"));
            // The range that was already on its way lands on nothing.
            let late = runner.device_result(super::ranges::tests::answer(&first, &book, 1));
            assert!(ranges_asked(&late).is_empty(), "asked on after giving up");
            assert!(runner.app().fetching.is_none());
        }
    }

    /// A library of one plain text book the listing says is `listed` bytes.
    fn started_with_a_letter_of(listed: u32) -> AppRunner<Books> {
        let mut runner = AppRunner::new(Books::empty());
        runner.start();
        answer_start(&mut runner, None, None, None);
        runner.device_result(DeviceResult::Library {
            entries: vec![entry("0/letter.txt", "A Letter Home", 4, listed, true)],
            truncated: false,
        });
        runner.action(action_id("shelf-books"));
        runner
    }

    fn whole_reads(commands: &[Command]) -> usize {
        requests(commands)
            .iter()
            .filter(|request| matches!(request, DeviceRequest::ReadLibrary { .. }))
            .count()
    }

    fn the_letter() -> DeviceResult {
        DeviceResult::LibraryDocument {
            id: "0/letter.txt".to_owned(),
            bytes: b"Dear M,\n\nThe hill behind the house is still green.".to_vec(),
        }
    }

    #[test]
    fn a_book_that_takes_a_while_to_set_says_it_is_opening_and_a_small_one_keeps_its_shelf() {
        let mut runner = started_with_a_letter_of(super::OPENING_SHOWN_FROM);
        let opening = runner.action(action_id("book-0"));
        assert_eq!(whole_reads(&opening), 1);
        let screen = shown(opening);
        let text = words(&screen);
        assert!(text.contains("A Letter Home"), "{text}");
        assert!(text.contains("Opening"), "{text}");
        // No byte count or cancel button on a single-response read.
        assert!(screen
            .layout_with(&CLARA_BW_METRICS, &Chrome::with_back(true))
            .nodes
            .iter()
            .any(|node| node.kind == LayoutKind::ActivityProgress));
        assert!(!text.contains("Cancel"), "{text}");
        assert!(!text.contains(" of "), "{text}");
        assert!(screen.validate(&CLARA_BW_METRICS).is_empty());
        let opened = shown(runner.device_result(the_letter()));
        assert_eq!(runner.app().view, View::Reading);
        assert!(words(&opened).contains("The hill behind the house"));

        let mut runner = started_with_a_letter_of(super::OPENING_SHOWN_FROM - 1);
        let opening = runner.action(action_id("book-0"));
        assert_eq!(whole_reads(&opening), 1);
        // The shelf stays as it was: nothing new is drawn over it.
        for command in opening {
            if let Command::SetScreen(screen) = command {
                let text = words(&screen);
                assert!(!text.contains("Opening"), "{text}");
            }
        }
    }

    #[test]
    fn long_text_is_readable_while_the_rest_is_being_measured() {
        let mut runner = started_with_a_letter_of(super::OPENING_SHOWN_FROM);
        runner.action(action_id("book-0"));
        let answer = DeviceResult::LibraryDocument {
            id: "0/letter.txt".to_owned(),
            bytes: b"The hill behind the house is still green.\n\n".repeat(1000),
        };
        let commands = runner.device_result(answer);
        assert!(words(&shown(commands.clone())).contains("The hill behind the house"));
        let first = runner.app().book.reader().unwrap();
        assert!(first.layout_pending());
        assert!(first.page_count() < 10);
        runner.action(action_id(kobo_read::action::FORWARD));
        assert_eq!(runner.app().book.reader().unwrap().page_number(), 2);
        run_tasks(&mut runner, commands);
        let done = runner.app().book.reader().unwrap();
        assert!(!done.layout_pending());
        assert_eq!(done.page_number(), 2);
        assert!(done.page_count() > 20);
    }

    #[test]
    fn leaving_during_pagination_cancels_the_job_and_keeps_the_passage() {
        let mut runner = started_with_a_letter_of(super::OPENING_SHOWN_FROM);
        runner.action(action_id("book-0"));
        let commands = runner.device_result(DeviceResult::LibraryDocument {
            id: "0/letter.txt".to_owned(),
            bytes: b"The hill behind the house is still green.\n\n".repeat(1000),
        });
        let task = commands
            .iter()
            .find_map(|command| match command {
                Command::Spawn { task, .. } => Some(*task),
                _ => None,
            })
            .expect("layout continuation");
        runner.action(action_id(kobo_read::action::FORWARD));
        let at = runner.app().book.reader().unwrap().memory().at;
        assert!(at > 0);
        let closing = runner.action(ActionId::BACK);
        assert!(closing
            .iter()
            .any(|command| matches!(command, Command::Cancel(id) if *id == task)));
        assert!(runner.app().book.reader().is_none());
        assert!(runner.app().recent[0].percent() < 100);
        assert_eq!(
            runner
                .app()
                .progress
                .memory(&super::position_id("0/letter.txt"))
                .at,
            at
        );
        assert!(run_tasks(&mut runner, commands).is_none());
    }

    /// Leaves the letter while its pages are still being counted, two pages
    /// in, and answers with what Books then holds and shows.
    fn closed_before_its_pages_are_counted(
        runner: &mut AppRunner<Books>,
    ) -> (super::Recent, String) {
        runner.action(action_id("book-0"));
        runner.device_result(DeviceResult::LibraryDocument {
            id: "0/letter.txt".to_owned(),
            bytes: b"The hill behind the house is still green.\n\n".repeat(1000),
        });
        assert!(runner.app().book.reader().unwrap().layout_pending());
        runner.action(action_id(kobo_read::action::FORWARD));
        runner.action(action_id(kobo_read::action::FORWARD));
        assert!(runner.app().book.reader().unwrap().memory().at > 2);
        runner.action(ActionId::BACK);
        // Back from the book lands on the shelf it was opened from, and back
        // again on home, where the place is written out in words.
        let home = runner.action(ActionId::BACK);
        assert_eq!(runner.app().view, View::Home);
        let kept = covers::decode_recent(&runner.app().recent_record())[0].clone();
        (kept, words(&shown(home)))
    }

    #[test]
    fn a_book_closed_before_its_pages_are_counted_never_shows_paragraphs_as_pages() {
        let mut runner = started_with_a_letter_of(super::OPENING_SHOWN_FROM);
        let (kept, home) = closed_before_its_pages_are_counted(&mut runner);
        // The paragraph it was closed on is not a page, so none is named:
        // page zero, which home reads as a book in progress and the Reading
        // sleep scene reads as no page line at all.
        assert_eq!(kept.page, 0);
        assert!(kept.opened());
        assert!(home.contains("In progress"), "{home}");
        assert!(!home.contains("Page "), "{home}");
    }

    #[test]
    fn a_book_closed_before_its_pages_are_counted_again_keeps_the_page_last_counted() {
        let mut runner = started_with_a_letter_of(super::OPENING_SHOWN_FROM);
        runner.app_mut().recent = vec![super::Recent {
            id: "0/letter.txt".to_owned(),
            page: 12,
            pages: 40,
        }];
        let (kept, home) = closed_before_its_pages_are_counted(&mut runner);
        assert_eq!((kept.page, kept.pages), (12, 40));
        assert!(home.contains("Page 12 of 40"), "{home}");
    }

    #[test]
    fn a_finished_book_opened_again_and_closed_before_its_pages_are_counted_is_in_progress() {
        let mut runner = started_with_a_letter_of(super::OPENING_SHOWN_FROM);
        runner.app_mut().recent = vec![super::Recent {
            id: "0/letter.txt".to_owned(),
            page: 40,
            pages: 40,
        }];
        let (kept, home) = closed_before_its_pages_are_counted(&mut runner);
        assert_eq!(kept.page, 0);
        assert!(!home.contains("Finished"), "{home}");
    }

    #[test]
    fn a_second_tap_on_a_book_that_is_opening_does_not_ask_for_it_again() {
        // On the shelf, where the tile is still under the finger.
        let mut runner = started_with_a_letter_of(4_000);
        let first = runner.action(action_id("book-0"));
        assert_eq!(whole_reads(&first), 1);
        for _ in 0..2 {
            let again = runner.action(action_id("book-0"));
            assert_eq!(whole_reads(&again), 0, "asked for the book again");
        }
        runner.device_result(the_letter());
        assert_eq!(runner.app().view, View::Reading);
    }

    #[test]
    fn back_from_a_book_that_is_opening_whole_returns_to_its_shelf_and_its_late_answer_opens_nothing(
    ) {
        let mut runner = started_with_a_letter_of(super::OPENING_SHOWN_FROM);
        runner.action(action_id("book-0"));
        let left = runner.action(ActionId::BACK);
        assert_eq!(runner.app().view, View::Shelf(Shelf::Library));
        assert!(words(&shown(left)).contains("A Letter Home"));
        runner.device_result(the_letter());
        assert_eq!(runner.app().view, View::Shelf(Shelf::Library));
        // And it can be opened again from there.
        let again = runner.action(action_id("book-0"));
        assert_eq!(whole_reads(&again), 1);
    }

    #[test]
    fn a_file_that_turns_out_longer_than_books_opens_says_how_long_it_really_is() {
        let (mut runner, _asked) = started_with_a_large_book();
        let waiting = runner_identity(&mut runner);
        // The shelf's own read for a cover is told the same thing.
        let huge = |request: &DeviceRequest| {
            let DeviceRequest::ReadLibraryRange { id, offset, .. } = request else {
                panic!("not a range request");
            };
            DeviceResult::LibraryRange {
                id: id.clone(),
                offset: *offset,
                size: 40 * 1024 * 1024,
                stamp: 3,
                bytes: vec![0x50; 262_144],
            }
        };
        let described = serve(&mut runner, waiting, &mut |request| huge(request));
        assert_eq!(
            ranges_asked(&described),
            [0],
            "asked on for a book it will not hold"
        );
        let shelf = words(&shown(described));
        assert!(shelf.contains("Too large to open here"), "{shelf}");
        let text = words(&shown(runner.action(action_id("book-0"))));
        assert!(text.contains("up to 32 MB"), "{text}");
        assert!(text.contains("40.0 MB"), "{text}");
    }

    #[test]
    fn a_large_book_being_read_for_its_cover_gives_way_to_the_one_being_opened() {
        let book = a_book_with_a_cover_and(700_000);
        let (mut runner, _asked) = started_with_a_large_book();
        let describing = runner_identity(&mut runner);
        assert_eq!(ranges_asked(&describing), [0]);
        let stale = requests(&describing).remove(0);

        // Tapped while its cover is one range in.
        let opening = runner.action(action_id("book-0"));
        assert_eq!(ranges_asked(&opening), [0]);
        assert!(runner
            .app()
            .fetching
            .as_ref()
            .is_some_and(|fetch| fetch.opening));
        assert_eq!(runner.app().describing, None);
        assert_eq!(runner.app().wanted.front().map(String::as_str), Some(ATLAS));

        // Both first ranges are answered, the abandoned one ahead of the
        // other as the runtime would. They are the same piece of the same
        // file, so the first to land is kept, the second is let go, and one
        // book comes of it for one round trip more than it needed.
        let mut outstanding = vec![Command::Device(stale)];
        outstanding.extend(
            opening
                .into_iter()
                .filter(|command| matches!(command, Command::Device(_))),
        );
        let answers = serve(&mut runner, outstanding, &mut |request| {
            super::ranges::tests::answer(request, &book, 1)
        });
        assert_eq!(ranges_asked(&answers), [0, 0, 262_144, 524_288]);
        assert_eq!(runner.app().view, View::Reading);
        assert!(words(&shown(answers)).contains("The tide was turning"));
    }

    #[test]
    fn the_home_screen_is_tappable_on_a_clara() {
        let mut runner = AppRunner::new(Books::seeded());
        let screen = shown(runner.start());
        let layout = screen.layout_with(&CLARA_BW_METRICS, &Chrome::with_back(true));
        let controls: Vec<_> = layout
            .nodes
            .iter()
            .filter(|node| node.kind.acts_on().is_some())
            .collect();
        assert!(
            !controls.is_empty(),
            "the home screen offered nothing a finger could reach"
        );
        for control in &controls {
            assert!(
                control.rect.width >= CLARA_BW_METRICS.touch_target_minimum()
                    && control.rect.height >= CLARA_BW_METRICS.touch_target_minimum(),
                "{:?} is smaller than a touch target",
                control.kind
            );
        }
        assert!(
            layout
                .nodes
                .iter()
                .any(|node| matches!(node.kind, LayoutKind::FramedPicture(_))),
            "the home screen drew glyphs where the covers should be"
        );
    }

    #[test]
    fn the_book_last_read_is_offered_to_continue_at_its_page() {
        let mut runner = started_with(None, None);
        let first = words(&shown(runner.action(action_id("shelf-books"))));
        assert!(!first.contains("Continue reading"), "{first}");
        runner.action(action_id("book-0"));
        let mut recent = None;
        for _ in 0..3 {
            recent = saved(&runner.page_turn(true), RECENT).or(recent);
            runner.store_result(StoreResult::Saved {
                key: READING.into(),
            });
            runner.store_result(StoreResult::Saved { key: RECENT.into() });
        }
        let commands = runner.action(ActionId::BACK);
        assert_eq!(
            runner.app().view,
            View::Shelf(super::Shelf::Library),
            "closing a book returns to the shelf it was opened from"
        );
        let recent = saved(&commands, RECENT)
            .or(recent)
            .expect("the book was written down as read");
        let home = shown(runner.action(ActionId::BACK));
        let text = words(&home);
        assert!(text.contains("Continue reading"), "{text}");
        assert!(text.contains("Page 4 of"), "{text}");
        let problems = home.validate(&CLARA_BW_METRICS);
        assert!(problems.is_empty(), "{problems:?}");

        // After a restart the same book is offered, and the button opens it
        // at the page it was left on.
        let record = saved(&commands, READING);
        let mut runner = started_with(record, Some(recent));
        runner.action(action_id(CONTINUE));
        assert_eq!(runner.app().view, View::Reading);
    }

    #[test]
    fn a_book_read_until_the_power_went_is_still_offered_to_continue() {
        let mut runner = started_with(None, None);
        runner.action(action_id("book-0"));
        let (mut record, mut recent) = (None, None);
        for _ in 0..3 {
            let commands = runner.page_turn(true);
            record = saved(&commands, READING).or(record);
            recent = saved(&commands, RECENT).or(recent);
            runner.store_result(StoreResult::Saved {
                key: READING.into(),
            });
            runner.store_result(StoreResult::Saved { key: RECENT.into() });
        }
        // No Back, no background, no exit: the reader stopped where it was,
        // and only what the page turns wrote is there to start from.
        let recent = recent.expect("turning a page wrote the book down as being read");
        let mut runner = started_with(record, Some(recent));
        runner.action(action_id("shelf-books"));
        let home = words(&shown(runner.action(ActionId::BACK)));
        assert!(home.contains("Continue reading"), "{home}");
        assert!(home.contains("Page 4 of"), "{home}");
        assert!(!home.contains("Start reading"), "{home}");
    }

    #[test]
    fn a_recent_book_the_store_refused_is_written_again_when_the_book_is_left() {
        let mut runner = started_with(None, None);
        runner.action(action_id("book-0"));
        let commands = runner.page_turn(true);
        assert!(saved(&commands, RECENT).is_some(), "the page turn wrote it");
        runner.store_result(StoreResult::Saved {
            key: READING.into(),
        });
        runner.store_result(StoreResult::Denied(StoreError::TooFull));
        // Same page, nothing new in memory: the refused write is still owed.
        let commands = runner.lifecycle(Lifecycle::Background);
        assert!(
            saved(&commands, RECENT).is_some(),
            "leaving at the same page tried the refused write again"
        );
    }

    #[test]
    fn a_book_reopens_at_the_page_and_text_size_it_was_closed_at() {
        let mut runner = started_with(None, None);
        runner.action(action_id("book-0"));
        assert_eq!(runner.app().view, View::Reading);
        let mut record = None;
        for _ in 0..3 {
            record = saved(&runner.page_turn(true), READING).or(record);
            runner.store_result(StoreResult::Saved {
                key: READING.into(),
            });
            runner.store_result(StoreResult::Saved { key: RECENT.into() });
        }
        record = saved(
            &runner.action(action_id(kobo_read::action::LARGER)),
            READING,
        )
        .or(record);
        runner.store_result(StoreResult::Saved {
            key: READING.into(),
        });
        let left = runner.app().book.memory().cloned().expect("a book is open");
        assert!(left.at > 0, "three page turns left the book at its start");
        assert_ne!(left.scale, kobo_read::Memory::default().scale);
        record = saved(&runner.action(ActionId::BACK), READING).or(record);
        assert_eq!(runner.app().view, View::Home);
        let record = record.expect("closing a book wrote its place down");

        // Books restarts with only what the store kept.
        let mut runner = started_with(Some(record), None);
        runner.action(action_id("book-0"));
        let reopened = runner
            .app()
            .book
            .memory()
            .cloned()
            .expect("the book opened again");
        assert_eq!(reopened.at, left.at, "the book reopened at another page");
        assert_eq!(
            reopened.scale, left.scale,
            "the book reopened at another size"
        );
    }

    #[test]
    fn quick_page_turns_and_leaving_still_keep_the_last_page() {
        let mut runner = started_with(None, None);
        runner.action(action_id("book-0"));
        runner.page_turn(true);
        runner.page_turn(true);
        runner.lifecycle(Lifecycle::Background);
        let left = runner.app().book.memory().map(|memory| memory.at);
        // The second turn waited for the first write; its answer releases it.
        let commands = runner.store_result(StoreResult::Saved {
            key: READING.into(),
        });
        let record = saved(&commands, READING)
            .expect("the last page was written once the first write was kept");
        let mut runner = started_with(Some(record), None);
        runner.action(action_id("book-0"));
        assert_eq!(runner.app().book.memory().map(|memory| memory.at), left);
    }

    #[test]
    fn a_place_that_was_not_saved_offers_retry_saving_on_the_shelf_and_writes_it_again() {
        let mut runner = started_with(None, None);
        runner.action(action_id("book-0"));
        runner.page_turn(true);
        runner.store_result(StoreResult::Denied(kobo_sdk::StoreError::Unwritable));
        // The page turn also wrote down which book is open; that write is kept.
        runner.store_result(StoreResult::Saved { key: RECENT.into() });
        // Leaving the book tries once more; when that fails too, the shelf
        // is where the owner learns of it.
        runner.action(ActionId::BACK);
        let shelf =
            shown(runner.store_result(StoreResult::Denied(kobo_sdk::StoreError::Unwritable)));
        let drawn = words(&shelf);
        assert!(drawn.contains("could not save your place"), "{drawn}");
        assert!(drawn.contains("Retry saving"), "{drawn}");
        // The fix is on the banner that explains it, and the shelf still fits.
        let layout = shelf.layout_with(&CLARA_BW_METRICS, &Chrome::with_back(true));
        assert!(layout
            .nodes
            .iter()
            .any(|node| { node.kind == LayoutKind::BannerAction(action_id("retry-save")) }));
        let problems = shelf.validate(&CLARA_BW_METRICS);
        assert!(problems.is_empty(), "{problems:?}");
        let commands = runner.action(action_id("retry-save"));
        assert!(
            saved(&commands, READING).is_some(),
            "Retry saving writes the place now"
        );
        let retried = shown(commands);
        // Once the write is kept the panel does not offer it again. An answer
        // that changes nothing sends no new screen, so the last one shown is
        // what is on the panel.
        let kept = runner.store_result(StoreResult::Saved {
            key: READING.into(),
        });
        let on_panel = kept
            .into_iter()
            .rev()
            .find_map(|command| match command {
                Command::SetScreen(screen) => Some(screen),
                _ => None,
            })
            .unwrap_or(retried);
        assert!(!words(&on_panel).contains("Retry saving"));
    }

    #[test]
    fn books_that_open_here_come_before_those_that_open_in_the_kobo_reader() {
        let mut runner = AppRunner::new(Books::empty());
        runner.start();
        runner.device_result(DeviceResult::Library {
            entries: vec![
                entry("0/timetable.pdf", "Timetable", 5, 80, true),
                entry("n/uuid-piranesi", "Piranesi", 1, 0, false),
                entry("0/notes.md", "Notes", 2, 80, true),
            ],
            truncated: false,
        });
        let order = runner
            .app()
            .documents
            .iter()
            .map(|document| document.title.as_str())
            .collect::<Vec<_>>();
        assert_eq!(order, ["Timetable", "Notes", "Piranesi"]);
    }

    /// A card of `count` documents filed the way a managed library files
    /// them, an author to a folder and a book to a folder inside it. Every
    /// seventh is a PDF, which now opens here too.
    fn a_card_of(count: u32) -> Vec<LibraryEntry> {
        (0..count)
            .map(|n| {
                entry(
                    &format!(
                        "0/Library/Author {n:04}/Title {n:04} ({n})/Title {n:04} - Author {n:04}.epub"
                    ),
                    &format!("Title {n:04}"),
                    if n % 7 == 0 { 5 } else { 1 },
                    900_000 + n,
                    true,
                )
            })
            .collect()
    }

    #[test]
    fn a_listing_that_stopped_short_says_which_way_it_stopped() {
        let mut runner = AppRunner::new(Books::empty());
        runner.start();
        answer_start(&mut runner, None, None, None);
        let text = words(&shown(runner.device_result(DeviceResult::Library {
            entries: vec![entry("0/notes.md", "Notes", 2, 80, true)],
            truncated: true,
        })));
        assert!(text.contains("did not reach every folder"), "{text}");
        assert!(text.contains("Some books are not shown"), "{text}");

        let most = u32::try_from(kobo_sdk::permissions::library::MAX_ENTRIES).expect("a count");
        let mut runner = AppRunner::new(Books::empty());
        runner.start();
        answer_start(&mut runner, None, None, None);
        let home = shown(runner.device_result(DeviceResult::Library {
            entries: a_card_of(most),
            truncated: true,
        }));
        let text = words(&home);
        assert!(
            text.contains("Only the first 2,000 books are shown"),
            "{text}"
        );
        assert!(home.validate(&CLARA_BW_METRICS).is_empty());
    }

    #[test]
    fn a_card_of_two_thousand_books_is_shelved_whole_and_paged_to_its_last_book() {
        let mut runner = AppRunner::new(Books::empty());
        runner.start();
        answer_start(&mut runner, None, None, None);
        let home = shown(runner.device_result(DeviceResult::Library {
            entries: a_card_of(2_000),
            truncated: false,
        }));
        let text = words(&home);
        assert!(text.contains("2000 books"), "{text}");
        assert!(
            !text.contains("not shown"),
            "a whole listing was called partial: {text}"
        );
        assert!(home.validate(&CLARA_BW_METRICS).is_empty());

        let first = shown(runner.action(action_id("shelf-books")));
        assert_eq!(portrait_tiles(&first).len(), SHELF_PAGE);
        assert!(first.validate(&CLARA_BW_METRICS).is_empty());
        let second = words(&shown(runner.action(action_id(super::NEXT))));
        assert!(second.contains("Title 0008"), "{second}");

        // Straight to the far end, as three hundred taps on Next would.
        runner.app_mut().page = usize::MAX;
        let last = shown(runner.action(action_id(super::PREVIOUS)));
        let text = words(&last);
        assert!(text.contains("Title 1999"), "{text}");
        assert!(last.validate(&CLARA_BW_METRICS).is_empty());
        let final_book = runner
            .app()
            .documents
            .iter()
            .position(|document| document.title == "Title 1999")
            .expect("listed");
        let opening = runner.action(action_id(&format!("book-{final_book}")));
        assert!(
            requests(&opening)
                .iter()
                .any(|request| matches!(request, DeviceRequest::ReadLibrary { .. })),
            "the last book of a full card could not be tapped"
        );
    }

    #[test]
    fn what_books_learned_about_a_full_card_is_kept_in_parts_and_read_back_at_the_next_start() {
        let described: std::collections::BTreeMap<String, covers::Described> = a_card_of(2_000)
            .into_iter()
            .map(|entry| {
                (
                    entry.id,
                    covers::Described {
                        bytes: entry.bytes,
                        listed: entry.title.clone(),
                        title: Some(format!(
                            "{} and the rest of what its package calls it",
                            entry.title
                        )),
                        author: Some("An Author With A Name Of Ordinary Length".to_owned()),
                        cover: covers::Cover::Missing,
                    },
                )
            })
            .collect();
        let mut runner = AppRunner::new(Books::empty());
        runner.start();
        answer_start(&mut runner, None, None, None);
        runner.app_mut().described.clone_from(&described);
        runner.app_mut().record = super::Record::Changed;
        let kept: Vec<(String, Vec<u8>)> = runner
            .lifecycle(kobo_sdk::Lifecycle::Background)
            .into_iter()
            .filter_map(|command| match command {
                Command::Store(StoreRequest::Save { key, value })
                    if covers::described_part(&key).is_some() =>
                {
                    Some((key, value))
                }
                _ => None,
            })
            .collect();
        assert!(kept.len() > 1, "a record of 2,000 books fitted one value");
        assert!(kept
            .iter()
            .all(|(_, value)| value.len() <= kobo_sdk::MAX_STORE_VALUE));
        assert_eq!(kept[0].0, DESCRIBED);

        // The next start reads the first part with everything else, then
        // each further part on reading the one before, to the first that is
        // not there.
        let mut runner = AppRunner::new(Books::empty());
        runner.start();
        let mut parts = kept.into_iter().map(|(_, value)| value);
        for (key, value) in [
            (READING.to_owned(), None),
            (DESCRIBED.to_owned(), parts.next()),
            (RECENT.to_owned(), None),
            (articles::RECORD.to_owned(), None),
            (articles::HOSTS.to_owned(), None),
            (articles::PAIRING.to_owned(), None),
            (super::ORDER.to_owned(), None),
            (magazine::KEY.to_owned(), None),
            (super::days::KEY.to_owned(), None),
        ] {
            runner.store_result(StoreResult::Loaded { key, value });
        }
        nothing_printed(&mut runner);
        seen_left_unread(&mut runner);
        assert_eq!(
            runner.app().record,
            super::Record::Unread,
            "read before it was whole"
        );
        for index in 1.. {
            let value = parts.next();
            let last = value.is_none();
            runner.store_result(StoreResult::Loaded {
                key: covers::described_key(index),
                value,
            });
            if last {
                break;
            }
        }
        assert_eq!(runner.app().record, super::Record::Kept);
        assert_eq!(runner.app().described, described);
    }

    #[test]
    fn audio_launches_the_audiobook_library() {
        let mut runner = on_a_named_shelf(None);
        assert_eq!(
            runner.action(action_id("shelf-audio")),
            vec![kobo_sdk::Command::Launch("audiobook#shelf-audio".into())]
        );
    }

    /// Books on a card of four books, three of them read for their names
    /// and authors on an earlier start, with the Library shelf open.
    fn on_a_named_shelf(order: Option<&[u8]>) -> AppRunner<Books> {
        let books = [
            (
                "0/a.epub",
                "wuthering",
                "Wuthering Heights",
                "Emily Bront\u{eb}",
                1_000,
            ),
            (
                "0/b.epub",
                "jane",
                "Jane Eyre",
                "Charlotte Bront\u{eb}",
                1_001,
            ),
            ("0/c.epub", "sea", "The Open Sea", "A. Mariner", 1_002),
        ];
        let described: std::collections::BTreeMap<String, covers::Described> = books
            .iter()
            .map(|(id, listed, title, author, bytes)| {
                (
                    (*id).to_owned(),
                    covers::Described {
                        bytes: *bytes,
                        listed: (*listed).to_owned(),
                        title: Some((*title).to_owned()),
                        author: Some((*author).to_owned()),
                        cover: covers::Cover::Missing,
                    },
                )
            })
            .collect();
        let record = covers::encode_described(&described, kobo_sdk::MAX_STORE_VALUE)
            .map(|mut parts| parts.remove(0));
        let mut runner = AppRunner::new(Books::empty());
        runner.start();
        for (key, value) in [
            (READING, None),
            (DESCRIBED, record),
            (RECENT, None),
            (articles::RECORD, None),
            (articles::HOSTS, None),
            (articles::PAIRING, None),
            (super::ORDER, order.map(<[u8]>::to_vec)),
            (magazine::KEY, None),
            (super::days::KEY, None),
        ] {
            runner.store_result(StoreResult::Loaded {
                key: key.into(),
                value,
            });
        }
        nothing_printed(&mut runner);
        seen_left_unread(&mut runner);
        runner.store_result(StoreResult::Loaded {
            key: covers::described_key(1),
            value: None,
        });
        let mut entries: Vec<LibraryEntry> = books
            .iter()
            .map(|(id, listed, _, _, bytes)| entry(id, listed, 1, *bytes, true))
            .collect();
        entries.push(entry("0/d.md", "\u{c9}mile Zola, notes", 2, 80, true));
        runner.device_result(DeviceResult::Library {
            entries,
            truncated: false,
        });
        runner.action(action_id("shelf-books"));
        runner
    }

    fn titles(screen: &Screen) -> Vec<String> {
        portrait_tiles(screen)
            .into_iter()
            .map(|tile| tile.label)
            .collect()
    }

    /// Books started with the recent books and the marks the store kept,
    /// before any listing.
    fn started_knowing(seen: Option<&[&str]>, recent: &[covers::Recent]) -> AppRunner<Books> {
        let mut runner = AppRunner::new(Books::empty());
        runner.start();
        let marks = seen.map(|ids| {
            super::arrivals::encode(&ids.iter().map(|id| super::arrivals::mark(id)).collect())
        });
        let recent = (!recent.is_empty()).then(|| covers::encode_recent(recent));
        answer_start_seen(
            &mut runner,
            None,
            None,
            recent,
            StoreResult::Loaded {
                key: super::arrivals::SEEN.into(),
                value: marks,
            },
        );
        runner
    }

    fn letters(names: &[&str]) -> DeviceResult {
        DeviceResult::Library {
            entries: names
                .iter()
                .map(|name| entry(&format!("0/{name}.txt"), name, 4, 4_000, true))
                .collect(),
            truncated: false,
        }
    }

    /// The card listed afresh, as it is when a notice of something that is
    /// no longer there is tapped.
    fn listed_again(runner: &mut AppRunner<Books>, names: &[&str]) -> Vec<Command> {
        runner.open_document("0/gone since.txt".to_owned());
        runner.device_result(letters(names))
    }

    fn recent_ids(runner: &AppRunner<Books>) -> Vec<(String, bool)> {
        runner
            .app()
            .recent
            .iter()
            .map(|book| (book.id.clone(), book.opened()))
            .collect()
    }

    #[test]
    fn a_book_new_to_the_card_stands_first_in_recent_and_is_not_the_one_being_read() {
        let reading = covers::Recent {
            id: "0/Old.txt".to_owned(),
            page: 3,
            pages: 9,
        };
        let mut runner = started_knowing(Some(&["0/Old.txt"]), &[reading]);
        let listed = runner.device_result(letters(&["Arrived", "Old"]));
        assert_eq!(
            recent_ids(&runner),
            [
                ("0/Arrived.txt".to_owned(), false),
                ("0/Old.txt".to_owned(), true)
            ]
        );
        // Both records are written, so it is new once and not at every start.
        let marks = super::arrivals::decode(&saved(&listed, super::arrivals::SEEN).expect("marks"));
        assert!(marks.contains(&super::arrivals::mark("0/Arrived.txt")));
        assert_eq!(
            covers::decode_recent(&saved(&listed, RECENT).expect("recent")),
            runner.app().recent
        );
        // Home still offers the book that was being read, at its page.
        let home = words(&shown(listed));
        assert!(home.contains("Page 3 of 9"), "{home}");
        let app = runner.app();
        assert_eq!(
            app.current().map(|index| app.documents[index].id.as_str()),
            Some("0/Old.txt")
        );
        // A book that has only arrived has no percentage read.
        assert_eq!(app.percent_read("0/Arrived.txt"), None);
        let recent = shown(runner.action(action_id("shelf-recent")));
        assert_eq!(titles(&recent), ["Arrived", "Old"]);
        // And it leads the Library, ahead of what its title would give it.
        runner.action(ActionId::BACK);
        let library = shown(runner.action(action_id("shelf-books")));
        assert_eq!(titles(&library), ["Arrived", "Old"]);

        // The same listing again finds nothing new and writes nothing.
        let again = listed_again(&mut runner, &["Arrived", "Old"]);
        assert_eq!(runner.app().recent.len(), 2);
        assert!(saved(&again, super::arrivals::SEEN).is_none());
        assert!(saved(&again, RECENT).is_none());
    }

    #[test]
    fn the_first_start_that_keeps_marks_calls_nothing_on_the_card_new() {
        let mut runner = started_knowing(None, &[]);
        let listed = runner.device_result(letters(&["Jane Eyre", "Wuthering Heights"]));
        assert!(
            runner.app().recent.is_empty(),
            "a whole library was called new"
        );
        let marks = super::arrivals::decode(&saved(&listed, super::arrivals::SEEN).expect("marks"));
        assert_eq!(marks.len(), 2);
        // From then on, one that arrives is new.
        listed_again(&mut runner, &["Jane Eyre", "Villette", "Wuthering Heights"]);
        assert_eq!(recent_ids(&runner), [("0/Villette.txt".to_owned(), false)]);
    }

    #[test]
    fn opening_a_book_that_arrived_makes_it_the_book_being_read() {
        let mut runner = started_knowing(Some(&[]), &[]);
        runner.device_result(letters(&["Arrived"]));
        assert_eq!(recent_ids(&runner), [("0/Arrived.txt".to_owned(), false)]);
        assert_eq!(runner.app().current(), None);
        runner.action(action_id("shelf-recent"));
        runner.action(action_id("book-0"));
        runner.device_result(DeviceResult::LibraryDocument {
            id: "0/Arrived.txt".to_owned(),
            bytes: b"Dear M,\n\nThe hill behind the house is still green.".to_vec(),
        });
        assert_eq!(runner.app().view, View::Reading);
        runner.action(ActionId::BACK);
        assert_eq!(recent_ids(&runner), [("0/Arrived.txt".to_owned(), true)]);
        assert_eq!(runner.app().current(), Some(0));
    }

    #[test]
    fn a_folder_of_books_copied_over_at_once_never_pushes_out_one_that_was_opened() {
        let opened: Vec<covers::Recent> = (0..super::RECENT_LIMIT)
            .map(|index| covers::Recent {
                id: format!("0/Read {index:02}.txt"),
                page: 2,
                pages: 7,
            })
            .collect();
        let known: Vec<&str> = opened.iter().map(|book| book.id.as_str()).collect();
        let mut runner = started_knowing(Some(&known), &opened);
        let mut names: Vec<String> = (0..40).map(|index| format!("Copied {index:02}")).collect();
        names.extend((0..super::RECENT_LIMIT).map(|index| format!("Read {index:02}")));
        let names: Vec<&str> = names.iter().map(String::as_str).collect();
        runner.device_result(letters(&names));
        let recent = recent_ids(&runner);
        let arrived = recent.iter().filter(|(_, opened)| !opened).count();
        let kept = recent.iter().filter(|(_, opened)| *opened).count();
        assert_eq!(arrived, super::arrivals::KEPT);
        assert_eq!(kept, super::RECENT_LIMIT);
        assert_eq!(recent[0].0, "0/Copied 00.txt");
    }

    #[test]
    fn an_article_that_arrives_is_left_to_its_own_shelf() {
        let mut runner = started_knowing(Some(&[]), &[]);
        let listed = runner.device_result(DeviceResult::Library {
            entries: vec![entry(
                "0/Articles/A Long Read.epub",
                "A Long Read",
                1,
                4_000,
                true,
            )],
            truncated: false,
        });
        assert!(runner.app().recent.is_empty());
        // Marked as seen all the same, so it is not looked at again.
        assert!(saved(&listed, super::arrivals::SEEN).is_some());
    }

    #[test]
    fn nothing_is_called_new_until_the_store_has_said_what_was_seen_before() {
        // The listing lands first, as it can on a slow card.
        let mut runner = AppRunner::new(Books::empty());
        runner.start();
        let listed = runner.device_result(letters(&["Arrived", "Old"]));
        assert!(saved(&listed, super::arrivals::SEEN).is_none());
        assert!(runner.app().recent.is_empty());
        let marks = super::arrivals::encode(&[super::arrivals::mark("0/Old.txt")].into());
        answer_start_seen(
            &mut runner,
            None,
            None,
            None,
            StoreResult::Loaded {
                key: super::arrivals::SEEN.into(),
                value: Some(marks),
            },
        );
        assert_eq!(recent_ids(&runner), [("0/Arrived.txt".to_owned(), false)]);
    }

    #[test]
    fn a_name_is_compared_without_its_case_or_its_accents() {
        assert_eq!(super::folded("Charlotte BRONT\u{cb}"), "charlotte bronte");
        assert_eq!(super::folded("\u{c9}mile Zola"), "emile zola");
        assert_eq!(
            super::folded("Stra\u{df}e, \u{c6}on, \u{152}uvre"),
            "strasse, aeon, oeuvre"
        );
        assert_eq!(
            super::folded("Dvo\u{159}\u{e1}k \u{141}\u{f3}d\u{17a}"),
            "dvorak lodz"
        );
        // The same name with its marks as characters of their own.
        assert_eq!(super::folded("Bronte\u{308}"), "bronte");
        // Another script is left as it is, which still matches itself.
        assert_eq!(super::folded("\u{6751}\u{4e0a}"), "\u{6751}\u{4e0a}");
    }

    #[test]
    fn searching_the_library_finds_a_title_or_an_author_whatever_its_case_or_accents() {
        let mut runner = on_a_named_shelf(None);
        let field = runner.action(action_id(super::SEARCH));
        assert!(
            requests(&field)
                .iter()
                .any(|request| matches!(request, DeviceRequest::TypeText { .. })),
            "Search did not ask the runtime for its keyboard"
        );
        let found = shown(runner.type_text("BRONTE"));
        assert_eq!(titles(&found), ["Wuthering Heights", "Jane Eyre"]);
        let text = words(&found);
        assert!(text.contains("Clear"), "{text}");
        assert_eq!(
            found.top_bar.as_ref().map(|bar| bar.title.as_str()),
            Some("Search: BRONTE")
        );
        assert!(found.validate(&CLARA_BW_METRICS).is_empty());
        // Home still counts the whole library while its shelf is narrowed.
        assert_eq!(runner.app().members(Shelf::Library).len(), 4);

        for (typed, expected) in [
            // A title carrying an accent, typed without one.
            ("emile", vec!["\u{c9}mile Zola, notes"]),
            // Words from the title and the author, in either order.
            ("charlotte eyre", vec!["Jane Eyre"]),
            ("  open   SEA ", vec!["The Open Sea"]),
            // An accent typed where the name has none still finds it.
            ("\u{e9}yre", vec!["Jane Eyre"]),
        ] {
            runner.action(action_id(super::CLEAR_SEARCH));
            runner.action(action_id(super::SEARCH));
            let found = shown(runner.type_text(typed));
            assert_eq!(titles(&found), expected, "{typed:?}");
        }

        runner.action(action_id(super::CLEAR_SEARCH));
        runner.action(action_id(super::SEARCH));
        let nothing = shown(runner.type_text("xyzzy"));
        let text = words(&nothing);
        assert!(text.contains("Nothing found"), "{text}");
        assert!(text.contains("has xyzzy in it"), "{text}");
        assert!(text.contains("Clear"), "{text}");
    }

    #[test]
    fn back_undoes_a_search_before_it_leaves_the_shelf_and_backing_out_of_the_field_changes_nothing(
    ) {
        let mut runner = on_a_named_shelf(None);
        runner.action(action_id(super::SEARCH));
        let all = shown(runner.cancel_text());
        assert_eq!(
            titles(&all).len(),
            4,
            "backing out of the field narrowed the shelf"
        );
        assert_eq!(runner.app().view, View::Shelf(Shelf::Library));

        runner.action(action_id(super::SEARCH));
        assert_eq!(titles(&shown(runner.type_text("sea"))), ["The Open Sea"]);
        let cleared = shown(runner.action(ActionId::BACK));
        assert_eq!(titles(&cleared).len(), 4);
        assert_eq!(runner.app().view, View::Shelf(Shelf::Library));
        runner.action(ActionId::BACK);
        assert_eq!(runner.app().view, View::Home);
    }

    #[test]
    fn kobo_filters_combine_with_search_without_changing_the_library() {
        let mut runner = AppRunner::new(Books::empty());
        runner.start();
        answer_start(&mut runner, None, None, None);
        runner.device_result(DeviceResult::Library {
            entries: vec![
                entry("0/atlas.pdf", "Atlas", 5, 200, true),
                entry("0/sea.kepub.epub", "Sea", 6, 300, true),
                entry("n/cloud", "Cloud", 1, 0, false),
                entry("0/a.md", "Notes", 2, 80, true),
            ],
            truncated: false,
        });
        let shelf = shown(runner.action(action_id("shelf-kobo-reader")));
        assert!(words(&shelf).contains("2 books"));
        assert_eq!(titles(&shelf), ["Cloud", "Sea"]);
        runner.action(action_id(super::SORT));
        let ordered = runner.action(action_id("order-size"));
        assert_eq!(
            saved(&ordered, super::KOBO_ORDER).as_deref(),
            Some(&b"order-size"[..])
        );
        assert_eq!(titles(&shown(ordered)), ["Sea", "Cloud"]);
        runner.action(action_id(super::FILTER));
        let downloaded = shown(runner.action(action_id("filter-downloaded")));
        assert_eq!(titles(&downloaded), ["Sea"]);
        assert!(downloaded.validate(&CLARA_BW_METRICS).is_empty());
        runner.action(action_id(super::SEARCH));
        let empty = shown(runner.type_text("Cloud"));
        assert!(words(&empty).contains("No matching books"));
        let reset = empty
            .layout_with(&CLARA_BW_METRICS, &kobo_sdk::Chrome::measuring(true))
            .rect_of_action(action_id("reset-shelf"))
            .expect("Show all books");
        assert_eq!(reset.width, CLARA_BW_METRICS.control_width());
        assert_eq!(
            titles(&shown(runner.action(action_id("reset-shelf")))).len(),
            2
        );
        assert_eq!(
            titles(&shown(runner.action(action_id("filter-cloud")))),
            ["Cloud"]
        );
        runner.action(ActionId::BACK);
        let local = shown(runner.action(action_id("shelf-books")));
        assert_eq!(titles(&local).len(), 2);
        assert!(words(&local).contains("Recent first"));
        assert_eq!(
            titles(&shown(runner.action(action_id("filter-pdf")))),
            ["Atlas"]
        );
    }

    #[test]
    fn library_filters_keep_search_and_home_counts_independent() {
        let mut runner = on_a_named_shelf(None);
        assert_eq!(
            titles(&shown(runner.action(action_id("filter-epub")))).len(),
            3
        );
        runner.action(action_id(super::SEARCH));
        assert_eq!(titles(&shown(runner.type_text("bronte"))).len(), 2);
        assert_eq!(runner.app().members(Shelf::Library).len(), 4);
        runner.action(ActionId::BACK);
        assert_eq!(
            titles(&shown(runner.action(action_id("filter-documents")))),
            ["Émile Zola, notes"]
        );
    }

    #[test]
    fn the_library_stands_in_the_order_its_owner_chose_and_the_choice_is_kept() {
        let mut runner = on_a_named_shelf(None);
        let chosen = runner.action(action_id("order-title"));
        assert_eq!(
            saved(&chosen, super::ORDER).as_deref(),
            Some(&b"order-title"[..]),
            "the choice was not kept"
        );
        let by_title = shown(chosen);
        assert_eq!(
            titles(&by_title),
            [
                "\u{c9}mile Zola, notes",
                "Jane Eyre",
                "The Open Sea",
                "Wuthering Heights"
            ]
        );
        assert_eq!(runner.app().library.order, super::Order::Title);
        assert!(words(&by_title).contains("By title"));
        let menu = shown(runner.action(action_id(super::SORT)));
        for label in ["Recent", "Title", "Author", "Largest"] {
            assert!(words(&menu).contains(label));
        }
        let issues = by_title.validate(&CLARA_BW_METRICS);
        assert!(issues.is_empty(), "{issues:?}");

        let by_author = shown(runner.action(action_id("order-author")));
        // By the name as it is written, then the book with none.
        assert_eq!(
            titles(&by_author),
            [
                "The Open Sea",
                "Jane Eyre",
                "Wuthering Heights",
                "\u{c9}mile Zola, notes"
            ]
        );

        // The next start puts the shelf back the way it was left.
        let mut runner = on_a_named_shelf(Some(b"order-author"));
        assert_eq!(runner.app().library.order, super::Order::Author);
        runner.action(action_id("order-title"));
        let again = shown(runner.action(action_id("order-author")));
        assert_eq!(titles(&again)[0], "The Open Sea");
        // A value this build has no order for leaves the shelf alone.
        let runner = on_a_named_shelf(Some(b"order-by-colour"));
        assert_eq!(runner.app().library.order, super::Order::Recent);
    }

    #[test]
    fn a_search_keeps_the_order_the_shelf_stands_in() {
        let mut runner = on_a_named_shelf(Some(b"order-title"));

        runner.action(action_id(super::SEARCH));
        let found = shown(runner.type_text("e"));
        assert_eq!(
            titles(&found),
            [
                "\u{c9}mile Zola, notes",
                "Jane Eyre",
                "The Open Sea",
                "Wuthering Heights"
            ]
        );
    }

    /// The screens Books drew in `commands`, in words.
    fn drawn(commands: &[Command]) -> Vec<String> {
        commands
            .iter()
            .filter_map(|command| match command {
                Command::SetScreen(screen) => Some(words(screen)),
                _ => None,
            })
            .collect()
    }

    /// What the store holds for a reader paired with a computer, answered in
    /// the order Books asks. Without a computer the reader is told it has no
    /// books; with one it is shown an Articles tile and nothing else.
    fn answer_start_paired(runner: &mut AppRunner<Books>, computer: bool) -> Vec<Command> {
        let pairing = computer.then(|| b"192.168.1.10:9331|abc234".to_vec());
        let mut commands = Vec::new();
        for (key, value) in [
            (READING, None),
            (DESCRIBED, None),
            (RECENT, None),
            (articles::RECORD, None),
            (articles::HOSTS, None),
            (articles::PAIRING, pairing),
            (super::ORDER, None),
            (magazine::KEY, None),
            (super::days::KEY, None),
        ] {
            commands.extend(runner.store_result(StoreResult::Loaded {
                key: key.into(),
                value,
            }));
        }
        commands.extend(nothing_printed(runner));
        commands.extend(runner.store_result(StoreResult::Loaded {
            key: super::arrivals::SEEN.into(),
            value: None,
        }));
        commands
    }

    #[test]
    fn opening_scans_once_and_even_a_quick_return_refreshes_the_shelf() {
        let mut runner = AppRunner::new(Books::empty());
        let scans = |commands: Vec<Command>| {
            commands
                .iter()
                .filter(|command| matches!(command, Command::Device(DeviceRequest::ListLibrary)))
                .count()
        };
        assert_eq!(scans(runner.start()), 1);
        assert!(runner.lifecycle(Lifecycle::Foreground).is_empty());
        runner.lifecycle(Lifecycle::Background);
        assert_eq!(scans(runner.lifecycle(Lifecycle::Foreground)), 1);
    }

    #[test]
    fn books_draws_no_shelf_until_the_card_has_been_listed() {
        for computer in [true, false] {
            let mut runner = AppRunner::new(Books::empty());
            let mut early = runner.start();
            early.extend(answer_start_paired(&mut runner, computer));
            assert_eq!(drawn(&early), Vec::<String>::new(), "paired: {computer}");

            let listed = drawn(&runner.device_result(letters(&["A Long Letter"])));
            assert_eq!(listed.len(), 1, "paired: {computer}: {listed:?}");
            assert!(listed[0].contains("A Long Letter"), "{listed:?}");
        }
    }

    #[test]
    fn a_card_listed_before_the_store_answers_waits_for_it_and_is_then_drawn_once() {
        for computer in [true, false] {
            let mut runner = AppRunner::new(Books::empty());
            let mut early = runner.start();
            early.extend(runner.device_result(letters(&["A Long Letter"])));
            assert_eq!(drawn(&early), Vec::<String>::new(), "paired: {computer}");

            let answered = drawn(&answer_start_paired(&mut runner, computer));
            assert_eq!(answered.len(), 1, "paired: {computer}: {answered:?}");
            assert!(answered[0].contains("A Long Letter"), "{answered:?}");
        }
    }

    #[test]
    fn a_store_that_refuses_every_question_still_leaves_a_shelf() {
        let mut runner = AppRunner::new(Books::empty());
        let mut commands = runner.start();
        for _ in 0..13 {
            commands
                .extend(runner.store_result(StoreResult::Denied(kobo_sdk::StoreError::Unwritable)));
        }
        assert_eq!(drawn(&commands), Vec::<String>::new());
        let listed = drawn(&runner.device_result(letters(&["A Long Letter"])));
        assert!(
            listed
                .last()
                .is_some_and(|text| text.contains("A Long Letter")),
            "{listed:?}"
        );
    }

    #[test]
    fn an_empty_library_says_how_to_add_books() {
        let mut runner = AppRunner::new(Books::empty());
        runner.start();
        answer_start(&mut runner, None, None, None);
        let text = words(&shown(nothing_listed(&mut runner)));
        assert!(
            text.contains("Send from computer") && text.contains("USB"),
            "{text}"
        );
        let guide = runner.action(action_id(kobo_sdk::places::SEND_GUIDE));
        assert!(
            guide.iter().any(|command| matches!(command,
            Command::Launch(place) if place == "settings#library-send-guide")),
            "{guide:?}"
        );
        let store = runner.action(action_id(super::CLASSICS));
        assert!(
            store.iter().any(|command| matches!(command,
                Command::Launch(place) if place == "store#app-gutenbird")),
            "{store:?}"
        );
    }

    #[test]
    fn a_library_that_could_not_be_listed_offers_to_try_again() {
        let mut runner = AppRunner::new(Books::empty());
        runner.start();
        answer_start(&mut runner, None, None, None);
        let screen = shown(runner.device_result(DeviceResult::Failed(DeviceError::Backend)));
        let text = words(&screen);
        assert!(text.contains("could not be read"), "{text}");
        assert!(!text.contains("No books yet"), "{text}");
        let commands = runner.action(action_id("relist"));
        assert!(commands
            .iter()
            .any(|command| matches!(command, Command::Device(DeviceRequest::ListLibrary))));
    }

    #[test]
    fn an_article_a_notice_announced_opens_once_a_listing_that_names_it_arrives() {
        let mut runner = AppRunner::new(Books::empty());
        runner.start();
        let asked = runner.open_document("0/Articles/river.epub".to_owned());
        assert!(asked
            .iter()
            .any(|command| matches!(command, Command::Device(DeviceRequest::ListLibrary))));
        let opened = runner.device_result(DeviceResult::Library {
            entries: vec![
                entry("0/sea.epub", "sea", 1, 100, true),
                entry("0/Articles/river.epub", "river", 1, 100, true),
            ],
            truncated: false,
        });
        assert!(opened.iter().any(|command| matches!(
            command,
            Command::Device(DeviceRequest::ReadLibrary { id }) if id == "0/Articles/river.epub"
        )));
    }

    #[test]
    fn back_from_a_page_closes_the_book_rather_than_leaving_books() {
        let mut runner = started_with(None, None);
        runner.action(action_id("shelf-books"));
        let page = shown(runner.action(action_id("book-0")));
        assert_eq!(runner.app().view, View::Reading);
        // The device decides from the screen alone whether Back is offered to
        // Books or taken to the launcher, and one that does not claim it goes.
        assert!(
            page.owns_back,
            "Back from a page went to the launcher with the book still open"
        );
        runner.action(ActionId::BACK);
        assert_eq!(runner.app().view, View::Shelf(super::Shelf::Library));
    }

    #[test]
    fn an_article_opened_from_its_notice_is_titled_by_its_package_and_closes_onto_its_shelf() {
        let mut runner = AppRunner::new(Books::empty());
        runner.start();
        answer_start(&mut runner, None, None, None);
        let id = "0/Articles/Electronic paper (3).epub";
        // Tapped over Books itself, so its own shelf is what Back leads to.
        runner.action(action_id(Shelf::Articles.name()));
        runner.open_document(id.to_owned());
        runner.device_result(DeviceResult::Library {
            entries: vec![entry(id, "Electronic paper (3)", 1, 100, true)],
            truncated: false,
        });
        let bytes = kobo_doc::epub::write(
            "Electronic paper",
            None,
            &[kobo_doc::epub::Chapter {
                title: "Electronic paper".to_owned(),
                body: "<p>A display that reflects light like paper.</p>".to_owned(),
            }],
        )
        .expect("a book");
        // Books reads the new article once for the shelf and once to open
        // it; the second answer opens it.
        let mut page = None;
        for _ in 0..2 {
            let commands = runner.device_result(DeviceResult::LibraryDocument {
                id: id.to_owned(),
                bytes: bytes.clone(),
            });
            if runner.app().view == View::Reading {
                page = Some(shown(commands));
                break;
            }
        }
        let page = page.expect("the article opened");
        assert_eq!(runner.app().view, View::Reading);
        assert_eq!(runner.app().open_title.as_deref(), Some("Electronic paper"));
        assert!(page.owns_back);
        runner.action(ActionId::BACK);
        assert_eq!(runner.app().view, View::Shelf(Shelf::Articles));
    }

    /// Notifications, then an article, then Back once went to the list of
    /// articles, which nobody had been looking at.
    #[test]
    fn back_from_an_article_opened_from_elsewhere_leaves_books_and_from_its_menu_does_not() {
        let mut runner = AppRunner::new(Books::empty());
        runner.start();
        answer_start(&mut runner, None, None, None);
        let id = "0/Articles/paper.epub";
        runner.open_document(id.to_owned());
        runner.device_result(DeviceResult::Library {
            entries: vec![entry(id, "paper", 1, 100, true)],
            truncated: false,
        });
        let chapter = kobo_doc::epub::Chapter {
            title: "Paper".to_owned(),
            body: "<p>A display that reflects light like paper.</p>".to_owned(),
        };
        let bytes = kobo_doc::epub::write("Paper", None, &[chapter]).expect("a book");
        let mut page = None;
        for _ in 0..2 {
            let commands = runner.device_result(DeviceResult::LibraryDocument {
                id: id.to_owned(),
                bytes: bytes.clone(),
            });
            if runner.app().view == View::Reading {
                page = Some(shown(commands));
                break;
            }
        }
        // Not claimed, so the runtime takes the owner to where they were.
        assert!(!page.expect("the article opened").owns_back);
        // The panel over the page is the page's own, and Back closes it.
        let panel = shown(runner.action(action_id(kobo_read::action::CONTROLS)));
        assert!(panel.owns_back);
        assert!(!shown(runner.action(ActionId::BACK)).owns_back);
        assert_eq!(runner.app().view, View::Reading);
        // Closed by its own control it goes to the same place.
        let left = runner.action(action_id(kobo_read::action::CLOSE));
        assert!(left
            .iter()
            .any(|command| matches!(command, Command::Launch(app) if app == "launcher")));
        // Books itself opens on its shelves the next time.
        assert_ne!(runner.app().view, View::Reading);
    }

    #[test]
    fn an_article_deleted_after_its_notice_leaves_books_on_its_shelf() {
        let mut runner = AppRunner::new(Books::empty());
        runner.start();
        runner.open_document("0/Articles/gone.epub".to_owned());
        let shelf = runner.device_result(DeviceResult::Library {
            entries: vec![entry("0/sea.epub", "sea", 1, 100, true)],
            truncated: false,
        });
        assert!(!shelf
            .iter()
            .any(|command| matches!(command, Command::Device(DeviceRequest::ReadLibrary { id }) if id.contains("gone"))));
        assert_eq!(runner.app().view, View::Shelf(Shelf::Articles));
    }

    #[test]
    fn an_article_a_newer_clip_replaced_opens_on_its_first_page_at_the_size_it_had() {
        let mut books = Books::empty();
        let mut context = kobo_sdk::Context::default();
        let river = "0/Articles/river.epub";
        let sea = "0/Articles/sea.epub";
        books.articles.loaded = true;
        for id in [river, sea] {
            books
                .articles
                .kept
                .insert(id.to_owned(), kept(1_000, true, false));
        }
        books.progress.load(StoreResult::Loaded {
            key: READING.into(),
            value: None,
        });
        let larger = kobo_ui::TextScale::default()
            .larger()
            .expect("there is a larger size");
        let left = kobo_read::Memory {
            at: 40,
            within: 12,
            scale: larger,
            ..kobo_read::Memory::default()
        };
        for id in [river, sea] {
            books
                .progress
                .keep(&mut context, super::position_id(id), left.clone());
        }
        // The river was clipped again and came back larger; the sea did not.
        books.on_listing(
            &mut context,
            vec![
                entry(river, "river", 1, 140, true),
                entry(sea, "sea", 1, 100, true),
            ],
            false,
        );
        let river_now = books.progress.memory(&super::position_id(river));
        assert_eq!((river_now.at, river_now.within), (0, 0));
        assert_eq!(river_now.scale, larger, "the size chosen for it stays");
        assert_eq!(books.progress.memory(&super::position_id(sea)), left);
        assert!(books.articles.kept[river].read, "still marked read");
        assert!(books.articles.renewed.is_empty());
    }

    #[test]
    fn a_replaced_article_waits_for_the_record_of_places_before_its_place_is_reset() {
        let mut books = Books::empty();
        let mut context = kobo_sdk::Context::default();
        let river = "0/Articles/river.epub";
        books.articles.loaded = true;
        books
            .articles
            .kept
            .insert(river.to_owned(), kept(1_000, false, false));
        books.on_listing(
            &mut context,
            vec![entry(river, "river", 1, 140, true)],
            false,
        );
        assert!(books.articles.renewed.contains(river));
        // An article seen for the first time has no old place to reset.
        books.on_listing(
            &mut context,
            vec![
                entry(river, "river", 1, 140, true),
                entry("0/Articles/new.epub", "new", 1, 90, true),
            ],
            false,
        );
        assert_eq!(books.articles.renewed.len(), 1);
        books.on_load(
            &mut context,
            READING,
            StoreResult::Loaded {
                key: READING.into(),
                value: None,
            },
        );
        assert!(books.articles.renewed.is_empty());
    }

    fn article(name: &str, title: &str) -> Document {
        Document {
            id: format!("0/Articles/{name}.epub"),
            title: title.to_owned(),
            listed: title.to_owned(),
            author: None,
            kind: Kind::Epub,
            preview: title.to_owned(),
            on_card: true,
            bytes: 100,
            body: Some(format!("{title}. The river found its way to the sea.")),
        }
    }

    fn kept(saved: u64, read: bool, archived: bool) -> articles::Kept {
        articles::Kept {
            bytes: 100,
            site: Some("example.org".to_owned()),
            saved: Some(saved),
            described: true,
            read,
            archived,
            picture: None,
            words: None,
        }
    }

    /// Books on the Articles shelf as a magazine, with every file it asks for
    /// answered: `a_picture` in each, or a file that cannot be read.
    fn a_magazine(mut books: Books, colour: bool, readable: bool) -> (AppRunner<Books>, Screen) {
        books.magazine.on = true;
        books.view = View::Shelf(Shelf::Articles);
        let mut runner = AppRunner::new(books).showing_colour(colour);
        let started = runner.start();
        let screen = turn_the_pages(&mut runner, started, readable);
        (runner, screen)
    }

    /// Articles is beside Library on the bar. Back used to lead into Library
    /// whatever was open before, which is nowhere the owner had been.
    #[test]
    fn back_from_the_articles_goes_home_and_not_into_the_library() {
        let mut books = with_articles();
        books.pages.drawn_in_tests = true;
        books.magazine.on = true;
        books.view = View::Shelf(Shelf::Articles);
        let mut runner = AppRunner::new(books);
        let started = runner.start();
        turn_the_pages(&mut runner, started, true);
        let went = runner.action(ActionId::BACK);
        assert_eq!(went, vec![Command::Launch("launcher".into())]);
        assert_eq!(runner.app().view, View::Shelf(Shelf::Articles));
    }

    /// A shelf is one picture with its title in it. Asking for Back had the
    /// runtime put a bar of its own, saying "books", over that title.
    #[test]
    fn a_filter_or_a_search_puts_no_second_title_over_the_shelf() {
        let mut books = Books::empty();
        books.documents = fixtures();
        books.pages.drawn_in_tests = true;
        books.view = View::Shelf(Shelf::Library);
        let mut runner = AppRunner::new(books);
        let started = runner.start();
        turn_the_pages(&mut runner, started, true);
        let filtered = runner.action(action_id("filter-epub"));
        let filtered = turn_the_pages(&mut runner, filtered, true);
        assert_eq!(runner.app().library.filter, super::Filter::Epub);
        assert!(filtered.top_bar.is_none(), "this is the drawn shelf");
        assert!(!filtered.owns_back);
        runner.action(action_id(super::SEARCH));
        let found = runner.type_text("e");
        let found = turn_the_pages(&mut runner, found, true);
        assert_eq!(runner.app().library.query, "e");
        assert!(found.top_bar.is_none(), "this is the drawn shelf");
        assert!(!found.owns_back);
        runner.action(action_id(super::CLEAR_SEARCH));
        assert!(runner.app().library.query.is_empty());
    }

    /// The buttons that turn a shelf stand under it, and what makes room for
    /// them is one book fewer and not a book under a button.
    #[test]
    fn a_shelf_longer_than_a_page_loses_no_book_to_the_buttons_that_turn_it() {
        let runner = AppRunner::new(with_articles());
        let context = runner.context();
        for pile in [Shelf::Library, Shelf::Recent, Shelf::Articles] {
            let alone = (1..60)
                .take_while(|count| Books::default().drawn_pages(&context, pile, *count).len() == 1)
                .count();
            assert!(alone > 4, "{pile:?}: {alone}");
            for count in 1..60 {
                let pages = Books::default().drawn_pages(&context, pile, count);
                assert_eq!(pages.concat(), (0..count).collect::<Vec<_>>(), "{pile:?}");
                assert!(pages.iter().all(|page| page.len() <= alone), "{pile:?}");
            }
        }
    }

    /// A finger held where there is no article used to be looked up on the
    /// last page drawn, which was the library's, and brought up a book.
    #[test]
    fn a_finger_held_between_two_articles_brings_up_no_book_from_the_shelf_before() {
        let mut books = with_articles();
        books
            .documents
            .extend((0..9).map(|n| article(&format!("more{n}"), &format!("One more, number {n}"))));
        for (nth, book) in fixtures().into_iter().cycle().take(6).enumerate() {
            let id = format!("test/{nth}.epub");
            books.documents.push(Document { id, ..book });
        }
        books.pages.drawn_in_tests = true;
        books.magazine.on = true;
        books.view = View::Shelf(Shelf::Library);
        let mut runner = AppRunner::new(books);
        let started = runner.start();
        turn_the_pages(&mut runner, started, true);
        let went = runner.action(action_id(kobo_sdk::Place::Articles.action()));
        let mut screen = turn_the_pages(&mut runner, went, true);
        let (mut on_one, mut between) = (0, 0);
        for _ in 0..12 {
            let layout = screen.layout_for(&CLARA_BW_METRICS);
            for y in (320..1400).step_by(90) {
                for x in (380..700).step_by(4) {
                    let Some(held) = layout.hit_hold(x, y) else {
                        continue;
                    };
                    runner.action(held);
                    let Some(id) = runner.app().held.open.clone() else {
                        between += 1;
                        continue;
                    };
                    on_one += 1;
                    assert!(id.contains("/Articles/"), "{id} at {x},{y}");
                    runner.action(kobo_sdk::ActionId::BACK);
                }
            }
            let turned = runner.action(action_id("next"));
            if turned.iter().any(|c| matches!(c, Command::SetScreen(_))) {
                screen = turn_the_pages(&mut runner, turned, true);
            }
        }
        assert!(on_one > 0 && between > 0, "{on_one} and {between}");
    }

    /// Answers every file asked for from `commands` on, and gives back the
    /// last screen shown.
    fn turn_the_pages(
        runner: &mut AppRunner<Books>,
        mut commands: Vec<Command>,
        readable: bool,
    ) -> Screen {
        let mut screen = None;
        for _ in 0..40 {
            let mut asked = None;
            for command in std::mem::take(&mut commands) {
                match command {
                    Command::SetScreen(shown) => screen = Some(shown),
                    Command::Device(DeviceRequest::ReadLibrary { id }) => asked = Some(id),
                    _ => {}
                }
            }
            let Some(id) = asked else {
                return screen.expect("a screen");
            };
            commands = runner.device_result(if readable {
                DeviceResult::LibraryDocument {
                    id,
                    bytes: a_book_with_a_cover(),
                }
            } else {
                DeviceResult::Failed(kobo_sdk::DeviceError::NotFound)
            });
        }
        panic!("the magazine never stopped asking for files");
    }

    fn has_a_page(screen: &Screen) -> bool {
        screen
            .nodes
            .iter()
            .any(|node| matches!(node, kobo_ui::Node::Picture { .. }))
    }

    #[test]
    fn the_articles_shelf_is_a_magazine_whose_bar_waits_for_a_tap_at_the_top() {
        for colour in [false, true] {
            let (_, screen) = a_magazine(with_articles(), colour, true);
            assert!(has_a_page(&screen), "colour: {colour}");
            assert!(screen.auto_hide_top_bar);
            assert!(words(&screen).contains("List view"));
        }
    }

    #[test]
    fn an_article_that_cannot_be_read_still_has_its_place_in_the_magazine() {
        let (_, screen) = a_magazine(with_articles(), false, false);
        assert!(has_a_page(&screen), "{}", words(&screen));
    }

    #[test]
    fn articles_open_as_the_magazine_until_the_owner_has_chosen_the_list() {
        for (chosen, pages) in [
            (None, true),
            (Some("magazine"), true),
            (Some("list"), false),
        ] {
            let mut books = with_articles();
            books.magazine = magazine::State::default();
            books.view = View::Shelf(Shelf::Articles);
            let mut runner = AppRunner::new(books);
            let mut commands = runner.start();
            // Answered in the order they were asked for.
            for key in [
                READING,
                DESCRIBED,
                RECENT,
                articles::RECORD,
                articles::HOSTS,
                articles::PAIRING,
                super::ORDER,
                magazine::KEY,
                super::days::KEY,
            ] {
                commands.extend(
                    runner.store_result(StoreResult::Loaded {
                        key: key.into(),
                        value: chosen
                            .filter(|_| key == magazine::KEY)
                            .map(|name| name.as_bytes().to_vec()),
                    }),
                );
            }
            let screen = turn_the_pages(&mut runner, commands, true);
            assert_eq!(has_a_page(&screen), pages, "{chosen:?}");
        }
    }

    #[test]
    fn the_magazine_and_the_list_lead_to_each_other_and_the_last_used_is_kept() {
        let mut books = with_articles();
        books.view = View::Shelf(Shelf::Articles);
        let mut runner = AppRunner::new(books);
        runner.start();
        let turned = runner.action(action_id("articles-magazine"));
        assert_eq!(saved(&turned, magazine::KEY), Some(b"magazine".to_vec()));
        let screen = turn_the_pages(&mut runner, turned, true);
        assert!(has_a_page(&screen));
        let back = runner.action(action_id("articles-list"));
        assert_eq!(saved(&back, magazine::KEY), Some(b"list".to_vec()));
        assert!(!has_a_page(&shown(back)));
    }

    #[test]
    fn every_article_is_met_by_turning_the_magazine_to_its_last_page() {
        let mut books = with_articles();
        let more: Vec<Document> = (0..9)
            .map(|n| article(&format!("more{n}"), &format!("One more, number {n}")))
            .collect();
        books.documents.extend(more);
        let (mut runner, _) = a_magazine(books, false, true);
        for _ in 0..12 {
            let turned = runner.action(action_id("next"));
            if turned.iter().any(|c| matches!(c, Command::SetScreen(_))) {
                turn_the_pages(&mut runner, turned, true);
            }
        }
        let books = runner.app();
        let met: std::collections::BTreeSet<String> = books.on_panel.iter().cloned().collect();
        assert!(!met.is_empty(), "the last page shows an article");
        assert!(books.page > 1, "stopped at page {}", books.page);
    }

    #[test]
    fn every_article_on_a_shared_page_can_be_tapped_the_one_at_the_top_included() {
        let mut books = with_articles();
        books
            .documents
            .extend((0..9).map(|n| article(&format!("more{n}"), &format!("One more, number {n}"))));
        let (mut runner, mut screen) = a_magazine(books, false, true);
        let mut shared = 0;
        for _ in 0..12 {
            let books = runner.app();
            let ids = books.on_panel.len();
            let layout = screen.layout_for(&CLARA_BW_METRICS);
            let tapped = (0..books.documents.len())
                .filter(|row| {
                    let action = action_id(&format!("article-{row}"));
                    layout.rect_of_action(action).is_some_and(|rect| {
                        let middle = (rect.x + rect.width / 2, rect.y + rect.height / 2);
                        layout.hit_test(middle.0, middle.1) == Some(action)
                    })
                })
                .count();
            if ids > 1 {
                shared += 1;
                assert_eq!(tapped, ids, "page {}", books.page);
            }
            let turned = runner.action(action_id("next"));
            if turned.iter().any(|c| matches!(c, Command::SetScreen(_))) {
                screen = turn_the_pages(&mut runner, turned, true);
            }
        }
        assert!(shared > 0, "no page was shared");
    }

    #[test]
    fn a_tap_near_either_side_of_a_shared_page_turns_it_and_opens_nothing() {
        let mut books = with_articles();
        books
            .documents
            .extend((0..9).map(|n| article(&format!("more{n}"), &format!("One more, number {n}"))));
        let (mut runner, mut screen) = a_magazine(books, false, true);
        let mut shared = 0;
        for _ in 0..12 {
            if runner.app().on_panel.len() > 1 {
                shared += 1;
                let layout = screen.layout_for(&CLARA_BW_METRICS);
                for y in (200..1400).step_by(100) {
                    for x in [20, 120, 210] {
                        let at = |x| layout.hit_test(x, y).or_else(|| layout.hit_page_turn(x, y));
                        assert_eq!(at(x), Some(action_id("previous")), "{x},{y}");
                        assert_eq!(at(1071 - x), Some(action_id("next")), "{x},{y}");
                    }
                }
            }
            let turned = runner.action(action_id("next"));
            if turned.iter().any(|c| matches!(c, Command::SetScreen(_))) {
                screen = turn_the_pages(&mut runner, turned, true);
            }
        }
        assert!(shared > 0, "no page was shared");
    }

    #[test]
    fn the_archive_is_the_last_row_of_the_list_once_something_is_in_it() {
        let mut books = with_articles();
        books.view = View::Shelf(Shelf::Articles);
        let context = Context::default();
        assert!(books.archived_row(Shelf::Articles).is_none());
        books
            .articles
            .kept
            .get_mut("0/Articles/read.epub")
            .expect("kept")
            .archived = true;
        let screen = books.article_shelf(&mut Context::default(), Shelf::Articles);
        let said = words(&screen);
        assert!(
            said.contains("Archived") && said.contains("1 article"),
            "{said}"
        );
        drop(context);
        let mut runner = AppRunner::new(books);
        runner.start();
        assert!(
            words(&shown(runner.action(action_id(super::ARCHIVED)))).contains("One already read")
        );
    }

    /// Books with three articles and one book, every record already read, and
    /// the owner's choice of the list over the magazine.
    #[test]
    fn home_progress_waits_until_leaving_the_reader() {
        let mut books = with_articles();
        books.starting = false;
        books.arrivals.listed = true;
        books.arrivals.recent_read = true;
        books.view = View::Reading;
        let mut cx = Context::default();
        books.read_next(&mut cx);
        assert!(saved(&cx.take_commands(), kobo_ui::on_home::WORDS).is_none());
        books.on_background(&mut cx);
        assert!(saved(&cx.take_commands(), kobo_ui::on_home::WORDS).is_some());
    }

    #[test]
    fn removing_a_read_article_keeps_its_words_before_forgetting_it() {
        for early in [false, true] {
            let mut books = with_articles();
            let mut cx = Context::default();
            let days = StoreResult::Loaded {
                key: super::days::KEY.into(),
                value: None,
            };
            if early {
                books.days_loaded(&mut cx, &days);
            }
            books.arrivals.listed = true;
            let id = "0/Articles/read.epub";
            books.articles.kept.get_mut(id).unwrap().words = Some(501);
            books.documents.retain(|d| d.id != id);
            books.take_articles(false);
            books.save_articles(&mut cx);
            if !early {
                assert!(cx.take_commands().is_empty());
                books.days_loaded(&mut cx, &days);
            }
            let cmds = cx.take_commands();
            assert!(
                matches!(cmds.first(),Some(Command::Store(StoreRequest::Save{key,..})) if key==super::days::KEY)
            );
            assert!(saved(&cmds, super::days::KEY).unwrap().starts_with(
                b"0	1	501
"
            ));
            assert!(saved(&cmds, &super::articles::part_key(0)).is_some());
        }
    }

    #[test]
    fn counting_words_stops_on_sleep_and_continues_on_resume() {
        let mut books = with_articles();
        let mut cx = Context::default();
        books.view = View::Stats;
        books.wanted.clear();
        for kept in books.articles.kept.values_mut() {
            kept.read = true;
            kept.words = None;
        }
        assert!(books.count_next(&mut cx));
        let id = books.counting.clone().unwrap();
        books.on_suspend(&mut cx);
        assert!(books.counted(&mut cx, &id, None));
        assert!(books.counting.is_none());
        books.on_resume(&mut cx);
        assert!(books.counting.is_some());
    }

    fn with_articles() -> Books {
        let mut books = Books::empty();
        books.magazine.on = false;
        let mut documents = vec![
            article("old", "An old unread one"),
            article("new", "A new unread one"),
            article("read", "One already read"),
        ];
        documents.extend(fixtures().into_iter().take(1));
        books.take_documents(documents);
        books.articles.loaded = true;
        books.record = super::Record::Kept;
        for (name, kept) in [
            ("old", kept(1_000, false, false)),
            ("new", kept(9_000, false, false)),
            ("read", kept(20_000, true, false)),
        ] {
            books
                .articles
                .kept
                .insert(format!("0/Articles/{name}.epub"), kept);
        }
        books
    }

    fn index_of(books: &Books, title: &str) -> usize {
        books
            .documents
            .iter()
            .position(|document| document.title == title)
            .expect("a document with that title")
    }

    /// An article's place on a shelf, which is what its row is named by.
    fn row_of(books: &Books, shelf: Shelf, title: &str) -> usize {
        titles_on(books, shelf)
            .iter()
            .position(|shown| shown == title)
            .expect("the article is on that shelf")
    }

    fn titles_on(books: &Books, shelf: Shelf) -> Vec<String> {
        books
            .members(shelf)
            .into_iter()
            .map(|index| books.documents[index].title.clone())
            .collect()
    }

    #[test]
    fn articles_have_a_shelf_of_their_own_with_unread_first_and_the_newest_first() {
        let books = with_articles();
        assert_eq!(
            titles_on(&books, Shelf::Articles),
            ["A new unread one", "An old unread one", "One already read"]
        );
        assert_eq!(titles_on(&books, Shelf::Library), ["The Open Sea"]);
    }

    #[test]
    fn the_articles_shelf_lists_each_with_its_site_and_offers_sync() {
        let mut books = with_articles();
        books.view = View::Shelf(Shelf::Articles);
        let mut runner = AppRunner::new(books);
        let screen = shown(runner.start());
        let said = words(&screen);
        assert!(said.contains("A new unread one"), "{said}");
        assert!(said.contains("example.org"), "{said}");
        assert!(said.contains("Sync"), "{said}");
        assert!(
            !said.contains("The Open Sea"),
            "a book is not an article: {said}"
        );
    }

    /// The articles of [`with_articles`] as a listing, and as the two records
    /// Books keeps about them: what each file said, and the articles' marks.
    fn articles_known() -> (DeviceResult, Vec<u8>, Vec<u8>) {
        let known = [
            ("old", "An old unread one", kept(1_000, false, false)),
            ("read", "One already read", kept(20_000, true, false)),
            ("away", "One archived", kept(30_000, true, true)),
        ];
        let id = |name: &str| format!("0/Articles/{name}.epub");
        let entries = known
            .iter()
            .map(|(name, title, _)| entry(&id(name), title, 1, 100, true))
            .collect();
        let described = known
            .iter()
            .map(|(name, title, _)| {
                let described = covers::Described {
                    bytes: 100,
                    listed: (*title).to_owned(),
                    title: None,
                    author: None,
                    cover: covers::Cover::Missing,
                };
                (id(name), described)
            })
            .collect();
        let marks = known
            .into_iter()
            .map(|(name, _, kept)| (id(name), kept))
            .collect();
        let most = kobo_sdk::MAX_STORE_VALUE;
        (
            DeviceResult::Library {
                entries,
                truncated: false,
            },
            covers::encode_described(&described, most)
                .expect("fits")
                .remove(0),
            articles::encode(&marks, most).expect("fits").remove(0),
        )
    }

    #[test]
    fn articles_keep_their_marks_and_are_not_read_again_whichever_of_the_record_and_the_listing_comes_first(
    ) {
        for listed_first in [false, true] {
            let (listing, described, marks) = articles_known();
            let mut runner = AppRunner::new(Books::empty());
            runner.start();
            let mut commands = Vec::new();
            if listed_first {
                commands.extend(runner.device_result(listing.clone()));
            }
            for (key, value) in [
                (READING, None),
                (DESCRIBED, Some(described)),
                (RECENT, None),
                (articles::RECORD, Some(marks)),
                (articles::HOSTS, None),
                (articles::PAIRING, None),
                (super::ORDER, None),
                (magazine::KEY, None),
                (super::days::KEY, None),
            ] {
                commands.extend(runner.store_result(StoreResult::Loaded {
                    key: key.into(),
                    value,
                }));
            }
            commands.extend(nothing_printed(&mut runner));
            for key in [
                super::arrivals::SEEN.to_owned(),
                covers::described_key(1),
                articles::part_key(1),
            ] {
                commands.extend(runner.store_result(StoreResult::Loaded { key, value: None }));
            }
            assert!(runner.app().articles.loaded, "listed first: {listed_first}");
            if !listed_first {
                commands.extend(runner.device_result(listing));
            }
            assert_eq!(
                saved(&commands, articles::RECORD),
                None,
                "nothing about the articles changed, listed first: {listed_first}"
            );
            assert!(
                !commands.iter().any(|command| matches!(
                    command,
                    Command::Device(DeviceRequest::ReadLibrary { .. })
                )),
                "every article is known already, listed first: {listed_first}"
            );
            let books = runner.app();
            assert!(books.kept("0/Articles/read.epub").read);
            assert!(books.kept("0/Articles/away.epub").archived);
            assert!(!books.kept("0/Articles/old.epub").read);
            assert_eq!(titles_on(books, Shelf::Archive), ["One archived"]);
        }
    }

    #[test]
    fn the_articles_record_is_not_saved_over_before_it_has_been_read() {
        let mut books = with_articles();
        books.articles.loaded = false;
        let mut runner = AppRunner::new(books);
        runner.start();
        let index = index_of(runner.app(), "An old unread one");
        runner.action(action_id(&format!("book-{index}")));
        runner.app_mut().articles.changed = true;
        let commands = runner.lifecycle(kobo_sdk::Lifecycle::Background);
        assert_eq!(saved(&commands, articles::RECORD), None);
        assert!(runner.app().articles.changed, "it is saved once it is read");
    }

    #[test]
    fn a_record_kept_in_parts_is_read_part_by_part_and_a_smaller_one_empties_the_rest() {
        let mut books = Books::empty();
        books.take_documents(vec![
            article("old", "An old unread one"),
            article("read", "One already read"),
        ]);
        books.record = super::Record::Kept;
        let mut runner = AppRunner::new(books);
        runner.start();
        let part = |name: &str, read: bool| {
            let one = std::collections::BTreeMap::from([(
                format!("0/Articles/{name}.epub"),
                kept(1_000, read, false),
            )]);
            articles::encode(&one, kobo_sdk::MAX_STORE_VALUE)
                .expect("fits")
                .remove(0)
        };
        let mut answer = |key: String, value: Option<Vec<u8>>| {
            // The list of printed documents is read from the shelf, and is
            // answered as a shelf answers.
            if key == "printed.index" {
                return nothing_printed(&mut runner);
            }
            runner.store_result(StoreResult::Loaded { key, value })
        };
        let asked = |commands: &[Command], wanted: &str| {
            commands.iter().any(|command| {
                matches!(command, Command::Store(StoreRequest::Load { key }) if key == wanted)
            })
        };
        // Replies come back in the order Books asked: its start-up records
        // first, then each part it asks for on reading the one before.
        for key in [READING, DESCRIBED, RECENT] {
            answer(key.to_owned(), None);
        }
        let commands = answer(articles::part_key(0), Some(part("old", false)));
        assert!(
            asked(&commands, &articles::part_key(1)),
            "the next part is read"
        );
        answer(articles::HOSTS.to_owned(), None);
        answer(articles::PAIRING.to_owned(), None);
        answer(super::ORDER.to_owned(), None);
        answer(magazine::KEY.to_owned(), None);
        answer(super::days::KEY.to_owned(), None);
        answer("printed.index".to_owned(), None);
        // What Books asks last, answered as never kept. No listing follows
        // in this test, so nothing comes of it.
        answer(super::arrivals::SEEN.to_owned(), None);
        let commands = answer(articles::part_key(1), Some(part("read", true)));
        assert!(asked(&commands, &articles::part_key(2)));
        answer(articles::part_key(2), None);
        let app = runner.app();
        assert!(app.articles.loaded);
        assert_eq!(app.articles.parts_stored, 2);
        assert!(app.articles.kept["0/Articles/read.epub"].read);
        assert!(!app.articles.kept["0/Articles/old.epub"].read);

        let index = index_of(runner.app(), "An old unread one");
        runner.action(action_id(&format!("book-{index}")));
        let commands = runner.action(ActionId::BACK);
        assert!(saved(&commands, articles::RECORD).is_some());
        assert_eq!(
            saved(&commands, &articles::part_key(1)),
            Some(Vec::new()),
            "the second part, no longer needed, is emptied"
        );
    }

    #[test]
    fn an_article_read_to_its_end_moves_down_among_the_read() {
        let mut runner = AppRunner::new(with_articles());
        runner.start();
        let index = index_of(runner.app(), "A new unread one");
        runner.action(action_id(&format!("book-{index}")));
        assert_eq!(runner.app().view, View::Reading);
        runner.action(ActionId::BACK);
        assert!(runner.app().articles.kept["0/Articles/new.epub"].read);
        assert_eq!(
            titles_on(runner.app(), Shelf::Articles),
            ["An old unread one", "One already read", "A new unread one"]
        );
    }

    #[test]
    fn an_archived_article_leaves_the_shelf_for_the_archive_and_can_come_back() {
        let mut books = with_articles();
        books.view = View::Shelf(Shelf::Articles);
        let mut runner = AppRunner::new(books);
        runner.start();
        let row = row_of(runner.app(), Shelf::Articles, "An old unread one");
        let menu = shown(runner.action(action_id(&format!("article-menu-{row}"))));
        assert!(words(&menu).contains("Archive"));
        let commands = runner.action(action_id("article-archive"));
        assert!(
            saved(&commands, articles::RECORD).is_some(),
            "the archive is kept"
        );
        assert_eq!(
            titles_on(runner.app(), Shelf::Articles),
            ["A new unread one", "One already read"]
        );
        let archive = shown(runner.action(action_id("archived")));
        assert!(words(&archive).contains("An old unread one"));
        runner.action(action_id("article-menu-0"));
        runner.action(action_id("article-restore"));
        assert_eq!(
            titles_on(runner.app(), Shelf::Archive),
            Vec::<String>::new()
        );
        runner.action(ActionId::BACK);
        assert_eq!(runner.app().view, View::Shelf(Shelf::Articles));
    }

    #[test]
    fn delete_asks_first_and_the_article_goes_only_once_the_reader_let_it_go() {
        let mut books = with_articles();
        books.view = View::Shelf(Shelf::Articles);
        let mut runner = AppRunner::new(books);
        runner.start();
        let row = row_of(runner.app(), Shelf::Articles, "One already read");
        runner.action(action_id(&format!("article-menu-{row}")));
        let asked = shown(runner.action(action_id(super::held::DELETE)));
        assert!(words(&asked).contains("Delete this article?"));
        assert!(
            words(&asked).contains("One already read"),
            "it names what goes"
        );
        let kept = runner.action(action_id(super::held::KEEP));
        assert!(!kept.iter().any(|command| matches!(
            command,
            Command::Device(DeviceRequest::RemoveDocument { .. })
        )));
        runner.action(action_id(&format!("article-menu-{row}")));
        runner.action(action_id(super::held::DELETE));
        let confirmed = runner.action(action_id("confirm-delete"));
        assert!(confirmed.iter().any(|command| matches!(
            command,
            Command::Device(DeviceRequest::RemoveDocument { id }) if id == "0/Articles/read.epub"
        )));
        assert!(titles_on(runner.app(), Shelf::Articles).contains(&"One already read".to_owned()));
        runner.device_result(DeviceResult::Done);
        assert!(!titles_on(runner.app(), Shelf::Articles).contains(&"One already read".to_owned()));
        assert!(!runner
            .app()
            .articles
            .kept
            .contains_key("0/Articles/read.epub"));
    }

    #[test]
    fn a_listing_that_arrives_while_delete_is_asking_never_changes_what_is_deleted() {
        let mut books = with_articles();
        books.view = View::Shelf(Shelf::Articles);
        let mut runner = AppRunner::new(books);
        runner.start();
        let row = row_of(runner.app(), Shelf::Articles, "One already read");
        runner.action(action_id(&format!("article-menu-{row}")));
        runner.action(action_id(super::held::DELETE));
        // A Sync lands another article meanwhile, and every place moves.
        let mut documents = vec![article("arrived", "Arrived just now")];
        documents.extend(runner.app().documents.clone());
        runner.app_mut().documents = documents;
        let confirmed = runner.action(action_id("confirm-delete"));
        assert!(confirmed.iter().any(|command| matches!(
            command,
            Command::Device(DeviceRequest::RemoveDocument { id }) if id == "0/Articles/read.epub"
        )));
    }

    #[test]
    fn a_delete_the_reader_refused_keeps_the_article_and_says_so() {
        let mut books = with_articles();
        books.view = View::Shelf(Shelf::Articles);
        let mut runner = AppRunner::new(books);
        runner.start();
        let row = row_of(runner.app(), Shelf::Articles, "One already read");
        runner.action(action_id(&format!("article-menu-{row}")));
        runner.action(action_id(super::held::DELETE));
        runner.action(action_id("confirm-delete"));
        let said =
            shown(runner.device_result(DeviceResult::Failed(kobo_sdk::DeviceError::Backend)));
        assert!(words(&said).contains("could not be deleted"));
        assert!(titles_on(runner.app(), Shelf::Articles).contains(&"One already read".to_owned()));
    }

    /// The library with the dialog up over the book at `index`.
    fn holding(books: Books, index: usize) -> (AppRunner<Books>, Screen) {
        let mut runner = AppRunner::new(books);
        runner.start();
        let held = shown(runner.action(action_id(&super::held::action(index))));
        (runner, held)
    }

    fn library(documents: Vec<Document>) -> Books {
        let mut books = Books::empty();
        books.take_documents(documents);
        books.record = super::Record::Kept;
        books.view = View::Shelf(Shelf::Library);
        books
    }

    #[test]
    fn holding_a_book_says_what_it_is_and_deletes_it_only_once_asked_twice() {
        let mut books = library(fixtures());
        books.documents[0].author = Some("Ada Quill".to_owned());
        books.documents[0].id = "0/quill.epub".to_owned();
        let id = books.documents[0].id.clone();
        let title = books.documents[0].title.clone();
        let (mut runner, held) = holding(books, 0);
        for expected in [title.as_str(), "Ada Quill", "Not started", "Open", "Delete"] {
            assert!(words(&held).contains(expected), "{expected} is missing");
        }
        assert!(
            !words(&held).contains("Archive"),
            "only articles are archived"
        );
        let asked = shown(runner.action(action_id(super::held::DELETE)));
        assert!(words(&asked).contains("Delete this book?"));
        let confirmed = runner.action(action_id(super::held::CONFIRM));
        assert!(confirmed.iter().any(|command| matches!(
            command,
            Command::Device(DeviceRequest::RemoveDocument { id: sent }) if *sent == id
        )));
        let left = shown(runner.device_result(DeviceResult::Done));
        assert!(!titles_on(runner.app(), Shelf::Library).contains(&title));
        assert!(!words(&left).contains("Delete this book?"));
    }

    /// Back is how anybody leaves a dialog, and from this one it has to leave
    /// both the book and the shelf where they were.
    #[test]
    fn back_from_the_dialog_or_its_question_deletes_nothing_and_stays_on_the_shelf() {
        for ask in [false, true] {
            let (mut runner, _) = holding(library(fixtures()), 0);
            if ask {
                runner.action(action_id(super::held::DELETE));
            }
            let commands = runner.action(ActionId::BACK);
            assert!(!commands.iter().any(|command| matches!(
                command,
                Command::Device(DeviceRequest::RemoveDocument { .. })
            )));
            assert_eq!(runner.app().view, View::Shelf(Shelf::Library));
            assert!(runner.app().held.open.is_none());
        }
    }

    /// Deleting the file of a Kobo Store book, or of one a computer syncs,
    /// would have it come back or leave a stranger's records wrong. The
    /// dialog says who has it instead of offering a delete that is refused.
    #[test]
    fn a_book_something_else_looks_after_is_not_offered_for_deletion() {
        for (id, kind, expected) in [
            ("0/bought", Kind::Kepub, "Kobo Store books"),
            ("1/fanshelf/story.epub", Kind::Epub, "another Cobalt app"),
            ("3/shared.epub", Kind::Epub, "from your computer"),
        ] {
            let mut documents = fixtures();
            documents.truncate(1);
            documents[0].id = id.to_owned();
            documents[0].kind = kind;
            let mut books = library(documents);
            books.view = View::Home;
            let (_, held) = holding(books, 0);
            assert!(words(&held).contains(expected), "{id}: {}", words(&held));
            assert!(!words(&held).contains("Delete"), "{id} offers a delete");
        }
    }

    /// The hold is on the covers themselves, on the first screen and on the
    /// shelves, and never without the tap that opens the book.
    #[test]
    fn every_cover_can_be_held_as_well_as_tapped() {
        for view in [View::Home, View::Shelf(Shelf::Library)] {
            let mut books = library(fixtures());
            books.view = view;
            let mut runner = AppRunner::new(books);
            let screen = shown(runner.start());
            let layout = screen.layout();
            let covers: Vec<usize> = (0..runner.app().documents.len())
                .filter(|index| {
                    layout
                        .rect_of_action(action_id(&format!("book-{index}")))
                        .is_some()
                })
                .collect();
            assert!(!covers.is_empty(), "{view:?} shows no covers");
            for index in covers {
                let cover = layout
                    .rect_of_action(action_id(&format!("book-{index}")))
                    .expect("a cover");
                let (x, y) = (cover.x + cover.width / 2, cover.y + cover.height / 2);
                assert_eq!(
                    layout.hit_hold(x, y),
                    Some(action_id(&super::held::action(index))),
                    "{view:?}, cover {index}"
                );
            }
        }
    }

    #[test]
    fn the_dialog_fits_every_panel_at_every_text_size_with_the_longest_title() {
        let mut documents = vec![article("long", &"A very long title indeed ".repeat(6))];
        documents.extend(fixtures().into_iter().take(1));
        documents[1].title = "Another title that runs on and on ".repeat(5);
        documents[1].author = Some("Somebody With Four Names".to_owned());
        for (shelf, index) in [(Shelf::Articles, 0), (Shelf::Library, 1)] {
            let mut books = library(documents.clone());
            books.magazine.on = false;
            books.articles.loaded = true;
            books
                .articles
                .kept
                .insert("0/Articles/long.epub".to_owned(), kept(9_000, false, false));
            books.view = View::Shelf(shelf);
            let (mut runner, held) = holding(books, index);
            let asked = shown(runner.action(action_id(super::held::DELETE)));
            for (name, screen) in [("dialog", held), ("question", asked)] {
                for (width, height, ppi) in [
                    (1072, 1448, 300),
                    (1264, 1680, 300),
                    (1404, 1872, 227),
                    (1448, 1072, 300),
                ] {
                    for scale in kobo_ui::TextScale::STEPS {
                        let metrics = kobo_ui::DisplayMetrics::for_panel(width, height, ppi, scale);
                        let chrome = kobo_ui::Chrome::for_screen(
                            &screen,
                            false,
                            kobo_ui::Chrome::measuring(true).status,
                        );
                        let issues = screen.diagnostics(&metrics, &chrome).issues;
                        assert!(
                            issues.is_empty(),
                            "{name} for {shelf:?} at {width} by {height}, {scale:?}: {issues:?}"
                        );
                    }
                }
            }
        }
    }

    fn post_of(commands: &[Command]) -> Option<(TaskId, String, String)> {
        commands.iter().find_map(|command| match command {
            Command::Spawn {
                task,
                work: kobo_sdk::Task::Post { url, body, .. },
            } => Some((*task, url.clone(), body.clone())),
            _ => None,
        })
    }

    fn paired_runner() -> (AppRunner<Books>, Vec<Command>) {
        let mut runner = AppRunner::new(with_articles());
        runner.start();
        let mut commands = Vec::new();
        for (key, value) in [
            (READING, None),
            (DESCRIBED, None),
            (RECENT, None),
            (articles::RECORD, None),
            (articles::HOSTS, None),
            (
                articles::PAIRING,
                Some(b"192.168.1.10:9331|abc234".to_vec()),
            ),
            (super::ORDER, None),
            (magazine::KEY, None),
            (super::days::KEY, None),
        ] {
            commands.extend(runner.store_result(StoreResult::Loaded {
                key: key.into(),
                value,
            }));
        }
        commands.extend(nothing_printed(&mut runner));
        commands.extend(seen_left_unread(&mut runner));
        (runner, commands)
    }

    #[test]
    fn opening_books_asks_the_paired_computer_quietly() {
        let (mut runner, commands) = paired_runner();
        let (task, url, body) = post_of(&commands).expect("the computer is asked");
        assert_eq!(url, "https://192.168.1.10:9331/articles/sync");
        assert!(body.contains("abc234"));
        let shelf = shown(runner.action(action_id("shelf-articles")));
        assert!(
            !words(&shelf).contains("Checking"),
            "a quiet check says nothing"
        );
        runner.task_outcome(task, TaskOutcome::Failed(kobo_sdk::TaskError::Unreachable));
        assert_eq!(
            runner.app().articles.said,
            None,
            "a computer that is off is not news on opening"
        );
    }

    /// Books opened on what `kobo sidekick init` writes for a computer on a
    /// tailnet: the pairing, and the hosts record beside it.
    fn paired_at_both() -> (AppRunner<Books>, Vec<Command>) {
        let mut runner = AppRunner::new(with_articles());
        runner.start();
        let mut commands = Vec::new();
        for (key, value) in [
            (READING, None),
            (DESCRIBED, None),
            (RECENT, None),
            (articles::RECORD, None),
            (
                articles::HOSTS,
                Some(b"192.168.1.10:9331\nstudio.example.ts.net:9331".to_vec()),
            ),
            (
                articles::PAIRING,
                Some(b"192.168.1.10:9331|abc234".to_vec()),
            ),
            (super::ORDER, None),
            (magazine::KEY, None),
            (super::days::KEY, None),
        ] {
            commands.extend(runner.store_result(StoreResult::Loaded {
                key: key.into(),
                value,
            }));
        }
        commands.extend(nothing_printed(&mut runner));
        commands.extend(seen_left_unread(&mut runner));
        (runner, commands)
    }

    #[test]
    fn a_computer_not_at_its_first_host_is_asked_at_the_other_and_first_from_then_on() {
        let (mut runner, commands) = paired_at_both();
        let (task, url, _) = post_of(&commands).expect("the computer is asked");
        assert_eq!(url, "https://192.168.1.10:9331/articles/sync");
        let commands =
            runner.task_outcome(task, TaskOutcome::Failed(kobo_sdk::TaskError::Unreachable));
        let (task, url, body) = post_of(&commands).expect("the other host is asked at once");
        assert_eq!(url, "https://studio.example.ts.net:9331/articles/sync");
        assert!(body.contains("abc234"));
        let commands = runner.task_outcome(
            task,
            TaskOutcome::Completed(br#"{"delivered":0,"waiting":0}"#.to_vec()),
        );
        assert!(commands.iter().any(|command| matches!(
            command,
            Command::Store(kobo_sdk::StoreRequest::Save { key, value })
                if key == articles::HOSTS
                    && value == b"studio.example.ts.net:9331\n192.168.1.10:9331"
        )));
        runner.action(action_id("shelf-articles"));
        let asked = runner.action(action_id("sync"));
        let (_, url, _) = post_of(&asked).expect("asked again");
        assert_eq!(url, "https://studio.example.ts.net:9331/articles/sync");
    }

    #[test]
    fn a_refused_pairing_is_said_and_not_taken_to_the_other_host() {
        let (mut runner, commands) = paired_at_both();
        runner.action(action_id("shelf-articles"));
        let (quiet, _, _) = post_of(&commands).expect("the quiet check");
        runner.task_outcome(
            quiet,
            TaskOutcome::Completed(br#"{"delivered":0,"waiting":0}"#.to_vec()),
        );
        let asked = runner.action(action_id("sync"));
        let (task, _, _) = post_of(&asked).expect("asked");
        let commands =
            runner.task_outcome(task, TaskOutcome::Failed(kobo_sdk::TaskError::Unauthorized));
        assert!(post_of(&commands).is_none());
        assert_eq!(runner.app().articles.said, Some(articles::Said::Refused));
    }

    #[test]
    fn sync_says_it_is_checking_then_how_many_arrived_and_lists_the_card_again() {
        let (mut runner, commands) = paired_runner();
        let (quiet, _, _) = post_of(&commands).expect("the quiet check");
        runner.task_outcome(
            quiet,
            TaskOutcome::Completed(br#"{"delivered":0,"waiting":0}"#.to_vec()),
        );
        runner.action(action_id("shelf-articles"));
        let asked = runner.action(action_id("sync"));
        assert!(words(&shown(asked.clone())).contains("Checking your computer"));
        let (task, _, _) = post_of(&asked).expect("the computer is asked again");
        let answered = runner.task_outcome(
            task,
            TaskOutcome::Completed(br#"{"delivered":2,"titles":["A","B"],"waiting":0}"#.to_vec()),
        );
        assert!(words(&shown(answered.clone())).contains("2 articles arrived"));
        assert!(answered
            .iter()
            .any(|command| matches!(command, Command::Device(DeviceRequest::ListLibrary))));
    }

    #[test]
    fn sync_with_nothing_waiting_or_no_computer_says_so_plainly() {
        let (mut runner, commands) = paired_runner();
        let (quiet, _, _) = post_of(&commands).expect("the quiet check");
        runner.task_outcome(
            quiet,
            TaskOutcome::Completed(br#"{"delivered":0,"waiting":0}"#.to_vec()),
        );
        runner.action(action_id("shelf-articles"));
        let (task, _, _) = post_of(&runner.action(action_id("sync"))).expect("asked");
        let said = shown(runner.task_outcome(
            task,
            TaskOutcome::Completed(br#"{"delivered":0,"waiting":0}"#.to_vec()),
        ));
        assert!(words(&said).contains("Nothing new"));
        let (task, _, _) = post_of(&runner.action(action_id("sync"))).expect("asked");
        let said =
            shown(runner.task_outcome(task, TaskOutcome::Failed(kobo_sdk::TaskError::Unreachable)));
        assert!(words(&said).contains("Your computer is not answering"));
    }

    #[test]
    fn sync_on_a_reader_that_was_never_paired_says_how_to_pair_it() {
        let mut books = with_articles();
        books.view = View::Shelf(Shelf::Articles);
        let mut runner = AppRunner::new(books);
        runner.start();
        let commands = runner.action(action_id("sync"));
        assert!(post_of(&commands).is_none());
        let screen = shown(commands);
        assert_eq!(commands_on(&screen), ["kobo sidekick init"]);
        let text = words(&screen);
        assert!(text.contains("Sync is not set up"), "{text}");
        assert!(text.contains("once on the computer:"), "{text}");
    }

    /// What a screen sets apart as something to type on a computer, as the
    /// owner would type it: the hyphens of a command travel as the kind
    /// that does not break a line.
    fn commands_on(screen: &Screen) -> Vec<String> {
        screen
            .nodes
            .iter()
            .filter_map(|node| match node {
                Node::Quote {
                    role: kobo_sdk::QuoteRole::Command,
                    text,
                    ..
                } => Some(text.replace('\u{2011}', "-")),
                _ => None,
            })
            .collect()
    }

    /// Everything a screen says that is not a command to type.
    fn sentences_on(screen: &Screen) -> String {
        screen
            .nodes
            .iter()
            .filter_map(|node| match node {
                Node::Banner { text, .. }
                | Node::Text { text, .. }
                | Node::Heading { text, .. } => Some(text.as_str()),
                _ => None,
            })
            .collect::<Vec<_>>()
            .join(" ")
    }

    #[test]
    fn every_way_sync_fails_fits_the_shelf_with_its_command_set_apart_from_its_sentence() {
        use articles::Said;
        for said in [
            Said::Waiting(1),
            Said::Waiting(7),
            Said::NotAnswering,
            Said::Offline,
            Said::Refused,
            Said::Outdated,
            Said::ComputerTrouble,
            Said::NotPaired,
        ] {
            let line = said.line();
            // On a shelf with articles on it, and on one with none.
            let mut full = with_articles();
            let mut empty = Books::empty();
            empty.articles.computer = Some(("192.168.1.10:9331".to_owned(), "abc234".to_owned()));
            empty.articles.loaded = true;
            for (books, holds_articles) in [(&mut full, true), (&mut empty, false)] {
                books.view = View::Shelf(Shelf::Articles);
                books.articles.said = Some(said.clone());
                let mut context = kobo_sdk::Context::default();
                let screen = books.shelf(&mut context, Shelf::Articles);
                let issues = screen.validate(&CLARA_BW_METRICS);
                assert!(issues.is_empty(), "{said:?}: {issues:?}");
                let sentences = sentences_on(&screen);
                assert!(sentences.contains(&line.words), "{said:?}: {sentences}");
                assert!(
                    !sentences.contains("kobo "),
                    "{said:?} put a command inside a sentence: {sentences}"
                );
                let expected: Vec<String> = line
                    .next
                    .iter()
                    .map(|(_, command)| (*command).to_owned())
                    .collect();
                if holds_articles || line.next.is_some() {
                    assert_eq!(commands_on(&screen), expected, "{said:?}");
                } else {
                    assert!(commands_on(&screen).is_empty());
                    assert!(words(&screen).contains("paste a link"));
                }
                if holds_articles {
                    assert!(
                        words(&screen).contains("A new unread one"),
                        "{said:?} pushed every article off the first page"
                    );
                } else {
                    assert!(words(&screen).contains("No articles yet"), "{said:?}");
                }
            }
        }
    }

    #[test]
    fn an_empty_articles_shelf_says_how_a_first_article_is_sent() {
        let mut books = Books::empty();
        books.articles.computer = Some(("192.168.1.10:9331".to_owned(), "abc234".to_owned()));
        books.articles.loaded = true;
        books.view = View::Shelf(Shelf::Articles);
        let mut runner = AppRunner::new(books);
        runner.start();
        answer_start(&mut runner, None, None, None);
        let screen = shown(nothing_listed(&mut runner));
        let said = words(&screen);
        assert!(said.contains("No articles yet"), "{said}");
        assert!(said.contains("Sync"), "{said}");
        assert!(said.contains("paste a link"));
        assert!(commands_on(&screen).is_empty());
        let screen = shown(runner.action(action_id("browser-help")));
        let said = words(&screen);
        assert!(
            said.contains("right-click a page in your computer's browser and choose Send to Kobo"),
            "{said}"
        );
        assert_eq!(commands_on(&screen), ["kobo clip install --all"]);
        assert!(!sentences_on(&screen).contains("kobo "), "{said}");
        assert!(screen.validate(&CLARA_BW_METRICS).is_empty());
    }

    /// Everything Books asks its store for, answered in the order it asked,
    /// with `card` under the key a computer reads. Returns all that Books did
    /// from its start until it had nothing left to ask.
    fn started_with_a_card(
        recent: Option<&[u8]>,
        card: Option<&[u8]>,
        listed: bool,
    ) -> (AppRunner<Books>, Vec<Command>) {
        let mut runner = AppRunner::new(Books::empty());
        let mut done = Vec::new();
        let mut commands = runner.start();
        let mut told = !listed;
        loop {
            let answers: Vec<StoreResult> = commands
                .iter()
                .filter_map(|command| match command {
                    Command::Store(request) => Some(match request {
                        StoreRequest::Load { key } => StoreResult::Loaded {
                            value: match key.as_str() {
                                RECENT => recent.map(<[u8]>::to_vec),
                                kobo_reading_stats::KEY => card.map(<[u8]>::to_vec),
                                _ => None,
                            },
                            key: key.clone(),
                        },
                        StoreRequest::Save { key, .. } => StoreResult::Saved { key: key.clone() },
                        StoreRequest::ShelfRead { name, .. } => StoreResult::ShelfRead {
                            name: name.clone(),
                            offset: 0,
                            bytes: Vec::new(),
                            size: 0,
                        },
                        _ => StoreResult::Keys(Vec::new()),
                    }),
                    _ => None,
                })
                .collect();
            done.append(&mut commands);
            for answer in answers {
                commands.extend(runner.store_result(answer));
            }
            if commands.is_empty() {
                if told {
                    return (runner, done);
                }
                told = true;
                commands = runner.device_result(DeviceResult::Library {
                    entries: vec![entry(ATLAS, "atlas", 1, LISTED_LARGE, true)],
                    truncated: false,
                });
            }
        }
    }

    #[test]
    fn opening_books_once_is_enough_for_a_computer_to_have_the_reading_stats() {
        let (_, started) = started_with_a_card(None, None, true);
        let kept = saved(&started, kobo_reading_stats::KEY).expect("a record the first time");
        assert_eq!(kobo_reading_stats::Stats::decode(&kept).unwrap().books, 1);

        // The next start finds the same numbers there and writes nothing.
        let (mut runner, again) = started_with_a_card(None, Some(&kept), true);
        assert_eq!(saved(&again, kobo_reading_stats::KEY), None);
        let shown = runner.action(action_id("stats"));
        assert_eq!(saved(&shown, kobo_reading_stats::KEY), None);
    }

    #[test]
    fn the_stats_button_on_every_library_page_opens_them_and_back_returns_to_that_page() {
        let (mut runner, _) = started_with_a_card(None, None, true);
        for place in ["place-library", "place-articles"] {
            runner.action(action_id(place));
            let page = runner.app().view;
            runner.action(action_id("stats"));
            assert!(matches!(runner.app().view, View::Stats), "{place}");
            runner.action(ActionId::BACK);
            assert_eq!(runner.app().view, page, "{place}");
        }
    }

    #[test]
    fn numbers_that_are_not_all_there_yet_are_not_kept_for_a_computer() {
        let (_, unlisted) = started_with_a_card(None, None, false);
        assert_eq!(saved(&unlisted, kobo_reading_stats::KEY), None);
    }

    #[test]
    fn a_picture_made_from_the_kept_record_is_the_one_export_png_makes() {
        let recent = covers::encode_recent(&[super::Recent {
            id: ATLAS.to_owned(),
            page: 212,
            pages: 212,
        }]);
        let (mut runner, started) = started_with_a_card(Some(&recent), None, true);
        let kept = saved(&started, kobo_reading_stats::KEY).expect("a record the first time");
        let fetched = kobo_reading_stats::Stats::decode(&kept).unwrap();
        assert_eq!((fetched.finished, fetched.pages), (1, 212));
        assert!(fetched.year.is_some(), "the picture has its year of days");
        let now = std::time::UNIX_EPOCH.elapsed().unwrap().as_secs();
        let on_the_computer = fetched
            .at(i64::try_from(now).unwrap())
            .png()
            .expect("a picture");

        runner.action(action_id("stats"));
        runner.action(action_id("share-stats"));
        let copy = runner.app().stats_export.as_ref().expect("a copy to keep");
        let same = kobo_sdk::exports::Export::new(
            kobo_reading_stats::TITLE,
            kobo_sdk::exports::Format::Png,
            on_the_computer,
        )
        .unwrap();
        // The digest is of every byte of the file.
        assert_eq!(copy.offer().digest, same.offer().digest);
    }

    #[test]
    fn a_record_the_card_refused_is_written_with_the_next_change_and_not_at_once() {
        let mut books = Books::empty();
        books.card = super::stats::Card::Kept(b"what was sent".to_vec());
        books.card_saved(&StoreResult::Denied(StoreError::Unwritable));
        assert_eq!(books.card, super::stats::Card::Kept(Vec::new()));
    }
}
