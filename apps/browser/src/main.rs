//! Browse: a reader's web browser for Cobalt.
//!
//! Read locally, load a snapshot or interact with a tab on a paired computer.

#[cfg(target_env = "musl")]
#[global_allocator]
static MEMORY: kobo_spare::Spare<dlmalloc::GlobalDlmalloc> =
    kobo_spare::Spare::new(dlmalloc::GlobalDlmalloc, room::SPARE);

use std::collections::BTreeMap;
use std::process::ExitCode;
use std::sync::Arc;

use kobo_browser_core::address;
use kobo_browser_core::fetch::{self, Failure, Kind};
use kobo_browser_core::library::{Library, Place};
use kobo_browser_core::{Go, History};
use kobo_page::net::{Request, Site};
use kobo_sdk::keyboard::Typing;
use kobo_sdk::{
    action_id, ActionId, Context, DisplayMetrics, Glyph, Header, Heartbeat, KoboApp, ScreenBuilder,
    StoreResult, Task, TaskError, TaskId, TaskOutcome,
};
use kobo_web_document::{Document, Field, Limits, Url};
use kobo_web_layout::{
    link_action, page_screen_with_address, picture_handle, pieces, Paginator, Piece,
};
use sites::Sites;

mod agent;
mod archive;
#[cfg(test)]
mod arrival_observation;
mod arrival_prep;
#[cfg(test)]
mod arrival_prep_tests;
#[cfg(test)]
mod arrival_timing;
mod browser_chrome;
mod bundled_pair_adapter;
mod css_stage;
mod decoder;
mod downloads;
mod estimate;
#[cfg(test)]
mod exchange_tests;
mod filling;
mod filling_in;
mod forms;
mod fresh;
mod glass;
mod handoff;
#[cfg(test)]
mod hn_tests;
mod image_supply;
mod inline_field;
mod jar;
mod keys;
mod left;
mod left_out;
mod listening;
mod live;
mod local_art;
mod native_font_adapter;
mod page_images;
mod page_mode;
#[allow(dead_code)] // Page view compiles ahead of the view switch that installs it.
mod page_view;
mod pictures;
mod reader_mode;
mod renderer;
mod room;
mod rules;
#[cfg(test)]
mod s0_native;
mod saved;
mod scripted;
mod search;
mod sheet_supply;
mod shelved;
mod sites;
mod sockets;
mod start_page;
mod svg_image;
mod who;
mod wikipedia;
use css_stage::CssStage;
use inline_field::InlineField;
use pictures::Pictures;
use saved::{Heard, Saved};

/// Where the choice about advertising and tracking is kept.
const BLOCKS_ADS: &str = "browser-block-ads";
/// Kept once somebody has read that Browse is still new.
const KNOWS_NEW: &str = "browser-knows-new";
/// How a form without files is sent.
const FORM: &str = "application/x-www-form-urlencoded";

/// Where the sample pages live. `.invalid` can never be a real host, so a
/// sample address can never be confused with a page on the web.
const SAMPLES: &str = "https://samples.browse.invalid/";

/// Pages made per background step. A page of a long article took about 10 ms
/// in a release build on a desktop and will be several times that on the
/// reader, so two keeps a tap from waiting long behind a step.
const PAGES_PER_STEP: usize = 2;
// Limit speculative layout on long threads. A turn still makes its destination
// and the next page synchronously, even when the total is unknown.
const PAGES_AHEAD: usize = 32;

/// Page view lays out the entire document before the first paint. Larger
/// pages start in Reader and can still be switched to Page view manually.
const AUTO_PAGE_BYTES: usize = 128 * 1024;

// Keep the walkthrough fixtures out of the reader binary. Even on a
// computer they are only for tests and scripted simulator runs.
fn samples_enabled() -> bool {
    cfg!(test) || (!cfg!(target_arch = "arm") && std::env::var_os("KOBO_BROWSER_SAMPLES").is_some())
}

#[cfg(all(target_arch = "arm", not(test)))]
const PAGES: &[(&str, &str)] = &[];

#[cfg(any(not(target_arch = "arm"), test))]
const PAGES: &[(&str, &str)] = &[
    ("index.html", include_str!("../pages/index.html")),
    ("article.html", include_str!("../pages/article.html")),
    ("links.html", include_str!("../pages/links.html")),
    ("forms.html", include_str!("../pages/forms.html")),
    ("images.html", include_str!("../pages/images.html")),
];

fn sample_address(url: &Url) -> bool {
    url.host() == "samples.browse.invalid"
}

fn remove_sample_places(library: &mut Library) {
    library.recent.retain(|place| !sample_address(&place.url));
    library
        .bookmarks
        .retain(|place| !sample_address(&place.url));
}

fn sample(url: &Url) -> Option<&'static str> {
    if !samples_enabled() {
        return None;
    }
    let home = Url::parse(SAMPLES).ok()?;
    if url.origin() != home.origin() {
        return None;
    }
    let name = url.path().trim_start_matches('/');
    let name = if name.is_empty() { "index.html" } else { name };
    PAGES
        .iter()
        .find(|(page, _)| *page == name)
        .map(|(_, html)| *html)
}

type ReadingAnchor = (usize, usize, u32);

/// A document on screen.
#[expect(
    clippy::struct_excessive_bools,
    reason = "each tells of another step of its making, and they come in any order"
)]
struct Loaded {
    /// What the text of the page is to be made from, while only the painted
    /// page has been looked at since it changed. Making it takes as long as
    /// painting does, and most pages are left without it.
    newer_text: Option<Vec<u8>>,
    /// The text of this page has been made since its scripts began.
    text_was_made: bool,
    reader_scale: Option<kobo_ui::TextScale>,
    page_source: Option<Vec<u8>>,
    /// Only for pages without a live document or a layout source. The article
    /// extractor reads the whole response even when the text view was clipped.
    article_source: Option<Vec<u8>>,
    resource_width: Option<u32>,
    linked_sheets: Vec<Vec<u8>>,
    /// Fetched external image bodies keyed by authored `src`; empty until the image supply settles.
    linked_images: page_images::External,
    styling_limited: bool,
    paint_requested: bool,
    article_before_paint: Option<usize>,
    reader_return_place: Option<(u16, u32, Option<ReadingAnchor>)>,
    style_anchor: Option<ReadingAnchor>,
    style_scroll: Option<u32>,
    painted: Option<page_mode::PageMode>,
    paint_refused: bool,
    url: Url,
    title: String,
    document: Document,
    paginator: Paginator,
    page: usize,
    /// Pieces put before the document's own: the saved-copy note.
    lead: usize,
    note: Option<String>,
    /// The whole page, set aside while `document` is its reader view.
    full: Option<Document>,
}

impl Loaded {
    fn paint_source(&self) -> Option<&[u8]> {
        let bytes = self.page_source.as_deref()?;
        // A script-driven canvas with no fallback can leave a single
        // compass glyph on screen. Keep the no-content notice available.
        if self.document.blocks.is_empty()
            && bytes.windows(7).any(|w| w.eq_ignore_ascii_case(b"<canvas"))
        {
            return None;
        }
        (!has_typeset_tex(bytes, &self.document)).then_some(bytes)
    }
}

// The CSS painter would display literal TeX where Reader already has a
// typeset expression. Use the parser's result so code and currency are safe.
// Retain the original source for export and navigation.
fn has_typeset_tex(bytes: &[u8], document: &Document) -> bool {
    use kobo_web_document::{Block, Inline, LocalPicture};
    let delimiters = bytes.contains(&b'$')
        || (bytes.contains(&b'\\') && bytes.windows(2).any(|w| matches!(w, b"\\[" | b"\\(")));
    if !delimiters {
        return false;
    }
    document.blocks.iter().any(|block| match block {
        Block::Image(image) => matches!(image.local, Some(LocalPicture::Formula(_))),
        Block::Paragraph { content, .. } | Block::Heading { content, .. } => {
            content.iter().any(|i| matches!(i, Inline::Formula { .. }))
        }
        _ => false,
    })
}

#[derive(Clone, Debug, Eq, PartialEq)]
enum View {
    Page,
    Start,
    /// The Links list, at this screen of it.
    Links(usize),
    /// The heading list, at this screen of it.
    Sections(usize),
    /// The navigation choices where the reader switch uses a bar slot.
    Navigate,
    /// What the owner can choose for all pages.
    Settings,
    Bookmarks(usize),
    Recent(usize),
    /// One form, at this screen of its controls.
    Form(usize, usize),
    Forms(usize),
    /// Choices for one select or radio field.
    Options(usize, usize, usize),
    /// A page on its way.
    Loading(Url),
    /// A page that did not arrive.
    Failed(Url, Failure),
    /// A response that is not a page, named.
    Unsupported(Url, &'static str),
    /// A form cannot be sent with the browser's current network support.
    FormUnavailable(String),
    /// The reviewed form and the submit button that requested the write.
    PostConfirm(usize, Option<usize>),
    PostFailed(Failure),
}

impl View {
    /// Whether it is made of the text of the page.
    fn is_of_text(&self) -> bool {
        matches!(
            self,
            Self::Links(_)
                | Self::Sections(_)
                | Self::Navigate
                | Self::Form(..)
                | Self::Forms(_)
                | Self::Options(..)
                | Self::PostConfirm(..)
        )
    }
}

/// Who leads to a page, which decides on the cookies that go along. Where Browse
/// does not say, it is somebody it does not know, who gets the fewest.
#[derive(Clone)]
enum LedBy {
    /// Its owner, who has typed or picked the address.
    Owner,
    /// A page of this site.
    Site(String),
    /// The same, with what may be told of the page itself.
    Page(String, String),
}

/// Why a page was not asked for.
enum Held {
    /// There is no place for it now, or the cookies have not come yet.
    ForNow,
    /// Cobalt would not take it, as when its address is too long.
    ForGood,
}

/// A page that is asked for next.
enum Next {
    /// With where history was before a step whose page this is. The last of
    /// each is [`Pending::unasked`].
    Get(Url, Option<usize>, Option<LedBy>, bool),
    /// With what a form sends.
    Post(Url, String, Arc<Vec<u8>>, Option<LedBy>, bool),
    /// One that its server has sent on.
    On(Box<Pending>),
}

/// A fetch in flight, and what to do with history when it lands.
#[expect(
    clippy::struct_excessive_bools,
    reason = "each is a fact of its own about the request"
)]
struct Pending {
    report_address: bool,
    post: bool,
    refreshes: u8,
    task: TaskId,
    url: Url,
    /// For Back and Forward, which have already moved history, where it
    /// was before; `None` for a link or an address, recorded only once the
    /// page arrives.
    stepped_from: Option<usize>,
    /// How it is sent with cookies, if it is.
    errand: Option<jar::Errand>,
    /// Its server wants no copy to stay behind.
    leaves_no_copy: bool,
    /// Present when the final response determines how to show the body.
    declared: Option<Kind>,
    /// What its server has said that holds for the page.
    rules: rules::Rules,
    /// Its server sends it to be kept, not shown: under this name, as this
    /// type.
    attached: Option<(String, Option<String>)>,
    /// A page has led there by itself: what comes is shown if it is a page, and
    /// is not kept if it is a file.
    unasked: bool,
}

/// One index for Back. Native resources share the automatic page budget.
/// A paired index retains only its bounded wire packet, never decoded pixels.
struct IndexSnapshot {
    url: Url,
    content: IndexContent,
}

enum IndexContent {
    Native(Vec<u8>, Option<IndexAssets>),
    Capture(Vec<u8>),
}

enum InitialView {
    Index(IndexAssets),
    Capture(Box<page_mode::PageMode>),
}

struct IndexAssets {
    width: u32,
    sheets: Vec<Vec<u8>>,
    images: page_images::External,
}

impl IndexSnapshot {
    fn take(old: &mut Loaded) -> Option<Self> {
        if old.note.is_some() || old.document.links.len() < 8 || !can_start_painted(&old.document) {
            return None;
        }
        let page = old.painted.as_mut()?;
        if page.view.is_capture() {
            return Some(Self {
                url: old.url.clone(),
                content: IndexContent::Capture(page.encoded_index.take()?),
            });
        }
        let source = old.page_source.take()?;
        if source.len() > AUTO_PAGE_BYTES {
            return None;
        }
        let assets = old
            .resource_width
            .filter(|_| {
                let sheets: usize = old.linked_sheets.iter().map(Vec::len).sum();
                let images: usize = old
                    .linked_images
                    .iter()
                    .map(|(key, body)| key.len() + body.len())
                    .sum();
                source.len() + sheets + images <= AUTO_PAGE_BYTES && !old.styling_limited
            })
            .map(|width| IndexAssets {
                width,
                sheets: std::mem::take(&mut old.linked_sheets),
                images: std::mem::take(&mut old.linked_images),
            });
        Some(Self {
            url: old.url.clone(),
            content: IndexContent::Native(source, assets),
        })
    }

    fn restore(self, metrics: DisplayMetrics) -> Option<(Vec<u8>, Option<InitialView>)> {
        match self.content {
            IndexContent::Native(source, assets) => Some((source, assets.map(InitialView::Index))),
            IndexContent::Capture(packet) => {
                let (source, page) = renderer::capture(&packet, metrics)?;
                Some((source, Some(InitialView::Capture(Box::new(page)))))
            }
        }
    }
}

/// A web launch owns one visit, even if the first request redirects or fails.
#[derive(Clone, Copy)]
enum WebEntry {
    Opening,
    At(usize),
}

impl WebEntry {
    /// Where this entry stands once a page has been added to the history,
    /// which was at `before` and is now at `after`.
    fn moved(self, go: &Go, before: usize, after: usize) -> Self {
        match self {
            Self::Opening => Self::At(after),
            // At capacity the oldest entry slides out of history.
            Self::At(start) if !matches!(go, Go::Stay) && before == after => {
                Self::At(start.saturating_sub(1))
            }
            at @ Self::At(_) => at,
        }
    }

    /// Whether `position` is this entry or one after it.
    fn reached(self, position: usize) -> bool {
        match self {
            Self::Opening => true,
            Self::At(start) => position >= start,
        }
    }
}

#[derive(PartialEq, Eq)]
enum LibraryState {
    Loading,
    Ready,
    ConfirmClear,
}

#[expect(
    clippy::struct_excessive_bools,
    reason = "each is about another part of the screen, and any two may be set"
)]
struct Browser {
    history: History,
    /// History depth at which Back returns to the app that opened this link.
    web_entry: Option<WebEntry>,
    /// Links another application may open instead.
    handoff: handoff::Handoff,
    /// One small painted index, so Back returns to the links in their original order.
    previous_index: Option<IndexSnapshot>,
    downloads: downloads::Downloads,
    companion: renderer::Companion,
    render_after_pairing: Option<Url>,
    live: Option<live::Session>,
    /// The page being read, when it has scripts of its own to run.
    scripted: Option<scripted::Scripted>,
    /// The sound that a page has asked for.
    listening: listening::Listening,
    /// The page as its styles have it, while its engine is running.
    glass: Option<glass::Glass>,
    /// Whether the page in front is painted from its own styles, or will be
    /// once its engine has it. Its text then has no need of pictures.
    to_paint: bool,
    /// The reader asked for plain text in place of that.
    plain: bool,
    /// The page of the document it opened at, until pages are turned.
    opened_at: Option<usize>,
    /// What pages have asked to be remembered while Browse is open.
    kept: scripted::Kept,
    /// What those scripts made of the page while somebody was typing.
    changed_page: Option<String>,
    /// A field that was changed on the page itself, for its scripts to hear of.
    changed_form: Option<usize>,
    optional_font: Option<kobo_sdk::ShelfDownload>,
    library: Library,
    library_state: LibraryState,
    menu_open: bool,
    zoom_panel: bool,
    home_page: Option<Url>,
    /// Where words typed in the address bar are searched.
    searches: &'static start_page::Site,
    /// Whether pages go without advertising and tracking. The page in front
    /// has it too, so that what it asks for next follows the switch.
    blocks_ads: std::rc::Rc<std::cell::Cell<bool>>,
    /// What the switch said when the page in front was asked for.
    page_blocks_ads: bool,
    /// The server of the page in front wants no copy of it to stay behind.
    guards_page: bool,
    /// Whether the owner is being asked if the cookies may go.
    asks_to_clear: bool,
    /// What the page says of something that will not do.
    page_says: Option<String>,
    /// Says once what Browse is not ready for yet.
    says_new: bool,
    /// A page that waits for its owner to say who they are.
    who: Option<who::Who>,
    /// Files on their way from the shelf into a page.
    picking: Option<filling_in::Picking>,
    /// What the server has said about the page that is about to be shown.
    rules: rules::Rules,
    /// The address and title of a window that the page has opened over itself,
    /// and where the page was before.
    window: Option<(String, String)>,
    under_window: f32,
    /// The page whose scripts are not to run, as its reader has asked.
    without_scripts: Option<Url>,
    opening_home: bool,
    zoom: u16,
    scroll_places: std::collections::BTreeMap<String, (u16, u32)>,
    loaded: Option<Loaded>,
    view: View,
    /// The address field. Its inline keyboard leaves the page visible.
    address: InlineField,
    form_entry: InlineField,
    /// Origin displayed in the native location editor, never a site form.
    location_site: Option<String>,
    location_lookup: Option<TaskId>,
    location_hint: Option<&'static str>,
    /// The control of the painted page that is being filled in.
    filling: Option<filling::Filling>,
    /// Ends the time that the last letter of a password can be seen.
    peek: Option<TaskId>,
    /// What a page has put aside to be pasted.
    copied: String,
    editing: Option<(usize, usize)>,
    pending: Option<Pending>,
    /// What is asked for as soon as there is a place for a task: the requests
    /// of the page that was left keep theirs until their end is confirmed.
    next: Option<Next>,
    /// Where history was before a Back or Forward whose page is being loaded.
    stepped_from: Option<usize>,
    /// The page that is being asked for takes the place in the history of the
    /// one in front, which only led on to it.
    forwarded: bool,
    /// Who leads to the next page, for as long as it is being asked for.
    led: Option<LedBy>,
    /// A page leads there by itself, for as long: see [`Pending::unasked`].
    unasked: bool,
    /// The last page that failed, for Retry.
    retry: Option<Url>,
    /// A zero-second nap that brings control back to paginate some more of
    /// the page being read, so a long page shows its first screen at once.
    pager: Option<TaskId>,
    /// Counts the wait on the Loading screen, so a slow site looks slow
    /// rather than stuck.
    clock: Heartbeat,
    /// Pictures fetched for the page being read.
    pictures: Pictures,
    panel: Option<search::Panel>,
    /// Pages kept on the reader for reading without a network.
    saved: Saved,
    /// A kept copy being read back in place of a page that did not come:
    /// its address, why the fetch failed, and the history step it came from.
    reading: Option<(Url, Failure, Option<usize>)>,
    /// CSS page staging: eligibility and frame ownership for a styled
    /// presentation that production keeps disabled. See [`css_stage`].
    css: CssStage,
    sheets: sheet_supply::SheetSupply,
    sheet_owner: Option<(String, u32)>,
    images: image_supply::ImageSupply,
    image_owner: Option<(String, u32)>,
    /// TEST-ONLY (116): drop-order log for producer-mode frames.
    #[cfg(test)]
    frame_drops: std::rc::Rc<std::cell::RefCell<Vec<u64>>>,
    /// TEST-ONLY: the most recent arrival observation, plus how many
    /// arrivals have been observed this session. Bounded on purpose --
    /// one record and one counter, no history retention -- so the
    /// experiment's own memory cost is fixed. See [`arrival_observation`].
    #[cfg(test)]
    last_observation: Option<arrival_observation::ArrivalObservation>,
    #[cfg(test)]
    observation_count: u64,
    /// TEST-ONLY: the display path's classification of the response the
    /// next arrival carries (wrapper identity is caller knowledge, not
    /// byte knowledge).
    #[cfg(test)]
    observation_input: Option<arrival_observation::ObservationInput>,
}

impl Default for Browser {
    fn default() -> Self {
        Self {
            history: History::new(),
            web_entry: None,
            handoff: handoff::Handoff::default(),
            previous_index: None,
            downloads: downloads::Downloads::default(),
            companion: renderer::Companion::default(),
            render_after_pairing: None,
            live: None,
            scripted: None,
            listening: listening::Listening::default(),
            glass: None,
            // Most tests are about the text, those of painted pages say so.
            to_paint: false,
            plain: cfg!(test),
            opened_at: None,
            #[cfg(not(test))]
            kept: scripted::Kept::default(),
            // Most tests answer as a Cobalt that cannot send cookies, and those
            // about them say so.
            #[cfg(test)]
            kept: scripted::Kept::of_an_older_cobalt(),
            changed_page: None,
            changed_form: None,
            optional_font: None,
            library: Library::default(),
            library_state: LibraryState::Loading,
            menu_open: false,
            zoom_panel: false,
            home_page: None,
            searches: &start_page::SITES[0],
            blocks_ads: std::rc::Rc::new(std::cell::Cell::new(true)),
            page_blocks_ads: true,
            guards_page: false,
            asks_to_clear: false,
            page_says: None,
            says_new: false,
            who: None,
            picking: None,
            rules: rules::Rules::new(),
            window: None,
            under_window: 0.0,
            without_scripts: None,
            opening_home: !samples_enabled(),
            zoom: 100,
            scroll_places: BTreeMap::default(),
            loaded: None,
            view: View::Page,
            address: InlineField::new(kobo_ui::FieldKind::Text),
            location_site: None,
            location_lookup: None,
            location_hint: None,
            form_entry: InlineField::new(kobo_ui::FieldKind::Text),
            filling: None,
            peek: None,
            copied: String::new(),
            editing: None,
            pending: None,
            next: None,
            stepped_from: None,
            forwarded: false,
            led: None,
            unasked: false,
            retry: None,
            pager: None,
            clock: Heartbeat::every(2),
            pictures: Pictures::default(),
            panel: None,
            saved: Saved::default(),
            reading: None,
            css: CssStage::production(),
            sheets: sheet_supply::SheetSupply::default(),
            sheet_owner: None,
            images: image_supply::ImageSupply::default(),
            image_owner: None,
            #[cfg(test)]
            frame_drops: std::rc::Rc::new(std::cell::RefCell::new(Vec::new())),
            #[cfg(test)]
            last_observation: None,
            #[cfg(test)]
            observation_count: 0,
            #[cfg(test)]
            observation_input: None,
        }
    }
}

fn lower_first(words: &str) -> String {
    let mut chars = words.chars();
    chars.next().map_or_else(String::new, |first| {
        first.to_lowercase().chain(chars).collect()
    })
}

fn page_response<'a>(url: &mut Url, body: &'a [u8]) -> Option<&'a [u8]> {
    let Some(framed) = body.strip_prefix(b"\0Cobalt-URL ") else {
        return Some(body);
    };
    let end = framed.iter().position(|&b| b == b'\n')?;
    let target = std::str::from_utf8(&framed[..end]).ok()?;
    if !target.starts_with("https://") || target.len() > kobo_web_document::url::MAX_URL_LEN {
        return None;
    }
    let final_url = Url::parse(target).ok()?;
    if !url.same_document(&final_url) {
        *url = final_url;
    }
    Some(&framed[end + 1..])
}

/// The address a page is kept under: fragments name places in one page.
fn cache_key(url: &Url) -> String {
    url.without_fragment().to_string()
}

impl Browser {
    /// Drops a read of a kept copy that a newer request replaces.
    fn forget_reading(&mut self) {
        if let Some((url, _, _)) = self.reading.take() {
            self.saved.stop_reading(&cache_key(&url));
        }
    }

    fn navigate(&mut self, url: Url) -> Go {
        let before = self.history.position();
        let go = self.history.navigate(url);
        let after = self.history.position();
        self.web_entry = self.web_entry.map(|entry| entry.moved(&go, before, after));
        if let Some(kept) = self.handoff.kept_entry() {
            *kept = kept.moved(&go, before, after);
        }
        go
    }

    /// Does something that may ask for a page, and says who leads there.
    fn led(&mut self, by: LedBy, act: impl FnOnce(&mut Self)) {
        self.led = Some(by);
        act(self);
        self.led = None;
    }
    /// The page in front, as the one that leads somewhere.
    fn page_leads(&self) -> LedBy {
        let page = self.loaded.as_ref();
        LedBy::Site(page.map_or_else(|| "null".into(), |page| page.url.origin()))
    }
    fn open_by_hand(&mut self, context: &mut Context, url: &Url) {
        self.led(LedBy::Owner, |browser| browser.open(context, url));
    }
    fn open_from_page(&mut self, context: &mut Context, url: &Url) {
        let page = self.page_leads();
        self.led(page, |browser| browser.open(context, url));
    }

    /// Asks who opens a link somebody tapped on the page. True when the
    /// answer is awaited; it comes to [`KoboApp::on_open_url`], or not at all
    /// when another application has taken the panel.
    fn offer_link(&mut self, context: &mut Context, target: &Url, by: LedBy) -> bool {
        if self.downloads.is_in_the_way() {
            return false;
        }
        let page = self.loaded.as_ref().map(|loaded| &loaded.url);
        let position = self.history.position();
        self.handoff
            .ask(context, page, position, &target.upgraded(), by)
    }

    /// Pictures of the page on screen that found every task taken.
    fn fetch_waiting_pictures(&mut self, context: &mut Context) {
        if self.pictures.waiting_for_slot()
            && self.pending.is_none()
            && matches!(self.view, View::Page)
        {
            self.fetch_pictures(context);
        }
    }

    fn open(&mut self, context: &mut Context, url: &Url) {
        let url = &url.upgraded();
        if self.downloads.is_in_the_way() {
            return;
        }
        // A page that leads to a file by itself keeps nothing. What comes is
        // looked at as a page is, which says what it is.
        if downloads::supported(url) && !self.unasked {
            if self.pending.is_some() || self.reading.is_some() {
                self.stop(context);
            }
            let read = downloads::is_read_when_here(url);
            self.downloads.keep_from(context, url, None, read);
            self.show(context);
            return;
        }
        self.zoom_panel = false;
        self.menu_open = false;
        if self.pending.is_some() || self.reading.is_some() {
            self.stop(context);
        }
        let same = self
            .loaded
            .as_ref()
            .is_some_and(|loaded| loaded.url.same_document(url));
        if !same && sample(url).is_none() {
            self.fetch(context, url, None);
            self.show(context);
            return;
        }
        let go = self.navigate(url.clone());
        self.carry_out(context, go);
    }

    fn carry_out(&mut self, context: &mut Context, go: Go) {
        self.view = View::Page;
        match go {
            Go::Load(url) => self.load(context, &url),
            Go::Fragment(fragment) => {
                // Fragment offsets belong to the native paginator, not painted screens.
                if let Some(loaded) = self.loaded.as_mut() {
                    loaded.painted = None;
                    loaded.paint_requested = false;
                    loaded.reader_return_place = None;
                    loaded.style_scroll = None;
                    loaded.style_anchor = None;
                    self.scroll_places.remove(&loaded.url.to_string());
                }
                glass::let_go(context, self.glass.as_ref());
                let page = fragment
                    .and_then(|fragment| self.fragment_page(context, &fragment))
                    .unwrap_or(0);
                self.turn_to(context, page);
            }
            Go::Page(page) => self.turn_to(context, page),
            Go::Stay => {}
        }
        self.stepped_from = None;
        self.show(context);
    }

    /// Stops a page on its way and goes back to the one on screen.
    fn stop(&mut self, context: &mut Context) {
        self.forwarded = false;
        self.handoff.moved_on(context);
        self.clock.stop(context);
        if let Some((url, _, stepped_from)) = self.reading.take() {
            self.saved.stop_reading(&cache_key(&url));
            if let Some(position) = stepped_from {
                self.history.return_to(position);
            }
        }
        let waiting = match self.next.take() {
            Some(Next::Get(_, position, _, _)) => position,
            Some(Next::On(pending)) => pending.stepped_from,
            _ => None,
        };
        if let Some(position) = waiting {
            self.history.return_to(position);
        }
        if let Some(pending) = self.pending.take() {
            self.companion.cancel(context);
            context.cancel(pending.task);
            if let Some(position) = pending.stepped_from {
                self.history.return_to(position);
            }
        }
        self.zoom_panel = false;
        self.menu_open = false;
        self.view = if self.loaded.is_some() {
            View::Page
        } else {
            View::Start
        };
        self.stay(context);
    }

    /// Whether the page has arrived but cannot be seen yet, and Back leads to
    /// the one before. One that has not arrived is only stopped, as the page
    /// before it is still there.
    fn comes_after_another(&self) -> bool {
        let first = match self.web_entry {
            Some(WebEntry::At(start)) => start,
            _ => 0,
        };
        matches!(self.view, View::Loading(_))
            && self.pending.is_none()
            && self.reading.is_none()
            && self.next.is_none()
            && self.scripted.is_some()
            && self.history.position() > first
    }

    fn load(&mut self, context: &mut Context, url: &Url) {
        if let Some(html) = sample(url) {
            self.show_document(context, url, html.as_bytes());
        } else {
            let from = self.stepped_from.take();
            if from.is_some_and(|from| self.bring_back(context, url, from)) {
                return;
            }
            if from.is_some_and(|position| position > self.history.position()) {
                if let Some((source, initial)) = self
                    .previous_index
                    .take()
                    .filter(|index| index.url == *url)
                    .and_then(|index| index.restore(context.metrics()))
                {
                    self.show_document_noted(context, url, &source, None, initial);
                    self.previous_index = None;
                    return;
                }
            }
            self.fetch(context, url, from);
        }
    }

    fn page_outcome(&mut self, context: &mut Context, task: TaskId, outcome: TaskOutcome) {
        let Some(mut pending) = self.pending.take_if(|pending| pending.task == task) else {
            // An answer to a request that was cancelled or replaced.
            return;
        };
        let outcome = match pending.errand.take() {
            Some(errand) => match self.page_errand(context, pending, errand, &outcome) {
                Some((request, outcome)) => {
                    pending = request;
                    outcome
                }
                None => return,
            },
            None => outcome,
        };
        self.page_ended(context, pending, outcome);
    }

    /// Keeps what came in place of a page when it is a file: one its server
    /// sent to be kept, or one that says itself that it is no page. The page
    /// the reader was on stays.
    fn kept_instead(
        &mut self,
        context: &mut Context,
        pending: &mut Pending,
        page: &[u8],
        shown_as: Kind,
    ) -> bool {
        if let Some((name, kind)) = pending.attached.take() {
            // Its server says that it is no page, and nobody has asked for a
            // file: the page before it stays, and that is all.
            if pending.unasked {
                return true;
            }
            let name = if name.is_empty() {
                pending.url.path().to_owned()
            } else {
                name
            };
            // One that fills all a page may be long is likely cut off there,
            // and is asked for again in pieces, which only an address allows.
            let whole = u32::try_from(page.len()).is_ok_and(|long| long < page_length(context));
            if whole || pending.post {
                self.downloads
                    .keep(context, &name, kind.as_deref(), page.to_vec());
            } else {
                self.downloads
                    .keep_from(context, &pending.url, Some(&name), false);
            }
            return true;
        }
        // What its server calls a page or a text is shown as one, whatever
        // its first bytes look like.
        !pending.post
            && !pending.unasked
            && matches!(shown_as, Kind::Unsupported(_))
            && self
                .downloads
                .keep_instead_of_page(context, &pending.url, page)
    }

    /// Shows what has become of a page that is no longer on its way.
    fn page_ended(&mut self, context: &mut Context, mut pending: Pending, outcome: TaskOutcome) {
        self.clock.stop(context);
        match outcome {
            TaskOutcome::Completed(body) => {
                let page = if pending.report_address {
                    page_response(&mut pending.url, &body)
                } else {
                    Some(body.as_slice())
                };
                if let Some(page) = page {
                    let kind = pending.declared.unwrap_or_else(|| fetch::sniff(page));
                    if self.kept_instead(context, &mut pending, page, kind) {
                        if let Some(position) = pending.stepped_from {
                            self.history.return_to(position);
                        }
                        self.view = if self.loaded.is_some() {
                            View::Page
                        } else {
                            View::Start
                        };
                        // It was put aside for the page that was to come, and
                        // its controls work again only once it is back.
                        self.forwarded = false;
                        self.stay(context);
                        self.show(context);
                        return;
                    }
                    if kind == Kind::Html && self.follow_refresh(context, &pending, page) {
                        self.show(context);
                        return;
                    }
                    self.guards_page = pending.leaves_no_copy;
                    if pending.post {
                        self.rules = pending.rules;
                        let from = pending.stepped_from;
                        self.display(context, pending.url, from, page, None, kind);
                    } else {
                        self.arrived(context, &pending, page, kind);
                    }
                } else {
                    self.failed(
                        context,
                        &pending.url,
                        Failure::Unreachable,
                        pending.stepped_from,
                    );
                }
            }
            // Older runtimes reject unknown control headers before any GET.
            // Never interpret page bytes from the unframed retry as metadata.
            TaskOutcome::Failed(TaskError::Denied) if pending.report_address => {
                pending.report_address = false;
                if let Some(task) = Self::direct(context, &pending.url, false) {
                    pending.task = task;
                    self.pending = Some(pending);
                    self.clock.start(context);
                } else {
                    self.failed(context, &pending.url, Failure::Denied, pending.stepped_from);
                }
            }
            TaskOutcome::Failed(error) if pending.post => {
                self.view = View::PostFailed(failure(error));
            }
            TaskOutcome::Failed(error) => {
                self.failed(context, &pending.url, failure(error), pending.stepped_from);
            }
            TaskOutcome::Cancelled => {
                if let Some(position) = pending.stepped_from {
                    self.history.return_to(position);
                }
                self.view = View::Page;
            }
        }
        self.show(context);
    }

    /// Takes one step with a page that is asked for with cookies. `None` when
    /// it is still on its way, and otherwise what has become of it, as Cobalt
    /// says it of a page that it gets by itself.
    fn page_errand(
        &mut self,
        context: &mut Context,
        mut pending: Pending,
        errand: jar::Errand,
        outcome: &TaskOutcome,
    ) -> Option<(Pending, TaskOutcome)> {
        if matches!(outcome, TaskOutcome::Cancelled) {
            return Some((pending, TaskOutcome::Cancelled));
        }
        let led = errand.answered(&mut self.kept.cookies(), outcome);
        // Whoever has just signed in may put the reader away at once.
        self.keep_cookies(context);
        match led {
            jar::Led::On(errand) => {
                pending.errand = Some(*errand);
                self.send_on(context, pending);
                None
            }
            // Nothing has gone out yet, and it is sent as it always was.
            jar::Led::Older(request) => {
                self.unasked = pending.unasked;
                if pending.post {
                    let mut all = request.headers.into_iter();
                    let kind = all.find(|h| h.0 == "Content-Type").map(|h| h.1);
                    let kind = kind.unwrap_or_else(|| FORM.into());
                    self.post(context, pending.url, kind, request.body);
                } else {
                    self.fetch(context, &pending.url, pending.stepped_from);
                    if let Some(next) = &mut self.pending {
                        next.refreshes = pending.refreshes;
                    }
                }
                self.unasked = false;
                None
            }
            jar::Led::Failed(why) => Some((pending, TaskOutcome::Failed(why))),
            // Only for what a page asks for within itself.
            jar::Led::Stopped(_) => Some((pending, TaskOutcome::Failed(TaskError::Unreachable))),
            jar::Led::Who(errand, answer) => {
                self.ask_who(context, pending, errand, answer);
                None
            }
            jar::Led::Done(answer) => Some(Self::page_answered(pending, answer)),
        }
    }
    fn page_answered(mut pending: Pending, answer: jar::Answer) -> (Pending, TaskOutcome) {
        pending.report_address = false;
        // What a server shows instead of the page is nothing to keep.
        pending.leaves_no_copy = !answer.may_be_kept() || answer.is_refusal();
        pending.declared = fetch::declared(&answer.headers);
        pending.rules = rules::among(&answer.headers);
        pending.attached = answer.attached();
        if let Ok(url) = Url::parse(&answer.url) {
            if !pending.url.same_document(&url) {
                pending.url = url;
            }
        }
        (pending, answer.outcome())
    }

    /// Asks for the next address of a page that is on its way.
    fn send_on(&mut self, context: &mut Context, mut pending: Pending) {
        let errand = pending.errand.as_ref();
        if let Some(errand) = errand {
            self.kept.sites().ready(context, &errand.goes_to());
            self.kept.files().ready(context, &errand.goes_to());
        }
        let sent = errand.and_then(|e| {
            let task = e.task(&mut self.kept.cookies(), page_length(context))?;
            Some(e.send(context, scripted::wanted_whole(task, page_length(context))))
        });
        // One that this runtime does not take would wait for a place for ever.
        let Some(sent @ (jar::Sent::As(_) | jar::Sent::Crowded)) = sent else {
            self.clock.stop(context);
            if pending.post {
                self.view = View::PostFailed(Failure::Unreachable);
            } else {
                let from = pending.stepped_from;
                self.failed(context, &pending.url, Failure::Unreachable, from);
            }
            self.show(context);
            return;
        };
        if let jar::Sent::As(task) = sent {
            pending.task = task;
            self.pending = Some(pending);
        } else {
            self.next = Some(Next::On(Box::new(pending)));
        }
    }

    /// Asks for a page, or sends a form that leads to one.
    fn ask_for(
        &self,
        context: &mut Context,
        url: &Url,
        form: Option<(&str, &Arc<Vec<u8>>)>,
    ) -> Result<(TaskId, Option<jar::Errand>), Held> {
        if jar::are_on() && !self.kept.cookies().is_open() {
            return Err(Held::ForNow);
        }
        self.kept.sites().ready(context, &url.to_string());
        self.kept.files().ready(context, &url.to_string());
        if let Some(errand) = self.with_cookies(url, form) {
            let most = page_length(context);
            let task = errand.task(&mut self.kept.cookies(), most);
            match task.map(|task| errand.send(context, scripted::wanted_whole(task, most))) {
                Some(jar::Sent::As(task)) => return Ok((task, Some(errand))),
                Some(jar::Sent::Crowded) => return Err(Held::ForNow),
                Some(jar::Sent::Never) | None => {}
            }
        }
        let is_kept = archive::Page::for_url(url).is_some();
        if !is_kept && url.without_fragment().to_string().len() > context.longest_address() {
            return Err(Held::ForGood);
        }
        let task = match form {
            // The older way was only ever used for the usual kind.
            Some((kind, _)) if kind != FORM => return Err(Held::ForGood),
            Some((_, body)) => {
                let Ok(body) = std::str::from_utf8(body) else {
                    return Err(Held::ForGood);
                };
                let post = Task::Post {
                    url: url.to_string(),
                    body: body.into(),
                    content_type: FORM.into(),
                    credential: None,
                    headers: vec![Header::new("Accept", fetch::ACCEPT)],
                    max_bytes: page_length(context),
                };
                let post = scripted::wanted_whole(post, page_length(context));
                if !context.can_send(&post) {
                    return Err(Held::ForGood);
                }
                context.spawn(post)
            }
            None => Self::direct(context, url, !is_kept),
        };
        Ok((task.ok_or(Held::ForNow)?, None))
    }

    /// The request for a page with the cookies of its site. `None` when that is
    /// not done, and it goes out as it always has. An address at home is one of
    /// those, as whoever types it means that machine.
    fn with_cookies(&self, url: &Url, form: Option<(&str, &Arc<Vec<u8>>)>) -> Option<jar::Errand> {
        let cookies = self.kept.cookies();
        if !cookies.are_sent() || archive::Page::for_url(url).is_some() {
            return None;
        }
        let url = url.to_string();
        let mut request = Request::by_hand(&url);
        match &self.led {
            Some(LedBy::Owner) => {}
            Some(LedBy::Site(origin) | LedBy::Page(origin, _)) => {
                request.from.clone_from(origin);
            }
            None => request.from = "null".into(),
        }
        if !matches!(self.led, Some(LedBy::Owner)) {
            // Servers turn down what other sites start by themselves, and must
            // not take this for something that nobody but its owner wanted.
            request.site = Site::default();
            request.by_reader = false;
        }
        request.method = if form.is_some() { "POST" } else { "GET" }.into();
        request.body = form.map(|f| Arc::clone(f.1)).unwrap_or_default();
        request.headers = vec![("Accept".into(), fetch::ACCEPT.into())];
        if let Some(LedBy::Page(_, page)) = &self.led {
            request.headers.push(("Referer".into(), page.clone()));
        }
        if let Some((kind, _)) = form {
            request.headers.push(("Content-Type".into(), kind.into()));
        }
        // Whose form it is, and that it is for a page of its own.
        request.introduce();
        jar::Errand::new(&cookies, request)
    }

    /// Asks the runtime for a page. One at a time: a new request replaces
    /// the one in flight.
    fn direct(context: &mut Context, url: &Url, report_address: bool) -> Option<TaskId> {
        let mut headers = vec![Header::new("Accept", fetch::ACCEPT)];
        if report_address {
            headers.push(Header::new("X-Cobalt-Final-URL", "1"));
        }
        let task = Task::Fetch {
            url: archive::Page::for_url(url).map_or_else(
                || url.without_fragment().to_string(),
                |page| page.endpoint(),
            ),
            offset: 0,
            max_bytes: page_length(context),
            credential: None,
            headers,
        };
        context.spawn(scripted::wanted_whole(task, page_length(context)))
    }

    /// Runs the scripts of the page that has just arrived, if it has any.
    /// `kept` is what to say above a copy that comes off the shelf.
    fn run_scripts(
        &mut self,
        context: &mut Context,
        url: &Url,
        bytes: &[u8],
        came_back: bool,
        kept: Option<&str>,
    ) {
        self.end_scripts(context);
        let said = std::mem::take(&mut self.rules);
        let said = kept.map_or(said, |_| rules::of_kept(bytes));
        // As text, a kept copy is shown as it was, and at once.
        if kept.is_some() && self.plain {
            return;
        }
        // Plain text needs the engine only for what scripts put there.
        let runs = self.runs_scripts_of(url);
        if sample(url).is_some() || (self.plain && !(runs && scripted::wanted(bytes))) {
            return;
        }
        let mut page = scripted::Scripted::new(
            url,
            bytes,
            &context.metrics(),
            self.zoom,
            self.pictures.colour(),
            self.kept.clone(),
            std::rc::Rc::clone(&self.blocks_ads),
            said,
            runs,
        );
        self.page_blocks_ads = self.blocks_ads.get();
        if let Some(note) = kept {
            page.say_it_is_kept(note);
        }
        page.begin(context);
        self.scripted = Some(page);
        self.to_paint = true;
        // Back leads to where the page was left, not to where it opens.
        self.opened_at = self
            .loaded
            .as_ref()
            .filter(|_| !came_back)
            .map(|loaded| loaded.page);
        // A page that its scripts have yet to fill in has nothing to read.
        // One that is about to be painted would show twice, first as text.
        if !self.plain || self.loaded.as_ref().is_some_and(needs_scripts) {
            self.view = View::Loading(url.clone());
            self.clock.start(context);
        }
    }

    fn runs_scripts_of(&self, url: &Url) -> bool {
        self.without_scripts != Some(url.without_fragment())
    }

    /// Brings what a form says now to the page's own controls, whose scripts
    /// may answer to each change.
    fn tell_form(&mut self, context: &mut Context, index: usize) {
        let (Some(loaded), Some(page)) = (&self.loaded, &mut self.scripted) else {
            return;
        };
        if let Some(form) = forms::forms(&loaded.document.blocks).get(index) {
            page.fill(context, &forms::entries(form));
        }
    }

    /// Has the page send the form itself. False when it has no scripts, or
    /// they have stopped, and Browse has to.
    fn page_sends_form(
        &mut self,
        context: &mut Context,
        index: usize,
        submit: Option<usize>,
    ) -> bool {
        self.tell_form(context, index);
        let (Some(loaded), Some(page)) = (&self.loaded, &mut self.scripted) else {
            return false;
        };
        let news = forms::forms(&loaded.document.blocks)
            .get(index)
            .and_then(|form| forms::sender(form, submit))
            .and_then(|node| page.send_form(context, node));
        let Some(news) = news else { return false };
        self.view = View::Page;
        self.page_news(context, news);
        true
    }

    /// Lets the page's scripts have a tap first. What comes back is a link
    /// they were not there to hear of, for Browse to follow by itself.
    fn tap_link(&mut self, context: &mut Context, target: Url) -> Option<Url> {
        let Some((node, own)) = kobo_page::snapshot::unmark(&target.to_string()) else {
            return Some(target);
        };
        let news = self
            .scripted
            .as_mut()
            .and_then(|page| page.tap(context, node));
        match news {
            Some(news) => {
                self.page_news(context, news);
                None
            }
            None => own.and_then(|own| Url::parse(&own).ok()),
        }
    }

    fn end_scripts(&mut self, context: &mut Context) {
        self.filling = None;
        self.who = None;
        self.picking = None;
        self.window = None;
        self.changed_page = None;
        self.to_paint = false;
        self.glass = None;
        if let Some(mut page) = self.scripted.take() {
            page.end(context);
        }
        self.listening.page_ended(context);
    }

    /// Takes over the address that scripts gave the page without leaving it.
    fn follow_address(&mut self) {
        if let (Some(page), Some(loaded)) = (&self.scripted, &mut self.loaded) {
            if page.url != loaded.url && page.url.origin() == loaded.url.origin() {
                self.history.renamed(&page.url);
                loaded.url = page.url.clone();
            }
        }
    }

    /// Steps within the page, if its scripts have made steps of their own.
    fn page_travels(&mut self, context: &mut Context, by: i32) -> bool {
        self.pending.is_none()
            && matches!(self.view, View::Page)
            && self
                .scripted
                .as_mut()
                .is_some_and(|page| page.travel(context, by))
    }

    /// Hands an answer to the page's scripts if it is one of theirs.
    fn page_task(
        &mut self,
        context: &mut Context,
        task: TaskId,
        outcome: &mut TaskOutcome,
    ) -> bool {
        if let Some(news) = self
            .scripted
            .as_mut()
            .and_then(|page| page.on_task(context, task, outcome))
        {
            self.shelve_sheets(context);
            self.page_news(context, news);
            // Whoever opens the menu does not wait for it then.
            let waits = |page: &Loaded| page.newer_text.is_some() && !page.text_was_made;
            if self.loaded.as_ref().is_some_and(waits)
                && self
                    .scripted
                    .as_mut()
                    .is_some_and(scripted::Scripted::is_quiet)
            {
                self.bring_text_up(context);
            }
            return true;
        }
        false
    }

    /// Keeps the sheets that have come, and gets those off the shelf that a
    /// kept copy could not have from the network.
    fn shelve_sheets(&mut self, context: &mut Context) {
        let Some(page) = &mut self.scripted else {
            return;
        };
        for (url, bytes) in page.sheets() {
            self.saved.keep_sheet(context, &url, &bytes);
        }
        for url in page.missed() {
            if !self.saved.read(context, &saved::sheet_key(&url)) {
                self.sheet_off_shelf(context, &url, None);
            }
        }
    }

    /// A page without its sheets is a long list of everything it holds, which
    /// is worse to read than its text as Browse sets it.
    fn sheet_off_shelf(&mut self, context: &mut Context, url: &str, bytes: Option<Vec<u8>>) {
        if bytes.is_none() && matches!(self.view, View::Loading(_)) && self.pending.is_none() {
            self.end_scripts(context);
            self.clock.stop(context);
            self.view = View::Page;
            self.show(context);
            return;
        }
        let page = self.scripted.as_mut();
        if let Some(news) = page.map(|page| page.off_shelf(context, url, bytes)) {
            self.page_news(context, news);
        }
    }

    /// Does what the page's scripts came to.
    fn page_news(&mut self, context: &mut Context, news: scripted::News) {
        use scripted::News;
        self.follow_address();
        self.hear_page(context);
        self.unasked = match &news {
            News::Go(_) | News::Post(..) => !self
                .scripted
                .as_ref()
                .is_some_and(scripted::Scripted::leaves_for_tap),
            News::Reload | News::Travel(_) => true,
            _ => false,
        };
        self.follow_news(context, news);
        self.unasked = false;
    }
    fn follow_news(&mut self, context: &mut Context, news: scripted::News) {
        use scripted::News;
        match news {
            News::Nothing => self.see_to_wishes(context),
            News::Page(html) => {
                self.paint_page(context);
                if self.shows_glass() {
                    self.glass_changed(context, html);
                } else {
                    self.scripts_changed(context, html);
                }
                self.see_to_wishes(context);
            }
            News::Look => {
                self.paint_page(context);
                if self.on_glass() {
                    self.show(context);
                }
                self.see_to_wishes(context);
            }
            News::Link { url, scripted } => {
                // Only Ask::Go leaves a script referrer. A direct tap is led
                // by the page on screen even when its scripts are asleep.
                let by = if scripted {
                    self.who_leaves()
                } else {
                    self.page_leads()
                };
                if !self.offer_link(context, &url, by.clone()) {
                    self.led(by, |browser| browser.open(context, &url));
                }
            }
            News::Go(url) => {
                let in_place = self.only_led_on();
                let site = self.who_leaves();
                self.led(site, |browser| {
                    if in_place {
                        browser.forward_to(context, &url);
                    } else {
                        browser.open(context, &url);
                    }
                });
            }
            News::Post(url, kind, body) => {
                self.forwarded = self.only_led_on();
                let site = self.who_leaves();
                let to = forms::Target::Written(url, kind, body);
                self.led(site, |browser| browser.submit_target(context, to));
            }
            News::Reload => {
                if let Some(url) = self.loaded.as_ref().map(|page| page.url.clone()) {
                    self.forwarded = false;
                    let (page, at) = (self.page_leads(), self.history.position());
                    self.led(page, |browser| browser.fetch(context, &url, Some(at)));
                    self.show(context);
                }
            }
            News::Travel(steps) => {
                self.stepped_from = Some(self.history.position());
                let go = match steps {
                    -1 => self.history.back(),
                    1 => self.history.forward(),
                    _ => Go::Stay,
                };
                let page = self.page_leads();
                self.led(page, |browser| browser.carry_out(context, go));
            }
        }
    }

    /// Whether the page that is about to be left was only on the way to the
    /// next one.
    fn only_led_on(&self) -> bool {
        let page = self.scripted.as_ref();
        page.is_some_and(scripted::Scripted::only_led_on)
    }

    /// Goes on to where the page in front leads by itself. Back is not to end
    /// at that page, which would only lead here once more.
    fn forward_to(&mut self, context: &mut Context, url: &Url) {
        let url = &url.upgraded();
        let front = self.loaded.as_ref();
        let is_within = front.is_some_and(|loaded| loaded.url.same_document(url));
        if is_within
            || self.downloads.is_in_the_way()
            || downloads::supported(url)
            || sample(url).is_some()
        {
            self.open(context, url);
            return;
        }
        if self.pending.is_some() || self.reading.is_some() {
            self.stop(context);
        }
        self.zoom_panel = false;
        self.menu_open = false;
        self.forwarded = true;
        let at = self.history.position();
        self.fetch(context, url, Some(at));
        self.show(context);
    }

    /// Who leads away from the page. The engine knows which of its frames it
    /// was, and only the site of that one may answer for it.
    fn who_leaves(&mut self) -> LedBy {
        let Some(page) = &mut self.scripted else {
            return LedBy::Site("null".into());
        };
        let site = page.leaves().to_owned();
        match page.referrer() {
            Some(from) => LedBy::Page(site, from),
            None => LedBy::Site(site),
        }
    }

    /// Does what the page wants of its sound.
    fn hear_page(&mut self, context: &mut Context) {
        let Some(page) = &mut self.scripted else {
            return;
        };
        let sounds = page.sounds();
        if sounds.is_empty() {
            return;
        }
        let title = self
            .loaded
            .as_ref()
            .map_or("", |loaded| loaded.title.as_str());
        let was_open = self.listening.is_open();
        for sound in sounds {
            self.listening.ask(context, sound, title);
        }
        if was_open || self.listening.is_open() {
            self.show(context);
        }
    }

    fn tell_page(&mut self, context: &mut Context, news: Option<(u32, kobo_page::sound::Heard)>) {
        if let (Some(page), Some((node, how))) = (&mut self.scripted, news) {
            page.heard(context, node, how);
        }
    }

    fn listening_task(
        &mut self,
        context: &mut Context,
        task: TaskId,
        outcome: &TaskOutcome,
    ) -> bool {
        let is_its = self.listening.on_task(context, task, outcome);
        if is_its && self.listening.is_open() {
            self.show(context);
        }
        is_its
    }

    /// Whether a press was for the player. Back shows the page again, and the
    /// sound goes on.
    fn listening_action(&mut self, context: &mut Context, action: ActionId) -> bool {
        if action == action_id("now-playing") && self.menu_open {
            self.menu_open = false;
            self.listening.open();
        } else if !self.listening.press(context, action) {
            return false;
        } else if !self.listening.is_open() {
            let news = self.listening.left();
            self.tell_page(context, news);
        }
        self.show(context);
        true
    }

    /// Has the page painted as it is now.
    fn paint_page(&mut self, context: &mut Context) {
        let Some(page) = self.scripted.as_mut().filter(|page| !page.too_heavy) else {
            return;
        };
        let metrics = context.metrics();
        let wide = page.wide();
        match &mut self.glass {
            Some(glass) if glass.is_for(&metrics, self.zoom, wide) => {
                if let Some(scene) = page.scene() {
                    glass.change(scene, page.moved_to());
                }
            }
            old => {
                // The same part of the page stays in front of the reader as
                // it is enlarged, as near as its height tells if the engine
                // does not know. A page that is still on its way is so much
                // higher each time that this would lead far down.
                let was = old.as_ref().map(|glass| (glass.top(), glass.part()));
                *old = page.glass(&metrics, self.zoom);
                let is_lost = page.has_lost_place();
                match (old, was, page.moved_to()) {
                    (Some(glass), _, Some(top)) => glass.begin_at(top),
                    (Some(glass), Some((_, part)), _) if is_lost => glass.go_to_part(part),
                    (Some(glass), Some((top, _)), _) => glass.begin_at(top),
                    _ => {}
                }
            }
        }
        if self.glass.is_none() {
            self.show_as_text(context);
            return;
        }
        self.to_paint = true;
        self.see_to_window();
        // Last, as a script may scroll to what it has only just put there.
        let goes_to = self.scripted.as_mut().and_then(scripted::Scripted::goes_to);
        if let (Some(glass), Some(top)) = (&mut self.glass, goes_to) {
            glass.begin_at(top);
        }
    }

    /// A window that the page has opened lies over it, and is shown from its
    /// top. When it has gone, the page is where it was.
    fn see_to_window(&mut self) {
        let now = self.scripted.as_mut().and_then(scripted::Scripted::window);
        if let Some(glass) = &mut self.glass {
            match (&self.window, &now) {
                (None, Some(_)) => {
                    self.under_window = glass.top();
                    glass.go_to(0.0);
                }
                (Some(_), None) => glass.go_to(self.under_window),
                _ => {}
            }
        }
        self.window = now;
    }
    /// Closes that window, as its reader wants to. False when there is none.
    fn close_window(&mut self, context: &mut Context) -> bool {
        if self.window.is_none() || !self.on_glass() || self.pending.is_some() {
            return false;
        }
        if let Some(page) = &mut self.scripted {
            page.close_window(context);
        }
        self.paint_page(context);
        self.show(context);
        true
    }

    /// The page cannot be painted, and its text is shown with its pictures.
    fn show_as_text(&mut self, context: &mut Context) {
        self.glass = None;
        if std::mem::replace(&mut self.to_paint, false) {
            self.fetch_pictures(context);
        }
    }

    /// Whether what is on the screen is the painted page.
    fn on_glass(&self) -> bool {
        self.glass.is_some()
            && !self.plain
            && self.loaded.as_ref().is_some_and(|page| page.full.is_none())
            && matches!(self.view, View::Page)
            && !self.form_entry.is_open()
            && self.filling.is_none()
    }

    /// Turns the painted page, or passes a tap on it to the page itself.
    fn glass_action(&mut self, context: &mut Context, action: ActionId) -> bool {
        if !self.on_glass() || self.address.is_open() || self.pending.is_some() {
            return false;
        }
        let Some(glass) = self.glass.as_mut() else {
            return false;
        };
        let forward = action == action_id("next-page")
            || action == action_id(kobo_ui::PageTurns::SCROLL_DOWN);
        let back = action == action_id("previous-page")
            || kobo_ui::PageTurns::scroll_fraction(action).is_some();
        if forward || back {
            if glass.turn(forward) {
                let top = glass.top();
                if let Some(page) = &mut self.scripted {
                    page.scrolled(context, top);
                }
            } else if let (true, Some(page)) = (forward, &mut self.scripted) {
                page.go_on(glass.bottom());
            }
            return true;
        }
        if let Some(fraction) = action.browser_scroll() {
            glass.go_to_part(f32::from(fraction) / f32::from(u16::MAX));
            let top = glass.top();
            if let Some(page) = &mut self.scripted {
                page.scrolled(context, top);
            }
            return true;
        }
        let Some(target) = glass.target(action) else {
            return false;
        };
        let node = target.node;
        self.menu_open = false;
        self.tap_on_glass(context, node);
        true
    }

    /// Whether Return in this form sends it: it has one field, by itself or
    /// on a painted page, where no other button of it is on the screen.
    fn return_sends(&self, index: usize) -> bool {
        self.stands_alone(index)
            || (self.glass.is_some()
                && !self.plain
                && self.loaded.as_ref().is_some_and(|loaded| {
                    forms::forms(&loaded.document.blocks)
                        .get(index)
                        .is_some_and(|form| forms::asks_one_thing(form))
                }))
    }

    /// Shows a change that came while something else was on the screen.
    fn show_changed_page(&mut self, context: &mut Context) {
        if matches!(self.view, View::Page) {
            if let Some(html) = self.changed_page.take() {
                self.scripts_changed(context, html);
            }
        }
    }

    /// Whether the page waits to be shown, and whether it is being read.
    fn waiting_or_reading(&self) -> (bool, bool) {
        let waiting = matches!(self.view, View::Loading(_)) && self.pending.is_none();
        let reading = matches!(self.view, View::Page)
            && !self.address.is_open()
            && !self.form_entry.is_open()
            && self.filling.is_none()
            && !self.menu_open
            && !self.zoom_panel;
        (waiting, reading)
    }

    /// Whether the page is painted wherever it is shown, and its text is only
    /// there for the menu.
    fn shows_glass(&self) -> bool {
        self.glass.is_some()
            && !self.plain
            && self.loaded.as_ref().is_some_and(|page| page.full.is_none())
    }

    /// Shows a painted page that has changed. Its text waits, see
    /// [`Self::bring_text_up`].
    fn glass_changed(&mut self, context: &mut Context, html: String) {
        self.changed_page = None;
        let title = self.scripted.as_mut().and_then(scripted::Scripted::title);
        if let Some(loaded) = &mut self.loaded {
            loaded.newer_text = Some(html.into_bytes());
            if let Some(title) = title.filter(|title| *title != loaded.title) {
                self.library.visit(loaded.url.without_fragment(), &title);
                loaded.title = title;
                self.save_library(context);
            }
        }
        let (waiting, reading) = self.waiting_or_reading();
        if !waiting && !reading {
            return;
        }
        if waiting {
            self.clock.stop(context);
        }
        self.view = View::Page;
        self.show(context);
    }

    /// Makes the text of the page anew if it has changed since that was done.
    fn bring_text_up(&mut self, context: &mut Context) {
        let Some(loaded) = &mut self.loaded else {
            return;
        };
        let Some(html) = loaded.newer_text.take() else {
            return;
        };
        let url = loaded.url.clone();
        let zoom = self.zoom;
        self.set_text(context, &url, &html, false);
        if let Some(loaded) = &mut self.loaded {
            loaded.text_was_made = true;
        }
        // That is of the painted page, which stays as it is.
        if self.glass.is_some() {
            self.zoom = zoom;
        }
    }

    /// Shows what the page's scripts have made of it, at the same place.
    fn scripts_changed(&mut self, context: &mut Context, html: String) {
        let (waiting, reading) = self.waiting_or_reading();
        if !waiting && !reading {
            self.changed_page = Some(html);
            return;
        }
        self.changed_page = None;
        let Some(url) = self.scripted.as_ref().map(|page| page.url.clone()) else {
            return;
        };
        if waiting {
            self.clock.stop(context);
        }
        self.view = View::Page;
        self.set_text(context, &url, html.as_bytes(), waiting);
        self.show(context);
    }

    fn set_text(&mut self, context: &mut Context, url: &Url, html: &[u8], waiting: bool) {
        // The page numbers of a changed page mean nothing, so a reader who has
        // turned pages is taken back to the text that was in front of them.
        // Before that it is a page that is still arriving, and opens like one.
        let reading = self
            .loaded
            .as_ref()
            .filter(|loaded| !waiting && self.opened_at != Some(loaded.page))
            .map(Reading::of);
        if self.opened_at.is_some() {
            self.history.set_position(0, None);
        }
        self.show_document_noted(context, url, html, None, None);
        if let Some(reading) = reading {
            let place = self
                .loaded
                .as_ref()
                .and_then(|loaded| Some(reading.find(loaded)? + loaded.lead));
            let page = place.and_then(|place| self.place_page(context, place));
            self.turn_to(context, page.unwrap_or(0));
            self.opened_at = None;
        } else {
            self.opened_at = self.loaded.as_ref().map(|loaded| loaded.page);
        }
    }

    /// Moves the bar that says how long a page has been on its way. False when
    /// the answer was for something else.
    fn clock_task(&mut self, context: &mut Context, task: TaskId, outcome: &TaskOutcome) -> bool {
        let previous_step = self.loading_step();
        if !self.clock.on_task(context, task, outcome) {
            return false;
        }
        let waits = matches!(self.view, View::Loading(_))
            || self.live.as_ref().is_some_and(live::Session::starting);
        if waits && !self.address.is_open() && self.loading_step() != previous_step {
            self.show(context);
        }
        true
    }

    /// Writes down what sites have left since this was last done. Whatever
    /// comes too soon after that waits for the next event, or until Browse is
    /// left.
    fn keep_cookies(&mut self, context: &mut Context) {
        if jar::are_on() {
            let _ = self.kept.cookies().keep(context);
            self.kept.sites().keep(context, false);
        }
        self.kept.keep_files(context, false);
    }

    /// Asks for the page that had to wait for a place.
    fn ask_for_next(&mut self, context: &mut Context) {
        match self.next.take() {
            Some(Next::Get(url, stepped_from, led, unasked)) => {
                self.led = led;
                self.unasked = unasked;
                self.fetch(context, &url, stepped_from);
                self.led = None;
                self.unasked = false;
            }
            Some(Next::Post(url, kind, body, led, unasked)) => {
                self.led = led;
                self.unasked = unasked;
                self.post(context, url, kind, body);
                self.led = None;
                self.unasked = false;
            }
            Some(Next::On(pending)) => self.send_on(context, *pending),
            None => {}
        }
    }

    fn begin_navigation(&mut self, context: &mut Context) {
        self.end_scripts(context);
        self.next = None;
        self.handoff.moved_on(context);
        self.render_after_pairing = None;
        self.forget_reading();
        if let Some(pending) = self.pending.take() {
            self.companion.cancel(context);
            context.cancel(pending.task);
        }
        // Navigation retires the frame when it starts, not when the next
        // page lands: until then the old page's frame matches nothing.
        self.css.clear();
        self.sheets.clear(context);
        self.images.clear(context);
        self.image_owner = None;
        self.sheet_owner = None;
    }

    /// Sends a form of the page in front.
    fn send_form(&mut self, context: &mut Context, target: forms::Target) {
        self.forwarded = false;
        let page = self.page_leads();
        self.led(page, |browser| browser.submit_target(context, target));
    }

    fn submit_target(&mut self, context: &mut Context, target: forms::Target) {
        match target {
            forms::Target::Get(url) => self.open_from_page(context, &url),
            forms::Target::Review(index, submit) => {
                self.view = View::PostConfirm(index, submit);
                self.show(context);
            }
            forms::Target::Post(url, body) => {
                self.post(context, url, FORM.into(), Arc::new(body.into_bytes()));
            }
            forms::Target::Written(url, kind, body) => self.post(context, url, kind, body),
        }
    }

    /// Sends a form that is written in this way, and shows what comes back.
    fn post(&mut self, context: &mut Context, url: Url, kind: String, body: Arc<Vec<u8>>) {
        let stepped_from = self.forwarded.then(|| self.history.position());
        self.put_aside(context, stepped_from);
        self.begin_navigation(context);
        match self.ask_for(context, &url, Some((&kind, &body))) {
            Ok((task, errand)) => {
                self.pending = Some(Pending {
                    report_address: false,
                    post: true,
                    refreshes: 0,
                    task,
                    url: url.clone(),
                    stepped_from,
                    errand,
                    declared: None,
                    leaves_no_copy: false,
                    rules: rules::Rules::new(),
                    attached: None,
                    unasked: self.unasked,
                });
                self.view = View::Loading(url);
                self.clock.stop(context);
                self.clock.start(context);
            }
            Err(Held::ForNow) => {
                self.view = View::Loading(url.clone());
                self.next = Some(Next::Post(url, kind, body, self.led.clone(), self.unasked));
            }
            Err(Held::ForGood) => self.view = View::PostFailed(Failure::Unreachable),
        }
        self.show(context);
    }

    fn fetch(&mut self, context: &mut Context, url: &Url, stepped_from: Option<usize>) {
        self.forwarded &= stepped_from == Some(self.history.position());
        self.put_aside(context, stepped_from);
        self.begin_navigation(context);
        // Pairing is permission to offer JavaScript, never to share navigation.
        let report_address = archive::Page::for_url(url).is_none();
        self.view = View::Loading(url.clone());
        let (task, errand) = match self.ask_for(context, url, None) {
            Ok(asked) => asked,
            Err(Held::ForNow) => {
                self.next = Some(Next::Get(
                    url.clone(),
                    stepped_from,
                    self.led.clone(),
                    self.unasked,
                ));
                return;
            }
            Err(Held::ForGood) => {
                self.failed(context, url, Failure::Unreachable, stepped_from);
                return;
            }
        };
        self.pending = Some(Pending {
            report_address,
            post: false,
            refreshes: 0,
            task,
            url: url.clone(),
            stepped_from,
            errand,
            declared: None,
            leaves_no_copy: false,
            rules: rules::Rules::new(),
            attached: None,
            unasked: self.unasked,
        });
        // A new request is a new wait.
        self.clock.stop(context);
        self.clock.start(context);
    }

    fn failed(
        &mut self,
        context: &mut Context,
        url: &Url,
        failure: Failure,
        stepped_from: Option<usize>,
    ) {
        if matches!(failure, Failure::Offline | Failure::Unreachable)
            && self.saved.read(context, &cache_key(url))
        {
            // The Loading screen stays up while the copy comes off the shelf.
            self.reading = Some((url.clone(), failure, stepped_from));
            return;
        }
        self.show_failure(url, failure, stepped_from);
    }

    fn show_failure(&mut self, url: &Url, failure: Failure, stepped_from: Option<usize>) {
        self.zoom_panel = false;
        self.menu_open = false;
        if let Some(position) = stepped_from {
            // Back or Forward moved history onto a page that did not come;
            // the page still on screen is the one history should name.
            self.history.return_to(position);
        }
        self.retry = Some(url.clone());
        self.css.clear();
        self.view = View::Failed(url.clone(), failure);
    }

    fn show_capture(&mut self, context: &mut Context, html: &[u8], page: Box<page_mode::PageMode>) {
        let pending = self.pending.take().expect("active companion request");
        self.clock.stop(context);
        if pending.stepped_from.is_none() {
            let _ = self.navigate(pending.url.clone());
        }
        self.view = View::Page;
        self.show_document_noted(
            context,
            &pending.url,
            html,
            None,
            Some(InitialView::Capture(page)),
        );
        self.saved.keep(context, &cache_key(&pending.url), html);
    }

    // Follow immediate HTTPS refreshes from the head or a noscript fallback.
    // Keep them within the current navigation, with a separate hop limit.
    fn follow_refresh(&mut self, context: &mut Context, pending: &Pending, body: &[u8]) -> bool {
        if pending.refreshes >= 4 {
            return false;
        }
        let Some(next) = kobo_web_document::immediate_refresh(body, &pending.url) else {
            return false;
        };
        let site = LedBy::Site(pending.url.origin());
        self.unasked = pending.unasked;
        self.led(site, |browser| {
            browser.fetch(context, &next, pending.stepped_from);
        });
        self.unasked = false;
        if let Some(request) = &mut self.pending {
            request.refreshes = pending.refreshes + 1;
        }
        true
    }

    fn arrived(&mut self, context: &mut Context, pending: &Pending, body: &[u8], kind: Kind) {
        if matches!(kind, Kind::Unsupported(_)) {
            self.display(
                context,
                pending.url.clone(),
                pending.stepped_from,
                body,
                None,
                kind,
            );
            return;
        }
        let adapted = archive::Page::for_url(&pending.url).and_then(|page| page.render(body));
        // Painted, the page has its own order and brings its own menus.
        let article = (self.plain && kind == Kind::Html)
            .then(|| wikipedia::article(&pending.url, body))
            .flatten();
        let remade = adapted.as_deref().or(article.as_deref());
        // What Browse has written itself is in no other encoding than its own.
        let rules = match remade {
            Some(_) => rules::without_encoding(&pending.rules),
            None => pending.rules.clone(),
        };
        let body = remade.unwrap_or(body);
        let kind = if remade.is_some() { Kind::Html } else { kind };
        self.rules.clone_from(&rules);
        if self.display(
            context,
            pending.url.clone(),
            pending.stepped_from,
            body,
            None,
            kind,
        ) && !pending.leaves_no_copy
        {
            // Preserve a server's classification even when the leading bytes
            // suggest something else. Keep the old format for untyped HTML.
            let copy = match kind {
                Kind::Plain => Some([PLAIN_COPY, body].concat()),
                Kind::Html if pending.declared.is_some() || remade.is_some() => {
                    rules::behind([HTML_COPY, body].concat(), &rules)
                }
                Kind::Html => rules::behind(body, &rules),
                Kind::Unsupported(_) => None,
            };
            if let Some(copy) = copy {
                self.saved.keep(context, &cache_key(&pending.url), &copy);
            }
        }
    }

    /// Shows a response as the page for `url`, with an optional line above
    /// it. Returns whether it was a page.
    fn display(
        &mut self,
        context: &mut Context,
        url: Url,
        stepped_from: Option<usize>,
        body: &[u8],
        note: Option<String>,
        kind: Kind,
    ) -> bool {
        self.zoom_panel = false;
        self.menu_open = false;
        match kind {
            // What led here is still in the history, and another try takes
            // its place there.
            Kind::Unsupported(what) => {
                if let Some(position) = stepped_from {
                    self.history.return_to(position);
                }
                self.view = View::Unsupported(url, what);
                false
            }
            kind => {
                let forwarded = std::mem::take(&mut self.forwarded);
                self.hand_to_left();
                if stepped_from.is_none() {
                    let _ = self.navigate(url.clone());
                } else {
                    self.history.redirected(&url);
                }
                // Before the page is laid out, so the pictures on its first
                // screen are measured on the page and not the Loading screen.
                self.view = View::Page;
                if kind == Kind::Plain {
                    let html = plain_page(body);
                    #[cfg(test)]
                    {
                        self.observation_input =
                            Some(arrival_observation::ObservationInput::PlainWrapped {
                                origin_len: body.len(),
                                origin_utf8_valid: std::str::from_utf8(body).is_ok(),
                                wrapped_len: html.len(),
                            });
                    }
                    self.show_document_noted(context, &url, html.as_bytes(), note, None);
                } else {
                    #[cfg(test)]
                    {
                        self.observation_input =
                            Some(arrival_observation::ObservationInput::Markup { len: body.len() });
                    }
                    let kept = note.clone();
                    self.to_paint = !self.plain && sample(&url).is_none();
                    if self.to_paint && note.is_none() {
                        // Its text would only keep it from being painted.
                        self.show_document_noted(context, &url, &[], None, None);
                        if let Some(loaded) = &mut self.loaded {
                            loaded.newer_text = Some(body.to_vec());
                        }
                    } else {
                        self.show_document_noted(context, &url, body, note, None);
                    }
                    self.view = View::Page;
                    let came_back = stepped_from.is_some() && !forwarded;
                    self.run_scripts(context, &url, body, came_back, kept.as_deref());
                    return true;
                }
                self.view = View::Page;
                true
            }
        }
    }

    fn stored(&mut self, context: &mut Context, from: Option<&str>, result: &StoreResult) {
        self.validate_css(context);
        self.refresh_painted_sheets(context);
        if let StoreResult::Loaded { key, value } = result {
            if key == kobo_browser_core::chromium::KEY {
                self.pairing_loaded(context, value.as_deref());
                return;
            }
            if key == "browser-home" {
                if self.home_page.is_none() {
                    self.home_page = value
                        .as_deref()
                        .and_then(|v| std::str::from_utf8(v).ok())
                        .and_then(|v| Url::parse(start_page::kept_home(v)).ok())
                        .filter(|url| samples_enabled() || !sample_address(url))
                        .or_else(|| Url::parse(start_page::SITES[0].home).ok());
                }
                if std::mem::take(&mut self.opening_home) {
                    if let Some(url) = self.home_page.clone() {
                        self.open_by_hand(context, &url);
                    }
                }
                return;
            }
            if key == start_page::SEARCHES {
                self.searches = start_page::kept(value.as_deref());
                return;
            }
            if key == KNOWS_NEW {
                // Without a place to keep the answer nobody is asked, as it
                // would be asked each time.
                if value.is_none() {
                    self.says_new = true;
                    self.show(context);
                }
                return;
            }
            if key == BLOCKS_ADS {
                self.blocks_ads.set(value.as_deref() != Some(b"off"));
                return;
            }
            if key == "browser-library" && self.library_state == LibraryState::Loading {
                let mut library = value.as_deref().map(Library::decode).unwrap_or_default();
                if !samples_enabled() {
                    remove_sample_places(&mut library);
                }
                // A page can arrive before the startup store load. Keep
                // visits made in this process ahead of older stored visits.
                let pending_changes =
                    !self.library.recent.is_empty() || !self.library.bookmarks.is_empty();
                for place in self.library.bookmarks.iter().rev() {
                    if !library.contains(&place.url) {
                        library.toggle(place.url.clone(), &place.title);
                    }
                }
                for place in self.library.recent.iter().rev() {
                    library.visit(place.url.clone(), &place.title);
                }
                self.library = library;
                self.library_state = LibraryState::Ready;
                if pending_changes {
                    self.save_library(context);
                }
                self.show(context);
                return;
            }
        }
        if from == Some("browser-home") && std::mem::take(&mut self.opening_home) {
            self.show(context);
            return;
        }
        match self.saved.heard(context, from, result) {
            Heard::Elsewhere | Heard::Handled => {}
            Heard::Read {
                url: key, bytes, ..
            } if key.starts_with("sheet ") => {
                self.sheet_off_shelf(context, &key["sheet ".len()..], Some(bytes));
            }
            Heard::Unreadable { url: key } if key.starts_with("sheet ") => {
                self.sheet_off_shelf(context, &key["sheet ".len()..], None);
            }
            Heard::Read {
                url: key, bytes, ..
            } if self.pictures.reads(&key) => {
                self.saved.touch(context, &key);
                if self.pictures.off_shelf(context, &key, Some(&bytes)) {
                    self.show(context);
                } else {
                    self.saved.forget_url(context, &key);
                    self.fetch_pictures(context);
                }
            }
            Heard::Unreadable { url: key } if self.pictures.reads(&key) => {
                self.pictures.off_shelf(context, &key, None);
                self.fetch_pictures(context);
            }
            heard => {
                if self.reading.is_some() {
                    self.read_back(context, heard);
                    self.show(context);
                }
            }
        }
    }

    /// A kept copy came off the shelf, or could not.
    fn read_back(&mut self, context: &mut Context, heard: Heard) {
        let Some((url, failure, stepped_from)) = self.reading.take() else {
            return;
        };
        match heard {
            Heard::Read {
                url: key,
                bytes,
                fetched,
            } if key == cache_key(&url) => {
                let why = lower_first(failure.explain().0);
                let note = match self.saved.when(fetched) {
                    Some(when) => {
                        format!("Saved copy from {when}: {why}, so it may not be the latest.")
                    }
                    None => format!("Saved copy: {why}, so it may not be the latest."),
                };
                self.saved.touch(context, &key);
                let (body, kind) = saved_body(&bytes);
                self.display(context, url, stepped_from, body, Some(note), kind);
            }
            _ => self.show_failure(&url, failure, stepped_from),
        }
    }

    fn show_document(&mut self, context: &mut Context, url: &Url, bytes: &[u8]) {
        #[cfg(test)]
        {
            self.observation_input =
                Some(arrival_observation::ObservationInput::Markup { len: bytes.len() });
        }
        self.show_document_noted(context, url, bytes, None, None);
    }

    /// Lets go of all that belongs to the page in front and not to Browse.
    fn clear_page(&mut self, context: &mut Context) {
        self.clear_panel(context);
        for key in self.pictures.clear(context) {
            self.saved.stop_reading(&key);
        }
        if let Some(task) = self.pager.take() {
            context.cancel(task);
        }
        // The text of a painted page is made while that page is being read.
        // Its picture stays, or the page is white the next time the reader
        // draws its screen, after a sleep for one.
        if !self.on_glass() {
            glass::let_go(context, self.glass.as_ref());
        }
        // A new document replaces any staged frame before it is parsed.
        self.css.clear();
        self.sheets.clear(context);
        self.images.clear(context);
        self.image_owner = None;
    }

    #[expect(
        clippy::too_many_lines,
        reason = "keep related view transitions together"
    )]
    fn show_document_noted(
        &mut self,
        context: &mut Context,
        url: &Url,
        bytes: &[u8],
        note: Option<String>,
        initial: Option<InitialView>,
    ) {
        // Each arriving native document starts at actual size. Painted zoom is
        // an explicit page operation, never a label carried onto native prose.
        self.zoom = 100;
        self.clear_page(context);
        let media = page_mode::PageMode::css_width(&context.metrics(), self.zoom)
            .and_then(kobo_web_document::MediaContext::new)
            .map(kobo_web_document::MediaContext::with_light_scheme);
        // The arrival's parse. Enabled stage only: it owns a copy (<= the input ceiling) that the parse and
        // preparation both read. Disabled keeps the exact existing call and allocates nothing.
        #[cfg(not(test))]
        let parsed = css_stage::ParsedArrival::parse(
            bytes,
            url,
            self.css.is_enabled(),
            self.pictures.colour(),
            media,
        );
        #[cfg(test)]
        let mut parsed = {
            let input = self
                .observation_input
                .take()
                .unwrap_or(arrival_observation::ObservationInput::Markup { len: bytes.len() });
            css_stage::ParsedArrival::parse(
                bytes,
                url,
                self.css.is_enabled(),
                input,
                self.loaded.is_some(),
                self.pictures.colour(),
                media,
            )
        };
        #[cfg(test)]
        {
            self.last_observation = Some(parsed.take_observation());
            self.observation_count += 1;
        }
        let document = parsed.document();
        let mut title = document
            .title
            .clone()
            .unwrap_or_else(|| url.host().to_owned());
        if note.is_some() {
            // The note is on the first screen only; the bar is on every one,
            // so a copy reopened further in still says what it is.
            title = format!("Saved: {title}");
        }
        let (paginator, lead) = paginator_for(document, note.as_deref());
        // Admission consumes the arrival's own parse (document + the source it was parsed from) and hands the
        // document back, so the retained source is dropped here, before the reader is built: production records
        // eligibility and stops, never publishing.
        let metrics = context.metrics();
        let colour = self.pictures.colour();
        #[cfg(not(test))]
        let document = self.css.admit_parsed(parsed, &metrics, colour);
        // TEST-ONLY (116 v3): the SAME admission through the ONE private
        // local producer entry. The non-escaping closure borrows the SAME
        // arriving `bytes` only as the no-source fallback; with a source the
        // preparer reads the Admission's captured buffer and the parse's
        // consumed record decides the binding.
        #[cfg(test)]
        let document = {
            let drops = std::rc::Rc::clone(&self.frame_drops);
            let produce = move |admission: &css_stage::Admission| {
                arrival_prep::prepare_real_frame_consumed(
                    bytes,
                    admission,
                    admission.consumed(),
                    &drops,
                )
            };
            self.css
                .admit_test_parsed(parsed, &metrics, colour, produce)
        };
        let (restore, place) = self
            .history
            .current()
            .map_or((0, None), |entry| (entry.page, entry.place));
        let mut paginator = paginator;
        if let Some(place) = place.filter(|_| restore > 0 && note.is_some()) {
            paginator.break_before_place(place + lead);
        }
        self.editing = None;
        self.cancel_estimate(context);
        self.location_site = None;
        self.form_entry.close();
        // Wait until the next document arrives. A failed or cancelled
        // navigation still needs the current page intact.
        if let Some(old) = self.loaded.as_mut().filter(|old| old.url != *url) {
            self.previous_index = IndexSnapshot::take(old);
        }
        let page_source = page_mode::retain_source(bytes, &document);
        let article_source = (page_source.is_none()
            && self.scripted.is_none()
            && bytes.len() <= fetch::MAX_PAGE_BYTES as usize)
            .then(|| bytes.to_vec());
        self.loaded = Some(Loaded {
            reader_scale: None,
            page_source,
            article_source,
            resource_width: None,
            linked_sheets: Vec::new(),
            linked_images: page_images::External::new(),
            styling_limited: false,
            paint_requested: false,
            article_before_paint: None,
            newer_text: None,
            text_was_made: false,
            reader_return_place: None,
            style_anchor: None,
            style_scroll: None,
            painted: None,
            paint_refused: false,
            url: url.clone(),
            title,
            document,
            paginator,
            page: 0,
            lead,
            note,
            full: None,
        });
        // Linked sheets are fetched only when the CSS stage is enabled AND admission left a candidate (a refused
        // page never costs a fetch); production is never enabled, so it starts no extra task. The result is held for the future pipeline and changes nothing on screen.
        self.sheet_owner = None;
        if self.css.is_enabled() && self.css.candidate_held() {
            let media = u32::try_from(metrics.width)
                .ok()
                .and_then(kobo_web_document::MediaContext::new)
                .map(kobo_web_document::MediaContext::with_light_scheme);
            let census =
                kobo_web_document::host_stylesheet_links(bytes, url, &Limits::DEFAULT, media);
            self.sheets.begin(context, &census);
        }
        // Avoid paginating hundreds of menu links to reach an article.
        // Keep the full document available through the Reader switch. A page
        // that is to be painted shows its own order, and a trimmed one would
        // stand in the way of that.
        let article = !self.to_paint
            && restore == 0
            && lead == 0
            && url.fragment().is_none()
            && initial.is_none()
            && self
                .loaded
                .as_ref()
                .is_some_and(|loaded| long_article_menu(&loaded.document));
        // If the existing main anchor already lands on the headline within
        // our pagination budget, keep the preceding pages a tap away.
        let at_headline = self.loaded.as_ref().is_some_and(|loaded| {
            let doc = &loaded.document;
            let first = doc.reader.first().and_then(|&i| doc.blocks.get(i));
            matches!(first, Some(kobo_web_document::Block::Heading { anchor: Some(anchor), .. })
                if Some(anchor) == doc.main.as_ref())
        });
        let article = article && (!at_headline || self.main_page(context).is_none());
        if article {
            self.toggle_reader(context);
        }
        let page = match (url.fragment(), place) {
            (_, Some(place)) if restore > 0 => {
                self.place_page(context, place + lead).unwrap_or(restore)
            }
            (Some(fragment), _) if restore == 0 => {
                self.fragment_page(context, fragment).unwrap_or(0)
            }
            // A new page opens where its own content starts, past the site's
            // menus; they are a page turn back. A saved copy still opens on
            // its first screen, which says when it was saved.
            (None, _) if restore == 0 && lead == 0 => self.main_page(context).unwrap_or(0),
            _ => restore,
        };
        // Choose the initial presentation before starting native image work.
        self.turn_to_with_native_fetch(context, page, false);
        let restored = match initial {
            Some(InitialView::Index(bundle)) => self.restore_index(&metrics, bundle),
            Some(InitialView::Capture(mut page))
                if self
                    .loaded
                    .as_ref()
                    .is_some_and(|loaded| can_start_painted(&loaded.document)) =>
            {
                let key = url.to_string();
                if let Some((100, top)) = self.scroll_places.get(&key) {
                    page.restore_scroll(*top);
                }
                if let Some(loaded) = self.loaded.as_mut() {
                    loaded.painted = Some(*page);
                }
                true
            }
            Some(InitialView::Capture(_)) | None => false,
        };
        if !restored && page == 0 && !article {
            self.panel = self
                .loaded
                .as_ref()
                .and_then(|l| search::Panel::new(l, context));
        }
        if !restored && self.panel.is_none() {
            // Reader is cheaper for prose. Preserve the layout of link-heavy
            // indexes on monochrome readers and authored RGB on colour panels.
            // Keep native forms, fragment/history positions and saved-copy notices
            // until those semantics have a matching painted presentation. A page
            // that paints itself needs none of it.
            if !article
                && !self.paints_itself()
                && page == 0
                && bytes.len() <= AUTO_PAGE_BYTES
                && (self.pictures.colour()
                    || (sample(url).is_none()
                        && self
                            .loaded
                            .as_ref()
                            .is_some_and(|page| page.document.links.len() >= 8)))
                && restore == 0
                && url.fragment().is_none()
                && self
                    .loaded
                    .as_ref()
                    .is_some_and(|loaded| loaded.note.is_none())
            {
                if let Some(loaded) = self.loaded.as_mut() {
                    if can_start_painted(&loaded.document) {
                        loaded.paint_requested = true;
                        loaded.painted = loaded.paint_source().and_then(|source| {
                            page_mode::PageMode::build(source, &loaded.title, &metrics)
                        });
                        loaded.paint_refused = loaded.painted.is_none();
                    }
                }
            }
            if let Some((zoom, top)) = self.scroll_places.get(&url.to_string()).copied() {
                if url.fragment().is_none() {
                    if let Some(loaded) = self.loaded.as_mut() {
                        if loaded.note.is_none() && can_start_painted(&loaded.document) {
                            loaded.paint_requested = true;
                            loaded.style_scroll = Some(top);
                            self.zoom = zoom;
                            loaded.painted = loaded.paint_source().and_then(|bytes| {
                                page_mode::PageMode::build_zoom(
                                    bytes,
                                    &loaded.title,
                                    &metrics,
                                    zoom,
                                )
                            });
                            if let Some(painted) = loaded.painted.as_mut() {
                                painted.restore_scroll(top);
                                self.zoom = zoom;
                            }
                        }
                    }
                }
            }
        }
        self.refresh_painted_sheets(context);
        self.fetch_pictures(context);
        if let Some(loaded) = &self.loaded {
            let title = loaded
                .document
                .title
                .as_deref()
                .unwrap_or_else(|| loaded.url.host());
            self.library.visit(loaded.url.without_fragment(), title);
            self.save_library(context);
        }
    }

    fn restore_index(&mut self, metrics: &DisplayMetrics, assets: IndexAssets) -> bool {
        let Some(loaded) = self.loaded.as_mut() else {
            return false;
        };
        let key = loaded.url.to_string();
        let (zoom, top) = self.scroll_places.get(&key).copied().unwrap_or((100, 0));
        if page_mode::PageMode::css_width(metrics, zoom) != Some(assets.width) {
            return false;
        }
        let Some(mut painted) = loaded.paint_source().and_then(|source| {
            page_mode::PageMode::build_zoom_with_resources(
                source,
                &assets.sheets,
                &assets.images,
                &loaded.title,
                metrics,
                zoom,
            )
        }) else {
            return false;
        };
        painted.restore_scroll(top);
        loaded.linked_sheets = assets.sheets;
        loaded.linked_images = assets.images;
        loaded.resource_width = Some(assets.width);
        loaded.paint_requested = true;
        loaded.painted = Some(painted);
        self.zoom = zoom;
        self.sheet_owner = Some((key, assets.width));
        self.image_owner.clone_from(&self.sheet_owner);
        true
    }

    /// Begin only after the first readable frame is ready. Identity includes the painter's CSS width.
    fn refresh_painted_sheets(&mut self, context: &mut Context) {
        if self.paints_itself()
            || self.pending.is_some()
            || self.reading.is_some()
            || matches!(
                self.view,
                View::Loading(_) | View::Start | View::Failed(..) | View::Unsupported(..)
            )
        {
            return;
        }
        let Some(loaded) = self.loaded.as_ref() else {
            return;
        };
        if !loaded.paint_requested
            || loaded.note.is_some()
            || loaded.full.is_some()
            || loaded.url.fragment().is_some()
        {
            return;
        }
        let Some(bytes) = loaded.paint_source() else {
            return;
        };
        let Some(width) = page_mode::PageMode::css_width(&context.metrics(), self.zoom) else {
            return;
        };
        let key = (loaded.url.to_string(), width);
        if self.sheet_owner.as_ref() == Some(&key) {
            self.begin_painted_images(context);
            return;
        }
        let Some(census) =
            page_mode::PageMode::sheet_census(bytes, &loaded.url, &context.metrics(), self.zoom)
        else {
            return;
        };
        self.sheet_owner = Some(key);
        self.sheets
            .begin_with_budget(context, &census, page_mode::SHEET_BUDGET);
        self.images.clear(context);
        self.image_owner = None;
        if let Some(loaded) = self.loaded.as_mut() {
            loaded.resource_width = None;
            loaded.linked_sheets.clear();
            loaded.linked_images.clear();
            loaded.styling_limited = false;
        }
        if !census.links.is_empty()
            || matches!(
                self.sheets.outcome(),
                Some(sheet_supply::Outcome::Failed(_))
            )
        {
            self.settle_painted_sheets(context);
        }
        self.begin_painted_images(context);
    }

    /// Once the sheets are in and a styled page is on screen, asks for its external images (once per page and
    /// width). The readable frame is already up; the images repaint it when they settle.
    fn begin_painted_images(&mut self, context: &mut Context) {
        let Some(owner) = self.sheet_owner.clone() else {
            return;
        };
        if self.image_owner.as_ref() == Some(&owner) {
            return;
        }
        let Some(sheet_supply::Outcome::Ready(bodies)) = self.sheets.outcome() else {
            return;
        };
        let Some(loaded) = self.loaded.as_ref() else {
            return;
        };
        if loaded.url.to_string() != owner.0
            || page_mode::PageMode::css_width(&context.metrics(), self.zoom) != Some(owner.1)
        {
            return;
        }
        if !loaded.paint_requested
            || loaded.painted.is_none()
            || loaded.note.is_some()
            || loaded.full.is_some()
        {
            return;
        }
        let sources = loaded
            .page_source
            .as_deref()
            .map(|bytes| {
                page_mode::PageMode::external_image_sources(
                    bytes,
                    bodies,
                    &loaded.url,
                    &context.metrics(),
                    self.zoom,
                )
            })
            .unwrap_or_default();
        self.image_owner = Some(owner);
        if !sources.is_empty() {
            self.images.begin(context, &sources);
            self.settle_painted_images(context);
        }
    }

    fn settle_painted_sheets(&mut self, context: &mut Context) {
        let Some((url, width)) = self.sheet_owner.as_ref() else {
            return;
        };
        let Some(loaded) = self.loaded.as_mut() else {
            return;
        };
        if loaded.url.to_string() != *url
            || page_mode::PageMode::css_width(&context.metrics(), self.zoom) != Some(*width)
        {
            return;
        }
        match self.sheets.outcome() {
            Some(sheet_supply::Outcome::Ready(bodies)) => {
                loaded.linked_sheets.clone_from(bodies);
                // Reader/form/menu/keyboard choice stays untouched. Never force a page-mode switch.
                if loaded.paint_requested
                    && loaded.url.fragment().is_none()
                    && loaded.note.is_none()
                    && loaded.full.is_none()
                {
                    let anchor = loaded.style_anchor.take().or_else(|| {
                        loaded
                            .style_scroll
                            .is_none()
                            .then(|| {
                                loaded
                                    .painted
                                    .as_ref()
                                    .and_then(page_mode::PageMode::reading_anchor)
                            })
                            .flatten()
                    });
                    if let Some(mut styled) = loaded.paint_source().and_then(|bytes| {
                        page_mode::PageMode::build_zoom_with_sheets(
                            bytes,
                            bodies,
                            &loaded.title,
                            &context.metrics(),
                            self.zoom,
                        )
                    }) {
                        if let Some(anchor) = anchor {
                            styled.restore_anchor(anchor);
                        } else if let Some(top) = loaded.style_scroll.take() {
                            styled.restore_scroll(top);
                        }
                        if styled.scroll_position() > 0 {
                            if self.scroll_places.len() >= 64
                                && !self.scroll_places.contains_key(url)
                            {
                                if let Some(first) = self.scroll_places.keys().next().cloned() {
                                    self.scroll_places.remove(&first);
                                }
                            }
                            self.scroll_places
                                .insert(url.clone(), (self.zoom, styled.scroll_position()));
                        }
                        loaded.paint_refused = false;
                        loaded.painted = Some(styled);
                    } else {
                        loaded.styling_limited = true;
                    }
                }
            }
            Some(sheet_supply::Outcome::Failed(_)) => loaded.styling_limited = true,
            None => {}
        }
    }

    /// Repaints once with the settled external images, keeping the reading place. Nothing changes when no image
    /// survived the refusals.
    fn settle_painted_images(&mut self, context: &mut Context) {
        let Some((url, width)) = self.sheet_owner.as_ref() else {
            return;
        };
        let Some(loaded) = self.loaded.as_mut() else {
            return;
        };
        if loaded.url.to_string() != *url
            || page_mode::PageMode::css_width(&context.metrics(), self.zoom) != Some(*width)
        {
            return;
        }
        let Some(bodies) = self.images.outcome() else {
            return;
        };
        if bodies.is_empty()
            || !loaded.paint_requested
            || loaded.painted.is_none()
            || loaded.note.is_some()
            || loaded.full.is_some()
        {
            return;
        }
        // Reader decodes pictures one screen at a time. Use it when
        // article illustrations cannot coexist in Page's pixel budget.
        // CSS backgrounds and other assets absent from Reader do not count.
        let mut remaining = page_images::MAX_PIXELS;
        if bodies.iter().any(|(src, bytes)| {
            if !loaded.url.join(src).is_ok_and(|url| {
                loaded
                    .document
                    .images()
                    .iter()
                    .any(|i| i.local.is_none() && i.src == url)
            }) {
                return false;
            }
            if local_art::strip_size(bytes).is_some() {
                return true;
            }
            if !image_supply::supported_raster(bytes) {
                return false;
            }
            let Some((w, h)) = decoder::size(bytes) else {
                return false;
            };
            let pixels = u64::from(w) * u64::from(h);
            if pixels > kobo_image::MAX_PIXELS {
                return false;
            }
            let Some(left) = remaining.checked_sub(pixels) else {
                return true;
            };
            remaining = left;
            false
        }) {
            self.scroll_places.remove(url);
            loaded.paint_requested = false;
            loaded.painted = None;
            loaded.linked_images.clear();
            self.images.clear(context);
            glass::let_go(context, self.glass.as_ref());
            self.fetch_pictures(context);
            return;
        }
        loaded.resource_width = Some(*width);
        loaded.linked_images = bodies.clone();
        let anchor = loaded
            .painted
            .as_ref()
            .and_then(page_mode::PageMode::reading_anchor);
        let top = loaded
            .painted
            .as_ref()
            .map(page_mode::PageMode::scroll_position);
        if let Some(mut styled) = loaded.paint_source().and_then(|bytes| {
            page_mode::PageMode::build_zoom_with_resources(
                bytes,
                &loaded.linked_sheets,
                &loaded.linked_images,
                &loaded.title,
                &context.metrics(),
                self.zoom,
            )
        }) {
            if let Some(anchor) = anchor.filter(|_| top.unwrap_or(0) > 0) {
                styled.restore_anchor(anchor);
            }
            loaded.painted = Some(styled);
        }
    }

    fn save_library(&self, context: &mut Context) {
        if self.library_state == LibraryState::Ready {
            context
                .store()
                .save("browser-library", self.library.encode());
        }
    }

    /// Makes pages until `page` and the one after it exist, or the document
    /// runs out.
    fn make_pages(&mut self, context: &Context, page: usize) {
        let metrics = context.metrics();
        let Some(loaded) = self.loaded.as_mut() else {
            return;
        };
        let address = loaded.url.to_string();
        let mut fits = |pieces: &[Piece]| {
            browser_chrome::reader_page_fits(
                &loaded.title,
                &address,
                pieces,
                &metrics,
                loaded.reader_scale,
            )
        };
        while loaded.paginator.pages().len() <= page.saturating_add(1)
            && loaded.paginator.next_page(&mut fits)
        {}
    }

    fn needs_more_pages(&self) -> bool {
        self.loaded.as_ref().is_some_and(|loaded| {
            loaded.painted.is_none()
                && !loaded.paginator.done()
                && loaded.paginator.pages().len() < loaded.page.saturating_add(PAGES_AHEAD)
        })
    }

    /// Yield to input between batches and stop once the lookahead is full.
    fn keep_paging(&mut self, context: &mut Context) {
        if let Some(task) = self.pager.take() {
            context.cancel(task);
        }
        if self.needs_more_pages() {
            self.pager = context.spawn(Task::Sleep { seconds: 0 });
        }
    }

    /// One background step: a few more pages, then either another nap or,
    /// once the last page exists, a repaint so the count appears.
    fn page_on(&mut self, context: &mut Context) {
        if !self.needs_more_pages() {
            return;
        }
        let made = self
            .loaded
            .as_ref()
            .map_or(0, |loaded| loaded.paginator.pages().len());
        self.make_pages(context, made + PAGES_PER_STEP - 2);
        if self
            .loaded
            .as_ref()
            .is_some_and(|loaded| loaded.paginator.done())
        {
            if matches!(self.view, View::Page) && !self.address.is_open() {
                self.show(context);
            }
        } else if self.needs_more_pages() {
            self.pager = context.spawn(Task::Sleep { seconds: 0 });
        }
    }

    /// On a very long page, measure a few pieces before a distant jump
    /// instead of laying out hundreds of intervening pages on the UI thread.
    /// A hard break lets a backwards turn reach the preceding text exactly.
    fn window_at(loaded: &mut Loaded, place: usize) {
        let note = loaded
            .full
            .is_none()
            .then_some(loaded.note.as_deref())
            .flatten();
        let (mut paginator, lead) = paginator_for(&loaded.document, note);
        paginator.start_at(place.saturating_sub(6));
        paginator.break_before_place(place);
        loaded.paginator = paginator;
        loaded.page = 0;
        loaded.lead = lead;
    }

    /// The page holding piece `place`, making pages until it exists.
    fn place_page(&mut self, context: &Context, place: usize) -> Option<usize> {
        let loaded = self.loaded.as_mut()?;
        let last = loaded.paginator.pages().len().saturating_sub(1);
        let made = loaded.paginator.place_of(last).unwrap_or_default();
        if place < loaded.paginator.first_place()
            || (!loaded.paginator.done()
                && place > made.saturating_add(48)
                && loaded.paginator.page_of_place(place).is_none())
        {
            Self::window_at(loaded, place);
        }
        loop {
            let loaded = self.loaded.as_ref()?;
            if let Some(page) = loaded.paginator.page_of_place(place) {
                return Some(page);
            }
            let made = loaded.paginator.pages().len();
            self.make_pages(context, made);
            if self.loaded.as_ref()?.paginator.pages().len() == made {
                return None;
            }
        }
    }

    /// The page the main content starts on, when the page marks one.
    fn main_page(&mut self, context: &Context) -> Option<usize> {
        let document = &self.loaded.as_ref()?.document;
        let main = document.main.clone()?;
        // A lead photograph belongs with the story, before its first line.
        if has_lead_photo(document) || titled_before(document, &main) {
            return Some(0);
        }
        // Skipping a short header is useful. Searching through a long menu
        // must not force synchronous pagination of the entire document.
        for pair in 0..4 {
            self.make_pages(context, pair * 2);
            let paginator = &self.loaded.as_ref()?.paginator;
            if let Some(page) = paginator.page_of(&main) {
                return Some(page);
            }
            if paginator.done() {
                break;
            }
        }
        None
    }

    fn fragment_page(&mut self, context: &Context, fragment: &str) -> Option<usize> {
        let place = self.loaded.as_ref()?.paginator.fragment_place(fragment)?;
        self.place_page(context, place)
    }

    /// Swaps between the whole page and its reader view. The reader view
    /// starts at its top; leaving it returns to where the whole page was.
    fn toggle_reader(&mut self, context: &mut Context) {
        self.clear_panel(context);
        let Some(loaded) = self.loaded.as_mut() else {
            return;
        };
        loaded.painted = None;
        glass::let_go(context, self.glass.as_ref());
        let (document, full, page) = if let Some(full) = loaded.full.take() {
            let page = self.history.current().map_or(0, |entry| entry.page);
            (full, None, page)
        } else {
            let Some(view) = loaded.document.reader_view() else {
                return;
            };
            (view, Some(std::mem::take(&mut loaded.document)), 0)
        };
        let note = if full.is_some() {
            None
        } else {
            loaded.note.as_deref()
        };
        // The reader swap changes what the page is; any staged frame dies.
        self.css.clear();
        let (paginator, lead) = paginator_for(&document, note);
        loaded.document = document;
        loaded.full = full;
        loaded.paginator = paginator;
        loaded.lead = lead;
        loaded.page = 0;
        if let Some(task) = self.pager.take() {
            context.cancel(task);
        }
        for key in self.pictures.clear(context) {
            self.saved.stop_reading(&key);
        }
        self.turn_to(context, page);
    }

    fn turn_to(&mut self, context: &mut Context, page: usize) {
        self.turn_to_with_native_fetch(context, page, true);
    }

    fn turn_to_with_native_fetch(
        &mut self,
        context: &mut Context,
        page: usize,
        fetch_native: bool,
    ) {
        if let Some(loaded) = self.loaded.as_mut() {
            if let Some(painted) = loaded.painted.as_mut() {
                painted.turn_to(page);
                let key = loaded.url.to_string();
                let place = (self.zoom, painted.scroll_position());
                if self.scroll_places.len() >= 64 && !self.scroll_places.contains_key(&key) {
                    if let Some(first) = self.scroll_places.keys().next().cloned() {
                        self.scroll_places.remove(&first);
                    }
                }
                self.scroll_places.insert(key, place);
                return;
            }
        }
        self.make_pages(context, page);
        if let Some(loaded) = self.loaded.as_mut() {
            let last = loaded.paginator.pages().len().saturating_sub(1);
            loaded.page = page.min(last);
            // History keeps the place in the whole page, which is what
            // reopens; a reader view is always entered from there.
            if loaded.full.is_none() {
                let place = loaded
                    .paginator
                    .place_of(loaded.page)
                    .map(|place| place.saturating_sub(loaded.lead));
                self.history.set_position(loaded.page, place);
            }
        }
        if self.pager.is_none() {
            self.keep_paging(context);
        }
        if fetch_native {
            self.fetch_pictures(context);
        }
    }

    /// Asks for the pictures on the screen being read. The sample pages are
    /// built in and have none to fetch.
    /// Rebuild native text colour without changing edited controls or the
    /// semantic place. A changed semantic parse is refused, never guessed.
    fn refresh_native_colour(&mut self, context: &mut Context) {
        let Some(loaded) = self.loaded.as_ref() else {
            return;
        };
        if loaded.painted.is_some() {
            return;
        }
        let Some(source) = loaded.page_source.as_deref() else {
            return;
        };
        let colour = self.pictures.colour();
        let media = page_mode::PageMode::css_width(&context.metrics(), self.zoom)
            .and_then(kobo_web_document::MediaContext::new)
            .map(kobo_web_document::MediaContext::with_light_scheme);
        let mut document = kobo_web_document::parse_reader_document(
            source,
            &loaded.url,
            &Limits::DEFAULT,
            colour,
            media,
        );
        let original = loaded.full.as_ref().unwrap_or(&loaded.document);
        if document.visible_text() != original.visible_text()
            || document.links != original.links
            || document.images() != original.images()
        {
            return;
        }
        let old_forms: Vec<_> = forms::forms(&original.blocks)
            .into_iter()
            .cloned()
            .collect();
        let new_forms = forms::forms(&document.blocks);
        if old_forms.len() != new_forms.len()
            || old_forms.iter().zip(&new_forms).any(|(old, new)| {
                old.action != new.action
                    || old.method != new.method
                    || old.fields.len() != new.fields.len()
            })
        {
            return;
        }
        for (index, form) in old_forms.into_iter().enumerate() {
            let Some(target) = forms::form_mut(&mut document.blocks, index) else {
                return;
            };
            let colours = std::mem::take(&mut target.field_colours);
            *target = form;
            target.field_colours = colours;
        }
        let reader = loaded.full.is_some();
        let (document, full) = if reader {
            let Some(view) = document.reader_view() else {
                return;
            };
            (view, Some(document))
        } else {
            (document, None)
        };
        let place = loaded.paginator.place_of(loaded.page).unwrap_or(0);
        let (paginator, lead) = paginator_for(
            &document,
            if reader { None } else { loaded.note.as_deref() },
        );
        if let Some(task) = self.pager.take() {
            context.cancel(task);
        }
        let loaded = self.loaded.as_mut().unwrap();
        loaded.document = document;
        loaded.full = full;
        loaded.paginator = paginator;
        loaded.lead = lead;
        loaded.page = 0;
        let page = self.place_page(context, place).unwrap_or(0);
        self.turn_to(context, page);
    }

    fn receive_local(
        &mut self,
        context: &mut Context,
        image: usize,
        room: (u32, u32),
        outcome: &TaskOutcome,
    ) -> bool {
        if let Some(kobo_web_document::LocalPicture::Svg(xml, _)) =
            self.loaded.as_ref().and_then(|l| {
                l.document
                    .images()
                    .get(image)
                    .and_then(|i| i.local.as_ref())
            })
        {
            let asset = if let TaskOutcome::Completed(bytes) = outcome {
                Some(bytes.as_slice())
            } else {
                None
            };
            let art = local_art::diagram(xml, room, asset);
            self.pictures.publish_local(context, image, art);

            return true;
        }
        if let TaskOutcome::Completed(bytes) = outcome {
            if self.expand_tall_image(context, image, bytes) {
                return true;
            }
        }
        false
    }

    fn expand_tall_image(&mut self, context: &mut Context, index: usize, bytes: &[u8]) -> bool {
        use kobo_web_document::{Block, LocalPicture};
        if !bytes.starts_with(b"\x89PNG") {
            return false;
        }
        let Some(loaded) = self.loaded.as_mut() else {
            return false;
        };
        let doc = &mut loaded.document;
        let images = doc.images();
        let Some(image) = images.get(index) else {
            return false;
        };
        if images
            .iter()
            .any(|i| matches!(i.local, Some(LocalPicture::Strip(_))))
        {
            return false;
        }
        let Some(at) = doc
            .blocks
            .iter()
            .position(|b| matches!(b,Block::Image(i) if std::ptr::eq(i,*image)))
        else {
            return false;
        };
        let Some(strips) = local_art::strips(bytes, image) else {
            return false;
        };
        let added = strips.len() - 1;
        doc.blocks
            .splice(at..=at, strips.into_iter().map(Block::Image));
        if let Ok(pos) = doc.reader.binary_search(&at) {
            for i in &mut doc.reader[pos + 1..] {
                *i += added;
            }
            doc.reader.splice(pos..=pos, at..=at + added);
        } else {
            for i in &mut doc.reader {
                if *i > at {
                    *i += added;
                }
            }
        }
        // Rebuild the normal page stream so the scrollbar, Back, and link
        // hit testing include every strip and the article after it.
        let note = loaded.note.as_deref().filter(|_| loaded.full.is_none());
        let (paginator, lead) = paginator_for(doc, note);
        let page = loaded.page;
        loaded.paginator = paginator;
        loaded.lead = lead;
        for key in self.pictures.clear(context) {
            self.saved.stop_reading(&key);
        }
        self.make_pages(context, page);
        self.fetch_pictures(context);
        true
    }

    /// Whether the page in front is painted from its own styles and scripts,
    /// and fetches the files for that by itself.
    fn paints_itself(&self) -> bool {
        let is_whole = |page: &Loaded| page.full.is_none();
        self.to_paint && !self.plain && self.loaded.as_ref().is_some_and(is_whole)
    }

    fn fetch_pictures(&mut self, context: &mut Context) {
        if self.panel.is_some() || self.paints_itself() {
            return;
        }
        let Some(loaded) = self.loaded.as_ref() else {
            return;
        };
        let waiting_for_paint =
            loaded.paint_requested && self.sheet_owner.is_some() && self.sheets.outcome().is_none();
        if sample(&loaded.url).is_some() || loaded.painted.is_some() || waiting_for_paint {
            return;
        }
        if let Some(page) = loaded.paginator.pages().get(loaded.page) {
            self.pictures.draw_formulae(context, page);
        }
        let wanted: Vec<usize> = self
            .current_pieces()
            .iter()
            .filter_map(|piece| match piece {
                Piece::Picture { image, .. } => Some(*image),
                _ => None,
            })
            .collect();
        let metrics = context.metrics();
        let rooms: BTreeMap<usize, (u32, u32)> = wanted
            .iter()
            .filter_map(|&image| Some((image, self.picture_room(&metrics, image)?)))
            .collect();
        let Some(loaded) = self.loaded.as_ref() else {
            return;
        };
        let images = loaded.document.images();
        self.pictures.draw_local(context, &images, &wanted, &rooms);
        let saved = &mut self.saved;
        let colour = self.pictures.colour();
        self.pictures.want(
            context,
            &wanted,
            |image| {
                let found = images.get(image)?;
                match &found.local {
                    Some(kobo_web_document::LocalPicture::Svg(_, Some(url))) => {
                        Some(url.to_string())
                    }
                    Some(_) => None,
                    None => Some(found.src.to_string()),
                }
            },
            |context, image, url| {
                if images.get(image)?.local.is_some() {
                    return None;
                }
                let (width, height) = rooms.get(&image)?;
                let key = pictures::shelf_key(url, *width, *height, colour);
                saved.read(context, &key).then_some(key)
            },
        );
    }

    /// Where `image` is drawn on the screen being read, if it is on it.
    fn image_source(&self, image: usize) -> Option<String> {
        let loaded = self.loaded.as_ref()?;
        loaded
            .document
            .images()
            .get(image)
            .map(|found| found.src.to_string())
    }

    fn picture_room(&self, metrics: &DisplayMetrics, image: usize) -> Option<(u32, u32)> {
        let screen = self.screen(metrics).build();
        kobo_web_layout::picture_box(&screen, metrics, picture_handle(image))
    }

    fn current_pieces(&self) -> &[Piece] {
        self.loaded
            .as_ref()
            .and_then(|loaded| loaded.paginator.pages().get(loaded.page))
            .map_or(&[], Vec::as_slice)
    }

    /// Links on the page being read, in reading order: those drawn in the
    /// text and those in headings, quotations and tables, which are not.
    fn page_links(&self) -> Vec<usize> {
        if let Some(loaded) = &self.loaded {
            if let Some(painted) = &loaded.painted {
                return painted
                    .visible_links()
                    .into_iter()
                    .filter_map(|index| {
                        let target = loaded.url.join(&painted.view.links()[index]).ok()?;
                        loaded
                            .document
                            .links
                            .iter()
                            .position(|link| link.target == target)
                    })
                    .collect();
            }
        }
        let mut links: Vec<usize> = Vec::new();
        for link in self.current_pieces().iter().flat_map(Piece::all_links) {
            if !links.contains(&link) {
                links.push(link);
            }
        }
        links
    }

    #[expect(
        clippy::too_many_lines,
        reason = "keep related view transitions together"
    )]
    fn form_action(&mut self, context: &Context, action: ActionId) -> bool {
        match self.view {
            View::Forms(page) => {
                if action == action_id("forms-next") || action == action_id("forms-previous") {
                    self.view = View::Forms(if action == action_id("forms-next") {
                        page.saturating_add(1)
                    } else {
                        page.saturating_sub(1)
                    });
                    return true;
                }
                if let Some(loaded) = self.loaded.as_ref() {
                    let pages = forms::index_pages(loaded, &context.metrics());
                    if let Some(index) = pages
                        .get(page.min(pages.len().saturating_sub(1)))
                        .into_iter()
                        .flatten()
                        .find(|&&index| action == action_id(&format!("form-{index}")))
                        .copied()
                    {
                        self.view = View::Form(index, 0);
                        return true;
                    }
                }
            }
            View::Page => {
                let selected = self.current_pieces().iter().find_map(|piece| {
                    if let Piece::Form { index, .. } = piece {
                        (action == action_id(&format!("form-{index}"))).then_some(*index)
                    } else {
                        None
                    }
                });
                if let Some(index) = selected {
                    if !self.fill_in_alone(index) {
                        self.view = View::Form(index, 0);
                    }
                    return true;
                }
            }
            View::Form(index, page) => {
                if action == action_id("return") || action == action_id("back") {
                    self.view = View::Page;
                    return true;
                }
                if action == action_id("form-next") || action == action_id("form-previous") {
                    self.view = View::Form(
                        index,
                        if action == action_id("form-next") {
                            page.saturating_add(1)
                        } else {
                            page.saturating_sub(1)
                        },
                    );
                    return true;
                }
                let selected = self.loaded.as_ref().and_then(|loaded| {
                    let pages = forms::form_pages(loaded, index, &context.metrics());
                    let allowed = pages.get(page.min(pages.len().saturating_sub(1)))?;
                    let form = forms::forms(&loaded.document.blocks).get(index).copied()?;
                    forms::field_action(form, action).filter(|field| allowed.contains(field))
                });
                if let Some(field) = selected {
                    if let Some(loaded) = self.loaded.as_mut() {
                        match forms::form_mut(&mut loaded.document.blocks, index)
                            .and_then(|form| form.fields.get_mut(field))
                        {
                            Some(Field::Text { value, .. } | Field::TextArea { value, .. }) => {
                                self.editing = Some((index, field));
                                self.form_entry.open_with(value.clone());
                            }
                            Some(Field::Checkbox { checked, .. }) => *checked = !*checked,
                            Some(Field::Select { .. }) => {
                                self.view = View::Options(index, field, 0);
                            }
                            _ => {}
                        }
                    }
                    return true;
                }
                if action == action_id("submit-form") {
                    // Submission is handled by the caller with a Context.
                    return false;
                }
            }
            View::Options(index, field, page) => {
                if action == action_id("return-to-form") || action == action_id("back") {
                    self.view = View::Form(index, 0);
                    return true;
                }
                if action == action_id("option-next") || action == action_id("option-previous") {
                    self.view = View::Options(
                        index,
                        field,
                        if action == action_id("option-next") {
                            page.saturating_add(1)
                        } else {
                            page.saturating_sub(1)
                        },
                    );
                    return true;
                }
                return self.choose_option(context, index, field, page, action);
            }
            _ => {}
        }
        false
    }

    /// Whether a form is one field that the page's scripts use by itself.
    fn stands_alone(&self, index: usize) -> bool {
        self.loaded.as_ref().is_some_and(|loaded| {
            forms::forms(&loaded.document.blocks)
                .get(index)
                .is_some_and(|form| form.stands_alone())
        })
    }

    /// Fills in a field that stands alone, on the page itself. False for a
    /// form that has a screen of its own.
    fn fill_in_alone(&mut self, index: usize) -> bool {
        if !self.stands_alone(index) {
            return false;
        }
        let field = self
            .loaded
            .as_mut()
            .and_then(|loaded| forms::form_mut(&mut loaded.document.blocks, index))
            .and_then(|form| form.fields.first_mut());
        match field {
            Some(
                Field::Text {
                    value,
                    readonly: false,
                    ..
                }
                | Field::TextArea {
                    value,
                    readonly: false,
                    ..
                },
            ) => {
                self.editing = Some((index, 0));
                self.form_entry.open_with(value.clone());
            }
            Some(Field::Checkbox { checked, .. }) => {
                *checked = !*checked;
                self.changed_form = Some(index);
            }
            Some(Field::Select {
                options,
                chosen,
                radio: true,
                ..
            }) if options.len() == 1 => {
                *chosen = Some(0);
                self.changed_form = Some(index);
            }
            Some(Field::Select { .. }) => self.view = View::Options(index, 0, 0),
            _ => {}
        }
        true
    }

    fn choose_option(
        &mut self,
        context: &Context,
        index: usize,
        field: usize,
        page: usize,
        action: ActionId,
    ) -> bool {
        let allowed = self
            .loaded
            .as_ref()
            .and_then(|loaded| {
                let form = forms::forms(&loaded.document.blocks).get(index).copied()?;
                let pages = forms::option_pages(form, field, &context.metrics());
                pages.get(page.min(pages.len().saturating_sub(1))).cloned()
            })
            .unwrap_or_default();
        if let Some(Field::Select {
            chosen, options, ..
        }) = self
            .loaded
            .as_mut()
            .and_then(|loaded| forms::form_mut(&mut loaded.document.blocks, index))
            .and_then(|form| form.fields.get_mut(field))
        {
            if let Some(option) = allowed
                .into_iter()
                .find(|i| *i < options.len() && action_id(&format!("option-{i}")) == action)
            {
                *chosen = Some(option);
                self.view = if self.stands_alone(index) {
                    self.changed_form = Some(index);
                    View::Page
                } else {
                    View::Form(index, 0)
                };
                return true;
            }
        }
        false
    }

    fn submit_form(&mut self, context: &mut Context, action: ActionId) -> bool {
        let View::Form(index, page) = self.view else {
            return false;
        };
        let Some(loaded) = self.loaded.as_ref() else {
            return false;
        };
        let form = forms::forms(&loaded.document.blocks).get(index).copied();
        let selected = form.and_then(|form| {
            let pages = forms::form_pages(loaded, index, &context.metrics());
            pages
                .get(page.min(pages.len().saturating_sub(1)))?
                .iter()
                .copied()
                .find(|&field| {
                    matches!(form.fields.get(field), Some(Field::Submit { .. }))
                        && action == action_id(&format!("submit-field-{field}"))
                })
        });
        if action != action_id("submit-form") && selected.is_none() {
            return false;
        }
        if form.is_some_and(|f| f.method == kobo_web_document::Method::Post && f.urlencoded) {
            self.view = View::PostConfirm(index, selected);
            self.show(context);
            return true;
        }
        if self.page_sends_form(context, index, selected) {
            self.show(context);
            return true;
        }
        let Some(loaded) = self.loaded.as_ref() else {
            return false;
        };
        let to = forms::forms(&loaded.document.blocks)
            .get(index)
            .and_then(|form| {
                forms::get_url(form, selected.or_else(|| forms::default_submit(form)))
            });
        if let Some(to) = to {
            self.open_from_page(context, &to);
        } else {
            self.view =
                View::FormUnavailable("This form cannot be sent. Nothing was sent.".to_owned());
        }
        self.show(context);
        true
    }

    fn select_section(&mut self, context: &mut Context, action: ActionId) {
        if action == action_id("return") {
            self.view = View::Page;
            return;
        }
        let Some(loaded) = self.loaded.as_ref() else {
            return;
        };
        let selected = headings(loaded)
            .into_iter()
            .find(|(place, _, _)| action_id(&section_action(*place)) == action);
        if let Some((place, _, _)) = selected {
            // Selecting a native section intentionally changes layout mode.
            // Merely opening/cancelling its list must keep the painted place.
            if let Some(loaded) = self.loaded.as_mut() {
                loaded.painted = None;
                loaded.paint_requested = false;
                loaded.reader_return_place = None;
                loaded.style_scroll = None;
                loaded.style_anchor = None;
                self.scroll_places.remove(&loaded.url.to_string());
            }
            glass::let_go(context, self.glass.as_ref());
            if let Some(page) = self.place_page(context, place) {
                self.view = View::Page;
                self.turn_to(context, page);
            }
        }
    }

    fn page_mode_action(&mut self, context: &mut Context, action: ActionId) -> bool {
        // Both views are there at once while the page's engine runs.
        if self.glass.is_some()
            && (action == action_id("page-view") || action == action_id("native-reader"))
            && self.loaded.as_ref().is_some_and(|page| page.full.is_none())
        {
            self.plain = action == action_id("native-reader");
            self.view = View::Page;
            if self.plain {
                glass::let_go(context, self.glass.as_ref());
                self.fetch_pictures(context);
            }
            return true;
        }
        if action == action_id("page-view") || action == action_id("native-reader") {
            self.clear_panel(context);
        }
        if action == action_id("page-view") {
            // Re-selecting the current mode is a dismissal, not a reflow.
            // Metric and resource changes already rebuild through their owners.
            if self
                .loaded
                .as_ref()
                .is_some_and(|loaded| loaded.painted.is_some() && loaded.full.is_none())
            {
                self.view = View::Page;
                self.refresh_painted_sheets(context);
                return true;
            }
            if let Some(loaded) = self.loaded.as_mut().filter(|l| l.full.is_some()) {
                // A failed Page request must leave the reader at the same
                // article, even if it takes a stylesheet response to decide.
                loaded.article_before_paint = Some(loaded.page);
                self.toggle_reader(context);
            }
            if let Some(loaded) = self.loaded.as_mut() {
                let place = loaded
                    .painted
                    .as_ref()
                    .map(|p| (self.zoom, p.scroll_position(), p.reading_anchor()))
                    .or(loaded.reader_return_place.take());
                loaded.paint_requested = true;
                // Controls stay editable in Navigate > Forms; painted controls are previews.
                loaded.painted = loaded.paint_source().and_then(|bytes| {
                    page_mode::PageMode::build_zoom_with_resources(
                        bytes,
                        &loaded.linked_sheets,
                        &loaded.linked_images,
                        &loaded.title,
                        &context.metrics(),
                        self.zoom,
                    )
                });
                if let (Some(painted), Some((zoom, top, anchor))) = (loaded.painted.as_mut(), place)
                {
                    if zoom == self.zoom {
                        painted.restore_scroll(top);
                    } else if let Some(anchor) = anchor {
                        painted.restore_anchor(anchor);
                    }
                }
                loaded.paint_refused = loaded.painted.is_none();
            }
            // Sheets and images are asked for as soon as the styled frame exists, not at the next event.
            self.refresh_painted_sheets(context);
        } else if action == action_id("native-reader") {
            // Reader clears history's painted offset, but this loaded document
            // keeps a separate return place until navigation replaces it.
            if let Some(loaded) = self.loaded.as_ref() {
                self.scroll_places.remove(&loaded.url.to_string());
            }
            if let Some(loaded) = self.loaded.as_mut() {
                if let Some(painted) = loaded.painted.as_ref() {
                    loaded.reader_return_place = Some((
                        self.zoom,
                        painted.scroll_position(),
                        painted.reading_anchor(),
                    ));
                }
                loaded.paint_requested = false;
                loaded.painted = None;
                self.restore_article(context);
            }
            glass::let_go(context, self.glass.as_ref());
            self.fetch_pictures(context);
        } else {
            return false;
        }
        self.view = View::Page;
        self.refresh_painted_sheets(context);
        true
    }

    fn pdf_result(&mut self, context: &mut Context, task: TaskId, outcome: &TaskOutcome) -> bool {
        let Some(paint) = self
            .downloads
            .pdf
            .as_mut()
            .and_then(|pdf| pdf.woke(context, task, outcome))
        else {
            return false;
        };
        if paint {
            self.show(context);
        }
        true
    }

    fn live_result(&mut self, context: &mut Context, task: TaskId, outcome: &TaskOutcome) -> bool {
        let Some(live) = self.live.as_mut().filter(|s| s.handles(task)) else {
            return false;
        };
        let starting = live.starting();
        if live.reply(context, task, outcome).is_none() {
            let query = live.pending_query.take();
            let preview = self.downloads.previewing_pdf;
            self.end_live(context);
            if let Some(query) = query {
                // Keep a failed Bing search editable. Only the reader can
                // choose to submit again through the native address bar.
                self.address.open_with(query);
            }
            self.downloads.preview_failed = preview;
            self.companion.help = starting && !preview;
        } else {
            if !live.starting() {
                self.clock.stop(context);
            }
            // What is in front here is another computer's picture of the
            // page, and a line of Browse's own has no place over it.
            if let Some(url) = live.download.take() {
                self.downloads.keep_from(context, &url, None, true);
            }
        }
        true
    }

    // Only the bar changes while waiting. Stop advancing before completion:
    // a response can arrive without a content length or a progress callback.
    fn loading_step(&self) -> u8 {
        match self.clock.waited().as_secs() {
            0..=1 => 18,
            2..=3 => 42,
            4..=5 => 62,
            6..=9 => 76,
            _ => 88,
        }
    }

    fn render_target(&self) -> Option<&Url> {
        let url = match &self.view {
            View::Page => &self.loaded.as_ref()?.url,
            View::Failed(url, failure) if *failure != Failure::Denied => url,
            _ => return None,
        };
        kobo_browser_core::chromium::Renderer::eligible(url).then_some(url)
    }

    // Sidekick can replace the address and grant while this app stays open.
    // Re-read both before each handoff. A late reply must never send the
    // next page, a dismissed request or a background tab to the computer.
    fn request_render(&mut self, context: &mut Context) {
        self.menu_open = false;
        self.companion.failure = None;
        self.render_after_pairing = self.render_target().cloned();
        if self.render_after_pairing.is_some() {
            context.store().load(kobo_browser_core::chromium::KEY);
        } else {
            self.companion.help = true;
        }
    }

    fn pairing_loaded(&mut self, context: &mut Context, record: Option<&[u8]>) {
        self.companion.configure(record);
        if let Some(target) = self.render_after_pairing.take() {
            if self.render_target() == Some(&target)
                && self.pending.is_none()
                && self.live.is_none()
            {
                self.render_javascript(context);
                self.show(context);
            }
        }
    }

    fn render_javascript(&mut self, context: &mut Context) {
        self.menu_open = false;
        self.companion.failure = None;
        let Some(url) = self.render_target().map(Url::without_fragment) else {
            self.companion.help = true;
            return;
        };
        self.companion.help = false;
        if self.companion.can_interact(&url) {
            if let Some(mut tab) = self.companion.interact(&url, &context.metrics()) {
                if tab.start(context).is_some() {
                    self.live = Some(tab);
                    self.clock.start(context);
                    return;
                }
            }
        } else if let Some(task) = self.companion.start(context, &url, !self.pictures.colour()) {
            self.companion.failed_page = match self.view {
                View::Failed(_, failure) => Some(failure),
                _ => None,
            };
            self.pending = Some(Pending {
                report_address: false,
                post: false,
                refreshes: 0,
                task,
                url: url.clone(),
                stepped_from: matches!(self.view, View::Page).then(|| self.history.position()),
                errand: None,
                declared: None,
                leaves_no_copy: false,
                rules: rules::Rules::new(),
                attached: None,
                unasked: false,
            });
            self.view = View::Loading(url);
            self.clock.start(context);
            return;
        }
        self.companion.help = true;
    }

    /// Takes a task that belongs to Export to Reader on the paired
    /// computer, and hands back any other.
    fn export_task(
        &mut self,
        context: &mut Context,
        task: TaskId,
        outcome: TaskOutcome,
    ) -> Option<TaskOutcome> {
        match self.companion.exported(context, task, outcome) {
            renderer::Exported::Elsewhere(outcome) => return Some(outcome),
            renderer::Exported::Waiting => {}
            renderer::Exported::Arrived(book) => {
                self.finish_export(context, book);
                self.show(context);
            }
        }
        None
    }

    fn finish_export(&mut self, context: &mut Context, book: Option<Vec<u8>>) {
        self.downloads.article_arrived(
            context,
            self.loaded.as_ref(),
            self.scripted.as_mut(),
            book,
            self.pictures.colour(),
        );
    }

    fn pdf_source(&self) -> Option<&Url> {
        self.downloads
            .pdf_source()
            .filter(|url| self.companion.can_interact(url))
    }

    fn preview_pdf(&mut self, context: &mut Context) {
        let Some(mut tab) = self
            .pdf_source()
            .and_then(|url| self.companion.interact(url, &context.metrics()))
        else {
            return;
        };
        self.end_live(context);
        self.downloads.preview_failed = tab.start(context).is_none();
        if !self.downloads.preview_failed {
            self.downloads.previewing_pdf = true;
            self.live = Some(tab);
            self.clock.start(context);
        }
    }

    fn end_live(&mut self, context: &mut Context) {
        self.downloads.previewing_pdf = false;
        if let Some(session) = self.live.take() {
            self.clock.stop(context);
            session.close(context);
        }
    }

    fn display_task(&mut self, context: &mut Context, task: TaskId, outcome: &TaskOutcome) -> bool {
        self.panel
            .as_mut()
            .is_some_and(|panel| panel.task(context, task, outcome))
            || self.live_result(context, task, outcome)
            || self.downloads.task(context, task, outcome)
    }

    fn clear_panel(&mut self, context: &mut Context) {
        if let Some(mut panel) = self.panel.take() {
            panel.clear(context);
        }
    }

    fn panel_action(&mut self, context: &mut Context, action: ActionId) -> bool {
        if self.view != View::Page
            || self.address.is_open()
            || self.form_entry.is_open()
            || self.menu_open
            || self.zoom_panel
        {
            return false;
        }
        let (Some(panel), Some(loaded)) = (&mut self.panel, &mut self.loaded) else {
            return false;
        };
        if let Some(form) = panel.review(action) {
            self.view = View::PostConfirm(form, None);
            self.show(context);
            return true;
        }
        if panel.toggle(loaded, action) {
            self.show(context);
            return true;
        }
        let Some((form, field)) = panel.editor() else {
            return false;
        };
        let Some(&f) = forms::forms(&loaded.document.blocks).get(form) else {
            return false;
        };
        let submit = f
            .fields
            .iter()
            .enumerate()
            .position(|(n, _)| action == action_id(&format!("search-submit-{n}")));
        if action != action_id(search::QUERY) && submit.is_none() {
            return false;
        }
        if let Some(target) = submit.and_then(|n| panel.target(loaded, Some(n))) {
            self.send_form(context, target);
        } else if let Some(Field::Text { value, .. } | Field::TextArea { value, .. }) =
            f.fields.get(field)
        {
            self.editing = Some((form, field));
            self.form_entry.open_with(value);
            self.form_entry.select_all();
            self.show(context);
        }
        true
    }

    fn restore_article(&mut self, context: &mut Context) {
        let Some(loaded) = self.loaded.as_mut() else {
            return;
        };
        let Some(page) = loaded.article_before_paint.take() else {
            return;
        };
        loaded.paint_requested = false;
        if loaded.full.is_none() {
            self.toggle_reader(context);
            if page > 0 {
                self.turn_to(context, page);
            }
        }
    }

    fn restore_declined_article(&mut self, context: &mut Context) {
        let Some(loaded) = &self.loaded else { return };
        if loaded.article_before_paint.is_none()
            || loaded.painted.is_some()
            || !loaded.paint_refused
        {
            return;
        }
        if self
            .sheet_owner
            .as_ref()
            .is_some_and(|(url, _)| *url == loaded.url.to_string())
            && self.sheets.outcome().is_none()
        {
            return;
        }
        self.restore_article(context);
    }

    /// Something else is shown, and its pictures may take the room of the one
    /// that the page was on.
    fn forget_glass(&self) {
        if let Some(glass) = &self.glass {
            glass.forget();
        }
    }

    fn show(&mut self, context: &mut Context) {
        let filling = self.filling.as_ref();
        if !self.address.is_open() && filling.is_none_or(|f| f.keyboard().is_none()) {
            if let Some(page) = &mut self.scripted {
                page.no_more_keys(context);
            }
        }
        if let Some(screen) = self.listening.screen(context) {
            self.forget_glass();
            context.set_screen(screen);
            return;
        }
        if !self.downloads.previewing_pdf {
            let preview = self.pdf_source().is_some();
            if let Some(screen) = self.downloads.screen(&context.metrics(), preview) {
                self.forget_glass();
                context.set_screen(screen);
                return;
            }
        }
        if let Some(live) = &self.live {
            self.forget_glass();
            live.show(context, self.loading_step());
            return;
        }
        if self.show_who(context) || self.show_filling(context) {
            return;
        }
        let shows_text = matches!(self.view, View::Page) && !self.on_glass();
        if shows_text || self.menu_open || self.view.is_of_text() {
            self.forget_glass();
            self.bring_text_up(context);
        }
        if self.on_glass() {
            let wide = self.scripted.as_mut().map_or(1.0, scripted::Scripted::wide);
            let zoomed = self
                .glass
                .as_ref()
                .is_some_and(|glass| !glass.is_for(&context.metrics(), self.zoom, wide));
            if zoomed {
                if let Some(page) = &mut self.scripted {
                    page.resize(context, self.zoom);
                }
                self.paint_page(context);
            }
            if let (Some(page), Some(glass)) = (&mut self.scripted, &mut self.glass) {
                page.develop(glass);
            }
            let color = self.pictures.colour();
            let keyboard = self.address.is_open().then(|| self.address.keyboard());
            if self
                .glass
                .as_ref()
                .is_some_and(|glass| glass.publish(context, color, keyboard))
            {
                context.set_screen(self.screen(&context.metrics()).build());
                return;
            }
            if let (Some(page), Some(glass)) = (&mut self.scripted, &self.glass) {
                page.too_heavy = glass.gave_up();
            }
            self.show_as_text(context);
        }
        if matches!(self.view, View::Page) {
            self.restore_declined_article(context);
            if let (Some(panel), Some(loaded)) = (&mut self.panel, &self.loaded) {
                if panel.publish(context, loaded).is_none() {
                    self.clear_panel(context);
                    self.fetch_pictures(context);
                }
            }
            if let Some(loaded) = &self.loaded {
                if let Some(painted) = &loaded.painted {
                    if !painted.publish(
                        context,
                        self.pictures.colour(),
                        self.address.is_open().then(|| self.address.keyboard()),
                    ) {
                        if let Some(page) = self.loaded.as_mut() {
                            page.painted = None;
                            page.paint_requested = false;
                            page.paint_refused = true;
                        }
                        glass::let_go(context, self.glass.as_ref());
                        self.restore_declined_article(context);
                        self.fetch_pictures(context);
                        context.set_screen(self.screen(&context.metrics()).build());
                        return;
                    }
                }
            }
        }
        context.set_screen(self.screen(&context.metrics()).build());
    }

    /// Size, rotation, scale or panel changes arrive without a callback:
    /// the first event after one retires a frame measured for before it.
    fn validate_css(&mut self, context: &Context) {
        let metrics = context.metrics();
        let colour = self.pictures.colour();
        self.css.validate(&metrics, colour);
        if let Some(loaded) = self.loaded.as_mut() {
            if loaded
                .painted
                .as_ref()
                .is_some_and(|painted| painted.metrics != metrics)
            {
                let anchor = loaded
                    .painted
                    .as_ref()
                    .filter(|p| p.scroll_position() > 0)
                    .and_then(page_mode::PageMode::reading_anchor);
                loaded.style_anchor = anchor;
                if self.sheet_owner.as_ref().map(|(_, w)| Some(*w))
                    != Some(page_mode::PageMode::css_width(&metrics, self.zoom))
                {
                    loaded.linked_sheets.clear();
                    loaded.linked_images.clear();
                }
                loaded.painted = loaded.paint_source().and_then(|bytes| {
                    page_mode::PageMode::build_zoom_with_resources(
                        bytes,
                        &loaded.linked_sheets,
                        &loaded.linked_images,
                        &loaded.title,
                        &metrics,
                        self.zoom,
                    )
                });
                loaded.paint_refused = loaded.painted.is_none();
                let key = loaded.url.to_string();
                self.scroll_places.remove(&key);
                if let Some(painted) = loaded.painted.as_mut() {
                    if let Some(anchor) = anchor {
                        painted.restore_anchor(anchor);
                        if self.scroll_places.len() >= 64 {
                            if let Some(first) = self.scroll_places.keys().next().cloned() {
                                self.scroll_places.remove(&first);
                            }
                        }
                        self.scroll_places
                            .insert(key, (self.zoom, painted.scroll_position()));
                    }
                }
            }
        }
    }

    fn form_entry_screen(&self) -> ScreenBuilder {
        let label = self
            .editing
            .and_then(|(index, field)| {
                self.loaded
                    .as_ref()
                    .and_then(|loaded| forms::forms(&loaded.document.blocks).get(index).copied())
                    .and_then(|form| form.fields.get(field))
                    .and_then(|field| match field {
                        Field::Text { label, .. } | Field::TextArea { label, .. } => {
                            Some(label.as_str())
                        }
                        _ => None,
                    })
            })
            .unwrap_or("Text");
        let mut panel = ScreenBuilder::new("browser-form-entry")
            .top_bar(label)
            .top_bar_action("kb.cancel", "Cancel");
        if self.editing_multiline() {
            panel = panel.top_bar_action("form-newline", "New line");
        }
        if let Some(limit) = self.editing_maxlength() {
            panel = panel.secondary(format!(
                "{} / {limit} UTF-16 units",
                self.form_entry.text().encode_utf16().count()
            ));
        }
        let entry = &self.form_entry;
        let preview = if entry.text().is_empty() {
            String::new()
        } else {
            // Keep line breaks visible within the single-line editing window.
            // Save always reads the original characters, including whitespace.
            address_with_caret(entry).replace('\n', "↵")
        };
        panel
            .fill()
            .field("form-value", preview, "Type here")
            .field_clear("form-clear")
            .grid(
                5,
                false,
                [
                    ("kb.select-all", "Select all"),
                    ("kb.home", "|<"),
                    ("kb.left", "<"),
                    ("kb.right", ">"),
                    ("kb.end", ">|"),
                ],
            )
            .keyboard(entry.keyboard(), "Save")
    }

    fn editing_multiline(&self) -> bool {
        self.editing
            .and_then(|(index, field)| {
                let loaded = self.loaded.as_ref()?;
                let form = forms::forms(&loaded.document.blocks).get(index).copied()?;
                form.fields.get(field)
            })
            .is_some_and(|field| matches!(field, Field::TextArea { .. }))
    }

    fn editing_maxlength(&self) -> Option<usize> {
        let (index, field) = self.editing?;
        match forms::forms(&self.loaded.as_ref()?.document.blocks)
            .get(index)?
            .fields
            .get(field)?
        {
            Field::TextArea { maxlength, .. } | Field::Text { maxlength, .. } => *maxlength,
            _ => None,
        }
    }

    fn editing_query(&self) -> bool {
        self.view == View::Page
            && self.editing.is_some()
            && self.panel.as_ref().and_then(search::Panel::editor) == self.editing
    }

    fn cancel_estimate(&mut self, context: &mut Context) {
        if let Some(task) = self.location_lookup.take() {
            context.cancel(task);
        }
        self.location_hint = None;
    }

    fn estimate_location(&mut self, context: &mut Context) {
        if self.location_lookup.is_some() || !self.form_entry.text().is_empty() {
            return;
        }
        // A single framed GET. The page, its cookies and its referrer never
        // enter this request, and a redirect is a failure, not a second hop.
        self.location_lookup = estimate::request().and_then(|body| {
            context.spawn(Task::Post {
                url: estimate::ENDPOINT.into(),
                content_type: kobo_net::exchanged::REQUEST_TYPE.into(),
                body,
                max_bytes: estimate::LIMIT,
                credential: None,
                headers: vec![Header::new("X-Cobalt-Exchange", "framed")],
            })
        });
        self.location_hint = Some(if self.location_lookup.is_some() {
            "Looking up the network’s approximate location…"
        } else {
            "IP lookup failed. Enter coordinates or choose a saved city if available."
        });
    }

    fn handle_form_entry(&mut self, context: &mut Context, action: ActionId, text: Option<&str>) {
        if self.location_site.is_some() {
            if text.is_none() && action == action_id("saved-city") {
                if self.form_entry.text().is_empty() {
                    self.cancel_estimate(context);
                    if let Some(city) = estimate::saved_city() {
                        self.form_entry.open_with(city);
                        self.location_hint = Some("Weather or time-zone city. Check the point and radius in metres before sharing.");
                    }
                }
                self.show(context);
                return;
            }
            if text.is_none() && action == action_id("estimate-location") {
                self.estimate_location(context);
                self.show(context);
                return;
            }
            self.cancel_estimate(context);
        }
        if let Some(site) = self.location_site.as_deref() {
            if let Some(text) = text {
                self.form_entry.insert(text);
            } else if action == action_id("stop-sharing") {
                if let Some(page) = &mut self.scripted {
                    page.share_location(site, "");
                }
                self.form_entry.wipe();
                self.location_site = None;
            } else {
                match self.form_entry.press(action) {
                    Some(Typing::Cancelled) => self.location_site = None,
                    Some(Typing::Submitted(mut value)) => {
                        if !value.is_empty()
                            && self
                                .scripted
                                .as_mut()
                                .is_some_and(|p| p.share_location(site, &value))
                        {
                            self.location_site = None;
                            self.view = View::Page;
                        } else {
                            self.form_entry.open_with(&value);
                            self.form_entry.select_all();
                            self.location_hint =
                                Some("Check the coordinates and site permissions.");
                        }
                        kobo_page::control::wipe(&mut value);
                    }
                    _ => {}
                }
            }
            self.show(context);
            return;
        }
        if text.is_none() {
            let query = self.editing_query();
            if action == action_id(if query { "query-clear" } else { "form-clear" }) {
                self.form_entry.clear();
            } else if query && action == action_id("query-select") {
                self.form_entry.select_all();
            } else if action == action_id(if query { search::QUERY } else { "form-value" }) {
                self.form_entry.put_caret(usize::MAX);
            } else if query
                && action == action_id("kb.enter")
                && self.form_entry.text().trim().is_empty()
            {
                // Keep the keyboard and the current page on an empty search.
                return;
            } else {
                return self.edit_form_value(context, action, None);
            }
            self.show(context);
            return;
        }
        self.edit_form_value(context, action, text);
    }

    fn edit_form_value(&mut self, context: &mut Context, action: ActionId, text: Option<&str>) {
        let before = self.form_entry.clone();
        let before_units = before.text().encode_utf16().count();
        let max = self.editing_maxlength();
        if action == action_id("form-newline") && self.editing_multiline() {
            let kept = if before.selection().is_some() {
                0
            } else {
                before_units
            };
            if max.is_none_or(|limit| kept < limit) {
                // A textarea's line break is the one character this app adds
                // itself, because the keyboard has no key for it. It goes in
                // where the caret is, like every other character.
                self.form_entry.insert("\n");
            }
            self.show(context);
            return;
        }
        // Form values are data, not address/search queries. Save whitespace
        // verbatim, including empty text when the reader clears a field.
        let typing = if let Some(text) = text {
            self.form_entry.insert(text);
            Some(Typing::Changed)
        } else {
            self.form_entry.press_verbatim(action)
        };
        let mut edited = None;
        match typing {
            Some(Typing::Submitted(value)) => {
                if let (Some((index, field)), Some(loaded)) =
                    (self.editing.take(), self.loaded.as_mut())
                {
                    if let Some(
                        Field::Text { value: current, .. } | Field::TextArea { value: current, .. },
                    ) = forms::form_mut(&mut loaded.document.blocks, index)
                        .and_then(|form| form.fields.get_mut(field))
                    {
                        *current = value;
                    }
                    edited = Some(index);
                    if self.view == View::Page {
                        if let Some(panel) = self
                            .panel
                            .as_mut()
                            .filter(|p| p.editor() == Some((index, field)))
                        {
                            panel.invalidate();
                            if let Some(target) = panel.target(loaded, None) {
                                self.send_form(context, target);
                                return;
                            }
                        }
                    }
                }
            }
            Some(Typing::Cancelled) => {
                self.editing = None;
            }
            // A secret field's saved and refused outcomes cannot arise here:
            // no form field this browser edits is a secret.
            Some(Typing::Saved | Typing::Refused(_)) => {}
            Some(Typing::Changed) | None => {
                let units = self.form_entry.text().encode_utf16().count();
                if max.is_some_and(|limit| units > limit && units > before_units) {
                    self.form_entry = before;
                }
            }
        }
        if let Some(index) = edited {
            // Return in a field that stands alone is for the page's scripts,
            // as it is on a keyboard.
            self.bring_text_up(context);
            if !self.return_sends(index) || !self.page_sends_form(context, index, None) {
                self.tell_form(context, index);
            }
        }
        self.show(context);
    }

    fn options_screen(
        loaded: &Loaded,
        index: usize,
        field: usize,
        page: usize,
        metrics: &DisplayMetrics,
    ) -> ScreenBuilder {
        forms::forms(&loaded.document.blocks)
            .get(index)
            .map_or_else(
                || {
                    ScreenBuilder::new("browser-options")
                        .top_bar("Choose")
                        .text("Form no longer available.")
                },
                |form| forms::option_screen(form, field, page, metrics),
            )
    }

    /// Keep the current reading mode. Building a second layout here would
    /// replace native prose and load external stylesheets just to zoom.
    fn zoom_reader(&mut self, context: &mut Context) {
        let Some(loaded) = self.loaded.as_mut() else {
            return;
        };
        let base = context.metrics().text_scale;
        let target = base.percent() * i32::from(self.zoom);
        let scale = kobo_ui::TextScale::STEPS
            .into_iter()
            .min_by_key(|scale| (scale.percent() * 100).abs_diff(target))
            .unwrap_or(base);
        let scale = (scale != base).then_some(scale);
        if loaded.reader_scale == scale {
            return;
        }
        loaded.reader_scale = scale;
        let place = loaded.paginator.place_of(loaded.page).unwrap_or(0);
        let note = if loaded.full.is_some() {
            None
        } else {
            loaded.note.as_deref()
        };
        let (mut paginator, lead) = paginator_for(&loaded.document, note);
        if place > 0 {
            paginator.break_before_place(place);
        }
        loaded.paginator = paginator;
        loaded.lead = lead;
        if let Some(task) = self.pager.take() {
            context.cancel(task);
        }
        let page = self.place_page(context, place).unwrap_or(0);
        self.turn_to(context, page);
    }

    #[expect(
        clippy::too_many_lines,
        reason = "keep related view transitions together"
    )]
    fn browser_toolbar_action(&mut self, context: &mut Context, action: ActionId) -> bool {
        let slider = action
            .0
            .checked_sub(browser_chrome::SLIDER_BASE.0)
            .filter(|value| *value <= 100);
        if action == action_id("browser-zoom") {
            self.zoom_panel = !self.zoom_panel;
            self.menu_open = false;
        } else if action == action_id("zoom-done")
            || (self.zoom_panel && (action == action_id("back") || action == ActionId::BACK))
        {
            self.zoom_panel = false;
        } else if action == action_id("browser-more") {
            self.zoom_panel = false;
            self.menu_open = !self.menu_open;
        } else if self.menu_open && (action == action_id("back") || action == ActionId::BACK) {
            self.menu_open = false;
        } else if action == action_id("go-home") {
            if self.pending.is_some() || self.reading.is_some() {
                self.stop(context);
            }
            self.zoom_panel = false;
            self.menu_open = false;
            if let Some(url) = self.home_page.clone() {
                self.open_by_hand(context, &url);
            } else {
                self.view = View::Start;
                self.show(context);
            }
            return true;
        } else if action == action_id("set-home") {
            if let Some(loaded) = &self.loaded {
                self.home_page = Some(loaded.url.clone());
                context
                    .store()
                    .save("browser-home", loaded.url.to_string().into_bytes());
            }
            self.menu_open = false;
        } else if action == action_id("add-favourite") {
            if let Some(loaded) = &self.loaded {
                let url = loaded.url.without_fragment();
                if !self.library.contains(&url) {
                    self.library.toggle(url, &loaded.title);
                    self.save_library(context);
                }
            }
            self.menu_open = false;
        } else if action == action_id("reload") {
            if let View::Failed(url, _) | View::Unsupported(url, _) = &self.view {
                let url = url.clone();
                let from = self.forwarded.then(|| self.history.position());
                self.led(LedBy::Owner, |browser| browser.fetch(context, &url, from));
                self.show(context);
                return true;
            }
            if let Some(loaded) = self.loaded.as_ref() {
                self.scroll_places.remove(&loaded.url.to_string());
            }
            // The old raster is retired before the new document arrives.
            // Reset the label before publishing that intermediate native frame.
            self.zoom = 100;
            if let Some(url) = self.loaded.as_ref().map(|loaded| loaded.url.clone()) {
                // Stop referencing the old raster before retiring its cache entry.
                if let Some(loaded) = self.loaded.as_mut() {
                    loaded.painted = None;
                }
                self.show(context);
                self.led(LedBy::Owner, |browser| browser.load(context, &url));
            }
            return true;
        } else if slider.is_some()
            || action == action_id("zoom-less")
            || action == action_id("zoom-more")
            || action == action_id("zoom-reset")
        {
            // Carry a retained text byte through reflow, never a line ordinal or stale CSS offset.
            let anchor = self
                .loaded
                .as_ref()
                .and_then(|l| l.painted.as_ref())
                .filter(|p| p.scroll_position() > 0)
                .and_then(page_mode::PageMode::reading_anchor);
            if let Some(loaded) = self.loaded.as_ref() {
                self.scroll_places.remove(&loaded.url.to_string());
            }
            self.zoom = if action == action_id("zoom-reset") {
                100
            } else if let Some(value) = slider {
                75 + u16::try_from(value * 125 / 100).expect("zoom is at most 200%")
            } else if action == action_id("zoom-less") {
                self.zoom.saturating_sub(25).max(75)
            } else {
                (self.zoom + 25).min(200)
            };
            if self.loaded.as_ref().is_some_and(|loaded| {
                loaded.painted.is_none()
                    && (!loaded.paint_requested
                        || loaded.page_source.is_none()
                        || loaded.full.is_some())
            }) {
                self.zoom_reader(context);
                self.show(context);
                return true;
            }
            if let Some(loaded) = self.loaded.as_mut() {
                loaded.paint_requested = true;
                loaded.style_anchor = anchor;
                if self.sheet_owner.as_ref().map(|(_, w)| Some(*w))
                    != Some(page_mode::PageMode::css_width(
                        &context.metrics(),
                        self.zoom,
                    ))
                {
                    loaded.linked_sheets.clear();
                    loaded.linked_images.clear();
                }
                loaded.painted = loaded.paint_source().and_then(|bytes| {
                    page_mode::PageMode::build_zoom_with_resources(
                        bytes,
                        &loaded.linked_sheets,
                        &loaded.linked_images,
                        &loaded.title,
                        &context.metrics(),
                        self.zoom,
                    )
                });
                loaded.paint_refused = loaded.painted.is_none();
                if let Some(painted) = loaded.painted.as_mut() {
                    if let Some(anchor) = anchor {
                        painted.restore_anchor(anchor);
                        let key = loaded.url.to_string();
                        if self.scroll_places.len() >= 64 && !self.scroll_places.contains_key(&key)
                        {
                            if let Some(first) = self.scroll_places.keys().next().cloned() {
                                self.scroll_places.remove(&first);
                            }
                        }
                        self.scroll_places
                            .insert(key, (self.zoom, painted.scroll_position()));
                    }
                }
            }
        } else {
            if ["bookmarks", "recent", "forms"]
                .iter()
                .any(|name| action == action_id(name))
            {
                self.menu_open = false;
            }
            return false;
        }
        self.refresh_painted_sheets(context);
        self.show(context);
        true
    }

    fn handle_address(&mut self, context: &mut Context, action: ActionId) -> bool {
        if action == action_id("edit-address") && !self.address.is_open() {
            self.menu_open = false;
            self.zoom_panel = false;
            let value = if matches!(self.view, View::Start) {
                String::new()
            } else {
                self.displayed_address()
            };
            self.address.open_with(value);
            self.address.select_all();
            if let Some(page) = &mut self.scripted {
                page.hears_a_key();
            }
            self.show(context);
            return true;
        }
        if action == action_id("address") {
            self.menu_open = false;
            if !self.address.is_open() {
                self.address.open_with(String::new());
                self.show(context);
                return true;
            }
        }
        if self.address.is_open() {
            if let Some(page) = &mut self.scripted {
                page.hears_a_key();
            }
            if action == action_id("url-clear") {
                self.address.clear();
                self.show(context);
                return true;
            }
            if action == action_id("edit-address") || action == action_id("address") {
                // A field tap has no x coordinate on the reader. Collapse to
                // the end and leave the arrow keys available for fine moves.
                self.address.put_caret(usize::MAX);
                self.show(context);
                return true;
            }
            // The keys that stand for a character or two rather than a whole
            // address. They type where the caret is, like every other key, so
            // a reader who has typed `example` and taps `.com` gets
            // `example.com` rather than losing the first word.
            for (name, value) in [
                ("url-slash", "/"),
                ("url-dot", "."),
                ("url-com", ".com"),
                ("url-colon", ":"),
            ] {
                if action == action_id(name) {
                    self.address.insert(value);
                    self.show(context);
                    return true;
                }
            }
        }
        match self.address.press(action) {
            Some(Typing::Submitted(typed)) => {
                if let Some(to) = address::resolve(&typed, self.searches.search) {
                    self.open_by_hand(context, to.url());
                } else {
                    self.show(context);
                }
                true
            }
            Some(Typing::Changed | Typing::Cancelled) => {
                self.show(context);
                true
            }
            None if self.address.is_open() => {
                if action == action_id("back") || action == ActionId::BACK {
                    self.address.close();
                    self.show(context);
                }
                true
            }
            None | Some(Typing::Saved | Typing::Refused(_)) => false,
        }
    }

    fn post_screen(form: Option<&kobo_web_document::Form>) -> ScreenBuilder {
        let Some(form) = form else {
            return ScreenBuilder::new("browser-post")
                .top_bar("POST form")
                .text("Form no longer available.");
        };
        ScreenBuilder::new("browser-post")
            .top_bar("POST form")
            .heading("Review submission")
            .text(format!("Send form data to {}?", form.action.origin()))
            .secondary("Sending this form may change data on the site.")
            .button("send-post", "Send form")
            .button("cancel-post", "Cancel")
    }

    fn form_unavailable_screen(reason: &str) -> ScreenBuilder {
        ScreenBuilder::new("browser-form-unavailable")
            .top_bar("Form")
            .heading("Not sent")
            .text(reason)
            .button("return-to-form", "Back to the page")
    }

    fn navigate_screen(&self) -> ScreenBuilder {
        let marked = self
            .loaded
            .as_ref()
            .is_some_and(|l| self.library.contains(&l.url.without_fragment()));
        ScreenBuilder::new("browser-navigate")
            .top_bar("Navigate")
            .top_bar_action("return", "Done")
            .text(if self.loaded.as_ref().is_some_and(|l| l.styling_limited) {
                "Styling limited: external styles unavailable or unsupported."
            } else if self.loaded.as_ref().is_some_and(|l| l.paint_refused) {
                "Reader kept: page paint was incomplete."
            } else {
                "Choose a page mode or jump within this page."
            })
            .grid(
                2,
                false,
                [
                    ("page-view", "Page view"),
                    ("native-reader", "Reader"),
                    ("forms", "Forms"),
                    ("sections", "Sections"),
                    ("links", "Links"),
                    ("mark", if marked { "Unbookmark" } else { "Bookmark" }),
                    ("bookmarks", "Bookmarks"),
                    ("recent", "History"),
                    ("downloads", "Downloads"),
                ],
            )
    }

    fn settings_screen(&self) -> ScreenBuilder {
        let screen = ScreenBuilder::new("browser-settings")
            .top_bar("Settings")
            .top_bar_action("return", "Done")
            .toggle(
                "block-ads",
                "Block ads and trackers",
                "Uses AdAway (CC BY 3.0). Turn off if a site breaks.",
                self.blocks_ads.get(),
            )
            .divider();
        let screen = if self
            .scripted
            .as_ref()
            .and_then(scripted::Scripted::location_site)
            .is_some()
        {
            screen
                .button("location", "Location for this page…")
                .divider()
        } else {
            screen
        };
        let screen = self.start_page_choice(screen);
        // Without them there is nothing to be signed out of.
        if !self.kept.cookies().are_sent() {
            return screen;
        }
        screen.divider().rows([(
            "clear-cookies",
            "Clear cookies…",
            "Signs you out of websites. History and bookmarks stay.",
            Glyph::Trash,
        )])
    }

    /// Answers the question whether to clear the cookies.
    fn clear_cookies(&mut self, context: &mut Context) {
        self.kept.clear(context);
        self.previous_index = None;
        // The page in front may still show what only its owner should see, and
        // its scripts know what they have read.
        if self.loaded.is_some() {
            self.view = View::Page;
            self.browser_toolbar_action(context, action_id("reload"));
        }
    }

    /// Whether this was for the settings.
    fn settings_action(&mut self, context: &mut Context, action: ActionId) -> bool {
        if action == action_id("settings") {
            if self.pending.is_some() || self.reading.is_some() {
                self.stop(context);
            }
            self.menu_open = false;
            self.zoom_panel = false;
            self.view = View::Settings;
        } else if self.view != View::Settings {
            return false;
        } else if action == action_id("location") {
            if let Some(site) = self
                .scripted
                .as_ref()
                .and_then(scripted::Scripted::location_site)
            {
                self.location_site = Some(site);
                self.form_entry.open_with("");
            }
        } else if action == action_id("block-ads") {
            let on = !self.blocks_ads.get();
            self.blocks_ads.set(on);
            let word: &[u8] = if on { b"on" } else { b"off" };
            context.store().save(BLOCKS_ADS, word.to_vec());
        } else if self.choose_start_page(context, action) {
            // Shown below, with the mark on the new line.
        } else if action == action_id("clear-cookies") && self.kept.cookies().are_sent() {
            self.asks_to_clear = true;
        } else if action == action_id("back") || action == action_id("return") {
            if self.loaded.is_none() {
                self.view = View::Start;
            } else {
                self.view = View::Page;
                // Whoever has turned the switch wants to see what it does to
                // the page they came from.
                if self.scripted.is_some() && self.page_blocks_ads != self.blocks_ads.get() {
                    return self.browser_toolbar_action(context, action_id("reload"));
                }
            }
        } else {
            return false;
        }
        self.show(context);
        true
    }

    fn handle_form_return(&mut self, context: &mut Context, action: ActionId) -> bool {
        if let View::PostConfirm(index, selected) = self.view {
            if action == action_id("send-post") {
                if self.page_sends_form(context, index, selected) {
                    self.show(context);
                    return true;
                }
                let target = self.loaded.as_ref().and_then(|loaded| {
                    let f = *forms::forms(&loaded.document.blocks).get(index)?;
                    forms::post_target(f, selected)
                });
                if let Some(target) = target {
                    self.send_form(context, target);
                } else {
                    self.view =
                        View::FormUnavailable("Only HTTPS URL-encoded forms can be sent.".into());
                    self.show(context);
                }
                return true;
            }
            if action == action_id("cancel-post") || action == action_id("back") {
                self.view = View::Form(index, 0);
                self.show(context);
                return true;
            }
        }
        if matches!(self.view, View::FormUnavailable(_) | View::PostFailed(_))
            && action == action_id("return-to-form")
        {
            self.view = View::Page;
            self.show(context);
            return true;
        }
        false
    }

    fn library_action(&mut self, context: &mut Context, action: ActionId) -> bool {
        if action == action_id("back") || action == action_id("return") {
            return false;
        }
        if action == action_id("clear-history")
            && matches!(self.view, View::Recent(_))
            && self.library_state == LibraryState::Ready
        {
            self.library_state = LibraryState::ConfirmClear;
        } else if action == action_id("mark") && matches!(self.view, View::Navigate) {
            if let Some(loaded) = &self.loaded {
                let title = loaded
                    .document
                    .title
                    .as_deref()
                    .unwrap_or_else(|| loaded.url.host());
                self.library.toggle(loaded.url.without_fragment(), title);
                self.save_library(context);
            }
        } else if action == action_id("bookmarks") {
            if self.pending.is_some() || self.reading.is_some() {
                self.stop(context);
            }
            self.view = View::Bookmarks(0);
        } else if action == action_id("recent") {
            if self.pending.is_some() || self.reading.is_some() {
                self.stop(context);
            }
            self.view = View::Recent(0);
        } else if action == action_id("places-next") || action == action_id("places-previous") {
            let next = action == action_id("places-next");
            self.view = match self.view {
                View::Bookmarks(page) => View::Bookmarks(if next {
                    page.saturating_add(1)
                } else {
                    page.saturating_sub(1)
                }),
                View::Recent(page) => View::Recent(if next {
                    page.saturating_add(1)
                } else {
                    page.saturating_sub(1)
                }),
                _ => self.view.clone(),
            };
        } else if matches!(self.view, View::Bookmarks(_) | View::Recent(_)) {
            let recent = matches!(self.view, View::Recent(_));
            let places = if recent {
                &self.library.recent
            } else {
                &self.library.bookmarks
            };
            let pages = fit_pages(places, &context.metrics(), |entries| {
                place_screen(entries, places.len(), 998, 999, recent)
            });
            let page = match self.view {
                View::Bookmarks(page) | View::Recent(page) => page,
                _ => 0,
            }
            .min(pages.len().saturating_sub(1));
            let first = pages.iter().take(page).map(Vec::len).sum::<usize>();
            let selected = pages
                .get(page)
                .and_then(|rows| {
                    rows.iter()
                        .enumerate()
                        .find(|(i, _)| action == action_id(&format!("place-{i}")))
                })
                .map(|(i, _)| first + i);
            if let Some(url) = selected
                .and_then(|index| places.get(index))
                .map(|place| place.url.clone())
            {
                self.open_by_hand(context, &url);
                return true;
            }
        } else {
            return false;
        }
        self.show(context);
        true
    }

    fn library_screen(&self, recent: bool, page: usize, metrics: &DisplayMetrics) -> ScreenBuilder {
        let places = if recent {
            &self.library.recent
        } else {
            &self.library.bookmarks
        };
        let pages = fit_pages(places, metrics, |entries| {
            place_screen(entries, places.len(), 998, 999, recent)
        });
        let page = page.min(pages.len().saturating_sub(1));
        place_screen(
            pages.get(page).map_or(&[], Vec::as_slice),
            places.len(),
            page,
            pages.len(),
            recent,
        )
    }

    fn start_screen(samples: bool) -> ScreenBuilder {
        let screen = ScreenBuilder::new("browser-start")
            .top_bar("Browse")
            .top_bar_glyph("browser-close", "Close browser", Glyph::Close)
            .field("address", "", "Search the web or enter an address")
            .field_kind(kobo_sdk::FieldKind::Address)
            .divider()
            .rows([
                ("bookmarks", "Bookmarks", "", Glyph::Bookmark),
                ("recent", "History", "", Glyph::Clock),
                ("downloads", "Downloads", "", Glyph::Download),
                ("settings", "Settings", "", Glyph::Settings),
            ]);
        if samples {
            screen.fill().divider().rows([(
                "samples",
                "Sample pages",
                "Available offline",
                Glyph::Note,
            )])
        } else {
            screen
        }
    }

    fn screen(&self, metrics: &DisplayMetrics) -> ScreenBuilder {
        let owns = self.address.is_open()
            || self.form_entry.is_open()
            || self.zoom_panel
            || self.menu_open
            // A touch beside the line about a file puts the line away, and
            // is not meant to close Browse.
            || self.downloads.note().is_some()
            || (!matches!(self.view, View::Start | View::Page))
            || self.history.position() > 0;
        let mut screen = self
            .browser_screen(metrics)
            .owns_back(owns || self.companion.help);
        if matches!(self.view, View::Page) && !self.address.is_open() && !self.form_entry.is_open()
        {
            if let Some(scale) = self
                .loaded
                .as_ref()
                .filter(|l| l.painted.is_none())
                .and_then(|l| l.reader_scale)
            {
                screen = screen.text_scale(scale);
            }
        }
        if self.says_new {
            return screen.dialog("Browse is still new", "knows-new", |panel| {
                panel
                    .text(
                        "Some sites may look wrong or stop working. \
                         Use your phone or computer for banking and payments.",
                    )
                    .button("knows-new", "OK")
            });
        }
        if self.library_state == LibraryState::ConfirmClear {
            return screen.dialog("Clear history?", "keep-history", |panel| panel
                .text("Remove visited pages and their offline copies. Bookmarks and downloads stay on this reader.")
                .buttons([("keep-history","Cancel"),("confirm-clear-history","Clear history")]));
        }
        if self.asks_to_clear {
            return screen.dialog("Clear cookies?", "keep-cookies", |panel| {
                panel
                    .text(
                        "You will be signed out of the websites you signed in to. \
                         History and bookmarks stay on this reader.",
                    )
                    .buttons([
                        ("keep-cookies", "Cancel"),
                        ("confirm-clear-cookies", "Clear cookies"),
                    ])
            });
        }
        if let Some(why) = &self.page_says {
            return screen.dialog("Not sent yet", "page-says", |panel| {
                panel.text(why.clone()).button("page-says", "Got it")
            });
        }
        if !self.companion.help {
            return screen;
        }
        screen.dialog("Render with JavaScript", "dismiss-js", |panel| {
            if self.render_target().is_none() {
                let reason = match &self.view {
                    View::Failed(_, Failure::Denied) => {
                        "Network access for Browse is turned off in Settings."
                    }
                    _ => "Sidekick can only render public HTTPS pages.",
                };
                panel.text(reason).button("dismiss-js", "Got it")
            } else if self.companion.paired() {
                panel
                    .text(
                        self.companion
                            .failure
                            .unwrap_or("Check Wi-Fi and start Sidekick on your computer."),
                    )
                    .buttons([("dismiss-js", "Dismiss"), ("retry-js", "Try again")])
            } else {
                panel
                    .text("Pair Browse on your computer, then tap Try again.")
                    .secondary("kobo sidekick init --browser-live")
                    .secondary("kobo sidekick run")
                    .secondary("Requires Node.js and Chrome or Chromium.")
                    .buttons([("dismiss-js", "Dismiss"), ("retry-js", "Try again")])
            }
        })
    }

    fn scroll_bar(&self, builder: ScreenBuilder) -> ScreenBuilder {
        if self.panel.is_some() || self.form_entry.is_open() || self.view != View::Page {
            return builder;
        }
        let Some(loaded) = &self.loaded else {
            return builder;
        };
        let glass = self.glass.as_ref().filter(|_| self.on_glass());
        let (position, last) = if let Some(glass) = glass {
            // The text underneath has pages of its own, which say nothing
            // about how far down the painted page is.
            let last = glass.screens().saturating_sub(1);
            (glass.at() as u64, last as u64)
        } else if let Some(painted) = &loaded.painted {
            let max = painted.view.max_scroll();
            (
                u64::from(painted.scroll_position().min(max)),
                u64::from(max),
            )
        } else if loaded.paginator.done() && loaded.paginator.first_place() == 0 {
            (
                loaded.page as u64,
                loaded.paginator.pages().len().saturating_sub(1) as u64,
            )
        } else {
            (
                loaded.paginator.place_of(loaded.page).unwrap_or(0) as u64,
                loaded.paginator.last_place() as u64,
            )
        };
        let fraction = position * u64::from(u16::MAX) / last.max(1);
        builder.browser_scrollbar(u16::try_from(fraction).unwrap_or(u16::MAX))
    }

    fn seek_document(&mut self, context: &mut Context, fraction: u16) {
        if self.view != View::Page
            || self.menu_open
            || self.zoom_panel
            || self.address.is_open()
            || self.form_entry.is_open()
            || self.panel.is_some()
        {
            return;
        }
        let Some(loaded) = self.loaded.as_mut() else {
            return;
        };
        let scale = |last: usize| {
            (last * usize::from(fraction) + usize::from(u16::MAX) / 2) / usize::from(u16::MAX)
        };
        if let Some(painted) = &mut loaded.painted {
            let max = u64::from(painted.view.max_scroll());
            let top = max * u64::from(fraction) / u64::from(u16::MAX);
            painted.restore_scroll(u32::try_from(top).unwrap_or_default());
            let key = loaded.url.to_string();
            let place = (self.zoom, painted.scroll_position());
            if self.scroll_places.len() >= 64 && !self.scroll_places.contains_key(&key) {
                if let Some(first) = self.scroll_places.keys().next().cloned() {
                    self.scroll_places.remove(&first);
                }
            }
            self.scroll_places.insert(key, place);
        } else {
            let page = if loaded.paginator.done() && loaded.paginator.first_place() == 0 {
                scale(loaded.paginator.pages().len().saturating_sub(1))
            } else {
                let target = scale(loaded.paginator.last_place());
                let page = self.place_page(context, target).unwrap_or_default();
                if fraction == u16::MAX {
                    // Include any continuation of the last source paragraph.
                    self.make_pages(context, kobo_web_layout::MAX_PAGES);
                    self.loaded
                        .as_ref()
                        .map_or(page, |l| l.paginator.pages().len().saturating_sub(1))
                } else {
                    page
                }
            };
            self.turn_to(context, page);
        }
        self.show(context);
    }

    fn more_menu(&self, menu: ScreenBuilder) -> ScreenBuilder {
        if matches!(
            self.view,
            View::Failed(..) | View::Unsupported(..) | View::Loading(_)
        ) {
            return menu
                .button("edit-address", "Edit address")
                .button("go-home", "Home")
                .button("home", "Bookmarks, history and downloads");
        }
        let menu = if self.listening.is_there() {
            menu.button("now-playing", "Now playing")
        } else {
            menu
        };
        let menu = match &self.loaded {
            Some(page) if self.runs_scripts_of(&page.url) => {
                menu.button("scripts", "Render without JavaScript")
            }
            Some(_) => menu.button("scripts", "Render with JavaScript"),
            None => menu,
        };
        let menu = if matches!(self.view, View::Page)
            && self.loaded.is_some()
            && self.pending.is_none()
            && !self.downloads.busy()
        {
            let menu = if self
                .loaded
                .as_ref()
                .is_some_and(|page| reader_mode::is_worth_offering(&page.document, &page.url))
            {
                menu.button("reader-mode", "Reader mode")
            } else {
                menu
            };
            menu.button("export-reader", "Export to Reader")
        } else {
            menu
        };
        let menu = menu.button("navigate", "Page tools");
        let menu = if self
            .loaded
            .as_ref()
            .is_some_and(|loaded| !forms::forms(&loaded.document.blocks).is_empty())
        {
            menu.button("forms", "Forms")
        } else {
            menu
        };
        menu.button("add-favourite", "Bookmark page")
            .button("bookmarks", "Bookmarks")
            .button("recent", "History")
            .button("go-home", "Home")
            .button("set-home", "Set as home")
            .button("settings", "Settings")
    }

    fn browser_screen(&self, metrics: &DisplayMetrics) -> ScreenBuilder {
        let mut builder = self.browser_content(metrics);
        // The editor has its own Cancel action. Replacing its top bar with
        // page navigation would close the browser instead of the keyboard.
        if self.form_entry.is_open() {
            return builder;
        }
        if self.address.is_open() {
            builder = builder.top_bar(
                self.loaded
                    .as_ref()
                    .filter(|_| !matches!(self.view, View::Start))
                    .map_or("Browse", |loaded| loaded.title.as_str()),
            );
            browser_chrome::address_keys(
                browser_chrome::toolbar(builder, self.zoom, true),
                self.address.selection().is_some(),
            )
            .keyboard(self.address.keyboard(), "Go")
        } else if matches!(
            self.view,
            View::Page | View::Loading(_) | View::Failed(..) | View::Unsupported(..)
        ) {
            let window = self.window.as_ref().filter(|_| self.on_glass());
            let closes = match window {
                Some(_) => ("close-window", "Close window"),
                None => ("browser-close", "Close browser"),
            };
            let builder = builder
                .top_bar(self.loaded.as_ref().map_or_else(
                    || "Browse".to_owned(),
                    |loaded| {
                        if let Some((address, title)) = window {
                            let title = Some(title).filter(|t| !t.is_empty());
                            return title.unwrap_or(address).clone();
                        }
                        loaded.painted.as_ref().map_or_else(
                            || loaded.title.clone(),
                            |painted| {
                                format!(
                                    "{}/{} {}",
                                    painted.page + 1,
                                    painted.view.pages(),
                                    loaded.title
                                )
                            },
                        )
                    },
                ))
                .top_bar_glyph(closes.0, closes.1, Glyph::Close);
            let builder = if matches!(self.view, View::Loading(_)) {
                builder.loading_browser_bar()
            } else if matches!(self.view, View::Failed(..) | View::Unsupported(..)) {
                builder.recovery_browser_bar()
            } else {
                browser_chrome::toolbar(self.scroll_bar(builder), self.zoom, false)
            };
            if self.zoom_panel {
                builder.popover("browser-zoom", |panel| {
                    panel
                        .stepper(
                            format!("Zoom {}%", self.zoom),
                            "zoom-less",
                            Glyph::Minus,
                            "zoom-more",
                            Glyph::Plus,
                        )
                        .stepper_ends(self.zoom > 75, self.zoom < 200)
                        .stepper_track(((self.zoom.saturating_sub(75)) * 100 / 125).min(100) as u8)
                        .buttons([("zoom-reset", "Reset"), ("zoom-done", "Done")])
                })
            } else if self.menu_open {
                builder.popover("browser-more", |menu| self.more_menu(menu))
            } else if matches!(self.view, View::Page) {
                // Where the files are found again is under More.
                self.with_note(builder, "browser-more")
            } else {
                builder
            }
        } else if matches!(self.view, View::Start) {
            self.with_note(builder, "downloads")
        } else {
            builder
        }
    }

    /// Says over the bar what became of a file that was asked for, with the
    /// one thing to do about it beside the words. It stands over the page,
    /// which is not painted again for it, and the next touch takes it away.
    fn with_note(&self, builder: ScreenBuilder, anchor: &str) -> ScreenBuilder {
        let Some(note) = self.downloads.note() else {
            return builder;
        };
        builder.popover(anchor, |line| {
            let level = match note {
                downloads::Note::Saved(_) => kobo_sdk::BannerLevel::Success,
                _ => kobo_sdk::BannerLevel::Info,
            };
            let line = line.banner(level, note.words());
            match note.action() {
                Some((name, says)) => line.banner_action(name, says),
                None => line,
            }
        })
    }

    /// What a touch does while the line about a file is up: its button, or
    /// putting it away. True when the touch was for the line alone.
    fn note_action(&mut self, context: &mut Context, action: ActionId) -> bool {
        if action == action_id(downloads::OPEN_KEPT) {
            self.downloads.open_kept(context);
        } else if action == action_id(downloads::STOP_KEEPING) {
            self.downloads.stop_keeping(context);
        } else if self.downloads.let_go_of_note() {
            if action != ActionId::BACK && action != action_id("back") {
                return false;
            }
        } else {
            return false;
        }
        self.show(context);
        true
    }

    fn keyboard_pieces(&self, metrics: &DisplayMetrics) -> Vec<Piece> {
        let pieces = self.current_pieces();
        if !self.address.is_open() {
            // Preserve the page break, but use the decoded aspect ratio
            // within the reserved slot. The runtime scales to the declared
            // rectangle, which would stretch an unsized portrait to 16:9.
            return pieces
                .iter()
                .enumerate()
                .filter_map(|(index, piece)| {
                    // Alt text replaces an unavailable image. Keep it on
                    // failure and keep linked labels as real tap targets.
                    if let Piece::Note(label) = piece {
                        if label.starts_with("Image: ") && index > 0 {
                            if let Piece::Picture { image, .. } = &pieces[index - 1] {
                                if matches!(
                                    self.pictures.state(*image),
                                    Some(pictures::State::Shown(..))
                                ) {
                                    return None;
                                }
                            }
                        }
                    }
                    if let Piece::Picture {
                        image,
                        link,
                        framed,
                        ..
                    } = piece
                    {
                        match self.pictures.state(*image) {
                            Some(pictures::State::Shown(width, height)) => {
                                return Some(Piece::Picture {
                                    framed: *framed,
                                    image: *image,
                                    link: *link,
                                    width,
                                    height,
                                })
                            }
                            Some(pictures::State::Failed) => return None,
                            _ => {}
                        }
                    }
                    Some(piece.clone())
                })
                .collect();
        }
        let Some(loaded) = &self.loaded else {
            return Vec::new();
        };
        let mut paginator = Paginator::new(pieces.to_vec(), Vec::new());
        paginator.next_page(&mut |candidate| {
            let builder = page_screen_with_address(
                &loaded.title,
                candidate,
                loaded.page,
                (loaded.paginator.done() && loaded.paginator.first_place() == 0)
                    .then(|| loaded.paginator.pages().len()),
                if loaded.full.is_some() {
                    Some(true)
                } else {
                    loaded.document.has_reader_view().then_some(false)
                },
                metrics,
                Some(&self.displayed_address()),
            )
            .top_bar("Browse");
            browser_chrome::fits(
                browser_chrome::address_keys(
                    browser_chrome::toolbar(builder, self.zoom, true),
                    self.address.selection().is_some(),
                )
                .keyboard(self.address.keyboard(), "Go"),
                metrics,
                true,
            )
        });
        paginator.pages().first().cloned().unwrap_or_default()
    }

    fn displayed_address(&self) -> String {
        if self.address.is_open() {
            address_preview(&self.address)
        } else if let View::Loading(url) | View::Failed(url, _) | View::Unsupported(url, _) =
            &self.view
        {
            url.to_string()
        } else if let (true, Some((address, _))) = (self.on_glass(), &self.window) {
            address.clone()
        } else {
            self.loaded
                .as_ref()
                .map_or_else(String::new, |loaded| loaded.url.to_string())
        }
    }

    #[expect(
        clippy::too_many_lines,
        reason = "keep related view transitions together"
    )]
    fn browser_content(&self, metrics: &DisplayMetrics) -> ScreenBuilder {
        if self.form_entry.is_open() {
            if let Some(site) = &self.location_site {
                let screen = ScreenBuilder::new("browser-location")
                    .top_bar("Share location")
                    .top_bar_action("kb.cancel", "Cancel")
                    .text(format!(
                        "Share with this page at {site} until you leave or reload."
                    ))
                    .secondary(self.location_hint.unwrap_or(
                        "Latitude, longitude, radius in metres. Saved city is offline. Use IP contacts ipaddress.you.",
                    ))
                    .field(
                        "coordinates",
                        address_with_caret(&self.form_entry),
                        "51.5, -0.12, 5000",
                    )
                    .button("stop-sharing", "Stop sharing");
                let screen = if self.location_lookup.is_none() && self.form_entry.text().is_empty()
                {
                    if estimate::saved_city().is_some() {
                        screen.buttons([
                            ("saved-city", "Saved city"),
                            ("estimate-location", "Use IP"),
                        ])
                    } else {
                        screen.button("estimate-location", "Estimate from IP via ipaddress.you")
                    }
                } else {
                    screen
                };
                return screen.fill().keyboard(self.form_entry.keyboard(), "Share");
            }
            if self.editing_query() {
                return search::editor(&self.form_entry);
            }
            return self.form_entry_screen();
        }
        match (&self.view, &self.loaded) {
            (View::Start, _) if self.address.is_open() => {
                ScreenBuilder::new("browser-start-typing")
                    .top_bar("Browse")
                    .field(
                        "edit-address",
                        self.displayed_address(),
                        "Search or enter address",
                    )
                    .field_kind(kobo_sdk::FieldKind::Address)
                    .secondary("Search the web or enter a website address")
            }
            (View::Start, _) if self.opening_home => ScreenBuilder::new("browser-opening")
                .top_bar("Browse")
                .loading_page("Opening…", None),
            (View::Start, _) => Self::start_screen(samples_enabled()),
            (View::Loading(url), _) => ScreenBuilder::new("browser-loading")
                .reading(true)
                .top_bar(url.host())
                .field(
                    "edit-address",
                    if self.address.is_open() {
                        address_preview(&self.address)
                    } else {
                        url.to_string()
                    },
                    "Search or enter address",
                )
                .field_kind(kobo_sdk::FieldKind::Address)
                .progress(self.loading_step()),
            (View::Failed(url, failure), loaded) => {
                let (heading, sentence) = failure.explain();
                let mut builder = ScreenBuilder::new("browser-failed")
                    .top_bar(url.host())
                    .field(
                        "edit-address",
                        self.displayed_address(),
                        "Search or enter address",
                    )
                    .field_kind(kobo_sdk::FieldKind::Address)
                    .heading(heading)
                    .text(sentence)
                    .secondary(url.to_string());
                if failure.worth_retrying() {
                    builder = builder.button("retry", "Try again");
                }
                if loaded.is_some() {
                    builder = builder.button("return", "Back to the page");
                }
                builder
            }
            (View::PostFailed(reason), _) => ScreenBuilder::new("browser-post-failed")
                .top_bar("Form")
                .heading("No response to the form")
                .text(reason.explain().0)
                .secondary("The site may have received your data. The form was not retried.")
                .button("return-to-form", "Back to the page"),
            (View::PostConfirm(index, _), Some(loaded)) => {
                Self::post_screen(forms::forms(&loaded.document.blocks).get(*index).copied())
            }
            (View::FormUnavailable(reason), _) => Self::form_unavailable_screen(reason),
            (View::Unsupported(url, what), loaded) => {
                let builder = ScreenBuilder::new("browser-unsupported")
                    .top_bar(url.host())
                    .field(
                        "edit-address",
                        self.displayed_address(),
                        "Search or enter address",
                    )
                    .field_kind(kobo_sdk::FieldKind::Address)
                    .heading("Not a web page")
                    .text(format!(
                        "This address leads to {what}. Browse shows web pages and plain text."
                    ))
                    .secondary(url.to_string())
                    .secondary("Save EPUB, PDF, TXT, JPEG or PNG files from direct file links.");
                if loaded.is_some() {
                    builder.button("return", "Back to the page")
                } else {
                    builder
                }
            }
            (View::Forms(page), Some(loaded)) => forms::index_screen(loaded, *page, metrics),
            (View::Form(index, page), Some(loaded)) => {
                forms::form_screen(loaded, *index, *page, metrics)
            }
            (View::Options(index, field, page), Some(loaded)) => {
                Self::options_screen(loaded, *index, *field, *page, metrics)
            }
            (View::Links(page), Some(loaded)) => {
                let links = self.page_links();
                let pages = links_pages(loaded, &links, metrics);
                let page = (*page).min(pages.len().saturating_sub(1));
                links_screen(
                    loaded,
                    pages.get(page).map_or(&[], Vec::as_slice),
                    links.len(),
                    page,
                    pages.len(),
                )
            }
            (View::Navigate, Some(_)) => self.navigate_screen(),
            (View::Settings, _) => self.settings_screen(),
            (View::Bookmarks(page), _) => self.library_screen(false, *page, metrics),
            (View::Recent(page), _) => self.library_screen(true, *page, metrics),
            (View::Sections(page), Some(loaded)) => {
                let headings = headings(loaded);
                let pages = sections_pages(&headings, metrics);
                let page = (*page).min(pages.len().saturating_sub(1));
                sections_screen(
                    pages.get(page).map_or(&[], Vec::as_slice),
                    headings.len(),
                    page,
                    pages.len(),
                )
            }
            (View::Page, Some(_)) if self.panel.is_some() && !self.address.is_open() => self
                .panel
                .as_ref()
                .expect("active form")
                .screen(&self.displayed_address()),
            (View::Page, Some(loaded)) if self.on_glass() => {
                self.glass.as_ref().expect("on the glass").screen(
                    &loaded.title,
                    &self.displayed_address(),
                    self.address.is_open().then(|| self.address.keyboard()),
                )
            }
            (View::Page, Some(loaded)) if loaded.painted.is_some() => {
                loaded.painted.as_ref().expect("painted").screen(
                    &loaded.title,
                    &self.displayed_address(),
                    self.address.is_open().then(|| self.address.keyboard()),
                    |index| {
                        let target = loaded
                            .url
                            .join(loaded.painted.as_ref()?.view.links().get(index)?)
                            .ok()?;
                        loaded
                            .document
                            .links
                            .iter()
                            .position(|link| link.target == target)
                            .map(|i| action_id(&link_action(i)))
                    },
                )
            }
            (_, Some(loaded)) => page_screen_with_address(
                &if loaded.paint_refused {
                    format!("Reader: {}", loaded.title)
                } else {
                    loaded.title.clone()
                },
                &self.keyboard_pieces(metrics),
                loaded.page,
                // The count in the bar is only honest once every page exists.
                (loaded.paginator.done() && loaded.paginator.first_place() == 0)
                    .then(|| loaded.paginator.pages().len()),
                if loaded.full.is_some() {
                    Some(true)
                } else {
                    loaded.document.has_reader_view().then_some(false)
                },
                metrics,
                Some(&self.displayed_address()),
            ),
            (_, None) => ScreenBuilder::new("browser-empty")
                .top_bar("Browse")
                .text("Nothing to show."),
        }
    }

    fn link_named(&self, action: ActionId) -> Option<usize> {
        let loaded = self.loaded.as_ref()?;
        let candidates: Vec<usize> = match self.view {
            View::Links(_) => self.page_links(),
            View::Page if self.panel.is_some() => (0..loaded.document.links.len()).collect(),
            View::Page if loaded.painted.is_some() => self.page_links(),
            _ => self
                .current_pieces()
                .iter()
                .flat_map(Piece::links)
                .collect(),
        };
        candidates.into_iter().find(|&index| {
            index < loaded.document.links.len() && action_id(&link_action(index)) == action
        })
    }
}

impl KoboApp for Browser {
    // The PDF and EPUB runtimes both advertised v22, but only the latter
    // expects a book-format byte after every picture. The shared v21 layout
    // keeps links, PDF pages and sweeps. Bookview crops PDF regions locally.
    fn protocol_version() -> u8 {
        kobo_sdk::SWEEP_VERSION
    }

    fn fetches_many_files(&self) -> bool {
        true
    }

    fn on_start(&mut self, context: &mut Context) {
        context.listen_for_keys(true);
        Saved::start(context);
        context.store().load("browser-library");
        context.store().load("browser-home");
        context.store().load(start_page::SEARCHES);
        context.store().load(BLOCKS_ADS);
        context.store().load(KNOWS_NEW);
        context.store().load(kobo_browser_core::chromium::KEY);
        if jar::are_on() {
            // The home page waits for them.
            jar::Cookies::open(context);
        }
        self.kept.cookies().signs_in = context.may_sign_in();
        self.kept.cookies().tells_the_way = context.tells_the_way();
        context.device().read_identity();
        self.view = View::Start;
        let mut font = kobo_sdk::ShelfDownload::new("cjk.ttf").at_most(2 * 1024 * 1024);
        font.start(context);
        self.optional_font = Some(font);
        shelved::Shelved::start(context);
        self.show(context);
    }

    fn on_key(&mut self, context: &mut Context, press: kobo_sdk::KeyPress) {
        if self.location_site.is_some() {
            self.cancel_estimate(context);
        }
        self.browser_key(context, press);
    }

    fn on_open_url(&mut self, context: &mut Context, target: &str) {
        if let Some((url, by)) = self.handoff.returned(context, target) {
            // fetch queues this visit, including its referrer, if every task is taken.
            self.led(by, |browser| browser.open(context, &url));
            return;
        }
        self.opening_home = false;
        self.render_after_pairing = None;
        self.listening.close();
        self.end_live(context);
        self.companion.help = false;
        if let Ok(url) = Url::parse(target) {
            let url = url.upgraded();
            if self.downloads.enqueue(&url) {
                self.show(context);
                return;
            }
            if self.downloads.is_in_the_way() {
                return;
            }
            if self.downloads.visible {
                self.downloads.leave_article(context);
                self.downloads.book.close(context);
                if let Some(pdf) = self.downloads.pdf.take() {
                    pdf.close(context);
                }
                self.downloads = std::mem::take(&mut self.downloads).anew();
            }
            self.address.close();
            self.cancel_estimate(context);
            self.location_site = None;
            self.form_entry.close();
            self.menu_open = false;
            self.zoom_panel = false;
            self.view = if self.loaded.is_some() {
                View::Page
            } else {
                View::Start
            };
            self.web_entry = Some(WebEntry::Opening);
            self.open(context, &url);
        }
    }

    #[expect(
        clippy::too_many_lines,
        reason = "keep related view transitions together"
    )]
    fn on_action(&mut self, context: &mut Context, action: ActionId) {
        self.keep_cookies(context);
        if self.listening_action(context, action) {
            return;
        }
        self.opening_home = false;
        self.render_after_pairing = None;
        if self.panel_action(context, action) {
            return;
        }
        if action == action_id("preview-pdf") {
            self.preview_pdf(context);
            self.show(context);
            return;
        }
        if self.downloads.previewing_pdf
            && (action == ActionId::BACK
                || ["back", "cancel-load", "edit-address", "browser-close"]
                    .iter()
                    .any(|name| action == action_id(name)))
        {
            self.end_live(context);
            self.show(context);
            return;
        }
        if !self.downloads.previewing_pdf && self.downloads.action(context, action) {
            self.show(context);
            return;
        }
        if self.note_action(context, action) {
            return;
        }
        if std::mem::take(&mut self.says_new) {
            context.store().save(KNOWS_NEW, b"yes".to_vec());
            self.show(context);
            return;
        }
        if self.library_state == LibraryState::ConfirmClear {
            self.library_state = LibraryState::Ready;
            if action == action_id("confirm-clear-history") && matches!(self.view, View::Recent(_))
            {
                self.library.recent.clear();
                self.save_library(context);
                self.saved.clear(context);
                self.kept.clear_files(context);
                self.history = History::new();
                self.previous_index = None;
                drop(self.kept.left().take());
                self.loaded = None;
                self.view = View::Start;
            }
            self.show(context);
            return;
        }
        if self.page_says.take().is_some() {
            self.show(context);
            return;
        }
        if std::mem::take(&mut self.asks_to_clear) {
            if action == action_id("confirm-clear-cookies") {
                self.clear_cookies(context);
            }
            self.show(context);
            return;
        }
        if self.companion.help {
            self.companion.help = false;
            if action == action_id("retry-js") {
                self.request_render(context);
            }
            self.show(context);
            return;
        }
        if self.filling_action(context, action) {
            return;
        }
        if let Some(live) = &mut self.live {
            if action == action_id("edit-address")
                || action == action_id("browser-close")
                || action == action_id("cancel-load")
            {
                self.end_live(context);
                self.on_action(context, action);
                self.show(context);
                return;
            }
            if action == action_id("leave-live")
                || action == ActionId::BACK && live.cancel_back()
                || live.action(context, action).is_none()
            {
                self.end_live(context);
            }
            self.show(context);
            return;
        }
        if action == action_id("reader-mode") {
            if self.menu_open && matches!(self.view, View::Page) && self.pending.is_none() {
                self.menu_open = false;
                if let Some(page) = &self.loaded {
                    self.downloads.read_article(
                        context,
                        page,
                        self.scripted.as_mut(),
                        self.pictures.colour(),
                    );
                }
                self.show(context);
            }
            return;
        }
        if action == action_id("export-reader") {
            if self.menu_open && matches!(self.view, View::Page) && self.pending.is_none() {
                self.menu_open = false;
                if let Some(page) = &self.loaded {
                    let colour = self.pictures.colour();
                    // The paired computer makes the book when it can: it
                    // runs the page's scripts and holds what the reader
                    // cannot. Until it answers, the article shows as saving.
                    if self.downloads.await_article(page)
                        && !self.companion.export(context, &page.url, colour)
                    {
                        self.finish_export(context, None);
                    }
                }
                self.show(context);
            }
            return;
        }
        if action == action_id("scripts") {
            if self.menu_open && matches!(self.view, View::Page) && self.pending.is_none() {
                self.menu_open = false;
                let page = self.loaded.as_ref().map(|page| page.url.without_fragment());
                self.without_scripts = page.filter(|page| self.runs_scripts_of(page));
                self.browser_toolbar_action(context, action_id("reload"));
            }
            return;
        }
        // Nothing on the screen asks a computer for a page any more, since
        // pages run their scripts here.
        if ((action == action_id("render-js")
            && self.menu_open
            && matches!(self.view, View::Page | View::Failed(..)))
            || (action == action_id("retry-with-js") && matches!(self.view, View::Failed(..))))
            && self.pending.is_none()
        {
            self.request_render(context);
            self.show(context);
            return;
        }
        if action == action_id("downloads") {
            self.downloads.list(context);
            self.show(context);
            return;
        }
        self.validate_css(context);
        self.refresh_painted_sheets(context);
        // The shell offers its reserved Back only on screens that declare an
        // internal destination. Match the app's named Back after that boundary.
        if self.location_site.is_some() {
            let key = if action == ActionId::BACK {
                action_id("kb.cancel")
            } else {
                action
            };
            self.handle_form_entry(context, key, None);
            return;
        }
        if action == ActionId::BACK && self.form_entry.is_open() {
            self.form_entry.close();
            self.editing = None;
            self.show(context);
            return;
        }
        let action = if action == ActionId::BACK {
            action_id("back")
        } else {
            action
        };
        if [
            "navigate",
            "links",
            "sections",
            "forms",
            "bookmarks",
            "recent",
        ]
        .into_iter()
        .any(|name| action == action_id(name))
        {
            self.menu_open = false;
            self.zoom_panel = false;
        }
        if self.settings_action(context, action) {
            return;
        }
        let closes = action == action_id("back") || action == action_id("close-window");
        if closes && !self.menu_open && !self.zoom_panel && self.close_window(context) {
            return;
        }
        if self.glass_action(context, action) {
            self.show(context);
            return;
        }
        if let Some(fraction) = action.browser_scroll() {
            self.seek_document(context, fraction);
            return;
        }
        let action = if kobo_ui::PageTurns::scroll_fraction(action).is_some() {
            action_id("previous-page")
        } else if action == action_id(kobo_ui::PageTurns::SCROLL_DOWN) {
            action_id("next-page")
        } else {
            action
        };
        if let Some(value) = action
            .0
            .checked_sub(page_mode::SCROLL_BASE.0)
            .filter(|value| *value <= 200)
        {
            if matches!(self.view, View::Page)
                && !self.address.is_open()
                && !self.menu_open
                && !self.zoom_panel
            {
                if let Some(loaded) = self.loaded.as_mut() {
                    if let Some(painted) = loaded.painted.as_mut() {
                        painted.scroll(
                            i32::try_from(value).expect("scroll value is at most 200") - 100,
                        );
                        let key = loaded.url.to_string();
                        let place = (self.zoom, painted.scroll_position());
                        if self.scroll_places.len() >= 64 && !self.scroll_places.contains_key(&key)
                        {
                            if let Some(first) = self.scroll_places.keys().next().cloned() {
                                self.scroll_places.remove(&first);
                            }
                        }
                        self.scroll_places.insert(key, place);
                        self.show(context);
                    }
                }
            }
            return;
        }
        if action == action_id("browser-close") {
            context.exit();
            return;
        }
        if action == action_id("home") {
            if self.pending.is_some() || self.reading.is_some() {
                self.stop(context);
            }
            self.zoom_panel = false;
            self.menu_open = false;
            self.view = View::Start;
            self.address.close();
            self.show(context);
            return;
        }
        if action == action_id("samples") && samples_enabled() {
            if let Ok(url) = Url::parse(SAMPLES) {
                self.open(context, &url);
            }
            return;
        }
        if self.form_entry.is_open() {
            self.handle_form_entry(context, action, None);
            return;
        }
        if self.address.is_open()
            && (action == action_id("zoom-less")
                || action == action_id("zoom-more")
                || action
                    .0
                    .checked_sub(browser_chrome::SLIDER_BASE.0)
                    .is_some_and(|value| value <= 100))
        {
            self.browser_toolbar_action(context, action);
            return;
        }
        if self.handle_address(context, action) {
            return;
        }
        if self.browser_toolbar_action(context, action) {
            return;
        }
        if self.library_action(context, action) {
            return;
        }
        if self.submit_form(context, action) {
            return;
        }
        if self.handle_form_return(context, action) {
            return;
        }
        if self.form_action(context, action) {
            let changed = match self.view {
                View::Form(index, _) => Some(index),
                _ => self.changed_form.take(),
            };
            if let Some(index) = changed {
                self.tell_form(context, index);
            }
            self.show_changed_page(context);
            self.show(context);
            return;
        }
        if action == action_id("next-page") || action == action_id("previous-page") {
            if let Some(page) = self.loaded.as_ref().map(|loaded| {
                loaded
                    .painted
                    .as_ref()
                    .map_or(loaded.page, |painted| painted.page)
            }) {
                let to = if action == action_id("next-page") {
                    page.saturating_add(1)
                } else if page == 0 {
                    let before = self
                        .loaded
                        .as_ref()
                        .filter(|l| l.painted.is_none())
                        .map_or(0, |l| l.paginator.first_place());
                    if before > 0 {
                        Self::window_at(self.loaded.as_mut().unwrap(), before);
                        self.place_page(context, before)
                            .unwrap_or(0)
                            .saturating_sub(1)
                    } else {
                        0
                    }
                } else {
                    page - 1
                };
                self.turn_to(context, to);
            }
        } else if action == action_id("back")
            && matches!(self.view, View::Loading(_))
            && matches!(self.web_entry, Some(WebEntry::Opening))
        {
            context.exit();
            return;
        } else if action == action_id("back") && self.comes_after_another() {
            self.clock.stop(context);
            self.stepped_from = Some(self.history.position());
            let go = self.history.back();
            self.led(LedBy::Owner, |browser| browser.carry_out(context, go));
            return;
        } else if self.forwarded
            && matches!(self.view, View::Loading(_))
            && (action == action_id("back") || action == ActionId::BACK)
        {
            // The page that led here has nothing to show. Back goes past it.
            self.stop(context);
            self.on_action(context, action_id("back"));
            return;
        } else if matches!(self.view, View::Loading(_))
            && (action == action_id("cancel-load")
                || action == action_id("back")
                || action == ActionId::BACK)
        {
            self.stop(context);
        } else if action == action_id("retry") {
            if let Some(url) = self.retry.take() {
                let from = self.forwarded.then(|| self.history.position());
                self.led(LedBy::Owner, |browser| browser.fetch(context, &url, from));
            }
        } else if action == action_id("back")
            && matches!(
                self.view,
                View::Links(_)
                    | View::Sections(_)
                    | View::Forms(_)
                    | View::Navigate
                    | View::Bookmarks(_)
                    | View::Recent(_)
            )
        {
            self.view = if self.loaded.is_some() {
                View::Page
            } else {
                View::Start
            };
        } else if action == action_id("back") && self.page_travels(context, -1) {
            return;
        } else if action == action_id("back")
            && matches!(
                self.view,
                View::Page | View::Failed(..) | View::Unsupported(..)
            )
            && self.web_entry.is_some_and(|entry| match entry {
                WebEntry::Opening => true,
                WebEntry::At(start) => self.history.position() <= start,
            })
        {
            context.exit();
            return;
        } else if action == action_id("back") {
            self.stepped_from = Some(self.history.position());
            let go = self.history.back();
            self.led(LedBy::Owner, |browser| browser.carry_out(context, go));
            return;
        } else if action == action_id("forward") && self.page_travels(context, 1) {
            return;
        } else if action == action_id("forward") {
            if self.pending.is_some() || self.reading.is_some() {
                self.stop(context);
            }
            self.zoom_panel = false;
            self.menu_open = false;
            self.stepped_from = Some(self.history.position());
            let go = self.history.forward();
            self.led(LedBy::Owner, |browser| browser.carry_out(context, go));
            return;
        } else if action == action_id("navigate") {
            self.menu_open = false;
            self.zoom_panel = false;
            self.view = View::Navigate;
        } else if action == action_id("forms") {
            self.view = View::Forms(0);
        } else if action == action_id("links") {
            self.view = View::Links(0);
        } else if action == action_id("sections") {
            self.view = View::Sections(0);
        } else if self.page_mode_action(context, action) {
            // The view switch owns its cursor and retains the native reader.
        } else if action == action_id("reader") {
            self.toggle_reader(context);
        } else if action == action_id("links-next") || action == action_id("links-previous") {
            if let View::Links(page) = self.view {
                self.view = View::Links(if action == action_id("links-next") {
                    page.saturating_add(1)
                } else {
                    page.saturating_sub(1)
                });
            }
        } else if action == action_id("sections-next") || action == action_id("sections-previous") {
            if let View::Sections(page) = self.view {
                self.view = View::Sections(if action == action_id("sections-next") {
                    page.saturating_add(1)
                } else {
                    page.saturating_sub(1)
                });
            }
        } else if matches!(self.view, View::Sections(_)) {
            self.select_section(context, action);
        } else if action == action_id("return") {
            self.view = if self.loaded.is_some() {
                View::Page
            } else {
                View::Start
            };
        } else if let Some(index) = self.link_named(action) {
            if let Some(target) = self
                .loaded
                .as_ref()
                .and_then(|loaded| loaded.document.links.get(index))
                .map(|link| link.target.clone())
            {
                match self.tap_link(context, target) {
                    Some(target) => {
                        let by = self.page_leads();
                        if !self.offer_link(context, &target, by.clone()) {
                            self.led(by, |browser| browser.open(context, &target));
                        }
                    }
                    None => self.show(context),
                }
                return;
            }
        }
        self.show(context);
    }

    fn on_held(&mut self, context: &mut Context, orientation: Option<kobo_sdk::Orientation>) {
        if self
            .downloads
            .pdf
            .as_mut()
            .is_some_and(|pdf| pdf.held(context, orientation))
        {
            self.show(context);
        }
    }

    #[expect(clippy::too_many_lines, reason = "one question for each that asked")]
    fn on_task(&mut self, context: &mut Context, task: TaskId, mut outcome: TaskOutcome) {
        if self.location_lookup == Some(task) {
            self.location_lookup = None;
            if self.location_site.is_some()
                && self.form_entry.is_open()
                && self.form_entry.text().is_empty()
                && self
                    .scripted
                    .as_ref()
                    .and_then(scripted::Scripted::location_site)
                    == self.location_site
            {
                let position = match &outcome {
                    TaskOutcome::Completed(bytes) => estimate::suggestion(bytes),
                    _ => None,
                };
                self.location_hint = Some(if let Some(text) = position {
                    self.form_entry.open_with(text);
                    "Approximate IP location. Check it before sharing. The last number is the radius in metres."
                } else {
                    "IP lookup failed. Enter coordinates or choose a saved city if available."
                });
                self.show(context);
            }
            return;
        }
        self.keep_cookies(context);
        if let Some((url, by)) = self.handoff.unanswered(task, &outcome) {
            self.led(by, |browser| browser.open(context, &url));
            return;
        }
        self.handoff.time(context);
        if self.listening_task(context, task, &outcome) {
            return;
        }
        self.ask_for_next(context);
        self.fetch_waiting_pictures(context);
        if self.pdf_result(context, task, &outcome)
            || self.page_task(context, task, &mut outcome)
            || self.letter_goes(context, task)
        {
            return;
        }
        if self.display_task(context, task, &outcome) {
            self.show(context);
            return;
        }
        if let Some(page) = &mut self.scripted {
            let news = page.take_place(context);
            self.page_news(context, news);
        }
        self.validate_css(context);
        self.refresh_painted_sheets(context);
        self.sheets.pump(context);
        self.images.pump(context);
        if self.pager == Some(task) {
            self.pager = None;
            if !matches!(outcome, TaskOutcome::Cancelled) {
                self.page_on(context);
            }
            return;
        }
        if self.sheets.on_task(context, task, &outcome) {
            self.settle_painted_sheets(context);
            self.begin_painted_images(context);
            self.fetch_pictures(context);
            self.show(context);
            return;
        }
        if self.images.on_task(context, task, &outcome) {
            self.settle_painted_images(context);
            self.show(context);
            return;
        }
        if let Some(image) = self.pictures.fetching(task) {
            match self.picture_room(&context.metrics(), image) {
                Some(room) => {
                    if self.receive_local(context, image, room, &outcome) {
                        self.show(context);
                        return;
                    }
                    if let Some(packed) = self.pictures.arrived(context, image, outcome, Some(room))
                    {
                        if let Some(url) = self.image_source(image) {
                            let key =
                                pictures::shelf_key(&url, room.0, room.1, self.pictures.colour());
                            self.saved.keep(context, &key, &packed);
                        }
                    }
                    self.show(context);
                }
                // Turned away from before it came: asked for again on return.
                None => self.pictures.forget(image),
            }
            return;
        }
        if self.clock_task(context, task, &outcome) {
            return;
        }
        let Some(outcome) = self.export_task(context, task, outcome) else {
            return;
        };
        if let Some(pending) = &mut self.pending {
            match self.companion.reply(context, &pending.url, task, &outcome) {
                renderer::Reply::Ignore | renderer::Reply::Rendered => {}
                renderer::Reply::Captured(html, page) => {
                    self.show_capture(context, &html, page);
                    self.show(context);
                    return;
                }
                renderer::Reply::Retry(next) => {
                    pending.task = next;
                    return;
                }
                renderer::Reply::Native => {
                    let failed = self
                        .companion
                        .failed_page
                        .take()
                        .map(|why| View::Failed(pending.url.clone(), why));
                    self.stop(context);
                    if let Some(view) = failed {
                        self.view = view;
                    }
                    self.companion.help = true;
                    self.show(context);
                    return;
                }
            }
        }
        self.page_outcome(context, task, outcome);
    }

    fn on_device_result(
        &mut self,
        context: &mut Context,
        request: kobo_sdk::DeviceRequest,
        result: kobo_sdk::DeviceResult,
    ) {
        if let kobo_sdk::DeviceResult::Frontlight { percent } = result {
            if self.downloads.book.took_light(percent) {
                self.show(context);
            }
            return;
        }
        let answer = self.listening.on_device_result(context, &request, &result);
        if let listening::Answer::Own(news) = answer {
            self.tell_page(context, news);
            if self.listening.is_open() {
                self.show(context);
            }
            return;
        }
        let mut colour_changed = false;
        if request == kobo_sdk::DeviceRequest::ReadIdentity {
            if let kobo_sdk::DeviceResult::Identity(identity) = result {
                colour_changed = self.pictures.colour() != identity.colour_panel();
                self.pictures.set_colour(identity.colour_panel());
            }
        }
        // A panel identity answer is exactly the moment a frame measured
        // for another panel must be retired.
        self.validate_css(context);
        self.refresh_painted_sheets(context);
        if colour_changed {
            // Pending shelf reads and shown native pictures were prepared for
            // the old panel format. Retire them before requesting the visible
            // images again under the new format's distinct cache keys.
            for key in self.pictures.clear(context) {
                self.saved.stop_reading(&key);
            }
            self.refresh_native_colour(context);
            // An already-visible Page raster also needs publication in the
            // confirmed format. Native Reader keeps its position and controls.
            self.fetch_pictures(context);
            self.show(context);
        }
    }

    fn on_load(&mut self, context: &mut Context, key: &str, result: StoreResult) {
        if Sites::is_theirs(key) {
            let kept = match &result {
                StoreResult::Loaded { value, .. } => Some(value.as_deref()),
                _ => None,
            };
            self.kept.sites().came(key, kept);
            return;
        }
        if key == shelved::KEY {
            let kept = match &result {
                StoreResult::Loaded { value, .. } => value.as_deref(),
                _ => None,
            };
            self.kept.files().opened(context, kept);
            return;
        }
        if key == jar::KEY {
            match result {
                StoreResult::Loaded { value, .. } => self.kept.cookies().opened(value.as_deref()),
                _ => self.kept.cookies().not_opened(),
            }
            self.keep_cookies(context);
            self.ask_for_next(context);
            return;
        }
        if key == kobo_browser_core::chromium::KEY && matches!(result, StoreResult::Denied(_)) {
            self.pairing_loaded(context, None);
            return;
        }
        self.stored(context, Some(key), &result);
    }

    fn on_save(&mut self, context: &mut Context, key: &str, result: StoreResult) {
        if Sites::is_theirs(key) {
            if matches!(result, StoreResult::Denied(_)) {
                self.kept.sites().not_kept(key);
            }
            return;
        }
        if key == shelved::KEY {
            return;
        }
        if key == jar::KEY {
            if matches!(result, StoreResult::Denied(_)) {
                self.kept.cookies().not_kept();
            }
            return;
        }
        self.stored(context, Some(key), &result);
    }

    fn on_shelf(&mut self, context: &mut Context, name: &str, result: StoreResult) {
        if shelved::Shelved::is_theirs(name) {
            self.kept.file_came(context, name, &result);
            return;
        }
        if name == "cjk.ttf" {
            if let Some(font) = &mut self.optional_font {
                match font.advance(context, &result) {
                    kobo_sdk::ShelfProgress::Done => {
                        let bytes = self.optional_font.take().unwrap().take();
                        page_view::install_optional_font(bytes);
                    }
                    kobo_sdk::ShelfProgress::Failed(_) => self.optional_font = None,
                    _ => {}
                }
            }
            return;
        }
        if self.picked_a_piece(context, name, &result) {
            return;
        }
        if self.downloads.shelf(context, name, &result) {
            self.show(context);
            return;
        }
        self.stored(context, Some(name), &result);
    }

    fn on_store(&mut self, context: &mut Context, result: StoreResult) {
        if self.downloads.hear_list(context, &result) {
            self.show(context);
        }
        if matches!(result, StoreResult::Shelf(_)) {
            self.offer_files(context);
        }
        self.stored(context, None, &result);
        if self.downloads.visible {
            self.show(context);
        }
    }

    fn on_socket(
        &mut self,
        context: &mut Context,
        socket: kobo_sdk::SocketId,
        news: kobo_sdk::SocketNews,
    ) {
        let page = self.scripted.as_mut();
        if let Some(news) = page.and_then(|page| page.on_socket(context, socket, news)) {
            self.page_news(context, news);
        }
    }

    fn on_background(&mut self, context: &mut Context) {
        if self.location_site.take().is_some() {
            self.cancel_estimate(context);
            self.form_entry.wipe();
            self.show(context);
        }
        if let Some(filling) = &mut self.filling {
            filling.cover();
            self.show(context);
        }
        if jar::are_on() {
            self.kept.cookies().leave(context);
            self.kept.sites().keep(context, true);
        }
        self.kept.keep_files(context, true);
        self.render_after_pairing = None;
        // A link that opened in another application is part of this visit, so
        // Back still leads to whatever opened Browse once the owner returns.
        if !self.handoff.left(context) {
            self.web_entry = None;
        }
        if self.live.is_some() {
            self.end_live(context);
            self.show(context);
        }
        // Leaving the foreground ends the moment a frame was measured for,
        // just as suspend and exit do; re-admission needs a fresh arrival.
        self.css.clear();
    }

    fn on_suspend(&mut self, context: &mut Context) {
        // Sleep may outlive the moment a frame was measured for.
        self.css.clear();
        self.on_background(context);
    }

    fn on_exit(&mut self, context: &mut Context) {
        if jar::are_on() {
            self.kept.cookies().leave(context);
            self.kept.sites().keep(context, true);
        }
        self.listening.end(context);
        self.end_live(context);
        self.css.clear();
    }

    fn on_page_turn(&mut self, context: &mut Context, forward: bool) {
        if self.listening.is_open() {
            return;
        }
        // The page that is turned to is shown without the line, and so is
        // this one when there is none to turn to.
        if self.downloads.let_go_of_note() {
            self.show(context);
        }
        self.render_after_pairing = None;
        if self.live.is_some() {
            self.on_action(
                context,
                action_id(if forward { "live-down" } else { "live-up" }),
            );
            return;
        }
        if self.downloads.visible {
            self.on_action(
                context,
                action_id(if forward {
                    kobo_read::action::FORWARD
                } else {
                    kobo_read::action::BACK
                }),
            );
            return;
        }
        if self.filling_turns(context, forward) {
            return;
        }
        self.validate_css(context);
        self.refresh_painted_sheets(context);
        if self.address.is_open() || self.form_entry.is_open() || self.zoom_panel || self.menu_open
        {
            return;
        }
        let name = match (&self.view, forward) {
            (View::Links(_), true) => "links-next",
            (View::Links(_), false) => "links-previous",
            (View::Forms(_), true) => "forms-next",
            (View::Forms(_), false) => "forms-previous",
            (View::Form(_, _), true) => "form-next",
            (View::Form(_, _), false) => "form-previous",
            (View::Options(_, _, _), true) => "option-next",
            (View::Options(_, _, _), false) => "option-previous",
            (View::Sections(_), true) => "sections-next",
            (View::Sections(_), false) => "sections-previous",
            (View::Bookmarks(_) | View::Recent(_), true) => "places-next",
            (View::Bookmarks(_) | View::Recent(_), false) => "places-previous",
            (_, true) => "next-page",
            (_, false) => "previous-page",
        };
        self.on_action(context, action_id(name));
    }
}

/// A heading's place in the paginator, depth, and visible title. Use the
/// paginator's own pieces rather than document block indices: lists, quotes
/// and the saved-copy note can change the positions of headings.
fn headings(loaded: &Loaded) -> Vec<(usize, u8, String)> {
    let (flat, _) = pieces(&loaded.document);
    flat.into_iter()
        .enumerate()
        .filter_map(|(place, piece)| {
            if let Piece::Heading { level, text, .. } = piece {
                Some((place + loaded.lead, level, text))
            } else {
                None
            }
        })
        .collect()
}

fn section_action(place: usize) -> String {
    format!("section-{place}")
}

fn place_screen(
    entries: &[Place],
    total: usize,
    page: usize,
    of: usize,
    recent: bool,
) -> ScreenBuilder {
    let name = if recent { "History" } else { "Bookmarks" };
    let builder = ScreenBuilder::new("browser-places")
        .top_bar(name)
        .top_bar_action("return", "Done")
        .secondary(format!(
            "{total} {}",
            if total == 1 { "page" } else { "pages" }
        ))
        .page_turns("places-previous", "places-next")
        .page_position(
            u16::try_from(page + 1).unwrap_or(u16::MAX),
            u16::try_from(of.max(1)).unwrap_or(u16::MAX),
        );
    let builder = if recent {
        builder.button("clear-history", "Clear history…")
    } else {
        builder
    };
    if total == 0 {
        return builder.text(if recent {
            "No pages visited yet."
        } else {
            "No bookmarks yet."
        });
    }
    builder.rows(entries.iter().enumerate().map(|(i, place)| {
        (
            format!("place-{i}"),
            place.title.clone(),
            place.url.to_string(),
            Glyph::Bookmark,
        )
    }))
}

fn sections_screen(
    entries: &[(usize, u8, String)],
    total: usize,
    page: usize,
    of: usize,
) -> ScreenBuilder {
    let builder = ScreenBuilder::new("browser-sections")
        .top_bar("Sections")
        .top_bar_action("return", "Done")
        .secondary(format!("{total} sections in this view."))
        .page_turns("sections-previous", "sections-next")
        .page_position(
            u16::try_from(page + 1).unwrap_or(u16::MAX),
            u16::try_from(of.max(1)).unwrap_or(u16::MAX),
        );
    if total == 0 {
        return builder.text("This page has no headings.");
    }
    builder.rows(entries.iter().map(|(place, level, title)| {
        (
            section_action(*place),
            title.clone(),
            format!("Level {level}"),
            Glyph::Bookmark,
        )
    }))
}

/// Only the links on the screen being read, in reading order.
// Keep the destination host visible whenever a link leaves this origin.
fn link_destination(page: &Url, target: &Url) -> String {
    if page.same_document(target) {
        if let Some(fragment) = target.fragment() {
            return format!("#{fragment}");
        }
    }
    let url = target.to_string();
    if page.origin() == target.origin() {
        if let Some(path) = url.strip_prefix(&page.origin()) {
            return path.to_owned();
        }
    }
    url
}

fn links_screen(
    loaded: &Loaded,
    entries: &[usize],
    total: usize,
    page: usize,
    of: usize,
) -> ScreenBuilder {
    let builder = ScreenBuilder::new("browser-links")
        .top_bar("Links")
        .top_bar_action("return", "Done")
        .page_turns("links-previous", "links-next")
        .page_position(
            u16::try_from(page + 1).unwrap_or(u16::MAX),
            u16::try_from(of.max(1)).unwrap_or(u16::MAX),
        );
    if total == 0 {
        return builder.text("No links on this page.");
    }
    let count = if total == 1 {
        "1 link".to_owned()
    } else {
        format!("{total} links")
    };
    let builder = builder.secondary(format!("{count} on this page."));
    builder.rows(entries.iter().filter_map(|&index| {
        let link = loaded.document.links.get(index)?;
        let label = link.text.trim();
        let target = page_address(&link.target);
        let url = target.to_string();
        let destination = link_destination(&loaded.url, &target);
        let (title, detail) = if label.is_empty() || label == url || label == destination {
            (url, String::new())
        } else {
            (label.to_owned(), destination)
        };
        Some((link_action(index), title, detail, Glyph::Globe))
    }))
}

fn fit_pages<T: Clone>(
    entries: &[T],
    metrics: &DisplayMetrics,
    screen: impl Fn(&[T]) -> ScreenBuilder,
) -> Vec<Vec<T>> {
    let mut pages = Vec::new();
    let mut rest = entries;
    while !rest.is_empty() {
        let fits = |count: usize| {
            count <= kobo_sdk::MAX_ROWS
                && kobo_web_layout::fits(&screen(&rest[..count]).build(), metrics)
        };
        let (mut good, mut bad) = (1, rest.len() + 1);
        while bad - good > 1 {
            let middle = good + (bad - good) / 2;
            if fits(middle) {
                good = middle;
            } else {
                bad = middle;
            }
        }
        pages.push(rest[..good].to_vec());
        rest = &rest[good..];
    }
    pages
}

fn links_pages(loaded: &Loaded, here: &[usize], metrics: &DisplayMetrics) -> Vec<Vec<usize>> {
    fit_pages(here, metrics, |entries| {
        links_screen(loaded, entries, here.len(), 998, 999)
    })
}

fn sections_pages(
    headings: &[(usize, u8, String)],
    metrics: &DisplayMetrics,
) -> Vec<Vec<(usize, u8, String)>> {
    fit_pages(headings, metrics, |entries| {
        sections_screen(entries, headings.len(), 998, 999)
    })
}

fn main() -> ExitCode {
    room::hold();
    kobo_text::enable_every_script();
    match kobo_sdk::run("browser", Browser::default()) {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("browser: {error}");
            ExitCode::FAILURE
        }
    }
}

#[cfg(test)]
mod tests;

/// How long a page may be, which is as long as this runtime can send one.
fn page_length(context: &Context) -> u32 {
    context.longest_answer().min(fetch::MAX_PAGE_BYTES)
}

/// What the reader is told for each way the runtime reports a failed fetch.
fn failure(error: TaskError) -> Failure {
    match error {
        TaskError::Denied => Failure::Denied,
        TaskError::NoCredential | TaskError::Unauthorized => Failure::Refused,
        TaskError::Offline => Failure::Offline,
        TaskError::Unreachable => Failure::Unreachable,
        TaskError::TooLarge => Failure::TooLarge,
        TaskError::TimedOut => Failure::TimedOut,
        TaskError::NotFound => Failure::NotFound,
        TaskError::RateLimited(seconds) => Failure::Busy {
            retry_after_seconds: seconds,
        },
    }
}

/// Cache metadata only. Remove before decoding the document and its rules.
const HTML_COPY: &[u8] = b"\0Browse html\0";
const PLAIN_COPY: &[u8] = b"\0Browse text\0";

fn saved_body(bytes: &[u8]) -> (&[u8], Kind) {
    if let Some(html) = bytes.strip_prefix(HTML_COPY) {
        return (html, Kind::Html);
    }
    match bytes.strip_prefix(PLAIN_COPY) {
        Some(text) => (text, Kind::Plain),
        None => (bytes, fetch::sniff(bytes)),
    }
}

/// Plain text, as a page: one preformatted block, so its lines stay lines.
fn plain_page(body: &[u8]) -> String {
    let text = String::from_utf8_lossy(body);
    let mut html = String::with_capacity(text.len() + 32);
    html.push_str("<!doctype html><pre>");
    for character in text.chars() {
        match character {
            '<' => html.push_str("&lt;"),
            '>' => html.push_str("&gt;"),
            '&' => html.push_str("&amp;"),
            other => html.push(other),
        }
    }
    html.push_str("</pre>");
    html
}

#[cfg(test)]
mod cookie_tests;
#[cfg(test)]
mod corpus_tests;
#[cfg(test)]
mod css_stage_tests;
#[cfg(all(test, debug_assertions))]
mod fixture_tests;
#[cfg(test)]
mod glass_tests;
#[cfg(test)]
mod image_supply_tests;
#[cfg(test)]
mod image_tests;
#[cfg(test)]
mod listening_tests;
#[cfg(test)]
mod scripted_tests;
#[cfg(test)]
mod sheet_supply_tests;
#[cfg(test)]
mod sign_in_tests;

// A single search box on a link index is still editable through More → Forms.
// Keep pages with other controls in Reader so they can be filled in directly.
fn can_start_painted(document: &Document) -> bool {
    if script_only(document) {
        return false;
    }
    let forms = forms::forms(&document.blocks);
    match forms.as_slice() {
        [] => true,
        [form] if document.links.len() >= 8 && form.method == kobo_web_document::Method::Get => {
            matches!(form.fields.as_slice(), [Field::Text { name, search, readonly: false, .. }]
                if *search || name == "q" || name == "search")
        }
        _ => false,
    }
}

fn long_article_menu(document: &Document) -> bool {
    use kobo_web_document::{Block, Inline};
    let Some(&first) = document.reader.first() else {
        return false;
    };
    // A story can open with a lead image before its headline.
    let opening = document
        .reader
        .iter()
        .map(|&i| &document.blocks[i])
        .find(|block| !matches!(block, Block::Image(_)));
    if !matches!(opening, Some(Block::Heading { level: 1 | 2, .. })) {
        return false;
    }
    // A long article can have many citations after the headline. Only
    // count links in the prefix that the reader view would skip.
    let mut prefix = document.blocks[..first].iter().collect::<Vec<_>>();
    let mut links = 0;
    while let Some(block) = prefix.pop() {
        match block {
            Block::List { items, .. } => {
                links += items.len();
                prefix.extend(items.iter().flatten());
            }
            Block::Table(table) => links += table.rows.len(),
            Block::Paragraph { content, .. } => {
                links += content
                    .iter()
                    .filter(|part| matches!(part, Inline::Link { .. }))
                    .count();
            }
            _ => {}
        }
        if links >= 36 {
            return true;
        }
    }
    false
}

/// The address of a link as the page wrote it, without the mark that leads a
/// tap back to its element.
fn page_address(target: &Url) -> Url {
    kobo_page::snapshot::unmark(&target.to_string())
        .and_then(|(_, own)| Url::parse(&own?).ok())
        .unwrap_or_else(|| target.clone())
}

/// Whether there is next to nothing to read before the page's scripts have
/// run.
fn needs_scripts(loaded: &Loaded) -> bool {
    script_only(&loaded.document) || loaded.document.visible_text().trim().chars().count() < 200
}

// A script mount surrounded only by branding and footer links can look
// like a finished page. Keep its links available while explaining the gap.
fn script_only(document: &Document) -> bool {
    use kobo_web_document::{Block, Inline, Warning};
    // An HTML redirect fallback can otherwise look like the whole result
    // page, with no indication that its navigation script was removed.
    if document.blocks.len() == 1
        && document.links.len() == 1
        && document
            .warnings
            .iter()
            .any(|w| matches!(w, Warning::ActiveContentRemoved(_)))
        && document
            .visible_text()
            .trim()
            .to_ascii_lowercase()
            .contains("if you are not redirected")
    {
        return true;
    }
    !document.links.is_empty()
        && document.blocks.len() <= 6
        && document
            .warnings
            .iter()
            .any(|w| matches!(w, Warning::ActiveContentRemoved(_)))
        && document.blocks.iter().any(|b| matches!(b, Block::Image(_)))
        && document.blocks.iter().all(|b| match b {
            Block::Image(image) => {
                image
                    .width
                    .zip(image.height)
                    .is_some_and(|(w, h)| w > h.saturating_mul(3))
                    && image.link.is_some()
            }
            Block::Paragraph { content, .. } => content.iter().all(|part| match part {
                Inline::Link { .. } => true,
                Inline::Text(text) | Inline::ColouredText { text, .. } => text.trim().is_empty(),
                _ => false,
            }),
            _ => false,
        })
}

fn is_loading_placeholder(pieces: &[Piece]) -> bool {
    let [Piece::Prose(runs)] = pieces else {
        return false;
    };
    let [run] = runs.as_slice() else {
        return false;
    };
    if run.link.is_some() || run.text.len() > 48 {
        return false;
    }
    let text = run.text.trim().trim_end_matches(['.', '…']).trim_end();
    text.eq_ignore_ascii_case("loading") || text.eq_ignore_ascii_case("please wait")
}

fn has_lead_photo(document: &Document) -> bool {
    matches!(document.blocks.first(), Some(kobo_web_document::Block::Image(image)) if image.width >= Some(480) && image.link.is_none())
}

/// Where somebody is in a document, by what it says there. Finds the place
/// again after scripts have added or removed something before it.
struct Reading {
    /// The first few pieces from the top of the page.
    words: Vec<String>,
    place: usize,
}

impl Reading {
    fn of(loaded: &Loaded) -> Self {
        let place = loaded
            .paginator
            .place_of(loaded.page)
            .unwrap_or(0)
            .saturating_sub(loaded.lead);
        let (pieces, _) = pieces(&loaded.document);
        let words = pieces.iter().skip(place).take(12);
        Self {
            words: words.map(piece_words).collect(),
            place,
        }
    }

    /// The piece of the changed document that says the same. When a tap has
    /// changed the top of the page itself, what came after it leads back.
    fn find(&self, loaded: &Loaded) -> Option<usize> {
        let now: Vec<String> = pieces(&loaded.document).0.iter().map(piece_words).collect();
        self.words
            .iter()
            .enumerate()
            .filter(|(_, words)| !words.is_empty())
            .find_map(|(after, words)| {
                now.iter()
                    .enumerate()
                    .filter(|(_, other)| *other == words)
                    .map(|(at, _)| at)
                    .min_by_key(|at| at.abs_diff(self.place + after))
                    .map(|at| at.saturating_sub(after))
            })
    }
}

fn piece_words(piece: &Piece) -> String {
    match piece {
        Piece::Heading { text, .. }
        | Piece::Quote { text, .. }
        | Piece::Preformatted(text)
        | Piece::ColouredPreformatted { text, .. }
        | Piece::Note(text) => text.clone(),
        Piece::Form { label, .. } => label.clone(),
        Piece::Buttons(buttons) => {
            let words: Vec<&str> = buttons.iter().map(|(_, label)| label.as_str()).collect();
            words.join(" ")
        }
        Piece::Prose(runs) => runs.iter().map(|run| run.text.as_str()).collect(),
        Piece::Table { .. } | Piece::Rule | Piece::Picture { .. } => String::new(),
    }
}

/// Whether the page's title stands before its main part, which then has none.
/// Opening at the main part would leave out what the page is.
fn titled_before(document: &Document, main: &str) -> bool {
    use kobo_web_document::Block;
    let mut titled = false;
    for block in &document.blocks {
        if let Block::Heading { anchor, .. } | Block::Paragraph { anchor, .. } = block {
            if anchor.as_deref() == Some(main) {
                return titled && !matches!(block, Block::Heading { level: 1, .. });
            }
        }
        titled |= matches!(block, Block::Heading { level: 1, .. });
    }
    false
}

/// Pages `document`, with the saved-copy note first when there is one.
/// Returns the paginator and how many pieces come before the document's own.
fn paginator_for(document: &Document, note: Option<&str>) -> (Paginator, usize) {
    let (mut pieces, mut anchors) = pieces(document);
    // A script shell cannot finish loading on a reader. Leave real
    // controls, short articles, image-only pages and links alone.
    if script_only(document) {
        let links = std::mem::take(&mut pieces);
        anchors.clear();
        if let Some(title) = &document.title {
            pieces.push(Piece::Heading {
                level: 1,
                text: title.clone(),
                spans: Vec::new(),
                links: Vec::new(),
            });
        }
        pieces.push(Piece::Note(
            "This page needs JavaScript. Choose More → Render with JavaScript.".into(),
        ));
        pieces.extend(links.into_iter().filter(|p| matches!(p, Piece::Prose(_))));
    } else if pieces.is_empty()
        || is_loading_placeholder(&pieces)
        || (document.blocks.is_empty() && !document.warnings.is_empty())
    {
        if let Some(title) = &document.title {
            pieces.insert(
                0,
                Piece::Heading {
                    level: 1,
                    text: title.clone(),
                    spans: Vec::new(),
                    links: Vec::new(),
                },
            );
        }
        pieces.push(Piece::Note(
            "No readable content. This page may need JavaScript. Check the More menu for rendering options.".into(),
        ));
    }
    let lead = usize::from(note.is_some());
    if let Some(note) = note {
        pieces.insert(0, Piece::Note(note.to_owned()));
        for (_, at) in &mut anchors {
            *at += 1;
        }
    }
    // Keep a long navigation menu on the preceding screen. Merely opening
    // the page containing the main anchor can leave one line of the article
    // at the bottom of a screen full of unrelated links.
    let main = document
        .main
        .as_ref()
        .and_then(|name| anchors.iter().find(|(id, _)| id == name).map(|(_, at)| *at));
    local_art::prepare_formulae(&mut pieces);
    let mut paginator = Paginator::new(pieces, anchors);
    if let Some(at) = main.filter(|&at| lead == 0 && at >= 2 && !has_lead_photo(document)) {
        paginator.break_before_place(at);
    }
    (paginator, lead)
}

/// Leave room for the host next to the selection label. The second tap
/// exposes the original URL for editing, including its scheme.
fn address_preview(entry: &InlineField) -> String {
    if entry.selection().is_some() {
        let text = entry.text();
        let visible = text.strip_prefix("https://").unwrap_or(text);
        // The narrow address slot wraps at spaces. If the following word
        // cannot fit it disappears entirely, even with the ellipsis.
        return selected_preview(visible, "Selected · ", 11);
    }
    address_with_caret(entry)
}

fn selected_preview(text: &str, label: &str, max: usize) -> String {
    let mut shown = String::from(label);
    let mut characters = text.chars();
    shown.extend(characters.by_ref().take(max));
    if characters.next().is_some() {
        shown.push('…');
    }
    shown
}

/// A compact preview of the active selection or insertion point. The field
/// on the reader draws plain text, so keep these marks out of the edit buffer.
fn address_with_caret(entry: &InlineField) -> String {
    // Keep the insertion point on screen, including when editing a long URL.
    const VISIBLE: usize = 19;
    let len = entry.text().chars().count();
    if entry.selection().is_some() {
        return selected_preview(entry.text(), "All selected · ", 19);
    }
    let cursor = entry.caret().min(len);
    let start = cursor
        .saturating_sub(VISIBLE / 2)
        .min(len.saturating_sub(VISIBLE));
    let mut shown = String::new();
    if start > 0 {
        shown.push('…');
    }
    let mut window = entry.text().chars().skip(start).take(VISIBLE);
    shown.extend(window.by_ref().take(cursor - start));
    shown.push('|');
    shown.extend(window);
    if start + VISIBLE < len {
        shown.push('…');
    }
    shown
}
