//! A page whose own scripts run on the reader.
//!
//! The reader has one slow core, and Browse is one thread that also has to
//! answer taps. So a page is given short slices of time, one after another,
//! and Browse goes back to its events in between. The page's files come through
//! the same requests as everything else Browse fetches: it asks, and is told in
//! a later slice.
//!
//! Electronic ink is why a page does not get to draw as it goes along. While it
//! loads, waits of less than a second are skipped, since nobody would see what
//! they are for, and the page is shown once it has come to rest. After that its
//! clock only moves once a second, and stops altogether when nothing has been
//! touched for a while and the page has shown nothing new either, so a page
//! left open costs no battery. One that shows its reader something new every
//! so often goes on by itself: a page that counts down, one that follows a
//! match, or a test that runs for half an hour and ends with a number.

use crate::decoder::Files;
use crate::fresh::{Fresh, Key};
use crate::glass::{self, Glass};
use crate::jar::{is_at_home, Answer, Cookies, Errand, Led, Sent};
use crate::left::Left;
use crate::left_out;
use crate::room::{self, Room, Watch};
use crate::shelved::Shelved;
use crate::sites::Sites;
use crate::sockets::{self, Lines};
use std::cell::{Cell, RefCell, RefMut};
use std::collections::{BTreeMap, VecDeque};
use std::rc::Rc;
use std::time::{Duration, Instant};

use kobo_js::date::Zone;
use kobo_page::ask::Ask;
use kobo_page::calm::Calm;
use kobo_page::control::Control;
use kobo_page::fill::Entry;
use kobo_page::live::{Frames, LivePage, Options, Status};
use kobo_page::net::{Arrival, Head, Net, Passed, Rank, Request};
use kobo_page::shell::{self, set_shell, Change, Shell};
use kobo_page::sound::{Heard, Sound};
use kobo_page::Text;
use kobo_paint::{FontBook, Scene};
use kobo_sdk::{
    Context, DisplayMetrics, Header, LogLevel, SocketId, SocketNews, Task, TaskError, TaskId,
    TaskOutcome,
};
use kobo_web_document::Url;
use std::sync::Arc;

/// How long scripts may keep Browse from its events. One that is not done by
/// then is put aside at the next place where that can be, and goes on when
/// Browse is asked again.
const SLICE: Duration = Duration::from_millis(120);
/// The longest a single script may run without a pause. A large page needs
/// many seconds for its first one on the reader, and all of its later ones
/// depend on it. Nobody has to sit that out: see [`GIVES_WAY`].
const LONGEST: Duration = Duration::from_secs(30);
/// A script that is at a place where it cannot be put aside, and has been for
/// this long, is ended when its reader touches the glass, turns a page or
/// leaves. Nothing they do reaches Browse before that place is over.
const GIVES_WAY: Duration = Duration::from_secs(1);
/// To lay out a page is given up sooner than that when somebody wants
/// something. Nothing is lost by it but the time, as it is done again.
const LAYS_ASIDE: Duration = Duration::from_millis(250);
/// So long after a key was tapped a page does nothing by itself. A reader has
/// one processor, and whoever types looks at the letters and not at the page
/// behind the keyboard.
const TYPES: Duration = Duration::from_millis(1500);
/// What somebody does to a page waits for a script that is half done, as it may
/// be putting up the very thing they tapped. After this long it has to make way.
const WAITS: Duration = Duration::from_secs(if cfg!(test) { 1 } else { 10 });
/// A page that has not come to rest by now is shown as it is.
const PATIENCE: Duration = Duration::from_secs(25);
/// A page that can be read is shown after this long, though scripts it began
/// with have yet to come.
const ENOUGH: Duration = Duration::from_secs(4);
/// After its first screen a page is left alone for this long, or until it has
/// come to rest. Its scripts change it many times over while it loads, and
/// each change shown would make the panel flash.
const HOLDS: Duration = Duration::from_secs(3);
/// A page that has settled is shown again after this even if it still waits
/// for something. Some always do.
const LATER: Duration = Duration::from_secs(15);
/// What a tap has led to by now is shown, though the page is not done.
const SOON: Duration = Duration::from_millis(1500);
/// A page with fewer lines of text than this may still be putting itself
/// together, and what it says so far is likely "Loading".
const LINES: usize = 8;
/// A page that keeps itself covered until all of it is there is uncovered so
/// long after it has been read, though a picture further down or a script that
/// watches its visitors is still to come.
const LOAD_WAITS: Duration = Duration::from_secs(3);
/// How far waits are skipped while a page loads. Without an end, a page that
/// sets the next timer in each timer would never come to rest.
const SKIPPED: Duration = Duration::from_secs(5);
/// The same after a tap, whose answer is seldom put off for longer.
const SKIPPED_AFTER_TAP: Duration = Duration::from_secs(1);
/// Time between two changes that nobody asked for, such as a ticker's. Each
/// makes the panel flash.
const UNASKED: Duration = Duration::from_secs(5);
/// So long after somebody has last done something, what may be wanted next is
/// got ready.
const QUIET: Duration = Duration::from_secs(3);
/// How long a page keeps its clock after the last tap, and after it last
/// showed something new by itself.
const AWAKE: Duration = Duration::from_secs(60);
/// Work after which a page that shows nothing new is let rest. Some keep the
/// processor to themselves for a minute more, with nothing to be seen of it.
const CALM: Duration = Duration::from_secs(4);
/// What scripts may use. Without swap an app has 256 MB in all, and the page
/// has to be laid out beside them.
const HEAP: usize = 64 * 1024 * 1024;
/// What a page may keep beside its scripts: nodes with their styles and boxes,
/// texts, files. It is counted by the piece, at what a piece costs once it is
/// laid out, and a page that is mostly not on the screen is counted at several
/// times what it takes. A benchmark that ends with some sixty thousand nodes in
/// charts nobody has opened yet came to 81 MB that way, of which the reader
/// gave 18, and lost its scripts at the old 60 MB before it could say how it
/// went. Whether there is room in truth is [`crate::room`]'s to find out, which
/// asks the reader and not a count.
const BESIDE: usize = 120 * 1024 * 1024;
/// How many screens further down a page may fetch what it would only fetch
/// when it is reached. A turned page is drawn once, and a picture that comes
/// after it makes the panel flash again.
const AHEAD: u32 = 2;
/// Requests a page may have open with one host, which is what browsers keep to
/// and servers expect. More would only wait in the runtime, where something
/// more urgent can no longer overtake them.
const WITH_ONE_HOST: usize = 6;
/// For so long the pictures further down wait for one that somebody looks at.
/// All of them share one radio, and six large ones at once made the one on the
/// screen the last to be whole. One whose server is slow does not hold them up
/// for longer.
const GOES_FIRST: Duration = Duration::from_secs(10);

/// How large one of its files may be at first, which is the most every runtime
/// can send. Whole programs come as one script today, and one that is larger
/// is asked for again where the runtime sends more.
const FILE: u32 = 4 * 1024 * 1024;

/// What sites have asked Browse to remember. The cookies and what is kept for
/// scripts are written to the reader's storage, see [`crate::jar::are_on`] and
/// [`crate::sites`]. The rest lasts until Browse is closed.
#[derive(Clone, Default)]
pub(crate) struct Kept(Rc<RefCell<Memory>>);

#[derive(Default)]
struct Memory {
    /// The page that was in front before.
    left: Option<Box<Left>>,
    cookies: Cookies,
    fresh: Fresh,
    shelved: Shelved,
    sites: Sites,
}

impl std::fmt::Debug for Kept {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Kept({:?})", self.0.borrow().cookies)
    }
}

impl Kept {
    #[cfg(test)]
    pub(crate) fn of_an_older_cobalt() -> Self {
        let kept = Self::default();
        *kept.cookies() = Cookies::of_an_older_cobalt();
        kept
    }
    pub(crate) fn cookies(&self) -> RefMut<'_, Cookies> {
        RefMut::map(self.0.borrow_mut(), |memory| &mut memory.cookies)
    }
    pub(crate) fn left(&self) -> RefMut<'_, Option<Box<Left>>> {
        RefMut::map(self.0.borrow_mut(), |memory| &mut memory.left)
    }
    pub(crate) fn sites(&self) -> RefMut<'_, Sites> {
        RefMut::map(self.0.borrow_mut(), |memory| &mut memory.sites)
    }
    fn fresh(&self) -> RefMut<'_, Fresh> {
        RefMut::map(self.0.borrow_mut(), |memory| &mut memory.fresh)
    }
    /// The files that sites have sent and their pages may use again.
    pub(crate) fn files(&self) -> RefMut<'_, Shelved> {
        RefMut::map(self.0.borrow_mut(), |memory| &mut memory.shelved)
    }
    /// An answer of the reader about one of them.
    pub(crate) fn file_came(
        &self,
        context: &mut Context,
        name: &str,
        result: &kobo_sdk::StoreResult,
    ) {
        let memory = &mut *self.0.borrow_mut();
        memory
            .shelved
            .heard(context, &mut memory.fresh, name, result);
    }
    /// Writes them down once a page sends for no more, or at once when Browse
    /// is left.
    pub(crate) fn keep_files(&self, context: &mut Context, now: bool) {
        let memory = &mut *self.0.borrow_mut();
        memory.shelved.keep(context, &mut memory.fresh, now);
    }
    /// Forgets them.
    pub(crate) fn clear_files(&self, context: &mut Context) {
        let memory = &mut *self.0.borrow_mut();
        memory.fresh.clear();
        memory.shelved.clear(context);
    }
    /// Forgets everything that a site could know its owner by.
    pub(crate) fn clear(&self, context: &mut Context) {
        drop(self.left().take());
        let memory = &mut *self.0.borrow_mut();
        if context.keeps_sites_apart() {
            // This takes away the whole place that both are kept in, also what
            // sites have left there that are not in memory now.
            context.store().forget(crate::jar::KEY);
        }
        memory.cookies.clear(context);
        // Files may have a mark in them that tells one reader from another.
        memory.fresh.clear();
        memory.shelved.clear(context);
        memory.sites.clear();
    }
}

impl Shell for Kept {
    fn sockets(&mut self) -> bool {
        true
    }
    fn sound(&mut self) -> bool {
        true
    }
    fn cookies(&mut self, url: &str) -> String {
        Kept::cookies(self).of_page(url)
    }
    fn set_cookie(&mut self, url: &str, line: &str) {
        Kept::cookies(self).set_by_page(url, line);
    }
    fn stored(&mut self, session: bool, origin: &str) -> Vec<(Text, Text)> {
        self.sites().stored(session, origin)
    }
    fn has_room(&mut self, session: bool, origin: &str, key: &Text, value: &Text) -> bool {
        self.sites().has_room(session, origin, key, value)
    }
    fn store(&mut self, session: bool, origin: &str, key: Option<&Text>, value: Option<&Text>) {
        self.sites().store(session, origin, key, value);
    }
    fn databases(&mut self, origin: &str) -> Vec<(Text, Vec<u8>)> {
        self.sites().databases(origin)
    }
    fn records(&mut self, origin: &str, database: &Text) -> Vec<(u32, Vec<u8>)> {
        self.sites().records(origin, database)
    }
    fn record(&mut self, origin: &str, database: &Text, store: u32, key: &[u8]) -> Option<Vec<u8>> {
        self.sites().record(origin, database, store, key)
    }
    fn keep(&mut self, origin: &str, database: &Text, changes: &[Change]) -> shell::Kept {
        self.sites().change(origin, database, changes)
    }
}

/// What the page and Browse hand each other: requests one way and what came
/// back the other.
#[derive(Default)]
struct Desk {
    wanted: VecDeque<(u64, Request)>,
    open: usize,
    dropped: Vec<u64>,
    came: VecDeque<(u64, Arrival)>,
    /// What happened to its requests on their way, for scripts that ask.
    ways: Vec<(u64, Passed)>,
    /// The pictures on the screen that are on their way, and since when.
    seen: Vec<(u64, Instant)>,
}

impl Desk {
    fn busy(&self) -> bool {
        self.waits() > 0
    }
    /// What is to be asked for next: first what the page cannot be read
    /// without, and its pictures last. What would only wait for its host lets
    /// others go before it.
    fn next(&mut self, has_room: impl Fn(&str) -> bool) -> Option<(u64, Request)> {
        let waits = !self.seen.is_empty();
        let wanted = self.wanted.iter().enumerate();
        let wanted = wanted.filter(|(_, (_, request))| {
            has_room(&request.url) && !(waits && request.rank == Rank::Picture)
        });
        let (at, _) = wanted.min_by_key(|(at, (_, request))| (request.rank, *at))?;
        let next = self.wanted.remove(at)?;
        if next.1.rank == Rank::Seen {
            self.seen.push((next.0, Instant::now()));
        }
        Some(next)
    }
    /// How many things the page waits for.
    fn waits(&self) -> usize {
        self.open + self.wanted.len() + self.came.len()
    }
}

/// The host of an address, to count what is open with it.
fn host(url: &str) -> &str {
    let rest = url.split_once("://").map_or(url, |(_, rest)| rest);
    rest.split(['/', '?', '#']).next().unwrap_or(rest)
}

struct Counter(Rc<RefCell<Desk>>);

impl Net for Counter {
    fn start(&mut self, id: u64, request: Request) {
        self.0.borrow_mut().wanted.push_back((id, request));
    }
    fn cancel(&mut self, id: u64) {
        let mut desk = self.0.borrow_mut();
        desk.wanted.retain(|w| w.0 != id);
        desk.came.retain(|c| c.0 != id);
        desk.ways.retain(|w| w.0 != id);
        desk.dropped.push(id);
    }
    fn hurry(&mut self, id: u64, rank: Rank) {
        let mut desk = self.0.borrow_mut();
        if let Some((_, request)) = desk.wanted.iter_mut().find(|w| w.0 == id) {
            request.rank = rank;
        } else if rank == Rank::Seen {
            // It is on its way by now, and the others make room for it.
            desk.seen.push((id, Instant::now()));
        }
    }
    fn poll(&mut self, _: Duration) -> Option<(u64, Arrival)> {
        self.0.borrow_mut().came.pop_front()
    }
    fn passed(&mut self) -> Vec<(u64, Passed)> {
        std::mem::take(&mut self.0.borrow_mut().ways)
    }
    fn busy(&self) -> bool {
        self.0.borrow().busy()
    }
}

/// What the page has asked for and Cobalt is getting.
struct Asked {
    /// The page's name for it.
    id: u64,
    /// Where it goes now.
    url: String,
    /// It is for a style sheet.
    sheet: bool,
    way: Way,
    /// Whether an answer of more than [`FILE`] has been asked for.
    long: bool,
}

/// What a slice of time led to.
#[derive(PartialEq, Eq)]
pub(crate) enum News {
    /// Nothing to show.
    Nothing,
    /// The page has come to rest and looks different: this is it now.
    Page(String),
    /// It says what it said, and looks different: pictures have come.
    Look,
    /// The page wants to leave for another address.
    Go(Url),
    /// A tap that actually followed the link under the finger.
    Link {
        url: Url,
        scripted: bool,
    },
    /// The same, sending a form of this type with it.
    Post(Url, String, Arc<Vec<u8>>),
    Reload,
    /// Steps through the history, back when less than zero.
    Travel(i32),
}
// A form may have a password in it, and whoever writes down what went wrong
// need not have it.
impl std::fmt::Debug for News {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Nothing => f.write_str("Nothing"),
            Self::Page(page) => write!(f, "Page({} bytes)", page.len()),
            Self::Look => f.write_str("Look"),
            Self::Go(url) | Self::Link { url, .. } => write!(f, "Go({url})"),
            Self::Post(url, _, body) => write!(f, "Post({url}, {} bytes)", body.len()),
            Self::Reload => f.write_str("Reload"),
            Self::Travel(steps) => write!(f, "Travel({steps})"),
        }
    }
}

#[expect(
    clippy::struct_excessive_bools,
    reason = "each is a question of its own about a page on its way"
)]
pub(crate) struct Scripted {
    pub(crate) url: Url,
    live: LivePage,
    room: Watch,
    /// The document as it came, until there is time to read it.
    unread: Option<Vec<u8>>,
    desk: Rc<RefCell<Desk>>,
    asked: BTreeMap<TaskId, Asked>,
    /// Requests that their servers have sent on to another address.
    sent_on: VecDeque<(u64, bool, Errand)>,
    /// What has turned out to be longer than an ordinary answer.
    long: Vec<u64>,
    kept: Kept,
    /// The site that wants it to be left for another page: its own, or that of
    /// a frame in it.
    leaves: String,
    /// What the next page may hear of this one.
    referrer: Option<String>,
    /// It leads on by itself, and is not worth going back to.
    led_on: bool,
    wishes: Wishes,
    /// Sheets that have come and have yet to be kept for reading offline.
    sheets: Vec<(String, Vec<u8>)>,
    /// This is a kept copy, whose sheets may have to come off the shelf too.
    from_shelf: bool,
    /// Whether advertising and tracking are left out, as the owner has it now.
    blocks: Rc<Cell<bool>>,
    /// Its sheets that the network did not bring: the request and the address.
    missed: Vec<(u64, String)>,
    nap: Option<TaskId>,
    /// Every place for a task was taken when it wanted one. It goes on with
    /// the next answer, whoever that is for.
    crowded: bool,
    /// It is one of a second, and not only a moment for others.
    naps_long: bool,
    /// It was ended early, and the page goes on as soon as that is confirmed.
    woken: bool,
    /// When the page arrived or was last tapped.
    touched: Instant,
    /// The owner has touched something of the page, and neither a file nor
    /// another page has come of it yet. Turning a page is no such touch.
    is_tapped: bool,
    /// Whether the page leaves because of one.
    leaves_for_tap: bool,
    /// When what it looks like was last found to be new.
    showed_new: Instant,
    /// When a key was last tapped on a keyboard that is open over the page.
    typed: Option<Instant>,
    /// The page wanted to do something while somebody was typing.
    held_up: bool,
    /// It has not come to rest since then.
    settling: bool,
    /// It was shown before it came to rest, which happens once each time.
    early: bool,
    /// Only what could be shown of it first has been shown.
    held: bool,
    /// How long it is left alone then before it is shown again.
    pause: Duration,
    /// Its first screen is there and has yet to be shown.
    owes_first: bool,
    /// A screen of it took too long to paint. Its text is shown from then on,
    /// or every change that a script makes would cost that time again.
    pub(crate) too_heavy: bool,
    /// What it looked like when it was found ready to be shown.
    ready: Option<Rc<Scene>>,
    /// The state of the document that was found to say too little.
    tried: u64,
    /// When the page's scripts were last given the word.
    began: Rc<Cell<Instant>>,
    /// Since when something that somebody did waits for a script.
    waits: Option<Instant>,
    /// How far down its scripts have scrolled it, until the glass follows.
    goes_to: Option<i32>,
    /// How far ahead its clock may run meanwhile.
    may_skip: Duration,
    handed_over: Instant,
    laid_out_in: Duration,
    /// The state of the document that was last handed over.
    shown: u64,
    calm: Calm,
    /// It has shown nothing new for long. It gets a moment each second, until
    /// somebody does something or an answer comes.
    dozes: bool,
    /// How far down the glass is.
    top: f32,
    /// What it wants of its sound.
    sounds: Vec<Sound>,
    lines: Lines,
    /// What it wants of the connections it keeps open, and has yet to be done.
    says: Vec<kobo_page::ask::Socket>,
}

/// Whether the owner has done something that Browse has yet to hear of.
fn owner_is_waiting() -> bool {
    kobo_sdk::owner_is_waiting()
}

/// Whether there is any point in running a page: it has scripts.
pub(crate) fn wanted(bytes: &[u8]) -> bool {
    bytes.windows(7).any(|w| w.eq_ignore_ascii_case(b"<script"))
}

/// What a page wants of Browse that is not another page.
#[derive(Default)]
pub(crate) struct Wishes {
    /// The control whose list or calendar it wants to have shown.
    pub(crate) wants: Option<u32>,
    /// The field that holds something that will not do.
    pub(crate) wrong: Option<u32>,
    /// A text that is to be pasted elsewhere.
    pub(crate) copied: Option<String>,
    /// A file that is to be kept, while the page stays.
    pub(crate) keep: Option<Keep>,
}

/// A file a page wants kept rather than shown, under the name it gives it,
/// which may be none.
pub(crate) enum Keep {
    /// One the page made itself: all of it, and what the page says it is.
    Made(String, Option<String>, Arc<Vec<u8>>),
    /// One that is somewhere else.
    At(Url, String),
}

impl Scripted {
    pub(crate) fn location_site(&self) -> Option<String> {
        let origin = self.url.origin();
        (!self.from_shelf && origin.starts_with("https://")).then_some(origin)
    }

    pub(crate) fn share_location(&mut self, site: &str, value: &str) -> bool {
        self.location_site().as_deref() == Some(site) && self.live.share_location(site, value)
    }

    #[expect(clippy::too_many_arguments, reason = "all that a page is made of")]
    pub(crate) fn new(
        url: &Url,
        bytes: &[u8],
        metrics: &DisplayMetrics,
        zoom: u16,
        color: bool,
        kept: Kept,
        blocks: Rc<Cell<bool>>,
        said: crate::rules::Rules,
        scripting: bool,
    ) -> Self {
        let size = glass::size(metrics, zoom);
        let encoding = crate::rules::encoding(&said);
        let desk = Rc::new(RefCell::new(Desk::default()));
        let began = Rc::new(Cell::new(Instant::now()));
        let since = Rc::clone(&began);
        let options = Options {
            // As much of a page to an inch on every panel.
            width: size.map_or(536, |s| s.0),
            height: size.map_or(724, |s| s.1),
            scale: glass::dots(metrics, zoom),
            // The panel has sixteen greys. Pictures take a quarter of the room
            // when they are kept in greys only.
            grey: if color { 0 } else { 4 },
            heap: HEAP,
            beside: BESIDE,
            patience: LONGEST,
            slice: Some(SLICE),
            pulse: Some(Rc::new(move || {
                (since.get().elapsed() > GIVES_WAY && owner_is_waiting()) || room::is_tight()
            })),
            scripting,
            // A page made for a desk is shown whole, as phones do it.
            small_screen: true,
            // Browse draws it with the letters that are typed. The page has
            // them only once the keys are gone, and its own would stand still.
            carets: false,
            fits_formulas: true,
            zone: Rc::new(Zone::system()),
            zone_data: |name| std::fs::read(format!("/usr/share/zoneinfo/{name}")).ok(),
            ahead: AHEAD,
            early: true,
            load_waits: Some(LOAD_WAITS),
            // The patterns that Books breaks its lines with.
            hyphens: Some(Rc::new(|language, word| {
                kobo_ui::Hyphenation::of_language(language)
                    .map_or_else(Vec::new, |spelling| spelling.breaks_on_a_page(word))
            })),
            // One for each page, as pages bring faces along.
            book: Some(Rc::new(FontBook::new())),
            headers: said,
            user_agent: crate::agent::of(&url.to_string()).into(),
            popups: true,
            shows_windows: true,
            // Charts, posts and questions about cookies come from other sites.
            // Advertisements are left out like all of theirs.
            frames: Frames::Seen,
            closes_ads: blocks.get(),
            ..Options::default()
        };
        let mut live = LivePage::new(
            &url.to_string(),
            options,
            Box::new(Counter(Rc::clone(&desk))),
        );
        set_shell(&mut live.vm, Box::new(kept.clone()));
        live.set_decoder(Box::new(Files));
        if let Some(named) = encoding {
            live.set_type(&named);
        }
        let now = Instant::now();
        Self {
            url: url.clone(),
            live,
            room: Watch::default(),
            unread: Some(bytes.to_vec()),
            desk,
            asked: BTreeMap::new(),
            sent_on: VecDeque::new(),
            long: Vec::new(),
            kept,
            leaves: String::new(),
            referrer: None,
            led_on: false,
            wishes: Wishes::default(),
            sheets: Vec::new(),
            from_shelf: false,
            blocks,
            missed: Vec::new(),
            nap: None,
            crowded: false,
            naps_long: false,
            woken: false,
            touched: now,
            is_tapped: false,
            leaves_for_tap: false,
            showed_new: now,
            typed: None,
            held_up: false,
            settling: true,
            early: false,
            held: false,
            pause: HOLDS,
            owes_first: false,
            too_heavy: false,
            ready: None,
            tried: 0,
            began,
            waits: None,
            goes_to: None,
            may_skip: SKIPPED,
            handed_over: now,
            laid_out_in: Duration::ZERO,
            shown: 0,
            calm: Calm::default(),
            dozes: false,
            top: 0.0,
            sounds: Vec::new(),
            lines: Lines::default(),
            says: Vec::new(),
        }
    }

    /// Makes this a kept copy, which says so at its top.
    pub(crate) fn say_it_is_kept(&mut self, note: &str) {
        self.from_shelf = true;
        if let Some(bytes) = &mut self.unread {
            let at = where_to_say(bytes);
            bytes.splice(at..at, banner(note).into_bytes());
        }
    }

    /// The sheets that have come since this was last asked.
    pub(crate) fn sheets(&mut self) -> Vec<(String, Vec<u8>)> {
        std::mem::take(&mut self.sheets)
    }

    /// The addresses of sheets that have to come off the shelf.
    pub(crate) fn missed(&self) -> Vec<String> {
        self.missed.iter().map(|(_, url)| url.clone()).collect()
    }

    /// Gives the page a sheet from the shelf, or tells it that there is none.
    pub(crate) fn off_shelf(
        &mut self,
        context: &mut Context,
        url: &str,
        bytes: Option<Vec<u8>>,
    ) -> News {
        let origin = self.url.origin();
        let outcome = bytes.map_or(
            TaskOutcome::Failed(TaskError::NotFound),
            TaskOutcome::Completed,
        );
        let (mine, others) = std::mem::take(&mut self.missed)
            .into_iter()
            .partition(|(_, missed)| missed == url);
        self.missed = others;
        for (id, url) in mine {
            let mut desk = self.desk.borrow_mut();
            desk.open -= 1;
            for arrival in arrivals(&origin, &url, true, outcome.clone()) {
                desk.came.push_back((id, arrival));
            }
        }
        self.work_behind(context)
    }

    /// Starts the page as soon as what is on the glass now has been drawn.
    pub(crate) fn begin(&mut self, context: &mut Context) {
        self.sleep(context, Status::Busy);
    }

    /// Has the page make do with less when there is little memory left.
    fn see_to_room(&mut self) {
        let mut room = self.room.look();
        if room == Room::Little {
            // In the order of what is missed least.
            drop(self.kept.left().take());
            self.kept.fresh().give_back();
            self.live.give_back();
            room = self.room.look();
        }
        if room == Room::None {
            self.live.stop_for_memory();
        }
    }

    /// A key was tapped on a keyboard over the page, or that was just opened.
    pub(crate) fn hears_a_key(&mut self) {
        self.typed = Some(Instant::now());
    }
    /// The keyboard is gone, and the page goes on with what it held back.
    pub(crate) fn no_more_keys(&mut self, context: &mut Context) {
        self.typed = None;
        if std::mem::take(&mut self.held_up) {
            self.nap_for(context, 0);
        }
    }
    /// Gives the page time for what it does by itself, unless somebody is
    /// typing just now.
    fn work_behind(&mut self, context: &mut Context) -> News {
        if self.typed.is_some_and(|at| at.elapsed() < TYPES) {
            self.held_up = true;
            self.nap_for(context, 1);
            return News::Nothing;
        }
        self.held_up = false;
        self.work(context)
    }

    /// Gives the page a slice of time.
    #[expect(
        clippy::too_many_lines,
        reason = "what is asked for one after the other each time"
    )]
    fn work(&mut self, context: &mut Context) -> News {
        let start = Instant::now();
        self.began.set(start);
        self.crowded = false;
        if self.dozes && !self.desk.borrow().came.is_empty() {
            // Most are only told that they have been counted.
            self.dozes = false;
            self.calm.ease(CALM / 2);
        }
        if let Some(bytes) = self.unread.take() {
            // Reading it runs the first scripts already.
            self.see_to_room();
            self.live.read_bytes(&bytes);
            self.live.end();
        }
        let mut status = Status::Busy;
        let mut first = false;
        let mut looked = false;
        let mut looks = false;
        while start.elapsed() < SLICE {
            self.began.set(Instant::now());
            if !self.live.is_aside() {
                self.waits = None;
            } else if self.waits.is_some_and(|since| since.elapsed() > WAITS) {
                self.live.end_aside();
                self.waits = None;
            }
            self.see_to_room();
            status = self.live.step(Duration::ZERO);
            if self.typed.is_some() && owner_is_waiting() {
                break;
            }
            // The rest of a long page takes many seconds more to be read.
            if self.shown == 0 {
                self.owes_first |= self
                    .unless_wanted(LivePage::first_screen)
                    .unwrap_or_default();
                if self.owes_first {
                    first = true;
                    break;
                }
            }
            if self.has_filled_a_hole() {
                looks = true;
                break;
            }
            match status {
                Status::Busy => {}
                // Being asked may have let scripts go on that had waited for
                // the first screen, so the page is not at rest yet.
                _ if self.shown == 0 && !looked => {
                    looked = true;
                    status = Status::Busy;
                }
                Status::Until(at) if self.settling && self.skip(at) => {}
                _ => break,
            }
        }
        self.send(context);
        // What Browse refuses it answers itself, so no answer from outside
        // will wake the page for it. A page at rest that asks for such things
        // over and over is not let run at full speed.
        let mut answers = !self.desk.borrow().came.is_empty();
        self.log(context);
        let leaves = self.wants_to_leave();
        answers |= self.speak(context);
        if answers && !matches!(status, Status::Stopped) {
            status = if self.settling {
                Status::Busy
            } else {
                Status::Until(Instant::now())
            };
        }
        if let Some(news) = leaves {
            return news;
        }
        // Text can be read while its pictures are still on their way.
        let pictures = self.live.pictures().1;
        let rests = match status {
            Status::Busy => false,
            Status::Waiting | Status::Until(_) => self.desk.borrow().waits() <= pictures,
            Status::Idle | Status::Stopped => true,
        };
        let falls_asleep = self.falls_asleep(start.elapsed(), pictures);
        let due = if falls_asleep {
            true
        } else if self.settling {
            rests || self.touched.elapsed() > Self::patience()
        } else {
            let since = self.handed_over.elapsed();
            (rests && since > UNASKED)
                || (status != Status::Busy && since > LATER && self.has_changed())
        };
        let goes_on = !due && !first && self.held && self.may_go_on(status);
        let looks = looks && !due && !goes_on;
        if !falls_asleep && (due || first || goes_on || looks) && !self.is_laid_out() {
            // Somebody wants something, and this can be done after that.
            self.sleep(context, Status::Busy);
            return News::Nothing;
        }
        let news = if due {
            self.settling = false;
            self.held = false;
            self.hand_over()
        } else if first {
            self.owes_first = false;
            self.early = true;
            self.held = true;
            self.pause = HOLDS;
            self.hand_over()
        } else if goes_on {
            // What its scripts make of it may come long before the last answer
            // does. A page that takes long to lay out is asked less often.
            self.pause = UNASKED.max(self.laid_out_in * 8);
            self.hand_over()
        } else if looks {
            // The page may have more to do. What it says is handed over when
            // it has come to rest.
            self.handed_over = Instant::now();
            News::Look
        } else if self.settling && !self.early && status != Status::Busy && self.can_be_read() {
            self.early = true;
            self.hand_over()
        } else {
            News::Nothing
        };
        // What is about to be shown is looked at now. A page that an answer
        // has woken long after its minute, and that shows something new for
        // it, has its clock again from here on. Its owner paints it only
        // after this, when whether to wake it once more is long decided, and
        // a timer it has just begun would never come round.
        if !matches!(news, News::Nothing) {
            if let Some(scene) = self.ready.clone() {
                self.saw(&scene);
            }
        }
        // What has come too soon after the page was last shown is shown when
        // its time has come, though nothing else may happen until then. The
        // clock of a page that nobody has touched for long stays still.
        let is_owed = matches!(news, News::Nothing)
            && !self.settling
            && status != Status::Busy
            && (self.live.pictures().0 || self.is_awake())
            && self.has_changed();
        if is_owed {
            let left = UNASKED.saturating_sub(self.handed_over.elapsed());
            self.nap_for(context, u32::try_from(left.as_secs()).unwrap_or(0) + 1);
        } else if self.dozes && status == Status::Busy {
            self.sleep(context, Status::Until(Instant::now()));
        } else {
            self.sleep(context, status);
        }
        news
    }

    /// What the page asked of Browse, of which leaving is the most: nothing
    /// the page still does matters after that.
    fn wants_to_leave(&mut self) -> Option<News> {
        let mut leaves = None;
        let mut place = false;
        for ask in self.live.asks() {
            match ask {
                // Kept, not gone to: the page stays, and nothing of what it
                // still does is lost. What a page has made is nowhere to go to.
                Ask::Go(to) if to.download.is_some() || to.is_made_here() => self.keep(to),
                Ask::Go(to) => {
                    let Ok(url) = Url::parse(&to.url) else {
                        continue;
                    };
                    let url = url.upgraded();
                    // A page that nobody has touched was not what the reader
                    // went to see if it leads on. Back to it would only lead
                    // forward again.
                    let page = self.live.page();
                    self.led_on = to.replace || !kobo_page::ui::activation(page).0;
                    self.leaves = to.request().from;
                    self.referrer = self.live.referrer(&to);
                    self.leaves_for_tap = to.by_reader && std::mem::take(&mut self.is_tapped);
                    if to.method == "POST" {
                        let kind = to.content_type.unwrap_or_default();
                        leaves = Some(News::Post(url, kind, to.body));
                    } else {
                        leaves = Some(News::Go(url));
                    }
                }
                Ask::Reload => leaves = Some(News::Reload),
                Ask::Travel(steps) => leaves = Some(News::Travel(steps)),
                Ask::Address(to) => {
                    if let Ok(to) = Url::parse(&to) {
                        self.url = to;
                    }
                }
                Ask::Show(_) => place = true,
                Ask::Scroll(_, y) => self.goes_to = Some(y),
                Ask::Picker(node) => self.wishes.wants = Some(node.raw()),
                Ask::Correct(node) => self.wishes.wrong = Some(node.raw()),
                Ask::Copy(text) => self.wishes.copied = Some(text),
                Ask::Sound(sound) => self.sounds.push(sound),
                Ask::Socket(what) => self.says.push(what),
                _ => {}
            }
        }
        // To a place in this page, which Browse has to turn to.
        let turns = place && self.url.fragment().is_some();
        leaves.or_else(|| turns.then(|| News::Go(self.url.clone())))
    }

    /// Does what the page wants of the connections it keeps open. True when it
    /// has been told of one that Browse has refused.
    fn speak(&mut self, context: &mut Context) -> bool {
        let mut answers = false;
        for what in std::mem::take(&mut self.says) {
            let is_allowed = |url: &str| {
                let to = Url::parse(url);
                to.is_ok_and(|to| !(self.blocks.get() && left_out::is_left_out(&self.url, &to)))
            };
            let mut cookies = self.kept.cookies();
            let news = self.lines.want(context, &mut cookies, what, is_allowed);
            drop(cookies);
            if let Some((id, news)) = news {
                self.tell_of_line(id, news);
                answers = true;
            }
        }
        answers
    }
    fn tell_of_line(&mut self, id: u32, news: kobo_page::sockets::News) {
        // Not into the middle of a script that is half done.
        self.live.later(move |page| {
            page.act(|vm| {
                kobo_page::sockets::tell(vm, id, news);
                Ok(())
            });
        });
    }
    /// Hands the page the news about one of those connections. `None` when it
    /// is another page's.
    pub(crate) fn on_socket(
        &mut self,
        context: &mut Context,
        socket: SocketId,
        news: SocketNews,
    ) -> Option<News> {
        let told = self.lines.heard(&mut self.kept.cookies(), socket, news);
        let (id, news) = told?;
        self.tell_of_line(id, news);
        Some(self.work_behind(context))
    }

    /// The site behind the last [`News::Go`] or [`News::Post`].
    pub(crate) fn leaves(&self) -> &str {
        &self.leaves
    }

    /// Whether the page behind the last [`News::Go`] or [`News::Post`] gives
    /// up its place in the history.
    pub(crate) fn only_led_on(&self) -> bool {
        self.led_on
    }

    /// Whether it leaves because its owner has just touched something, and not
    /// by itself. What comes may be a file then, and is kept.
    pub(crate) fn leaves_for_tap(&self) -> bool {
        self.leaves_for_tap
    }
    /// What the page that it leads to may hear of this one.
    pub(crate) fn referrer(&mut self) -> Option<String> {
        self.referrer.take()
    }

    /// The address and title of the window that the page has opened over
    /// itself.
    pub(crate) fn window(&mut self) -> Option<(String, String)> {
        self.live.window()
    }
    /// Closes that window. The page hears of it as it goes on.
    pub(crate) fn close_window(&mut self, context: &mut Context) {
        self.began.set(Instant::now());
        self.live.close_window();
        self.stir();
        self.sleep(context, Status::Busy);
    }

    /// Goes back or forward within the page, where its scripts have made steps
    /// of their own. False when there are none that way, and while a script of
    /// it is only half done: whoever goes back then wants to get out, and not
    /// to wait for what that script makes of it.
    pub(crate) fn travel(&mut self, context: &mut Context, by: i32) -> bool {
        self.began.set(Instant::now());
        if self.live.is_aside() {
            return false;
        }
        if self.live.act(|vm| kobo_page::location::travel(vm, by)) != Some(0) {
            return false;
        }
        self.stir();
        self.sleep(context, Status::Busy);
        true
    }

    /// Passes what the page wrote to its console on to the app's log, a little
    /// at a time: some pages write there without end. Only while Browse is
    /// being worked on, as a page may write anything there, also what it knows
    /// about who is signed in, and a log can end up on the card.
    fn log(&mut self, context: &mut Context) {
        let written = std::mem::take(&mut self.live.page().console);
        if !cfg!(debug_assertions) {
            return;
        }
        for line in written.into_iter().take(20) {
            let line: String = line.chars().take(300).collect();
            context.log(LogLevel::Debug, format!("page: {line}"));
        }
    }

    /// Moves the page's clock to its next timer instead of waiting.
    fn skip(&mut self, to: Instant) -> bool {
        if self.desk.borrow().busy() {
            return false;
        }
        let tasks = &mut self.live.page().tasks;
        let ahead = tasks.ahead() + to.saturating_duration_since(tasks.now());
        if ahead > self.may_skip {
            return false;
        }
        tasks.skip_to(to);
        true
    }

    /// Whether it is let rest, though it has something to do.
    #[cfg(test)]
    pub(crate) fn dozes(&self) -> bool {
        self.dozes
    }

    /// Asks to be called again when there will be something to do.
    fn sleep(&mut self, context: &mut Context, status: Status) {
        let seconds = match status {
            Status::Busy => 0,
            Status::Until(_) if self.is_awake() => 1,
            // It is shown after a while even if an answer never comes.
            _ if self.settling || self.held => 1,
            // What arrives from the network wakes the page by itself.
            _ => return,
        };
        self.nap_for(context, seconds);
    }
    fn nap_for(&mut self, context: &mut Context, seconds: u32) {
        if let Some(nap) = self.nap {
            // Whoever has just tapped does not wait for a long nap to end. It
            // keeps its place among the tasks until the runtime says that it
            // is over, and only then is there room for another.
            if seconds == 0 && self.naps_long {
                context.cancel(nap);
                self.naps_long = false;
                self.woken = true;
            }
            return;
        }
        self.naps_long = seconds > 0;
        self.nap = context.spawn(Task::Sleep { seconds });
        self.crowded |= self.nap.is_none();
    }

    /// Goes on if it had found every place for a task taken. Something that
    /// was not for this page, such as the end of a request it had given up,
    /// may have been the last answer to come.
    pub(crate) fn take_place(&mut self, context: &mut Context) -> News {
        if self.crowded {
            self.work_behind(context)
        } else {
            News::Nothing
        }
    }

    /// Whether there is enough to show before the page has come to rest.
    /// Often what it still waits for only counts its visitors.
    fn can_be_read(&mut self) -> bool {
        let since = self.touched.elapsed();
        if self.shown != 0 {
            return since > SOON && self.live.page().dom.version != self.shown;
        }
        let loading = self.live.loading();
        if !loading.read || loading.sheets > 0 || (loading.scripts > 0 && since < ENOUGH) {
            return false;
        }
        // Laying it out takes a while, so it is done again only for a change.
        let version = self.live.page().dom.version;
        if self.tried == version {
            return false;
        }
        if !self.is_laid_out() {
            return false;
        }
        self.tried = version;
        self.ready = self.ready.take().filter(|s| s.whole.len() >= LINES);
        self.ready.is_some()
    }

    /// Does something that may take the page long, but gives it up when its
    /// owner wants something meanwhile. `None` if so.
    fn unless_wanted<R>(&mut self, what: impl FnOnce(&mut LivePage) -> R) -> Option<R> {
        let since = Instant::now();
        let over = move || {
            #[cfg(test)]
            if let Some(left) = tests::BREAKS_OFF.get().checked_sub(1) {
                tests::BREAKS_OFF.set(left);
                return true;
            }
            since.elapsed() > LAYS_ASIDE && owner_is_waiting()
        };
        self.live.unless(Rc::new(over), what)
    }

    /// Whether the page is no longer as it was last shown.
    fn has_changed(&mut self) -> bool {
        self.live.page().dom.version != self.shown
            || self.live.pictures().0
            || self.goes_to.is_some()
    }

    /// Whether the page has just come to where it may rest, after a step that
    /// took so long.
    fn falls_asleep(&mut self, took: Duration, pictures: usize) -> bool {
        if self.shown == 0 {
            return false;
        }
        let waits = self.desk.borrow().waits() > pictures;
        self.calm.add(&mut self.live, took, waits);
        #[cfg(not(test))]
        let calm = CALM;
        #[cfg(test)]
        let calm = tests::CALM_AFTER.get().unwrap_or(CALM);
        // To look at a large page takes long too.
        let least = calm.max(self.laid_out_in * 2);
        if self.dozes || self.live.is_aside() || self.calm.worked() < least {
            return false;
        }
        if !self.is_laid_out() {
            return false;
        }
        if let Some(scene) = self.ready.clone() {
            self.saw(&scene);
        }
        self.dozes = !self.calm.worked().is_zero();
        self.dozes
    }
    /// This is what the page looks like now.
    fn saw(&mut self, scene: &Scene) {
        let height = self.live.page().options.height;
        if self.calm.saw(scene, self.top, height) {
            self.showed_new = Instant::now();
        }
    }

    /// How long a page that waits for an answer is kept back before it is
    /// shown as far as it has come.
    fn patience() -> Duration {
        #[cfg(test)]
        if let Some(patience) = tests::PATIENT_FOR.get() {
            return patience;
        }
        PATIENCE
    }

    /// Whether the page's clock still moves. Somebody has touched it not long
    /// ago, or it has shown something new by itself since: a page that gets
    /// on with what its reader came for is not stopped because they only
    /// watch. What a page does that nobody can see keeps it awake no longer
    /// than it did, and that is most of what pages do when left alone.
    fn is_awake(&self) -> bool {
        #[cfg(not(test))]
        let awake = AWAKE;
        #[cfg(test)]
        let awake = tests::AWAKE_FOR.get().unwrap_or(AWAKE);
        self.touched.elapsed() < awake || self.showed_new.elapsed() < awake
    }

    /// Whether the pictures of the screen in front are there while there is
    /// still a hole where they go. A page can be busy for long, and nothing it
    /// does changes them. They are shown together, as each time makes the panel
    /// flash, and after a while without those that are late. While a script is
    /// half done the page is no sight for anybody.
    fn has_filled_a_hole(&mut self) -> bool {
        let since = self.handed_over.elapsed();
        self.shown != 0
            && since > SOON.max(self.laid_out_in * 4)
            && !self.live.is_aside()
            && self.live.pictures().0
            && self.live.can_fill_the_screen(since <= UNASKED)
    }

    /// Whether one of its scripts is half done.
    #[cfg(test)]
    pub(crate) fn is_at_it(&mut self) -> bool {
        self.live.is_aside()
    }

    #[cfg(test)]
    pub(crate) fn is_at_rest(&self) -> bool {
        !self.settling
    }

    /// As if the page had been shown a while ago, and the last key been tapped.
    #[cfg(test)]
    pub(crate) fn let_time_pass(&mut self) {
        self.typed = self.typed.and_then(|at| at.checked_sub(TYPES));
        self.handed_over -= UNASKED * 2;
    }

    /// Gets what is to be painted ready, if that has changed. False when its
    /// owner wanted something before it was done.
    fn is_laid_out(&mut self) -> bool {
        if !self.has_changed() {
            return true;
        }
        let start = Instant::now();
        let scene = self.unless_wanted(LivePage::scene);
        self.laid_out_in = start.elapsed();
        let done = scene.is_some();
        self.ready = scene.flatten();
        done
    }

    /// Whether a page of which the first screen is shown is to be shown again
    /// before it has come to rest: it has been read to its end since then, and
    /// its reader wants to go on or has had some time with it.
    fn may_go_on(&mut self, status: Status) -> bool {
        let is_new = self.live.page().dom.version != self.shown;
        let has_had_time = status != Status::Busy && self.handed_over.elapsed() > self.pause;
        self.live.loading().read
            && ((self.goes_to.is_some() && is_new) || (has_had_time && self.has_changed()))
    }

    /// Its reader is at the end of what there is to see of it so far, and will
    /// be taken further once there is more. False when there will not be.
    pub(crate) fn go_on(&mut self, from: f32) -> bool {
        if self.held {
            #[expect(clippy::cast_possible_truncation, reason = "no page is that long")]
            let from = from as i32;
            self.goes_to = Some(from);
        }
        self.held
    }

    fn hand_over(&mut self) -> News {
        let version = self.live.page().dom.version;
        if version == self.shown {
            // Laying it out has taken the news about its pictures already.
            if self.ready.is_some() || self.live.pictures().0 || self.goes_to.is_some() {
                self.handed_over = Instant::now();
                return News::Look;
            }
            return News::Nothing;
        }
        self.handed_over = Instant::now();
        self.shown = version;
        News::Page(self.live.snapshot())
    }

    /// Sends what the page has asked for, as far as there is room.
    #[expect(
        clippy::too_many_lines,
        reason = "one kind of request after the other, all with the same room"
    )]
    fn send(&mut self, context: &mut Context) {
        let dropped = std::mem::take(&mut self.desk.borrow_mut().dropped);
        for id in dropped {
            if let Some(at) = self.sent_on.iter().position(|s| s.0 == id) {
                self.sent_on.remove(at);
                self.desk.borrow_mut().open -= 1;
            }
            let mut asked = self.asked.iter();
            if let Some(task) = asked.find_map(|(task, a)| (a.id == id).then_some(*task)) {
                self.asked.remove(&task);
                self.desk.borrow_mut().open -= 1;
                context.cancel(task);
            }
        }
        let (asked, sent_on) = (&self.asked, &self.sent_on);
        self.desk.borrow_mut().seen.retain(|(id, since)| {
            since.elapsed() < GOES_FIRST
                && (asked.values().any(|a| a.id == *id) || sent_on.iter().any(|s| s.0 == *id))
        });
        let most = context.longest_answer();
        // One place is left for Browse itself.
        while self.asked.len() + 1 < context.tasks_at_once() {
            let open = &self.asked;
            let has_room = |url: &str| {
                let there = open.values().filter(|a| host(&a.url) == host(url));
                there.count() < WITH_ONE_HOST
            };
            let sent_on = self.sent_on.iter().position(|s| has_room(&s.2.url()));
            let sent_on = sent_on.and_then(|at| self.sent_on.remove(at));
            let (id, sheet, mut way) = if let Some((id, sheet, errand)) = sent_on {
                self.desk.borrow_mut().open -= 1;
                (id, sheet, Way::With(Box::new(errand)))
            } else {
                let Some((id, request)) = self.desk.borrow_mut().next(has_room) else {
                    return;
                };
                let sheet = is_for_a_sheet(&request);
                let cookies = self.kept.cookies();
                let way = if cookies.are_sent() {
                    let Some(errand) = Errand::new(&cookies, request) else {
                        drop(cookies);
                        self.refuse(id);
                        continue;
                    };
                    Way::With(Box::new(errand))
                } else {
                    Way::Without(Box::new(request))
                };
                (id, sheet, way)
            };
            // Before each step to another address, as a request may be sent on
            // to an advertiser.
            let url = way.url();
            let allowed = Url::parse(&url).is_ok_and(|to| {
                let is_left_out = self.blocks.get()
                    && (left_out::is_left_out(&self.url, &to)
                        || (way.is_report() && !left_out::is_same_owner(&self.url, &to)));
                !is_at_home(&url) && !is_left_out
            });
            if !allowed {
                self.refuse(id);
                continue;
            }
            if let Some(answer) = self.used_again(&way) {
                let kept = Passed::Kept { asked: false };
                self.desk.borrow_mut().ways.push((id, kept));
                self.takes(id, sheet, url, answer);
                continue;
            }
            if let Way::With(errand) = &mut way {
                let key = errand
                    .request()
                    .and_then(|r| Key::of(&self.url.origin(), r));
                let questions = key.map(|key| self.kept.fresh().questions(&key));
                errand.asks_whether(questions.unwrap_or_default());
                errand.goes_now();
            }
            let long = self.long.contains(&id);
            let length = if long { most } else { FILE };
            let task = match &way {
                Way::With(errand) => errand.task(&mut self.kept.cookies(), length),
                Way::Without(request) => task(request, length),
            };
            // One with an address that this runtime does not take ends here,
            // or it would wait for a place for ever.
            let sent = match (task.map(|task| wanted_whole(task, most)), &way) {
                (None, _) => Sent::Never,
                (Some(task), Way::With(errand)) => errand.send(context, task),
                (Some(task), Way::Without(_)) if !context.can_send(&task) => Sent::Never,
                (Some(task), Way::Without(_)) => {
                    context.spawn(task).map_or(Sent::Crowded, Sent::As)
                }
            };
            if matches!(sent, Sent::Never) {
                self.refuse(id);
                continue;
            }
            let Sent::As(task) = sent else {
                // Every place is taken. The next answer makes room.
                match way {
                    Way::With(errand) => {
                        self.sent_on.push_front((id, sheet, *errand));
                        self.desk.borrow_mut().open += 1;
                    }
                    Way::Without(request) => {
                        self.desk.borrow_mut().wanted.push_front((id, *request));
                    }
                }
                self.crowded = true;
                return;
            };
            self.long.retain(|one| *one != id);
            let asked = Asked {
                id,
                url,
                sheet,
                way,
                long,
            };
            self.asked.insert(task, asked);
            self.desk.borrow_mut().open += 1;
        }
    }

    /// What has come for the same request before and is still good.
    fn used_again(&self, way: &Way) -> Option<Answer> {
        let Way::With(errand) = way else {
            // Without a head nobody knows how long an answer is good.
            return None;
        };
        let key = Key::of(&self.url.origin(), errand.request()?)?;
        self.kept.fresh().find(&key)
    }

    /// Keeps what has happened to a request on its way until the page asks for
    /// what has come.
    fn happened(&self, id: u64, passed: Vec<Passed>) {
        let all = passed.into_iter().map(|what| (id, what));
        self.desk.borrow_mut().ways.extend(all);
    }

    /// Hands the page an answer in full.
    fn takes(&mut self, id: u64, sheet: bool, url: String, answer: Answer) {
        if sheet && (200..300).contains(&answer.status) && answer.may_be_kept() {
            self.sheets.push((url, answer.body.clone()));
        }
        let all = answer.arrivals().into_iter().map(|a| (id, a));
        self.desk.borrow_mut().came.extend(all);
    }

    /// Tells the page that what it wants cannot be had. It then says what it
    /// says when a request fails.
    fn refuse(&self, id: u64) {
        let failed = Arrival::Failed("not something Browse can send".into());
        self.desk.borrow_mut().came.push_back((id, failed));
    }

    /// Takes an answer that is this page's. `None` when it is not.
    pub(crate) fn on_task(
        &mut self,
        context: &mut Context,
        task: TaskId,
        outcome: &mut TaskOutcome,
    ) -> Option<News> {
        if self.nap == Some(task) {
            self.nap = None;
            let woken = std::mem::take(&mut self.woken);
            return Some(if matches!(outcome, TaskOutcome::Cancelled) && !woken {
                News::Nothing
            } else {
                self.work_behind(context)
            });
        }
        let Asked {
            id,
            url,
            sheet,
            way,
            long,
        } = self.asked.remove(&task)?;
        // It would be good for nothing if it were cut short, so it has not
        // come at all, and all of it is asked for now.
        let too_long = matches!(outcome, TaskOutcome::Failed(TaskError::TooLarge));
        if too_long && !long && way.may_be_asked_again() && context.longest_answer() > FILE {
            self.long.push(id);
            match way {
                Way::With(errand) => self.sent_on.push_front((id, sheet, *errand)),
                Way::Without(request) => {
                    let mut desk = self.desk.borrow_mut();
                    desk.open -= 1;
                    desk.wanted.push_front((id, *request));
                }
            }
            return Some(self.work_behind(context));
        }
        if let Way::With(errand) = way {
            let outcome = std::mem::replace(outcome, TaskOutcome::Cancelled);
            return Some(self.on_errand(context, id, sheet, *errand, outcome));
        }
        let refused =
            matches!(&*outcome, TaskOutcome::Failed(e) if !matches!(e, TaskError::NotFound));
        if sheet && self.from_shelf && refused {
            // It stays open until the shelf has answered.
            self.missed.push((id, url));
            return Some(News::Nothing);
        }
        {
            let origin = self.url.origin();
            let mut desk = self.desk.borrow_mut();
            desk.open -= 1;
            // Taken and not copied: it may be a script of ten megabytes.
            let outcome = std::mem::replace(outcome, TaskOutcome::Cancelled);
            for arrival in arrivals(&origin, &url, sheet, outcome) {
                if let (true, Arrival::Data(bytes)) = (sheet, &arrival) {
                    self.sheets.push((url.clone(), bytes.clone()));
                }
                desk.came.push_back((id, arrival));
            }
        }
        Some(self.work_behind(context))
    }

    /// The same for a request that went out with cookies, whose answer says all
    /// that the server said.
    fn on_errand(
        &mut self,
        context: &mut Context,
        id: u64,
        sheet: bool,
        errand: Errand,
        outcome: TaskOutcome,
    ) -> News {
        let url = errand.asked_for().to_owned();
        let origin = self.url.origin();
        let request = errand.request();
        let mut key = request.and_then(|r| Some((Key::of(&origin, r)?, r.picture, r.rank)));
        let whether = errand.asked_whether().cloned();
        let mut passed = errand.passed(&outcome);
        let led = errand.taken(&mut self.kept.cookies(), outcome);
        match led {
            Led::On(mut errand) => {
                if let Some(head) = errand.turned() {
                    let last = passed.iter().find_map(|what| match what {
                        Passed::Last(at) => Some(*at),
                        _ => None,
                    });
                    passed.push(Passed::LedOn {
                        // An older Cobalt does not say, but it was no later.
                        at: last.unwrap_or_else(Instant::now),
                        head,
                        to: errand.url(),
                    });
                    self.happened(id, passed);
                }
                // For the page it is still the same request.
                self.sent_on.push_back((id, sheet, *errand));
                return self.work_behind(context);
            }
            Led::Older(request) => {
                let mut desk = self.desk.borrow_mut();
                desk.open -= 1;
                desk.wanted.push_front((id, *request));
                drop(desk);
                return self.work_behind(context);
            }
            Led::Failed(_) if sheet && self.from_shelf => {
                // It stays open until the shelf has answered.
                self.missed.push((id, url));
                return News::Nothing;
            }
            Led::Failed(_) => {
                let failed = Arrival::Failed("the request failed".into());
                self.desk.borrow_mut().came.push_back((id, failed));
            }
            Led::Stopped(head) => {
                let all = [Arrival::Head(head), Arrival::Done];
                let all = all.into_iter().map(|a| (id, a));
                self.desk.borrow_mut().came.extend(all);
            }
            // No page in front is asked for here, so nobody is asked who
            // they are.
            Led::Done(mut answer) | Led::Who(_, mut answer) => {
                if let (Some(request), 304) = (whether, answer.status) {
                    let key = key.take().map(|k| k.0);
                    let same = key.and_then(|k| self.kept.fresh().is_the_same(&k, &answer));
                    let Some(same) = same else {
                        // It has been thrown out since, so it has to come
                        // after all.
                        let mut desk = self.desk.borrow_mut();
                        desk.open -= 1;
                        desk.wanted.push_front((id, request));
                        drop(desk);
                        return self.work_behind(context);
                    };
                    answer = same;
                    passed.push(Passed::Kept { asked: true });
                }
                self.happened(id, passed);
                if let Some((key, is_picture, rank)) = key {
                    self.kept.fresh().keep(key, &answer, is_picture, rank);
                }
                self.takes(id, sheet, url, answer);
            }
        }
        self.desk.borrow_mut().open -= 1;
        self.work_behind(context)
    }

    /// Tells the page what its controls say by now, as if it had been typed
    /// there.
    pub(crate) fn fill(&mut self, context: &mut Context, entries: &[(u32, Entry)]) {
        self.stir();
        self.is_tapped = true;
        self.waits_for_scripts();
        for (node, entry) in entries {
            self.live.fill(*node, entry);
        }
        self.sleep(context, Status::Busy);
    }

    /// After Done, show the committed value once, including any changes a
    /// synchronous input handler made. A suspended script finishes first.
    pub(crate) fn show_edit(&mut self, glass: &mut Glass) {
        if self.live.is_aside() {
            return;
        }
        self.ready = None;
        if let Some(scene) = self.unless_wanted(LivePage::scene).flatten() {
            self.saw(&scene);
            glass.change(scene, self.moved_to());
        }
    }

    /// An element by its `id`, in the window that is in front.
    #[cfg(test)]
    pub(crate) fn by_id(&mut self, id: &str) -> Option<u32> {
        let p = self.live.page();
        let doc = kobo_page::frame::popup::front_doc(p);
        Some(p.dom.by_id(doc, &id.into())?.raw())
    }
    /// The first element of a kind.
    #[cfg(test)]
    pub(crate) fn first_of(&mut self, name: &str) -> Option<u32> {
        let p = self.live.page();
        let doc = kobo_page::frame::popup::front_doc(p);
        let mut all = p.dom.descendants(doc);
        let found = all.find(|&n| p.dom.element(n).is_some_and(|e| *e.name.local == *name));
        Some(found?.raw())
    }
    /// The page as Browse reads and keeps it.
    #[cfg(test)]
    pub(crate) fn written(&mut self) -> String {
        self.live.snapshot()
    }
    /// Takes a file the page wants kept, if somebody has just touched the
    /// page for it. One touch is one file: a page that sends more after it,
    /// or sends one by itself, fills the reader with what nobody asked for,
    /// and is not asked whether it may.
    fn keep(&mut self, to: kobo_page::ask::Navigation) {
        if !to.by_reader || !self.is_tapped {
            return;
        }
        let name = to.download.clone().unwrap_or_default();
        let keep = if to.is_made_here() {
            Keep::Made(name, to.content_type, to.body)
        } else {
            match Url::parse(&to.url) {
                Ok(url) => {
                    self.leaves = to.request().from;
                    self.referrer = self.live.referrer(&to);
                    Keep::At(url.upgraded(), name)
                }
                Err(_) => return,
            }
        };
        self.is_tapped = false;
        self.wishes.keep = Some(keep);
    }
    /// What the page wants of Browse since this was last asked.
    pub(crate) fn wishes(&mut self) -> Wishes {
        std::mem::take(&mut self.wishes)
    }
    /// What a control of the page is, and what it says.
    pub(crate) fn control(&mut self, node: u32) -> Option<Control> {
        self.live.control(node)
    }
    /// The field that the page itself has put the focus in.
    pub(crate) fn typed_in(&mut self) -> Option<u32> {
        self.live.typed_in()
    }
    /// What the page says of a field that will not do.
    pub(crate) fn complaint(&mut self, node: u32) -> String {
        self.live.complaint(node)
    }

    /// Sends a form by this button or field. `None` when there is no script
    /// left to do it.
    pub(crate) fn send_form(&mut self, context: &mut Context, node: u32) -> Option<News> {
        self.stir();
        self.is_tapped = true;
        self.waits_for_scripts();
        if !self.live.send(node) {
            return None;
        }
        self.sleep(context, Status::Busy);
        Some(self.wants_to_leave().unwrap_or(News::Nothing))
    }

    /// What comes next is done to the page only once no script is half done.
    fn waits_for_scripts(&mut self) {
        if self.live.is_aside() {
            self.waits.get_or_insert_with(Instant::now);
        }
    }

    /// Somebody has done something, and the page gets time to answer it.
    fn stir(&mut self) {
        self.calm.ease(Duration::ZERO);
        self.dozes = false;
        self.touched = Instant::now();
        // Whatever they typed is for the page now.
        self.typed = None;
        self.began.set(self.touched);
        self.settling = true;
        self.early = false;
        self.may_skip = self.live.page().tasks.ahead() + SKIPPED_AFTER_TAP;
    }

    /// Lets a tap on an element reach the page's scripts, and says what became
    /// of it. `None` when they could not be told and Browse has to follow the
    /// link by itself.
    pub(crate) fn tap(&mut self, context: &mut Context, node: u32) -> Option<News> {
        self.stir();
        self.is_tapped = true;
        let leads = self.live.link(node);
        let go = |to: &str| {
            Url::parse(to).ok().map(|to| News::Link {
                url: to.upgraded(),
                scripted: false,
            })
        };
        // While a script is half done the page comes to a tap only when it is
        // over. Whoever taps a link that no script would hear of need not wait.
        if let (true, Some((to, false))) = (self.live.is_aside(), &leads) {
            self.is_tapped = false;
            return go(to);
        }
        self.waits_for_scripts();
        if !self.live.tap(node) {
            // Links still lead somewhere when all scripts of a page are off.
            return leads.and_then(|(to, _)| go(&to));
        }
        self.sleep(context, Status::Busy);
        let news = self.wants_to_leave().unwrap_or(News::Nothing);
        // A handler that chose a different destination is script navigation.
        if let (News::Go(url), Some((href, _))) = (&news, leads) {
            if Url::parse(&href).is_ok_and(|link| link.upgraded() == *url) {
                return Some(News::Link {
                    url: url.clone(),
                    scripted: true,
                });
            }
        }
        Some(news)
    }

    /// What the page has asked of its sound since this was last asked.
    pub(crate) fn sounds(&mut self) -> Vec<Sound> {
        std::mem::take(&mut self.sounds)
    }

    /// Tells the page how its sound is doing. A site with a player of its own
    /// draws that from this. It is no tap, so what the page makes of it is
    /// shown in its own time.
    pub(crate) fn heard(&mut self, context: &mut Context, node: u32, how: Heard) {
        self.live.heard(node, how);
        self.sleep(context, Status::Busy);
    }

    /// What the page calls itself, if it does.
    pub(crate) fn title(&mut self) -> Option<String> {
        self.live.title()
    }

    /// Whether the page has been at rest for a while and nobody wants
    /// anything.
    pub(crate) fn is_quiet(&mut self) -> bool {
        !self.settling
            && !self.held
            && self.asked.is_empty()
            && (cfg!(test) || self.touched.elapsed() > QUIET)
            && !owner_is_waiting()
    }

    /// A first screen can be painted before the end of the document.
    /// Never bind just that first part into an article.
    pub(crate) fn article_html(&mut self) -> Option<String> {
        self.live.loading().read.then(|| self.live.html())
    }

    /// The page as it is to be painted, if it can be.
    pub(crate) fn glass(&mut self, metrics: &DisplayMetrics, zoom: u16) -> Option<Glass> {
        let scene = self.scene()?;
        let wide = self.wide();
        Glass::new(scene, self.live.fonts(), metrics, zoom, wide)
    }
    /// How many times wider than the screen the page wants its window.
    #[expect(clippy::cast_possible_truncation, reason = "it is a small number")]
    pub(crate) fn wide(&mut self) -> f32 {
        (1.0 / self.live.zoom().clamp(0.05, 1.0)) as f32
    }
    pub(crate) fn scene(&mut self) -> Option<Rc<Scene>> {
        let scene = self.ready.take().or_else(|| self.live.scene())?;
        self.saw(&scene);
        Some(scene)
    }
    /// Gets the pictures of the screen in front ready, and lets go of others.
    pub(crate) fn develop(&mut self, glass: &mut Glass) {
        let (top, bottom) = (glass.top(), glass.bottom());
        self.live.develop(glass.scene_mut(), top, bottom);
    }

    /// Where its scripts have scrolled the page to since this was last asked.
    #[expect(clippy::cast_precision_loss, reason = "no page is that long")]
    pub(crate) fn goes_to(&mut self) -> Option<f32> {
        self.goes_to.take().map(|down| down as f32)
    }

    /// Where its reader is now that something above has another height.
    #[expect(clippy::cast_possible_truncation, reason = "no page is that long")]
    pub(crate) fn moved_to(&mut self) -> Option<f32> {
        self.live.moved_to().map(|down| down as f32)
    }

    /// Whether nobody knows any more where in the page its reader was.
    pub(crate) fn has_lost_place(&mut self) -> bool {
        self.live.has_lost_place()
    }

    /// Lays the page out for another width.
    pub(crate) fn resize(&mut self, context: &mut Context, zoom: u16) {
        let metrics = context.metrics();
        if let Some((width, height)) = glass::size(&metrics, zoom) {
            let scale = glass::dots(&metrics, zoom);
            self.stir();
            self.live.resize(width, height, scale);
            self.sleep(context, Status::Busy);
        }
    }

    /// Tells the page how far down it is being read, for those that load more
    /// as one goes on.
    pub(crate) fn scrolled(&mut self, context: &mut Context, top: f32) {
        if self.held {
            // They have gone elsewhere since they wanted to go on.
            self.goes_to = None;
        }
        self.stir();
        self.top = top;
        self.live.scrolled_to(0.0, f64::from(top));
        self.sleep(context, Status::Busy);
    }

    /// Stops all it does, for as long as another page is in front. What it was
    /// waiting for it asks for once more after that. False when it is in the
    /// middle of something.
    pub(crate) fn stand_still(&mut self, context: &mut Context) -> bool {
        if self.unread.is_some() || self.live.is_aside() || self.shown == 0 {
            self.end(context);
            return false;
        }
        for task in self.asked.keys().copied().chain(self.nap.take()) {
            context.cancel(task);
        }
        for id in self.lines.end(context) {
            self.tell_of_line(id, sockets::lost());
        }
        let asked = std::mem::take(&mut self.asked).into_values();
        let asked = asked.map(|asked| (asked.id, asked.way.again()));
        let sent_on = std::mem::take(&mut self.sent_on).into_iter();
        let sent_on = sent_on.map(|(id, _, errand)| (id, errand.again()));
        let missed = std::mem::take(&mut self.missed).into_iter();
        let missed = missed.map(|(id, _)| (id, None));
        let all: Vec<_> = asked.chain(sent_on).chain(missed).collect();
        for (id, request) in all {
            let mut desk = self.desk.borrow_mut();
            desk.open -= 1;
            if let Some(request) = request {
                desk.wanted.push_back((id, request));
            } else {
                let failed = Arrival::Failed("the page was left".into());
                desk.came.push_back((id, failed));
            }
        }
        self.woken = false;
        true
    }
    /// It is in front again.
    pub(crate) fn go_on_living(&mut self, context: &mut Context) {
        self.touched = Instant::now();
        self.began.set(self.touched);
        self.sleep(context, Status::Busy);
    }

    /// Ends everything the page has under way.
    pub(crate) fn end(&mut self, context: &mut Context) {
        for task in self.asked.keys().copied().chain(self.nap.take()) {
            context.cancel(task);
        }
        self.asked.clear();
        self.sent_on.clear();
        self.lines.end(context);
    }
}

/// Where in a document something can be said before all the rest: at the start
/// of its body, or where that begins by itself.
fn where_to_say(bytes: &[u8]) -> usize {
    let find = |from: usize, what: &[u8]| {
        let rest = bytes.get(from..)?;
        let at = rest
            .windows(what.len())
            .position(|w| w.eq_ignore_ascii_case(what))?;
        Some(from + at)
    };
    let after = |at: usize| find(at, b">").map(|end| end + 1);
    // Scripts in the head may hold the words for a body of their own.
    let head = find(0, b"</head").and_then(after);
    find(head.unwrap_or(0), b"<body")
        .and_then(after)
        .or(head)
        .or_else(|| find(0, b"<!doctype").and_then(after))
        .unwrap_or(0)
}

/// The line above a kept copy. It takes nothing over from the page, and a row
/// of its own also where the page puts what it holds side by side.
fn banner(note: &str) -> String {
    let note = note.replace('&', "&amp;").replace('<', "&lt;");
    format!(
        "<p style=\"all:initial;display:block;flex:0 0 100%;grid-column:1/-1;\
         box-sizing:border-box;padding:8px 16px;background:#fff;color:#555;\
         font:14px/20px sans-serif\">{note}</p>"
    )
}

/// A request on its way out.
enum Way {
    /// With the cookies of its site, and all that the server says coming back.
    With(Box<Errand>),
    Without(Box<Request>),
}
impl Way {
    fn url(&self) -> String {
        match self {
            Way::With(errand) => errand.url(),
            Way::Without(request) => request.url.clone(),
        }
    }
    /// It only tells somebody something, see [`Request::report`].
    fn is_report(&self) -> bool {
        match self {
            Way::With(errand) => errand.is_report(),
            Way::Without(request) => request.report,
        }
    }
    fn again(self) -> Option<Request> {
        match self {
            Way::With(errand) => errand.again(),
            Way::Without(request) => (request.method == "GET").then_some(*request),
        }
    }
    /// Whether asking twice does nothing that asking once does not.
    fn may_be_asked_again(&self) -> bool {
        match self {
            Way::With(errand) => errand.may_be_asked_again(),
            Way::Without(request) => request.method == "GET",
        }
    }
}

/// Whether the page means to read it as a style sheet.
fn is_for_a_sheet(request: &Request) -> bool {
    let mut headers = request.headers.iter();
    headers.any(|h| h.0.eq_ignore_ascii_case("accept") && h.1.starts_with("text/css"))
}

/// The request as the runtime takes it, which knows only reading and posting.
fn task(request: &Request, max_bytes: u32) -> Option<Task> {
    let url = Url::parse(&request.url)
        .ok()?
        .upgraded()
        .without_fragment()
        .to_string();
    let content_type = request
        .headers
        .iter()
        .find(|h| h.0.eq_ignore_ascii_case("content-type"))
        .map(|h| h.1.clone());
    let headers = request
        .headers
        .iter()
        .filter(|h| {
            !["content-type", "content-length", "host", "range"]
                .iter()
                .any(|own| h.0.eq_ignore_ascii_case(own))
        })
        .map(|h| Header::new(&h.0, &h.1));
    match request.method.as_str() {
        "GET" => Some(Task::Fetch {
            url,
            offset: 0,
            max_bytes,
            credential: None,
            headers: headers
                .chain([Header::new("X-Cobalt-Final-URL", "1")])
                .collect(),
        }),
        "POST" => Some(Task::Post {
            url,
            body: std::str::from_utf8(&request.body).ok()?.to_owned(),
            content_type: content_type.unwrap_or_else(|| "text/plain;charset=UTF-8".into()),
            credential: None,
            headers: headers.collect(),
            max_bytes: FILE,
        }),
        _ => None,
    }
}

/// The same task, which says that it is no use when it is cut short. `most` is
/// the longest answer there can be: a runtime that sends no more than others
/// does not know this field, and refuses what it does not know.
pub(crate) fn wanted_whole(mut task: Task, most: u32) -> Task {
    let is_plain = |header: &Header| !header.name.eq_ignore_ascii_case("x-cobalt-exchange");
    match &mut task {
        Task::Post { headers, .. } if headers.iter().all(is_plain) => {}
        Task::Fetch { headers, .. } | Task::Post { headers, .. } if most > FILE => {
            headers.push(Header::new(kobo_sdk::LARGE_ANSWER_HEADER, "1"));
        }
        _ => {}
    }
    task
}

/// An outcome as the page expects to hear of it. The runtime passes on what
/// was sent but not the status or the headers, so those are what they must
/// have been.
///
/// The page may read whatever comes back, wherever it is from. The rule that
/// keeps one site from reading another protects what a site shows to somebody
/// it knows, and what is asked for in this way never says who is asking: it
/// has no cookies. What has them comes back as an [`Errand`], with what the
/// server itself allows.
fn arrivals(origin: &str, asked: &str, sheet: bool, outcome: TaskOutcome) -> Vec<Arrival> {
    let head = |status, reason: &str, url: String, kind: &str| {
        Arrival::Head(Head {
            status,
            reason: reason.into(),
            url,
            headers: vec![
                ("Content-Type".into(), kind.into()),
                ("Access-Control-Allow-Origin".into(), origin.into()),
                ("Access-Control-Allow-Credentials".into(), "true".into()),
            ],
        })
    };
    let refused = |status, reason| {
        vec![
            head(status, reason, asked.into(), "text/plain"),
            Arrival::Done,
        ]
    };
    match outcome {
        TaskOutcome::Completed(mut body) => {
            let mut url = Url::parse(asked).ok();
            let length = match &mut url {
                Some(url) => super::page_response(url, &body).unwrap_or_default().len(),
                None => body.len(),
            };
            // What it says about its address stands in front.
            body.drain(..body.len() - length);
            let url = url.map_or_else(|| asked.to_owned(), |u| u.to_string());
            let kind = match kind_of(&url, &body) {
                // A sheet that comes from a program has no telling name, and
                // begins like a script. A page in its place is refused.
                "text/javascript" if sheet => "text/css",
                kind => kind,
            };
            vec![
                head(200, "OK", url, kind),
                Arrival::Data(body),
                Arrival::Done,
            ]
        }
        TaskOutcome::Failed(TaskError::NotFound) => refused(404, "Not Found"),
        TaskOutcome::Failed(TaskError::Unauthorized) => refused(403, "Forbidden"),
        TaskOutcome::Failed(TaskError::RateLimited(_)) => refused(429, "Too Many Requests"),
        TaskOutcome::Failed(_) | TaskOutcome::Cancelled => {
            vec![Arrival::Failed("the request failed".into())]
        }
    }
}

/// What a file most likely is, from its name and then from how it begins.
pub(crate) fn kind_of(url: &str, bytes: &[u8]) -> &'static str {
    let path = url.split(['?', '#']).next().unwrap_or(url);
    let name = path.rsplit('/').next().unwrap_or(path);
    let ending = name
        .rsplit_once('.')
        .map(|n| n.1.to_ascii_lowercase())
        .unwrap_or_default();
    match ending.as_str() {
        "js" | "mjs" | "cjs" => return "text/javascript",
        "css" => return "text/css",
        "json" | "map" => return "application/json",
        "svg" => return "image/svg+xml",
        "wasm" => return "application/wasm",
        _ => {}
    }
    let start = bytes
        .iter()
        .position(|b| !b.is_ascii_whitespace())
        .map_or(&[][..], |at| &bytes[at..]);
    match start {
        [b'{' | b'[', ..] => "application/json",
        [0x89, b'P', b'N', b'G', ..] => "image/png",
        [0xFF, 0xD8, 0xFF, ..] => "image/jpeg",
        [b'G', b'I', b'F', b'8', ..] => "image/gif",
        [b'<', b'?', b'x', ..] => "application/xml",
        [b'<', ..] => "text/html",
        // A script without a telling name must still be allowed to run, and
        // nothing else that is text minds being called one.
        _ if std::str::from_utf8(&bytes[..bytes.len().min(512)])
            .map_or_else(|e| e.valid_up_to() + 4 > bytes.len().min(512), |_| true) =>
        {
            "text/javascript"
        }
        _ => "application/octet-stream",
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::where_to_say;

    thread_local! {
        /// So many times more is a page that is being laid out told to stop.
        pub(crate) static BREAKS_OFF: std::cell::Cell<u32> = const { std::cell::Cell::new(0) };
        /// The work after which a page may rest, if a test cannot wait for it.
        pub(crate) static CALM_AFTER: std::cell::Cell<Option<std::time::Duration>> =
            const { std::cell::Cell::new(None) };
        /// How long a page is kept back for an answer, if a test cannot wait.
        pub(crate) static PATIENT_FOR: std::cell::Cell<Option<std::time::Duration>> =
            const { std::cell::Cell::new(None) };
        /// How long a page keeps its clock, if a test cannot wait a minute.
        pub(crate) static AWAKE_FOR: std::cell::Cell<Option<std::time::Duration>> =
            const { std::cell::Cell::new(None) };
    }

    #[test]
    fn a_line_goes_before_the_words_of_a_page_and_not_into_its_head() {
        let rest = |page: &'static str| &page[where_to_say(page.as_bytes())..];
        assert_eq!(rest("<html><head></head><BODY class=a>Hi"), "Hi");
        assert_eq!(rest("<head><script>'<body>'</script></head><body>Hi"), "Hi");
        assert_eq!(rest("<head></head>Hi"), "Hi");
        assert_eq!(
            rest("<!DOCTYPE html><title>T</title>Hi"),
            "<title>T</title>Hi"
        );
        assert_eq!(rest("Hi"), "Hi");
    }

    #[test]
    fn pictures_further_down_wait_for_the_ones_on_the_screen_and_scripts_do_not() {
        use kobo_page::net::{Net, Rank, Request};
        let of = |name: &str, rank| Request {
            rank,
            ..Request::picture(&format!("https://example.com/{name}"))
        };
        let desk = std::rc::Rc::new(std::cell::RefCell::new(super::Desk::default()));
        let mut line = super::Counter(desk.clone());
        line.start(1, of("below", Rank::Picture));
        line.start(2, of("also-below", Rank::Picture));
        line.start(3, of("in-sight", Rank::Picture));
        line.start(4, of("script", Rank::Later));
        line.hurry(3, Rank::Seen);
        let next = || desk.borrow_mut().next(|_| true).map(|next| next.0);
        assert_eq!([next(), next(), next()], [Some(3), Some(4), None]);
        // It has come.
        desk.borrow_mut().seen.clear();
        assert_eq!(next(), Some(1));
        // Another page is turned to, and this one is seen while it is on its way.
        line.hurry(1, Rank::Seen);
        let next = || desk.borrow_mut().next(|_| true).map(|next| next.0);
        assert_eq!(next(), None);
    }

    #[test]
    fn what_happened_on_the_way_is_told_once_and_not_of_what_nobody_waits_for() {
        use kobo_page::net::{Net, Passed};
        let desk = std::rc::Rc::new(std::cell::RefCell::new(super::Desk::default()));
        let mut line = super::Counter(desk.clone());
        for id in [1, 2] {
            let kept = Passed::Kept { asked: false };
            desk.borrow_mut().ways.push((id, kept));
        }
        line.cancel(1);
        let told = line.passed();
        assert!(matches!(told[..], [(2, Passed::Kept { asked: false })]));
        assert!(line.passed().is_empty());
    }
}
