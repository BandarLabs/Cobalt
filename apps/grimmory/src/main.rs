//! A Grimmory client on the public Cobalt SDK: sign in by QR code, browse the
//! library and its shelves, read books, keep them for reading without Wi-Fi,
//! and keep the reading status and place in step with the server.
//!
//! The access token is minted by the server when you approve the QR code on
//! your phone. This app hands it straight to the runtime and never holds it
//! again: every request after that names the credential `grimmory`, and the
//! runtime attaches the token to requests for the server you typed and
//! nowhere else.
mod api;
mod books;
mod comic;
mod dictionaries;
mod lists;
mod login;
mod model;
mod offline;
mod pending;
mod screens;
mod select;
mod settings;
mod signin;
#[cfg(test)]
mod tests;
mod thumbs;
mod words;

use api::{Change, Pairing};
use kobo_sdk::failure::Service;
use kobo_sdk::keyboard::{TextEntry, Typing};
use kobo_sdk::{
    action_id, ActionId, BannerLevel, Context, DeviceRequest, DeviceResult, KoboApp, StoreResult,
    TaskError, TaskId, TaskOutcome,
};
use model::{Entry, LibraryInfo, ShelfInfo};
use offline::{Acted, Event, Offline};
use pending::Pending;
use settings::{Section, Settings};
use std::cell::RefCell;
use std::process::ExitCode;
use thumbs::Thumbs;

/// Where a sign-out is remembered, so a restart does not sign back in.
const SESSION: &str = "session";
/// Where the server the owner typed is remembered.
const SERVER: &str = "server";
/// What replaces the token on sign-out. The runtime has no way for an app to
/// delete an account, so it is overwritten with a value no server accepts.
const SIGNED_OUT: &str = "signed-out";
/// Failed polls tolerated in a row before the sign-in is given up.
const MAX_POLL_FAILURES: u8 = 5;
const POLICY_MISSING: &str =
    "This Cobalt does not know Grimmory yet, so it will not keep a Grimmory \
     sign-in. Install a Cobalt build that includes the Grimmory policy.";

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
enum Tab {
    /// What to read next: the way in.
    #[default]
    Home,
    Library,
    Shelves,
    Downloaded,
    Account,
}

impl Tab {
    const ORDER: [Self; 5] = [
        Self::Home,
        Self::Library,
        Self::Shelves,
        Self::Downloaded,
        Self::Account,
    ];

    const fn action(self) -> &'static str {
        match self {
            Self::Home => "tab-home",
            Self::Library => "tab-library",
            Self::Shelves => "tab-shelves",
            Self::Downloaded => "tab-downloaded",
            Self::Account => "tab-account",
        }
    }

    const fn label(self) -> &'static str {
        match self {
            Self::Home => "Home",
            Self::Library => "Library",
            Self::Shelves => "Shelves",
            Self::Downloaded => "Offline",
            Self::Account => "Account",
        }
    }

    const fn glyph(self) -> kobo_sdk::Glyph {
        match self {
            Self::Home => kobo_sdk::Glyph::App,
            Self::Library => kobo_sdk::Glyph::Book,
            Self::Shelves => kobo_sdk::Glyph::Folder,
            Self::Downloaded => kobo_sdk::Glyph::Download,
            Self::Account => kobo_sdk::Glyph::Person,
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum View {
    Home,
    /// One book: its cover, details and what can be done with it.
    Book,
    Reading,
    /// The libraries the list can be narrowed to.
    Libraries,
    /// The books of one shelf.
    Shelf,
    /// Which parts of Home are shown, and in what order.
    Customise,
    /// The words looked up while reading, to go back to.
    Words,
    /// The dictionaries words are looked up in.
    Dictionaries,
}

/// Where the sign-in has got to.
#[derive(Clone, Debug, Default)]
enum Auth {
    /// Waiting to hear whether this reader already holds a token.
    #[default]
    Checking,
    SignedOut,
    /// Asked the server for a code.
    Starting,
    /// The username and password the runtime holds are with the server.
    LoggingIn,
    /// The code is on screen and the phone is being waited for.
    Waiting(Waiting),
    /// The token was handed to the runtime; waiting for it to say it is kept.
    Saving(Saving),
    SignedIn,
}

#[derive(Clone, Debug)]
struct Waiting {
    pairing: Pairing,
    polls_left: u32,
    failures: u8,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Saving {
    SignIn,
    SignOut,
}

/// What an outstanding request will answer.
#[derive(Clone, Debug, Eq, PartialEq)]
enum Awaiting {
    Start,
    Login,
    Nap,
    Poll,
    Me,
    /// A page of the library, by the page asked for.
    Page(u32),
    Libraries,
    Shelves,
    /// The books being read, and the newest, for Home.
    Reading,
    Recent,
    ShelfBooks(u64),
    /// The books of the shelf kept on this Kobo, to download what is new.
    KeptShelf(u64),
    Detail(u64),
    Change(u64, Change),
}

#[derive(Clone, Debug, Eq, PartialEq)]
enum Confirm {
    SignOut,
    ChangeServer,
    Remove(u64),
    Reset(u64),
    /// Download reader.dict's dictionary of this language.
    GetDictionary(&'static str),
    /// Remove the dictionary kept in this file.
    RemoveDictionary(String),
}

/// The library as listed: newest first, a page at a time.
#[derive(Debug, Default)]
struct Listing {
    entries: Vec<Entry>,
    /// The next page to ask for.
    next: u32,
    more: bool,
    /// The last page asked for did not come, so asking again waits for the owner.
    stalled: bool,
    loaded: bool,
    total: u64,
}

/// The lists Home is made of that the server gives.
#[derive(Debug, Default)]
struct HomeLists {
    reading: Vec<Entry>,
    recent: Vec<Entry>,
    /// Whether the server, or the copy kept from last time, has answered.
    reading_loaded: bool,
    recent_loaded: bool,
}

/// The shelf whose books are on screen.
#[derive(Debug, Default)]
struct OpenShelf {
    id: u64,
    name: String,
    entries: Vec<Entry>,
    loaded: bool,
}

/// What a list row will draw.
struct Row {
    action: String,
    title: String,
    summary: String,
    glyph: kobo_sdk::Glyph,
    menu: String,
    /// The book whose cover leads the row.
    cover: Option<u64>,
}

/// Where the books read on this Kobo are kept, latest first.
const RECENT_KEY: &str = "recent-v1";
/// How many of them are remembered.
const MAX_RECENT: usize = 32;

/// The ids saved under [`RECENT_KEY`]: decimal, comma separated.
fn decode_recent(bytes: &[u8]) -> Vec<u64> {
    std::str::from_utf8(bytes)
        .unwrap_or_default()
        .split(',')
        .filter_map(|id| id.parse().ok())
        .take(MAX_RECENT)
        .collect()
}

impl App {
    /// A tap meant for the light: the icon or menu entry that opens it, its
    /// steppers, and the tap outside that closes it. True when it was one.
    fn light_action(&mut self, context: &mut Context, action: ActionId) -> bool {
        if action == action_id("light") {
            self.light_open = !self.light_open;
            self.bar_menu = false;
            if self.light_open {
                context.device().read_frontlight();
                context.device().read_warmth();
            }
            return true;
        }
        if !self.light_open {
            return false;
        }
        let step = |value: Option<u8>, up: bool| {
            let value = value.unwrap_or(0);
            if up {
                (value / 10 * 10 + 10).min(100)
            } else {
                value.saturating_sub(1) / 10 * 10
            }
        };
        if action == action_id("light-dim") || action == action_id("light-brighten") {
            let level = step(self.light, action == action_id("light-brighten"));
            self.light = Some(level);
            context.device().set_frontlight(level);
        } else if action == action_id("light-cooler") || action == action_id("light-warmer") {
            let level = step(self.warmth, action == action_id("light-warmer"));
            self.warmth = Some(level);
            context.device().set_warmth(level);
        } else {
            // Anything else, a tap outside included, closes it; only back is
            // spent on that alone.
            self.light_open = false;
            return action == ActionId::BACK;
        }
        true
    }

    /// Puts the book on screen, if one is, first among those read here.
    fn note_reading(&mut self, context: &mut Context) {
        let Some(id) = self.offline.open_id() else {
            return;
        };
        if self.recent.first() == Some(&id) {
            return;
        }
        self.recent.retain(|held| *held != id);
        self.recent.insert(0, id);
        self.recent.truncate(MAX_RECENT);
        let saved: Vec<String> = self.recent.iter().map(u64::to_string).collect();
        context
            .store()
            .save(RECENT_KEY, saved.join(",").into_bytes());
    }
}

#[derive(Default)]
#[allow(clippy::struct_excessive_bools)]
struct App {
    auth: Auth,
    /// The server as typed and made safe, once there is one.
    server: Option<String>,
    server_known: bool,
    signed_out_flag: Option<bool>,
    key_present: Option<bool>,
    resume_sign_in: bool,
    /// The field the server's address is typed into, and whether it is open.
    address: TextEntry,
    entering: bool,
    address_note: String,
    /// The same for a search.
    search: TextEntry,
    searching: bool,
    /// The username and password way in, beside the QR code.
    login: login::Login,
    tab: Tab,
    view: Option<View>,
    page: usize,
    pages: usize,
    /// The page of the list a book was opened from, so Back returns to it.
    list_page: usize,
    user: String,
    listing: Listing,
    lists: HomeLists,
    library_id: Option<u64>,
    query: Option<String>,
    libraries: Vec<LibraryInfo>,
    shelves: Vec<ShelfInfo>,
    shelves_loaded: bool,
    shelf: OpenShelf,
    /// The book on the book screen.
    book: Option<Entry>,
    /// Where Back from the book screen goes.
    book_from: Option<View>,
    /// Where Back from reading goes.
    reading_from: Option<View>,
    /// The row menu that is open, by book id.
    menu: Option<u64>,
    /// The status menu on the book screen.
    status_menu: bool,
    confirm: Option<Confirm>,
    /// Reading the downloaded books with no account, when signed out.
    guest: bool,
    tasks: Vec<(TaskId, Awaiting)>,
    pending: Pending,
    offline: Offline,
    settings: Settings,
    /// The books read on this Kobo, the latest first: the order Continue
    /// reading is shown in.
    recent: Vec<u64>,
    /// The front light as last read or set, 0 to 100, and its warmth on a
    /// light that has a warm bank.
    light: Option<u8>,
    warmth: Option<u8>,
    /// Whether the brightness and warmth popover is open.
    light_open: bool,
    thumbs: Thumbs,
    notice: Option<(BannerLevel, String)>,
    unreachable: bool,
    /// The covers on the page last drawn, by book id.
    /// Whether the menu behind the library's three dots is open.
    bar_menu: bool,
    /// The part of Home opened to show everything in it, if one is.
    home_open: Option<settings::Section>,
    shown: RefCell<Vec<u64>>,
    /// Every book on the page last drawn, for Select page.
    page_books: RefCell<Vec<u64>>,
    /// Select mode in the library, and the books ticked in it.
    selecting: bool,
    chosen: Vec<u64>,
    /// Books sent to download together, fetched one after another.
    batch: Option<select::Batch>,
    /// The words looked up while reading, newest first, with their books,
    /// and the one opened from that list.
    looked_up: Vec<(String, String)>,
    definition: Option<words::Definition>,
    /// What Cobalt said is installed, once it has.
    dictionaries: Option<Vec<kobo_sdk::InstalledDictionary>>,
    /// The language whose dictionary Cobalt is downloading and preparing.
    installing: Option<&'static str>,
    /// The books on the page after the one drawn, whose covers are fetched early.
    ahead: RefCell<Vec<u64>>,
    /// Requests waiting for a free lane: the runtime runs four at a time and
    /// the covers need one.
    later: Vec<(kobo_sdk::Task, Awaiting)>,
}

fn service(server: Option<&str>) -> Service<'_> {
    let service = Service::new("Grimmory").fixed_by("Open Account and sign in again.");
    match server {
        Some(server) => service.at(server),
        None => service,
    }
}

impl App {
    // --- Tasks ----------------------------------------------------------------

    fn spawn(&mut self, context: &mut Context, task: kobo_sdk::Task, awaiting: Awaiting) -> bool {
        let started = if matches!(task, kobo_sdk::Task::Sleep { .. }) {
            context.spawn(task)
        } else {
            context.spawn_retrying(task)
        };
        if let Some(id) = started {
            self.tasks.push((id, awaiting));
            return true;
        }
        self.notice = Some((
            BannerLevel::Attention,
            "This Kobo could not start the request. Try again.".into(),
        ));
        false
    }

    fn has(&self, wanted: impl Fn(&Awaiting) -> bool) -> bool {
        self.tasks.iter().any(|(_, awaiting)| wanted(awaiting))
    }

    fn cancel(&mut self, context: &mut Context, wanted: impl Fn(&Awaiting) -> bool) {
        self.tasks.retain(|(id, awaiting)| {
            let cancel = wanted(awaiting);
            if cancel {
                context.cancel(*id);
            }
            !cancel
        });
    }

    const fn signed_in(&self) -> bool {
        matches!(self.auth, Auth::SignedIn)
    }

    fn current(&self) -> View {
        self.view.unwrap_or(View::Home)
    }

    /// The server, which is known whenever the app is signed in.
    fn server(&self) -> &str {
        self.server.as_deref().unwrap_or_default()
    }

    // --- Failures ---------------------------------------------------------------

    fn say_error(&mut self, context: &mut Context, error: TaskError, lead: &str) {
        if error == TaskError::Unauthorized {
            self.sign_in_lost(context);
            return;
        }
        let problem = service(self.server.as_deref()).explain(error);
        self.notice = Some((problem.level(), format!("{lead} {}", problem.message)));
    }

    // --- Reading ----------------------------------------------------------------

    fn offline_event(&mut self, context: &mut Context, event: Event) {
        match event {
            Event::Quiet | Event::Repaint => {}
            Event::Said(level, text) => self.notice = Some((level, text)),
            Event::Failed(error) => self.say_error(context, error, "The download stopped."),
            Event::Opened => {
                self.notice = None;
                self.status_menu = false;
                self.view = Some(View::Reading);
                self.keep_cover_free(context);
            }
            Event::Left => {
                self.leave_reading();
                self.notice = Some((
                    BannerLevel::Error,
                    "The comic could not go on. Open it again.".into(),
                ));
            }
            Event::Kept(id) => {
                let title = self
                    .offline
                    .books()
                    .iter()
                    .find(|book| book.id == id)
                    .map_or_else(String::new, |book| book.title.clone());
                self.notice = Some((
                    BannerLevel::Success,
                    format!("{title} is saved for reading without Wi-Fi."),
                ));
            }
        }
    }

    /// The large cover is let go while a book is read, to give the reader room.
    fn keep_cover_free(&mut self, context: &mut Context) {
        self.thumbs.drop_cover(context);
    }

    fn reading_action(&mut self, context: &mut Context, action: ActionId) {
        match self.offline.act(context, action) {
            Acted::Closed(id, file, tenths) => {
                self.leave_reading();
                if let Some(tenths) = tenths {
                    self.report_place(context, id, file, tenths);
                }
            }
            Acted::Place(id, file, tenths) => self.report_place(context, id, file, tenths),
            Acted::Handled | Acted::Elsewhere => {}
        }
    }

    fn leave_reading(&mut self) {
        self.view = match self.reading_from.take() {
            Some(View::Book) if self.book.is_some() => Some(View::Book),
            Some(View::Shelf) => Some(View::Shelf),
            _ => None,
        };
        self.page = 0;
    }

    /// Says where in a book the owner has got to, now and on the server later.
    fn report_place(&mut self, context: &mut Context, id: u64, file: u64, tenths: u16) {
        if file != 0 && !self.change(context, id, Change::Progress { file, tenths }) {
            return;
        }
        self.patch(id, |entry| {
            entry.tenths = Some(tenths);
            if entry.status == model::Status::Unread && tenths > 0 {
                entry.status = model::Status::Reading;
            }
        });
    }

    // --- Changes ----------------------------------------------------------------

    /// Queues a change and sends it when it can be. False, with the reason on
    /// screen, when the queue refused it: the caller then leaves its rows alone.
    fn change(&mut self, context: &mut Context, id: u64, change: Change) -> bool {
        if !self.pending.push(context, id, change) {
            self.notice = Some((
                BannerLevel::Error,
                "This Kobo cannot hold more unsent changes. Sync first.".into(),
            ));
            return false;
        }
        self.flush_changes(context);
        true
    }

    /// Sends the change at the head of the queue, if there is one to send.
    fn flush_changes(&mut self, context: &mut Context) -> bool {
        if !self.signed_in() || self.has(|a| matches!(a, Awaiting::Change(..))) {
            return false;
        }
        let Some((id, change)) = self.pending.next_change() else {
            return false;
        };
        let task = api::change(self.server(), id, change);
        if self.spawn(context, task, Awaiting::Change(id, change)) {
            self.pending.begin();
            return true;
        }
        false
    }

    fn changed(&mut self, context: &mut Context, outcome: &TaskOutcome) {
        match outcome {
            TaskOutcome::Completed(_) => {
                self.pending.applied(context);
                self.unreachable = false;
            }
            // The book is gone, or no longer ours: sending it again cannot help.
            TaskOutcome::Failed(TaskError::NotFound) => self.pending.dropped(context),
            TaskOutcome::Failed(TaskError::Unauthorized) => {
                self.pending.unresolved();
                self.sign_in_lost(context);
                return;
            }
            TaskOutcome::Failed(_) | TaskOutcome::Cancelled => {
                self.pending.unresolved();
                self.unreachable = !matches!(outcome, TaskOutcome::Cancelled);
                return;
            }
        }
        self.flush_changes(context);
    }

    /// The one line a list says about itself: what happened last, or how many
    /// changes are still on their way.
    fn notice(&self) -> Option<(BannerLevel, String)> {
        if let Some(notice) = &self.notice {
            return Some(notice.clone());
        }
        match (self.pending.len(), self.unreachable) {
            (0, _) => None,
            (1, false) => Some((BannerLevel::Info, "1 change waiting for Grimmory.".into())),
            (waiting, false) => Some((
                BannerLevel::Info,
                format!("{waiting} changes waiting for Grimmory."),
            )),
            (waiting, true) => Some((
                BannerLevel::Attention,
                format!(
                    "Grimmory did not answer. {waiting} change{} kept and go{} out on the next sync.",
                    if waiting == 1 { " is" } else { "s are" },
                    if waiting == 1 { "es" } else { "" }
                ),
            )),
        }
    }

    fn retryable(&self) -> bool {
        self.pending.failed || self.offline.standing().is_some()
    }

    fn retry(&mut self, context: &mut Context, action: &str) {
        if self.pending.failed {
            self.pending.retry(context);
        }
        if self.offline.standing().is_some() {
            self.offline.retry(context, action);
        }
        self.notice = None;
    }
}

impl KoboApp for App {
    fn on_start(&mut self, context: &mut Context) {
        self.auth = Auth::Checking;
        self.address = TextEntry::new().address();
        // Ask the runtime whether a token is already kept, and the store
        // whether the owner signed out and which server they use. Nothing is
        // shown as signed in until all three agree.
        context.secrets().check(&[api::SECRET]);
        context.store().load(SESSION);
        context.store().load(SERVER);
        context.store().load(pending::KEY);
        context.store().load(settings::KEY);
        context.store().load(crate::comic::PROFILES_KEY);
        context.store().load(crate::comic::TURNS_KEY);
        context.store().load(crate::comic::DISPLAY_KEY);
        context.store().load(crate::comic::LOOK_KEY);
        // Told which way up the reader is held, for a book set to turn with it.
        context.watch_orientation(true);
        context.store().load(RECENT_KEY);
        context.store().load(words::KEY);
        context.store().load(offline::FOOT_KEY);
        context.store().load(offline::PACE_KEY);
        context.device().read_frontlight();
        context.device().read_warmth();
        context.device().read_identity();
        self.offline.start(context);
        self.show(context);
    }

    fn on_foreground(&mut self, context: &mut Context) {
        self.returned(context);
        self.show(context);
    }

    fn on_resume(&mut self, context: &mut Context) {
        self.returned(context);
        self.show(context);
    }

    fn on_background(&mut self, context: &mut Context) {
        if let Some((id, file, tenths)) = self.offline.checkpoint(context) {
            self.report_place(context, id, file, tenths);
        }
        // A code nobody is looking at is not worth another poll.
        if matches!(self.auth, Auth::Starting | Auth::Waiting(_)) {
            self.cancel_sign_in(context);
            self.auth = Auth::SignedOut;
            self.resume_sign_in = true;
        }
    }

    fn on_device_result(
        &mut self,
        context: &mut Context,
        request: DeviceRequest,
        result: DeviceResult,
    ) {
        // A word held in the book: the reader shows what the dictionaries
        // said, and the word is kept to go back to.
        if self.offline.view.took_definition(&request, &result) {
            if let DeviceRequest::LookupWord { word, .. } = &request {
                self.note_looked_up(context, word);
            }
            self.show(context);
            return;
        }
        if self.definition_arrived(&request, &result)
            || self.dictionaries_answered(context, &request, &result)
        {
            self.show(context);
            return;
        }
        match &result {
            DeviceResult::Frontlight { percent } => {
                self.light = Some(*percent);
                self.offline.light_is(*percent);
            }
            DeviceResult::Warmth { percent, .. } => {
                self.warmth = Some(*percent);
                self.offline.warmth_is(Some(*percent));
            }
            // A light whose warmth this reader cannot set offers none.
            DeviceResult::Denied(_)
                if matches!(
                    request,
                    DeviceRequest::ReadWarmth | DeviceRequest::SetWarmth { .. }
                ) =>
            {
                self.warmth = None;
                self.offline.warmth_is(None);
            }
            _ => {}
        }
        match request {
            DeviceRequest::CheckSecrets { .. } => self.on_key_check(context, &result),
            DeviceRequest::ReadIdentity => {
                self.offline.comics.colour = matches!(
                    &result,
                    DeviceResult::Identity(identity) if identity.colour_panel()
                );
            }
            DeviceRequest::SetServerSecret { name, .. } if name == api::SECRET => {
                if let Auth::Saving(saving) = self.auth {
                    self.saved_key(context, saving, &result);
                }
            }
            _ => {}
        }
        self.show(context);
    }

    #[allow(clippy::too_many_lines)]
    fn on_load(&mut self, context: &mut Context, key: &str, result: StoreResult) {
        if key == SESSION {
            self.signed_out_flag = Some(matches!(
                &result,
                StoreResult::Loaded { value: Some(value), .. } if value == b"out"
            ));
            self.decide(context);
        } else if key == SERVER {
            self.server = match &result {
                StoreResult::Loaded {
                    value: Some(value), ..
                } => std::str::from_utf8(value).ok().and_then(api::normalize),
                _ => None,
            };
            self.server_known = true;
            self.decide(context);
        } else if key == settings::KEY {
            if let StoreResult::Loaded {
                value: Some(bytes), ..
            } = &result
            {
                self.settings = Settings::decode(bytes);
                self.offline.quality = self.settings.quality;
                // Signed in before the settings were read: the sync that
                // started then did not know the shelf to keep.
                if self.signed_in() {
                    self.check_kept_shelf(context);
                }
            }
        } else if key == words::KEY {
            if let StoreResult::Loaded {
                value: Some(bytes), ..
            } = &result
            {
                self.looked_up = words::decode(bytes);
            }
        } else if key == offline::FOOT_KEY {
            if let StoreResult::Loaded {
                value: Some(bytes), ..
            } = &result
            {
                self.offline.foot =
                    kobo_read::Progress::from_bits(bytes.first().copied().unwrap_or(0));
            }
        } else if key == offline::PACE_KEY {
            if let StoreResult::Loaded {
                value: Some(bytes), ..
            } = &result
            {
                self.offline.pace = kobo_read::Pace::decode(bytes);
            }
        } else if key == RECENT_KEY {
            if let StoreResult::Loaded {
                value: Some(bytes), ..
            } = &result
            {
                // Anything read before the save came back stays in front.
                for id in decode_recent(bytes) {
                    if !self.recent.contains(&id) {
                        self.recent.push(id);
                    }
                }
                self.recent.truncate(MAX_RECENT);
            }
        } else if key == crate::comic::LOOK_KEY {
            if let StoreResult::Loaded {
                value: Some(bytes), ..
            } = &result
            {
                let low = bytes.first().copied().unwrap_or(0);
                let high = bytes.get(1).copied().unwrap_or(0);
                self.offline.comics.look =
                    kobo_read::look::Look::from_bits(u16::from_le_bytes([low, high]));
            }
        } else if key == crate::comic::DISPLAY_KEY {
            if let StoreResult::Loaded {
                value: Some(bytes), ..
            } = &result
            {
                let low = bytes.first().copied().unwrap_or(0);
                let high = bytes.get(1).copied().unwrap_or(0);
                self.offline.comics.display =
                    kobo_read::display::Display::from_bits(u16::from_le_bytes([low, high]));
            }
        } else if key == crate::comic::TURNS_KEY {
            if let StoreResult::Loaded {
                value: Some(bytes), ..
            } = &result
            {
                self.offline.comics.turns =
                    kobo_ui::TurnStyle::from_bits(bytes.first().copied().unwrap_or(0));
            }
        } else if key == crate::comic::PROFILES_KEY {
            if let StoreResult::Loaded {
                value: Some(bytes), ..
            } = &result
            {
                self.offline.comics.profiles = kobo_comic::profile::Profiles::decode(bytes);
            }
        } else if key == pending::KEY {
            self.pending.load(&result);
            self.flush_changes(context);
        } else if self.thumbs.owns_key(key) {
            self.thumbs.loaded(context, key, &result);
        } else if self.server.is_some() && key == kobo_sdk::cache_key(self.list_key()) {
            self.cached_listing(&result);
        } else if let Some(section) = self.home_cache_of(key) {
            self.cached_home(section, &result);
        } else {
            self.offline.loaded(key, &result);
        }
        self.show(context);
    }

    fn on_save(&mut self, context: &mut Context, key: &str, result: StoreResult) {
        if key == pending::KEY {
            self.pending.stored(context, &result);
        } else if !key.starts_with(&kobo_sdk::cache_key("")) {
            self.offline.saved(context, key, &result);
        }
        self.show(context);
    }

    fn on_shelf(&mut self, context: &mut Context, name: &str, result: StoreResult) {
        if let Some(event) = self.offline.shelf(context, name, &result) {
            self.offline_event(context, event);
        }
        self.show(context);
    }

    fn on_action(&mut self, context: &mut Context, action: ActionId) {
        self.act(context, action);
        self.show(context);
    }

    fn on_held(&mut self, context: &mut Context, orientation: Option<kobo_ui::Orientation>) {
        if self.offline.held(context, orientation) {
            self.show(context);
        }
    }

    fn on_text_hold(&mut self, context: &mut Context, action: ActionId, hit: kobo_sdk::TextHit) {
        if self.current() == View::Reading {
            match self.offline.hold(context, action, hit) {
                Acted::Closed(id, file, tenths) => {
                    self.leave_reading();
                    if let Some(tenths) = tenths {
                        self.report_place(context, id, file, tenths);
                    }
                }
                Acted::Place(id, file, tenths) => self.report_place(context, id, file, tenths),
                Acted::Handled | Acted::Elsewhere => {}
            }
        }
        self.show(context);
    }

    fn on_task(&mut self, context: &mut Context, task: TaskId, outcome: TaskOutcome) {
        self.thumbs.lane_freed();
        if self.thumbs.owns(task) {
            let bytes = match &outcome {
                TaskOutcome::Completed(bytes) => Some(bytes.as_slice()),
                _ => None,
            };
            if self.thumbs.arrived(context, bytes) {
                self.show(context);
            }
            return;
        }
        if let Some(event) = self.offline.task(context, task, &outcome) {
            self.offline_event(context, event);
            self.show(context);
            return;
        }
        let Some(position) = self.tasks.iter().position(|(id, _)| *id == task) else {
            return;
        };
        let (_, awaiting) = self.tasks.remove(position);
        match awaiting {
            Awaiting::Start => self.started(context, &outcome),
            Awaiting::Nap => self.napped(context, &outcome),
            Awaiting::Poll => self.polled(context, outcome),
            Awaiting::Login => self.login_arrived(context, outcome),
            Awaiting::Me => self.me_arrived(context, &outcome),
            Awaiting::Page(page) => self.page_arrived(context, page, &outcome),
            Awaiting::Libraries => self.libraries_arrived(context, &outcome),
            Awaiting::Shelves => self.shelves_arrived(context, &outcome),
            Awaiting::Reading => self.home_arrived(context, Section::Reading, &outcome),
            Awaiting::Recent => self.home_arrived(context, Section::Recent, &outcome),
            Awaiting::ShelfBooks(id) => self.shelf_arrived(context, id, &outcome),
            Awaiting::KeptShelf(id) => self.kept_shelf_arrived(context, id, &outcome),
            Awaiting::Detail(id) => self.detail_arrived(context, id, &outcome),
            Awaiting::Change(..) => self.changed(context, &outcome),
        }
        self.start_later(context);
        self.show(context);
    }
}

impl App {
    /// Every tap, from whichever screen is up.
    fn act(&mut self, context: &mut Context, action: ActionId) {
        // The two text fields claim their own taps first.
        if self.entering {
            match self.address.handle(action) {
                Some(Typing::Submitted(text)) => self.server_typed(context, &text),
                Some(Typing::Cancelled) => {
                    self.entering = false;
                    self.address_note.clear();
                }
                _ => {}
            }
            return;
        }
        if self.light_action(context, action) {
            return;
        }
        if action == action_id("batch-stop") {
            self.stop_batch(context);
            return;
        }
        if self.searching {
            match self.search.handle(action) {
                Some(Typing::Submitted(text)) => {
                    self.searching = false;
                    self.search_for(context, &text);
                }
                Some(Typing::Cancelled) => self.searching = false,
                _ => {}
            }
            return;
        }
        if !self.signed_in() {
            if self.login.stage == login::Stage::Closed {
                self.signed_out_action(context, action);
            } else {
                self.login_action(context, action);
            }
            return;
        }
        if self.confirm.is_some() {
            self.confirm_action(context, action);
            return;
        }
        match self.current() {
            View::Reading => self.reading_action(context, action),
            View::Book => self.book_action(context, action),
            View::Libraries => self.libraries_action(context, action),
            View::Customise => self.customise_action(context, action),
            View::Words => self.words_action(context, action),
            View::Dictionaries => self.dictionaries_action(action),
            View::Home | View::Shelf => self.list_action(context, action),
        }
    }

    fn returned(&mut self, context: &mut Context) {
        if std::mem::take(&mut self.resume_sign_in) {
            self.begin_sign_in(context, None);
        } else if self.signed_in() {
            self.flush_changes(context);
        }
    }
}

fn main() -> ExitCode {
    kobo_sdk::run("grimmory", App::default()).map_or_else(
        |e| {
            eprintln!("grimmory: {e}");
            ExitCode::FAILURE
        },
        |()| ExitCode::SUCCESS,
    )
}
