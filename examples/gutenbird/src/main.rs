//! Gutenbird: an OPDS client for the device.
//!
//! Read the Open Publication Distribution System -- the shape nearly every
//! ebook library on the open web answers in -- rather than one website's own
//! JSON. Project Gutenberg, Standard Ebooks, Open Library and the OPDS
//! conformance catalogs are built in; a reader may add any other by URL. See
//! `docs/OPDS.md` for why this changed and what the real catalogs actually do,
//! and `SPEC.md` for the shape this application follows.
//!
//! ## Why the interface never says which version answered
//!
//! OPDS comes in two incompatible wire formats -- Atom for 1.2, JSON for
//! 2.0 -- and `kobo_opds` reads both into one [`kobo_opds::Feed`]. Nothing on
//! this panel is allowed to ask which parser produced it: no badge, no screen
//! that exists for one version and not the other, no wording that changes
//! because a language arrived as `dcterms:language` rather than
//! `metadata.language`. A reader who adds a catalog should never be able to
//! tell which specification it implements.
//!
//! ## Why an EPUB is worth the wait
//!
//! This used to stream Project Gutenberg's plain text, because a zip archive
//! cannot be read until its last byte has arrived and the text could be shown
//! from the first one. That trade is no longer the right one: `kobo-doc` can
//! now read an EPUB, and throwing away every heading, every italic and the
//! table of contents in exchange for a first page a few seconds sooner is not
//! a trade most readers would choose if it were put to them plainly. An EPUB
//! is fetched in pieces, assembled whole, and only then opened; plain text
//! remains a fallback for the catalogs -- and there are real ones -- that
//! publish nothing else.
//!
//! ## Why the reading screen is not built here
//!
//! Type size, front light, bookmarks and marked passages are not gutenbird's
//! to invent -- every application that shows a book wants the same ones, and a
//! reader who learns them in one should find them in the next. They live in
//! `kobo-read`.

use kobo_bookview::{BookView, Step};
use kobo_opds::{AcquisitionKind, Category, Feed, ImageSource, Link, Publication, SearchTemplate};
use kobo_read::{Memory, Outcome, Reader};
use kobo_sdk::keyboard::{TextEntry, Typing};
use kobo_sdk::provider::{Event as ProviderEvent, ProviderSetup};
use kobo_sdk::{
    action_id, ActionId, BannerLevel, Chrome, Context, DiagnosticSeverity, Failure, FontHandle,
    Glyph, Header, KoboApp, LogLevel, PictureHandle, RowLead, ScreenBuilder, ShelfDownload,
    ShelfProgress, ShelfUpload, StoreResult, Task, TaskId, TaskOutcome, Tile, TilePicture,
    TileShape, TileState, MAX_STORE_VALUE,
};
use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::fmt::Write as _;
use std::process::ExitCode;

/// The catalogs built in, and the only place any of them is named.
///
/// Everything past this table treats a catalog as an address and a display
/// name; nothing downstream branches on which of these it is, which is what
/// lets a reader's own addition behave exactly like one of these. Added
/// catalogs are stored on the device; these are rebuilt from this table on
/// every launch, so that changing the table changes what a reader sees
/// without a migration.
///
/// The third column is what the list says under each name. It used to be the
/// catalog's address, which told an owner nothing they could act on and read
/// as a fault. The OPDS conformance catalog that used to sit here as well is
/// gone for the same reason: it is a test of the protocol, full of placeholder
/// books, and an owner who wants it can still add it by its address.
///
/// The fourth column is the search a catalog is known to answer, used only
/// when the `OpenSearch` description its feed links to cannot be fetched or
/// read. Gutenberg's feed still links to `catalog/osd-books.xml`, which began
/// answering 404 in December 2026 while `ebooks/search.opds/` went on
/// answering searches, so without this its search would read as missing.
const CATALOGS: &[(&str, &str, &str, &str)] = &[
    (
        "Project Gutenberg",
        "https://www.gutenberg.org/ebooks.opds/",
        "Over 70,000 free books whose copyright has run out.",
        "https://www.gutenberg.org/ebooks/search.opds/{?query}",
    ),
    (
        "Standard Ebooks",
        "https://standardebooks.org/feeds/atom/new-releases",
        "Free classics, carefully typeset and proofread.",
        "",
    ),
    (
        "Open Library",
        "https://openlibrary.org/opds",
        "Free books from the Internet Archive.",
        "",
    ),
];

/// How much of a feed page to accept.
///
/// The richest vendored fixture -- Open Library's root, with groups, facets
/// and a cover on every entry -- is under a hundred kilobytes. This is
/// generous past that and still far under `MAX_TASK_BYTES`.
const FEED_BYTES: u32 = 256 * 1024;

/// How much of a book to ask for at a time, whether it is an EPUB or the
/// plain text fallback.
///
/// Around a hundred and fifty pages of text, or a slice of a zip a book's
/// worth of pieces wide. Smaller would mean more round trips than the wait
/// buys back; larger risks the transport ceiling once headers are counted.
const CHUNK_BYTES: u32 = 256 * 1024;

/// How much of a cover to accept.
///
/// Real covers on the catalogs this was tested against run from thirty
/// kilobytes (Gutenberg) to a little over a hundred (Standard Ebooks). The
/// ceiling is what stops a mis-typed URL pulling a megabyte down a slow radio
/// for a thumbnail.
const COVER_BYTES: u32 = 512 * 1024;

/// How many placeholder rows stand in for a feed while it is arriving.
const SKELETON_ROWS: u8 = 6;

/// The most publications held on one shelf page at once, across every `next`
/// page followed.
///
/// A ceiling rather than none at all: a reader who holds "More" down should
/// not be able to make this application grow until the runtime kills it.
const MAX_PUBLICATIONS: usize = 320;

/// How many books one shelf page holds.
///
/// Three columns of portrait tiles, two rows deep, which is what fits whole
/// between the bars on this panel.
const SHELF_PAGE: usize = 6;

/// Cover fetches allowed at once.
///
/// One below the runtime's ceiling of four on purpose, so a shelf filling in
/// can never leave a search or a download with nowhere to go.
const COVER_LANES: usize = 3;

/// Checked here rather than in a test, because the cost of getting it wrong
/// is a shelf that silently delays every search behind its own artwork, and
/// that is a mistake worth refusing to compile.
const _: () = assert!(COVER_LANES < kobo_sdk::MAX_TASKS_IN_FLIGHT);

/// Attempts spent on one cover before it is given up on.
const COVER_TRIES: u8 = 3;

/// A cover shorter or narrower than this, once decoded, is a Gutenberg
/// category icon rather than art -- its navigation thumbnails are 22x22
/// pixels -- and is treated as no cover at all rather than stretched into
/// one, which would look like a decoding fault rather than a small picture.
const MIN_COVER_PX: u32 = 32;

/// The largest book this will take from a catalog, in bytes.
///
/// A zip cannot be read a piece at a time -- its directory is at the end --
/// so the whole of a book is in memory at once while it is parsed, alongside
/// the blocks and pictures that come out of it. This reader has 448 MB in
/// total and shares them with the firmware it is pretending not to be, and
/// Gutenberg's illustrated Pride and Prejudice, at twenty-four, took the
/// device down with it.
///
/// Twelve is comfortably more than any book of prose and enough for a
/// moderately illustrated one. A catalog offering nothing smaller is refused
/// on the page rather than part-way through the download, because a reader
/// who has watched a progress bar for four minutes has already been charged
/// for the failure.
const MAX_BOOK_BYTES: u64 = 12 * 1024 * 1024;

/// Where the handles for navigation tile pictures start, and how many of them
/// are cycled through.
///
/// Kept apart from both the shelf's own cover handles and a book's pictures,
/// because two pictures sharing a handle shows up as the wrong illustration
/// rather than as an error. Cycled rather than grown without end: a reader
/// paging through a long catalog would otherwise ask the runtime to hold a
/// picture for every book they had passed.
const NAV_COVER_HANDLE_BASE: u32 = 2_000;
const NAV_COVER_HANDLES: u32 = 64;

/// Where the handles for the lettered covers of the navigation tiles on the
/// page showing start: one for each place on the page, below the open
/// book's cover and clear of every other range here.
const NAV_LETTER_HANDLE_BASE: u32 = u32::MAX - 16;

/// How many rows are followed at once to find their pictures.
///
/// Two rather than the three the shelf's own covers get, and both together
/// stay under the runtime's ceiling of four, so a reader's tap always has a
/// lane waiting for it. Six tiles then fill in three rounds instead of six.
const FILL_LANES: usize = 2;

/// How wide the cover in a book's hero is drawn.
const DETAILS_COVER_MM: u16 = 30;

/// The box a book's own cover is always given, in pixels.
///
/// Always: the room is claimed before the bytes arrive and every cover is
/// padded out to exactly this, so the shape of what turns up cannot change
/// what is around it. A detail page drew with no cover, then redrew with one
/// above the title block, and everything under it -- Read included -- moved
/// about two hundred pixels down the panel. An owner reaching for Read as the
/// page appeared pressed the About text instead and turned the page. On a slow
/// catalog the gap between the two layouts is seconds rather than an instant.
///
/// Three by two, which is the shape of nearly every book cover ever printed, so
/// the padding is usually a few pixels of the paper it sits on.
const OPEN_COVER_PX: (u32, u32) = (DETAILS_COVER_MM as u32 * 8, DETAILS_COVER_MM as u32 * 12);

/// The handle the open book's cover is always held against.
const OPEN_COVER_HANDLE: PictureHandle = PictureHandle(u32::MAX);
const PUBLISHER_FONT_HANDLE: FontHandle = FontHandle(1);

/// How close to the end of what has been downloaded the reader may get before
/// the next piece of a plain-text fallback book is requested.
const TOP_UP_PAGES: usize = 2;

/// How many recent searches one catalog's search screen keeps.
const MAX_RECENT: usize = 6;

/// How many steps back the application remembers.
const MAX_TRAIL: usize = 8;

/// Try again on a catalog page that could not be fetched.
const RETRY_FEED: &str = "retry-feed";

/// The store key the added-catalog registry is written under.
const REGISTRY_KEY: &str = "catalogs";
/// The store key naming which catalog was open when the reader last left.
const LAST_OPEN_KEY: &str = "catalog-open";
/// The store key the records of kept books are written under.
const LIBRARY_KEY: &str = "on-device";
/// The store key naming the kept book that was open when the reader last
/// left, and absent when they left from anywhere but a book.
const READING_KEY: &str = "reading";

/// One catalog the reader can browse.
///
/// Whichever of OPDS's two versions it speaks is a fact this application
/// never asks after the root feed is parsed; see the module documentation.
#[derive(Clone, Debug)]
struct Catalog {
    name: String,
    root: String,
    /// Whether the reader added this one, which is what decides whether it
    /// is written back to the registry -- a built-in is rebuilt from
    /// [`CATALOGS`] every launch and would otherwise be written twice.
    added: bool,
    /// The search capability, resolved at most once per catalog per session
    /// and kept beside the catalog so an `OpenSearch` description document is
    /// fetched on the first search and never again.
    search: SearchState,
    /// Searches already run against this catalog this session, most recent
    /// first. A search of Gutenberg is not a search of anything else, so this
    /// travels with the catalog rather than living in one shared list.
    recent: Vec<String>,
    /// What the list says under the name: a line from [`CATALOGS`] for a
    /// built-in, nothing for a catalog the reader added.
    about: &'static str,
    /// The search template from [`CATALOGS`] to fall back on when this
    /// catalog's `OpenSearch` description cannot be fetched or read. Empty
    /// for a catalog the reader added, which has nothing to fall back on.
    known_search: &'static str,
}

impl Catalog {
    fn new(name: impl Into<String>, root: impl Into<String>, added: bool) -> Self {
        Self {
            name: name.into(),
            root: root.into(),
            added,
            search: SearchState::Unknown,
            recent: Vec::new(),
            about: "",
            known_search: "",
        }
    }

    /// The search [`CATALOGS`] says this catalog answers, for when its own
    /// `OpenSearch` description is gone.
    fn known_search(&self) -> Option<SearchWay> {
        (!self.known_search.is_empty()).then(|| {
            SearchWay::Direct(Link {
                rel: vec![kobo_opds::Relation::Search],
                href: self.known_search.to_owned(),
                media_type: Some("application/atom+xml;profile=opds-catalog".to_owned()),
                title: None,
            })
        })
    }

    /// The line under the name in the list of catalogs.
    ///
    /// A catalog the reader added has no description of its own until its
    /// feed is read, and its name is already the host it lives on, so the
    /// line says where it came from instead of repeating its address.
    fn summary(&self) -> &str {
        if self.about.is_empty() {
            "Added by you."
        } else {
            self.about
        }
    }
}

/// How this application reaches a catalog's search results, resolved once
/// and reused: either the feed's own `search` link, already usable as a
/// template, or one read out of the `OpenSearch` description document that
/// link pointed at. See `docs/OPDS.md`'s Search section for why OPDS 1.2 pays
/// a round trip 2.0 does not.
#[derive(Clone, Debug, PartialEq)]
enum SearchWay {
    Direct(Link),
    Template(SearchTemplate),
}

/// A catalog's search capability, discovered lazily: nothing is fetched
/// until a reader actually tries to search.
#[derive(Clone, Debug, Default, PartialEq)]
enum SearchState {
    #[default]
    Unknown,
    /// Asked after and found to offer none.
    None,
    Known(SearchWay),
}

impl SearchWay {
    fn expand(&self, query: &str) -> Option<String> {
        match self {
            Self::Direct(link) => kobo_opds::expand_search(link, query),
            Self::Template(template) => Some(template.expand(query)),
        }
    }
}

/// Whether a `search` link is already something to expand directly, or names
/// a document -- an `OpenSearch` description -- that has to be fetched first.
fn direct_search_way(link: &Link) -> Option<SearchWay> {
    let is_description = link
        .media_type
        .as_deref()
        .is_some_and(|value| value.to_ascii_lowercase().contains("opensearchdescription"));
    if is_description {
        None
    } else {
        Some(SearchWay::Direct(link.clone()))
    }
}

/// One followed feed, kept so Back can return to the page before this one
/// rather than leave the application. A catalog is a tree, and Back means
/// "the feed before this," which extends the existing rule that Back unwinds
/// the application before leaving it.
struct StackEntry {
    feed: Feed,
    /// The address this page was fetched from, so a `next` link is checked
    /// against the right host and a retry knows what to re-fetch.
    url: String,
    /// The next page, kept only when the catalog offered one and it stays on
    /// this catalog's own host.
    next: Option<String>,
    /// Which shelf or row page of this feed is showing.
    page: usize,
    /// Which catalog each of `feed.publications` came from, parallel to that
    /// list. Empty for an ordinary feed; filled in only for the one page
    /// that answers a search run against every catalog at once, so each row
    /// can say where it came from.
    sources: Vec<String>,
    /// Catalog to follow for each link on a multi-catalog search shelf.
    navigation_sources: Vec<usize>,
    /// Decoded covers for `feed.publications`, parallel to that list.
    /// Nothing is fetched for a page the reader has not turned to yet.
    covers: Vec<Option<TilePicture>>,
    /// The navigation entries already followed to see whether they are books.
    ///
    /// Held by address rather than by position, because a row that turns out
    /// to be a book leaves the navigation list and moves to the shelf, and
    /// every position after it shifts when it does.
    examined: BTreeSet<String>,
    /// Covers for `feed.navigation`, parallel to that list.
    ///
    /// A navigation entry is drawn as a tile like any other, so that a
    /// catalog which serves no shelf still looks like a shelf. The picture
    /// arrives later, or never, and only the picture changes: the tile is in
    /// place from the first draw, which is what stops the page moving under
    /// the reader.
    nav_covers: Vec<Option<TilePicture>>,
    /// Whether this page came from the saved copy rather than the catalog.
    ///
    /// A fact about the page and not about the application: stepping back to
    /// a page that was fetched must take the notice away again, and stepping
    /// back to one that was restored must bring it back.
    saved: bool,
}

impl StackEntry {
    fn has_results(&self) -> bool {
        !self.feed.publications.is_empty() || !self.feed.navigation.is_empty()
    }

    // A regular mixed feed uses navigation for browsing categories. On
    // search shelves the links are themselves results, often one per book.
    fn navigation_pages(&self) -> usize {
        if self.feed.publications.is_empty() || !self.navigation_sources.is_empty() {
            self.feed.navigation.len().div_ceil(SHELF_PAGE)
        } else {
            0
        }
    }

    fn first_book(&self) -> Option<usize> {
        self.page
            .checked_sub(self.navigation_pages())
            .map(|page| page * SHELF_PAGE)
    }

    fn fresh(feed: Feed, url: String) -> Self {
        let next = feed
            .next()
            .map(|link| link.href.clone())
            .filter(|next| kobo_opds::same_origin(next, &url));
        let covers = vec![None; feed.publications.len()];
        let navigation = feed.navigation.len();
        Self {
            feed,
            url,
            next,
            page: 0,
            sources: Vec::new(),
            navigation_sources: Vec::new(),
            covers,
            nav_covers: vec![None; navigation],
            examined: BTreeSet::new(),
            saved: false,
        }
    }

    fn with_saved(mut self, saved: bool) -> Self {
        self.saved = saved;
        self
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum View {
    Catalogs,
    AddCatalog,
    Shelf,
    Search,
    Details,
    Formats,
    Reading,
    /// The books already downloaded, which open without a catalog or a
    /// connection.
    Device,
    /// Asking before a book is taken off the device.
    RemoveBook,
}

/// What a feed answer, once parsed, should become.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum FeedPurpose {
    /// Replaces the whole stack: opening a catalog fresh.
    Root { catalog: usize },
    /// Pushed onto the stack: a navigation row was followed, or a search was
    /// run against the catalog already open. If the answer is a complete
    /// catalog entry document, this becomes an open book instead of a page.
    Push { catalog: usize },
    /// The next page of whatever is already on top of the stack, folded into
    /// it rather than replacing it.
    More,
    /// One catalog's share of a search run against every catalog at once.
    Federated { catalog: usize },
    /// The page on top of the stack fetched again because it was showing its
    /// saved copy. It replaces that page where it stands, and a failure
    /// leaves the saved copy as it was.
    Reload,
}

struct CachedFeed {
    key: String,
    url: String,
    purpose: FeedPurpose,
    bytes: Option<Vec<u8>>,
    failed: bool,
}

/// What one of the shelf's own background requests is for.
///
/// Kept apart from [`Awaiting`], which is the single request a reader is
/// actually waiting on. These run in their own lanes so that filling a shelf
/// in can never be the reason a tap does nothing.
#[derive(Clone, Debug, Eq, PartialEq)]
enum FillStage {
    /// Following a row to see whether it is a book, and where its picture is.
    ///
    /// Project Gutenberg never serves a shelf: every book in it, even in a
    /// bookshelf or an author's list, is a navigation entry pointing at that
    /// book's own document, carrying a twenty-two pixel icon and no cover. A
    /// catalog like that would draw as a page of identical rows, so the
    /// entries on the page being looked at are followed to see which of them
    /// are books, and the ones that are move to the shelf.
    Entry { href: String },
    /// Fetching that picture.
    Picture { href: String },
}

/// What a completed task should be applied to.
#[derive(Clone, Debug, Eq, PartialEq)]
enum Awaiting {
    /// A feed page, and the address it was actually fetched from -- needed
    /// again once the bytes land, since every relative href inside them
    /// resolves against it.
    Feed(FeedPurpose, String),
    /// A catalog's root feed, fetched only because nothing about it has been
    /// fetched yet and a search needs to know whether it offers one at all.
    DiscoverRoot {
        catalog: usize,
        query: String,
        federated: bool,
    },
    /// An `OpenSearch` description document, read once to learn a 1.x
    /// catalog's search template.
    DiscoverDescription {
        catalog: usize,
        query: String,
        federated: bool,
        url: String,
    },
    /// A book's bytes, in pieces.
    Book,
}

/// Catalogs sometimes embed a complete metadata record in their prose field.
/// Only extract a labeled synopsis when the surrounding record identifies it;
/// ordinary descriptions and their provenance notes remain untouched.
fn description_parts(text: &str) -> (&str, Option<&str>) {
    let paragraphs: Vec<&str> = text.split("\n\n").map(str::trim).collect();
    let metadata = paragraphs.iter().any(|part| part.starts_with("Title:"))
        && paragraphs.iter().any(|part| part.starts_with("EBook No.:"));
    if metadata {
        if let Some(summary) = paragraphs
            .iter()
            .find_map(|part| part.strip_prefix("Summary:").map(str::trim))
            .filter(|summary| !summary.is_empty())
        {
            let edition = paragraphs
                .iter()
                .copied()
                .find(|part| part.starts_with("This edition "));
            return (summary, edition);
        }
    }
    (text, None)
}

/// One piece of a book's trailing description, so pages can be packed from
/// it without cutting a paragraph or a heading across a page turn.
#[derive(Clone, Debug)]
enum DetailBlock {
    Section(&'static str),
    Text(String),
    Categories(Vec<Category>),
    Facts(Vec<(String, String)>),
}

impl DetailBlock {
    fn add(&self, screen: ScreenBuilder) -> ScreenBuilder {
        match self {
            Self::Section(title) => screen.section(*title),
            Self::Text(text) => screen.text(text.clone()),
            // Rows rather than chips, because a category is a phrase rather
            // than a word. "Fiction -- England -- 19th century" in a chip is a
            // square box holding one line of small type with air above and
            // below it, and a screen of them showed four; the same phrases as
            // rows read as the list they are, several to a screen, with room
            // for the scheme they came from underneath.
            Self::Categories(categories) => {
                screen.rows(categories.iter().enumerate().map(|(index, category)| {
                    let label = category
                        .label
                        .clone()
                        .unwrap_or_else(|| category.term.clone());
                    // The term only when it says something the label does not.
                    // Most catalogs set both to the same string, and a row that
                    // repeats its own title underneath itself is noise.
                    let summary = if category.term == label {
                        String::new()
                    } else {
                        category.term.clone()
                    };
                    (
                        format!("category-{index}"),
                        label,
                        summary,
                        RowLead::Icon(Glyph::Search),
                    )
                }))
            }
            Self::Facts(facts) => screen.facts(facts.clone()),
        }
    }
}

/// What the Read button offers, worked out once from a publication's
/// acquisition links so the details page and the download both agree on it.
#[derive(Clone, Debug, PartialEq)]
enum ReadOffer {
    /// An EPUB or, failing that, plain text -- whichever `best_acquisition`
    /// picked.
    Read,
    /// A sample, never dressed up as the whole book.
    Sample,
    /// Buy, borrow or subscribe only: a price when the catalog stated one,
    /// and never a button that would fail.
    Unavailable(Option<kobo_opds::Price>),
    /// Nothing this application can offer at all -- including the case where
    /// every link on the entry was unsafe and the acquisition list survived
    /// empty by design.
    Nothing,
}

fn read_offer(publication: &Publication) -> ReadOffer {
    if let Some(acquisition) = publication.best_acquisition() {
        return if acquisition.kind == AcquisitionKind::Sample {
            ReadOffer::Sample
        } else {
            ReadOffer::Read
        };
    }
    if publication.acquisition.is_empty() {
        ReadOffer::Nothing
    } else {
        let price = publication
            .acquisition
            .iter()
            .find_map(|acquisition| acquisition.price.clone());
        ReadOffer::Unavailable(price)
    }
}

/// Which of the two formats a download turned out to be, decided from the
/// chosen acquisition's media type before a single byte arrives.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum DownloadKind {
    Epub,
    Text,
}

fn download_kind(media_type: Option<&str>) -> DownloadKind {
    let base = media_type
        .and_then(|value| value.split(';').next())
        .unwrap_or_default();
    if base.eq_ignore_ascii_case("text/plain") {
        DownloadKind::Text
    } else {
        DownloadKind::Epub
    }
}

/// What the device remembers about a book it is keeping.
///
/// A kept book is a blob named after its download address, and a name like
/// `book-1f2e3d4c` is all the shelf can say about it. This is the rest: what
/// the owner would call it, and enough of where it came from to open it as
/// the same book again, so the list of books on the device needs no catalog
/// and no connection.
#[derive(Clone, Debug, Eq, PartialEq)]
struct OnDevice {
    blob: String,
    title: String,
    authors: String,
    /// The download it was kept from, empty for a book kept before this
    /// record existed. Opening needs only the blob; this is what lets the
    /// book's page in a catalog say it is already here.
    href: String,
    media_type: String,
}

impl OnDevice {
    /// The publication this book is opened as.
    ///
    /// Only what reading needs. The catalog's description, cover and
    /// categories are not kept, because none of them is needed to read the
    /// book and every one of them can be had again from the catalog.
    fn publication(&self) -> Publication {
        let acquisition = (!self.href.is_empty())
            .then(|| kobo_opds::Acquisition {
                kind: AcquisitionKind::OpenAccess,
                href: self.href.clone(),
                media_type: (!self.media_type.is_empty()).then(|| self.media_type.clone()),
                title: None,
                length: None,
                price: None,
                indirect: Vec::new(),
                available: true,
            })
            .into_iter()
            .collect();
        Publication {
            title: self.title.clone(),
            identifier: None,
            authors: if self.authors.is_empty() {
                Vec::new()
            } else {
                vec![self.authors.clone()]
            },
            summary: None,
            language: None,
            issued: None,
            published: None,
            updated: None,
            publisher: None,
            rights: None,
            extent: None,
            categories: Vec::new(),
            series: None,
            images: Vec::new(),
            acquisition,
            links: Vec::new(),
        }
    }
}

/// The kept books, each one's title and line as drawn, and which rows fall
/// on each page of the list.
type DeviceRows = (Vec<OnDevice>, Vec<(String, String)>, Vec<Vec<usize>>);

/// A book on its way in, whichever format it turned out to be.
struct Download {
    url: String,
    kind: DownloadKind,
    bytes: Vec<u8>,
    /// The acquisition's own `length`, when the catalog stated one -- what
    /// lets the progress bar show a real fraction rather than only bytes so
    /// far.
    total: Option<u64>,
}

#[allow(clippy::struct_excessive_bools)]
struct Gutenbird {
    view: View,
    /// The screens stepped through to reach the one showing, oldest first.
    ///
    /// Back used to name a fixed destination per screen, and every screen but
    /// one named the shelf. That left the catalog list reachable only through
    /// the globe, which does not look like navigation, and leaving it put the
    /// owner back on the catalog they had pressed the globe to get away from --
    /// a loop with no way out of the catalog they were already in. The root of
    /// a catalog had no Back control at all, because it was the one screen with
    /// nowhere fixed to go.
    ///
    /// Recording the step instead answers both: the catalog list is a screen
    /// above the shelf and Back reaches it, and Back from anywhere undoes the
    /// step that was taken rather than returning to a screen chosen in advance.
    ///
    /// Pages followed inside one catalog are deliberately absent: they are in
    /// [`Gutenbird::stack`], which Back unwinds first, because they are that
    /// catalog's own history rather than the application's.
    trail: Vec<View>,
    /// The search field, which the runtime draws while it is open.
    search_entry: TextEntry,
    /// What was last searched for, shown in the field and put back in it
    /// when it is opened again, so a search is refined rather than retyped.
    query: String,

    catalogs: Vec<Catalog>,
    catalog_page: usize,
    current: usize,
    stack: Vec<StackEntry>,

    /// Which navigation tile picture handle to use next.
    nav_cover_handle: u32,
    /// The lettered covers standing in for the navigation tiles on the page
    /// showing, by the tile they belong to, until their pictures arrive.
    nav_letters: Vec<(usize, TilePicture)>,

    /// The book on the details or reading screen, if any.
    open: Option<Publication>,
    formats: Vec<kobo_opds::Acquisition>,
    format_page: usize,
    open_cover: Option<TilePicture>,
    open_cover_task: Option<(TaskId, u8)>,

    /// Whether the Search screen's toggle asks every catalog at once rather
    /// than only the one open.
    search_all: bool,
    /// Catalogs still to ask, in a federated search already under way.
    all_queue: VecDeque<usize>,
    /// The term a federated search is running, kept so each catalog in the
    /// queue is asked the same thing.
    federated_query: Option<String>,
    federating: bool,

    task: Option<(TaskId, Awaiting)>,
    cached_feed: Option<CachedFeed>,
    /// The shelf is the last saved catalog page, not a fresh fetch.
    /// Whether the answer being taken came from the saved copy.
    ///
    /// True only between restoring a saved page and that page reaching the
    /// stack, which is where the fact is kept.
    restored: bool,
    problem: Option<String>,
    trouble: Option<Failure>,
    /// The page that could not be fetched, and what it was for, so that Try
    /// again asks for that page rather than for something else.
    failed_feed: Option<(String, FeedPurpose)>,

    /// Publications on the current shelf page still to fetch a cover for,
    /// most recently queued first, with attempts already spent.
    wanted: Vec<(usize, u8)>,
    /// Cover fetches in flight at once.
    covers: Vec<(TaskId, usize, u8)>,
    /// Covers the store is being asked about, by the key each answer will
    /// carry.
    looking: Vec<(String, usize)>,
    /// Rows being followed to find their pictures, and what each request is
    /// for. Its own lanes rather than the one exclusive slot: a shelf filling
    /// itself in must never be the reason a tap does nothing.
    filling: Vec<(TaskId, FillStage)>,

    detail_page: usize,

    download: Option<Download>,
    fetched: u32,
    complete: bool,
    /// The open book, and everything holding one costs the device.
    ///
    /// The reader itself, the room reserved for each plate, the queue of
    /// plates still to be turned into pixels and the handles the runtime is
    /// holding them against all live in here, because every one of those is
    /// the same problem in every application that opens a document. What used
    /// to be four fields and six methods of this file is now the shared
    /// [`BookView`], which arXiv reads its papers through as well.
    book: BookView,
    /// The embedded face held for the open book, released with its pictures.
    book_font: Option<FontHandle>,
    place: Option<Memory>,
    keeping: Option<ShelfUpload>,
    /// The record and size of the book `keeping` is writing, taken when the
    /// write starts. By the time it finishes the owner may be on another
    /// book's page, and the download it came from has already been handed to
    /// the shelf.
    keeping_book: Option<(OnDevice, u32)>,
    loading: Option<ShelfDownload>,
    stored: BTreeMap<String, u32>,
    /// Whether the shelf has said what it holds yet.
    stored_known: bool,
    /// Every kept book the device has a record of, oldest first.
    library: Vec<OnDevice>,
    /// Whether the records have been read back. Nothing is written before
    /// they have, or a book kept in the first second after starting would be
    /// written over every record already on the device.
    library_known: bool,
    /// The kept book the reader is open on, when it was opened from the list
    /// of books on this device rather than from a catalog.
    open_blob: Option<String>,
    /// The book that was open when the application was last left, waiting
    /// for the shelf and the records to arrive so it can be opened again.
    resume: Option<String>,
    /// Whether the owner has done anything yet. A book is reopened at start
    /// only on a screen nobody has touched: an owner who has already tapped
    /// a catalog has chosen somewhere else to be.
    touched: bool,
    /// Which book on the device list has its menu open, as an index into
    /// [`Gutenbird::device_books`].
    device_menu: Option<usize>,
    device_page: usize,
    /// The book waiting for the owner to confirm it should be removed.
    removing: Option<String>,
    /// Whether a catalog's first page was dropped half-fetched because the
    /// owner walked away from it, so returning to its shelf asks again.
    abandoned_root: bool,
    failed: Option<String>,
    retryable: bool,

    catalog_setup: ProviderSetup,
}

impl Default for Gutenbird {
    fn default() -> Self {
        Self {
            nav_cover_handle: 0,
            nav_letters: Vec::new(),
            // The catalog list, not a shelf. Starting up opens the catalog
            // that was last open, which is a step taken from here, and that is
            // what puts a way back to the list under the first shelf drawn.
            view: View::Catalogs,
            trail: Vec::new(),
            search_entry: TextEntry::new(),
            query: String::new(),
            catalogs: CATALOGS
                .iter()
                .map(|(name, root, about, known_search)| Catalog {
                    about,
                    known_search,
                    ..Catalog::new(*name, *root, false)
                })
                .collect(),
            current: 0,
            catalog_page: 0,
            stack: Vec::new(),
            open: None,
            formats: Vec::new(),
            format_page: 0,
            open_cover: None,
            open_cover_task: None,
            search_all: false,
            all_queue: VecDeque::new(),
            federated_query: None,
            federating: false,
            task: None,
            cached_feed: None,
            restored: false,
            problem: None,
            trouble: None,
            failed_feed: None,
            wanted: Vec::new(),
            covers: Vec::new(),
            looking: Vec::new(),
            filling: Vec::new(),
            detail_page: 0,
            download: None,
            fetched: 0,
            complete: false,
            book: BookView::new().sweeping(),
            book_font: None,
            place: None,
            keeping: None,
            keeping_book: None,
            loading: None,
            stored: BTreeMap::new(),
            stored_known: false,
            library: Vec::new(),
            library_known: false,
            open_blob: None,
            resume: None,
            touched: false,
            device_menu: None,
            device_page: 0,
            removing: None,
            abandoned_root: false,
            failed: None,
            retryable: false,
            catalog_setup: ProviderSetup::public("catalog").expect("static catalog setup"),
        }
    }
}

impl Gutenbird {
    /// Whether the page on screen is being fetched again behind itself. It
    /// stays readable meanwhile rather than turning into a skeleton.
    fn reloading(&self) -> bool {
        matches!(self.task, Some((_, Awaiting::Feed(FeedPurpose::Reload, _))))
    }

    /// Fetches the page on top of the shelf again if it is a saved copy.
    ///
    /// A page restored while the reader was offline said "Reconnect to
    /// refresh", and coming back to Gutenbird on Wi-Fi left it saying so
    /// with nothing on screen able to refresh it. Asked when the shelf is
    /// shown again, quietly, and only when nothing else is being fetched.
    fn refresh_saved_page(&mut self, context: &mut Context) {
        if self.view != View::Shelf || self.task.is_some() {
            return;
        }
        let Some(url) = self
            .stack
            .last()
            .filter(|entry| entry.saved)
            .map(|entry| entry.url.clone())
        else {
            return;
        };
        self.spawn_feed(context, url, FeedPurpose::Reload);
    }

    fn awaiting_feed(&self) -> bool {
        matches!(
            self.task,
            Some((
                _,
                Awaiting::Feed(..)
                    | Awaiting::DiscoverRoot { .. }
                    | Awaiting::DiscoverDescription { .. }
            ))
        )
    }

    fn awaiting_book(&self) -> bool {
        matches!(self.task, Some((_, Awaiting::Book)))
    }

    fn current_catalog(&self) -> &Catalog {
        &self.catalogs[self.current]
    }

    fn show(&self, context: &mut Context) {
        let screen = match self.view {
            View::Catalogs => self.catalogs_screen(context),
            View::AddCatalog => self.add_catalog_screen(),
            View::Shelf => self.shelf_screen(context),
            View::Search => self.search_screen(),
            View::Details => self.details_screen(context),
            View::Formats => self.formats_screen(),
            View::Reading => self.reading_screen(context),
            View::Device => self.device_screen(context),
            View::RemoveBook => self.remove_screen(),
        };
        // The application draws its own Back wherever it has somewhere to go,
        // which is every screen except the catalog list with nothing open over
        // it. Only there does Back mean leaving.
        context.set_screen(screen.with_own_back(self.can_go_back()));
    }

    /// Takes a step to another screen, remembering the one being left.
    ///
    /// For a step forward only. A screen returned to unwinds the trail through
    /// [`Self::back_to`] instead, or the trail grows by one every time an
    /// owner walks the same two screens.
    fn go(&mut self, view: View) {
        if self.view == view {
            return;
        }
        self.trail.push(self.view);
        // Bounded, because a reader who paces between a shelf and its search
        // for an hour is still only ever going to press Back a few times, and
        // an unbounded list of where they have been is a leak with a nice name.
        if self.trail.len() > MAX_TRAIL {
            self.trail.remove(0);
        }
        self.view = view;
    }

    /// Returns to a screen, undoing the step that left it.
    ///
    /// The step is only undone when it is the one on top: a screen that
    /// finished for its own reasons -- a download that failed back to the
    /// book page -- is arriving somewhere rather than retracing.
    fn back_to(&mut self, view: View) {
        if self.trail.last() == Some(&view) {
            self.trail.pop();
        }
        self.view = view;
    }

    /// The screen Back would return to, without taking the step.
    fn way_back(&self) -> Option<View> {
        self.trail
            .iter()
            .rev()
            .copied()
            .find(|previous| *previous != self.view)
    }

    /// Whether Back is the application's to answer rather than the runtime's.
    fn can_go_back(&self) -> bool {
        self.way_back().is_some()
            || (self.view == View::Shelf && self.stack.len() > 1)
            || (self.view == View::Device && self.device_menu.is_some())
    }

    /// Takes the step [`Self::way_back`] describes.
    ///
    /// Entries matching the screen already showing are dropped on the way
    /// past. A search answer replaces the shelf without being a step from it,
    /// so the shelf can be both where the trail points and where the owner
    /// already is, and Back that appears to do nothing is worse than Back that
    /// goes too far.
    fn step_back(&mut self) -> Option<View> {
        while let Some(previous) = self.trail.pop() {
            if previous != self.view {
                return Some(previous);
            }
        }
        None
    }

    // ---------------------------------------------------------------
    // Catalogs
    // ---------------------------------------------------------------

    /// The top of the first screen: the books already here, then the
    /// catalogs to find more in.
    ///
    /// The books on the device come first because they are the one thing on
    /// this screen that works on a train. They used to have no screen at
    /// all: a book downloaded yesterday could only be reached by finding it
    /// in its catalog again, which needs the connection the owner may not
    /// have.
    fn catalogs_prefix(&self) -> ScreenBuilder {
        let mut screen = ScreenBuilder::new("gutenbird-catalogs")
            .top_bar("Gutenbird")
            .top_bar_glyph("add-catalog", "Add a catalog", Glyph::Plus);
        if let Some(problem) = &self.problem {
            screen = screen.banner(BannerLevel::Attention, problem.clone());
        }
        screen
            .rows([(
                "device",
                "On this device",
                self.offline_summary(),
                Glyph::Book,
            )])
            .section("Catalogs")
    }

    /// How many books are kept here and what they weigh, said the way every
    /// application that keeps things for offline reading says it.
    fn offline_summary(&self) -> String {
        let books = self.device_books();
        let bytes = books
            .iter()
            .map(|book| u64::from(self.stored.get(&book.blob).copied().unwrap_or(0)))
            .sum();
        kobo_bookview::offline::ready_offline(books.len(), bytes, "book", "books")
    }

    fn catalog_rows(&self, context: &Context) -> Vec<(String, String, &'static str)> {
        self.catalogs
            .iter()
            .enumerate()
            .map(|(index, catalog)| {
                // "Open" here read as a button on a row that is opened by
                // tapping it anywhere; this marks the catalog being browsed.
                let state = if index == self.current { "Current" } else { "" };
                (
                    context.clamped_row_beside(&catalog.name, state, 2, false),
                    context.clamped_row(catalog.summary(), 2, false),
                    state,
                )
            })
            .collect()
    }

    fn catalog_pages(
        &self,
        context: &Context,
        rows: &[(String, String, &'static str)],
    ) -> Vec<Vec<usize>> {
        let metrics = context.metrics();
        let rows = rows
            .iter()
            .map(|(title, root, state)| (title.as_str(), root.as_str(), *state))
            .collect::<Vec<_>>();
        kobo_ui::with_text_scale(metrics.text_scale, || {
            let used = self
                .catalogs_prefix()
                .build()
                .layout_with(&metrics, &Chrome::measuring(true))
                .content_used();
            let mut area = metrics.prose_area(true, false);
            area.height = area
                .height
                .saturating_sub(metrics.status_band_height())
                .saturating_sub(metrics.page_position_band())
                .saturating_sub(used)
                .saturating_sub(if used > 0 { area.gap } else { 0 })
                .max(1);
            kobo_ui::paginate_rows_with_trailing(&rows, &metrics, area)
        })
    }

    fn catalogs_screen(&self, context: &Context) -> kobo_sdk::Screen {
        let rows = self.catalog_rows(context);
        let pages = self.catalog_pages(context, &rows);
        let current = self.catalog_page.min(pages.len().saturating_sub(1));
        let mut screen = self.catalogs_prefix().rows_with_trailing(
            pages.get(current).into_iter().flatten().map(|&index| {
                let (name, root, state) = &rows[index];
                (
                    format!("catalog-{index}"),
                    name.clone(),
                    root.clone(),
                    RowLead::Icon(Glyph::Book),
                    *state,
                )
            }),
        );
        if pages.len() > 1 {
            screen = screen
                .page_turns("catalogs-previous", "catalogs-next")
                .page_position(
                    u16::try_from(current + 1).unwrap_or(u16::MAX),
                    u16::try_from(pages.len()).unwrap_or(u16::MAX),
                );
        }
        screen.build()
    }

    fn add_catalog_screen(&self) -> kobo_sdk::Screen {
        self.catalog_setup.screen()
    }

    // ---------------------------------------------------------------
    // On this device
    // ---------------------------------------------------------------

    /// Every book kept on the device, newest first.
    ///
    /// The shelf is the authority on what is here and the records only on
    /// what each book is called. A record whose book has gone is not listed,
    /// and a book with no record is, because it is still a book the owner
    /// downloaded and it still opens.
    fn device_books(&self) -> Vec<OnDevice> {
        let mut books: Vec<OnDevice> = self
            .library
            .iter()
            .rev()
            .filter(|book| self.stored.contains_key(&book.blob))
            .cloned()
            .collect();
        for blob in self.stored.keys().filter(|name| name.starts_with("book-")) {
            if !books.iter().any(|book| book.blob == *blob) {
                books.push(OnDevice {
                    blob: blob.clone(),
                    title: String::new(),
                    authors: String::new(),
                    href: String::new(),
                    media_type: String::new(),
                });
            }
        }
        books
    }

    /// The line under a kept book's title: who wrote it and what it weighs.
    fn device_line(&self, book: &OnDevice) -> String {
        let size = kobo_bookview::offline::size(u64::from(
            self.stored.get(&book.blob).copied().unwrap_or(0),
        ));
        if book.authors.is_empty() {
            size
        } else {
            format!("{} \u{b7} {size}", book.authors)
        }
    }

    /// The kept books, their rows as drawn, and how the rows fall into pages.
    ///
    /// One place for all three, so the screen and the page turns cannot come
    /// to disagree about how many pages there are.
    fn device_rows(&self, context: &Context) -> DeviceRows {
        let books = self.device_books();
        let rows: Vec<(String, String)> = books
            .iter()
            .map(|book| {
                (
                    context.clamped_row_with_menu(device_title(book), 2, false),
                    context.one_line_row_with_menu(&self.device_line(book), false),
                )
            })
            .collect();
        let borrowed: Vec<(&str, &str)> = rows
            .iter()
            .map(|(title, line)| (title.as_str(), line.as_str()))
            .collect();
        let pages =
            context.paginate_rows_with_menu_below_notice(&borrowed, false, self.problem.as_deref());
        (books, rows, pages)
    }

    /// Drops a catalog answer the owner has walked away from.
    ///
    /// A page that landed after its owner had gone elsewhere used to put
    /// itself on the panel over wherever they had gone: back on the list of
    /// catalogs, inside the books on this device, or on the shelf a search
    /// was abandoned from.
    fn abandon_feed(&mut self, context: &mut Context) {
        if !self.awaiting_feed() {
            return;
        }
        if let Some((task, awaiting)) = self.task.take() {
            context.cancel(task);
            self.abandoned_root = matches!(awaiting, Awaiting::Feed(FeedPurpose::Root { .. }, _));
        }
        self.cached_feed = None;
        self.stop_federating();
    }

    /// Asks for the open catalog again when Back arrives at a shelf whose
    /// first page was abandoned on the way out, so the shelf fills in rather
    /// than saying there is nothing in it.
    ///
    /// Only then. A catalog whose first page is a single book opens straight
    /// onto that book and leaves the shelf empty behind it, and asking again
    /// on the way back would open the book again: a Back that could never
    /// leave.
    fn refill_shelf(&mut self, context: &mut Context) {
        if self.view == View::Shelf
            && self.stack.is_empty()
            && self.task.is_none()
            && std::mem::take(&mut self.abandoned_root)
        {
            let root = self.current_catalog().root.clone();
            self.spawn_feed(
                context,
                root,
                FeedPurpose::Root {
                    catalog: self.current,
                },
            );
        }
    }

    /// Answers the actions of the list of kept books and of the question
    /// before one is removed. Returns whether the action was one of those.
    fn device_action(&mut self, context: &mut Context, action: ActionId) -> bool {
        if !matches!(self.view, View::Device | View::RemoveBook) && action == action_id("device") {
            self.abandon_feed(context);
            self.problem = None;
            self.device_page = 0;
            self.device_menu = None;
            self.go(View::Device);
            self.show(context);
            return true;
        }
        if self.view == View::RemoveBook {
            if action == action_id("remove-confirm") {
                if let Some(blob) = self.removing.take() {
                    self.remove_from_device(context, &blob);
                }
            } else if action == action_id("remove-keep") || action == ActionId::BACK {
                self.removing = None;
            } else {
                return false;
            }
            self.back_to(View::Device);
            self.show(context);
            return true;
        }
        if self.view != View::Device {
            return false;
        }
        // An open menu takes Back before the list does: the scrim beside a
        // popover sends Back, and the list would otherwise be left with it.
        if action == ActionId::BACK {
            if self.device_menu.take().is_some() {
                self.show(context);
                return true;
            }
            // A book still being read off the shelf would otherwise open over
            // whatever screen the owner has gone back to.
            if self.loading.take().is_some() {
                self.open_blob = None;
                self.open = None;
            }
            return false;
        }
        let (books, _, pages) = self.device_rows(context);
        let last = pages.len().saturating_sub(1);
        if action == action_id("device-next") {
            self.device_menu = None;
            self.device_page = self.device_page.min(last).saturating_add(1).min(last);
        } else if action == action_id("device-back") {
            self.device_menu = None;
            self.device_page = self.device_page.min(last).saturating_sub(1);
        } else if action == action_id("device-remove") {
            let Some(book) = self.device_menu.take().and_then(|index| books.get(index)) else {
                return false;
            };
            self.removing = Some(book.blob.clone());
            self.go(View::RemoveBook);
        } else if let Some(index) =
            (0..books.len()).find(|index| action == action_id(&format!("device-menu-{index}")))
        {
            self.device_menu = Some(index);
        } else if let Some(book) = (0..books.len())
            .find(|index| action == action_id(&format!("device-{index}")))
            .and_then(|index| books.get(index))
        {
            if self.loading.is_some() {
                return true;
            }
            let blob = book.blob.clone();
            self.open_from_device(context, &blob);
        } else {
            return false;
        }
        self.show(context);
        true
    }

    fn device_screen(&self, context: &Context) -> kobo_sdk::Screen {
        let mut screen = ScreenBuilder::new("gutenbird-device").top_bar("On this device");
        let notice = self.problem.as_deref();
        if let Some(problem) = notice {
            screen = screen.banner(BannerLevel::Attention, problem);
        }
        if self.loading.is_some() {
            return screen.activity("Opening the book", None).build();
        }
        if !self.stored_known {
            return screen
                .activity("Looking for books on this device", None)
                .build();
        }
        let (books, rows, pages) = self.device_rows(context);
        if books.is_empty() {
            return screen
                .empty_state(
                    "Open a book in a catalog and tap Read. It stays here, ready to read \
                     without a connection.",
                )
                .build();
        }
        let page = self.device_page.min(pages.len().saturating_sub(1));
        let shown = pages.get(page).cloned().unwrap_or_default();
        screen = screen.rows_with_menu(shown.iter().map(|&index| {
            (
                format!("device-{index}"),
                rows[index].0.clone(),
                rows[index].1.clone(),
                Glyph::Book,
                format!("device-menu-{index}"),
            )
        }));
        // Anchored only while its row is on the panel, for the reason the
        // feeds list gives: a popover hung off a control that a page turn took
        // away has nothing to hang from.
        if let Some(open) = self.device_menu.filter(|open| shown.contains(open)) {
            screen = screen.row_overflow(
                format!("device-menu-{open}"),
                true,
                [("device-remove", "Remove from this device", Glyph::Trash)],
            );
        }
        if pages.len() > 1 {
            screen = screen
                .page_turns("device-back", "device-next")
                .page_position(
                    u16::try_from(page + 1).unwrap_or(u16::MAX),
                    u16::try_from(pages.len()).unwrap_or(u16::MAX),
                );
        }
        screen.build()
    }

    /// Asks before a book is taken off the device.
    ///
    /// Removing is the one thing on that list that cannot be undone without a
    /// connection, so it is a question with its answer spelled out rather
    /// than a tap that happens.
    fn remove_screen(&self) -> kobo_sdk::Screen {
        let title = self
            .removing
            .as_ref()
            .and_then(|blob| {
                self.device_books()
                    .into_iter()
                    .find(|book| book.blob == *blob)
            })
            .map_or_else(
                || "this book".to_owned(),
                |book| device_title(&book).to_owned(),
            );
        ScreenBuilder::new("gutenbird-remove")
            .top_bar("Remove book")
            .text(format!(
                "Remove {title} from this device? Reading it again means downloading it \
                 again. Your place in it is kept."
            ))
            .primary_button("remove-confirm", "Remove")
            .button("remove-keep", "Keep it")
            .build()
    }

    /// Opens a kept book straight from the device, with no catalog involved.
    ///
    /// Everything [`Self::open_publication`] forgets about the last book is
    /// forgotten here too, and the book is read from the shelf at once rather
    /// than shown on a page with a Read button: the owner chose this book
    /// from a list of books they already have.
    fn open_from_device(&mut self, context: &mut Context, blob: &str) {
        let publication = self
            .library
            .iter()
            .rev()
            .find(|book| book.blob == blob)
            .map_or_else(
                || {
                    OnDevice {
                        blob: blob.to_owned(),
                        title: String::new(),
                        authors: String::new(),
                        href: String::new(),
                        media_type: String::new(),
                    }
                    .publication()
                },
                OnDevice::publication,
            );
        if let Some((task, _)) = self.open_cover_task.take() {
            context.cancel(task);
        }
        context.drop_picture(OPEN_COVER_HANDLE);
        self.open_cover = None;
        self.formats.clear();
        self.format_page = 0;
        self.detail_page = 0;
        self.download = None;
        self.fetched = 0;
        self.complete = false;
        self.book.close(context);
        self.place = None;
        self.failed = None;
        self.problem = None;
        self.trouble = None;
        self.device_menu = None;
        self.open = Some(publication);
        self.open_blob = Some(blob.to_owned());
        if let Some((_, place)) = self.open_keys() {
            context.store().load(place);
        }
        let mut download = ShelfDownload::new(blob.to_owned());
        download.start(context);
        self.loading = Some(download);
    }

    /// Goes back into the book that was open when the application was last
    /// left, once the device has said it is still here.
    ///
    /// Starting used to open the last catalog whatever the owner had been
    /// doing, so somebody halfway through a chapter came back to a page of
    /// covers, with their book three screens and a connection away.
    fn resume_reading(&mut self, context: &mut Context) {
        if self.touched {
            self.resume = None;
            return;
        }
        if !self.stored_known || !self.library_known {
            return;
        }
        let Some(blob) = self.resume.take() else {
            return;
        };
        if !self.stored.contains_key(&blob) {
            context.store().forget(READING_KEY);
            return;
        }
        // The catalog opened at start is not what anybody is waiting for now,
        // and an answer landing behind the book would put the shelf over it.
        if let Some((task, Awaiting::Feed(..))) = &self.task {
            context.cancel(*task);
            self.task = None;
        }
        self.cached_feed = None;
        self.abandon_hydration(context);
        self.stop_federating();
        self.trail = vec![View::Catalogs];
        self.view = View::Device;
        self.open_from_device(context, &blob);
    }

    /// Records a book the device is keeping, replacing any older record of it.
    fn remember_on_device(&mut self, context: &mut Context, book: OnDevice) {
        self.library.retain(|kept| kept.blob != book.blob);
        self.library.push(book);
        self.save_library(context);
    }

    /// Writes the records of kept books back, once the device's own copy has
    /// been read. Skipped past [`MAX_STORE_VALUE`], which is thousands of
    /// books, for the reason the catalog registry gives.
    fn save_library(&mut self, context: &mut Context) {
        if !self.library_known {
            return;
        }
        let bytes = encode_library(&self.library);
        if bytes.len() <= MAX_STORE_VALUE {
            context.store().save(LIBRARY_KEY, bytes);
        }
    }

    /// Takes a book off the device, with its record.
    fn remove_from_device(&mut self, context: &mut Context, blob: &str) {
        context.shelf().remove(blob.to_owned());
        self.stored.remove(blob);
        self.library.retain(|kept| kept.blob != blob);
        self.save_library(context);
        if self.open_blob.as_deref() == Some(blob) {
            self.close_book(context);
            self.open_blob = None;
            self.open = None;
        }
    }

    /// Enters the reader, and remembers which kept book it is open on so that
    /// coming back to the application comes back to the book.
    fn enter_reading(&mut self, context: &mut Context) {
        if self.view == View::Reading {
            return;
        }
        self.go(View::Reading);
        if let Some((blob, _)) = self.open_keys() {
            context.store().save(READING_KEY, blob.into_bytes());
        }
    }

    /// Leaves the reader for the screen it was opened from, and forgets that
    /// a book was open.
    fn leave_book(&mut self, context: &mut Context) {
        if self.open.is_some() {
            self.close_book(context);
        }
        context.store().forget(READING_KEY);
        if let Some(previous) = self.step_back() {
            self.stop_federating();
            self.view = previous;
        }
    }

    fn finish_catalog_setup(&mut self, context: &mut Context, bytes: &[u8]) {
        let url = self.catalog_setup.address().to_owned();
        if kobo_opds::parse(bytes, &url).is_err() {
            self.catalog_setup.invalid_response();
            return;
        }
        if !self.catalog_setup.verified() {
            return;
        }
        self.current =
            if let Some(index) = self.catalogs.iter().position(|catalog| catalog.root == url) {
                index
            } else {
                self.catalogs
                    .push(Catalog::new(catalog_display_name(&url), url.clone(), true));
                self.save_registry(context);
                self.catalogs.len() - 1
            };
        self.save_last_open(context);
        if bytes.len() <= MAX_STORE_VALUE {
            context.store().save(page_key(&url), bytes.to_vec());
        }
        self.stop_federating();
        self.stack.clear();
        self.back_to(View::Catalogs);
        self.go(View::Shelf);
        self.took_feed(
            context,
            bytes,
            FeedPurpose::Root {
                catalog: self.current,
            },
            url,
        );
    }

    /// Whether a reader-typed address is worth trying at all.
    ///
    /// Only `https`, because the runtime refuses anything else and a catalog
    /// that fails at the first fetch has already cost the reader a tap. Not a
    /// full URL grammar -- the fetch itself is the real test of that -- but
    /// enough to refuse an empty field, a bare word, or a scheme this device
    /// will never open before it is written to the registry at all.
    fn looks_like_a_catalog_url(text: &str) -> bool {
        let text = text.trim();
        text.len() > "https://".len()
            && text.to_ascii_lowercase().starts_with("https://")
            && !text.contains(char::is_whitespace)
    }

    fn open_catalog(&mut self, context: &mut Context) {
        self.stop_federating();
        self.stack.clear();
        self.go(View::Shelf);
        let root = self.current_catalog().root.clone();
        self.save_last_open(context);
        self.spawn_feed(
            context,
            root,
            FeedPurpose::Root {
                catalog: self.current,
            },
        );
    }

    /// Writes the added-catalog registry back, refusing to write past
    /// [`MAX_STORE_VALUE`] -- 256 KiB, which a list of catalog addresses and
    /// names could only approach after several thousand additions, far past
    /// what a reader would ever type in by hand. A write that would exceed
    /// it is silently skipped rather than truncated: a half-written registry
    /// would forget catalogs from the middle of the list rather than only
    /// the newest one.
    fn save_registry(&mut self, context: &mut Context) {
        let bytes = encode_registry(&self.catalogs);
        if bytes.len() <= MAX_STORE_VALUE {
            context.store().save(REGISTRY_KEY, bytes);
        }
    }

    fn save_last_open(&mut self, context: &mut Context) {
        context.store().save(
            LAST_OPEN_KEY,
            self.current_catalog().root.clone().into_bytes(),
        );
    }

    // ---------------------------------------------------------------
    // Feed fetching
    // ---------------------------------------------------------------

    fn spawn_feed(&mut self, context: &mut Context, url: String, purpose: FeedPurpose) {
        self.problem = None;
        self.trouble = None;
        self.failed_feed = None;
        // The shelf's own work runs in lanes of its own and never holds the
        // slot this needs, but a page the reader has left is not worth
        // finishing, so its pictures are dropped rather than waited for.
        self.abandon_hydration(context);
        let key = page_key(&url);
        context.store().load(key.clone());
        self.cached_feed = Some(CachedFeed {
            key,
            url: url.clone(),
            purpose,
            bytes: None,
            failed: false,
        });
        let headers = vec![Header::new("Accept", kobo_opds::ACCEPT)];
        if let Some(task) = context.spawn_retrying(Task::Fetch {
            url: url.clone(),
            offset: 0,
            max_bytes: FEED_BYTES,
            credential: None,
            headers,
        }) {
            context.log(LogLevel::Info, format!("feed {task:?} <- {url}"));
            self.task = Some((task, Awaiting::Feed(purpose, url)));
        } else {
            context.log(LogLevel::Warn, format!("feed refused, lanes full: {url}"));
            self.problem = Some("Too much is already in flight.".to_owned());
        }
    }

    fn restore_cached_feed(&mut self, context: &mut Context) {
        if !self
            .cached_feed
            .as_ref()
            .is_some_and(|cache| cache.failed && cache.bytes.is_some())
        {
            return;
        }
        let cache = self.cached_feed.take().expect("cached response ready");
        self.problem = None;
        self.trouble = None;
        self.restored = true;
        self.took_feed(
            context,
            &cache.bytes.unwrap_or_default(),
            cache.purpose,
            cache.url,
        );
        self.show(context);
    }

    /// Follows a navigation row, or the current catalog's own root: fetches
    /// it and pushes the result onto the stack once it lands.
    fn follow(&mut self, context: &mut Context, href: String) {
        self.spawn_feed(
            context,
            href,
            FeedPurpose::Push {
                catalog: self.current,
            },
        );
    }

    fn ask_more(&mut self, context: &mut Context) {
        if self.task.is_some() {
            return;
        }
        let Some(next) = self.stack.last().and_then(|entry| entry.next.clone()) else {
            return;
        };
        self.spawn_feed(context, next, FeedPurpose::More);
    }

    /// Which document opens straight onto a book's page rather than a shelf.
    ///
    /// One publication, or one book in a pair of editions that differ only in
    /// their pictures. A title alone is not an edition identity: catalogs
    /// offer different translations, publishers and printings under the same
    /// title, and those stay a choice on the shelf.
    fn resolve_entry(feed: &Feed) -> Option<Publication> {
        if !feed.navigation.is_empty() {
            return None;
        }
        match feed.publications.as_slice() {
            [only] => Some(only.clone()),
            editions => picture_editions(editions),
        }
    }

    fn took_feed(
        &mut self,
        context: &mut Context,
        bytes: &[u8],
        purpose: FeedPurpose,
        base: String,
    ) {
        let Ok(mut feed) = kobo_opds::parse(bytes, &base) else {
            context.log(LogLevel::Warn, format!("unreadable answer from {base}"));
            if matches!(purpose, FeedPurpose::Federated { .. }) {
                self.advance_federated(context);
                return;
            }
            self.problem = Some("That catalog's answer could not be read.".to_owned());
            self.view = View::Shelf;
            return;
        };
        fold_groups(&mut feed);
        let restored = std::mem::take(&mut self.restored);
        match purpose {
            FeedPurpose::Root { catalog } => {
                self.seed_search(catalog, &feed);
                if let Some(publication) = Self::resolve_entry(&feed) {
                    self.open_publication(context, publication);
                } else {
                    self.stack = vec![StackEntry::fresh(feed, base).with_saved(restored)];
                    self.view = View::Shelf;
                    self.want_covers(context);
                    self.hydrate_visible(context);
                }
            }
            FeedPurpose::Push { catalog } => {
                self.seed_search(catalog, &feed);
                if let Some(publication) = Self::resolve_entry(&feed) {
                    self.open_publication(context, publication);
                } else {
                    self.stack
                        .push(StackEntry::fresh(feed, base).with_saved(restored));
                    self.view = View::Shelf;
                    self.want_covers(context);
                    self.hydrate_visible(context);
                }
            }
            FeedPurpose::More => {
                if let Some(entry) = self.stack.last_mut() {
                    // More rows on the same page: saved rows make it a saved
                    // page, and fetched ones do not take that back, since the
                    // rows already on it came from where they came from.
                    entry.saved |= restored;
                    let origin = entry.url.clone();
                    let next = feed
                        .next()
                        .map(|link| link.href.clone())
                        .filter(|next| kobo_opds::same_origin(next, &origin));
                    let room = MAX_PUBLICATIONS.saturating_sub(entry.feed.publications.len());
                    entry.feed.navigation.extend(feed.navigation);
                    entry
                        .feed
                        .publications
                        .extend(feed.publications.into_iter().take(room));
                    entry.covers.resize(entry.feed.publications.len(), None);
                    entry.next = next;
                    let pages = shelf_pages(entry);
                    entry.page = (entry.page + 1).min(pages.saturating_sub(1));
                }
                self.view = View::Shelf;
                self.want_covers(context);
                self.hydrate_visible(context);
            }
            FeedPurpose::Reload => {
                // Only over the page it was asked for: Back may have taken
                // the reader somewhere else while it was on its way.
                if let Some(entry) = self.stack.last_mut().filter(|entry| entry.url == base) {
                    let mut fresh = StackEntry::fresh(feed, base).with_saved(restored);
                    fresh.page = entry.page.min(shelf_pages(&fresh).saturating_sub(1));
                    // The same books keep the covers already drawn rather
                    // than going blank while they are fetched again.
                    if fresh.feed.publications == entry.feed.publications {
                        fresh.covers = std::mem::take(&mut entry.covers);
                    }
                    if fresh.feed.navigation == entry.feed.navigation {
                        fresh.nav_covers = std::mem::take(&mut entry.nav_covers);
                    }
                    *entry = fresh;
                    self.want_covers(context);
                    self.hydrate_visible(context);
                }
            }
            FeedPurpose::Federated { catalog } => {
                let name = self.catalogs[catalog].name.clone();
                if let Some(entry) = self.stack.last_mut() {
                    let room = MAX_PUBLICATIONS.saturating_sub(
                        entry.feed.publications.len() + entry.feed.navigation.len(),
                    );
                    let links = feed.navigation.len().min(room);
                    entry
                        .navigation_sources
                        .extend(std::iter::repeat_n(catalog, links));
                    entry
                        .feed
                        .navigation
                        .extend(feed.navigation.into_iter().take(links));
                    entry.nav_covers.resize(entry.feed.navigation.len(), None);
                    let room = room - links;
                    let taken: Vec<Publication> =
                        feed.publications.into_iter().take(room).collect();
                    entry.sources.extend(std::iter::repeat_n(name, taken.len()));
                    entry.feed.publications.extend(taken);
                    entry.covers.resize(entry.feed.publications.len(), None);
                }
                self.view = View::Shelf;
                self.advance_federated(context);
            }
        }
    }

    /// Opportunistically remembers a catalog's search capability from any
    /// feed of it this application already fetched, so a search on the
    /// catalog the reader is already looking at costs nothing extra.
    fn seed_search(&mut self, catalog: usize, feed: &Feed) {
        if self.catalogs[catalog].search != SearchState::Unknown {
            return;
        }
        let Some(link) = feed.search() else {
            self.catalogs[catalog].search = SearchState::None;
            return;
        };
        if let Some(way) = direct_search_way(link) {
            self.catalogs[catalog].search = SearchState::Known(way);
        }
        // Otherwise the link names an OpenSearch description document this
        // application has not fetched yet -- left unresolved until a search
        // is actually attempted, at which point `begin_search` fetches it.
    }

    fn open_publication(&mut self, context: &mut Context, publication: Publication) {
        self.formats = publication
            .acquisition
            .iter()
            .filter(|acquisition| {
                let mut candidate = publication.clone();
                candidate.acquisition = vec![(*acquisition).clone()];
                candidate.best_acquisition().is_some() && affordable(acquisition)
            })
            .cloned()
            .collect();
        self.format_page = 0;
        self.open = Some(publication);
        self.open_blob = None;
        // Given back, not merely forgotten. Every book's cover is held against
        // the same handle, and the frame this page reserves names that handle
        // before any bytes have arrived for it -- so the runtime, still
        // holding the last book's pixels, drew them. On the panel, opening The
        // Tale of Peter Rabbit showed Pride and Prejudice's peacock in the
        // space Beatrix Potter's cover was about to take.
        context.drop_picture(OPEN_COVER_HANDLE);
        self.open_cover = None;
        self.open_cover_task = None;
        self.detail_page = 0;
        self.go(View::Details);
        self.download = None;
        self.fetched = 0;
        self.complete = false;
        // Unconditionally, unlike closing a book: arriving at another
        // publication abandons whatever was in flight, so there is nothing
        // left that could ask these back later.
        self.book.close(context);
        self.place = None;
        self.loading = None;
        self.failed = None;
        self.problem = None;
        self.trouble = None;
        if let Some((_, place)) = self.open_keys() {
            context.store().load(place);
        }
        self.ask_open_cover(context);
    }

    // ---------------------------------------------------------------
    // Search
    // ---------------------------------------------------------------

    fn begin_search(
        &mut self,
        context: &mut Context,
        catalog: usize,
        query: String,
        federated: bool,
    ) {
        match self.catalogs[catalog].search.clone() {
            SearchState::Known(way) => self.issue_search(context, catalog, &query, &way, federated),
            SearchState::None => self.search_unavailable(context, federated),
            SearchState::Unknown => {
                let root = self.catalogs[catalog].root.clone();
                let headers = vec![Header::new("Accept", kobo_opds::ACCEPT)];
                match context.spawn_retrying(Task::Fetch {
                    url: root,
                    offset: 0,
                    max_bytes: FEED_BYTES,
                    credential: None,
                    headers,
                }) {
                    Some(task) => {
                        self.task = Some((
                            task,
                            Awaiting::DiscoverRoot {
                                catalog,
                                query,
                                federated,
                            },
                        ));
                    }
                    None => self.problem = Some("Too much is already in flight.".to_owned()),
                }
            }
        }
    }

    fn issue_search(
        &mut self,
        context: &mut Context,
        catalog: usize,
        query: &str,
        way: &SearchWay,
        federated: bool,
    ) {
        let Some(url) = way.expand(query) else {
            self.search_unavailable(context, federated);
            return;
        };
        self.push_recent(catalog, query);
        let purpose = if federated {
            FeedPurpose::Federated { catalog }
        } else {
            FeedPurpose::Push { catalog }
        };
        self.spawn_feed(context, url, purpose);
    }

    /// What a search does once a catalog's `OpenSearch` description could not
    /// be fetched or read: run on the search [`CATALOGS`] knows for it, or
    /// say the catalog has none.
    fn description_unusable(
        &mut self,
        context: &mut Context,
        catalog: usize,
        query: &str,
        federated: bool,
    ) {
        if let Some(way) = self.catalogs[catalog].known_search() {
            self.catalogs[catalog].search = SearchState::Known(way.clone());
            self.issue_search(context, catalog, query, &way, federated);
        } else {
            self.catalogs[catalog].search = SearchState::None;
            self.search_unavailable(context, federated);
        }
    }

    fn search_unavailable(&mut self, context: &mut Context, federated: bool) {
        if federated {
            self.advance_federated(context);
        } else {
            self.problem = Some("This catalog has no search.".to_owned());
            self.show(context);
        }
    }

    /// What a fetch of a catalog's root, made solely to discover its search
    /// capability, should do once it lands: read the `search` link straight
    /// off (or find that the catalog has none), or fetch the `OpenSearch`
    /// description document a 1.x link points at before a search can run at
    /// all.
    fn took_discover_root(
        &mut self,
        context: &mut Context,
        bytes: &[u8],
        root: &str,
        catalog: usize,
        query: String,
        federated: bool,
    ) {
        let Ok(feed) = kobo_opds::parse(bytes, root) else {
            self.catalogs[catalog].search = SearchState::None;
            self.search_unavailable(context, federated);
            return;
        };
        let Some(link) = feed.search() else {
            self.catalogs[catalog].search = SearchState::None;
            self.search_unavailable(context, federated);
            return;
        };
        if let Some(way) = direct_search_way(link) {
            self.catalogs[catalog].search = SearchState::Known(way.clone());
            self.issue_search(context, catalog, &query, &way, federated);
            return;
        }
        let url = link.href.clone();
        let headers = vec![Header::new(
            "Accept",
            "application/opensearchdescription+xml",
        )];
        match context.spawn_retrying(Task::Fetch {
            url: url.clone(),
            offset: 0,
            max_bytes: FEED_BYTES,
            credential: None,
            headers,
        }) {
            Some(id) => {
                self.task = Some((
                    id,
                    Awaiting::DiscoverDescription {
                        catalog,
                        query,
                        federated,
                        url,
                    },
                ));
            }
            None => self.search_unavailable(context, federated),
        }
    }

    fn push_recent(&mut self, catalog: usize, term: &str) {
        let catalog = &mut self.catalogs[catalog];
        catalog.recent.retain(|held| held != term);
        catalog.recent.insert(0, term.to_owned());
        catalog.recent.truncate(MAX_RECENT);
    }

    /// The search text a `category-N` chip on the open book's page stands
    /// for, resolved against the open book's own categories rather than a
    /// stored string, so a chip tapped after the book behind it has changed
    /// cannot launch a search for a category that book never had.
    fn category_for(&self, action: ActionId) -> Option<String> {
        let publication = self.open.as_ref()?;
        publication
            .categories
            .iter()
            .enumerate()
            .find(|(index, _)| action == action_id(&format!("category-{index}")))
            .map(|(_, category)| {
                category
                    .label
                    .clone()
                    .unwrap_or_else(|| category.term.clone())
            })
    }

    /// Starts a search against every catalog at once: catalogs are queued
    /// and asked one at a time, and each answer is appended to the shelf as
    /// it lands rather than waiting for the rest -- four searches at once
    /// would spend a quarter of a megabyte before the first row appeared.
    fn begin_federated_search(&mut self, context: &mut Context, query: String) {
        self.stop_federating();
        let synthetic = Feed {
            title: Some(format!("\u{201c}{query}\u{201d} \u{00b7} every catalog")),
            ..Feed::default()
        };
        self.stack.push(StackEntry::fresh(
            synthetic,
            self.current_catalog().root.clone(),
        ));
        self.view = View::Shelf;
        self.federated_query = Some(query);
        self.federating = true;
        self.all_queue = (0..self.catalogs.len()).collect();
        self.advance_federated(context);
    }

    fn advance_federated(&mut self, context: &mut Context) {
        if self.task.is_some() {
            return;
        }
        let Some(catalog) = self.all_queue.pop_front() else {
            self.federating = false;
            self.want_covers(context);
            self.hydrate_visible(context);
            self.show(context);
            return;
        };
        let Some(query) = self.federated_query.clone() else {
            self.federating = false;
            return;
        };
        self.begin_search(context, catalog, query, true);
    }

    fn leave_federated_search(&mut self, context: &mut Context) {
        if self.federating {
            self.abandon_feed(context);
        }
    }

    /// Stops asking catalogs that have not been sent yet. A request already
    /// in flight is left to finish and still lands on the shelf; only the
    /// queue behind it is cleared, which is why the queue is held here
    /// rather than handed to the runtime all at once.
    fn stop_federating(&mut self) {
        self.all_queue.clear();
        self.federating = false;
        self.federated_query = None;
    }

    // ---------------------------------------------------------------
    // Shelf drawing
    // ---------------------------------------------------------------

    fn shelf_screen(&self, context: &Context) -> kobo_sdk::Screen {
        let title = self
            .stack
            .last()
            .and_then(|entry| entry.feed.title.clone())
            .unwrap_or_else(|| self.current_catalog().name.clone());
        let mut screen = ScreenBuilder::new("gutenbird-shelf")
            .top_bar(title)
            .top_bar_glyph("search", "Search", Glyph::Search)
            .top_bar_glyph("catalogs", "Catalogs", Glyph::Globe);
        let bare = screen.clone();
        if let Some(problem) = &self.problem {
            screen = screen.banner(BannerLevel::Attention, problem.clone());
        } else if self.stack.last().is_some_and(|entry| entry.saved) {
            // Without a connection the books already downloaded are the only
            // ones that open, and they are one Back away from here.
            screen = screen.banner(
                BannerLevel::Info,
                if self.device_books().is_empty() {
                    "Showing a saved catalog page. Reconnect to refresh."
                } else {
                    "Showing a saved catalog page. Reconnect to refresh, or go back to \
                     the books on this device."
                },
            );
        }
        // A slow catalog must not hide matches already returned by another.
        let partial_results =
            self.federating && self.stack.last().is_some_and(StackEntry::has_results);
        if self.awaiting_feed() && !self.reloading() && !partial_results {
            let metrics = context.metrics();
            for rows in (0..=SKELETON_ROWS).rev() {
                let candidate = screen
                    .clone()
                    .divider()
                    .activity("Fetching the catalog", None)
                    .skeleton(rows)
                    .build();
                if !candidate
                    .diagnostics(&metrics, &Chrome::measuring(true))
                    .has_errors()
                {
                    return candidate;
                }
            }
            return screen.activity("Fetching the catalog", None).build();
        }
        let Some(entry) = self.stack.last() else {
            if let Some(failure) = self.trouble {
                return self.failed_shelf(bare, failure);
            }
            return screen
                .text("Nothing here yet.")
                .primary_button("catalogs", "Choose a catalog")
                .build();
        };
        if !entry.has_results() {
            if let Some(failure) = self.trouble {
                return self.failed_shelf(bare, failure);
            }
            return screen.text("Nothing here.").build();
        }
        // One grid, whatever the catalog sent. A feed of navigation entries
        // is still a shelf of things to open, and drawing it as a list while
        // a second list of books sat underneath gave the page two paginations
        // and left the books past the first screenful unreachable.
        let shown_screen = if let Some(first) = entry.first_book() {
            self.publication_grid(first, entry, screen)
        } else {
            Self::navigation_grid(entry, &self.nav_letters, screen)
        };
        Self::paginated(entry, shown_screen)
    }

    /// A catalog that could not be read, said once, with the way to the books
    /// that need no catalog at all.
    ///
    /// The failure used to be said twice, as a banner and again as the page
    /// under it, and the page ended there: an owner on a train with three
    /// books downloaded was told the catalog was out of reach and nothing
    /// about the books that were not.
    ///
    /// Try again asks for the page that failed. It used to lead to the list
    /// of catalogs, so the button named for retrying went somewhere else and
    /// fetched nothing.
    fn failed_shelf(&self, screen: ScreenBuilder, failure: Failure) -> kobo_sdk::Screen {
        let screen = screen.failure_state(failure, RETRY_FEED);
        if self.device_books().is_empty() {
            screen.build()
        } else {
            screen.button("device", "Books on this device").build()
        }
    }

    /// Draws a catalog's navigation as tiles, so a catalog that serves no
    /// shelf still looks like one.
    ///
    /// Project Gutenberg is the case this exists for: every book in it is a
    /// navigation entry pointing at that book's own document. The tile is
    /// drawn from what the entry already says, and its picture is filled in
    /// afterwards if following it turns up a cover -- so the page is complete
    /// from the first draw and only gets better, rather than rearranging
    /// itself under the reader.
    fn navigation_grid(
        entry: &StackEntry,
        letters: &[(usize, TilePicture)],
        screen: ScreenBuilder,
    ) -> ScreenBuilder {
        let first = entry.page * SHELF_PAGE;
        let tiles = entry
            .feed
            .navigation
            .iter()
            .enumerate()
            .skip(first)
            .take(SHELF_PAGE)
            .map(|(index, navigation)| {
                let subtitle = navigation.summary.clone().unwrap_or_default();
                let picture = entry.nav_covers.get(index).copied().flatten().or_else(|| {
                    letters
                        .iter()
                        .find(|(lettered, _)| *lettered == index)
                        .map(|(_, picture)| *picture)
                });
                (
                    format!("nav-{index}"),
                    navigation.title.clone(),
                    Glyph::Book,
                    move |tile: Tile| {
                        let tile = tile.with_subtitle(subtitle);
                        match picture {
                            Some(picture) => tile.with_picture(picture),
                            None => tile,
                        }
                    },
                )
            });
        screen.tile_grid(TileShape::Portrait, tiles)
    }

    fn publication_grid(
        &self,
        first: usize,
        entry: &StackEntry,
        screen: ScreenBuilder,
    ) -> ScreenBuilder {
        let tiles = entry
            .feed
            .publications
            .iter()
            .zip(entry.covers.iter())
            .enumerate()
            .skip(first)
            .take(SHELF_PAGE)
            .map(|(index, (publication, picture))| {
                let state = if self.is_kept(publication) {
                    TileState::Held
                } else {
                    TileState::Normal
                };
                let subtitle = publication_caption(
                    publication,
                    &entry.feed.publications,
                    entry.sources.get(index).map(String::as_str),
                );
                let picture = *picture;
                (
                    format!("book-{index}"),
                    publication.title.clone(),
                    Glyph::Book,
                    move |tile: Tile| {
                        let tile = tile.with_state(state).with_subtitle(subtitle);
                        match picture {
                            Some(picture) => tile.with_picture(picture),
                            None => tile,
                        }
                    },
                )
            });
        screen.tile_grid(TileShape::Portrait, tiles)
    }

    fn paginated(entry: &StackEntry, screen: ScreenBuilder) -> kobo_sdk::Screen {
        let pages = shelf_pages(entry);
        let more = entry.next.is_some() && entry.feed.publications.len() < MAX_PUBLICATIONS;
        if pages <= 1 && !more {
            return screen.build();
        }
        let page = u16::try_from(entry.page + 1).unwrap_or(u16::MAX);
        let total = u16::try_from(pages).unwrap_or(u16::MAX);
        screen
            .page_turns("shelf-back", "shelf-next")
            .page_position(page, total)
            .build()
    }

    fn is_kept(&self, publication: &Publication) -> bool {
        book_keys(publication).is_some_and(|(blob, _)| self.stored.contains_key(&blob))
    }

    // ---------------------------------------------------------------
    // Search screen
    // ---------------------------------------------------------------

    fn search_screen(&self) -> kobo_sdk::Screen {
        let catalog = self.current_catalog();
        let screen = ScreenBuilder::new("gutenbird-search").top_bar("Search");
        if self.search_entry.is_open() {
            return screen
                .text_entry(&self.search_entry, "An author or a title", "Search")
                .build();
        }
        let mut screen = match &catalog.search {
            SearchState::None => screen.secondary("This catalog has no search."),
            SearchState::Unknown | SearchState::Known(_) => screen
                .field("query", self.query.clone(), "An author or a title")
                .field_clear("query-clear"),
        };
        if let Some(problem) = &self.problem {
            screen = screen.banner(BannerLevel::Attention, problem.clone());
        }
        if self.awaiting_feed() {
            screen = screen.activity("Searching", None);
        }
        if !catalog.recent.is_empty() {
            screen = screen.section("Recent searches").chips(
                catalog
                    .recent
                    .iter()
                    .enumerate()
                    .map(|(index, term)| (format!("recent-{index}"), term.clone(), false)),
            );
        }
        // A setting rather than a filter: it decides where the next search
        // goes and stays as it was left, so it is a switch, not a chip that
        // reads the same ticked or not.
        screen
            .toggle(
                "search-all",
                "Search every catalog",
                if self.search_all {
                    "Every catalog in the list"
                } else {
                    "Only this catalog"
                },
                self.search_all,
            )
            .build()
    }

    // ---------------------------------------------------------------
    // Details
    // ---------------------------------------------------------------

    fn details_screen(&self, context: &Context) -> kobo_sdk::Screen {
        let Some(publication) = &self.open else {
            return self.shelf_screen(context);
        };
        let bare = ScreenBuilder::new("gutenbird-book")
            .top_bar(publication.title.clone())
            .hero(
                self.open_cover,
                DETAILS_COVER_MM,
                publication.title.clone(),
                (!publication.authors.is_empty()).then(|| publication.authors.join(", ")),
                Vec::<(String, String)>::new(),
            );
        let bare = match &self.problem {
            Some(problem) => bare.banner(BannerLevel::Attention, problem.clone()),
            None => bare,
        };
        if let Some(reason) = &self.failed {
            let bare = bare
                .transfer("Download stopped", u64::from(self.fetched), None)
                .transfer_failed(reason.clone(), self.retryable);
            return if self.retryable {
                bare.transfer_retry("read", "Try again").build()
            } else {
                bare.build()
            };
        }
        if self.awaiting_book() || self.loading.is_some() {
            let total = self.download.as_ref().and_then(|download| download.total);
            return bare
                .transfer("Downloading", u64::from(self.fetched), total)
                .build();
        }
        let blocks = Self::detail_blocks(publication);
        let pages = self.detail_pagination(context, publication, &blocks);
        let page = self.detail_page.min(pages.len().saturating_sub(1));
        let showing = pages.get(page).map_or(&[][..], Vec::as_slice);
        let mut screen = self.detail_head(publication, page == 0);
        for block in showing {
            screen = block.add(screen);
        }
        if pages.len() <= 1 {
            return screen.build();
        }
        screen
            .page_turns("about-back", "about-next")
            .page_position(
                u16::try_from(page + 1).unwrap_or(u16::MAX),
                u16::try_from(pages.len()).unwrap_or(u16::MAX),
            )
            .build()
    }

    fn detail_blocks(publication: &Publication) -> Vec<DetailBlock> {
        let mut blocks = Vec::new();
        if let Some(summary) = &publication.summary {
            let description = description_parts(summary).0;
            if let Some(edition) = edition_notice(publication) {
                blocks.push(DetailBlock::Section("Edition"));
                blocks.push(DetailBlock::Text(edition.to_owned()));
            }
            blocks.push(DetailBlock::Section("About"));
            blocks.push(DetailBlock::Text(description.to_owned()));
        }
        if !publication.categories.is_empty() {
            blocks.push(DetailBlock::Section("Categories"));
            blocks.push(DetailBlock::Categories(publication.categories.clone()));
        }
        if let Some(rights) = &publication.rights {
            blocks.push(DetailBlock::Section("Rights"));
            blocks.push(DetailBlock::Text(rights.clone()));
        }
        let facts = detail_facts(publication);
        if !facts.is_empty() {
            blocks.push(DetailBlock::Section("Details"));
            blocks.push(DetailBlock::Facts(facts));
        }
        blocks
    }

    fn detail_pagination(
        &self,
        context: &Context,
        publication: &Publication,
        blocks: &[DetailBlock],
    ) -> Vec<Vec<DetailBlock>> {
        let mut pages: Vec<Vec<DetailBlock>> = Vec::new();
        let mut current: Vec<DetailBlock> = Vec::new();
        let mut queue: VecDeque<DetailBlock> = blocks.iter().cloned().collect();
        while let Some(block) = queue.pop_front() {
            let mut candidate = current.clone();
            candidate.push(block.clone());
            if self.detail_fits(context, publication, pages.is_empty(), &candidate) {
                current = candidate;
                continue;
            }
            if let DetailBlock::Text(text) = &block {
                if let Some((head, tail)) =
                    self.split_summary(context, publication, pages.is_empty(), &current, text)
                {
                    current.push(DetailBlock::Text(head));
                    pages.push(std::mem::take(&mut current));
                    queue.push_front(DetailBlock::Text(tail));
                    continue;
                }
            }
            // A list of categories is cut between two of them, on the same
            // reasoning as a summary. Pride and Prejudice carries eleven, and
            // as one block they were placed whole whatever the room: on the
            // panel the last of them was drawn through the "3 of 4" beneath it.
            if let DetailBlock::Categories(categories) = &block {
                if let Some((head, tail)) = self.split_categories(
                    context,
                    publication,
                    pages.is_empty(),
                    &current,
                    categories,
                ) {
                    current.push(DetailBlock::Categories(head));
                    pages.push(std::mem::take(&mut current));
                    queue.push_front(DetailBlock::Categories(tail));
                    continue;
                }
            }
            if current.is_empty() {
                // Under the cover, a block with no room at all starts the next
                // page instead, where there is no cover and a summary can be
                // divided. Held in place, it was drawn off the bottom of the
                // panel: in landscape on a Clara HD the cover leaves no room
                // even for the "About" heading.
                if pages.is_empty() {
                    pages.push(Vec::new());
                    queue.push_front(block);
                    continue;
                }
                current = candidate;
                continue;
            }
            pages.push(std::mem::take(&mut current));
            queue.push_front(block);
        }
        pages.push(current);
        for index in 0..pages.len().saturating_sub(1) {
            if pages[index].len() > 1
                && matches!(pages[index].last(), Some(DetailBlock::Section(_)))
            {
                let orphan = pages[index].pop().expect("just matched");
                pages[index + 1].insert(0, orphan);
            }
        }
        // The first page keeps its place even when the cover is all it holds.
        // Dropping it would hand the cover to the page behind it, which was
        // measured without one.
        let mut index = 0;
        pages.retain(|page| {
            index += 1;
            index == 1 || !page.is_empty()
        });
        if pages.is_empty() {
            pages.push(Vec::new());
        }
        pages
    }

    fn split_summary(
        &self,
        context: &Context,
        publication: &Publication,
        first_page: bool,
        current: &[DetailBlock],
        text: &str,
    ) -> Option<(String, String)> {
        let words: Vec<&str> = text.split_whitespace().collect();
        if words.len() < 2 {
            return None;
        }
        let fits = |count: usize| {
            let mut blocks = current.to_vec();
            blocks.push(DetailBlock::Text(words[..count].join(" ")));
            self.detail_fits(context, publication, first_page, &blocks)
        };
        if !fits(1) {
            return None;
        }
        let (mut low, mut high) = (1usize, words.len() - 1);
        while low < high {
            let middle = low + (high - low).div_ceil(2);
            if fits(middle) {
                low = middle;
            } else {
                high = middle - 1;
            }
        }
        Some((words[..low].join(" "), words[low..].join(" ")))
    }

    /// How many categories fit here, and the ones that do not.
    ///
    /// The same binary search [`Self::split_summary`] runs over words, run
    /// over rows instead. `None` when there is nothing to cut -- one category,
    /// or a page with no room for even one -- and the caller then does what it
    /// does for any block that will not fit: starts a page with it.
    fn split_categories(
        &self,
        context: &Context,
        publication: &Publication,
        first_page: bool,
        current: &[DetailBlock],
        categories: &[Category],
    ) -> Option<(Vec<Category>, Vec<Category>)> {
        if categories.len() < 2 {
            return None;
        }
        let fits = |count: usize| {
            let mut blocks = current.to_vec();
            blocks.push(DetailBlock::Categories(categories[..count].to_vec()));
            self.detail_fits(context, publication, first_page, &blocks)
        };
        if !fits(1) {
            return None;
        }
        let (mut low, mut high) = (1usize, categories.len() - 1);
        while low < high {
            let middle = low + (high - low).div_ceil(2);
            if fits(middle) {
                low = middle;
            } else {
                high = middle - 1;
            }
        }
        Some((categories[..low].to_vec(), categories[low..].to_vec()))
    }

    fn detail_fits(
        &self,
        context: &Context,
        publication: &Publication,
        first_page: bool,
        blocks: &[DetailBlock],
    ) -> bool {
        let mut screen = self.detail_head(publication, first_page);
        for block in blocks {
            screen = block.add(screen);
        }
        screen
            .page_turns("about-back", "about-next")
            .page_position(1, 2)
            .build()
            .diagnostics(&context.metrics(), &Chrome::measuring(true))
            .issues
            .iter()
            .all(|issue| issue.severity != DiagnosticSeverity::Error)
    }

    /// The downloads a book is offered in, one answer from a list the
    /// runtime pages, with the one that would be read marked.
    ///
    /// It used to be rows with " · Selected" written into a label and four
    /// to a page whatever the panel held, so the mark read as part of the
    /// file's name and a large panel showed half a screen of paper.
    fn formats_screen(&self) -> kobo_sdk::Screen {
        let chosen = self
            .open
            .as_ref()
            .and_then(Publication::best_acquisition)
            .and_then(|selected| {
                self.formats
                    .iter()
                    .position(|acquisition| acquisition.href == selected.href)
            });
        let options = self
            .formats
            .iter()
            .enumerate()
            .map(|(index, acquisition)| {
                (
                    format!("format-{index}"),
                    format_label(acquisition),
                    acquisition.title.clone().unwrap_or_default(),
                )
            })
            .collect::<Vec<_>>();
        let screen = ScreenBuilder::new("gutenbird-formats")
            .top_bar("Choose download")
            .option_list(
                "Each keeps its own reading position",
                u16::try_from(self.format_page).unwrap_or(u16::MAX),
                "formats-back",
                "formats-next",
                options,
            );
        match chosen {
            Some(index) => screen.chosen(index).build(),
            None => screen.build(),
        }
    }

    /// Whether any download in the list has a title of its own to show under
    /// its kind, which is what decides how many fit on a page.
    fn formats_have_summaries(&self) -> bool {
        self.formats
            .iter()
            .any(|acquisition| acquisition.title.as_deref().is_some_and(|t| !t.is_empty()))
    }

    fn format_action(&mut self, context: &mut Context, action: ActionId) -> bool {
        if self.view == View::Details
            && action == action_id("formats")
            && self.formats.len() > 1
            && self.task.is_none()
            && self.loading.is_none()
        {
            // The list opens on the page holding the download that would be
            // read, which the runtime's paging decides from the panel and
            // text size alone.
            let per_page =
                kobo_sdk::options_per_page(&context.metrics(), self.formats_have_summaries())
                    .max(1);
            let chosen = self
                .open
                .as_ref()
                .and_then(Publication::best_acquisition)
                .and_then(|selected| {
                    self.formats
                        .iter()
                        .position(|acquisition| acquisition.href == selected.href)
                })
                .unwrap_or(0);
            self.format_page = chosen / per_page;
            self.go(View::Formats);
        } else if self.view == View::Formats {
            if action == action_id("formats-next") {
                let pages = kobo_sdk::options_pages(
                    self.formats.len(),
                    &context.metrics(),
                    self.formats_have_summaries(),
                );
                self.format_page = (self.format_page + 1).min(pages.saturating_sub(1));
            } else if action == action_id("formats-back") {
                self.format_page = self.format_page.saturating_sub(1);
            } else if let Some(acquisition) = self
                .formats
                .iter()
                .enumerate()
                .find(|(index, _)| action == action_id(&format!("format-{index}")))
                .map(|(_, acquisition)| acquisition.clone())
            {
                let Some(mut publication) = self.open.clone() else {
                    return false;
                };
                let formats = self.formats.clone();
                publication.acquisition = vec![acquisition];
                self.back_to(View::Details);
                if let Some((task, _)) = self.open_cover_task.take() {
                    context.cancel(task);
                }
                self.open_publication(context, publication);
                self.formats = formats;
            } else {
                return false;
            }
        } else {
            return false;
        }
        self.show(context);
        true
    }

    fn detail_head(&self, publication: &Publication, first_page: bool) -> ScreenBuilder {
        let screen = ScreenBuilder::new("gutenbird-book").top_bar(publication.title.clone());
        if !first_page {
            return screen;
        }
        let subtitle = (!publication.authors.is_empty()).then(|| publication.authors.join(", "));
        let screen = screen.hero(
            self.open_cover,
            DETAILS_COVER_MM,
            publication.title.clone(),
            subtitle,
            Vec::<(String, String)>::new(),
        );
        let screen = match selected_edition(publication) {
            Some(edition) => screen.secondary(edition),
            None => screen,
        };
        let screen = match &self.problem {
            Some(problem) => screen.banner(BannerLevel::Attention, problem.clone()),
            None => screen,
        };
        let screen = if self.is_kept(publication) {
            screen.secondary("Already on this device.")
        } else {
            screen
        };
        let screen = if self.formats.len() > 1 {
            screen.button("formats", "Choose download")
        } else {
            screen
        };
        // A book already here with a place in it is one the owner is partway
        // through, and the button says what it will do for them.
        let partway =
            self.is_kept(publication) && self.place.as_ref().is_some_and(|place| place.at > 0);
        match read_offer(publication) {
            ReadOffer::Read if partway => screen.primary_button("read", "Continue reading"),
            ReadOffer::Read => screen.primary_button("read", "Read"),
            ReadOffer::Sample => screen.primary_button("read", "Read sample"),
            ReadOffer::Unavailable(price) => {
                let label = match price {
                    Some(price) => format!(
                        "Not available here \u{2014} {}{}",
                        price.value,
                        price.currency.map(|c| format!(" {c}")).unwrap_or_default()
                    ),
                    None => "Not available here.".to_owned(),
                };
                screen.secondary(label)
            }
            ReadOffer::Nothing => screen.secondary("Nothing here can be read on this device."),
        }
    }

    // ---------------------------------------------------------------
    // Reading
    // ---------------------------------------------------------------

    fn reading_screen(&self, context: &Context) -> kobo_sdk::Screen {
        // A book kept before titles were recorded, which names itself nowhere
        // inside, is called what the list of books on the device calls it.
        let title = self
            .open
            .as_ref()
            .map(|publication| publication.title.clone())
            .filter(|title| !title.is_empty())
            .unwrap_or_else(|| {
                if self.open_blob.is_some() {
                    "Book downloaded earlier".to_owned()
                } else {
                    "Reading".to_owned()
                }
            });
        let Some(screen) = self.book.screen(&title) else {
            return self.details_screen(context);
        };
        screen
    }

    // ---------------------------------------------------------------
    // Covers -- the shelf's publications
    // ---------------------------------------------------------------

    /// Follows the navigation entries on this page to find the books among
    /// them.
    ///
    /// One at a time, because the cover lanes are for covers and a page of
    /// six books would otherwise take every task the runtime allows. Only the
    /// page being looked at: a reader who turns pages quickly must not leave
    /// a trail of requests behind them.
    fn hydrate_visible(&mut self, context: &mut Context) {
        // Never on a screen that is not the shelf: a book downloading wants
        // every lane there is, and a picture for a tile nobody is looking at
        // is not worth taking one.
        if !matches!(self.view, View::Shelf) {
            return;
        }
        while self.filling.len() < FILL_LANES {
            let Some(entry) = self.stack.last() else {
                return;
            };
            let first = entry.page * SHELF_PAGE;
            let Some(href) = entry
                .feed
                .navigation
                .iter()
                .skip(first)
                .take(SHELF_PAGE)
                .map(|navigation| navigation.href.clone())
                .find(|href| !entry.examined.contains(href))
            else {
                return;
            };
            // Marked before the answer arrives, so a row that fails to load
            // is not asked for again on every redraw, and so that the lane
            // beside this one picks a different row.
            if let Some(entry) = self.stack.last_mut() {
                entry.examined.insert(href.clone());
            }
            let headers = vec![Header::new("Accept", kobo_opds::ACCEPT)];
            let Some(task) = context.spawn_retrying(Task::Fetch {
                url: href.clone(),
                offset: 0,
                max_bytes: FEED_BYTES,
                credential: None,
                headers,
            }) else {
                return;
            };
            context.log(LogLevel::Debug, format!("fill {task:?} <- {href}"));
            self.filling.push((task, FillStage::Entry { href }));
        }
    }

    /// Takes one of the shelf's own answers, if this task was one.
    fn finish_filling(&mut self, task: TaskId) -> Option<FillStage> {
        let at = self.filling.iter().position(|(id, _)| *id == task)?;
        Some(self.filling.remove(at).1)
    }

    /// A shared cover identifies the navigation tile without choosing one of
    /// its editions. Lists and entries with conflicting artwork keep a glyph.
    fn entry_cover(feed: &Feed) -> Option<ImageSource> {
        if !feed.navigation.is_empty() {
            return None;
        }
        let first = feed.publications.first()?;
        let cover = first.cover()?;
        feed.publications
            .iter()
            .all(|book| {
                book.title == first.title
                    && book.cover().is_some_and(|image| image.href == cover.href)
            })
            .then(|| cover.href.clone())
    }

    fn took_hydration(&mut self, context: &mut Context, bytes: &[u8], href: &str) {
        let cover = kobo_opds::parse(bytes, href)
            .ok()
            .as_ref()
            .and_then(Self::entry_cover);
        if let Some(kobo_opds::ImageSource::Url(url)) = cover {
            self.ask_nav_cover(context, href.to_owned(), url);
        } else {
            self.hydrate_visible(context);
        }
    }

    /// Asks for the picture a followed navigation entry named.
    /// Drops whatever the shelf was fetching for itself.
    ///
    /// Called before anything the reader asked for. A tile without its
    /// picture is a tile; a tap that does nothing is a broken application.
    fn abandon_hydration(&mut self, context: &mut Context) {
        for (task, _) in std::mem::take(&mut self.filling) {
            context.cancel(task);
        }
    }

    fn ask_nav_cover(&mut self, context: &mut Context, href: String, url: String) {
        let Some(task) = context.spawn_retrying(Task::Fetch {
            url,
            offset: 0,
            max_bytes: COVER_BYTES,
            credential: None,
            headers: Vec::new(),
        }) else {
            self.hydrate_visible(context);
            return;
        };
        context.log(LogLevel::Debug, format!("cover {task:?} <- {href}"));
        self.filling.push((task, FillStage::Picture { href }));
    }

    /// Puts a picture into the tile that asked for it.
    ///
    /// Found by address rather than by position, because the page may have
    /// turned while the picture was in the air and the tile at that index is
    /// then a different book.
    fn took_nav_cover(&mut self, context: &mut Context, bytes: &[u8], href: &str) {
        let (cell_width, cell_height) = context.metrics().tile_body(TileShape::Portrait);
        if let (Ok(width), Ok(height)) = (u32::try_from(cell_width), u32::try_from(cell_height)) {
            if let Ok(picture) = kobo_image::decode_for_panel(bytes, context.panel_shows_colour()) {
                if let Ok(mut picture) = picture.fit_enlarging(width, height) {
                    picture.dither(kobo_image::PANEL_GREYS);
                    let handle = PictureHandle(NAV_COVER_HANDLE_BASE + self.nav_cover_handle);
                    self.nav_cover_handle =
                        self.nav_cover_handle.wrapping_add(1) % NAV_COVER_HANDLES;
                    let (drawn_width, drawn_height) = (picture.width(), picture.height());
                    let (grey, colour) = picture.into_planes();
                    if let Some(reference) =
                        context.put_picture_shown(handle, drawn_width, drawn_height, grey, colour)
                    {
                        if let Some(entry) = self.stack.last_mut() {
                            if let Some(at) = entry
                                .feed
                                .navigation
                                .iter()
                                .position(|navigation| navigation.href == href)
                            {
                                if let Some(slot) = entry.nav_covers.get_mut(at) {
                                    *slot = Some(reference);
                                }
                            }
                        }
                    }
                }
            }
        }
        self.show(context);
        self.hydrate_visible(context);
    }

    /// Sets the navigation tiles on the page showing in type, each from its
    /// own title and summary, until a followed entry turns up a picture.
    ///
    /// A catalog like Project Gutenberg's is all navigation entries, and
    /// every tile on its pages was the same open-book mark until its picture
    /// had been followed two requests deep, which on a slow connection was
    /// most of the time anyone looked at it.
    fn letter_navigation(&mut self, context: &mut Context, first: usize, width: u32, height: u32) {
        let Some(entry) = self.stack.last() else {
            return;
        };
        let mut letters = Vec::new();
        let last = (first + SHELF_PAGE).min(entry.feed.navigation.len());
        for (place, index) in (first..last).enumerate() {
            if entry.nav_covers.get(index).copied().flatten().is_some() {
                continue;
            }
            let navigation = &entry.feed.navigation[index];
            let grey = kobo_sdk::typographic_cover(
                &navigation.title,
                navigation.summary.as_deref(),
                width,
                height,
            );
            if grey.is_empty() {
                continue;
            }
            let handle = PictureHandle(NAV_LETTER_HANDLE_BASE + u32::try_from(place).unwrap_or(0));
            if let Some(reference) = context.put_picture(handle, width, height, grey) {
                letters.push((index, reference));
            }
        }
        self.nav_letters = letters;
    }

    fn want_covers(&mut self, context: &mut Context) {
        self.wanted.clear();
        let (tile_width, tile_height) = context.metrics().tile_body(TileShape::Portrait);
        if let (Some(first), Ok(width), Ok(height)) = (
            self.stack.last().map(|entry| entry.page * SHELF_PAGE),
            u32::try_from(tile_width),
            u32::try_from(tile_height),
        ) {
            self.letter_navigation(context, first, width, height);
        }
        let Some(entry) = self.stack.last() else {
            return;
        };
        let Some(first) = entry.first_book() else {
            return;
        };
        let (cell_width, cell_height) = context.metrics().tile_body(TileShape::Portrait);
        let Ok(cell_width) = u32::try_from(cell_width) else {
            return;
        };
        let Ok(cell_height) = u32::try_from(cell_height) else {
            return;
        };
        let shown: Vec<usize> =
            (first..(first + SHELF_PAGE).min(entry.feed.publications.len())).collect();

        // A publication with no image at all is set from its title now,
        // rather than left as a hole nothing will ever fill.
        let coverless: Vec<usize> = shown
            .iter()
            .copied()
            .filter(|&index| {
                entry.covers[index].is_none() && entry.feed.publications[index].cover().is_none()
            })
            .collect();
        for index in coverless {
            self.set_a_cover(context, index, cell_width, cell_height);
        }

        self.looking.clear();
        let mut inline_queue: Vec<(usize, String, Vec<u8>)> = Vec::new();
        for index in shown {
            if self
                .stack
                .last()
                .is_none_or(|entry| entry.covers[index].is_some())
            {
                continue;
            }
            let Some(image) = self.stack.last().unwrap().feed.publications[index]
                .cover()
                .cloned()
            else {
                continue;
            };
            match image.href {
                ImageSource::Inline { bytes, .. } => {
                    inline_queue.push((index, String::new(), bytes));
                }
                ImageSource::Url(url) => self.looking.push((cover_key(&url), index)),
            }
        }
        for (index, _, bytes) in inline_queue {
            self.took_cover(context, index, &bytes);
        }
        let keys: Vec<String> = self.looking.iter().map(|(key, _)| key.clone()).collect();
        for key in keys {
            context.store().load(key);
        }
        if self.looking.is_empty() {
            self.ask_cover(context);
        }
    }

    fn looked_for_cover(&mut self, context: &mut Context, key: &str, found: Option<Vec<u8>>) {
        let Some(at) = self.looking.iter().position(|(held, _)| held == key) else {
            return;
        };
        let (_, index) = self.looking.remove(at);
        let took = found.is_some_and(|bytes| self.took_cover(context, index, &bytes));
        if !took {
            context.store().forget(key.to_owned());
            self.wanted.push((index, 0));
        }
        if !self.looking.is_empty() {
            return;
        }
        self.ask_cover(context);
        if self.covers.is_empty() {
            self.show(context);
        }
    }

    fn ask_cover(&mut self, context: &mut Context) {
        while self.covers.len() < COVER_LANES {
            let Some((index, tries)) = self.wanted.pop() else {
                return;
            };
            let Some(image) = self
                .stack
                .last()
                .and_then(|entry| entry.feed.publications.get(index))
                .and_then(Publication::cover)
            else {
                continue;
            };
            let ImageSource::Url(url) = image.href.clone() else {
                continue;
            };
            if let Some(task) = context.spawn_retrying(Task::Fetch {
                url,
                offset: 0,
                max_bytes: COVER_BYTES,
                credential: None,
                headers: Vec::new(),
            }) {
                self.covers.push((task, index, tries));
                continue;
            }
            self.wanted.push((index, tries));
            return;
        }
    }

    fn finish_cover(&mut self, task: TaskId) -> Option<(usize, u8)> {
        let at = self.covers.iter().position(|(id, _, _)| *id == task)?;
        let (_, index, tries) = self.covers.remove(at);
        Some((index, tries))
    }

    fn retry_cover(&mut self, index: usize, tries: u8) {
        if tries + 1 < COVER_TRIES {
            self.wanted.insert(0, (index, tries + 1));
        }
    }

    /// Decodes cover bytes and hands them to the runtime, refusing anything
    /// too small to be real art -- Gutenberg's own 22x22 category icons,
    /// specifically, which travel as `data:` thumbnails on navigation
    /// entries and must never reach a publication's own cover slot enlarged
    /// into a blur.
    fn took_cover(&mut self, context: &mut Context, index: usize, bytes: &[u8]) -> bool {
        let (cell_width, cell_height) = context.metrics().tile_body(TileShape::Portrait);
        let Ok(cell_width) = u32::try_from(cell_width) else {
            return false;
        };
        let Ok(cell_height) = u32::try_from(cell_height) else {
            return false;
        };
        let Ok(picture) = kobo_image::decode_for_panel(bytes, context.panel_shows_colour()) else {
            self.set_a_cover(context, index, cell_width, cell_height);
            return false;
        };
        if picture.width() < MIN_COVER_PX || picture.height() < MIN_COVER_PX {
            self.set_a_cover(context, index, cell_width, cell_height);
            return false;
        }
        let Ok(mut picture) = picture.fit_enlarging(cell_width, cell_height) else {
            return false;
        };
        picture.dither(kobo_image::PANEL_GREYS);
        let handle = PictureHandle(u32::try_from(index).unwrap_or(0));
        let (width, height) = (picture.width(), picture.height());
        let (grey, colour) = picture.into_planes();
        let Some(reference) = context.put_picture_shown(handle, width, height, grey, colour) else {
            return false;
        };
        if let Some(entry) = self.stack.last_mut() {
            if let Some(slot) = entry.covers.get_mut(index) {
                *slot = Some(reference);
            }
        }
        true
    }

    fn set_a_cover(
        &mut self,
        context: &mut Context,
        index: usize,
        width: u32,
        height: u32,
    ) -> bool {
        let Some(publication) = self
            .stack
            .last()
            .and_then(|entry| entry.feed.publications.get(index))
        else {
            return false;
        };
        let author = publication.authors.first().map(String::as_str);
        let grey = kobo_sdk::typographic_cover(&publication.title, author, width, height);
        if grey.is_empty() {
            return false;
        }
        let handle = PictureHandle(u32::try_from(index).unwrap_or(0));
        let Some(reference) = context.put_picture(handle, width, height, grey) else {
            return false;
        };
        if let Some(entry) = self.stack.last_mut() {
            if let Some(slot) = entry.covers.get_mut(index) {
                *slot = Some(reference);
            }
        }
        true
    }

    fn keep_cover(&mut self, context: &mut Context, index: usize, bytes: &[u8]) {
        if !self.took_cover(context, index, bytes) {
            return;
        }
        if bytes.len() > MAX_STORE_VALUE {
            return;
        }
        let Some(url) = self
            .stack
            .last()
            .and_then(|entry| entry.feed.publications.get(index))
            .and_then(Publication::cover)
            .and_then(|image| match &image.href {
                ImageSource::Url(url) => Some(url.clone()),
                ImageSource::Inline { .. } => None,
            })
        else {
            return;
        };
        context.store().save(cover_key(&url), bytes.to_vec());
    }

    fn next_cover(&mut self, context: &mut Context) {
        self.ask_cover(context);
        if self.covers.is_empty() {
            self.show(context);
        }
    }

    // ---------------------------------------------------------------
    // The open book's own cover
    // ---------------------------------------------------------------

    fn ask_open_cover(&mut self, context: &mut Context) {
        if self.open.is_none() {
            return;
        }
        // Every book's page has a cover, and it is set in type from the
        // book's own title and author until a picture replaces it. The room
        // was claimed as an outlined box before, which is what a reader saw
        // for as long as a slow catalog took to answer, and for good when a
        // book had no picture at all.
        self.open_cover = Some(TilePicture::new(
            OPEN_COVER_HANDLE,
            OPEN_COVER_PX.0,
            OPEN_COVER_PX.1,
        ));
        self.letter_open_cover(context);
        let Some(image) = self.open.as_ref().and_then(Publication::cover).cloned() else {
            return;
        };
        match image.href {
            ImageSource::Inline { bytes, .. } => {
                if !self.took_open_cover(context, &bytes) {
                    self.letter_open_cover(context);
                }
            }
            ImageSource::Url(url) => {
                if let Some(task) = context.spawn_retrying(Task::Fetch {
                    url,
                    offset: 0,
                    max_bytes: COVER_BYTES,
                    credential: None,
                    headers: Vec::new(),
                }) {
                    self.open_cover_task = Some((task, 0));
                }
            }
        }
    }

    fn took_open_cover(&mut self, context: &mut Context, bytes: &[u8]) -> bool {
        let (width, height) = OPEN_COVER_PX;
        let Ok(picture) = kobo_image::decode_for_panel(bytes, context.panel_shows_colour()) else {
            return false;
        };
        if picture.width() < MIN_COVER_PX || picture.height() < MIN_COVER_PX {
            return false;
        }
        // Centre both planes in the reserved box so the text below stays put.
        let Ok(mut picture) = kobo_image::sleep::placed(
            &picture,
            (width, height),
            kobo_image::sleep::Border::White(0),
        ) else {
            return false;
        };
        picture.dither(kobo_image::PANEL_GREYS);
        let (grey, colour) = picture.into_planes();
        let Some(reference) =
            context.put_picture_shown(OPEN_COVER_HANDLE, width, height, grey, colour)
        else {
            return false;
        };
        self.open_cover = Some(reference);
        true
    }

    /// Sets the book's own title in the room its cover takes.
    ///
    /// For a book with no picture, for one whose picture is on its way, and
    /// for one whose picture did not arrive or would not decode. The shelf
    /// already letters a tile whose cover will not decode; this is the same
    /// answer one page in.
    fn letter_open_cover(&mut self, context: &mut Context) {
        if self.open_cover.is_none() {
            return;
        }
        let Some(publication) = self.open.as_ref() else {
            return;
        };
        let (width, height) = OPEN_COVER_PX;
        let grey = kobo_sdk::typographic_cover(
            &publication.title,
            publication.authors.first().map(String::as_str),
            width,
            height,
        );
        if grey.is_empty() {
            return;
        }
        if let Some(reference) = context.put_picture(OPEN_COVER_HANDLE, width, height, grey) {
            self.open_cover = Some(reference);
        }
    }

    // ---------------------------------------------------------------
    // Getting the book
    // ---------------------------------------------------------------

    fn get_book(&mut self, context: &mut Context) {
        let kept = self
            .open
            .as_ref()
            .is_some_and(|publication| self.is_kept(publication));
        if kept {
            if let Some((blob, _)) = self.open_keys() {
                let mut download = ShelfDownload::new(blob);
                download.start(context);
                self.loading = Some(download);
                self.problem = None;
                self.trouble = None;
                self.failed = None;
                return;
            }
        }
        self.ask_book(context);
    }

    fn ask_book(&mut self, context: &mut Context) {
        let Some(acquisition) = self
            .open
            .as_ref()
            .and_then(Publication::best_acquisition)
            .cloned()
        else {
            self.problem = Some("Nothing here can be read on this device.".to_owned());
            return;
        };
        if !affordable(&acquisition) {
            self.failed = Some(
                "This download is too large for this device. Choose another download or edition."
                    .to_owned(),
            );
            self.retryable = false;
            return;
        }
        let kind = download_kind(acquisition.media_type.as_deref());
        if self
            .download
            .as_ref()
            .is_none_or(|download| download.url != acquisition.href)
        {
            self.download = Some(Download {
                url: acquisition.href.clone(),
                kind,
                bytes: Vec::new(),
                total: acquisition.length,
            });
            self.fetched = 0;
            self.complete = false;
        }
        self.problem = None;
        self.trouble = None;
        self.failed = None;
        let headers = vec![Header::new("Accept", kobo_opds::ACCEPT)];
        match context.spawn_retrying(Task::Fetch {
            url: acquisition.href,
            offset: self.fetched,
            max_bytes: CHUNK_BYTES,
            credential: None,
            headers,
        }) {
            Some(task) => {
                context.log(LogLevel::Info, format!("book {task:?} at {}", self.fetched));
                self.task = Some((task, Awaiting::Book));
            }
            None => self.problem = Some("Too much is already in flight.".to_owned()),
        }
    }

    fn top_up(&mut self, context: &mut Context) {
        if self.complete || self.task.is_some() {
            return;
        }
        // An EPUB is fetched straight through rather than a few pages ahead
        // of the reader, because there is no reader yet: a zip cannot be
        // opened until its last byte lands, so there is no reading position
        // to stay ahead of. Waiting for one meant the first chunk arrived,
        // nothing asked for the second, and a five-hundred-kilobyte book sat
        // at forty-five per cent forever.
        if self.download.as_ref().map(|download| download.kind) == Some(DownloadKind::Epub) {
            self.ask_book(context);
            return;
        }
        if self.download.as_ref().map(|download| download.kind) != Some(DownloadKind::Text) {
            return;
        }
        let left = self.book.reader().map_or(0, |reader| {
            reader.page_count().saturating_sub(reader.page_number())
        });
        if left <= TOP_UP_PAGES {
            self.ask_book(context);
            if self.awaiting_book() {
                if let Some(reader) = self.book.reader_mut() {
                    reader.expect_more(true);
                }
            }
        }
    }

    fn open_keys(&self) -> Option<(String, String)> {
        if let Some(blob) = &self.open_blob {
            return place_for(blob).map(|place| (blob.clone(), place));
        }
        self.open.as_ref().and_then(book_keys)
    }

    fn read_action(&mut self, context: &mut Context, action: ActionId) -> bool {
        // Offering the action to the shared view rather than to a reader held
        // here is also what keeps the plates arriving: a page turn is the
        // moment a plate on the page turned to is wanted, and the view takes
        // that as its cue to carry the queue forward.
        let Some(outcome) = self.book.act(context, action) else {
            return false;
        };
        self.after_reader(context, outcome);
        true
    }

    /// Does what the reader left for the application to do about something
    /// it handled, whether that was a tap or a hold.
    fn after_reader(&mut self, context: &mut Context, outcome: Outcome) {
        match outcome {
            Outcome::Elsewhere | Outcome::Repaint => {}
            // The reader's own way out goes where Back goes: to the page the
            // book was opened from, which is the device list for a book that
            // came from there rather than a catalog page it never had.
            Outcome::Close => self.leave_book(context),
            Outcome::Light(level) => {
                context.device().set_frontlight(level);
                self.save_place(context);
            }
            Outcome::Save => {
                self.save_place(context);
                self.top_up(context);
            }
        }
        self.show(context);
    }

    fn save_place(&mut self, context: &mut Context) {
        let Some((_, place)) = self.open_keys() else {
            return;
        };
        let Some(memory) = self.book.memory() else {
            return;
        };
        self.place = Some(memory.clone());
        context.store().save(place, memory.encode());
    }

    fn keep_book(&mut self, context: &mut Context) {
        let Some((blob, _)) = self.open_keys() else {
            return;
        };
        let Some(download) = &self.download else {
            return;
        };
        if self.stored.contains_key(&blob) || download.bytes.is_empty() {
            return;
        }
        // Moved rather than copied. Cloning meant a twenty-four megabyte
        // book was two of them at once, at the exact moment the parse was
        // about to want a third, which is how this took the device down. The
        // reader is opened from the shelf copy afterwards, so nothing here
        // needs the bytes again.
        let Some(download) = self.download.take() else {
            return;
        };
        let size = u32::try_from(download.bytes.len()).unwrap_or(u32::MAX);
        if let Some(publication) = &self.open {
            let record = OnDevice {
                blob: blob.clone(),
                title: publication.title.clone(),
                authors: publication.authors.join(", "),
                href: download.url.clone(),
                media_type: publication
                    .best_acquisition()
                    .and_then(|acquisition| acquisition.media_type.clone())
                    .unwrap_or_default(),
            };
            self.keeping_book = Some((record, size));
        }
        let mut upload = ShelfUpload::new(blob, download.bytes);
        upload.start(context);
        self.keeping = Some(upload);
    }

    /// Rebuilds the open book from everything downloaded so far, throwing a
    /// download away rather than keeping it forever if it will not parse --
    /// the one way an EPUB fetch can fail after every byte checked out as
    /// real.
    fn reopen(&mut self, context: &mut Context) {
        let Some(download) = &self.download else {
            return;
        };
        // A zip keeps its central directory at the end, so an EPUB is not a
        // book until its last byte has arrived: asking `kobo-doc` to read a
        // partial one does not return a partial book, it returns an error.
        // Text is the opposite and is rebuilt on every chunk, which is what
        // lets a reader start on page one while the rest is still coming.
        // Reading an EPUB early was worse than useless -- Gutenberg's
        // illustrated Pride and Prejudice is twenty-five megabytes, so the
        // first of a hundred chunks failed to parse and the screen said the
        // book could not be read while it was still arriving perfectly.
        if download.kind == DownloadKind::Epub && !self.complete {
            return;
        }
        let memory = self
            .book
            .memory()
            .map_or_else(|| self.place.clone().unwrap_or_default(), Clone::clone);
        // Opening a book is the one thing this application does that has ever
        // blocked the panel for seconds at a time, and which of the three
        // stages costs that is not guessable from a screenshot: on a
        // development machine all three together are under thirty
        // milliseconds. So each is timed and the timings go to the log, which
        // means the black box, which means they survive the hang.
        let started = std::time::Instant::now();
        let (name, result) = match download.kind {
            DownloadKind::Text => {
                let cleaned = readable(&String::from_utf8_lossy(&download.bytes));
                ("book.txt", kobo_doc::read("book.txt", cleaned.as_bytes()))
            }
            DownloadKind::Epub => ("book.epub", kobo_doc::read("book.epub", &download.bytes)),
        };
        let read_ms = started.elapsed().as_millis();
        let downloaded = download.bytes.len();
        let _ = name;
        if let Ok(mut document) = result {
            // A catalogue can identify a plain-text title without guessing
            // from capitalisation or promoting the first sentence of a book.
            if download.kind == DownloadKind::Text {
                if let (Some(book), Some(first)) = (&self.open, document.blocks.first_mut()) {
                    if let kobo_doc::Block::Paragraph(text) = first {
                        if text.trim() == book.title.trim() && text.chars().count() <= 160 {
                            *first = kobo_doc::Block::Heading {
                                level: 1,
                                text: std::mem::take(text),
                            };
                        }
                    }
                }
            }
            let blocks = document.blocks.len();
            let named = (document.title.clone(), document.author.clone());
            let started = std::time::Instant::now();
            // Whatever the last reopen handed over is about to be replaced, so
            // it goes back first. A book read from the shelf reaches here a
            // second time, and without this the first set stayed decoded in
            // the runtime with nothing left that could name it. The plates are
            // the view's to give back; the face is this application's.
            if let Some(handle) = self.book_font.take() {
                context.drop_font(handle);
            }
            // Parsing, reserving room for every plate and measuring the pages
            // all happen in here, and none of them decodes a picture: that is
            // what kept opening an illustrated book inside the watchdog's
            // deadline.
            self.book.open(context, document, memory);
            // After the book is open, because the face is asked for by the
            // book itself. Setting it measures the pages again, which is the
            // price of type the publisher chose over type the reader did.
            let wanted = self
                .book
                .reader()
                .and_then(Reader::preferred_publisher_font)
                .map(|(name, bytes)| (name.to_owned(), bytes.to_vec()));
            if let Some((name, bytes)) = wanted {
                if let Some(handle) = context.put_font(PUBLISHER_FONT_HANDLE, name, bytes) {
                    let metrics = context.metrics();
                    if let Some(reader) = self.book.reader_mut() {
                        reader.set_publisher_font(Some(handle), &metrics);
                    }
                    self.book_font = Some(handle);
                }
            }
            let open_ms = started.elapsed().as_millis();
            self.name_kept_book(context, named.0, named.1);
            context.log(
                LogLevel::Info,
                format!(
                    "opened {downloaded} bytes in {read_ms} ms read, {open_ms} ms open \
                     ({blocks} blocks, {} pages, {} plates queued)",
                    self.book.reader().map_or(0, Reader::page_count),
                    self.book.queued()
                ),
            );
        } else {
            self.problem = Some("This book could not be read.".to_owned());
            if self.complete {
                self.discard_broken_book(context);
            }
        }
    }

    /// Writes down what a kept book is called, when the device has a copy of
    /// it and no record of its name.
    ///
    /// Books kept before the device remembered titles are listed under a
    /// placeholder until they are opened once. The catalog's own title is
    /// preferred when the book came through a catalog page; otherwise the
    /// title the book gives itself is the best there is.
    fn name_kept_book(
        &mut self,
        context: &mut Context,
        title: Option<String>,
        author: Option<String>,
    ) {
        let Some((blob, _)) = self.open_keys() else {
            return;
        };
        if !self.stored.contains_key(&blob)
            || self
                .library
                .iter()
                .any(|book| book.blob == blob && !book.title.is_empty())
        {
            return;
        }
        let catalog = self.open.as_ref().filter(|book| !book.title.is_empty());
        let record = OnDevice {
            blob,
            title: catalog.map_or_else(
                || title.unwrap_or_default().trim().to_owned(),
                |book| book.title.clone(),
            ),
            authors: catalog.map_or_else(
                || author.unwrap_or_default().trim().to_owned(),
                |book| book.authors.join(", "),
            ),
            href: self
                .open
                .as_ref()
                .and_then(Publication::best_acquisition)
                .map(|acquisition| acquisition.href.clone())
                .unwrap_or_default(),
            media_type: self
                .open
                .as_ref()
                .and_then(Publication::best_acquisition)
                .and_then(|acquisition| acquisition.media_type.clone())
                .unwrap_or_default(),
        };
        if record.title.is_empty() {
            return;
        }
        if let Some(open) = self.open.as_mut().filter(|book| book.title.is_empty()) {
            open.title.clone_from(&record.title);
            if open.authors.is_empty() && !record.authors.is_empty() {
                open.authors = vec![record.authors.clone()];
            }
        }
        self.remember_on_device(context, record);
    }

    /// Gives back everything the open book was costing.
    ///
    /// Leaving the reader used to release nothing: the `Reader` stayed, and
    /// with it the whole parsed document; the downloaded bytes stayed; and
    /// every plate stayed decoded inside the runtime. All of it was only
    /// dropped when some *other* book was opened, so an owner who read one
    /// illustrated book and went back to browsing carried it for the rest of
    /// the session. Peter Rabbit is nine megabytes held that way, Alice with
    /// the Tenniel plates fourteen, on a device with four hundred and forty.
    ///
    /// Nothing here needs the bytes again. A book already on the device is
    /// re-read from the shelf when its Read control is pressed, which is the
    /// same path that opened it the first time.
    fn close_book(&mut self, context: &mut Context) {
        // A book still arriving is a book still being appended to, and the
        // chunk that lands next expects to find what came before it.
        if self.download.is_some() && !self.complete {
            return;
        }
        self.book.close(context);
        if let Some(handle) = self.book_font.take() {
            context.drop_font(handle);
        }
        self.download = None;
        self.fetched = 0;
        self.complete = false;
    }

    /// A blob that arrived and will not parse is forgotten rather than kept,
    /// on the same reasoning the cover cache already follows: a cached
    /// answer that turns out not to be usable must not persuade the device
    /// it has something it does not.
    fn discard_broken_book(&mut self, context: &mut Context) {
        self.download = None;
        self.complete = false;
        if let Some((blob, _)) = self.open_keys() {
            self.stored.remove(&blob);
            context.shelf().remove(blob);
        }
    }

    fn took_book(&mut self, context: &mut Context, bytes: &[u8]) {
        let Some(download) = &mut self.download else {
            return;
        };
        // The bytes, not the status: a supposed EPUB whose first chunk does
        // not begin with a zip's local file signature is refused before it
        // costs the reader a page of raw markup. Open Library publishes
        // open-access links that answer `200` with exactly that.
        if download.bytes.is_empty()
            && download.kind == DownloadKind::Epub
            && !bytes.starts_with(b"PK\x03\x04")
        {
            self.download = None;
            context.log(
                LogLevel::Warn,
                "book refused: the first bytes are not a zip".to_owned(),
            );
            self.failed = Some("This book did not arrive.".to_owned());
            self.retryable = false;
            self.back_to(View::Details);
            return;
        }
        // The ceiling applied to the bytes rather than to what the catalog
        // said about them. A stated length is a claim; this is the arrival.
        if download.bytes.len().saturating_add(bytes.len()) as u64 > MAX_BOOK_BYTES {
            let reached = download.bytes.len().saturating_add(bytes.len());
            self.download = None;
            context.log(
                LogLevel::Warn,
                format!("book refused at {reached} bytes, ceiling {MAX_BOOK_BYTES}"),
            );
            self.failed = Some("This book is too large to read on this device.".to_owned());
            self.retryable = false;
            self.view = View::Details;
            return;
        }
        let short = bytes.len() < CHUNK_BYTES as usize;
        download.bytes.extend_from_slice(bytes);
        self.fetched = u32::try_from(download.bytes.len()).unwrap_or(u32::MAX);
        let reached_total = download
            .total
            .is_some_and(|total| u64::from(self.fetched) >= total);
        self.complete = short || reached_total;
        self.reopen(context);
        if self.complete && self.download.is_some() {
            self.keep_book(context);
        }
        if self.book.is_open() {
            self.enter_reading(context);
        }
        // A chunk that lands is what asks for the one after it. Nothing else
        // can: the reader drives the plain text path by turning pages, and an
        // EPUB has no reader until the whole file is here.
        self.top_up(context);
    }
}

/// Which shelf page a stack entry's publications are cut into.
/// Brings an OPDS 2.0 feed's groups into the two collections the shelf draws.
///
/// A 2.0 catalog may put its publications inside groups rather than beside its
/// navigation, and a shelf that reads only the top level shows a rich home
/// feed as an empty one: Open Library's root carries fifty-four books that way
/// and drew none of them.
///
/// A group that names where its full collection lives becomes a row leading
/// there, which is what the group is for -- "Trending Books" is a place to go,
/// not a heading to print over a handful of covers. A group that names nowhere
/// has only what it is carrying, so that is folded onto the shelf, since the
/// alternative is discarding books the catalog took the trouble to send.
fn fold_groups(feed: &mut kobo_opds::Feed) {
    for group in std::mem::take(&mut feed.groups) {
        if let Some(href) = group.href {
            feed.navigation.push(kobo_opds::Navigation {
                title: group.title,
                href,
                summary: None,
                kind: None,
                rel: None,
                thumbnail: None,
            });
        } else {
            feed.navigation.extend(group.navigation);
            feed.publications.extend(group.publications);
        }
    }
}

/// Whether a book is small enough that reading it will not take the device.
///
/// An acquisition that states no length is allowed through: an unstated size
/// is unknown rather than enormous, and refusing every catalog that declines
/// to measure itself would refuse most of them. The ceiling still applies as
/// the bytes actually arrive, which is the check that cannot be lied to.
fn affordable(acquisition: &kobo_opds::Acquisition) -> bool {
    acquisition
        .length
        .is_none_or(|length| length <= MAX_BOOK_BYTES)
}

/// How an outcome is written in the trace.
///
/// A word rather than the whole value: a completed fetch carries the bytes,
/// and a book in the log is a log nobody can read.
fn outcome_name(outcome: &TaskOutcome) -> String {
    match outcome {
        TaskOutcome::Completed(bytes) => format!("ok {} bytes", bytes.len()),
        TaskOutcome::Failed(error) => format!("failed {error}"),
        TaskOutcome::Cancelled => "cancelled".to_owned(),
    }
}

fn shelf_pages(entry: &StackEntry) -> usize {
    (entry.navigation_pages() + entry.feed.publications.len().div_ceil(SHELF_PAGE)).max(1)
}

/// The blob name a book is kept under, and the key its reading place is kept
/// under -- both derived from the acquisition's own URL rather than the
/// title, so two catalogs' editions of the same book, or two editions within
/// one catalog, never collide over the same stored place.
fn book_keys(publication: &Publication) -> Option<(String, String)> {
    let acquisition = publication.best_acquisition()?;
    let stamp = stamp(&acquisition.href);
    Some((format!("book-{stamp:08x}"), format!("place-{stamp:08x}")))
}

/// The key a kept book's reading place is stored under, from the book's blob.
///
/// Both carry the same stamp, so a book opened from the device finds the
/// place it was left at when it was read through its catalog, and the other
/// way round.
fn place_for(blob: &str) -> Option<String> {
    blob.strip_prefix("book-")
        .map(|stamp| format!("place-{stamp}"))
}

/// What a kept book is called in the list, including one kept before the
/// device remembered titles.
fn device_title(book: &OnDevice) -> &str {
    if book.title.is_empty() {
        "Book downloaded earlier"
    } else {
        &book.title
    }
}

/// The records of kept books, as bytes: one per line, tab-separated, in the
/// order they were kept. The same plain shape as the catalog registry, for
/// the same reason.
fn encode_library(books: &[OnDevice]) -> Vec<u8> {
    let mut out = String::new();
    for book in books {
        for (index, field) in [
            &book.blob,
            &book.title,
            &book.authors,
            &book.href,
            &book.media_type,
        ]
        .into_iter()
        .enumerate()
        {
            if index > 0 {
                out.push('\t');
            }
            out.push_str(&clean_field(field));
        }
        out.push('\n');
    }
    out.into_bytes()
}

/// Reads the records back. A line that is not a whole record is dropped
/// rather than guessed at: the book it named is still listed from the shelf,
/// under the name every unrecorded book gets.
fn decode_library(bytes: &[u8]) -> Vec<OnDevice> {
    String::from_utf8_lossy(bytes)
        .lines()
        .filter_map(|line| {
            let fields: Vec<&str> = line.split('\t').collect();
            let [blob, title, authors, href, media_type] = fields.as_slice() else {
                return None;
            };
            (blob.starts_with("book-") && (href.is_empty() || href.starts_with("https://"))).then(
                || OnDevice {
                    blob: (*blob).to_owned(),
                    title: (*title).to_owned(),
                    authors: (*authors).to_owned(),
                    href: (*href).to_owned(),
                    media_type: (*media_type).to_owned(),
                },
            )
        })
        .collect()
}

fn cover_key(url: &str) -> String {
    kobo_sdk::cache_key(format!("cover.{:08x}", stamp(url)))
}

/// Where a catalog's page is kept to be shown when it cannot be reached.
///
/// With what can be fetched again, where the oldest makes room for the
/// newest. Kept as a book's place is, every page ever looked at stayed, and
/// once the reader held as many keys as one application may have, no new
/// place in a book could be saved.
fn page_key(url: &str) -> String {
    kobo_sdk::cache_key(format!("catalog.{:08x}", stamp(url)))
}

/// Whether a key is a page an earlier version kept for good.
fn is_old_page(key: &str) -> bool {
    key.strip_prefix("catalog-").is_some_and(|stamp| {
        stamp.len() == 8
            && stamp
                .bytes()
                .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
    })
}

fn stamp(url: &str) -> u32 {
    let mut hash = 0x811c_9dc5_u32;
    for byte in url.bytes() {
        hash ^= u32::from(byte);
        hash = hash.wrapping_mul(0x0100_0193);
    }
    hash
}

/// A display name for a catalog a reader added by URL, since OPDS has no
/// convention for naming a catalog before its root feed is fetched.
fn catalog_display_name(url: &str) -> String {
    let without_scheme = url.trim_start_matches("https://");
    let host = without_scheme.split('/').next().unwrap_or(without_scheme);
    host.trim_start_matches("www.").to_owned()
}

/// The added-catalog registry, as bytes: one catalog per line, root and name
/// tab-separated. Chosen over a structured format because the data is two
/// strings with no nesting to describe, and because a list somebody can read
/// in a hex dump is a list somebody can recover by hand if this application
/// ever writes it wrongly.
fn encode_registry(catalogs: &[Catalog]) -> Vec<u8> {
    let mut out = String::new();
    for catalog in catalogs.iter().filter(|catalog| catalog.added) {
        out.push_str(&clean_field(&catalog.root));
        out.push('\t');
        out.push_str(&clean_field(&catalog.name));
        out.push('\n');
    }
    out.into_bytes()
}

fn clean_field(field: &str) -> String {
    field.replace(['\t', '\n', '\r'], " ").trim().to_owned()
}

fn decode_registry(bytes: &[u8]) -> Vec<Catalog> {
    String::from_utf8_lossy(bytes)
        .lines()
        .filter_map(|line| {
            let mut fields = line.split('\t');
            let root = fields.next().unwrap_or_default().trim();
            if !Gutenbird::looks_like_a_catalog_url(root) {
                return None;
            }
            let name = fields.next().unwrap_or_default().trim();
            let name = if name.is_empty() {
                catalog_display_name(root)
            } else {
                name.to_owned()
            };
            Some(Catalog::new(name, root.to_owned(), true))
        })
        .collect()
}

/// The flat facts for the details page, said only when the catalog actually
/// stated them. No invented reading time, no identifier relabelled as though
/// it belonged to one catalog when the field is generic across all of them.
fn publication_caption(
    publication: &Publication,
    books: &[Publication],
    source: Option<&str>,
) -> String {
    let peers: Vec<_> = books
        .iter()
        .filter(|book| book.title == publication.title)
        .collect();
    let mut parts = Vec::new();
    if peers
        .iter()
        .any(|book| book.language != publication.language)
    {
        parts.push(
            publication
                .language
                .as_deref()
                .map_or_else(|| "Language not listed".to_owned(), language_name),
        );
    }
    if peers
        .iter()
        .any(|book| book.publisher != publication.publisher)
    {
        parts.push(
            publication
                .publisher
                .clone()
                .unwrap_or_else(|| "Publisher not listed".to_owned()),
        );
    }
    if peers.iter().any(|book| book.issued != publication.issued) {
        parts.push(
            publication
                .issued
                .clone()
                .unwrap_or_else(|| "Date not listed".to_owned()),
        );
    }
    if peers.len() > 1 {
        let image_label = match edition_notice(publication) {
            Some(NO_IMAGES) => Some("No images"),
            Some(WITH_IMAGES) => Some("With images"),
            _ => None,
        };
        if let Some(label) = image_label {
            parts.push(label.to_owned());
        } else if let Some(acquisition) = publication.best_acquisition() {
            if let Some(title) = acquisition
                .title
                .as_deref()
                .filter(|title| !title.trim().is_empty())
            {
                parts.push(title.to_owned());
            } else if let Some(index) = peers.iter().position(|book| {
                book.best_acquisition()
                    .is_some_and(|link| link.href == acquisition.href)
            }) {
                parts.push(format!("Edition {}", index + 1));
            }
        }
    }
    if let Some(author) = publication
        .authors
        .first()
        .filter(|author| !author.is_empty())
    {
        parts.push(author.clone());
    }
    if let Some(source) = source.filter(|source| !source.is_empty()) {
        parts.push(source.to_owned());
    }
    parts.join(" · ")
}

/// Picks one of a book's two editions when all that separates them is
/// whether the pictures were kept.
///
/// Project Gutenberg answers every book's own page with the book twice, once
/// with its illustrations and once without, and drawing the pair as a shelf
/// asked every owner a question about file formats before they could read a
/// word. The illustrated edition is the book as it was printed, so it is the
/// one taken, unless it is too large for this device to open; then the
/// edition without pictures is. The other edition's downloads are carried
/// along behind the chosen one's, so Choose download still offers it.
fn picture_editions(editions: &[Publication]) -> Option<Publication> {
    let first = editions.first()?;
    let same_book = editions.iter().all(|edition| {
        edition.title == first.title
            && edition.authors == first.authors
            && edition.language == first.language
            && edition.publisher == first.publisher
            && edition.issued == first.issued
    });
    if editions.len() != 2 || !same_book {
        return None;
    }
    let (mut illustrated, mut plain) = (None, None);
    for edition in editions {
        let slot = if has_pictures(edition)? {
            &mut illustrated
        } else {
            &mut plain
        };
        if slot.replace(edition).is_some() {
            return None;
        }
    }
    let (illustrated, plain) = (illustrated?, plain?);
    let (chosen, other) = if illustrated.best_acquisition().is_some_and(affordable) {
        (illustrated, plain)
    } else {
        (plain, illustrated)
    };
    let mut book = chosen.clone();
    book.acquisition.extend(
        other
            .acquisition
            .iter()
            .filter(|acquisition| affordable(acquisition))
            .cloned(),
    );
    // Carrying the other edition along must not change which download is
    // read. When it would, the chosen edition is offered on its own.
    let same_download = book.best_acquisition().map(|acquisition| &acquisition.href)
        == chosen
            .best_acquisition()
            .map(|acquisition| &acquisition.href);
    Some(if same_download { book } else { chosen.clone() })
}

/// Whether an edition kept its pictures, when it says.
///
/// Gutenberg says so in the edition notice it writes into the description,
/// and again in the download's own address. Anything that says neither is
/// not known to be one of a pair, and is left for the owner to choose.
fn has_pictures(edition: &Publication) -> Option<bool> {
    match edition
        .summary
        .as_deref()
        .and_then(|summary| description_parts(summary).1)
    {
        Some(NO_IMAGES) => return Some(false),
        Some(WITH_IMAGES) => return Some(true),
        _ => {}
    }
    download_has_pictures(edition)
}

const NO_IMAGES: &str = "This edition had all images removed.";
const WITH_IMAGES: &str = "This edition has images.";

/// Whether the download that would be read keeps its pictures, going by its
/// address alone.
fn download_has_pictures(edition: &Publication) -> Option<bool> {
    let href = edition.best_acquisition()?.href.to_ascii_lowercase();
    if href.contains("noimages") {
        Some(false)
    } else if href.contains("images") {
        Some(true)
    } else {
        None
    }
}

/// The edition notice for the download that would be read.
///
/// The catalog writes the notice for the edition it lists first, and the
/// other edition of the pair rides along as a second download. Once the
/// owner picks that one, the notice has to follow it: the page said "This
/// edition has images." over a copy with every image removed.
fn edition_notice(publication: &Publication) -> Option<&str> {
    let notice = publication
        .summary
        .as_deref()
        .and_then(|summary| description_parts(summary).1)?;
    Some(match (notice, download_has_pictures(publication)) {
        (WITH_IMAGES, Some(false)) => NO_IMAGES,
        (NO_IMAGES, Some(true)) => WITH_IMAGES,
        (notice, _) => notice,
    })
}

fn language_name(code: &str) -> String {
    let base = code
        .split(['-', '_'])
        .next()
        .unwrap_or(code)
        .to_ascii_lowercase();
    let name = match base.as_str() {
        "en" => "English",
        "fr" => "French",
        "de" => "German",
        "es" => "Spanish",
        "it" => "Italian",
        "pt" => "Portuguese",
        "nl" => "Dutch",
        "pl" => "Polish",
        "ru" => "Russian",
        "uk" => "Ukrainian",
        "ja" => "Japanese",
        "zh" => "Chinese",
        "ko" => "Korean",
        "ar" => "Arabic",
        "hi" => "Hindi",
        "la" => "Latin",
        _ => return code.to_owned(),
    };
    if code.contains(['-', '_']) {
        format!("{name} ({code})")
    } else {
        name.to_owned()
    }
}

/// A download as the list of formats names it: its kind, whether it is
/// only a sample, and its size when the catalog says.
fn format_label(acquisition: &kobo_opds::Acquisition) -> String {
    let mut label = match download_kind(acquisition.media_type.as_deref()) {
        DownloadKind::Epub => "EPUB".to_owned(),
        DownloadKind::Text => "Plain text".to_owned(),
    };
    if acquisition.kind == AcquisitionKind::Sample {
        label.push_str(" · Sample");
    }
    if let Some(length) = acquisition.length {
        let _ = write!(label, " · {} KB", length.div_ceil(1024));
    }
    label
}

fn selected_edition(publication: &Publication) -> Option<String> {
    let acquisition = publication.best_acquisition()?;
    let format = match download_kind(acquisition.media_type.as_deref()) {
        DownloadKind::Epub => "EPUB",
        DownloadKind::Text => "Plain text",
    };
    Some(match publication.language.as_deref() {
        Some(language) if !language.trim().is_empty() => {
            format!("{} · {format}", language_name(language))
        }
        _ => format.to_owned(),
    })
}

fn detail_facts(publication: &Publication) -> Vec<(String, String)> {
    let mut facts = Vec::new();
    if let Some(language) = &publication.language {
        facts.push(("Language".to_owned(), language_name(language)));
    }
    if let Some(issued) = publication
        .issued
        .as_ref()
        .or(publication.published.as_ref())
    {
        facts.push(("Published".to_owned(), issued.clone()));
    }
    if let Some(publisher) = &publication.publisher {
        facts.push(("Publisher".to_owned(), publisher.clone()));
    }
    if let Some(series) = &publication.series {
        let value = match series.position {
            Some(position) => format!("{} \u{00b7} {position}", series.name),
            None => series.name.clone(),
        };
        facts.push(("Series".to_owned(), value));
    }
    if let Some(identifier) = &publication.identifier {
        facts.push(("Identifier".to_owned(), identifier.clone()));
    }
    facts
}

// =====================================================================
// Project Gutenberg's plain text, for the catalogs that publish nothing else
// =====================================================================

/// Turns Project Gutenberg-style plain text into something worth reading on a
/// panel: the license trimmed from both ends, illustration captions for
/// pictures the plain edition does not contain removed, runs of spaces from a
/// title page laid out for a 1971 terminal collapsed, and underscore italics
/// markup stripped. Every rule keys on a marker this convention actually
/// writes, and each one leaves the text alone when its marker is missing, so
/// a file that does not follow the convention is passed through rather than
/// mangled.
fn readable(raw: &str) -> String {
    let body = between_markers(raw);
    let mut out = String::with_capacity(body.len());
    for line in body.lines() {
        let line = line.replace('_', "");
        let collapsed = collapse_runs(&line);
        let trimmed = collapsed.trim();
        if trimmed.is_empty() {
            if !out.ends_with("\n\n") && !out.is_empty() {
                out.push('\n');
            }
            continue;
        }
        out.push_str(trimmed);
        out.push('\n');
    }
    strip_illustrations(&out)
}

fn between_markers(raw: &str) -> &str {
    let mut body = raw;
    if let Some(start) = marker_line(body, "*** START") {
        body = &body[start..];
    }
    if let Some(end) = marker_line(body, "*** END") {
        body = &body[..end];
    }
    body
}

fn marker_line(text: &str, marker: &str) -> Option<usize> {
    let mut offset = 0;
    for line in text.lines() {
        let upper = line.trim_start().to_uppercase();
        if upper.starts_with(marker) {
            return Some(if marker.starts_with("*** S") {
                (offset + line.len() + 1).min(text.len())
            } else {
                offset
            });
        }
        offset += line.len() + 1;
    }
    None
}

fn strip_illustrations(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(at) = find_illustration(rest) {
        let (before, from) = rest.split_at(at);
        out.push_str(before);
        let mut depth = 0_u32;
        let mut end = None;
        for (index, character) in from.char_indices() {
            match character {
                '[' => depth += 1,
                ']' => {
                    depth -= 1;
                    if depth == 0 {
                        end = Some(index + 1);
                        break;
                    }
                }
                _ => {}
            }
        }
        let Some(end) = end else {
            out.push_str(from);
            return out;
        };
        rest = &from[end..];
    }
    out.push_str(rest);
    out
}

fn find_illustration(text: &str) -> Option<usize> {
    let mut from = 0;
    while let Some(at) = text[from..].find('[') {
        let at = from + at;
        let after = &text[at + 1..];
        let head: String = after.chars().take("illustration".len()).collect();
        if head.eq_ignore_ascii_case("illustration") {
            return Some(at);
        }
        from = at + 1;
    }
    None
}

fn collapse_runs(line: &str) -> String {
    let mut out = String::with_capacity(line.len());
    let mut in_run = false;
    for character in line.chars() {
        if character == ' ' || character == '\t' {
            if !in_run {
                out.push(' ');
                in_run = true;
            }
        } else {
            out.push(character);
            in_run = false;
        }
    }
    out
}

fn main() -> ExitCode {
    match kobo_sdk::run("gutenbird", Gutenbird::default()) {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("gutenbird: {error}");
            ExitCode::FAILURE
        }
    }
}

impl KoboApp for Gutenbird {
    fn on_foreground(&mut self, context: &mut Context) {
        self.refresh_saved_page(context);
    }

    fn on_start(&mut self, context: &mut Context) {
        context.shelf().list();
        context.store().load(REGISTRY_KEY);
        context.store().load(LAST_OPEN_KEY);
        // The records before the book that was open, so that by the time the
        // device says which book that was, it has also said what the book is.
        context.store().load(LIBRARY_KEY);
        context.store().load(READING_KEY);
        // For the pages an earlier version kept, see `page_key`.
        context.store().list();
        self.open_catalog(context);
    }

    #[allow(clippy::too_many_lines)]
    fn on_store(&mut self, context: &mut Context, result: StoreResult) {
        if let StoreResult::Keys(keys) = &result {
            for key in keys.iter().filter(|key| is_old_page(key)) {
                context.store().forget(key.clone());
            }
            return;
        }
        if let StoreResult::Loaded { key, value } = &result {
            if let Some(cache) = self.cached_feed.as_mut().filter(|cache| cache.key == *key) {
                cache.bytes = value.clone().filter(|bytes| {
                    bytes.len() <= MAX_STORE_VALUE && kobo_opds::parse(bytes, &cache.url).is_ok()
                });
                self.restore_cached_feed(context);
                return;
            }
        }
        if let Some(upload) = &mut self.keeping {
            match upload.advance(context, &result) {
                ShelfProgress::Done => {
                    let name = upload.name().to_owned();
                    self.keeping = None;
                    // The size is the one taken when the write started. It was
                    // read from the download afterwards, which by then had been
                    // handed to the shelf, so every kept book was listed as
                    // weighing nothing.
                    match self.keeping_book.take() {
                        Some((record, size)) if record.blob == name => {
                            self.stored.insert(name, size);
                            self.remember_on_device(context, record);
                        }
                        _ => {
                            self.stored.insert(name, 0);
                        }
                    }
                    return;
                }
                ShelfProgress::Failed(_) => {
                    self.keeping = None;
                    self.keeping_book = None;
                    return;
                }
                ShelfProgress::Moving { .. } => return,
                ShelfProgress::Elsewhere => {}
            }
        }
        if let Some(download) = &mut self.loading {
            match download.advance(context, &result) {
                ShelfProgress::Done => {
                    let bytes = self.loading.take().expect("a download in progress").take();
                    // Read from the bytes rather than from the catalog's word
                    // for them, because a book opened from the device may have
                    // been kept before its format was written down.
                    let kind = if bytes.starts_with(b"PK\x03\x04") {
                        DownloadKind::Epub
                    } else {
                        DownloadKind::Text
                    };
                    let total = self
                        .open
                        .as_ref()
                        .and_then(Publication::best_acquisition)
                        .and_then(|acquisition| acquisition.length);
                    self.fetched = u32::try_from(bytes.len()).unwrap_or(u32::MAX);
                    self.complete = true;
                    self.download = Some(Download {
                        url: self
                            .open
                            .as_ref()
                            .and_then(Publication::best_acquisition)
                            .map_or_else(String::new, |acquisition| acquisition.href.clone()),
                        kind,
                        bytes,
                        total,
                    });
                    self.reopen(context);
                    if self.book.is_open() {
                        self.enter_reading(context);
                    }
                    self.show(context);
                    return;
                }
                ShelfProgress::Failed(_) => {
                    self.loading = None;
                    if self.open_blob.is_some() {
                        // Opened from the device list, where there is no
                        // catalog page to fetch it again from. The owner is
                        // told what happened and where to get it back.
                        if let Some(blob) = self.open_blob.take() {
                            self.remove_from_device(context, &blob);
                        }
                        self.problem = Some(
                            "This book could not be read from the device, so it was removed. \
                             Download it again from its catalog."
                                .to_owned(),
                        );
                        self.show(context);
                        return;
                    }
                    if let Some((blob, _)) = self.open_keys() {
                        self.stored.remove(&blob);
                        context.shelf().remove(blob);
                    }
                    self.ask_book(context);
                    self.show(context);
                    return;
                }
                ShelfProgress::Moving { .. } => return,
                ShelfProgress::Elsewhere => {}
            }
        }
        match result {
            StoreResult::Shelf(blobs) => {
                self.stored = blobs.into_iter().collect();
                self.stored_known = true;
                self.resume_reading(context);
                self.show(context);
            }
            StoreResult::Loaded { key, value } if key == LIBRARY_KEY => {
                // Anything recorded before the device's own copy arrived is
                // kept on top of it rather than lost under it.
                let earlier = std::mem::take(&mut self.library);
                self.library = value
                    .map(|bytes| decode_library(&bytes))
                    .unwrap_or_default();
                self.library_known = true;
                if !earlier.is_empty() {
                    for book in earlier {
                        self.library.retain(|kept| kept.blob != book.blob);
                        self.library.push(book);
                    }
                    self.save_library(context);
                }
                self.resume_reading(context);
                self.show(context);
            }
            StoreResult::Loaded { key, value } if key == READING_KEY => {
                self.resume = value
                    .filter(|_| !self.touched)
                    .map(|bytes| String::from_utf8_lossy(&bytes).into_owned())
                    .filter(|blob| blob.starts_with("book-"));
                self.resume_reading(context);
                self.show(context);
            }
            StoreResult::Loaded { key, value } if key == REGISTRY_KEY => {
                let mut added = value
                    .map(|bytes| decode_registry(&bytes))
                    .unwrap_or_default();
                self.catalogs.append(&mut added);
            }
            StoreResult::Loaded {
                key,
                value: Some(value),
            } if key == LAST_OPEN_KEY => {
                let root = String::from_utf8_lossy(&value).into_owned();
                if let Some(index) = self
                    .catalogs
                    .iter()
                    .position(|catalog| catalog.root == root)
                {
                    self.current = index;
                    // Not over a book already reopened, and not over a screen
                    // the owner has already moved on from.
                    if self.view == View::Shelf && !self.touched {
                        self.open_catalog(context);
                    }
                }
            }
            StoreResult::Loaded { key, value }
                if self.looking.iter().any(|(held, _)| *held == key) =>
            {
                self.looked_for_cover(context, &key, value);
            }
            StoreResult::Loaded {
                key,
                value: Some(value),
            } if self.open_keys().is_some_and(|(_, place)| place == key) => {
                let memory = Memory::decode(&value);
                if let Some(reader) = self.book.reader_mut() {
                    let metrics = context.metrics();
                    reader.restore(memory.clone(), &metrics);
                    self.show(context);
                }
                self.place = Some(memory);
            }
            _ => {}
        }
    }

    fn on_device_result(
        &mut self,
        context: &mut Context,
        request: kobo_sdk::DeviceRequest,
        result: kobo_sdk::DeviceResult,
    ) {
        if let kobo_sdk::DeviceRequest::LookupWord { .. } = request {
            if self.book.took_definition(&request, &result) && self.view == View::Reading {
                self.show(context);
            }
            return;
        }
        let kobo_sdk::DeviceResult::Frontlight { percent } = result else {
            return;
        };
        if self.book.took_light(percent) {
            self.show(context);
        }
    }

    /// A word held on the page is looked up, and can be highlighted or given
    /// a note from there. The shared reader owns that whole exchange, so a
    /// hold is handed to it exactly as a tap is.
    fn on_text_hold(&mut self, context: &mut Context, action: ActionId, hit: kobo_sdk::TextHit) {
        if self.view == View::Reading {
            if let Some(outcome) = self.book.hold(context, action, hit) {
                self.touched = true;
                self.after_reader(context, outcome);
                return;
            }
        }
        self.on_action(context, action);
    }

    fn on_text_sweep(
        &mut self,
        context: &mut Context,
        action: ActionId,
        sweep: kobo_sdk::TextSweep,
    ) {
        if self.view == View::Reading {
            if let Some(outcome) = self.book.sweep(context, action, sweep) {
                self.touched = true;
                self.after_reader(context, outcome);
                return;
            }
        }
        // Clear the runtime's temporary highlight if the page has changed.
        self.show(context);
    }

    #[allow(clippy::too_many_lines)]
    fn on_action(&mut self, context: &mut Context, action: ActionId) {
        self.touched = true;
        if self.device_action(context, action) {
            return;
        }
        if self.view == View::AddCatalog {
            if let Some(event) = self.catalog_setup.on_action(context, action) {
                if event == ProviderEvent::Closed {
                    if let Some(previous) = self.step_back() {
                        self.view = previous;
                    }
                }
                self.show(context);
                return;
            }
        }
        if action == ActionId::BACK {
            // The shared reader has first call on Back while a book is open.
            // After a jump to a found passage or to another part of the book
            // it goes back to the page that was left, and only Back from the
            // page itself leaves the book: handled here first, it closed the
            // book out from under a reader who had only looked something up.
            if self.view == View::Reading && self.read_action(context, action) {
                if self.view == View::Reading {
                    self.show(context);
                }
                return;
            }
            if self.view == View::Reading {
                let metrics = context.metrics();
                if let Some(reader) = self.book.reader_mut() {
                    if reader.chrome() != kobo_read::Chrome::Hidden {
                        reader.set_chrome(kobo_read::Chrome::Hidden, &metrics);
                        self.show(context);
                        return;
                    }
                }
            }
            if matches!(self.view, View::Shelf | View::Search) {
                self.abandon_feed(context);
            }
            // A shelf deeper than its own root unwinds itself first. The pages
            // followed inside one catalog belong to that catalog rather than
            // to the application, and leaving the catalog while standing three
            // pages inside it is not what Back was asked for.
            if self.view == View::Shelf && self.stack.len() > 1 {
                self.stop_federating();
                self.stack.pop();
                self.want_covers(context);
                self.hydrate_visible(context);
                self.refresh_saved_page(context);
            } else if self.view == View::Reading {
                self.leave_book(context);
            } else if let Some(previous) = self.step_back() {
                // Nothing to step back to means the runtime was told this
                // screen has no Back of its own, so that call did not happen.
                self.stop_federating();
                self.view = previous;
            }
            self.problem = None;
            self.trouble = None;
            self.refill_shelf(context);
            self.show(context);
            return;
        }

        if self.view == View::Search {
            match self.search_entry.handle(action) {
                Some(Typing::Submitted(query)) => {
                    self.query.clone_from(&query);
                    if self.search_all {
                        self.begin_federated_search(context, query);
                    } else {
                        self.begin_search(context, self.current, query, false);
                    }
                    self.show(context);
                    return;
                }
                Some(_) => {
                    self.show(context);
                    return;
                }
                None => {}
            }
            if action == action_id("query")
                && !matches!(self.current_catalog().search, SearchState::None)
            {
                self.search_entry.open_with(self.query.clone());
                self.show(context);
                return;
            }
        }
        if self.view == View::Catalogs
            && (action == action_id("catalogs-next") || action == action_id("catalogs-previous"))
        {
            let pages = self.catalog_pages(context, &self.catalog_rows(context));
            let last = pages.len().saturating_sub(1);
            let current = self.catalog_page.min(last);
            self.catalog_page = if action == action_id("catalogs-next") {
                current.saturating_add(1).min(last)
            } else {
                current.saturating_sub(1)
            };
            self.show(context);
            return;
        }
        if action == action_id(RETRY_FEED) {
            // Nothing left to retry means the page was fetched some other way
            // since, and the catalog's front page is the honest thing to ask
            // for again.
            match self.failed_feed.take() {
                Some((url, purpose)) => self.spawn_feed(context, url, purpose),
                None => self.open_catalog(context),
            }
            self.show(context);
            return;
        }
        if action == action_id("catalogs") {
            self.abandon_feed(context);
            self.stop_federating();
            self.go(View::Catalogs);
            self.show(context);
            return;
        }
        if action == action_id("add-catalog") {
            if let Some((task, _)) = self.task.take() {
                context.cancel(task);
            }
            self.cached_feed = None;
            self.abandon_hydration(context);
            self.catalog_setup = ProviderSetup::public("catalog").expect("static catalog setup");
            self.go(View::AddCatalog);
            self.show(context);
            return;
        }
        if action == action_id("search") {
            self.leave_federated_search(context);
            self.problem = None;
            self.go(View::Search);
            self.show(context);
            return;
        }
        if action == action_id("search-all") {
            self.search_all = !self.search_all;
            self.show(context);
            return;
        }
        if action == action_id("query-clear") {
            self.query.clear();
            self.show(context);
            return;
        }
        if self.format_action(context, action) {
            return;
        }
        if action == action_id("read") {
            self.get_book(context);
            self.show(context);
            return;
        }

        for (index, term) in self
            .current_catalog()
            .recent
            .clone()
            .into_iter()
            .enumerate()
        {
            if action == action_id(&format!("recent-{index}")) {
                // The switch beside the chips says where the next search
                // goes, and a recent search is the next search too.
                self.query.clone_from(&term);
                if self.search_all {
                    self.begin_federated_search(context, term);
                } else {
                    self.go(View::Search);
                    self.begin_search(context, self.current, term, false);
                }
                self.show(context);
                return;
            }
        }

        for index in 0..self.catalogs.len() {
            if action == action_id(&format!("catalog-{index}")) {
                self.current = index;
                self.open_catalog(context);
                return;
            }
        }

        if let Some(category) = self.category_for(action) {
            self.go(View::Search);
            self.begin_search(context, self.current, category, false);
            self.show(context);
            return;
        }

        if self.view == View::Reading && self.read_action(context, action) {
            return;
        }

        if action == action_id("about-next") || action == action_id("about-back") {
            if action == action_id("about-next") {
                self.detail_page = self.detail_page.saturating_add(1);
            } else {
                self.detail_page = self.detail_page.saturating_sub(1);
            }
            self.show(context);
            return;
        }

        if action == action_id("shelf-next") || action == action_id("shelf-back") {
            let Some(entry) = self.stack.last_mut() else {
                return;
            };
            let pages = shelf_pages(entry);
            if action == action_id("shelf-next") {
                if entry.page + 1 >= pages {
                    self.ask_more(context);
                    self.show(context);
                    return;
                }
                entry.page += 1;
            } else {
                entry.page = entry.page.saturating_sub(1);
            }
            self.show(context);
            self.want_covers(context);
            self.hydrate_visible(context);
            return;
        }

        if let Some(entry) = self.stack.last() {
            for (index, navigation) in entry.feed.navigation.iter().enumerate() {
                if action == action_id(&format!("nav-{index}")) {
                    let href = navigation.href.clone();
                    let source = entry.navigation_sources.get(index).copied();
                    self.leave_federated_search(context);
                    if let Some(catalog) = source {
                        self.spawn_feed(context, href, FeedPurpose::Push { catalog });
                    } else {
                        self.follow(context, href);
                    }
                    return;
                }
            }
            for index in 0..entry.feed.publications.len() {
                if action == action_id(&format!("book-{index}")) {
                    let publication = entry.feed.publications[index].clone();
                    self.leave_federated_search(context);
                    self.open_publication(context, publication);
                    return;
                }
            }
        }
    }

    #[allow(clippy::too_many_lines)]
    fn on_task(&mut self, context: &mut Context, task: TaskId, outcome: TaskOutcome) {
        if let Some(event) = self.catalog_setup.on_task(task, &outcome) {
            if let ProviderEvent::Response(bytes) = event {
                self.finish_catalog_setup(context, &bytes);
            }
            self.show(context);
            return;
        }
        if let Some(stage) = self.finish_filling(task) {
            context.log(
                LogLevel::Debug,
                format!(
                    "fill {task:?} {} ({} lanes busy)",
                    outcome_name(&outcome),
                    self.filling.len()
                ),
            );
            if let TaskOutcome::Completed(bytes) = outcome {
                match stage {
                    FillStage::Entry { href } => self.took_hydration(context, &bytes, &href),
                    FillStage::Picture { href } => self.took_nav_cover(context, &bytes, &href),
                }
            } else {
                // A row that will not load stays a tile with a glyph, which
                // is what it already was.
                self.hydrate_visible(context);
            }
            return;
        }
        if let Some((index, tries)) = self.finish_cover(task) {
            match outcome {
                TaskOutcome::Completed(bytes) => self.keep_cover(context, index, &bytes),
                TaskOutcome::Failed(_) if tries + 1 < COVER_TRIES => self.retry_cover(index, tries),
                TaskOutcome::Failed(_) => {
                    let (width, height) = context.metrics().tile_body(TileShape::Portrait);
                    if let (Ok(width), Ok(height)) = (u32::try_from(width), u32::try_from(height)) {
                        self.set_a_cover(context, index, width, height);
                    }
                }
                TaskOutcome::Cancelled => {}
            }
            self.next_cover(context);
            return;
        }
        // The picture pipeline's own sleep, if this was it. A sleep that was
        // already in flight when a book was closed lands here too, and the
        // view knows to do nothing with it.
        match self.book.woke(context, task, &outcome) {
            Step::Elsewhere => {}
            Step::Quiet => return,
            Step::Repaint => {
                self.show(context);
                return;
            }
        }
        if self.open_cover_task.is_some_and(|(id, _)| id == task) {
            let (_, tries) = self.open_cover_task.take().expect("just checked");
            match outcome {
                TaskOutcome::Completed(bytes) => {
                    if !self.took_open_cover(context, &bytes) {
                        self.letter_open_cover(context);
                    }
                    self.show(context);
                }
                TaskOutcome::Failed(_) if tries + 1 < COVER_TRIES => {
                    if let Some(image) = self.open.as_ref().and_then(Publication::cover) {
                        if let ImageSource::Url(url) = image.href.clone() {
                            if let Some(new_task) = context.spawn_retrying(Task::Fetch {
                                url,
                                offset: 0,
                                max_bytes: COVER_BYTES,
                                credential: None,
                                headers: Vec::new(),
                            }) {
                                self.open_cover_task = Some((new_task, tries + 1));
                            }
                        }
                    }
                }
                // Out of attempts. The frame stays where it is and takes the
                // book's own title, rather than emptying and letting the page
                // move under whoever is looking at it.
                TaskOutcome::Failed(_) => {
                    self.letter_open_cover(context);
                    self.show(context);
                }
                TaskOutcome::Cancelled => {}
            }
            return;
        }

        let Some((outstanding, awaiting)) = self.task.clone() else {
            context.log(
                LogLevel::Debug,
                format!(
                    "{task:?} {} arrived with nothing waiting",
                    outcome_name(&outcome)
                ),
            );
            return;
        };
        if outstanding != task {
            context.log(
                LogLevel::Debug,
                format!("{task:?} answered after {outstanding:?} replaced it"),
            );
            return;
        }
        self.task = None;
        context.log(
            LogLevel::Info,
            format!("{task:?} {} for {awaiting:?}", outcome_name(&outcome)),
        );
        match outcome {
            TaskOutcome::Completed(bytes) => match awaiting {
                Awaiting::Feed(purpose, base) => {
                    self.cached_feed = None;
                    self.restored = false;
                    if bytes.len() <= MAX_STORE_VALUE && kobo_opds::parse(&bytes, &base).is_ok() {
                        context.store().save(page_key(&base), bytes.clone());
                    }
                    self.took_feed(context, &bytes, purpose, base);
                }
                Awaiting::DiscoverRoot {
                    catalog,
                    query,
                    federated,
                } => {
                    let root = self.catalogs[catalog].root.clone();
                    self.took_discover_root(context, &bytes, &root, catalog, query, federated);
                }
                Awaiting::DiscoverDescription {
                    catalog,
                    query,
                    federated,
                    url,
                } => {
                    if let Some(template) = kobo_opds::parse_opensearch(&bytes, &url) {
                        let way = SearchWay::Template(template);
                        self.catalogs[catalog].search = SearchState::Known(way.clone());
                        self.issue_search(context, catalog, &query, &way, federated);
                    } else {
                        self.description_unusable(context, catalog, &query, federated);
                    }
                }
                Awaiting::Book => self.took_book(context, &bytes),
            },
            TaskOutcome::Failed(error) => match awaiting {
                Awaiting::Book => {
                    if self
                        .download
                        .as_ref()
                        .is_none_or(|download| download.bytes.is_empty())
                    {
                        let failure = Failure::of(error);
                        self.failed = Some(failure.advice.to_owned());
                        self.retryable = failure.retryable;
                        self.back_to(View::Details);
                    } else if let Some(reader) = self.book.reader_mut() {
                        reader.expect_more(false);
                    }
                }
                Awaiting::DiscoverRoot {
                    catalog, federated, ..
                } => {
                    self.catalogs[catalog].search = SearchState::None;
                    self.search_unavailable(context, federated);
                }
                Awaiting::DiscoverDescription {
                    catalog,
                    query,
                    federated,
                    ..
                } => {
                    self.description_unusable(context, catalog, &query, federated);
                }
                Awaiting::Feed(FeedPurpose::Federated { .. }, _) => {
                    self.advance_federated(context);
                }
                // Nothing the reader asked for failed: the saved copy stays
                // up with the notice it already carries.
                Awaiting::Feed(FeedPurpose::Reload, _) => {
                    self.cached_feed = None;
                }
                // A row that could not be followed stays a row. It is already
                // marked as examined, so the next page turn does not spend
                // the radio asking again.
                Awaiting::Feed(purpose, url) => {
                    let failure = Failure::of(error);
                    self.trouble = Some(failure);
                    self.failed_feed = Some((url, purpose));
                    self.problem = Some(failure.advice.to_owned());
                    if let Some(cache) = &mut self.cached_feed {
                        cache.failed = true;
                    }
                    self.restore_cached_feed(context);
                }
            },
            TaskOutcome::Cancelled => {
                self.problem = Some("Cancelled.".to_owned());
            }
        }
        self.show(context);
    }
}

#[cfg(test)]
mod tests {
    use super::{
        book_keys, catalog_display_name, decode_registry, download_kind, encode_registry,
        read_offer, readable, Awaiting, BTreeSet, BookView, Catalog, DetailBlock, Download,
        DownloadKind, FeedPurpose, FillStage, Gutenbird, Memory, ReadOffer, Reader, SearchState,
        SearchWay, StackEntry, View, COVER_TRIES, OPEN_COVER_HANDLE, PUBLISHER_FONT_HANDLE,
    };
    use kobo_opds::{
        Acquisition, AcquisitionKind, Category, Feed, Image, ImageSource, Link, Navigation,
        Publication, Relation,
    };
    use kobo_sdk::{
        action_id, AppRunner, Command, Context, DiagnosticSeverity, StoreRequest, StoreResult,
        Task, TaskError, TaskId, TaskOutcome,
    };
    use kobo_ui::{
        Chrome, DisplayMetrics, LayoutKind, PictureHandle, TextScale, TilePicture, CLARA_BW_METRICS,
    };

    // -----------------------------------------------------------------
    // Fixture builders
    // -----------------------------------------------------------------

    fn publication(title: &str, acquisition: Vec<Acquisition>) -> Publication {
        Publication {
            title: title.to_owned(),
            identifier: None,
            authors: vec!["Some Author".to_owned()],
            summary: None,
            language: None,
            issued: None,
            published: None,
            updated: None,
            publisher: None,
            rights: None,
            extent: None,
            categories: Vec::new(),
            series: None,
            images: Vec::new(),
            acquisition,
            links: Vec::new(),
        }
    }

    fn acquisition(kind: AcquisitionKind, href: &str, media_type: &str) -> Acquisition {
        Acquisition {
            kind,
            href: href.to_owned(),
            media_type: Some(media_type.to_owned()),
            title: None,
            length: None,
            price: None,
            indirect: Vec::new(),
            available: true,
        }
    }

    fn epub_acquisition(href: &str) -> Acquisition {
        acquisition(AcquisitionKind::OpenAccess, href, "application/epub+zip")
    }

    /// An EPUB that states how big it is, which is how a catalog lets a
    /// reader's device choose between two editions of the same words.
    fn sized_epub(href: &str, length: u64) -> Acquisition {
        Acquisition {
            length: Some(length),
            ..epub_acquisition(href)
        }
    }

    fn text_acquisition(href: &str) -> Acquisition {
        acquisition(AcquisitionKind::OpenAccess, href, "text/plain")
    }

    fn cover_url(url: &str) -> Image {
        Image {
            href: ImageSource::Url(url.to_owned()),
            media_type: Some("image/jpeg".to_owned()),
            width: None,
            height: None,
            thumbnail: false,
        }
    }

    fn cover_inline(bytes: Vec<u8>) -> Image {
        Image {
            href: ImageSource::Inline {
                media_type: "image/png".to_owned(),
                bytes,
            },
            media_type: Some("image/png".to_owned()),
            width: None,
            height: None,
            thumbnail: false,
        }
    }

    fn navigation(title: &str, href: &str) -> Navigation {
        Navigation {
            title: title.to_owned(),
            href: href.to_owned(),
            summary: None,
            kind: None,
            rel: None,
            thumbnail: None,
        }
    }

    fn search_link(href: &str) -> Link {
        Link {
            rel: vec![Relation::Search],
            href: href.to_owned(),
            media_type: Some("application/atom+xml".to_owned()),
            title: None,
        }
    }

    /// One transparent pixel, which is a picture the decoder accepts.
    const PIXEL: &[u8] = &[
        0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a, 0x00, 0x00, 0x00, 0x0d, 0x49, 0x48, 0x44,
        0x52, 0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x01, 0x08, 0x06, 0x00, 0x00, 0x00, 0x1f,
        0x15, 0xc4, 0x89, 0x00, 0x00, 0x00, 0x0d, 0x49, 0x44, 0x41, 0x54, 0x78, 0xda, 0x63, 0xfc,
        0xcf, 0xc0, 0x50, 0x0f, 0x00, 0x04, 0x85, 0x01, 0x80, 0x84, 0xa9, 0x8c, 0x21, 0x00, 0x00,
        0x00, 0x00, 0x49, 0x45, 0x4e, 0x44, 0xae, 0x42, 0x60, 0x82,
    ];

    /// A solid-colour 40x40 PNG -- big enough to clear `MIN_COVER_PX`, unlike
    /// [`PIXEL`], which exists to be *under* it.
    const LARGE_PIXEL: &[u8] = &[
        0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a, 0x00, 0x00, 0x00, 0x0d, 0x49, 0x48, 0x44,
        0x52, 0x00, 0x00, 0x00, 0x28, 0x00, 0x00, 0x00, 0x28, 0x08, 0x02, 0x00, 0x00, 0x00, 0x03,
        0x9c, 0x2f, 0x3a, 0x00, 0x00, 0x00, 0x30, 0x49, 0x44, 0x41, 0x54, 0x78, 0xda, 0xed, 0xcd,
        0x41, 0x09, 0x00, 0x00, 0x08, 0x04, 0xb0, 0x0b, 0x66, 0x12, 0x93, 0x18, 0xdf, 0x12, 0x82,
        0x9f, 0xc1, 0xfe, 0xcb, 0x74, 0xbd, 0x88, 0x58, 0x2c, 0x16, 0x8b, 0xc5, 0x62, 0xb1, 0x58,
        0x2c, 0x16, 0x8b, 0xc5, 0x62, 0xb1, 0x58, 0x7c, 0x67, 0x01, 0x56, 0xe3, 0x97, 0xdb, 0xe1,
        0x1b, 0x8a, 0x73, 0x00, 0x00, 0x00, 0x00, 0x49, 0x45, 0x4e, 0x44, 0xae, 0x42, 0x60, 0x82,
    ];

    const BASE: &str = "https://example.org/catalog";

    /// A feed of two publications, one carrying a cover and one not -- the
    /// shape the cover pipeline tests exercise, mirroring what a real
    /// acquisition feed (Standard Ebooks, the 2.0 catalog) looks like.
    fn two_publication_feed() -> Feed {
        let mut with_cover = publication(
            "A Journey",
            vec![epub_acquisition("https://example.org/journey.epub")],
        );
        with_cover.images = vec![cover_url("https://example.org/covers/journey.jpg")];
        let bare = publication(
            "A Bare Book",
            vec![epub_acquisition("https://example.org/bare.epub")],
        );
        Feed {
            title: Some("Test Catalog".to_owned()),
            publications: vec![with_cover, bare],
            ..Feed::default()
        }
    }

    fn first_cover_key() -> String {
        super::cover_key("https://example.org/covers/journey.jpg")
    }

    /// The shelf, freshly arrived, with its cover still to find.
    fn shelved() -> AppRunner<Gutenbird> {
        let mut runner = AppRunner::new(Gutenbird {
            task: Some((
                TaskId(9),
                Awaiting::Feed(FeedPurpose::Root { catalog: 0 }, BASE.to_owned()),
            )),
            ..Gutenbird::default()
        });
        let _ignored = runner.task_outcome(
            TaskId(9),
            TaskOutcome::Completed(two_publication_feed_json().into_bytes()),
        );
        runner
    }

    /// The saved-page notice belongs to a page, not to the application.
    ///
    /// Following a link whose fetch fails shows the saved copy of that page.
    /// Stepping back to the page that was fetched left the notice up, telling
    /// a reader who was online a moment ago to reconnect.
    #[test]
    fn every_added_catalog_stays_reachable_with_notices_at_all_text_sizes() {
        for text_scale in TextScale::STEPS {
            let metrics = DisplayMetrics {
                text_scale,
                ..CLARA_BW_METRICS
            };
            let context = AppRunner::with_metrics(Gutenbird::default(), metrics).context();
            let mut app = Gutenbird {
                catalogs: (0..20)
                    .map(|index| {
                        Catalog::new(
                            format!("Library {index}"),
                            format!("https://library-{index}.example/catalog"),
                            true,
                        )
                    })
                    .collect(),
                current: 17,
                ..Gutenbird::default()
            };
            app.catalogs[0].name =
                "A catalog with a longer descriptive name for its public collection".into();
            for failed in [false, true] {
                app.problem = failed.then(|| {
                    "The catalog could not be refreshed. Choose another library or try again."
                        .into()
                });
                let rows = app.catalog_rows(&context);
                let pages = app.catalog_pages(&context, &rows);
                assert!(pages.len() > 1);
                let mut seen = Vec::new();
                for (page, shown) in pages.iter().enumerate() {
                    app.catalog_page = page;
                    let diagnostics = app
                        .catalogs_screen(&context)
                        .diagnostics(&metrics, &Chrome::measuring(true));
                    assert!(
                        diagnostics.issues.is_empty(),
                        "{text_scale:?}, failed={failed}, page={page}: {:?}",
                        diagnostics.issues
                    );
                    for &index in shown {
                        let action = action_id(&format!("catalog-{index}"));
                        let rect = diagnostics
                            .layout
                            .rect_of_action(action)
                            .expect("catalog has a visible touch target");
                        assert_eq!(
                            diagnostics
                                .layout
                                .hit_test(rect.x + rect.width / 2, rect.y + rect.height / 2),
                            Some(action)
                        );
                        seen.push(index);
                    }
                }
                assert_eq!(seen, (0..20).collect::<Vec<_>>());
            }
        }
    }

    #[test]
    fn catalog_page_turns_are_bounded_and_return_from_a_shelf_keeps_the_page() {
        use kobo_sdk::KoboApp;
        let mut context = AppRunner::new(Gutenbird::default()).context();
        let mut app = Gutenbird {
            catalogs: (0..20)
                .map(|index| {
                    Catalog::new(
                        format!("Library {index}"),
                        format!("https://library-{index}.example/catalog"),
                        true,
                    )
                })
                .collect(),
            ..Gutenbird::default()
        };
        let pages = app.catalog_pages(&context, &app.catalog_rows(&context));
        app.on_action(&mut context, action_id("catalogs-previous"));
        assert_eq!(app.catalog_page, 0);
        app.on_action(&mut context, action_id("catalogs-next"));
        assert_eq!(app.catalog_page, 1);
        let index = pages[1][0];
        app.on_action(&mut context, action_id(&format!("catalog-{index}")));
        assert_eq!(app.current, index);
        app.on_action(&mut context, kobo_sdk::ActionId::BACK);
        assert_eq!(app.view, View::Catalogs);
        assert_eq!(app.catalog_page, 1);
        for _ in 0..pages.len() + 3 {
            app.on_action(&mut context, action_id("catalogs-next"));
        }
        assert_eq!(app.catalog_page, pages.len() - 1);
        app.on_action(&mut context, action_id("catalogs-previous"));
        assert_eq!(app.catalog_page, pages.len() - 2);
    }

    #[test]
    fn stepping_back_from_a_saved_page_leaves_its_notice_behind() {
        let mut app = Gutenbird {
            stack: vec![StackEntry::fresh(Feed::default(), BASE.to_owned())],
            view: View::Shelf,
            ..Gutenbird::default()
        };
        let mut context = Context::default();
        app.restored = true;
        app.took_feed(
            &mut context,
            two_publication_feed_json().as_bytes(),
            FeedPurpose::Push { catalog: 0 },
            BASE.to_owned(),
        );
        assert_eq!(app.stack.len(), 2);
        assert!(app.stack.last().expect("the saved page").saved);
        assert!(says_saved(&app.shelf_screen(&context)));
        app.stack.pop();
        assert!(
            !says_saved(&app.shelf_screen(&context)),
            "a page fetched from the catalog was called a saved one"
        );
    }

    /// A shelf showing the saved copy of the catalog's first page, as it is
    /// left after opening Gutenbird with no connection.
    fn saved_shelf(context: &mut Context) -> Gutenbird {
        let mut app = Gutenbird {
            view: View::Shelf,
            ..Gutenbird::default()
        };
        app.restored = true;
        app.took_feed(
            context,
            two_publication_feed_json().as_bytes(),
            FeedPurpose::Root { catalog: 0 },
            BASE.to_owned(),
        );
        assert!(app.stack.last().expect("the saved page").saved);
        app
    }

    #[test]
    fn coming_back_to_a_saved_page_on_wifi_fetches_it_again_and_drops_the_notice() {
        use kobo_sdk::KoboApp as _;
        let mut context = Context::default();
        let mut app = saved_shelf(&mut context);
        app.on_foreground(&mut context);
        let (task, _) = app.task.clone().expect("the page is fetched again");
        assert!(app.reloading());
        // The saved page stays readable while it is fetched.
        let meanwhile = app.shelf_screen(&context);
        assert!(says_saved(&meanwhile));
        assert!(!format!("{meanwhile:?}").contains("Fetching the catalog"));

        app.on_task(
            &mut context,
            task,
            TaskOutcome::Completed(two_publication_feed_json().into_bytes()),
        );
        assert_eq!(app.stack.len(), 1);
        assert!(!app.stack[0].saved);
        assert!(!says_saved(&app.shelf_screen(&context)));
    }

    #[test]
    fn a_saved_page_that_still_cannot_be_fetched_stays_as_it_was() {
        use kobo_sdk::KoboApp as _;
        let mut context = Context::default();
        let mut app = saved_shelf(&mut context);
        app.on_foreground(&mut context);
        let (task, _) = app.task.clone().expect("the page is fetched again");
        app.on_task(
            &mut context,
            task,
            TaskOutcome::Failed(TaskError::Unreachable),
        );
        assert_eq!(app.stack.len(), 1);
        assert!(app.stack[0].saved);
        assert_eq!(app.problem, None);
        assert!(says_saved(&app.shelf_screen(&context)));
    }

    fn says_saved(screen: &kobo_sdk::Screen) -> bool {
        screen.nodes.iter().any(|node| {
            matches!(node, kobo_sdk::Node::Banner { text, .. } if text.contains("saved catalog page"))
        })
    }

    /// The same two-publication feed, as the OPDS 2.0 JSON body a real feed
    /// fetch would answer with -- used wherever a test needs to go through
    /// `kobo_opds::parse` rather than constructing a [`Feed`] by hand.
    fn two_publication_feed_json() -> String {
        r#"{
            "metadata": {"title": "Test Catalog"},
            "publications": [
                {
                    "metadata": {"title": "A Journey", "author": "Jules Verne"},
                    "links": [{"rel": "http://opds-spec.org/acquisition/open-access", "href": "https://example.org/journey.epub", "type": "application/epub+zip"}],
                    "images": [{"href": "https://example.org/covers/journey.jpg", "type": "image/jpeg"}]
                },
                {
                    "metadata": {"title": "A Bare Book"},
                    "links": [{"rel": "http://opds-spec.org/acquisition/open-access", "href": "https://example.org/bare.epub", "type": "application/epub+zip"}]
                }
            ]
        }"#
        .to_owned()
    }

    fn app_with_stack(feed: Feed) -> Gutenbird {
        Gutenbird {
            stack: vec![StackEntry::fresh(feed, BASE.to_owned())],
            ..Gutenbird::default()
        }
    }

    // -----------------------------------------------------------------
    // Gutenberg-style plain text cleanup
    // -----------------------------------------------------------------

    const RAW: &str = "\
The Project Gutenberg eBook of Pride and Prejudice\n\
\n\
This eBook is for the use of anyone anywhere in the United States and\n\
most other parts of the world at no cost and with almost no restrictions\n\
whatsoever.\n\
\n\
Title: Pride and Prejudice\n\
\n\
*** START OF THE PROJECT GUTENBERG EBOOK PRIDE AND PREJUDICE ***\n\
[Illustration:\n\
\n\
 GEORGE ALLEN                    PUBLISHER\n\
\n\
        156 CHARING CROSS ROAD LONDON\n\
                                            ]\n\
\n\
PRIDE.                    and PREJUDICE\n\
\n\
It is a truth universally acknowledged, that a single man in\n\
possession of a good fortune, must be in want of a wife. I, for my\n\
part, declare for_ Pride and Prejudice _unhesitatingly.\n\
\n\
*** END OF THE PROJECT GUTENBERG EBOOK PRIDE AND PREJUDICE ***\n\
\n\
Please read this before you distribute or use this work.\n";

    #[test]
    fn gutenbergs_typesetting_for_a_1971_terminal_is_undone() {
        let clean = readable(RAW);
        assert!(
            !clean.contains("almost no restrictions"),
            "the header survived: {clean}"
        );
        assert!(
            !clean.contains("before you distribute"),
            "the footer survived: {clean}"
        );
        assert!(!clean.contains("*** START"), "the marker is not prose");
        assert!(!clean.contains("*** END"));
        assert!(
            !clean.contains("GEORGE ALLEN") && !clean.contains("Illustration"),
            "the illustration survived: {clean}"
        );
        assert!(
            clean.contains("PRIDE. and PREJUDICE"),
            "the run was not collapsed: {clean}"
        );
        assert!(!clean.contains('_'), "markup is showing: {clean}");
        assert!(clean.contains("declare for Pride and Prejudice unhesitatingly."));
        assert!(clean.contains("a truth universally acknowledged"));
        assert!(clean.contains("\n\n"), "paragraphs were lost: {clean}");
    }

    #[test]
    fn a_file_that_follows_none_of_the_conventions_is_left_alone() {
        let plain = "Chapter One\n\nIt was a bright cold day in April.\n";
        assert_eq!(readable(plain), plain);
    }

    #[test]
    fn an_unclosed_caption_never_swallows_the_rest_of_the_book() {
        let truncated = "Chapter One\n\n[Illustration: the frontispiece\n";
        let clean = readable(truncated);
        assert!(clean.contains("Chapter One"), "{clean}");
    }

    // -----------------------------------------------------------------
    // The feed stack, navigation and entry documents
    // -----------------------------------------------------------------

    #[test]
    fn a_catalog_that_answers_a_navigation_feed_lists_rows_rather_than_an_empty_shelf() {
        let feed = Feed {
            title: Some("Browse".to_owned()),
            navigation: vec![navigation("Fiction", "https://example.org/fiction")],
            ..Feed::default()
        };
        let app = app_with_stack(feed);
        let text = screen_text(&app.shelf_screen(&Context::default()));
        assert!(text.iter().any(|line| line.contains("Fiction")), "{text:?}");
    }

    #[test]
    fn following_a_book_in_a_navigation_feed_opens_its_details_rather_than_another_list() {
        // The rule that makes Gutenberg work without a line of code about
        // Gutenberg: a `subsection` link is followed, the document behind it
        // holds one publication and no navigation, and that goes straight to
        // Details.
        let mut runner = AppRunner::new(app_with_stack(Feed {
            navigation: vec![navigation("Moby-Dick", "https://gutenberg.example/entry/1")],
            ..Feed::default()
        }));
        runner.action(action_id("nav-0"));
        let entry = r#"{
            "metadata": {"title": "Moby-Dick"},
            "publications": [{
                "metadata": {"title": "Moby-Dick"},
                "links": [{"rel": "http://opds-spec.org/acquisition/open-access", "href": "https://gutenberg.example/moby.epub", "type": "application/epub+zip"}]
            }]
        }"#;
        let task = runner
            .app_mut()
            .task
            .as_ref()
            .map(|(id, _)| *id)
            .expect("a fetch was started");
        runner.task_outcome(task, TaskOutcome::Completed(entry.as_bytes().to_vec()));
        assert_eq!(runner.app().view, View::Details);
        assert_eq!(
            runner.app().open.as_ref().map(|p| p.title.as_str()),
            Some("Moby-Dick")
        );
    }

    #[test]
    fn a_feed_holding_one_publication_and_no_navigation_is_taken_as_an_entry_document() {
        let feed = Feed {
            publications: vec![publication(
                "Solo",
                vec![epub_acquisition("https://x/solo.epub")],
            )],
            ..Feed::default()
        };
        assert!(Gutenbird::resolve_entry(&feed).is_some());
    }

    #[test]
    fn a_feed_with_navigation_and_one_publication_is_not_taken_as_an_entry_document() {
        let feed = Feed {
            navigation: vec![navigation("Elsewhere", "https://x/elsewhere")],
            publications: vec![publication(
                "Solo",
                vec![epub_acquisition("https://x/solo.epub")],
            )],
            ..Feed::default()
        };
        assert!(Gutenbird::resolve_entry(&feed).is_none());
    }

    #[test]
    fn same_title_does_not_hide_a_different_language_author_or_edition() {
        let mut first = publication(
            "Selected poems",
            vec![epub_acquisition("https://x/one.epub")],
        );
        first.language = Some("en".into());
        first.authors = vec!["First author".into()];
        let mut other = first.clone();
        other.language = Some("fr".into());
        let separate = |other| {
            Gutenbird::resolve_entry(&Feed {
                publications: vec![first.clone(), other],
                ..Feed::default()
            })
            .is_none()
        };
        assert!(separate(other));
        let mut other = first.clone();
        other.authors = vec!["Second author".into()];
        assert!(separate(other));
        let mut other = first.clone();
        other.publisher = Some("Another publisher".into());
        assert!(separate(other));
        let mut other = first.clone();
        other.issued = Some("2020".into());
        assert!(separate(other));
        let mut other = first.clone();
        other.language = None;
        assert!(separate(other));
    }

    #[test]
    fn three_editions_of_one_book_are_left_for_the_owner_to_choose() {
        // Only a pair that differs in its pictures is decided here. A third
        // edition is something this application cannot know the meaning of.
        let edition = |href: &str| publication("Emma", vec![sized_epub(href, 500_000)]);
        let feed = Feed {
            publications: vec![
                edition("https://gutenberg.example/1.noimages.epub"),
                edition("https://gutenberg.example/1.images.epub"),
                edition("https://gutenberg.example/1.images.epub3"),
            ],
            ..Feed::default()
        };
        assert!(Gutenbird::resolve_entry(&feed).is_none());
    }

    #[test]
    fn unnamed_editions_are_not_silently_discarded() {
        // Missing edition metadata does not prove two downloads are equal.
        let feed = Feed {
            publications: vec![
                publication(
                    "Emma",
                    vec![sized_epub("https://elsewhere.example/a.epub", 900_000)],
                ),
                publication(
                    "Emma",
                    vec![sized_epub("https://elsewhere.example/b.epub", 100_000)],
                ),
            ],
            ..Feed::default()
        };
        assert!(Gutenbird::resolve_entry(&feed).is_none());
    }

    #[test]
    fn a_group_that_says_where_it_lives_becomes_somewhere_to_go() {
        // Open Library's root carries its books this way. A group naming its
        // own collection is a place to go rather than a heading to print over
        // whichever few covers happened to be sent inline.
        let mut feed = Feed {
            groups: vec![kobo_opds::Group {
                title: "Trending Books".to_owned(),
                href: Some("https://catalog.example/trending".to_owned()),
                navigation: Vec::new(),
                publications: vec![publication(
                    "Roots",
                    vec![epub_acquisition("https://x/1.epub")],
                )],
            }],
            ..Feed::default()
        };
        super::fold_groups(&mut feed);
        assert_eq!(feed.navigation.len(), 1);
        assert_eq!(feed.navigation[0].title, "Trending Books");
        assert_eq!(feed.navigation[0].href, "https://catalog.example/trending");
        assert!(
            feed.publications.is_empty(),
            "the books were folded onto the shelf as well as linked"
        );
    }

    #[test]
    fn a_group_that_says_nowhere_gives_up_the_books_it_is_carrying() {
        // The alternative is discarding books the catalog took the trouble to
        // send, which is what drawing only the top level did.
        let mut feed = Feed {
            groups: vec![kobo_opds::Group {
                title: "Classic Books".to_owned(),
                href: None,
                navigation: Vec::new(),
                publications: vec![
                    publication("Emma", vec![epub_acquisition("https://x/1.epub")]),
                    publication("Persuasion", vec![epub_acquisition("https://x/2.epub")]),
                ],
            }],
            ..Feed::default()
        };
        super::fold_groups(&mut feed);
        assert_eq!(feed.publications.len(), 2);
        assert!(feed.navigation.is_empty());
    }

    #[test]
    fn a_catalogue_cannot_send_this_device_to_another_host() {
        let feed = Feed {
            links: vec![Link {
                rel: vec![Relation::Next],
                href: "https://elsewhere.example/page2".to_owned(),
                media_type: None,
                title: None,
            }],
            publications: vec![publication(
                "One",
                vec![epub_acquisition("https://x/1.epub")],
            )],
            ..Feed::default()
        };
        let entry = StackEntry::fresh(feed, "https://example.org/catalog".to_owned());
        assert!(entry.next.is_none(), "an off-site next was followed");
    }

    #[test]
    fn a_same_host_next_link_is_kept_and_followed() {
        let feed = Feed {
            links: vec![Link {
                rel: vec![Relation::Next],
                href: "https://example.org/page2".to_owned(),
                media_type: None,
                title: None,
            }],
            publications: vec![publication(
                "One",
                vec![epub_acquisition("https://x/1.epub")],
            )],
            ..Feed::default()
        };
        let entry = StackEntry::fresh(feed, "https://example.org/catalog".to_owned());
        assert_eq!(entry.next.as_deref(), Some("https://example.org/page2"));
    }

    // -----------------------------------------------------------------
    // Getting the book: format choice and the button it draws
    // -----------------------------------------------------------------

    #[test]
    fn an_epub_is_preferred_over_plain_text_when_a_catalog_offers_both() {
        let book = publication(
            "Two Editions",
            vec![
                text_acquisition("https://x/book.txt"),
                epub_acquisition("https://x/book.epub"),
            ],
        );
        assert_eq!(read_offer(&book), ReadOffer::Read);
        let chosen = book.best_acquisition().expect("a download");
        assert!(chosen.href.to_ascii_lowercase().ends_with(".epub"));
    }

    #[test]
    fn a_book_offered_only_for_sale_says_so_instead_of_offering_a_download_that_fails() {
        let book = publication(
            "For Sale",
            vec![acquisition(
                AcquisitionKind::Buy,
                "https://x/buy",
                "application/epub+zip",
            )],
        );
        match read_offer(&book) {
            ReadOffer::Unavailable(_) => {}
            other => panic!("expected Unavailable, got {other:?}"),
        }
        let app = Gutenbird {
            open: Some(book),
            ..Gutenbird::default()
        };
        let text = screen_text(&app.details_screen(&Context::default()));
        assert!(
            text.iter().any(|line| line.contains("Not available here")),
            "{text:?}"
        );
        assert!(!text.iter().any(|line| line == "Read"), "{text:?}");
    }

    #[test]
    fn a_sample_is_never_presented_as_the_whole_book() {
        let book = publication(
            "A Taste",
            vec![acquisition(
                AcquisitionKind::Sample,
                "https://x/sample.epub",
                "application/epub+zip",
            )],
        );
        assert_eq!(read_offer(&book), ReadOffer::Sample);
        let app = Gutenbird {
            open: Some(book),
            ..Gutenbird::default()
        };
        let text = screen_text(&app.details_screen(&Context::default()));
        assert!(text.iter().any(|line| line == "Read sample"), "{text:?}");
        assert!(!text.iter().any(|line| line == "Read"), "{text:?}");
    }

    #[test]
    fn an_entry_whose_links_are_all_unsafe_survives_with_nothing_to_read() {
        let book = publication("Nothing Safe", Vec::new());
        assert_eq!(read_offer(&book), ReadOffer::Nothing);
    }

    // -----------------------------------------------------------------
    // The EPUB path
    // -----------------------------------------------------------------

    #[test]
    fn an_epub_arrives_in_pieces_and_is_not_opened_until_the_last_one_lands() {
        let book = publication("Piecemeal", vec![epub_acquisition("https://x/book.epub")]);
        let mut runner = AppRunner::new(Gutenbird {
            open: Some(book),
            view: View::Details,
            task: Some((TaskId(1), Awaiting::Book)),
            download: Some(Download {
                url: "https://x/book.epub".to_owned(),
                kind: DownloadKind::Epub,
                bytes: Vec::new(),
                total: None,
            }),
            ..Gutenbird::default()
        });
        // A first, partial chunk beginning with the zip signature: not
        // enough to be a whole EPUB, and correctly not opened.
        runner.task_outcome(
            TaskId(1),
            TaskOutcome::Completed(b"PK\x03\x04not a whole book".to_vec()),
        );
        assert!(!runner.app().book.is_open(), "a partial EPUB was opened");
        assert!(!runner.app().complete);
    }

    #[test]
    fn a_download_that_does_not_begin_with_the_zip_signature_is_refused_rather_than_shown_as_a_book(
    ) {
        // Open Library publishes open-access links that answer 200 with an
        // HTML page. The status was fine; the bytes were not a book.
        let book = publication("Mislabelled", vec![epub_acquisition("https://x/book.epub")]);
        let mut runner = AppRunner::new(Gutenbird {
            open: Some(book),
            view: View::Details,
            task: Some((TaskId(1), Awaiting::Book)),
            download: Some(Download {
                url: "https://x/book.epub".to_owned(),
                kind: DownloadKind::Epub,
                bytes: Vec::new(),
                total: None,
            }),
            ..Gutenbird::default()
        });
        runner.task_outcome(
            TaskId(1),
            TaskOutcome::Completed(b"<html>not a book</html>".to_vec()),
        );
        assert_eq!(
            runner.app().failed.as_deref(),
            Some("This book did not arrive.")
        );
        assert!(!runner.app().book.is_open());
    }

    fn epub_bytes() -> Vec<u8> {
        kobo_doc::epub::write(
            "A Test Book",
            Some("Some Author"),
            &[kobo_doc::epub::Chapter {
                title: "Chapter One".to_owned(),
                body: "It begins.".to_owned(),
            }],
        )
        .expect("a small synthetic EPUB")
    }

    #[test]
    fn download_choices_exclude_unavailable_formats_and_page_without_losing_links() {
        let mut choices: Vec<_> = (0..5)
            .map(|index| epub_acquisition(&format!("https://x/{index}.epub")))
            .collect();
        choices[4].kind = AcquisitionKind::Sample;
        let mut unavailable = epub_acquisition("https://x/unavailable.epub");
        unavailable.available = false;
        choices.extend([
            unavailable,
            acquisition(
                AcquisitionKind::Buy,
                "https://x/buy.epub",
                "application/epub+zip",
            ),
            acquisition(
                AcquisitionKind::OpenAccess,
                "https://x/book.pdf",
                "application/pdf",
            ),
            sized_epub("https://x/huge.epub", super::MAX_BOOK_BYTES + 1),
        ]);
        let mut app = Gutenbird::default();
        app.open_publication(
            &mut Context::default(),
            publication("Format choices", choices),
        );
        assert_eq!(app.formats.len(), 5);
        let mut runner = AppRunner::new(app);
        runner.action(action_id("formats"));
        runner.action(action_id("formats-next"));
        runner.action(action_id("formats-next"));
        let last = kobo_sdk::options_pages(
            5,
            &runner.context().metrics(),
            runner.app().formats_have_summaries(),
        ) - 1;
        assert_eq!(
            runner.app().format_page,
            last.min(2),
            "paging went past the last page of downloads"
        );
        runner.action(action_id("format-4"));
        assert_eq!(
            read_offer(runner.app().open.as_ref().unwrap()),
            ReadOffer::Sample
        );
        assert_eq!(
            runner
                .app()
                .open
                .as_ref()
                .unwrap()
                .best_acquisition()
                .unwrap()
                .href,
            "https://x/4.epub"
        );
        runner.action(action_id("formats"));
        runner.action(kobo_sdk::ActionId::BACK);
        assert_eq!(runner.app().view, View::Details);
        assert_eq!(runner.app().formats.len(), 5);
    }

    #[test]
    fn the_downloads_are_one_answer_from_a_list_with_the_one_that_would_be_read_marked() {
        for text_scale in TextScale::STEPS {
            let metrics = DisplayMetrics {
                text_scale,
                ..CLARA_BW_METRICS
            };
            let epub = epub_acquisition("https://x/book.epub");
            let text = text_acquisition("https://x/book.txt");
            let mut app = Gutenbird::default();
            app.open_publication(
                &mut Context::default(),
                publication("A Test Book", vec![epub, text]),
            );
            let mut runner = AppRunner::with_metrics(app, metrics);
            runner.action(action_id("formats"));
            let screen = runner.app().formats_screen();
            let Some(kobo_ui::Node::Options {
                options, selected, ..
            }) = screen
                .nodes
                .iter()
                .find(|node| matches!(node, kobo_ui::Node::Options { .. }))
            else {
                panic!("the downloads are not an option list");
            };
            assert_eq!(options.len(), 2);
            assert_eq!(
                *selected,
                Some(0),
                "the download that would be read is not marked"
            );
            assert!(
                options
                    .iter()
                    .all(|option| !option.label.contains("Selected")),
                "the mark is still written into a label"
            );
            let errors = screen
                .diagnostics(&runner.context().metrics(), &Chrome::with_back(true))
                .issues
                .into_iter()
                .filter(|issue| issue.severity == DiagnosticSeverity::Error)
                .collect::<Vec<_>>();
            assert!(errors.is_empty(), "{text_scale:?}: {errors:?}");
        }
    }

    #[test]
    fn choosing_a_format_uses_its_own_download_and_saved_position() {
        let epub = epub_acquisition("https://x/book.epub");
        let text = text_acquisition("https://x/book.txt");
        let book = publication("A Test Book", vec![epub, text]);
        let epub_keys = book_keys(&book).unwrap();
        let mut app = Gutenbird::default();
        app.open_publication(&mut Context::default(), book);
        let mut runner = AppRunner::new(app);
        runner.action(action_id("formats"));
        assert_eq!(runner.app().view, View::Formats);
        let screen = runner.app().formats_screen();
        let context = Context::default();
        assert!(!screen
            .diagnostics(&context.metrics(), &Chrome::with_back(true))
            .issues
            .iter()
            .any(|issue| issue.severity == DiagnosticSeverity::Error));
        if let Ok(directory) = std::env::var("KOBO_QUALITY_CAPTURE_DIR") {
            kobo_text::install(CLARA_BW_METRICS).unwrap();
            let screen = runner.app().formats_screen();
            let metrics = context.metrics();
            let mut surface = kobo_ui::Surface::new(
                usize::try_from(metrics.width).unwrap(),
                usize::try_from(metrics.height).unwrap(),
            );
            kobo_ui::render(&screen, &mut surface, None);
            let png = kobo_image::encode_png_grey(
                u32::try_from(metrics.width).unwrap(),
                u32::try_from(metrics.height).unwrap(),
                &surface.pixels,
            )
            .unwrap();
            std::fs::create_dir_all(&directory).unwrap();
            std::fs::write(
                std::path::Path::new(&directory).join("download-choices.png"),
                png,
            )
            .unwrap();
        }
        let commands = runner.action(action_id("format-1"));
        assert_eq!(runner.app().view, View::Details);
        let text_keys = runner.app().open_keys().unwrap();
        assert_ne!(epub_keys, text_keys);
        assert!(commands.iter().any(|command| matches!(command,
            Command::Store(StoreRequest::Load { key }) if *key == text_keys.1)));
        assert_eq!(runner.app().formats.len(), 2);
        let commands = runner.action(action_id("read"));
        assert!(commands.iter().any(|command| matches!(command,
            Command::Spawn { work: Task::Fetch { url, offset: 0, .. }, .. } if url == "https://x/book.txt")));
        assert_eq!(
            runner.app().download.as_ref().unwrap().kind,
            super::DownloadKind::Text
        );
        // The picker cannot replace an in-flight download.
        runner.action(action_id("formats"));
        assert_eq!(runner.app().view, View::Details);
        runner.app_mut().task = None;
        runner.app_mut().stored.insert(epub_keys.0.clone(), 4096);
        runner.action(action_id("formats"));
        runner.action(action_id("format-0"));
        assert_eq!(runner.app().open_keys().unwrap(), epub_keys);
        assert!(runner.app().download.is_none());
        let commands = runner.action(action_id("read"));
        assert!(!commands
            .iter()
            .any(|command| matches!(command, Command::Spawn { .. })));
        assert!(commands.iter().any(|command| matches!(command,
            Command::Store(StoreRequest::ShelfRead { name, .. }) if *name == epub_keys.0)));
    }

    #[test]
    fn a_whole_epub_is_opened_once_the_last_chunk_lands() {
        let book = publication("Whole", vec![epub_acquisition("https://x/book.epub")]);
        let mut runner = AppRunner::new(Gutenbird {
            open: Some(book),
            view: View::Details,
            task: Some((TaskId(1), Awaiting::Book)),
            download: Some(Download {
                url: "https://x/book.epub".to_owned(),
                kind: DownloadKind::Epub,
                bytes: Vec::new(),
                total: None,
            }),
            ..Gutenbird::default()
        });
        let bytes = epub_bytes();
        assert!(
            bytes.len() < super::CHUNK_BYTES as usize,
            "fixture too big for one chunk"
        );
        runner.task_outcome(TaskId(1), TaskOutcome::Completed(bytes));
        assert!(
            runner.app().book.is_open(),
            "the finished EPUB was not opened"
        );
        assert_eq!(runner.app().view, View::Reading);
    }

    #[test]
    fn an_epub_already_on_the_shelf_is_read_from_it_rather_than_downloaded_again() {
        let book = publication("Kept", vec![epub_acquisition("https://x/kept.epub")]);
        let (blob, _) = book_keys(&book).expect("keys");
        let mut runner = AppRunner::new(Gutenbird {
            open: Some(book),
            stored: [(blob.clone(), 4096)].into_iter().collect(),
            ..Gutenbird::default()
        });
        let commands = runner.action(action_id("read"));
        assert!(
            !commands
                .iter()
                .any(|command| matches!(command, Command::Spawn { .. })),
            "a book already on the device was fetched again"
        );
        assert!(
            commands.iter().any(|command| matches!(
                command,
                Command::Store(StoreRequest::ShelfRead { name, .. }) if *name == blob
            )),
            "the copy on the device was not read"
        );
    }

    #[test]
    fn an_epub_that_will_not_parse_is_thrown_away_rather_than_kept_forever() {
        let book = publication("Corrupt", vec![epub_acquisition("https://x/corrupt.epub")]);
        let (blob, _) = book_keys(&book).expect("keys");
        let mut runner = AppRunner::new(Gutenbird {
            open: Some(book),
            stored: [(blob.clone(), 4096)].into_iter().collect(),
            ..Gutenbird::default()
        });
        runner.action(action_id("read"));
        let mut bytes = b"PK\x03\x04".to_vec();
        bytes.extend_from_slice(&[0u8; 32]); // a zip header with nothing usable behind it
        let commands = runner.store_result(StoreResult::ShelfRead {
            name: blob.clone(),
            offset: 0,
            bytes: bytes.clone(),
            size: u32::try_from(bytes.len()).unwrap(),
        });
        assert!(
            commands.iter().any(|command| matches!(
                command,
                Command::Store(StoreRequest::ShelfRemove { name }) if *name == blob
            )),
            "a book that will not parse was kept forever: {commands:?}"
        );
        assert!(!runner.app().stored.contains_key(&blob));
    }

    // -----------------------------------------------------------------
    // Covers
    // -----------------------------------------------------------------

    #[test]
    fn a_cover_is_looked_for_on_the_device_before_it_is_asked_for_over_the_radio() {
        let mut runner = AppRunner::new(Gutenbird {
            task: Some((
                TaskId(9),
                Awaiting::Feed(FeedPurpose::Root { catalog: 0 }, BASE.to_owned()),
            )),
            ..Gutenbird::default()
        });
        let commands = runner.task_outcome(
            TaskId(9),
            TaskOutcome::Completed(two_publication_feed_json().into_bytes()),
        );
        assert!(
            commands.iter().any(|command| matches!(
                command,
                Command::Store(StoreRequest::Load { key }) if *key == first_cover_key()
            )),
            "the device was never asked whether it already had the cover"
        );
        assert!(
            !commands
                .iter()
                .any(|command| matches!(command, Command::Spawn { .. })),
            "the radio was used before the card had answered"
        );
    }

    #[test]
    fn a_cover_the_device_already_has_is_never_fetched() {
        let mut runner = shelved();
        let commands = runner.store_result(StoreResult::Loaded {
            key: first_cover_key(),
            value: Some(LARGE_PIXEL.to_vec()),
        });
        assert!(
            !commands
                .iter()
                .any(|command| matches!(command, Command::Spawn { .. })),
            "a cover already on the device was fetched anyway"
        );
    }

    #[test]
    fn a_cover_the_device_does_not_have_is_fetched_once_every_lookup_has_answered() {
        let mut runner = shelved();
        let commands = runner.store_result(StoreResult::Loaded {
            key: first_cover_key(),
            value: None,
        });
        assert!(
            commands
                .iter()
                .any(|command| matches!(command, Command::Spawn { .. })),
            "a cover the device did not have was never fetched"
        );
    }

    #[test]
    fn a_cached_cover_that_will_not_decode_is_thrown_away_rather_than_kept_forever() {
        let mut runner = shelved();
        let commands = runner.store_result(StoreResult::Loaded {
            key: first_cover_key(),
            value: Some(b"404 Not Found".to_vec()),
        });
        assert!(
            commands.iter().any(|command| matches!(
                command,
                Command::Store(StoreRequest::Forget { key }) if *key == first_cover_key()
            )),
            "a cached value that is not a picture was kept"
        );
        assert!(
            commands
                .iter()
                .any(|command| matches!(command, Command::Spawn { .. })),
            "nothing was fetched to replace it"
        );
    }

    #[test]
    fn a_cover_off_the_radio_is_kept_for_next_time() {
        let mut runner = shelved();
        let _ignored = runner.store_result(StoreResult::Loaded {
            key: first_cover_key(),
            value: None,
        });
        let task = runner
            .app_mut()
            .covers
            .first()
            .map(|(task, _, _)| *task)
            .expect("a cover fetch in flight");
        let commands = runner.task_outcome(task, TaskOutcome::Completed(LARGE_PIXEL.to_vec()));
        assert!(
            commands.iter().any(|command| matches!(
                command,
                Command::Store(StoreRequest::Save { key, .. }) if *key == first_cover_key()
            )),
            "a cover that came off the radio was not kept"
        );
    }

    #[test]
    fn failed_cover_downloads_leave_a_lettered_cover() {
        let mut book = publication("Selected Poems", vec![]);
        book.authors = vec!["A. Writer".into()];
        book.images = vec![cover_url("https://x/cover.png")];
        let mut app = app_with_stack(Feed {
            publications: vec![book],
            ..Feed::default()
        });
        app.covers = vec![(TaskId(17), 0, COVER_TRIES - 1)];
        let mut runner = AppRunner::new(app);
        let commands = runner.task_outcome(TaskId(17), TaskOutcome::Failed(TaskError::Unreachable));
        assert!(runner.app().stack[0].covers[0].is_some());
        assert!(runner.app().wanted.is_empty());
        assert!(commands
            .iter()
            .any(|command| matches!(command, Command::PutPicture { .. })));
        if let Ok(directory) = std::env::var("KOBO_QUALITY_CAPTURE_DIR") {
            struct CapturedPictures<'a>(&'a [Command]);
            impl kobo_ui::Pictures for CapturedPictures<'_> {
                fn get(&self, wanted: PictureHandle) -> Option<kobo_ui::PicturePixels<'_>> {
                    self.0.iter().find_map(|command| match command {
                        Command::PutPicture {
                            handle,
                            width,
                            height,
                            pixels,
                            ..
                        } if *handle == wanted => Some(kobo_ui::PicturePixels {
                            width: *width,
                            height: *height,
                            grey: pixels,
                            colour: None,
                        }),
                        _ => None,
                    })
                }
            }
            kobo_text::install(CLARA_BW_METRICS).unwrap();
            let context = Context::default();
            let metrics = context.metrics();
            let screen = runner.app().shelf_screen(&context);
            assert!(!screen
                .diagnostics(&metrics, &Chrome::with_back(true))
                .issues
                .iter()
                .any(|issue| issue.severity == DiagnosticSeverity::Error));
            let mut surface = kobo_ui::Surface::new(
                usize::try_from(metrics.width).unwrap(),
                usize::try_from(metrics.height).unwrap(),
            );
            kobo_ui::render_all(
                &screen,
                &metrics,
                &Chrome::with_back(true),
                &CapturedPictures(&commands),
                &mut surface,
                None,
            );
            let png = kobo_image::encode_png_grey(
                u32::try_from(metrics.width).unwrap(),
                u32::try_from(metrics.height).unwrap(),
                &surface.pixels,
            )
            .unwrap();
            std::fs::create_dir_all(&directory).unwrap();
            std::fs::write(
                std::path::Path::new(&directory).join("failed-cover.png"),
                png,
            )
            .unwrap();
        }
    }

    #[test]
    fn multiple_editions_can_share_a_navigation_cover_without_selecting_an_edition() {
        let bytes =
            include_bytes!("../../../crates/kobo-opds/tests/fixtures/gutenberg/entry-564.xml");
        let mut feed =
            kobo_opds::parse(bytes, "https://www.gutenberg.org/ebooks/564.opds").unwrap();
        assert!(Gutenbird::resolve_entry(&feed).is_some());
        assert!(Gutenbird::entry_cover(&feed).is_some());
        let mut app = Gutenbird::default();
        app.took_hydration(
            &mut Context::default(),
            bytes,
            "https://www.gutenberg.org/ebooks/564.opds",
        );
        assert!(app
            .filling
            .iter()
            .any(|(_, stage)| matches!(stage, FillStage::Picture { .. })));
        feed.publications[1].images = vec![cover_url("https://x/different.png")];
        assert!(Gutenbird::entry_cover(&feed).is_none());
        feed.publications[1].images = feed.publications[0].images.clone();
        feed.publications[1].title = "Another book".into();
        assert!(Gutenbird::entry_cover(&feed).is_none());
    }

    #[test]
    fn a_cover_that_did_not_arrive_is_asked_for_again_but_not_forever() {
        let mut app = Gutenbird::default();
        app.retry_cover(4, 0);
        assert_eq!(app.wanted, vec![(4, 1)]);
        app.wanted = vec![(7, 0)];
        app.retry_cover(4, 1);
        assert_eq!(app.wanted, vec![(4, 2), (7, 0)]);
        let mut app = Gutenbird::default();
        app.retry_cover(4, COVER_TRIES - 1);
        assert!(app.wanted.is_empty());
    }

    fn lettered(context: &Context, title: &str, author: Option<&str>) -> bool {
        context.commands().iter().any(|command| {
            matches!(command,
                Command::PutPicture { width, height, pixels, .. }
                    if *pixels == kobo_sdk::typographic_cover(title, author, *width, *height))
        })
    }

    #[test]
    fn details_pad_the_cover_without_losing_its_colour() {
        let png = kobo_image::encode_png_rgb(96, 96, &[196, 48, 26].repeat(96 * 96)).unwrap();
        for colour in [false, true] {
            let mut runner = AppRunner::new(Gutenbird::default()).showing_colour(colour);
            let mut context = runner.context();
            assert!(runner.app_mut().took_open_cover(&mut context, &png));
            let Command::PutPicture {
                width,
                height,
                pixels,
                ..
            } = &context.commands()[0]
            else {
                panic!("missing cover")
            };
            assert_eq!((*width, *height), super::OPEN_COVER_PX);
            assert_eq!(
                pixels.len(),
                (*width * *height) as usize * if colour { 3 } else { 1 }
            );
            assert_eq!(pixels[0], 255);
            if colour {
                let centre = (height / 2 * width + width / 2) as usize * 3;
                assert_eq!(&pixels[centre..centre + 3], &[196, 48, 26]);
            }
        }
    }

    #[test]
    fn a_book_with_no_picture_has_its_cover_set_in_type() {
        let book = publication("Plain Book", vec![epub_acquisition("https://x/1.epub")]);
        let mut app = app_with_stack(Feed::default());
        let mut context = Context::default();
        app.open_publication(&mut context, book);
        assert!(app.open_cover.is_some(), "the page has a cover");
        assert!(lettered(&context, "Plain Book", Some("Some Author")));
    }

    #[test]
    fn a_book_whose_picture_is_on_its_way_shows_its_title_in_the_meantime() {
        let mut book = publication("Slow Cover", vec![epub_acquisition("https://x/1.epub")]);
        book.images = vec![cover_url("https://x/cover.jpg")];
        let mut app = app_with_stack(Feed::default());
        let mut context = Context::default();
        app.open_publication(&mut context, book);
        assert!(app.open_cover_task.is_some(), "the picture was asked for");
        assert!(lettered(&context, "Slow Cover", Some("Some Author")));
    }

    #[test]
    fn navigation_tiles_are_set_in_type_until_their_pictures_arrive() {
        let mut first = navigation("Pride and Prejudice", "https://x/1");
        first.summary = Some("Jane Austen".to_owned());
        let mut app = app_with_stack(Feed {
            navigation: vec![first, navigation("Dracula", "https://x/2")],
            ..Feed::default()
        });
        let mut context = Context::default();
        app.want_covers(&mut context);
        assert_eq!(app.nav_letters.len(), 2);
        assert!(lettered(
            &context,
            "Pride and Prejudice",
            Some("Jane Austen")
        ));
        assert!(lettered(&context, "Dracula", None));
        let grid = Gutenbird::navigation_grid(
            &app.stack[0],
            &app.nav_letters,
            kobo_sdk::ScreenBuilder::new("grid"),
        )
        .build();
        let pictured = grid.nodes.iter().any(|node| match node {
            kobo_sdk::Node::TileGrid { tiles, .. } => {
                tiles.iter().all(|tile| tile.picture.is_some())
            }
            _ => false,
        });
        assert!(pictured, "every tile has a cover");
    }

    #[test]
    fn a_data_uri_thumbnail_is_decoded_rather_than_fetched() {
        let mut book = publication("Inline Cover", vec![epub_acquisition("https://x/1.epub")]);
        book.images = vec![cover_inline(LARGE_PIXEL.to_vec())];
        let mut app = app_with_stack(Feed {
            publications: vec![book],
            ..Feed::default()
        });
        let mut context = Context::default();
        app.want_covers(&mut context);
        let commands = context.take_commands();
        assert!(
            !commands
                .iter()
                .any(|command| matches!(command, Command::Spawn { .. })),
            "an inline cover was fetched over the radio: {commands:?}"
        );
        assert!(
            app.stack[0].covers[0].is_some(),
            "the inline cover was never decoded"
        );
    }

    #[test]
    fn an_icon_too_small_to_be_a_cover_is_not_enlarged_into_one() {
        // A tiny picture the decoder still accepts. Gutenberg's own
        // navigation icons are 22x22; this fixture is 1x1, well under
        // `MIN_COVER_PX` either way.
        let mut book = publication("Tiny Icon", vec![epub_acquisition("https://x/1.epub")]);
        book.images = vec![cover_inline(PIXEL.to_vec())];
        let mut app = app_with_stack(Feed {
            publications: vec![book],
            ..Feed::default()
        });
        let mut context = Context::default();
        app.want_covers(&mut context);
        assert!(
            app.stack[0].covers[0].is_some(),
            "a tiny icon should leave a lettered fallback"
        );
        assert!(context.commands().iter().any(|command| matches!(command,
            Command::PutPicture { width, height, pixels, .. }
                if *pixels == kobo_sdk::typographic_cover("Tiny Icon", Some("Some Author"), *width, *height))));
    }

    #[test]
    fn covers_are_filled_in_only_for_the_shelf_page_being_looked_at() {
        let publications: Vec<Publication> = (0..8)
            .map(|index| {
                let mut book = publication(
                    &format!("Book {index}"),
                    vec![epub_acquisition(&format!("https://x/{index}.epub"))],
                );
                book.images = vec![cover_url(&format!("https://x/covers/{index}.jpg"))];
                book
            })
            .collect();
        let mut app = app_with_stack(Feed {
            publications,
            ..Feed::default()
        });
        let mut context = Context::default();
        app.want_covers(&mut context);
        // Only the first SHELF_PAGE (six) covers are looked up; the two on
        // the next page are left alone until the reader turns to them.
        assert_eq!(app.looking.len(), super::SHELF_PAGE);
    }

    // -----------------------------------------------------------------
    // Search
    // -----------------------------------------------------------------

    #[test]
    fn a_catalog_with_no_search_template_offers_no_keyboard() {
        let mut app = Gutenbird::default();
        app.catalogs[0].search = SearchState::None;
        app.view = View::Search;
        let text = screen_text(&app.search_screen());
        assert!(
            text.iter().any(|line| line.contains("no search")),
            "{text:?}"
        );
    }

    #[test]
    fn a_search_term_cannot_add_parameters_of_its_own_to_the_url() {
        let way = SearchWay::Direct(search_link("https://example.org/search{?query}"));
        assert_eq!(
            way.expand("dickens&sort=popular").as_deref(),
            Some("https://example.org/search?query=dickens%26sort%3Dpopular")
        );
    }

    fn known_search(catalog: &mut Catalog, href: &str) {
        catalog.search = SearchState::Known(SearchWay::Direct(search_link(href)));
    }

    #[test]
    fn typing_a_search_asks_the_catalogue_for_exactly_what_was_typed() {
        let mut app = Gutenbird::default();
        known_search(&mut app.catalogs[0], "https://example.org/search{?query}");
        let mut runner = AppRunner::new(app);
        runner.action(action_id("search"));
        runner.action(action_id("query"));
        let commands = runner.type_text("paw");
        let asked = commands.iter().find_map(|command| match command {
            Command::Spawn { work, .. } => Some(work.clone()),
            _ => None,
        });
        let Some(Task::Fetch { url, .. }) = asked else {
            panic!("no request was made");
        };
        assert!(url.ends_with("?query=paw"), "asked for {url}");
    }

    #[test]
    fn a_search_is_remembered_so_it_need_not_be_typed_twice() {
        let mut app = Gutenbird::default();
        known_search(&mut app.catalogs[0], "https://example.org/search{?query}");
        let mut runner = AppRunner::new(app);
        runner.action(action_id("search"));
        runner.action(action_id("query"));
        runner.type_text("paw");
        assert_eq!(runner.app().catalogs[0].recent, vec!["paw".to_owned()]);
    }

    #[test]
    fn the_search_field_is_typed_on_the_readers_keyboard_and_reopens_on_the_last_search() {
        let mut app = Gutenbird::default();
        known_search(&mut app.catalogs[0], "https://example.org/search{?query}");
        let mut runner = AppRunner::new(app);
        runner.action(action_id("search"));
        assert!(
            !runner.app().search_entry.is_open(),
            "the keyboard covered the recent searches before anything was tapped"
        );
        let opened = runner.action(action_id("query"));
        assert!(
            kobo_sdk::keyboard::testing::asked(&opened).is_some(),
            "tapping the field did not ask the reader for its keyboard"
        );
        runner.type_text("paw");
        runner.action(kobo_sdk::ActionId::BACK);
        runner.action(action_id("search"));
        let reopened = runner.action(action_id("query"));
        let Some(kobo_sdk::DeviceRequest::TypeText { initial, .. }) =
            kobo_sdk::keyboard::testing::asked(&reopened)
        else {
            panic!("the field did not open again");
        };
        assert_eq!(initial, "paw");
    }

    #[test]
    fn searching_every_catalog_is_a_switch_that_says_where_the_next_search_goes() {
        let mut app = Gutenbird::default();
        known_search(&mut app.catalogs[0], "https://example.org/search{?query}");
        app.view = View::Search;
        let switch = |app: &Gutenbird| {
            app.search_screen()
                .nodes
                .iter()
                .find_map(|node| match node {
                    kobo_ui::Node::Toggle { on, summary, .. } => Some((*on, summary.clone())),
                    _ => None,
                })
                .expect("no switch on the search screen")
        };
        assert_eq!(switch(&app), (false, "Only this catalog".to_owned()));
        let mut runner = AppRunner::new(app);
        runner.action(action_id("search-all"));
        assert_eq!(
            switch(runner.app()),
            (true, "Every catalog in the list".to_owned())
        );
    }

    #[test]
    fn a_recent_search_belongs_to_the_catalog_it_was_typed_into() {
        let mut app = Gutenbird::default();
        known_search(&mut app.catalogs[0], "https://a.example/search{?query}");
        known_search(&mut app.catalogs[1], "https://b.example/search{?query}");
        let mut context = Context::default();
        app.push_recent(0, "dickens");
        let _ = &mut context;
        assert_eq!(app.catalogs[0].recent, vec!["dickens".to_owned()]);
        assert!(
            app.catalogs[1].recent.is_empty(),
            "a search leaked into another catalog"
        );
    }

    #[test]
    fn a_search_template_is_discovered_once_and_reused_rather_than_refetched() {
        let mut runner = AppRunner::new(Gutenbird::default());
        let commands = {
            let app = runner.app_mut();
            let mut context = Context::default();
            app.begin_search(&mut context, 0, "first".to_owned(), false);
            context.take_commands()
        };
        let root_fetch = commands.iter().any(|command| matches!(
            command,
            Command::Spawn { work: Task::Fetch { url, .. }, .. } if *url == runner.app().catalogs[0].root
        ));
        assert!(
            root_fetch,
            "the first search did not have to discover the catalog's search link"
        );
        assert!(runner.app().task.is_some());

        // Answer the root with a feed carrying a direct search link.
        let task = runner.app().task.as_ref().map(|(id, _)| *id).unwrap();
        let root_body = r#"{"metadata": {"title": "T"}, "links": [{"rel": "search", "href": "https://example.org/search{?query}", "type": "application/opds+json", "templated": true}]}"#.to_string();
        runner.task_outcome(task, TaskOutcome::Completed(root_body.into_bytes()));
        assert!(matches!(
            runner.app().catalogs[0].search,
            SearchState::Known(_)
        ));

        // A second search against the same catalog goes straight to the
        // search URL -- no second fetch of the root.
        let task = runner.app().task.as_ref().map(|(id, _)| *id).unwrap();
        runner.task_outcome(
            task,
            TaskOutcome::Completed(b"{\"publications\":[]}".to_vec()),
        );
        let commands = {
            let app = runner.app_mut();
            let mut context = Context::default();
            app.begin_search(&mut context, 0, "second".to_owned(), false);
            context.take_commands()
        };
        let asked = commands.iter().find_map(|command| match command {
            Command::Spawn {
                work: Task::Fetch { url, .. },
                ..
            } => Some(url.clone()),
            _ => None,
        });
        assert_eq!(
            asked.as_deref(),
            Some("https://example.org/search?query=second")
        );
    }

    #[test]
    fn a_built_in_catalog_whose_search_description_is_gone_searches_where_it_is_known_to() {
        let mut runner = AppRunner::new(Gutenbird::default());
        assert_eq!(runner.app().catalogs[0].name, "Project Gutenberg");
        {
            let app = runner.app_mut();
            let mut context = Context::default();
            app.begin_search(&mut context, 0, "austen".to_owned(), false);
        }
        let fetched = |commands: &[Command]| {
            commands.iter().find_map(|command| match command {
                Command::Spawn {
                    work: Task::Fetch { url, .. },
                    ..
                } => Some(url.clone()),
                _ => None,
            })
        };
        let task = runner.app().task.as_ref().map(|(id, _)| *id).unwrap();
        let root = br#"<?xml version="1.0" encoding="UTF-8"?>
            <feed xmlns="http://www.w3.org/2005/Atom">
              <id>https://www.gutenberg.org/ebooks.opds/</id>
              <title>Project Gutenberg</title>
              <updated>2026-12-05T00:00:00Z</updated>
              <link rel="search" type="application/opensearchdescription+xml"
                    href="https://www.gutenberg.org/catalog/osd-books.xml"/>
            </feed>"#;
        let commands = runner.task_outcome(task, TaskOutcome::Completed(root.to_vec()));
        assert_eq!(
            fetched(&commands).as_deref(),
            Some("https://www.gutenberg.org/catalog/osd-books.xml")
        );

        let task = runner.app().task.as_ref().map(|(id, _)| *id).unwrap();
        let commands = runner.task_outcome(task, TaskOutcome::Failed(TaskError::NotFound));
        assert_eq!(
            fetched(&commands).as_deref(),
            Some("https://www.gutenberg.org/ebooks/search.opds/?query=austen")
        );
        assert!(runner.app().problem.is_none(), "{:?}", runner.app().problem);
    }

    #[test]
    fn a_catalog_the_reader_added_has_no_search_to_fall_back_on() {
        let added = Catalog::new("Mine", "https://example.org/opds", true);
        assert_eq!(added.known_search(), None);
    }

    #[test]
    fn an_opensearch_description_yields_the_atom_url_rather_than_the_html_one() {
        let description = br#"<?xml version="1.0"?>
            <OpenSearchDescription xmlns="http://a9.com/-/spec/opensearch/1.1/">
              <Url type="text/html" template="https://example.org/search.html?q={searchTerms}"/>
              <Url type="application/atom+xml" template="https://example.org/search.atom?q={searchTerms}"/>
            </OpenSearchDescription>"#;
        let template =
            kobo_opds::parse_opensearch(description, "https://example.org/opensearch.xml")
                .expect("a template");
        assert_eq!(
            template.expand("dickens"),
            "https://example.org/search.atom?q=dickens"
        );
    }

    #[test]
    fn an_http_search_template_is_upgraded_to_https_rather_than_refused() {
        let description = br#"<?xml version="1.0"?>
            <OpenSearchDescription xmlns="http://a9.com/-/spec/opensearch/1.1/">
              <Url type="application/atom+xml" template="http://example.org/search?q={searchTerms}"/>
            </OpenSearchDescription>"#;
        let template =
            kobo_opds::parse_opensearch(description, "https://example.org/opensearch.xml")
                .expect("a template");
        assert!(
            template.expand("x").starts_with("https://"),
            "{}",
            template.expand("x")
        );
    }

    #[test]
    fn a_search_template_on_another_host_is_followed_but_a_paging_link_on_another_host_is_not() {
        let way = SearchWay::Direct(search_link("https://m.example.org/search{?query}"));
        assert_eq!(
            way.expand("x").as_deref(),
            Some("https://m.example.org/search?query=x")
        );

        let feed = Feed {
            links: vec![Link {
                rel: vec![Relation::Next],
                href: "https://m.example.org/page2".to_owned(),
                media_type: None,
                title: None,
            }],
            publications: vec![publication(
                "One",
                vec![epub_acquisition("https://x/1.epub")],
            )],
            ..Feed::default()
        };
        let entry = StackEntry::fresh(feed, "https://example.org/catalog".to_owned());
        assert!(
            entry.next.is_none(),
            "paging followed a host the reader never asked for"
        );
    }

    #[test]
    fn every_catalog_keeps_links_and_direct_books_on_reachable_pages() {
        let mut app = app_with_stack(Feed::default());
        let mut context = Context::default();
        for (catalog, answer) in [
            (
                0,
                r#"{"publications":[{"metadata":{"title":"Emma"},"links":[{"rel":"http://opds-spec.org/acquisition/open-access","href":"https://a.example/1.epub","type":"application/epub+zip"}]}]}"#,
            ),
            (
                1,
                r#"{"navigation":[{"title":"Jane Austen","href":"https://b.example/2"}]}"#,
            ),
        ] {
            app.took_feed(
                &mut context,
                answer.as_bytes(),
                super::FeedPurpose::Federated { catalog },
                BASE.to_owned(),
            );
        }
        let shelf = app.stack.last().unwrap();
        assert_eq!(super::shelf_pages(shelf), 2);
        assert_eq!(shelf.navigation_sources, [1]);
        assert!(screen_text(&app.shelf_screen(&context))
            .join(" ")
            .contains("Jane Austen"));
        app.stack.last_mut().unwrap().page = 1;
        assert!(screen_text(&app.shelf_screen(&context))
            .join(" ")
            .contains("Emma"));
    }

    #[test]
    fn searching_every_catalog_appends_each_answer_as_it_arrives_rather_than_waiting_for_all_of_them(
    ) {
        let mut app = Gutenbird::default();
        known_search(&mut app.catalogs[0], "https://a.example/search{?query}");
        known_search(&mut app.catalogs[1], "https://b.example/search{?query}");
        app.search_all = true;
        app.view = View::Search;
        let mut runner = AppRunner::new(app);
        runner.action(action_id("search"));
        runner.action(action_id("query"));
        runner.type_text("paw");
        assert!(runner.app().federating, "a federated search did not start");
        assert_eq!(
            runner.app().all_queue.len(),
            runner.app().catalogs.len() - 1
        );

        let task = runner
            .app()
            .task
            .as_ref()
            .map(|(id, _)| *id)
            .expect("the first catalog was asked");
        let answer = r#"{"publications": [{"metadata": {"title": "From A"}, "links": [{"rel": "http://opds-spec.org/acquisition/open-access", "href": "https://a.example/1.epub", "type": "application/epub+zip"}]}]}"#;
        runner.task_outcome(task, TaskOutcome::Completed(answer.as_bytes().to_vec()));

        // The first catalog's book is on the shelf while the second is still
        // being asked.
        assert_eq!(
            runner.app().stack.last().unwrap().feed.publications.len(),
            1
        );
        assert!(
            runner.app().task.is_some(),
            "the second catalog was not asked yet"
        );
        let shelf = runner.app().shelf_screen(&Context::default());
        assert!(screen_text(&shelf).join(" ").contains("From A"));
        let late = runner.app().task.as_ref().unwrap().0;
        runner.action(action_id("book-0"));
        assert_eq!(runner.app().view, View::Details);
        assert!(!runner.app().federating);
        assert!(runner.app().task.is_none());
        runner.task_outcome(late, TaskOutcome::Completed(answer.as_bytes().to_vec()));
        assert_eq!(runner.app().view, View::Details);
        assert_eq!(
            runner.app().stack.last().unwrap().feed.publications.len(),
            1
        );
    }

    #[test]
    fn an_early_author_result_opens_while_another_catalog_is_still_searching() {
        let mut app = Gutenbird::default();
        known_search(&mut app.catalogs[0], "https://a.example/search{?query}");
        app.search_all = true;
        app.view = View::Search;
        let mut runner = AppRunner::new(app);
        runner.action(action_id("query"));
        runner.type_text("austen");
        let first = runner.app().task.as_ref().unwrap().0;
        let answer = br#"{"navigation":[{"title":"Jane Austen","href":"https://a.example/2"}]}"#;
        runner.task_outcome(first, TaskOutcome::Completed(answer.to_vec()));
        let late = runner.app().task.as_ref().unwrap().0;
        let shelf = runner.app().shelf_screen(&Context::default());
        assert!(screen_text(&shelf).join(" ").contains("Jane Austen"));
        runner.action(action_id("nav-0"));
        assert!(!runner.app().federating);
        let next = runner.app().task.as_ref().unwrap().0;
        assert_ne!(next, late);
        runner.task_outcome(late, TaskOutcome::Completed(answer.to_vec()));
        assert_eq!(runner.app().task.as_ref().unwrap().0, next);
    }

    #[test]
    fn the_edition_notice_follows_the_download_chosen_rather_than_the_one_the_catalog_listed() {
        let mut book = publication(
            "Pride and Prejudice",
            vec![epub_acquisition("https://x/ebooks/1342.epub3.images")],
        );
        book.summary = Some(
            "Title: Pride and Prejudice\n\nEBook No.: 1342\n\nSummary: A novel.\n\n\
             This edition has images."
                .to_owned(),
        );
        assert_eq!(
            super::edition_notice(&book),
            Some("This edition has images.")
        );
        book.acquisition = vec![epub_acquisition("https://x/ebooks/1342.epub.noimages")];
        assert_eq!(
            super::edition_notice(&book),
            Some("This edition had all images removed.")
        );
        let blocks = format!("{:?}", Gutenbird::detail_blocks(&book));
        assert!(!blocks.contains("This edition has images."), "{blocks}");
    }

    #[test]
    fn a_recent_search_goes_to_every_catalog_when_the_switch_beside_it_says_so() {
        let mut app = Gutenbird::default();
        known_search(&mut app.catalogs[0], "https://a.example/search{?query}");
        known_search(&mut app.catalogs[1], "https://b.example/search{?query}");
        app.catalogs[0].recent = vec!["austen".to_owned()];
        app.search_all = true;
        app.view = View::Search;
        let mut runner = AppRunner::new(app);
        runner.action(action_id("recent-0"));
        assert!(
            runner.app().federating,
            "the recent search asked only this catalog"
        );
        assert_eq!(runner.app().federated_query.as_deref(), Some("austen"));
    }

    #[test]
    fn leaving_the_search_screen_stops_the_catalogs_that_have_not_been_asked_yet() {
        let mut app = Gutenbird::default();
        known_search(&mut app.catalogs[0], "https://a.example/search{?query}");
        known_search(&mut app.catalogs[1], "https://b.example/search{?query}");
        known_search(&mut app.catalogs[2], "https://c.example/search{?query}");
        // A root already on the stack, as it always is by the time a reader
        // reaches Search in the running application -- otherwise the
        // federated results page would be the only thing on the stack and
        // Back would have nothing to pop it back to.
        app.stack = vec![StackEntry::fresh(Feed::default(), BASE.to_owned())];
        app.search_all = true;
        app.view = View::Search;
        app.trail = vec![View::Catalogs, View::Shelf];
        let mut runner = AppRunner::new(app);
        runner.action(action_id("search"));
        runner.action(action_id("query"));
        runner.type_text("paw");
        assert!(!runner.app().all_queue.is_empty());

        // Leaving before the results have finished arriving: Back pops the
        // federated results page off the stack.
        runner.action(kobo_sdk::ActionId::BACK);
        assert!(
            runner.app().all_queue.is_empty(),
            "catalogs not yet asked were left queued"
        );
        assert!(!runner.app().federating);
    }

    // -----------------------------------------------------------------
    // Catalog registry
    // -----------------------------------------------------------------

    #[test]
    fn adding_a_catalog_requires_a_valid_opds_response() {
        let mut runner = AppRunner::new(Gutenbird {
            view: View::AddCatalog,
            ..Gutenbird::default()
        });
        let before = runner.app().catalogs.len();
        runner
            .app_mut()
            .catalog_setup
            .restore_address("https://example.org/opds/")
            .unwrap();
        for valid in [false, true] {
            let commands = runner.action(action_id(kobo_sdk::provider::TEST));
            let task = commands
                .iter()
                .find_map(|command| match command {
                    Command::Spawn {
                        task,
                        work:
                            Task::Fetch {
                                credential: None, ..
                            },
                        ..
                    } => Some(*task),
                    _ => None,
                })
                .unwrap();
            assert_eq!(runner.app().catalogs.len(), before);
            let bytes = if valid {
                ENTRY_DOCUMENT.as_bytes()
            } else {
                b"<html>A website</html>"
            };
            let commands = runner.task_outcome(task, TaskOutcome::Completed(bytes.to_vec()));
            if valid {
                assert_eq!(runner.app().catalogs.len(), before + 1);
                assert_eq!(
                    runner.app().catalogs.last().unwrap().root,
                    "https://example.org/opds/"
                );
                assert_eq!(runner.app().view, View::Details);
                assert!(commands.iter().any(|command| matches!(command,
                    Command::Store(StoreRequest::Save { key, .. }) if key == super::REGISTRY_KEY)));
            } else {
                assert_eq!(runner.app().catalogs.len(), before);
                assert_eq!(runner.app().view, View::AddCatalog);
                assert!(!commands.iter().any(|command| matches!(command,
                    Command::Store(StoreRequest::Save { key, .. }) if key == super::REGISTRY_KEY)));
            }
        }
    }

    #[test]
    fn cancelling_catalog_setup_discards_a_late_valid_response() {
        let mut runner = AppRunner::new(Gutenbird::default());
        let count = runner.app().catalogs.len();
        runner.action(action_id("add-catalog"));
        runner
            .app_mut()
            .catalog_setup
            .restore_address("https://example.org/opds/")
            .unwrap();
        let commands = runner.action(action_id(kobo_sdk::provider::TEST));
        let task = commands
            .iter()
            .find_map(|command| match command {
                Command::Spawn {
                    task,
                    work: Task::Fetch { .. },
                    ..
                } => Some(*task),
                _ => None,
            })
            .unwrap();
        let commands = runner.action(kobo_sdk::ActionId::BACK);
        assert!(commands
            .iter()
            .any(|command| matches!(command, Command::Cancel(id) if *id == task)));
        assert_eq!(runner.app().view, View::Catalogs);
        let commands = runner.task_outcome(
            task,
            TaskOutcome::Completed(ENTRY_DOCUMENT.as_bytes().to_vec()),
        );
        assert_eq!(runner.app().catalogs.len(), count);
        assert_eq!(runner.app().view, View::Catalogs);
        assert!(!commands
            .iter()
            .any(|command| matches!(command, Command::Store(StoreRequest::Save { .. }))));
    }

    #[test]
    fn the_added_catalog_registry_round_trips_through_storage() {
        let catalogs = vec![Catalog::new("Mine", "https://example.org/opds", true)];
        let bytes = encode_registry(&catalogs);
        let decoded = decode_registry(&bytes);
        assert_eq!(decoded.len(), 1);
        assert_eq!(decoded[0].root, "https://example.org/opds");
        assert_eq!(decoded[0].name, "Mine");
    }

    #[test]
    fn a_line_in_the_registry_with_a_malformed_url_is_dropped_rather_than_kept() {
        let decoded = decode_registry(b"not a url\tSomething\nhttps://good.example/opds\tGood\n");
        assert_eq!(decoded.len(), 1);
        assert_eq!(decoded[0].root, "https://good.example/opds");
    }

    #[test]
    fn a_catalog_display_name_falls_back_to_the_host() {
        assert_eq!(
            catalog_display_name("https://www.example.org/opds/root"),
            "example.org"
        );
    }

    // -----------------------------------------------------------------
    // Details page facts
    // -----------------------------------------------------------------

    #[test]
    fn rights_is_shown_verbatim_when_the_catalog_states_it_and_not_at_all_when_it_does_not() {
        let mut with_rights = publication("Has Rights", Vec::new());
        with_rights.rights = Some("Public domain in the USA.".to_owned());
        let blocks = Gutenbird::detail_blocks(&with_rights);
        assert!(blocks.iter().any(
            |block| matches!(block, DetailBlock::Text(text) if text == "Public domain in the USA.")
        ));

        let without = publication("No Rights", Vec::new());
        let blocks = Gutenbird::detail_blocks(&without);
        assert!(!blocks
            .iter()
            .any(|block| matches!(block, DetailBlock::Section("Rights"))));
    }

    #[test]
    fn categories_become_chips_that_run_a_search() {
        let mut book = publication("Categorised", Vec::new());
        book.categories = vec![Category {
            term: "sf".to_owned(),
            label: Some("Science Fiction".to_owned()),
            scheme: None,
        }];
        let app = Gutenbird {
            open: Some(book),
            ..Gutenbird::default()
        };
        let action = app.category_for(action_id("category-0"));
        assert_eq!(action.as_deref(), Some("Science Fiction"));
    }

    #[test]
    fn download_kind_prefers_epub_media_types_over_plain_text() {
        assert_eq!(
            download_kind(Some("application/epub+zip")),
            DownloadKind::Epub
        );
        assert_eq!(
            download_kind(Some("application/kepub+zip")),
            DownloadKind::Epub
        );
        assert_eq!(download_kind(Some("text/plain")), DownloadKind::Text);
        assert_eq!(
            download_kind(Some("text/plain; charset=utf-8")),
            DownloadKind::Text
        );
    }

    #[test]
    fn book_keys_differ_between_two_editions_and_never_come_from_the_title() {
        let a = publication(
            "Same Title",
            vec![epub_acquisition("https://catalog-a.example/book.epub")],
        );
        let b = publication(
            "Same Title",
            vec![epub_acquisition("https://catalog-b.example/book.epub")],
        );
        assert_ne!(book_keys(&a), book_keys(&b));
    }

    // -----------------------------------------------------------------
    // Plain text fallback and pagination (unchanged machinery, now driven
    // by an OPDS acquisition rather than a Gutendex URL)
    // -----------------------------------------------------------------

    #[test]
    fn a_downloaded_chunk_is_broken_into_pages_that_fit_the_panel() {
        let book = publication("Prose", vec![text_acquisition("https://x/book.txt")]);
        let mut runner = AppRunner::new(Gutenbird {
            view: View::Reading,
            open: Some(book),
            task: Some((TaskId(1), Awaiting::Book)),
            download: Some(Download {
                url: "https://x/book.txt".to_owned(),
                kind: DownloadKind::Text,
                bytes: Vec::new(),
                total: None,
            }),
            ..Gutenbird::default()
        });
        let prose = "It is a truth universally acknowledged, that a single man in possession \
                     of a good fortune, must be in want of a wife.\n\n"
            .repeat(30);
        runner.task_outcome(
            TaskId(1),
            TaskOutcome::Completed(prose.clone().into_bytes()),
        );
        let application = runner.app_mut();
        assert!(
            application.book.is_open(),
            "the chunk did not open as a book"
        );
        assert!(
            application
                .book
                .reader()
                .is_some_and(|reader| reader.page_count() > 1),
            "the whole chunk fitted a page"
        );
        let metrics = CLARA_BW_METRICS;
        loop {
            let (page, expected) = {
                let reader = application.book.reader().expect("a book");
                (reader.page_number(), reader.page().len())
            };
            let layout = application
                .reading_screen(&kobo_sdk::Context::default())
                .layout_with(&metrics, &Chrome::with_back(true));
            let drawn = layout
                .nodes
                .iter()
                .filter(|node| matches!(node.kind, LayoutKind::Text | LayoutKind::RichText(_)))
                .map(|node| node.id)
                .collect::<BTreeSet<_>>()
                .len();
            assert_eq!(
                drawn, expected,
                "page {page} measured as {expected} paragraphs but drew {drawn}"
            );
            let reader = application.book.reader_mut().expect("a book");
            if !reader.forward() {
                break;
            }
        }
    }

    fn opened(text: &str) -> Reader {
        Reader::open(
            kobo_doc::read("book.txt", text.as_bytes()).expect("a readable book"),
            Memory::default(),
            &CLARA_BW_METRICS,
        )
    }

    #[test]
    fn leaving_a_book_gives_back_everything_it_was_costing() {
        // The device this was found on had been reading an illustrated book,
        // gone back to the shelf, and then answered a tap five seconds later
        // until it stopped answering at all. Nothing was released on the way
        // out: the parsed document, the downloaded bytes and every decoded
        // plate all stayed, and were only dropped when some other book was
        // opened -- which an owner browsing covers never does.
        let book = publication("Illustrated", vec![epub_acquisition("https://x/book.epub")]);
        let mut runner = AppRunner::new(Gutenbird {
            open: Some(book),
            view: View::Reading,
            // The way an owner actually arrives at a page of a book: a
            // catalog, a shelf, the book's own page, and then reading it.
            trail: vec![View::Catalogs, View::Shelf, View::Details],
            complete: true,
            book: BookView::holding(opened("A book with plates in it.")),
            // A publisher's own face is one of the things a book costs while
            // it is open, so the fixture is reading one.
            book_font: Some(PUBLISHER_FONT_HANDLE),
            download: Some(Download {
                url: "https://x/book.epub".to_owned(),
                kind: DownloadKind::Epub,
                bytes: vec![0; 1_510_370],
                total: None,
            }),
            ..Gutenbird::default()
        });
        let commands = runner.action(kobo_sdk::ActionId::BACK);
        // That every reserved handle goes back is `kobo-bookview`'s to prove,
        // and it does. What matters here is that leaving the book is what asks
        // it to: the fault this was written for was a Back that released
        // nothing at all.
        assert!(!runner.app().book.is_open(), "the parsed book was kept");
        assert!(
            commands
                .iter()
                .any(|command| matches!(command, kobo_sdk::Command::DropFont(_))),
            "the embedded face was kept"
        );
        assert!(
            runner.app().book_font.is_none(),
            "the embedded face was still recorded as held"
        );
        assert!(
            runner.app().download.is_none(),
            "the downloaded bytes were kept"
        );
        assert_eq!(runner.app().view, View::Details);
    }

    /// The root of a catalog is not the end of the road.
    ///
    /// On the device, Project Gutenberg's own first screen drew no Back at
    /// all, so the only way to the catalog list was the globe -- which does
    /// not look like navigation -- and the list's Back went straight back to
    /// Project Gutenberg. There was no way out of the catalog you were in.
    #[test]
    fn the_first_screen_of_a_catalog_leads_back_to_the_list_of_catalogs() {
        let mut runner = AppRunner::new(Gutenbird::default());
        runner.start();
        assert_eq!(
            runner.app().view,
            View::Shelf,
            "starting up should open the catalog that was last open"
        );
        assert!(
            runner.app().can_go_back(),
            "the root of a catalog drew no way back to the catalog list"
        );

        runner.action(kobo_sdk::ActionId::BACK);
        assert_eq!(runner.app().view, View::Catalogs);
        assert!(
            !runner.app().can_go_back(),
            "the catalog list is the root, and Back there means leaving"
        );
    }

    /// Back undoes the step that was taken, rather than naming a screen.
    ///
    /// Pressing the globe from a shelf and then Back used to land on the
    /// shelf by coincidence -- Back on the catalog list was hard-coded to the
    /// shelf whatever had come before it. From the Add screen, which is only
    /// ever reached from the list, the same rule threw the owner two screens.
    #[test]
    fn back_returns_to_the_screen_the_step_was_taken_from() {
        let mut runner = AppRunner::new(Gutenbird::default());
        runner.start();
        runner.action(action_id("catalogs"));
        assert_eq!(runner.app().view, View::Catalogs);
        runner.action(action_id("add-catalog"));
        assert_eq!(runner.app().view, View::AddCatalog);

        runner.action(kobo_sdk::ActionId::BACK);
        assert_eq!(
            runner.app().view,
            View::Catalogs,
            "leaving the Add screen should return to the list it was opened from"
        );
        runner.action(kobo_sdk::ActionId::BACK);
        assert_eq!(
            runner.app().view,
            View::Shelf,
            "leaving the list should return to the shelf the globe was pressed on"
        );
    }

    /// One book's cover must not be drawn in the frame the next book reserved.
    ///
    /// Every book's cover is held against a single handle. The detail page
    /// claims the room for a cover before the bytes arrive, and names that
    /// handle to do it -- so with the last book's pixels still against it, the
    /// runtime drew them. On the panel, The Tale of Peter Rabbit opened with
    /// Pride and Prejudice's peacock where Beatrix Potter's cover belonged.
    #[test]
    fn arriving_at_a_book_gives_back_the_cover_the_last_one_left_behind() {
        let mut app = Gutenbird::default();
        let mut context = kobo_sdk::Context::default();
        app.open_publication(
            &mut context,
            publication("The Tale of Peter Rabbit", Vec::new()),
        );
        assert!(
            context.commands().iter().any(|command| matches!(
                command,
                kobo_sdk::Command::DropPicture(handle) if *handle == OPEN_COVER_HANDLE
            )),
            "the runtime was left holding the cover of whatever was open before"
        );
    }

    #[test]
    fn a_book_still_arriving_is_not_released_out_from_under_the_chunk_that_is_coming() {
        // The guard the release needs: a text book is readable while the rest
        // of it is still downloading, and the next chunk expects to find what
        // came before it.
        let book = publication("Streaming", vec![epub_acquisition("https://x/book.txt")]);
        let mut runner = AppRunner::new(Gutenbird {
            open: Some(book),
            view: View::Reading,
            trail: vec![View::Catalogs, View::Shelf, View::Details],
            complete: false,
            book: BookView::holding(opened("The first chunk of a longer book.")),
            download: Some(Download {
                url: "https://x/book.txt".to_owned(),
                kind: DownloadKind::Text,
                bytes: b"The first chunk of a longer book.".to_vec(),
                total: Some(9_000),
            }),
            ..Gutenbird::default()
        });
        runner.action(kobo_sdk::ActionId::BACK);
        assert!(
            runner.app().download.is_some(),
            "a download still in flight was thrown away"
        );
    }

    #[test]
    fn the_page_controls_are_reachable_by_a_tap_at_their_centre() {
        let mut reader = opened("A short book.");
        reader.act(kobo_read::action::CONTROLS, &CLARA_BW_METRICS);
        let application = Gutenbird {
            view: View::Reading,
            book: BookView::holding(reader),
            complete: true,
            ..Gutenbird::default()
        };
        let layout = application
            .reading_screen(&kobo_sdk::Context::default())
            .layout_with(&CLARA_BW_METRICS, &Chrome::with_back(true));
        let controls = layout
            .nodes
            .iter()
            .filter_map(|node| match node.kind {
                LayoutKind::Button(action, kobo_ui::ControlState::Enabled, _)
                | LayoutKind::StepperControl(action, kobo_ui::ControlState::Enabled, _)
                | LayoutKind::Cell(action, ..)
                | LayoutKind::ChoiceOption(action, _) => Some((action, node.rect)),
                _ => None,
            })
            .collect::<Vec<_>>();
        assert!(
            controls.len() >= 5,
            "the reading controls are not all there: {controls:?}"
        );
        for (action, rect) in controls {
            let hit = layout.hit_test(rect.x + rect.width / 2, rect.y + rect.height / 2);
            assert_eq!(hit, Some(action));
        }
    }

    #[test]
    fn holding_a_word_looks_it_up_and_saves_the_note_on_that_exact_word() {
        let mut runner = AppRunner::new(Gutenbird {
            view: View::Reading,
            book: BookView::holding(opened("café novel")),
            complete: true,
            ..Gutenbird::default()
        });
        let commands = runner.text_hold(
            action_id(kobo_read::action::MARKING),
            kobo_sdk::TextHit {
                context: 0,
                start: 0,
                end: 5,
            },
        );
        assert!(
            commands.iter().any(|command| matches!(
                command,
                Command::Device(kobo_sdk::DeviceRequest::LookupWord { word, .. }) if word == "café"
            )),
            "the held word was not asked about"
        );
        assert_eq!(runner.app().view, View::Reading);
        let reader = |runner: &AppRunner<Gutenbird>| runner.app().book.reader().unwrap().clone();
        assert_eq!(reader(&runner).chrome(), kobo_read::Chrome::Word);
        assert!(reader(&runner).annotations().is_empty());
        let shown = runner.device_result(kobo_sdk::DeviceResult::Dictionary {
            word: "café".into(),
            entries: vec![kobo_sdk::DictionaryEntry {
                dictionary: "Pocket English".into(),
                language: "en".into(),
                headword: "café".into(),
                definition: "A small coffee house.".into(),
            }],
        });
        let Some(Command::SetScreen(screen)) = shown.last() else {
            panic!("the definition was not drawn");
        };
        assert!(screen_text(screen)
            .iter()
            .any(|line| line.contains("A small coffee house.")));
        runner.action(action_id(kobo_read::action::WORD_NOTE));
        assert_eq!(reader(&runner).chrome(), kobo_read::Chrome::Note);
        assert_eq!(reader(&runner).annotations().len(), 1);

        runner.type_text("q");
        assert_eq!(runner.app().view, View::Reading);
        assert_eq!(reader(&runner).chrome(), kobo_read::Chrome::Hidden);
        let reader = reader(&runner);
        let annotation = &reader.annotations()[0];
        assert_eq!(annotation.note.as_deref(), Some("q"));
    }

    #[test]
    fn backing_out_of_a_note_keeps_the_highlight_without_one() {
        let mut runner = AppRunner::new(Gutenbird {
            view: View::Reading,
            book: BookView::holding(opened("café novel")),
            complete: true,
            ..Gutenbird::default()
        });
        runner.text_hold(
            action_id(kobo_read::action::MARKING),
            kobo_sdk::TextHit {
                context: 0,
                start: 0,
                end: 5,
            },
        );
        runner.action(action_id(kobo_read::action::WORD_NOTE));
        runner.cancel_text();
        assert_eq!(runner.app().view, View::Reading);
        let reader = runner.app().book.reader().unwrap();
        assert_eq!(reader.chrome(), kobo_read::Chrome::Hidden);
        let annotations = reader.annotations();
        assert_eq!(annotations.len(), 1, "the highlight went with the note");
        assert_eq!(annotations[0].note, None);
    }

    #[test]
    fn the_front_light_has_a_control_of_its_own() {
        let mut reader = opened("A short book.");
        reader.act(kobo_read::action::LIGHT, &CLARA_BW_METRICS);
        let application = Gutenbird {
            view: View::Reading,
            book: BookView::holding(reader),
            complete: true,
            ..Gutenbird::default()
        };
        let screen = application.reading_screen(&kobo_sdk::Context::default());
        let bar = screen.top_bar.as_ref().expect("a top bar");
        assert!(
            bar.actions
                .iter()
                .any(|action| action.glyph == Some(kobo_ui::Glyph::Light)),
            "there is no light control in the bar"
        );
        let layout = screen.layout_with(&CLARA_BW_METRICS, &Chrome::with_back(true));
        let steps = layout
            .nodes
            .iter()
            .filter(|node| matches!(node.kind, LayoutKind::StepperControl(..)))
            .count();
        assert_eq!(
            steps, 2,
            "the light panel is not the two steps and nothing else"
        );
    }

    #[test]
    fn a_failed_download_stays_on_the_book_with_a_way_to_try_again() {
        let book = publication("Failing", vec![text_acquisition("https://x/book.txt")]);
        let mut runner = AppRunner::new(Gutenbird {
            view: View::Reading,
            open: Some(book),
            task: Some((TaskId(1), Awaiting::Book)),
            download: Some(Download {
                url: "https://x/book.txt".to_owned(),
                kind: DownloadKind::Text,
                bytes: Vec::new(),
                total: None,
            }),
            ..Gutenbird::default()
        });
        runner.task_outcome(TaskId(1), TaskOutcome::Failed(TaskError::Unreachable));
        assert_eq!(runner.app_mut().view, View::Details);
        assert!(runner.app_mut().failed.is_some());
        assert!(runner.app_mut().problem.is_none());
    }

    #[test]
    fn a_failure_that_retrying_cannot_help_offers_no_retry() {
        let book = publication("Denied", vec![text_acquisition("https://x/book.txt")]);
        let mut runner = AppRunner::new(Gutenbird {
            view: View::Reading,
            open: Some(book),
            task: Some((TaskId(1), Awaiting::Book)),
            download: Some(Download {
                url: "https://x/book.txt".to_owned(),
                kind: DownloadKind::Text,
                bytes: Vec::new(),
                total: None,
            }),
            ..Gutenbird::default()
        });
        runner.task_outcome(TaskId(1), TaskOutcome::Failed(TaskError::Denied));
        assert!(!runner.app_mut().retryable);
        let screen = runner
            .app_mut()
            .details_screen(&kobo_sdk::Context::default());
        assert!(
            !screen_text(&screen)
                .iter()
                .any(|line| line.contains("Try again")),
            "a retry is offered for a failure that retrying cannot help"
        );
    }

    fn screen_text(screen: &kobo_sdk::Screen) -> Vec<String> {
        screen
            .layout_with(&CLARA_BW_METRICS, &Chrome::with_back(true))
            .nodes
            .iter()
            .flat_map(|node| node.text_lines.clone())
            .collect()
    }

    #[test]
    fn a_short_answer_means_the_book_ended() {
        let book = publication("Short", vec![text_acquisition("https://x/short.txt")]);
        let mut runner = AppRunner::new(Gutenbird {
            open: Some(book),
            task: Some((TaskId(1), Awaiting::Book)),
            download: Some(Download {
                url: "https://x/short.txt".to_owned(),
                kind: DownloadKind::Text,
                bytes: Vec::new(),
                total: None,
            }),
            ..Gutenbird::default()
        });
        runner.task_outcome(
            TaskId(1),
            TaskOutcome::Completed(b"The whole of a very short book.".to_vec()),
        );
        assert!(runner.app_mut().complete);
    }

    #[test]
    fn opening_a_different_book_keeps_none_of_the_last_one() {
        let feed = two_publication_feed();
        let mut runner = AppRunner::new(Gutenbird {
            stack: vec![StackEntry::fresh(feed, BASE.to_owned())],
            open: Some(publication(
                "Something Else",
                vec![text_acquisition("https://x/else.txt")],
            )),
            book: BookView::holding(opened("Chapter forty of something else.")),
            complete: true,
            ..Gutenbird::default()
        });
        runner.action(action_id("book-0"));
        let application = runner.app_mut();
        assert!(application.download.is_none());
        assert_eq!(application.fetched, 0);
        assert!(!application.book.is_open(), "the last book is still open");
        assert!(!application.complete);
        assert_eq!(
            application.open.as_ref().map(|p| p.title.as_str()),
            Some("A Journey")
        );
    }

    #[test]
    fn a_book_that_is_not_here_yet_is_still_fetched() {
        let book = publication("Fresh", vec![epub_acquisition("https://x/fresh.epub")]);
        let mut runner = AppRunner::new(Gutenbird {
            open: Some(book),
            ..Gutenbird::default()
        });
        let commands = runner.action(action_id("read"));
        assert!(
            commands
                .iter()
                .any(|command| matches!(command, Command::Spawn { .. })),
            "a book that is not here was not fetched"
        );
    }

    #[test]
    fn a_finished_book_is_put_on_the_shelf() {
        let book = publication("Finishing", vec![text_acquisition("https://x/finish.txt")]);
        let (blob, _) = book_keys(&book).expect("keys");
        let mut runner = AppRunner::new(Gutenbird {
            view: View::Reading,
            open: Some(book),
            task: Some((TaskId(1), Awaiting::Book)),
            download: Some(Download {
                url: "https://x/finish.txt".to_owned(),
                kind: DownloadKind::Text,
                bytes: Vec::new(),
                total: None,
            }),
            ..Gutenbird::default()
        });
        let commands = runner.task_outcome(
            TaskId(1),
            TaskOutcome::Completed(b"A whole short book.\n\nAnd its second part.".to_vec()),
        );
        assert!(
            commands.iter().any(|command| matches!(
                command,
                Command::Store(StoreRequest::ShelfWrite { name, last, .. }) if *name == blob && *last
            )),
            "a finished book was not kept"
        );
    }

    #[test]
    fn cached_catalog_recovers_before_or_after_network_failure() {
        for cache_first in [true, false] {
            let mut app = Gutenbird::default();
            app.spawn_feed(
                &mut Context::default(),
                BASE.into(),
                FeedPurpose::Root { catalog: 0 },
            );
            let task = app.task.as_ref().unwrap().0;
            let key = app.cached_feed.as_ref().unwrap().key.clone();
            let cached = StoreResult::Loaded {
                key,
                value: Some(ENTRY_DOCUMENT.as_bytes().to_vec()),
            };
            let mut runner = AppRunner::new(app);
            if cache_first {
                runner.store_result(cached.clone());
                assert!(runner.app().open.is_none());
            }
            runner.task_outcome(task, TaskOutcome::Failed(TaskError::Unreachable));
            if !cache_first {
                runner.store_result(cached);
            }
            assert_eq!(runner.app().view, View::Details);
            assert_eq!(
                runner.app().open.as_ref().unwrap().title,
                "Pride and Prejudice"
            );
            assert!(runner.app().cached_feed.is_none());
        }
    }

    #[test]
    fn try_again_on_a_catalog_that_failed_fetches_that_page_again() {
        let failed = "https://x/catalog/popular";
        let mut app = Gutenbird::default();
        app.go(View::Shelf);
        app.spawn_feed(
            &mut Context::default(),
            failed.into(),
            FeedPurpose::Push { catalog: 0 },
        );
        let task = app.task.as_ref().unwrap().0;
        let key = app.cached_feed.as_ref().unwrap().key.clone();
        let mut runner = AppRunner::new(app);
        runner.task_outcome(task, TaskOutcome::Failed(TaskError::Unreachable));
        runner.store_result(StoreResult::Loaded { key, value: None });
        let offered = format!("{:?}", runner.app().shelf_screen(&Context::default()));
        assert!(
            offered.contains("Try again")
                && offered.contains(&format!("{:?}", action_id(super::RETRY_FEED))),
            "the failure offers no way to fetch the page again: {offered}"
        );
        let asked: Vec<String> = runner
            .action(action_id(super::RETRY_FEED))
            .into_iter()
            .filter_map(|command| match command {
                Command::Spawn {
                    work: Task::Fetch { url, .. },
                    ..
                } => Some(url),
                _ => None,
            })
            .collect();
        assert_eq!(
            asked,
            vec![failed.to_owned()],
            "Try again asked for something else"
        );
        assert_eq!(
            runner.app().view,
            View::Shelf,
            "Try again left the page it was retrying"
        );
    }

    #[test]
    fn late_cached_catalog_cannot_replace_a_fresh_response() {
        let mut app = Gutenbird::default();
        app.spawn_feed(
            &mut Context::default(),
            BASE.into(),
            FeedPurpose::Root { catalog: 0 },
        );
        let task = app.task.as_ref().unwrap().0;
        let key = app.cached_feed.as_ref().unwrap().key.clone();
        let mut runner = AppRunner::new(app);
        runner.task_outcome(
            task,
            TaskOutcome::Completed(two_publication_feed_json().into_bytes()),
        );
        assert_eq!(runner.app().stack[0].feed.publications.len(), 2);
        runner.store_result(StoreResult::Loaded {
            key,
            value: Some(ENTRY_DOCUMENT.as_bytes().to_vec()),
        });
        assert!(runner.app().open.is_none());
        assert_eq!(runner.app().stack[0].feed.publications.len(), 2);
        assert!(runner.app().place.is_none());
    }

    /// Every page looked at used to stay for good, in the room a book's place
    /// is kept in, until there was none left for a new one.
    #[test]
    fn a_catalog_page_is_kept_where_the_oldest_makes_room_and_the_old_ones_go() {
        let mut runner = AppRunner::new(Gutenbird::default());
        let asked = runner.start();
        assert!(asked
            .iter()
            .any(|command| matches!(command, Command::Store(StoreRequest::List))));
        let keep = [
            super::LAST_OPEN_KEY.to_owned(),
            super::LIBRARY_KEY.to_owned(),
            "place-0a1b2c3d".to_owned(),
            super::page_key(BASE),
            super::cover_key(BASE),
        ];
        let mut keys = keep.to_vec();
        keys.push("catalog-0a1b2c3d".to_owned());
        keys.push("catalog-ffffffff".to_owned());
        let forgotten: Vec<String> = runner
            .store_result(StoreResult::Keys(keys))
            .into_iter()
            .filter_map(|command| match command {
                Command::Store(StoreRequest::Forget { key }) => Some(key),
                _ => None,
            })
            .collect();
        assert_eq!(forgotten, ["catalog-0a1b2c3d", "catalog-ffffffff"]);

        let mut context = Context::default();
        let mut app = Gutenbird::default();
        app.spawn_feed(&mut context, BASE.into(), FeedPurpose::Root { catalog: 0 });
        let task = app.task.as_ref().unwrap().0;
        let saved: Vec<String> = AppRunner::new(app)
            .task_outcome(
                task,
                TaskOutcome::Completed(two_publication_feed_json().into_bytes()),
            )
            .into_iter()
            .filter_map(|command| match command {
                Command::Store(StoreRequest::Save { key, .. }) => Some(key),
                _ => None,
            })
            .collect();
        assert!(saved.contains(&super::page_key(BASE)), "{saved:?}");
        assert!(saved.iter().all(|key| !super::is_old_page(key)));
    }

    #[test]
    fn opening_a_book_asks_where_it_was_left() {
        let feed = two_publication_feed();
        let mut runner = AppRunner::new(Gutenbird {
            stack: vec![StackEntry::fresh(feed, BASE.to_owned())],
            ..Gutenbird::default()
        });
        let commands = runner.action(action_id("book-0"));
        assert!(
            commands.iter().any(|command| matches!(
                command,
                Command::Store(StoreRequest::Load { key }) if key.starts_with("place-")
            )),
            "the place this book was left was never asked for"
        );
    }

    #[test]
    fn a_kept_place_is_applied_to_the_book_when_both_have_arrived() {
        let book = publication("Placed", vec![text_acquisition("https://x/placed.txt")]);
        let (_, place_key) = book_keys(&book).expect("keys");
        let mut runner = AppRunner::new(Gutenbird {
            view: View::Reading,
            open: Some(book),
            task: Some((TaskId(1), Awaiting::Book)),
            download: Some(Download {
                url: "https://x/placed.txt".to_owned(),
                kind: DownloadKind::Text,
                bytes: Vec::new(),
                total: None,
            }),
            ..Gutenbird::default()
        });
        let prose = "It is a truth universally acknowledged, that a single man in possession \
                     of a good fortune, must be in want of a wife.\n\n"
            .repeat(30);
        runner.task_outcome(TaskId(1), TaskOutcome::Completed(prose.into_bytes()));
        let place = Memory {
            at: 20,
            ..Memory::default()
        };
        runner.store_result(StoreResult::Loaded {
            key: place_key,
            value: Some(place.encode()),
        });
        let reader = runner.app_mut().book.reader().expect("a book");
        assert!(
            reader.page().iter().any(|piece| piece.block == 20),
            "the reader was not put back where they were left"
        );
        // An earlier book's response must not restore its position here.
        runner.store_result(StoreResult::Loaded {
            key: "place-another-download".into(),
            value: Some(Memory::default().encode()),
        });
        assert_eq!(runner.app().place.as_ref().unwrap().at, 20);
        assert!(runner
            .app()
            .book
            .reader()
            .unwrap()
            .page()
            .iter()
            .any(|piece| piece.block == 20));
        // Saving also refreshes the position used for an in-session reopen.
        runner.app_mut().place = Some(Memory::default());
        let expected = runner.app().book.memory().unwrap().encode();
        let mut context = runner.context();
        runner.app_mut().save_place(&mut context);
        assert_eq!(runner.app().place.as_ref().unwrap().encode(), expected);
        assert!(context.commands().iter().any(|command| matches!(command,
            Command::Store(StoreRequest::Save { value, .. }) if *value == expected)));
    }

    #[test]
    fn a_download_runs_on_the_books_own_page_not_a_bare_screen() {
        let book = publication(
            "On Its Own Page",
            vec![text_acquisition("https://x/own.txt")],
        );
        let mut runner = AppRunner::new(Gutenbird {
            view: View::Details,
            open: Some(book),
            ..Gutenbird::default()
        });
        runner.action(action_id("read"));
        assert_eq!(
            runner.app().view,
            View::Details,
            "reading left the book page before there was a book to show"
        );
        assert!(runner.app().awaiting_book(), "the download was not started");
    }

    // -----------------------------------------------------------------
    // Details page pagination (unchanged engine, now over a Publication)
    // -----------------------------------------------------------------

    #[test]
    fn a_book_with_a_long_summary_is_paged_rather_than_cut_off() {
        let long = "\"Pride and Prejudice\" by Jane Austen is a novel published in 1813. \
             It follows Elizabeth Bennet, who must learn to see past first impressions \
             and hasty judgments. With five daughters and an estate that can only pass \
             to male heirs, the Bennet family faces financial pressure to marry well. \
             When wealthy Mr. Darcy arrives in their countryside neighborhood, his pride \
             and Elizabeth's prejudice set the stage for misunderstandings, hidden \
             truths, and unexpected revelations about character and love. (This is an \
             automatically generated summary.)"
            .repeat(2);
        let mut book = publication(
            "Pride and Prejudice",
            vec![text_acquisition("https://x/pp.txt")],
        );
        book.summary = Some(long.clone());
        book.language = Some("en".to_owned());
        book.issued = Some("1813".to_owned());
        book.publisher = Some("A Publisher".to_owned());
        book.categories = vec![
            Category {
                term: "courtship".to_owned(),
                label: Some("Courtship -- Fiction".to_owned()),
                scheme: None,
            },
            Category {
                term: "domestic".to_owned(),
                label: Some("Domestic fiction".to_owned()),
                scheme: None,
            },
            Category {
                term: "england".to_owned(),
                label: Some("England -- Fiction".to_owned()),
                scheme: None,
            },
            Category {
                term: "love".to_owned(),
                label: Some("Love stories".to_owned()),
                scheme: None,
            },
            Category {
                term: "sisters".to_owned(),
                label: Some("Sisters -- Fiction".to_owned()),
                scheme: None,
            },
        ];
        let mut app = Gutenbird {
            view: View::Details,
            open: Some(book),
            complete: true,
            ..Gutenbird::default()
        };
        let context = kobo_sdk::Context::default();
        let publication = app.open.clone().unwrap();
        let blocks = Gutenbird::detail_blocks(&publication);
        let pages = app.detail_pagination(&context, &publication, &blocks);
        assert!(
            pages.len() > 1,
            "a summary this long should have cost a page turn"
        );
        assert_eq!(
            summary_words(pages.iter().flatten()),
            summary_words(blocks.iter()),
            "paging dropped part of the book"
        );

        for page in 0..pages.len() {
            app.detail_page = page;
            let screen = app.details_screen(&context);
            let errors: Vec<_> = screen
                .diagnostics(&context.metrics(), &Chrome::with_back(true))
                .issues
                .into_iter()
                .filter(|issue| issue.severity == DiagnosticSeverity::Error)
                .collect();
            assert!(errors.is_empty(), "page {page} does not fit: {errors:?}");
        }
    }

    fn summary_words<'a>(blocks: impl IntoIterator<Item = &'a DetailBlock>) -> Vec<String> {
        blocks
            .into_iter()
            .filter_map(|block| match block {
                DetailBlock::Text(text) => Some(text.as_str()),
                _ => None,
            })
            .flat_map(str::split_whitespace)
            .map(str::to_owned)
            .collect()
    }

    /// A long list of categories is cut between two of them.
    ///
    /// Drawn as rows they take a finger-height band each, and Pride and
    /// Prejudice carries eleven. Placed whole -- which is what a block that
    /// fits nowhere used to get -- the last of them was drawn on the panel
    /// through the "3 of 4" beneath it.
    #[test]
    fn a_long_list_of_categories_is_divided_rather_than_drawn_over_the_page_position() {
        let mut book = publication(
            "Pride and Prejudice",
            vec![text_acquisition("https://x/pp")],
        );
        book.categories = [
            "England -- Fiction",
            "Young women -- Fiction",
            "Love stories",
            "Sisters -- Fiction",
            "Domestic fiction",
            "Courtship -- Fiction",
            "Social classes -- Fiction",
            "Language and Literatures: English literature",
            "Regency fiction",
            "Married people -- Fiction",
            "Class differences -- Fiction",
        ]
        .into_iter()
        .map(|label| Category {
            term: label.to_owned(),
            label: Some(label.to_owned()),
            scheme: None,
        })
        .collect();
        let mut app = Gutenbird {
            view: View::Details,
            open: Some(book),
            complete: true,
            ..Gutenbird::default()
        };
        let context = kobo_sdk::Context::default();
        let publication = app.open.clone().unwrap();
        let blocks = Gutenbird::detail_blocks(&publication);
        let pages = app.detail_pagination(&context, &publication, &blocks);

        let listed: Vec<String> = pages
            .iter()
            .flatten()
            .filter_map(|block| match block {
                DetailBlock::Categories(categories) => Some(categories.clone()),
                _ => None,
            })
            .flatten()
            .map(|category| category.term)
            .collect();
        assert_eq!(
            listed.len(),
            publication.categories.len(),
            "dividing the list lost categories"
        );

        for page in 0..pages.len() {
            app.detail_page = page;
            let errors: Vec<_> = app
                .details_screen(&context)
                .diagnostics(&context.metrics(), &Chrome::with_back(true))
                .issues
                .into_iter()
                .filter(|issue| issue.severity == DiagnosticSeverity::Error)
                .collect();
            assert!(errors.is_empty(), "page {page} does not fit: {errors:?}");
        }
    }

    fn assert_summary_under_cover_pages(name: &str, metrics: DisplayMetrics, repetitions: usize) {
        let long = "This is the summary of a book, written by whoever catalogued it, at \
                    whatever length they felt the book deserved. "
            .repeat(repetitions);
        let mut book = publication(
            "Moby Dick; Or, The Whale",
            vec![text_acquisition("https://x/moby.txt")],
        );
        book.summary = Some(long);
        let mut app = Gutenbird {
            view: View::Details,
            open: Some(book),
            complete: true,
            ..Gutenbird::default()
        };
        app.open_cover = Some(TilePicture::new(PictureHandle(0), 306, 484));
        let runner = AppRunner::with_metrics(Gutenbird::default(), metrics);
        let context = runner.context();
        let publication = app.open.clone().unwrap();
        let blocks = Gutenbird::detail_blocks(&publication);
        let pages = app.detail_pagination(&context, &publication, &blocks);
        assert!(pages.len() > 1, "{name}: a long summary did not page");
        // An empty first page is the cover alone, and is right only when
        // nothing fits beside it. Anything else is the old fault, where a
        // heading moved forward emptied the page and the next one inherited
        // the cover.
        assert!(
            !pages[0].is_empty() || !app.detail_fits(&context, &publication, true, &pages[1][..1]),
            "{name}: the first page emptied, so the second inherited the cover"
        );
        assert_eq!(
            summary_words(pages.iter().flatten()),
            summary_words(blocks.iter()),
            "{name}: dividing the summary lost words"
        );
        for page in 0..pages.len() {
            app.detail_page = page;
            let diagnostics = app
                .details_screen(&context)
                .diagnostics(&metrics, &Chrome::measuring(true));
            let errors = diagnostics
                .issues
                .iter()
                .filter(|issue| issue.severity == DiagnosticSeverity::Error)
                .collect::<Vec<_>>();
            assert!(
                errors.is_empty(),
                "{name}: page {page} does not fit: {errors:?}"
            );
            for text in diagnostics
                .layout
                .nodes
                .iter()
                .filter(|node| node.kind == LayoutKind::Text)
            {
                assert!(
                    text.rect.width <= metrics.readable_width(),
                    "{name}: page {page} uses a {}px summary measure",
                    text.rect.width
                );
            }
        }
    }

    #[test]
    fn a_summary_under_a_cover_is_divided_rather_than_drawn_off_the_panel() {
        assert_summary_under_cover_pages("Clara BW", CLARA_BW_METRICS, 12);
    }

    #[test]
    fn covered_summaries_page_safely_on_every_profile_and_orientation() {
        for profile in kobo_profile::SUPPORTED_PROFILES {
            let portrait = DisplayMetrics {
                width: i32::try_from(profile.width).expect("profile width fits layout"),
                height: i32::try_from(profile.height).expect("profile height fits layout"),
                pixels_per_inch: i32::from(profile.pixels_per_inch),
                text_scale: TextScale::Default,
            };
            for (orientation, metrics) in [
                ("portrait", portrait),
                (
                    "landscape",
                    DisplayMetrics {
                        width: portrait.height,
                        height: portrait.width,
                        ..portrait
                    },
                ),
            ] {
                let name = format!("{} {orientation}", profile.id);
                assert_summary_under_cover_pages(&name, metrics, 20);
            }
        }
    }

    #[test]
    fn every_cover_on_a_shelf_page_is_drawn_whole_between_the_bars() {
        let publications: Vec<Publication> = (0..super::SHELF_PAGE)
            .map(|index| {
                publication(
                    &format!("Book {index}"),
                    vec![epub_acquisition(&format!("https://x/{index}.epub"))],
                )
            })
            .collect();
        let application = app_with_stack(Feed {
            publications,
            ..Feed::default()
        });
        let chrome = Chrome::with_back(true);
        let screen = application.shelf_screen(&kobo_sdk::Context::default());
        let layout = screen.layout_with(&CLARA_BW_METRICS, &chrome);
        let tiles = layout
            .nodes
            .iter()
            .filter(|node| matches!(node.kind, LayoutKind::Tile(..)))
            .collect::<Vec<_>>();
        assert_eq!(
            tiles.len(),
            super::SHELF_PAGE,
            "every book on the page has a tile"
        );
        let floor = CLARA_BW_METRICS.height - CLARA_BW_METRICS.nav_bar_height();
        for tile in &tiles {
            assert!(
                tile.rect.y + tile.rect.height <= floor,
                "a cover runs under the nav bar: {:?} against {floor}",
                tile.rect
            );
        }
        let issues = screen.validate(&CLARA_BW_METRICS);
        assert!(issues.is_empty(), "{issues:?}");
    }

    #[test]
    fn more_keeps_meaning_more_until_the_catalog_runs_out() {
        let page_one = Feed {
            links: vec![Link {
                rel: vec![Relation::Next],
                href: "https://example.org/catalog?page=2".to_owned(),
                media_type: None,
                title: None,
            }],
            publications: vec![publication(
                "One",
                vec![epub_acquisition("https://x/1.epub")],
            )],
            ..Feed::default()
        };
        let mut runner = AppRunner::new(app_with_stack(page_one));
        let commands = runner.action(action_id("shelf-next"));
        let asked = commands.iter().find_map(|command| match command {
            Command::Spawn {
                work: Task::Fetch { url, .. },
                ..
            } => Some(url.clone()),
            _ => None,
        });
        assert_eq!(asked.as_deref(), Some("https://example.org/catalog?page=2"));

        let task = runner.app().task.as_ref().map(|(id, _)| *id).unwrap();
        let page_two = r#"{"publications": [{"metadata": {"title": "Two"}, "links": [{"rel": "http://opds-spec.org/acquisition/open-access", "href": "https://x/2.epub", "type": "application/epub+zip"}]}]}"#;
        runner.task_outcome(task, TaskOutcome::Completed(page_two.as_bytes().to_vec()));
        let entry = runner.app().stack.last().unwrap();
        assert_eq!(
            entry.feed.publications.len(),
            2,
            "the second page did not add to the first"
        );
        assert_eq!(entry.feed.publications[0].title, "One");
        assert_eq!(entry.feed.publications[1].title, "Two");
        assert!(
            entry.next.is_none(),
            "a catalog with no next page still says there is more"
        );
    }

    // -----------------------------------------------------------------
    // Parity: the same catalog, twice
    // -----------------------------------------------------------------

    #[test]
    fn a_gutenberg_book_opens_on_its_own_page_and_one_tap_reads_the_illustrated_edition() {
        let bytes =
            include_bytes!("../../../crates/kobo-opds/tests/fixtures/gutenberg/entry-564.xml");
        let mut app = Gutenbird::default();
        let mut context = Context::default();
        app.took_feed(
            &mut context,
            bytes,
            FeedPurpose::Push { catalog: 0 },
            "https://www.gutenberg.org/ebooks/564.opds".into(),
        );
        assert_eq!(
            app.view,
            View::Details,
            "the two editions were drawn as a shelf"
        );
        let book = app.open.clone().expect("the book is open");
        assert_eq!(book.title, "The Mystery of Edwin Drood");
        let illustrated = "https://www.gutenberg.org/ebooks/564.epub3.images";
        let plain = "https://www.gutenberg.org/ebooks/564.epub.noimages";
        assert_eq!(
            book.best_acquisition().map(|link| link.href.as_str()),
            Some(illustrated)
        );
        // The edition without pictures is still there, one level down.
        let plain_choice = app
            .formats
            .iter()
            .position(|link| link.href == plain)
            .expect("the plain edition is offered under Choose download");
        let mut runner = AppRunner::new(app);
        let commands = runner.action(action_id("read"));
        assert!(commands.iter().any(|command| matches!(command,
            Command::Spawn { work: Task::Fetch { url, .. }, .. } if url == illustrated)));
        runner.app_mut().task = None;
        runner.app_mut().view = View::Details;
        runner.action(action_id("formats"));
        assert_eq!(runner.app().view, View::Formats);
        runner.action(action_id(&format!("format-{plain_choice}")));
        let commands = runner.action(action_id("read"));
        assert!(commands.iter().any(|command| matches!(command,
            Command::Spawn { work: Task::Fetch { url, .. }, .. } if url == plain)));
    }

    #[test]
    fn same_title_shelf_captions_lead_with_the_distinguishing_edition() {
        let mut english = publication("Poems", vec![]);
        english.language = Some("en".into());
        english.authors = vec!["An author".into()];
        let mut french = english.clone();
        french.language = Some("fr".into());
        let books = vec![english.clone(), french.clone()];
        if let Ok(directory) = std::env::var("KOBO_QUALITY_CAPTURE_DIR") {
            kobo_text::install(CLARA_BW_METRICS).unwrap();
            let app = app_with_stack(Feed {
                publications: books.clone(),
                ..Feed::default()
            });
            let context = kobo_sdk::Context::default();
            let screen = app.shelf_screen(&context);
            let metrics = context.metrics();
            let diagnostics = screen.diagnostics(&metrics, &Chrome::with_back(true));
            assert!(!diagnostics
                .issues
                .iter()
                .any(|issue| issue.severity == DiagnosticSeverity::Error));
            let mut surface = kobo_ui::Surface::new(
                usize::try_from(metrics.width).unwrap(),
                usize::try_from(metrics.height).unwrap(),
            );
            kobo_ui::render(&screen, &mut surface, None);
            let png = kobo_image::encode_png_grey(
                u32::try_from(metrics.width).unwrap(),
                u32::try_from(metrics.height).unwrap(),
                &surface.pixels,
            )
            .unwrap();
            std::fs::create_dir_all(&directory).unwrap();
            std::fs::write(
                std::path::Path::new(&directory).join("language-choices.png"),
                png,
            )
            .unwrap();
        }
        assert_eq!(
            super::publication_caption(&english, &books, Some("Library")),
            "English · An author · Library"
        );
        assert_eq!(
            super::publication_caption(&french, &books, None),
            "French · An author"
        );
        assert_eq!(
            super::publication_caption(&english, &[english.clone()], None),
            "An author"
        );
        french.language = None;
        let books = vec![english.clone(), french.clone()];
        assert!(
            super::publication_caption(&french, &books, None).starts_with("Language not listed")
        );
        let mut later = english.clone();
        later.issued = Some("2020".into());
        let books = vec![english, later.clone()];
        assert!(super::publication_caption(&later, &books, None).starts_with("2020"));
    }

    #[test]
    fn edition_label_matches_the_download_and_preserves_language_variants() {
        let mut book = publication(
            "Example",
            vec![
                text_acquisition("https://x/book.txt"),
                epub_acquisition("https://x/book.epub"),
            ],
        );
        book.language = Some("en".into());
        assert_eq!(
            super::selected_edition(&book).as_deref(),
            Some("English · EPUB")
        );
        book.language = Some("pt-BR".into());
        assert_eq!(
            super::selected_edition(&book).as_deref(),
            Some("Portuguese (pt-BR) · EPUB")
        );
        book.acquisition = vec![text_acquisition("https://x/book.txt")];
        book.language = Some("qaa".into());
        assert_eq!(
            super::selected_edition(&book).as_deref(),
            Some("qaa · Plain text")
        );
        book.acquisition.clear();
        assert!(super::selected_edition(&book).is_none());
    }

    #[test]
    fn catalog_metadata_is_not_presented_as_the_book_summary() {
        let fixture =
            include_bytes!("../../../crates/kobo-opds/tests/fixtures/gutenberg/entry-564.xml");
        let feed = kobo_opds::parse(fixture, "https://www.gutenberg.org/ebooks/564.opds").unwrap();
        assert!(!feed.publications.is_empty());
        for book in &feed.publications {
            let original = book.summary.as_deref().unwrap();
            let (summary, edition) = super::description_parts(original);
            assert!(
                summary.starts_with("\"The Mystery of Edwin Drood\""),
                "{summary}"
            );
            assert!(summary.contains("automatically generated summary"));
            assert!(!summary.contains("EBook No.:"));
            assert!(!summary.contains("Downloads:"));
            if original.contains("This edition had all images removed.") {
                assert_eq!(edition, Some("This edition had all images removed."));
            }
        }
        if std::env::var_os("KOBO_QUALITY_CAPTURE_DIR").is_some() {
            kobo_text::install(CLARA_BW_METRICS).expect("install runtime fonts for capture");
        }
        let book = feed.publications[0].clone();
        let mut app = Gutenbird {
            view: View::Details,
            open: Some(book.clone()),
            complete: true,
            ..Gutenbird::default()
        };
        let context = kobo_sdk::Context::default();
        let blocks = Gutenbird::detail_blocks(&book);
        let pages = app.detail_pagination(&context, &book, &blocks);
        for page in 0..pages.len() {
            app.detail_page = page;
            let screen = app.details_screen(&context);
            let diagnostics = screen.diagnostics(&context.metrics(), &Chrome::with_back(true));
            assert!(!diagnostics
                .issues
                .iter()
                .any(|issue| issue.severity == DiagnosticSeverity::Error));
            if let Ok(directory) = std::env::var("KOBO_QUALITY_CAPTURE_DIR") {
                let metrics = context.metrics();
                let mut surface = kobo_ui::Surface::new(
                    usize::try_from(metrics.width).unwrap(),
                    usize::try_from(metrics.height).unwrap(),
                );
                kobo_ui::render(&screen, &mut surface, None);
                let png = kobo_image::encode_png_grey(
                    u32::try_from(metrics.width).unwrap(),
                    u32::try_from(metrics.height).unwrap(),
                    &surface.pixels,
                )
                .unwrap();
                std::fs::create_dir_all(&directory).unwrap();
                std::fs::write(
                    std::path::Path::new(&directory).join(format!("detail-{}.png", page + 1)),
                    png,
                )
                .unwrap();
            }
        }
        let ordinary = "Title: a story about a librarian\n\nSummary: this is ordinary prose.";
        assert_eq!(super::description_parts(ordinary), (ordinary, None));
        let unlabeled = "A novel.\n\nA second paragraph.";
        assert_eq!(super::description_parts(unlabeled), (unlabeled, None));
    }

    const PARITY_ATOM: &str = include_str!("../tests/fixtures/parity-1.2.xml");
    const PARITY_JSON: &str = include_str!("../tests/fixtures/parity-2.0.json");

    fn parity_app(source: &str) -> Gutenbird {
        let feed = kobo_opds::parse(source.as_bytes(), "https://parity.example/catalog")
            .expect("both fixtures parse");
        app_with_stack(feed)
    }

    #[test]
    fn the_shelf_drawn_from_a_1_2_catalog_and_a_2_0_catalog_reads_the_same() {
        let atom = parity_app(PARITY_ATOM);
        let json = parity_app(PARITY_JSON);
        let atom_text = screen_text(&atom.shelf_screen(&Context::default()));
        let json_text = screen_text(&json.shelf_screen(&Context::default()));
        assert_eq!(atom_text, json_text);
    }

    #[test]
    fn a_books_details_drawn_from_either_version_read_the_same() {
        let atom = parity_app(PARITY_ATOM);
        let json = parity_app(PARITY_JSON);
        let atom_book = Gutenbird {
            open: atom.stack[0].feed.publications.first().cloned(),
            complete: true,
            ..Gutenbird::default()
        };
        let json_book = Gutenbird {
            open: json.stack[0].feed.publications.first().cloned(),
            complete: true,
            ..Gutenbird::default()
        };
        let context = Context::default();
        assert_eq!(
            screen_text(&atom_book.details_screen(&context)),
            screen_text(&json_book.details_screen(&context))
        );
    }

    #[test]
    fn the_search_screen_offers_the_same_field_whichever_version_supplied_the_template() {
        let atom_feed = kobo_opds::parse(PARITY_ATOM.as_bytes(), BASE).expect("parses");
        let json_feed = kobo_opds::parse(PARITY_JSON.as_bytes(), BASE).expect("parses");
        let atom_link = atom_feed.search().cloned().expect("a search link");
        let json_link = json_feed.search().cloned().expect("a search link");
        let atom_way = SearchWay::Direct(atom_link);
        let json_way = SearchWay::Direct(json_link);
        assert_eq!(atom_way.expand("dickens"), json_way.expand("dickens"));

        let mut atom_app = Gutenbird::default();
        atom_app.catalogs[0].search = SearchState::Known(atom_way);
        atom_app.view = View::Search;
        let mut json_app = Gutenbird::default();
        json_app.catalogs[0].search = SearchState::Known(json_way);
        json_app.view = View::Search;
        assert_eq!(
            screen_text(&atom_app.search_screen()),
            screen_text(&json_app.search_screen())
        );
    }

    #[test]
    fn no_screen_anywhere_names_the_version_it_is_talking_to() {
        for source in [PARITY_ATOM, PARITY_JSON] {
            let app = parity_app(source);
            let text = screen_text(&app.shelf_screen(&Context::default())).join(" ");
            assert!(
                !text.contains("OPDS"),
                "the shelf mentioned the protocol: {text}"
            );
            assert!(
                !text.contains("1.2") && !text.contains("2.0"),
                "the shelf named a version: {text}"
            );
        }
    }
    #[test]
    fn a_book_too_large_for_this_device_is_refused_before_it_is_downloaded() {
        // Gutenberg's illustrated Pride and Prejudice is twenty-four
        // megabytes, and taking it took the device down: a zip is parsed
        // whole, so the book, the blocks and the pictures are all in memory
        // at once on a reader with 448 MB shared with the firmware.
        let feed = Feed {
            publications: vec![
                publication(
                    "Pride and Prejudice",
                    vec![sized_epub(
                        "https://gutenberg.example/1342.epub3.images",
                        24_835_612,
                    )],
                ),
                publication(
                    "Pride and Prejudice",
                    vec![sized_epub(
                        "https://gutenberg.example/1342.epub.noimages",
                        558_547,
                    )],
                ),
            ],
            ..Feed::default()
        };
        // The pair opens as the edition that fits, and the one that does not
        // is not offered at all.
        let chosen = Gutenbird::resolve_entry(&feed).expect("one book, not a shelf of two");
        assert!(chosen
            .acquisition
            .iter()
            .all(|link| link.href.ends_with(".noimages")));
        let mut runner = AppRunner::new(Gutenbird {
            open: Some(feed.publications[0].clone()),
            view: View::Details,
            ..Gutenbird::default()
        });
        let commands = runner.action(action_id("read"));
        assert!(!commands
            .iter()
            .any(|command| matches!(command, Command::Spawn { .. })));
        assert!(runner
            .app()
            .failed
            .as_deref()
            .unwrap()
            .contains("too large"));
        runner.app_mut().open = Some(chosen);
        let commands = runner.action(action_id("read"));
        assert!(commands.iter().any(|command| matches!(command,
            Command::Spawn { work: Task::Fetch { url, .. }, .. } if url.ends_with(".noimages"))));
    }

    #[test]
    fn the_illustrated_edition_is_taken_when_it_fits_and_the_other_stays_a_download_choice() {
        let feed = Feed {
            publications: vec![
                publication(
                    "Emma",
                    vec![sized_epub(
                        "https://gutenberg.example/1.noimages.epub",
                        500_000,
                    )],
                ),
                publication(
                    "Emma",
                    vec![sized_epub(
                        "https://gutenberg.example/1.images.epub",
                        3_000_000,
                    )],
                ),
            ],
            ..Feed::default()
        };
        let book = Gutenbird::resolve_entry(&feed).expect("one book, not a shelf of two");
        assert_eq!(
            book.best_acquisition().map(|link| link.href.as_str()),
            Some("https://gutenberg.example/1.images.epub")
        );
        assert!(book
            .acquisition
            .iter()
            .any(|link| link.href == "https://gutenberg.example/1.noimages.epub"));
    }

    #[test]
    fn an_edition_that_states_no_size_is_still_offered() {
        // An unstated size is unknown rather than enormous, and most catalogs
        // decline to measure themselves. The bytes are still counted as they
        // arrive, which is the check that cannot be lied to.
        let feed = Feed {
            publications: vec![publication(
                "Emma",
                vec![epub_acquisition("https://catalog.example/emma.epub")],
            )],
            ..Feed::default()
        };
        assert!(Gutenbird::resolve_entry(&feed).is_some());
    }

    #[test]
    fn a_tile_keeps_its_place_while_its_picture_is_looked_for() {
        // The tile is drawn from what the entry already said and stays
        // exactly where it is. Moving books into a second collection gave the
        // page two paginations, drew every row whether it fitted or not, and
        // left everything past the first screenful unreachable on a panel
        // that does not scroll.
        let mut runner = AppRunner::new(Gutenbird::default());
        let feed = Feed {
            navigation: vec![
                navigation("Pride and Prejudice", "https://gutenberg.example/1342.opds"),
                navigation("Moby Dick", "https://gutenberg.example/2701.opds"),
            ],
            ..Feed::default()
        };
        runner.app_mut().stack = vec![StackEntry::fresh(
            feed,
            "https://gutenberg.example/".to_owned(),
        )];
        let mut context = runner.context();
        runner.app_mut().took_hydration(
            &mut context,
            ENTRY_DOCUMENT.as_bytes(),
            "https://gutenberg.example/1342.opds",
        );
        let entry = runner.app().stack.last().expect("a shelf");
        assert_eq!(entry.feed.navigation.len(), 2, "the tile left the grid");
        assert!(
            entry.feed.publications.is_empty(),
            "a second collection appeared"
        );
        assert_eq!(
            entry.nav_covers.len(),
            2,
            "no room was kept for the pictures"
        );
    }

    #[test]
    fn a_navigation_feed_is_paged_by_what_it_actually_holds() {
        // The page count came from the publications, so a feed of twenty
        // navigation entries and no publications said "1 of 1" and drew all
        // twenty.
        let feed = Feed {
            navigation: (0..20)
                .map(|n| navigation(&format!("Book {n}"), &format!("https://x/{n}.opds")))
                .collect(),
            ..Feed::default()
        };
        let entry = StackEntry::fresh(feed, "https://x/".to_owned());
        assert_eq!(
            super::shelf_pages(&entry),
            4,
            "twenty entries, six to a page"
        );
    }

    #[test]
    fn a_tile_that_is_a_list_rather_than_a_book_gets_no_picture() {
        // "Authors" and "Subjects" sit among the books in a Gutenberg search
        // answer. They stay tiles and keep their glyph, because there is
        // nothing in the address to tell them apart and following them is how
        // this finds out.
        let mut runner = AppRunner::new(Gutenbird::default());
        let feed = Feed {
            navigation: vec![navigation(
                "Authors",
                "https://gutenberg.example/authors.opds",
            )],
            ..Feed::default()
        };
        runner.app_mut().stack = vec![StackEntry::fresh(
            feed,
            "https://gutenberg.example/".to_owned(),
        )];
        let mut context = runner.context();
        runner.app_mut().took_hydration(
            &mut context,
            NAVIGATION_DOCUMENT.as_bytes(),
            "https://gutenberg.example/authors.opds",
        );
        let entry = runner.app().stack.last().expect("a shelf");
        assert_eq!(entry.feed.navigation.len(), 1);
        assert!(entry.nav_covers[0].is_none(), "a list was given a cover");
    }

    #[test]
    fn a_tap_outranks_the_shelf_filling_its_own_tiles() {
        // Filling tiles occupies a lane, and on a catalog whose entries are
        // slow it occupies one continuously. Every tap was then refused with
        // "too much is already in flight", so the application looked frozen
        // while it was busy on the reader's behalf and ignoring them.
        let mut runner = AppRunner::new(Gutenbird::default());
        runner.app_mut().filling.push((
            kobo_sdk::TaskId(77),
            FillStage::Entry {
                href: "https://gutenberg.example/1342.opds".to_owned(),
            },
        ));
        let mut context = runner.context();
        runner.app_mut().follow(
            &mut context,
            "https://gutenberg.example/latest.opds".to_owned(),
        );
        let awaiting = runner.app().task.clone();
        assert!(
            matches!(awaiting, Some((_, Awaiting::Feed(..)))),
            "the shelf's own work kept the lane: {awaiting:?}"
        );
        assert!(
            runner.app().filling.is_empty(),
            "a page the reader has left was still being filled in"
        );
    }

    #[test]
    fn the_shelf_does_not_fill_tiles_while_a_book_is_downloading() {
        // A book wants every lane there is, and a picture for a tile nobody
        // is looking at is not worth one of them.
        let mut runner = AppRunner::new(Gutenbird::default());
        runner.app_mut().view = View::Details;
        let feed = Feed {
            navigation: vec![navigation("A Book", "https://gutenberg.example/1.opds")],
            ..Feed::default()
        };
        runner.app_mut().stack = vec![StackEntry::fresh(
            feed,
            "https://gutenberg.example/".to_owned(),
        )];
        let mut context = runner.context();
        runner.app_mut().hydrate_visible(&mut context);
        assert!(runner.app().filling.is_empty(), "it went looking anyway");
    }

    /// One book, as a catalog's own entry document states it.
    const ENTRY_DOCUMENT: &str = r#"<?xml version="1.0"?>
<feed xmlns="http://www.w3.org/2005/Atom">
  <title>Pride and Prejudice</title>
  <entry>
    <title>Pride and Prejudice</title>
    <author><name>Austen, Jane</name></author>
    <link rel="http://opds-spec.org/acquisition" type="application/epub+zip"
          href="https://gutenberg.example/1342.epub"/>
    <link rel="http://opds-spec.org/image" type="image/jpeg"
          href="https://gutenberg.example/1342.cover.jpg"/>
  </entry>
</feed>"#;

    /// A list of somewhere else to go, which is not a book.
    const NAVIGATION_DOCUMENT: &str = r#"<?xml version="1.0"?>
<feed xmlns="http://www.w3.org/2005/Atom">
  <title>Authors</title>
  <entry>
    <title>Austen, Jane</title>
    <link rel="subsection" type="application/atom+xml;profile=opds-catalog"
          href="https://gutenberg.example/author/68.opds"/>
  </entry>
  <entry>
    <title>Dickens, Charles</title>
    <link rel="subsection" type="application/atom+xml;profile=opds-catalog"
          href="https://gutenberg.example/author/37.opds"/>
  </entry>
</feed>"#;
}

#[cfg(test)]
mod large_text_tests {
    use super::*;
    #[test]
    fn a_gutenberg_book_page_keeps_read_reachable_at_largest_text() {
        let metrics = kobo_sdk::DisplayMetrics {
            text_scale: kobo_ui::TextScale::Largest,
            ..kobo_sdk::CLARA_BW_METRICS
        };
        let runner = kobo_sdk::AppRunner::with_metrics(Gutenbird::default(), metrics);
        let mut app = Gutenbird::default();
        let mut context = runner.context();
        app.took_feed(
            &mut context,
            include_bytes!("../../../crates/kobo-opds/tests/fixtures/gutenberg/entry-564.xml"),
            FeedPurpose::Push { catalog: 0 },
            "https://www.gutenberg.org/ebooks/564.opds".into(),
        );
        assert_eq!(app.view, View::Details);
        let screen = app.details_screen(&context);
        let diagnostics = screen.diagnostics(&metrics, &Chrome::measuring(true));
        assert!(!diagnostics.has_errors(), "{:?}", diagnostics.issues);
        assert!(diagnostics
            .layout
            .rect_of_action(action_id("read"))
            .is_some());
    }
    #[test]
    fn loading_placeholder_fits_the_small_panel_at_largest_text() {
        let metrics = kobo_sdk::DisplayMetrics {
            text_scale: kobo_ui::TextScale::Largest,
            ..kobo_sdk::CLARA_BW_METRICS
        };
        let mut runner = kobo_sdk::AppRunner::with_metrics(Gutenbird::default(), metrics);
        runner.start();
        let screen = runner.app().shelf_screen(&runner.context());
        let diagnostics = screen.diagnostics(&metrics, &Chrome::measuring(true));
        assert!(!diagnostics.has_errors(), "{:?}", diagnostics.issues);
    }
}

#[cfg(test)]
mod device_tests {
    use super::*;
    use kobo_sdk::{AppRunner, Command, StoreRequest};
    use kobo_ui::CLARA_BW_METRICS;

    const BLOB: &str = "book-0000abcd";
    const BOOK: &[u8] = b"A short kept book.\n\nWith a second paragraph of it.";

    fn record(blob: &str, title: &str) -> OnDevice {
        OnDevice {
            blob: blob.to_owned(),
            title: title.to_owned(),
            authors: "Jane Austen".to_owned(),
            href: format!("https://www.gutenberg.org/ebooks/{blob}.epub"),
            media_type: "application/epub+zip".to_owned(),
        }
    }

    fn text(screen: &kobo_sdk::Screen) -> String {
        screen
            .layout_with(&CLARA_BW_METRICS, &Chrome::with_back(true))
            .nodes
            .iter()
            .flat_map(|node| node.text_lines.clone())
            .collect::<Vec<_>>()
            .join(" ")
    }

    fn saved(commands: &[Command], wanted: &str) -> Option<Vec<u8>> {
        commands.iter().find_map(|command| match command {
            Command::Store(StoreRequest::Save { key, value }) if key == wanted => {
                Some(value.clone())
            }
            _ => None,
        })
    }

    fn forgot(commands: &[Command], wanted: &str) -> bool {
        commands.iter().any(|command| {
            matches!(command, Command::Store(StoreRequest::Forget { key }) if key == wanted)
        })
    }

    fn read_from_shelf(commands: &[Command], wanted: &str) -> bool {
        commands.iter().any(|command| {
            matches!(command, Command::Store(StoreRequest::ShelfRead { name, .. }) if name == wanted)
        })
    }

    fn the_shelf_answers(runner: &mut AppRunner<Gutenbird>, blob: &str) -> Vec<Command> {
        runner.store_result(StoreResult::ShelfRead {
            name: blob.to_owned(),
            offset: 0,
            bytes: BOOK.to_vec(),
            size: u32::try_from(BOOK.len()).unwrap(),
        })
    }

    /// An application with two books kept: one it has a record of and one
    /// kept before records existed.
    fn keeping_two() -> Gutenbird {
        Gutenbird {
            stored: [
                (BLOB.to_owned(), 2 * 1024 * 1024),
                ("book-0000ffff".to_owned(), 300 * 1024),
            ]
            .into_iter()
            .collect(),
            stored_known: true,
            library: vec![record(BLOB, "Pride and Prejudice")],
            library_known: true,
            ..Gutenbird::default()
        }
    }

    #[test]
    fn the_first_screen_says_what_is_ready_offline_and_leads_to_it() {
        let mut runner = AppRunner::new(Gutenbird {
            view: View::Catalogs,
            ..keeping_two()
        });
        let home = text(&runner.app().catalogs_screen(&runner.context()));
        assert!(home.contains("On this device"), "{home}");
        assert!(home.contains("Ready offline: 2 books, 2.3 MB"), "{home}");
        runner.action(action_id("device"));
        assert_eq!(runner.app().view, View::Device);
        runner.action(kobo_sdk::ActionId::BACK);
        assert_eq!(runner.app().view, View::Catalogs);
    }

    #[test]
    fn the_catalog_list_offers_no_test_catalog_and_shows_no_addresses() {
        let app = Gutenbird {
            view: View::Catalogs,
            ..Gutenbird::default()
        };
        assert!(app
            .catalogs
            .iter()
            .all(|catalog| !catalog.root.contains("test.opds.io")));
        let home = text(&app.catalogs_screen(&AppRunner::new(Gutenbird::default()).context()));
        assert!(!home.contains("https://"), "{home}");
        assert!(home.contains("Project Gutenberg"), "{home}");
    }

    #[test]
    fn kept_books_are_listed_by_name_author_and_size_newest_first() {
        let mut app = keeping_two();
        app.stored.insert("book-00001111".to_owned(), 600 * 1024);
        app.library.push(record("book-00001111", "Emma"));
        let books = app.device_books();
        let titles: Vec<&str> = books.iter().map(device_title).collect();
        assert_eq!(
            titles,
            ["Emma", "Pride and Prejudice", "Book downloaded earlier"]
        );
        let list = text(&app.device_screen(&AppRunner::new(Gutenbird::default()).context()));
        assert!(list.contains("Jane Austen \u{b7} 2.0 MB"), "{list}");
        assert!(list.contains("300 KB"), "{list}");
    }

    #[test]
    fn a_device_with_no_books_says_how_one_gets_there() {
        let app = Gutenbird {
            stored_known: true,
            ..Gutenbird::default()
        };
        let list = text(&app.device_screen(&AppRunner::new(Gutenbird::default()).context()));
        assert!(
            list.contains("Open a book in a catalog and tap Read."),
            "{list}"
        );
    }

    #[test]
    fn a_kept_book_saves_the_passage_and_handle_adjustments_with_its_place() {
        use kobo_read::action;

        let mut runner = AppRunner::new(keeping_two());
        runner.action(action_id("device"));
        runner.action(action_id("device-0"));
        the_shelf_answers(&mut runner, BLOB);
        let screen = runner.app().reading_screen(&runner.context());
        assert!(screen.sweep);
        let hold = screen.hold.unwrap();
        assert_eq!(hold, action_id(action::HOLD));
        let page = screen.layout_for(&CLARA_BW_METRICS);
        let place = place_for(BLOB).unwrap();
        let commands = runner.text_sweep(hold, page.sweep_between(0, 1).unwrap());
        let first = Memory::decode(&saved(&commands, &place).unwrap());
        assert_eq!(first.annotations.len(), 1);
        let menu = runner.app().reading_screen(&runner.context());
        let handles = menu
            .layout_for(&CLARA_BW_METRICS)
            .selection_handles
            .unwrap();
        assert_eq!(handles.action, action_id(action::SELECTED));
        let wider = page.sweep_between(0, 3).unwrap();
        let commands = runner.text_sweep(handles.action, wider);
        let changed = Memory::decode(&saved(&commands, &place).unwrap());
        assert_eq!(changed.annotations.len(), 1);
        let original = first.annotations.values().next().unwrap();
        let adjusted = &changed.annotations[&original.id];
        assert_ne!(adjusted.range, original.range);
        assert_eq!(adjusted.range.end.offset, wider.end.offset);
    }

    #[test]
    fn a_kept_book_opens_from_the_device_list_without_asking_the_network() {
        let mut runner = AppRunner::new(Gutenbird {
            view: View::Catalogs,
            ..keeping_two()
        });
        runner.action(action_id("device"));
        let commands = runner.action(action_id("device-0"));
        assert!(read_from_shelf(&commands, BLOB));
        assert!(!commands
            .iter()
            .any(|command| matches!(command, Command::Spawn { .. })));
        let commands = the_shelf_answers(&mut runner, BLOB);
        assert_eq!(runner.app().view, View::Reading);
        assert_eq!(
            saved(&commands, READING_KEY),
            Some(BLOB.as_bytes().to_vec())
        );
        // The reader's own way out goes back to the list it was opened from.
        let commands = runner.action(kobo_sdk::ActionId::BACK);
        assert_eq!(runner.app().view, View::Device);
        assert!(forgot(&commands, READING_KEY));
    }

    #[test]
    fn coming_back_to_the_application_reopens_the_book_that_was_open() {
        let mut runner = AppRunner::new(Gutenbird::default());
        let started = runner.start();
        let catalog = started
            .iter()
            .find_map(|command| match command {
                Command::Spawn { task, .. } => Some(*task),
                _ => None,
            })
            .expect("the last catalog is asked for while the device answers");
        runner.store_result(StoreResult::Shelf(vec![(BLOB.to_owned(), 4096)]));
        runner.store_result(StoreResult::Loaded {
            key: LIBRARY_KEY.to_owned(),
            value: Some(encode_library(&[record(BLOB, "Pride and Prejudice")])),
        });
        let commands = runner.store_result(StoreResult::Loaded {
            key: READING_KEY.to_owned(),
            value: Some(BLOB.as_bytes().to_vec()),
        });
        assert!(commands.contains(&Command::Cancel(catalog)));
        assert!(read_from_shelf(&commands, BLOB));
        the_shelf_answers(&mut runner, BLOB);
        assert_eq!(runner.app().view, View::Reading);
        assert_eq!(
            runner.app().open.as_ref().map(|book| book.title.as_str()),
            Some("Pride and Prejudice")
        );
        runner.action(kobo_sdk::ActionId::BACK);
        assert_eq!(runner.app().view, View::Device);
        runner.action(kobo_sdk::ActionId::BACK);
        assert_eq!(runner.app().view, View::Catalogs);
    }

    #[test]
    fn a_book_is_not_reopened_over_a_screen_the_owner_has_already_left() {
        let mut runner = AppRunner::new(Gutenbird::default());
        runner.start();
        runner.action(action_id("catalogs"));
        runner.store_result(StoreResult::Shelf(vec![(BLOB.to_owned(), 4096)]));
        runner.store_result(StoreResult::Loaded {
            key: LIBRARY_KEY.to_owned(),
            value: None,
        });
        let commands = runner.store_result(StoreResult::Loaded {
            key: READING_KEY.to_owned(),
            value: Some(BLOB.as_bytes().to_vec()),
        });
        assert!(!read_from_shelf(&commands, BLOB));
        assert_eq!(runner.app().view, View::Catalogs);
    }

    #[test]
    fn a_book_that_has_left_the_device_is_not_reopened_and_is_forgotten() {
        let mut runner = AppRunner::new(Gutenbird::default());
        runner.start();
        runner.store_result(StoreResult::Shelf(Vec::new()));
        runner.store_result(StoreResult::Loaded {
            key: LIBRARY_KEY.to_owned(),
            value: None,
        });
        let commands = runner.store_result(StoreResult::Loaded {
            key: READING_KEY.to_owned(),
            value: Some(BLOB.as_bytes().to_vec()),
        });
        assert!(forgot(&commands, READING_KEY));
        assert_eq!(runner.app().view, View::Shelf);
    }

    #[test]
    fn a_book_leaves_the_device_only_after_the_owner_confirms() {
        let mut runner = AppRunner::new(Gutenbird {
            view: View::Catalogs,
            ..keeping_two()
        });
        runner.action(action_id("device"));
        runner.action(action_id("device-menu-0"));
        runner.action(action_id("device-remove"));
        assert_eq!(runner.app().view, View::RemoveBook);
        let question = text(&runner.app().remove_screen());
        assert!(question.contains("Pride and Prejudice"), "{question}");
        let commands = runner.action(action_id("remove-keep"));
        assert_eq!(runner.app().view, View::Device);
        assert!(!commands
            .iter()
            .any(|command| matches!(command, Command::Store(StoreRequest::ShelfRemove { .. }))));
        runner.action(action_id("device-menu-0"));
        runner.action(action_id("device-remove"));
        let commands = runner.action(action_id("remove-confirm"));
        assert_eq!(runner.app().view, View::Device);
        assert!(commands.iter().any(|command| matches!(
            command,
            Command::Store(StoreRequest::ShelfRemove { name }) if name == BLOB
        )));
        let records = saved(&commands, LIBRARY_KEY).expect("the records were written back");
        assert!(decode_library(&records).is_empty());
        assert!(!runner.app().stored.contains_key(BLOB));
    }

    #[test]
    fn a_finished_download_is_recorded_with_its_title_and_its_real_size() {
        let book = Publication {
            authors: vec!["Jane Austen".to_owned()],
            ..OnDevice {
                title: "Emma".to_owned(),
                ..record("book-00000000", "Emma")
            }
            .publication()
        };
        let href = book.best_acquisition().unwrap().href.clone();
        let (blob, _) = book_keys(&book).unwrap();
        let mut runner = AppRunner::new(Gutenbird {
            open: Some(book),
            library_known: true,
            download: Some(Download {
                url: href.clone(),
                kind: DownloadKind::Text,
                bytes: BOOK.to_vec(),
                total: None,
            }),
            complete: true,
            ..Gutenbird::default()
        });
        let mut context = runner.context();
        runner.app_mut().keep_book(&mut context);
        let commands = runner.store_result(StoreResult::ShelfWritten {
            name: blob.clone(),
            size: u32::try_from(BOOK.len()).unwrap(),
        });
        assert_eq!(
            runner.app().stored.get(&blob).copied(),
            Some(u32::try_from(BOOK.len()).unwrap())
        );
        let records = decode_library(&saved(&commands, LIBRARY_KEY).expect("recorded"));
        assert_eq!(records.len(), 1);
        assert_eq!(records[0].title, "Emma");
        assert_eq!(records[0].authors, "Jane Austen");
        assert_eq!(records[0].href, href);
    }

    #[test]
    fn a_book_kept_before_titles_were_recorded_is_named_the_next_time_it_is_opened() {
        let book = record("book-00000000", "Emma").publication();
        let (blob, _) = book_keys(&book).unwrap();
        let mut runner = AppRunner::new(Gutenbird {
            view: View::Details,
            open: Some(book),
            stored: [(blob.clone(), 4096)].into_iter().collect(),
            stored_known: true,
            library_known: true,
            ..Gutenbird::default()
        });
        assert_eq!(
            runner.app().device_books().first().map(device_title),
            Some("Book downloaded earlier")
        );
        let commands = runner.action(action_id("read"));
        assert!(read_from_shelf(&commands, &blob));
        let commands = the_shelf_answers(&mut runner, &blob);
        let records = decode_library(&saved(&commands, LIBRARY_KEY).expect("named"));
        assert_eq!(records.len(), 1);
        assert_eq!(records[0].blob, blob);
        assert_eq!(
            runner.app().device_books().first().map(device_title),
            Some("Emma")
        );
    }

    #[test]
    fn a_catalog_page_that_lands_after_the_owner_left_does_not_pull_them_back() {
        let mut runner = AppRunner::new(Gutenbird::default());
        let started = runner.start();
        let first = started
            .iter()
            .find_map(|command| match command {
                Command::Spawn { task, .. } => Some(*task),
                _ => None,
            })
            .expect("the catalog is asked for at start");
        let commands = runner.action(action_id("catalogs"));
        assert!(commands.contains(&Command::Cancel(first)));
        runner.action(action_id("device"));
        assert_eq!(runner.app().view, View::Device);
        runner.task_outcome(
            first,
            TaskOutcome::Completed(
                br#"{"metadata": {"title": "Late"}, "navigation": []}"#.to_vec(),
            ),
        );
        assert_eq!(runner.app().view, View::Device);
        runner.action(kobo_sdk::ActionId::BACK);
        assert_eq!(runner.app().view, View::Catalogs);
        // Back on the shelf that was left empty, the catalog is asked for
        // again rather than the shelf saying there is nothing in it.
        let commands = runner.action(kobo_sdk::ActionId::BACK);
        assert_eq!(runner.app().view, View::Shelf);
        assert!(commands
            .iter()
            .any(|command| matches!(command, Command::Spawn { .. })));
    }

    #[test]
    fn back_from_a_catalog_that_is_one_book_does_not_open_the_book_again() {
        let mut runner = AppRunner::new(Gutenbird::default());
        let started = runner.start();
        let root = started
            .iter()
            .find_map(|command| match command {
                Command::Spawn { task, .. } => Some(*task),
                _ => None,
            })
            .expect("the catalog is asked for at start");
        let one_book = r#"{"metadata": {"title": "One"}, "publications": [{"metadata": {"title": "Only"}, "links": [{"rel": "http://opds-spec.org/acquisition/open-access", "href": "https://www.gutenberg.org/only.epub", "type": "application/epub+zip"}]}]}"#;
        runner.task_outcome(root, TaskOutcome::Completed(one_book.as_bytes().to_vec()));
        assert_eq!(runner.app().view, View::Details);
        let commands = runner.action(kobo_sdk::ActionId::BACK);
        assert_eq!(runner.app().view, View::Shelf);
        assert!(!commands
            .iter()
            .any(|command| matches!(command, Command::Spawn { .. })));
        runner.action(kobo_sdk::ActionId::BACK);
        assert_eq!(runner.app().view, View::Catalogs);
    }

    #[test]
    fn records_of_kept_books_survive_being_written_and_read_back() {
        let mut tabbed = record(BLOB, "A title\twith a tab");
        let books = vec![tabbed.clone(), record("book-00000001", "Emma")];
        let decoded = decode_library(&encode_library(&books));
        tabbed.title = "A title with a tab".to_owned();
        assert_eq!(decoded, vec![tabbed, record("book-00000001", "Emma")]);
        assert!(decode_library(b"book-1\tonly two fields\n").is_empty());
        assert!(decode_library(b"not-a-book\tT\tA\t\t\n").is_empty());
    }
}
