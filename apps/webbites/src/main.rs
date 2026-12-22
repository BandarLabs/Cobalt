//! `WebBites` on the public Cobalt SDK: sign in by QR code, read your RSS feeds,
//! browse your bookmarks.
//!
//! The account key is minted on the website when you approve the QR code on
//! your phone. This app hands it straight to the runtime and never holds it
//! again: every request after that names the credential `webbites`, and the
//! runtime attaches the key to requests for `api.webbites.io` and nowhere else.
mod api;
mod kept;
mod model;
mod pending;
mod settings;
#[cfg(test)]
mod tests;
mod thumbs;

use api::{Mark, Pairing, Poll, Source};
use kept::{Heard, Keeper};
use kobo_bookview::positions::{self, Progress, KEY as READING};
use kobo_bookview::{BookView, Step};
use kobo_sdk::failure::Service;
use kobo_sdk::keyboard::{TextEntry, Typing};
use kobo_sdk::snapshot::{Snapshot, SnapshotEvent};
use kobo_sdk::{
    action_id, ActionId, BannerLevel, Context, DenyReason, DeviceRequest, DeviceResult, Glyph,
    KoboApp, Position, RowLead, Screen, ScreenBuilder, StoreResult, Task, TaskError, TaskId,
    TaskOutcome,
};
use model::{Bookmark, Cache, Detail, Item, Subscription};
use pending::Pending;
use settings::Settings;
use std::cell::RefCell;
use std::collections::{BTreeSet, VecDeque};
use std::process::ExitCode;
use thumbs::Thumbs;

/// Where a sign-out is remembered, so a restart does not sign back in.
const SESSION: &str = "session";
/// What replaces the key on sign-out. The runtime has no way for an app to
/// delete an account, so it is overwritten with a value no server accepts.
const SIGNED_OUT: &str = "signed-out";
const SNAPSHOT_LIMIT: usize = 768 * 1024;
/// An unread list that came back thin is followed up to this many pages, or
/// until it holds this many articles.
const FILL: usize = 10;
const MAX_HOPS: u8 = 3;
/// Failed polls tolerated in a row before the sign-in is given up.
const MAX_POLL_FAILURES: u8 = 5;
const POLICY_MISSING: &str =
    "This Cobalt does not know WebBites yet, so it will not keep a WebBites \
                              sign-in. Install a Cobalt build that includes the WebBites policy.";

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
enum Tab {
    #[default]
    Feeds,
    Unread,
    Later,
    Bookmarks,
    Account,
}

impl Tab {
    const ORDER: [Self; 5] = [
        Self::Feeds,
        Self::Unread,
        Self::Later,
        Self::Bookmarks,
        Self::Account,
    ];

    const fn action(self) -> &'static str {
        match self {
            Self::Feeds => "tab-feeds",
            Self::Unread => "tab-unread",
            Self::Later => "tab-later",
            Self::Bookmarks => "tab-bookmarks",
            Self::Account => "tab-account",
        }
    }

    const fn label(self) -> &'static str {
        match self {
            Self::Feeds => "Feeds",
            Self::Unread => "Unread",
            Self::Later => "Later",
            Self::Bookmarks => "Library",
            Self::Account => "Account",
        }
    }

    const fn title(self) -> &'static str {
        match self {
            Self::Feeds => "WebBites feeds",
            Self::Unread => "Unread",
            Self::Later => "Read later",
            Self::Bookmarks => "Library",
            Self::Account => "Account",
        }
    }

    const fn glyph(self) -> Glyph {
        match self {
            Self::Feeds => Glyph::Rss,
            Self::Unread => Glyph::News,
            Self::Later => Glyph::Download,
            Self::Bookmarks => Glyph::Bookmark,
            Self::Account => Glyph::Person,
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum View {
    Home,
    Feed,
    /// Waiting for an article to arrive.
    Opening,
    Reading,
    /// The switches about pictures.
    Options,
    /// How much is kept to read without Wi-Fi.
    Offline,
    /// One board's bookmarks, or everything saved.
    Board,
}

/// Where the sign-in has got to.
#[derive(Clone, Debug, Default)]
enum Auth {
    /// Waiting to hear whether this reader already holds a key.
    #[default]
    Checking,
    SignedOut,
    /// Asked the server for a code.
    Starting,
    /// The code is on screen and the phone is being waited for.
    Waiting(Waiting),
    /// The key was handed to the runtime; waiting for it to say it is kept.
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

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Listing {
    Unread,
    Later,
    Feed,
    Bookmarks,
    /// A board's bookmarks, a page at a time.
    Board,
}

/// What an outstanding request will answer.
#[derive(Clone, Debug, Eq, PartialEq)]
enum Awaiting {
    Start,
    Nap,
    Poll,
    /// The pages a sync is made of, one at a time.
    Sync,
    Page(Listing, u8),
    Detail(String),
    File(String),
    Change(String, Mark),
    MarkAll(Option<String>),
    /// A picture an open article names, by the name the article gave it.
    Figure(String),
    /// A board's list, fetched because the board was just kept offline.
    BoardKeep(String),
    /// A text note on its way to the account.
    Note(String),
    /// A feed's latest articles, fetched page by page because it was just kept
    /// offline: the feed, what has arrived so far, and the pages followed.
    FeedKeep(String, Vec<Item>, u8),
    /// An article's full text, asked for because its feed has extraction on.
    Extract(String),
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Part {
    Subscriptions,
    Unread,
    Later,
    Bookmarks,
    Boards,
    /// The `n`th board kept offline.
    Board(u8),
    /// The `n`th feed that is always kept offline.
    Feed(u8),
}

/// A sync in progress: which list is being gathered, and what has arrived.
#[derive(Debug)]
struct Syncing {
    part: Part,
    staged: Vec<Item>,
    hops: u8,
}

#[derive(Clone, Debug, Eq, PartialEq)]
enum Confirm {
    SignOut,
    MarkAll(Option<String>),
}

/// The feed whose articles are on screen.
#[derive(Debug, Default)]
struct FeedList {
    id: String,
    title: String,
    items: Vec<Item>,
    next: Option<String>,
}

/// The board whose bookmarks are on screen. An empty id is everything saved.
#[derive(Debug, Default)]
struct BoardList {
    id: String,
    name: String,
    items: Vec<Bookmark>,
    total: u32,
}

/// An article or saved bookmark being fetched for reading.
#[derive(Debug)]
struct Opening {
    title: String,
    detail: Option<Detail>,
    bookmark: bool,
    /// Its feed has full-text extraction on, so an article the service has
    /// not got to is asked for its full text before it is shown.
    extract: bool,
    /// The full text has been asked for already.
    extracted: bool,
}

/// The article or bookmark after the open one in its list.
#[derive(Clone, Debug)]
struct NextUp {
    id: String,
    title: String,
    bookmark: bool,
}

/// Three things the app is waiting on.
#[derive(Default)]
struct Latch {
    /// The cache holds what is true, whether it came from the store or a sync.
    cache_known: bool,
    /// The cache has changed since it was last handed to the store.
    dirty: bool,
    /// A sync is waiting for the queue of changes to be sent first.
    sync_when_sent: bool,
}

struct Row {
    action: String,
    title: String,
    summary: String,
    glyph: Glyph,
    menu: String,
    /// The article's id and lead picture, for a list that shows them.
    thumb: Option<(String, String)>,
}

#[derive(Default)]
struct App {
    auth: Auth,
    /// What the store and the runtime have said about this reader's account,
    /// until both have been heard.
    signed_out_flag: Option<bool>,
    key_present: Option<bool>,
    resume_sign_in: bool,
    tab: Tab,
    view: Option<View>,
    page: usize,
    pages: usize,
    cache: Cache,
    feed: FeedList,
    board: BoardList,
    /// The text of a new note, typed on the runtime's keyboard.
    note: TextEntry,
    opening: Option<Opening>,
    /// The row menu that is open, by article id.
    menu: Option<String>,
    confirm: Option<Confirm>,
    snapshot: Option<Snapshot>,
    latch: Latch,
    pending: Pending,
    progress: Progress,
    book: BookView,
    reading_id: Option<String>,
    reading_title: String,
    /// The reader has been turned past the last page: the end-of-article
    /// screen, with the way on to the next article, is up.
    ended: bool,
    /// What follows the open article in the list it was opened from.
    next_up: Option<NextUp>,
    returns_to: Option<View>,
    tasks: Vec<(TaskId, Awaiting)>,
    sync: Option<Syncing>,
    unreachable: bool,
    notice: Option<(BannerLevel, String)>,
    settings: Settings,
    thumbs: Thumbs,
    /// Articles kept on the reader for reading without Wi-Fi.
    kept: Keeper,
    /// The pictures the open article still has to fetch, and the page they
    /// are named against.
    figures: VecDeque<String>,
    figure_origin: String,
    /// The rows with a picture on the page last drawn: `(id, address)`.
    shown: RefCell<Vec<(String, String)>>,
}

fn service() -> Service<'static> {
    Service::new("WebBites").fixed_by("Open Account and sign in again.")
}

impl App {
    // --- Tasks ----------------------------------------------------------------

    fn spawn(&mut self, context: &mut Context, task: Task, awaiting: Awaiting) -> bool {
        let started = if matches!(task, Task::Sleep { .. }) {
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

    fn cancel_sign_in(&mut self, context: &mut Context) {
        self.cancel(context, |a| {
            matches!(a, Awaiting::Start | Awaiting::Nap | Awaiting::Poll)
        });
    }

    const fn signed_in(&self) -> bool {
        matches!(self.auth, Auth::SignedIn)
    }

    fn current(&self) -> View {
        self.view.unwrap_or(View::Home)
    }

    // --- Signing in -------------------------------------------------------------

    /// Decides what to show once the runtime and the store have both answered.
    fn decide(&mut self, context: &mut Context) {
        let (Some(key), Some(out)) = (self.key_present, self.signed_out_flag) else {
            return;
        };
        if !matches!(self.auth, Auth::Checking) {
            return;
        }
        if key && !out {
            self.auth = Auth::SignedIn;
            self.begin_sync(context);
        } else {
            self.begin_sign_in(context, None);
        }
    }

    fn begin_sign_in(&mut self, context: &mut Context, note: Option<(BannerLevel, String)>) {
        self.cancel_sign_in(context);
        self.notice = note;
        self.auth = Auth::Starting;
        if !self.spawn(context, api::device_start(), Awaiting::Start) {
            self.auth = Auth::SignedOut;
        }
    }

    fn signed_out(&mut self, note: &str, level: BannerLevel) {
        self.notice = Some((level, note.into()));
        self.auth = Auth::SignedOut;
    }

    fn started(&mut self, context: &mut Context, outcome: &TaskOutcome) {
        match outcome {
            TaskOutcome::Completed(bytes) => match api::parse_device_start(bytes) {
                Ok(pairing) => {
                    let polls_left = pairing.expires_in / pairing.interval + 1;
                    self.auth = Auth::Waiting(Waiting {
                        pairing,
                        polls_left,
                        failures: 0,
                    });
                    self.wait_then_poll(context);
                }
                Err(error) => self.signed_out(error.message(), BannerLevel::Error),
            },
            TaskOutcome::Failed(error) => {
                let problem = service().explain(*error);
                self.signed_out(
                    &format!("Could not get a sign-in code. {}", problem.message),
                    problem.level(),
                );
            }
            TaskOutcome::Cancelled => self.auth = Auth::SignedOut,
        }
    }

    fn wait_then_poll(&mut self, context: &mut Context) {
        let Auth::Waiting(waiting) = &self.auth else {
            return;
        };
        let seconds = waiting.pairing.interval;
        self.spawn(context, Task::Sleep { seconds }, Awaiting::Nap);
    }

    fn napped(&mut self, context: &mut Context, outcome: &TaskOutcome) {
        let Auth::Waiting(waiting) = &self.auth else {
            return;
        };
        if matches!(outcome, TaskOutcome::Cancelled) {
            return;
        }
        let task = api::device_poll(&waiting.pairing.device_code);
        self.spawn(context, task, Awaiting::Poll);
    }

    fn polled(&mut self, context: &mut Context, mut outcome: TaskOutcome) {
        let Auth::Waiting(waiting) = &mut self.auth else {
            return;
        };
        let answer = match &mut outcome {
            TaskOutcome::Completed(bytes) => {
                let answer = api::parse_poll(bytes).ok();
                // The reply may carry the key: do not leave it lying in memory.
                bytes.fill(0);
                answer
            }
            TaskOutcome::Failed(_) => None,
            TaskOutcome::Cancelled => return,
        };
        let outcome = &outcome;
        match answer {
            Some(Poll::Approved(key)) => {
                // Straight to the runtime, and out of this app's hands.
                context
                    .secrets()
                    .set_server(api::SECRET, api::API, key.into_string());
                self.auth = Auth::Saving(Saving::SignIn);
            }
            Some(Poll::Denied) => self.signed_out(
                "The sign-in was declined on your phone. Show a new code to try again.",
                BannerLevel::Attention,
            ),
            Some(Poll::Expired) => self.signed_out(
                "That code expired. Show a new code to try again.",
                BannerLevel::Attention,
            ),
            Some(Poll::Pending) | None => {
                waiting.failures = if answer.is_some() {
                    0
                } else {
                    waiting.failures + 1
                };
                waiting.polls_left = waiting.polls_left.saturating_sub(1);
                if waiting.polls_left == 0 {
                    self.signed_out(
                        "That code expired. Show a new code to try again.",
                        BannerLevel::Attention,
                    );
                } else if waiting.failures >= MAX_POLL_FAILURES {
                    let message = match outcome {
                        TaskOutcome::Failed(error) => service().explain(*error).message,
                        _ => "WebBites did not answer.".into(),
                    };
                    self.signed_out(
                        &format!("The sign-in stopped. {message}"),
                        BannerLevel::Attention,
                    );
                } else {
                    self.wait_then_poll(context);
                }
            }
        }
    }

    /// The runtime's answer to saving or replacing the key.
    fn saved_key(&mut self, context: &mut Context, saving: Saving, result: &DeviceResult) {
        match (saving, result) {
            (Saving::SignIn, DeviceResult::Done) => {
                context.store().forget(SESSION);
                self.signed_out_flag = Some(false);
                self.key_present = Some(true);
                self.cache = Cache::default();
                self.latch.cache_known = true;
                self.notice = None;
                self.tab = Tab::Feeds;
                self.view = None;
                self.auth = Auth::SignedIn;
                self.keep_cache(context);
                self.begin_sync(context);
            }
            (Saving::SignIn, DeviceResult::Denied(_)) => {
                self.signed_out(POLICY_MISSING, BannerLevel::Error);
            }
            (Saving::SignIn, _) => self.signed_out(
                "The sign-in could not be saved on this Kobo. Show a new code to try again.",
                BannerLevel::Error,
            ),
            (Saving::SignOut, result) => {
                let note = if matches!(result, DeviceResult::Done) {
                    "You are signed out of WebBites on this Kobo."
                } else {
                    "Signed out here, but the old sign-in could not be replaced. Sign in again to be sure."
                };
                self.signed_out(note, BannerLevel::Info);
            }
        }
    }

    fn on_key_check(&mut self, context: &mut Context, result: &DeviceResult) {
        match result {
            DeviceResult::Secrets { present } => {
                self.key_present = Some(present.iter().any(|name| name == api::SECRET));
                self.decide(context);
            }
            DeviceResult::Denied(DenyReason::PolicyRejected | DenyReason::NotDeclared) => {
                self.auth = Auth::SignedOut;
                self.notice = Some((BannerLevel::Error, POLICY_MISSING.into()));
            }
            _ => {
                self.key_present = Some(false);
                self.decide(context);
            }
        }
    }

    /// The service no longer accepts the key, so it is as good as gone.
    fn sign_in_lost(&mut self, context: &mut Context) {
        // Two answers can arrive refused together; the second finds the code
        // already on screen and must not replace it.
        if !self.signed_in() {
            return;
        }
        self.forget_account(context);
        context.store().save(SESSION, b"out".to_vec());
        self.signed_out_flag = Some(true);
        self.begin_sign_in(
            context,
            Some((
                BannerLevel::Attention,
                "WebBites no longer accepts this sign-in. Scan the code to sign in again.".into(),
            )),
        );
    }

    fn forget_account(&mut self, context: &mut Context) {
        self.cancel(context, |_| true);
        self.kept.clear(context);
        self.sync = None;
        self.latch.sync_when_sent = false;
        self.close_reading(context);
        self.cache = Cache::default();
        self.feed = FeedList::default();
        self.board = BoardList::default();
        self.note.close();
        self.opening = None;
        self.menu = None;
        self.confirm = None;
        self.view = None;
        self.page = 0;
        self.tab = Tab::Feeds;
        self.pending.clear(context);
        self.keep_cache(context);
    }

    fn sign_out(&mut self, context: &mut Context) {
        self.forget_account(context);
        context.store().save(SESSION, b"out".to_vec());
        self.signed_out_flag = Some(true);
        self.notice = None;
        // The runtime has no call to delete a key, so the key is replaced by
        // one that opens nothing. Revoking the real one is done on the website.
        context
            .secrets()
            .set_server(api::SECRET, api::API, SIGNED_OUT);
        self.auth = Auth::Saving(Saving::SignOut);
    }

    // --- The cache --------------------------------------------------------------

    fn open_snapshot(&mut self, context: &mut Context) {
        let snapshot =
            Snapshot::new(&format!("webbites-cache-v1:{}", api::API)).at_most(SNAPSHOT_LIMIT);
        snapshot.start(context);
        self.snapshot = Some(snapshot);
    }

    fn snapshot_event(&mut self, context: &mut Context, event: Option<SnapshotEvent>) {
        match event {
            Some(SnapshotEvent::Loaded) => {
                if !self.latch.cache_known {
                    if let Some(cache) = self
                        .snapshot
                        .as_ref()
                        .and_then(|s| s.bytes.as_deref())
                        .and_then(Cache::decode)
                    {
                        self.cache = cache;
                    }
                    self.latch.cache_known = true;
                }
                self.try_save(context);
            }
            Some(SnapshotEvent::Saved) => self.try_save(context),
            Some(SnapshotEvent::Failed) => {
                self.notice = Some((
                    BannerLevel::Error,
                    "Your feeds could not be saved or opened. Retry saving before closing.".into(),
                ));
            }
            None => {}
        }
    }

    /// Saves the cache as it is now, as soon as the store is free to. From
    /// here on what is held wins over whatever the store had from before.
    fn keep_cache(&mut self, context: &mut Context) {
        self.latch.dirty = true;
        self.latch.cache_known = true;
        self.try_save(context);
    }

    fn try_save(&mut self, context: &mut Context) {
        if !self.latch.dirty {
            return;
        }
        let bytes = self.encoded_cache();
        if self
            .snapshot
            .as_mut()
            .is_some_and(|snapshot| snapshot.save(context, bytes))
        {
            self.latch.dirty = false;
        }
    }

    /// The cache as it is written: whole, unless it would not fit, in which
    /// case the longest lists give up their oldest rows first.
    fn encoded_cache(&self) -> Vec<u8> {
        let mut cache = self.cache.clone();
        loop {
            let bytes = cache.encode();
            if bytes.len() <= SNAPSHOT_LIMIT {
                return bytes;
            }
            let longest = cache
                .feed_lists
                .iter()
                .map(|(_, items)| items.len())
                .chain([cache.bookmarks.len(), cache.unread.len(), cache.later.len()])
                .max()
                .unwrap_or(0);
            if longest <= 1 {
                return Cache::default().encode();
            }
            let keep = longest / 2;
            cache.bookmarks.truncate(keep);
            cache.unread.truncate(keep);
            cache.later.truncate(keep);
            for (_, items) in &mut cache.feed_lists {
                items.truncate(keep);
            }
            cache.unread_next = None;
            cache.later_next = None;
            cache.bookmarks_next = None;
        }
    }

    fn retryable(&self) -> bool {
        self.snapshot.as_ref().is_some_and(Snapshot::retryable)
            || self.pending.failed
            || self.progress.failed
    }

    fn retry(&mut self, context: &mut Context) {
        if let Some(snapshot) = &mut self.snapshot {
            snapshot.retry(context);
        }
        if self.pending.failed {
            self.pending.retry(context);
        }
        if self.progress.failed {
            self.progress.retry(context);
        }
        self.notice = None;
    }

    // --- Syncing ----------------------------------------------------------------

    /// Sends what was changed here, then fetches what is there now.
    ///
    /// Changes go first: a sync that ran before them would download the state
    /// they are about to change and show the reader their own tap undone.
    fn begin_sync(&mut self, context: &mut Context) {
        if !self.signed_in() || self.sync.is_some() {
            return;
        }
        // The queue of unsent changes may still be on its way from the store.
        if !self.pending.ready() && !self.pending.failed {
            self.latch.sync_when_sent = true;
            return;
        }
        if !self.pending.is_empty() {
            self.latch.sync_when_sent = true;
            self.unreachable = false;
            self.notice = Some((BannerLevel::Info, "Sending your changes first…".into()));
            if !self.flush_changes(context) && !self.has(|a| matches!(a, Awaiting::Change(..))) {
                self.latch.sync_when_sent = false;
                self.notice = Some((
                    BannerLevel::Attention,
                    "Your changes could not be sent yet. Try Sync again.".into(),
                ));
            }
            return;
        }
        self.unreachable = false;
        self.notice = Some((BannerLevel::Info, "Syncing…".into()));
        self.sync = Some(Syncing {
            part: Part::Subscriptions,
            staged: Vec::new(),
            hops: 0,
        });
        if !self.spawn(context, api::subscriptions(), Awaiting::Sync) {
            self.sync = None;
        }
    }

    #[allow(clippy::too_many_lines)]
    fn synced(&mut self, context: &mut Context, outcome: &TaskOutcome) {
        let Some(mut syncing) = self.sync.take() else {
            return;
        };
        let softened = matches!(syncing.part, Part::Boards | Part::Board(_))
            .then(|| refusal_as_missing(outcome))
            .flatten();
        let outcome = softened.as_ref().unwrap_or(outcome);
        let TaskOutcome::Completed(bytes) = outcome else {
            if matches!(syncing.part, Part::Boards | Part::Board(_) | Part::Feed(_))
                && !matches!(
                    outcome,
                    TaskOutcome::Failed(TaskError::Unauthorized) | TaskOutcome::Cancelled
                )
            {
                self.sync_done(context);
                return;
            }
            self.sync_failed(context, syncing.part, outcome);
            return;
        };
        match syncing.part {
            Part::Subscriptions => match api::parse_subscriptions(bytes) {
                Ok((subs, total)) => {
                    self.cache.subs = subs;
                    self.cache.total_unread = total;
                    // A feed that is gone is not kept any more.
                    let subs = &self.cache.subs;
                    self.cache
                        .offline_feeds
                        .retain(|id| subs.iter().any(|sub| sub.id == *id));
                    self.cache
                        .feed_lists
                        .retain(|(id, _)| subs.iter().any(|sub| sub.id == *id));
                    self.next_part(context, Part::Unread);
                }
                Err(error) => self.notice = Some((BannerLevel::Error, error.message().into())),
            },
            Part::Unread | Part::Later => match api::parse_items(bytes) {
                Ok(page) => {
                    for item in page.items {
                        if syncing.staged.iter().all(|held| held.id != item.id) {
                            syncing.staged.push(item);
                        }
                    }
                    let unread = syncing.part == Part::Unread;
                    // A thin page with more behind it is followed, so the list
                    // is not empty only because the first rows were all read.
                    if page.next.is_some() && syncing.staged.len() < FILL && syncing.hops < MAX_HOPS
                    {
                        syncing.hops += 1;
                        let source = if unread {
                            Source::Unread
                        } else {
                            Source::Later
                        };
                        let task = api::items(&source, page.next.as_deref());
                        self.sync = Some(syncing);
                        if !self.spawn(context, task, Awaiting::Sync) {
                            self.sync = None;
                        }
                    } else if unread {
                        self.cache.unread = syncing.staged;
                        self.cache.unread_next = page.next;
                        self.next_part(context, Part::Later);
                    } else {
                        self.cache.later = syncing.staged;
                        self.cache.later_next = page.next;
                        self.next_part(context, Part::Bookmarks);
                    }
                }
                Err(error) => self.notice = Some((BannerLevel::Error, error.message().into())),
            },
            Part::Bookmarks => match api::parse_bookmarks(bytes) {
                Ok(page) => {
                    self.cache.bookmarks = page.items;
                    self.cache.bookmarks_next = page.next;
                    self.next_part(context, Part::Boards);
                }
                Err(error) => {
                    self.notice = Some((BannerLevel::Error, error.message().into()));
                    self.keep_cache(context);
                }
            },
            Part::Boards => match api::parse_boards(bytes) {
                Ok(boards) => {
                    self.cache.boards = boards;
                    // A board that is gone is not kept any more.
                    let known: Vec<String> =
                        self.cache.boards.iter().map(|b| b.id.clone()).collect();
                    self.cache.offline.retain(|id| known.contains(id));
                    self.cache.board_lists.retain(|(id, _)| known.contains(id));
                    self.next_part(context, Part::Board(0));
                }
                Err(_) => self.sync_done(context),
            },
            Part::Board(at) => {
                if let (Ok((items, _)), Some(id)) = (
                    api::parse_board_page(bytes),
                    self.cache.offline.get(usize::from(at)).cloned(),
                ) {
                    self.cache.board_lists.retain(|(held, _)| *held != id);
                    self.cache.board_lists.push((id, items));
                }
                self.next_part(context, Part::Board(at + 1));
            }
            Part::Feed(at) => {
                let id = self.cache.offline_feeds.get(usize::from(at)).cloned();
                if let (Ok(page), Some(id)) = (api::parse_items(bytes), id) {
                    for item in page.items {
                        if syncing.staged.iter().all(|held| held.id != item.id) {
                            syncing.staged.push(item);
                        }
                    }
                    // A feed is followed page by page up to what is kept of it.
                    if page.next.is_some()
                        && syncing.staged.len() < model::MAX_FEED_ITEMS
                        && syncing.hops < MAX_HOPS
                    {
                        syncing.hops += 1;
                        let task = api::items(&Source::Feed(id), page.next.as_deref());
                        self.sync = Some(syncing);
                        if !self.spawn(context, task, Awaiting::Sync) {
                            self.sync = None;
                        }
                        return;
                    }
                    self.cache.feed_lists.retain(|(held, _)| *held != id);
                    syncing.staged.truncate(model::MAX_FEED_ITEMS);
                    self.cache.feed_lists.push((id, syncing.staged));
                }
                self.next_part(context, Part::Feed(at + 1));
            }
        }
    }

    fn next_part(&mut self, context: &mut Context, part: Part) {
        let task = match part {
            Part::Unread => api::items(&Source::Unread, None),
            Part::Later => api::items(&Source::Later, None),
            Part::Bookmarks => api::bookmarks(None),
            Part::Boards => api::boards(),
            Part::Board(at) => {
                let Some(id) = self.cache.offline.get(usize::from(at)) else {
                    self.next_part(context, Part::Feed(0));
                    return;
                };
                api::board_bookmarks(id, 50, 0)
            }
            Part::Feed(at) => {
                let Some(id) = self.cache.offline_feeds.get(usize::from(at)) else {
                    self.sync_done(context);
                    return;
                };
                api::items(&Source::Feed(id.clone()), None)
            }
            Part::Subscriptions => return,
        };
        self.sync = Some(Syncing {
            part,
            staged: Vec::new(),
            hops: 0,
        });
        if !self.spawn(context, task, Awaiting::Sync) {
            self.sync = None;
        }
    }

    fn sync_done(&mut self, context: &mut Context) {
        self.notice = Some((BannerLevel::Success, "Synced.".into()));
        self.page = 0;
        self.keep_cache(context);
        self.keep_offline(context);
    }

    /// Keeps on the reader the latest unread and read-later articles, as many
    /// and as recent as the reader chose, and nothing of them when it did not;
    /// then the latest of each feed that is always kept, which the limit does
    /// not count; then the bookmarks of the boards kept.
    fn keep_offline(&mut self, context: &mut Context) {
        // An empty list is a cache not read yet, not a reason to throw away
        // what is kept.
        if self.cache.unread.is_empty()
            && self.cache.later.is_empty()
            && self.cache.board_lists.is_empty()
            && self.cache.feed_lists.is_empty()
        {
            return;
        }
        let mut ids = self.offline_wanted();
        // Those of a feed with extraction on are asked for their full text.
        let extract: BTreeSet<String> = ids
            .iter()
            .filter(|id| self.article_extracts(id))
            .cloned()
            .collect();
        ids.extend(
            self.cache
                .board_lists
                .iter()
                .filter(|(id, _)| self.cache.offline.contains(id))
                .flat_map(|(_, items)| items)
                .map(|bookmark| kept::bookmark_key(&bookmark.id))
                .take(kept::MOST_BOOKMARKS),
        );
        self.kept.want(context, &ids, extract, self.settings.images);
    }

    /// The articles to keep, newest first: the latest ones, as many and as
    /// recent as chosen, and then the latest of each feed that is always kept.
    fn offline_wanted(&self) -> Vec<String> {
        let mut ids: Vec<String> = Vec::new();
        if self.settings.offline {
            let now = now_millis();
            let mut latest: Vec<&Item> = self
                .cache
                .later
                .iter()
                .chain(&self.cache.unread)
                .filter(|item| within_days(&item.published, self.settings.max_age_days, now))
                .collect();
            // Newest first, whichever list an article came in on.
            latest.sort_by(|a, b| b.published.cmp(&a.published));
            for item in latest {
                if ids.len() < usize::from(self.settings.keep_latest) && !ids.contains(&item.id) {
                    ids.push(item.id.clone());
                }
            }
        }
        for (feed, items) in &self.cache.feed_lists {
            if self.cache.offline_feeds.contains(feed) {
                for item in items.iter().take(model::MAX_FEED_ITEMS) {
                    if !ids.contains(&item.id) {
                        ids.push(item.id.clone());
                    }
                }
            }
        }
        ids
    }

    /// Whether the owner has full-text extraction on for this feed.
    fn feed_extracts(&self, feed_id: &str) -> bool {
        self.cache
            .subs
            .iter()
            .any(|sub| sub.id == feed_id && sub.extraction)
    }

    /// Whether this article's feed has full-text extraction on.
    fn article_extracts(&self, id: &str) -> bool {
        self.feed
            .items
            .iter()
            .chain(&self.cache.unread)
            .chain(&self.cache.later)
            .chain(self.cache.feed_lists.iter().flat_map(|(_, items)| items))
            .find(|item| item.id == id)
            .is_some_and(|item| self.feed_extracts(&item.feed_id))
    }

    fn sync_failed(&mut self, context: &mut Context, part: Part, outcome: &TaskOutcome) {
        if matches!(outcome, TaskOutcome::Cancelled) {
            self.notice = None;
            return;
        }
        self.unreachable = true;
        self.say(
            context,
            outcome,
            match part {
                Part::Subscriptions => "Could not sync.",
                _ => "Synced only in part.",
            },
        );
        if part != Part::Subscriptions && self.signed_in() {
            // What did arrive is worth keeping over what was saved before.
            self.keep_cache(context);
        }
    }

    /// Puts the words for a failed task on screen, after `lead`. A refused key
    /// has already ended the sign-in and said so, so it adds nothing.
    fn say(&mut self, context: &mut Context, outcome: &TaskOutcome, lead: &str) {
        if let Some((level, message)) = self.problem(context, outcome) {
            self.notice = Some((level, format!("{lead} {message}")));
        }
    }

    /// The words for a failed task. A refused key ends the sign-in instead.
    fn problem(
        &mut self,
        context: &mut Context,
        outcome: &TaskOutcome,
    ) -> Option<(BannerLevel, String)> {
        match outcome {
            TaskOutcome::Failed(TaskError::Unauthorized) => {
                self.sign_in_lost(context);
                None
            }
            TaskOutcome::Failed(error) => {
                let problem = service().explain(*error);
                Some((problem.level(), problem.message))
            }
            _ => None,
        }
    }

    // --- Changes ----------------------------------------------------------------

    /// Sends the change at the head of the queue, if there is one to send.
    fn flush_changes(&mut self, context: &mut Context) -> bool {
        if !self.signed_in() || self.has(|a| matches!(a, Awaiting::Change(..))) {
            return false;
        }
        let Some((id, mark)) = self.pending.next_change() else {
            return false;
        };
        if self.spawn(context, api::mark(&id, mark), Awaiting::Change(id, mark)) {
            self.pending.begin();
            return true;
        }
        false
    }

    /// Records a change here at once, and sends it when it can be.
    fn change(&mut self, context: &mut Context, id: &str, mark: Mark) {
        if !self.pending.push(context, id, mark) {
            self.notice = Some((
                BannerLevel::Error,
                "This Kobo cannot hold more unsent changes. Sync first.".into(),
            ));
            return;
        }
        match mark {
            Mark::Read => {
                self.cache.set_read(id, true);
                self.feed_read(id, true);
            }
            Mark::Unread => {
                self.cache.set_read(id, false);
                self.feed_read(id, false);
            }
            Mark::Later => {
                self.cache.set_later(id, true);
                self.feed_later(id, true);
            }
            Mark::NotLater => {
                self.cache.set_later(id, false);
                self.feed_later(id, false);
            }
        }
        self.keep_cache(context);
        self.flush_changes(context);
    }

    fn feed_read(&mut self, id: &str, read: bool) {
        for item in self.feed.items.iter_mut().filter(|item| item.id == id) {
            if item.read != read {
                item.read = read;
                // A feed's own count follows its list when the cache has not
                // seen the article.
                if self.cache.unread.iter().all(|held| held.id != id) {
                    self.cache.adjust(&item.feed_id, if read { -1 } else { 1 });
                }
            }
        }
    }

    fn feed_later(&mut self, id: &str, later: bool) {
        for item in self.feed.items.iter_mut().filter(|item| item.id == id) {
            item.later = later;
        }
    }

    fn changed(&mut self, context: &mut Context, outcome: &TaskOutcome) {
        match outcome {
            TaskOutcome::Completed(_) => {
                self.pending.applied(context);
                self.unreachable = false;
            }
            // The article is gone, or no longer ours: sending it again cannot help.
            TaskOutcome::Failed(TaskError::NotFound) => {
                self.pending.dropped(context);
            }
            TaskOutcome::Failed(TaskError::Unauthorized) => {
                self.pending.unresolved();
                self.sign_in_lost(context);
                return;
            }
            TaskOutcome::Failed(_) | TaskOutcome::Cancelled => {
                self.pending.unresolved();
                self.unreachable = !matches!(outcome, TaskOutcome::Cancelled);
                self.latch.sync_when_sent = false;
                // The count of changes still waiting says it better.
                self.notice = None;
                return;
            }
        }
        if !self.flush_changes(context) && self.pending.is_empty() && self.latch.sync_when_sent {
            self.latch.sync_when_sent = false;
            self.begin_sync(context);
        }
    }

    fn mark_all_read(&mut self, context: &mut Context, feed: Option<String>) {
        if !self.pending.is_empty() {
            self.notice = Some((
                BannerLevel::Info,
                "Sync first, so your other changes are sent before this one.".into(),
            ));
            return;
        }
        if self.spawn(
            context,
            api::mark_all_read(feed.as_deref()),
            Awaiting::MarkAll(feed),
        ) {
            self.notice = Some((BannerLevel::Info, "Marking everything read…".into()));
        }
    }

    fn marked_all(&mut self, context: &mut Context, feed: Option<&str>, outcome: &TaskOutcome) {
        if matches!(outcome, TaskOutcome::Completed(_)) {
            self.cache.mark_all_read(feed);
            // The reply can arrive after the reader opened another feed.
            for item in &mut self.feed.items {
                if feed.is_none_or(|feed| item.feed_id == feed) {
                    item.read = true;
                }
            }
            self.notice = Some((BannerLevel::Success, "Marked as read.".into()));
            self.keep_cache(context);
        } else {
            self.notice = None;
            self.say(context, outcome, "Nothing was marked.");
        }
    }

    // --- Lists ------------------------------------------------------------------

    fn open_feed(&mut self, context: &mut Context, subscription: &Subscription) {
        self.feed = FeedList {
            id: subscription.id.clone(),
            title: subscription.title.clone(),
            items: Vec::new(),
            next: None,
        };
        self.view = Some(View::Feed);
        self.page = 0;
        self.menu = None;
        self.cancel(context, |a| matches!(a, Awaiting::Page(Listing::Feed, _)));
        let task = api::items(&Source::Feed(subscription.id.clone()), None);
        if !self.spawn(context, task, Awaiting::Page(Listing::Feed, 0)) {
            self.feed.items = self.cached_feed_items();
        }
    }

    /// What this reader already holds of the open feed, for when it is offline.
    fn cached_feed_items(&self) -> Vec<Item> {
        self.cache
            .unread
            .iter()
            .filter(|item| item.feed_id == self.feed.id)
            .cloned()
            .collect()
    }

    fn load_more(&mut self, context: &mut Context, listing: Listing) {
        if self.has(|a| matches!(a, Awaiting::Page(held, _) if *held == listing)) {
            return;
        }
        let task = match listing {
            Listing::Unread => api::items(&Source::Unread, self.cache.unread_next.as_deref()),
            Listing::Later => api::items(&Source::Later, self.cache.later_next.as_deref()),
            Listing::Feed => api::items(
                &Source::Feed(self.feed.id.clone()),
                self.feed.next.as_deref(),
            ),
            Listing::Bookmarks => api::bookmarks(self.cache.bookmarks_next.as_deref()),
            Listing::Board => api::board_bookmarks(
                &self.board.id,
                25,
                u32::try_from(self.board.items.len()).unwrap_or(0),
            ),
        };
        if self.spawn(context, task, Awaiting::Page(listing, 0)) {
            self.notice = Some((BannerLevel::Info, "Loading more…".into()));
        }
    }

    fn paged(&mut self, context: &mut Context, listing: Listing, hops: u8, outcome: &TaskOutcome) {
        let softened = (listing == Listing::Board)
            .then(|| refusal_as_missing(outcome))
            .flatten();
        let outcome = softened.as_ref().unwrap_or(outcome);
        let TaskOutcome::Completed(bytes) = outcome else {
            if listing == Listing::Feed && self.feed.items.is_empty() {
                self.feed.items = self.cached_feed_items();
            }
            self.unreachable = matches!(outcome, TaskOutcome::Failed(_));
            self.notice = None;
            self.say(context, outcome, "Could not load the list.");
            return;
        };
        self.notice = None;
        if listing == Listing::Board {
            match api::parse_board_page(bytes) {
                Ok((items, total)) => {
                    for bookmark in items {
                        if self.board.items.iter().all(|held| held.id != bookmark.id) {
                            self.board.items.push(bookmark);
                        }
                    }
                    self.board.total = total;
                }
                Err(error) => self.notice = Some((BannerLevel::Error, error.message().into())),
            }
            return;
        }
        if listing == Listing::Bookmarks {
            match api::parse_bookmarks(bytes) {
                Ok(page) => {
                    for bookmark in page.items {
                        if self
                            .cache
                            .bookmarks
                            .iter()
                            .all(|held| held.id != bookmark.id)
                        {
                            self.cache.bookmarks.push(bookmark);
                        }
                    }
                    self.cache.bookmarks.truncate(model::MAX_BOOKMARKS);
                    self.cache.bookmarks_next = page.next;
                    self.keep_cache(context);
                }
                Err(error) => self.notice = Some((BannerLevel::Error, error.message().into())),
            }
            return;
        }
        let page = match api::parse_items(bytes) {
            Ok(page) => page,
            Err(error) => {
                self.notice = Some((BannerLevel::Error, error.message().into()));
                return;
            }
        };
        let fresh = {
            let held = match listing {
                Listing::Unread => &mut self.cache.unread,
                Listing::Later => &mut self.cache.later,
                _ => &mut self.feed.items,
            };
            let before = held.len();
            for item in page.items {
                if held.iter().all(|old| old.id != item.id) && held.len() < model::MAX_ITEMS {
                    held.push(item);
                }
            }
            held.len() - before
        };
        let next = page.next;
        match listing {
            Listing::Unread => self.cache.unread_next.clone_from(&next),
            Listing::Later => self.cache.later_next.clone_from(&next),
            _ => self.feed.next.clone_from(&next),
        }
        if listing != Listing::Feed {
            self.keep_cache(context);
        }
        // A page of articles already read here, or of none, is not the end.
        if fresh == 0 && next.is_some() && hops < MAX_HOPS {
            let source = match listing {
                Listing::Unread => Source::Unread,
                Listing::Later => Source::Later,
                _ => Source::Feed(self.feed.id.clone()),
            };
            self.spawn(
                context,
                api::items(&source, next.as_deref()),
                Awaiting::Page(listing, hops + 1),
            );
        }
    }

    // --- Reading ----------------------------------------------------------------

    fn open_article(&mut self, context: &mut Context, id: &str, title: &str) {
        self.menu = None;
        self.cancel(context, |a| {
            matches!(
                a,
                Awaiting::Detail(_) | Awaiting::File(_) | Awaiting::Extract(_)
            )
        });
        self.next_up = self.article_after(id);
        self.returns_to = Some(self.current());
        self.opening = Some(Opening {
            title: title.to_owned(),
            detail: None,
            bookmark: false,
            extract: self.article_extracts(id),
            extracted: false,
        });
        self.view = Some(View::Opening);
        // A kept copy opens with no network at all; the read mark is queued
        // all the same.
        if self.kept.open(context, id) {
            self.change(context, id, Mark::Read);
        } else {
            self.fetch_article(context, id);
        }
    }

    fn fetch_article(&mut self, context: &mut Context, id: &str) {
        if !self.spawn(context, api::item(id), Awaiting::Detail(id.to_owned())) {
            self.leave_article(context);
        }
    }

    /// A kept article, read back from the shelf.
    fn kept_arrived(
        &mut self,
        context: &mut Context,
        id: &str,
        kept: kobo_bookview::offline::Kept,
    ) {
        if self.current() != View::Opening {
            return;
        }
        let reading = positions::identity(&match id.strip_prefix("bm:") {
            Some(bookmark) => reading_name(bookmark, true),
            None => reading_name(id, false),
        });
        let mut memory = self.progress.memory(&reading);
        // The top bar stays up while reading, whatever an older record says.
        memory.full_page = false;
        let origin = kept.origin.clone();
        if !self.book.open_kept(context, kept, memory) {
            self.fetch_article(context, id);
            return;
        }
        self.reading_id = Some(reading);
        if let Some(opening) = self.opening.take() {
            self.reading_title = opening.title;
        }
        self.view = Some(View::Reading);
        self.keep_position(context);
        if self.settings.images {
            // Whatever the kept copy lacks is asked for the way an open page
            // asks, and stays a caption when the radio is off.
            self.start_figures(context, &origin);
        }
    }

    fn detail_arrived(&mut self, context: &mut Context, id: &str, outcome: &TaskOutcome) {
        if self.current() != View::Opening {
            return;
        }
        let bookmark = self
            .opening
            .as_ref()
            .is_some_and(|opening| opening.bookmark);
        let parsed = match outcome {
            TaskOutcome::Completed(bytes) if bookmark => api::parse_bookmark_detail(bytes),
            TaskOutcome::Completed(bytes) => api::parse_detail(bytes),
            _ if bookmark => {
                // Offline, or the service said no: what the list held of the
                // bookmark is still worth reading.
                self.open_held_bookmark(context, id);
                return;
            }
            _ => {
                self.leave_article(context);
                self.say(context, outcome, "This article could not be opened.");
                return;
            }
        };
        let detail = match parsed {
            Ok(detail) => detail,
            Err(error) => {
                self.leave_article(context);
                self.notice = Some((BannerLevel::Error, error.message().into()));
                return;
            }
        };
        // A feed with extraction on that the service has not got to yet is
        // asked for the full text now, so the feed's own short body is not
        // what is read. What the feed sent is the fallback if that fails.
        let wanted = self
            .opening
            .as_ref()
            .is_some_and(|opening| opening.extract && !opening.extracted);
        if !bookmark
            && wanted
            && detail.extracted_url.is_none()
            && detail.extracted_text.trim().is_empty()
        {
            if let Some(opening) = &mut self.opening {
                opening.extracted = true;
                opening.detail = Some(detail.clone());
            }
            // Not retried: a feed that cannot be extracted is read as sent.
            if let Some(task) = context.spawn(api::extract(id)) {
                self.tasks.push((task, Awaiting::Extract(id.to_owned())));
                return;
            }
        }
        self.open_detail(context, id, detail, bookmark);
    }

    /// The full text was asked for. Whatever the service said, the article is
    /// read again; if that cannot be asked, the feed's own body is read.
    fn extract_arrived(&mut self, context: &mut Context, id: &str, outcome: &TaskOutcome) {
        if self.current() != View::Opening {
            return;
        }
        if matches!(outcome, TaskOutcome::Completed(_))
            && self.spawn(context, api::item(id), Awaiting::Detail(id.to_owned()))
        {
            return;
        }
        let held = self
            .opening
            .as_mut()
            .and_then(|opening| opening.detail.take());
        match held {
            Some(detail) => self.open_detail(context, id, detail, false),
            None => self.leave_article(context),
        }
    }

    /// Opens an article whose detail has arrived: marks it read, then fetches
    /// its extracted file or shows what there is.
    fn open_detail(&mut self, context: &mut Context, id: &str, detail: Detail, bookmark: bool) {
        // Opening an article is what marks it read, the way it does in every
        // feed reader, and it is queued here so an article read on a train
        // is already waiting when the Wi-Fi returns. A bookmark has no such mark.
        if !bookmark {
            self.change(context, id, Mark::Read);
        }
        if let Some(url) = detail.extracted_url.clone() {
            if let Some(opening) = &mut self.opening {
                opening.detail = Some(detail);
            }
            if !self.spawn(context, api::file(&url), Awaiting::File(id.to_owned())) {
                self.finish_open(context, None);
            }
        } else {
            self.opening = Some(Opening {
                title: detail.title.clone(),
                detail: Some(detail),
                bookmark,
                extract: false,
                extracted: true,
            });
            self.finish_open(context, None);
        }
    }

    fn file_arrived(&mut self, context: &mut Context, outcome: &TaskOutcome) {
        if self.current() != View::Opening {
            return;
        }
        let file = match outcome {
            TaskOutcome::Completed(bytes) if bytes.len() <= model::MAX_BODY => {
                Some(String::from_utf8_lossy(bytes).into_owned())
            }
            _ => None,
        };
        self.finish_open(context, file.as_deref());
    }

    /// Opens what has arrived: the summary, then the best body there is.
    fn finish_open(&mut self, context: &mut Context, file: Option<&str>) {
        let Some(Opening {
            detail: Some(detail),
            ..
        }) = self.opening.take()
        else {
            return;
        };
        let markup = detail.markup(file, self.settings.images);
        self.open_markup(
            context,
            &reading_name(&detail.id, detail.bookmark),
            &detail.title,
            &markup,
        );
        if self.settings.images {
            self.start_figures(context, &detail.link);
        }
    }

    fn open_markup(&mut self, context: &mut Context, name: &str, title: &str, markup: &str) {
        let id = positions::identity(name);
        let mut memory = self.progress.memory(&id);
        // The top bar stays up while reading, whatever an older record says.
        memory.full_page = false;
        self.reading_id = Some(id);
        title.clone_into(&mut self.reading_title);
        self.book
            .open(context, kobo_doc::html::parse(markup), memory);
        self.view = Some(View::Reading);
        self.keep_position(context);
    }

    // --- Pictures in an article ---------------------------------------------------

    /// Asks for the pictures the open article names, one at a time, and
    /// measures them in once they are all here. They are fetched here and not
    /// by the reader because an article's pictures live on a publisher's
    /// own servers, which the reader's own fetch will not call.
    fn start_figures(&mut self, context: &mut Context, page: &str) {
        const MOST: usize = 16;
        page.clone_into(&mut self.figure_origin);
        self.figures = self
            .book
            .missing_pictures()
            .into_iter()
            .take(MOST)
            .collect();
        self.fetch_next_figure(context);
    }

    fn fetch_next_figure(&mut self, context: &mut Context) {
        if self.has(|a| matches!(a, Awaiting::Figure(_))) {
            return;
        }
        while let Some(name) = self.figures.pop_front() {
            let Some(url) = model::picture_address(&self.figure_origin, &name) else {
                continue;
            };
            let task = context.spawn(Task::Fetch {
                url,
                offset: 0,
                max_bytes: kobo_bookview::MAX_PICTURE_BYTES,
                credential: None,
                headers: Vec::new(),
            });
            match task {
                Some(task) => self.tasks.push((task, Awaiting::Figure(name))),
                // No lane free: left for the next time something finishes.
                None => self.figures.push_front(name),
            }
            return;
        }
        self.book.settle_pictures(context);
    }

    fn figure_arrived(&mut self, context: &mut Context, name: &str, outcome: &TaskOutcome) {
        if let TaskOutcome::Completed(bytes) = outcome {
            self.book.provide_picture(name, bytes.clone());
        }
        self.fetch_next_figure(context);
    }

    fn stop_figures(&mut self, context: &mut Context) {
        self.figures.clear();
        self.cancel(context, |a| matches!(a, Awaiting::Figure(_)));
    }

    /// A bookmark of the open list, or of everything saved.
    fn held_bookmark(&self, id: &str) -> Option<Bookmark> {
        self.board
            .items
            .iter()
            .chain(&self.cache.bookmarks)
            .chain(self.cache.board_lists.iter().flat_map(|(_, items)| items))
            .find(|bookmark| bookmark.id == id)
            .cloned()
    }

    /// Opens a saved bookmark whole: its screenshot, notes and saved text. A
    /// kept copy opens with no network.
    fn open_saved(&mut self, context: &mut Context, id: &str, title: &str) {
        self.menu = None;
        self.cancel(context, |a| {
            matches!(
                a,
                Awaiting::Detail(_) | Awaiting::File(_) | Awaiting::Extract(_)
            )
        });
        self.next_up = self.bookmark_after(id);
        self.returns_to = Some(self.current());
        self.opening = Some(Opening {
            title: title.to_owned(),
            detail: None,
            bookmark: true,
            extract: false,
            extracted: false,
        });
        self.view = Some(View::Opening);
        if !self.kept.open(context, &kept::bookmark_key(id)) {
            let task = api::bookmark(id);
            if !self.spawn(context, task, Awaiting::Detail(id.to_owned())) {
                self.open_held_bookmark(context, id);
            }
        }
    }

    /// What the list held of a bookmark, for when the whole of it cannot come.
    fn open_held_bookmark(&mut self, context: &mut Context, id: &str) {
        let Some(bookmark) = self.held_bookmark(id) else {
            self.leave_article(context);
            return;
        };
        self.opening = None;
        self.open_markup(
            context,
            &reading_name(id, true),
            &bookmark.title,
            &bookmark.markup(),
        );
    }

    // --- The library ------------------------------------------------------------

    /// Opens a board, or everything saved when `id` is empty.
    fn open_board(&mut self, context: &mut Context, id: &str) {
        let name = self
            .cache
            .boards
            .iter()
            .find(|board| board.id == id)
            .map_or_else(|| "Saved".to_owned(), |board| board.name.clone());
        let total = self
            .cache
            .boards
            .iter()
            .find(|board| board.id == id)
            .map_or(0, |board| board.count);
        // A board kept offline lists from what the last sync brought.
        let held = self
            .cache
            .board_lists
            .iter()
            .find(|(held, _)| held == id)
            .map(|(_, items)| items.clone());
        self.board = BoardList {
            id: id.to_owned(),
            name,
            items: held.clone().unwrap_or_default(),
            total,
        };
        self.view = Some(View::Board);
        self.page = 0;
        self.menu = None;
        self.cancel(context, |a| matches!(a, Awaiting::Page(Listing::Board, _)));
        if !id.is_empty() && held.is_none() {
            self.load_more(context, Listing::Board);
        }
    }

    /// The library: the boards, then the saved bookmarks themselves.
    fn library_rows(&self) -> Vec<Row> {
        let mut rows: Vec<Row> = self
            .cache
            .boards
            .iter()
            .map(|board| Row {
                action: format!("board-{}", board.id),
                title: board.name.clone(),
                summary: [
                    match board.count {
                        1 => "1 bookmark".to_owned(),
                        count => format!("{count} bookmarks"),
                    },
                    if self.cache.offline.contains(&board.id) {
                        "Kept offline".to_owned()
                    } else {
                        String::new()
                    },
                ]
                .into_iter()
                .filter(|part| !part.is_empty())
                .collect::<Vec<_>>()
                .join(" - "),
                glyph: Glyph::Folder,
                menu: String::new(),
                thumb: None,
            })
            .collect();
        rows.extend(self.bookmark_rows(&self.cache.bookmarks));
        rows
    }

    fn board_prefix(&self) -> ScreenBuilder {
        let mut screen = ScreenBuilder::new("webbites").top_bar(self.board.name.clone());
        if !self.board.id.is_empty() {
            screen = screen.toggle(
                "board-offline",
                "Keep offline",
                "Download this board's bookmarks, with their screenshots and saved text, to read without Wi-Fi.",
                self.cache.offline.contains(&self.board.id),
            );
        }
        self.banner(screen)
    }

    fn board_screen(&self, context: &Context) -> (Screen, usize) {
        let everything = self.board.id.is_empty();
        let bookmarks: &[Bookmark] = if everything {
            &self.cache.bookmarks
        } else {
            &self.board.items
        };
        if bookmarks.is_empty() {
            let screen = if self.has(|a| matches!(a, Awaiting::Page(Listing::Board, _))) {
                self.board_prefix()
                    .activity("Loading bookmarks…", None)
                    .skeleton(4)
            } else {
                self.board_prefix().splash(
                    Some(Glyph::Bookmark),
                    "Nothing here yet",
                    "This has no bookmarks to show.",
                )
            };
            return (screen.build(), 1);
        }
        let more = if everything {
            self.cache.bookmarks_next.is_some()
        } else {
            usize::try_from(self.board.total).is_ok_and(|total| bookmarks.len() < total)
        };
        let rows = Self::with_more(self.bookmark_rows(bookmarks), more);
        let (screen, pages) = self.list(context, || self.board_prefix(), &rows, false);
        (screen.build(), pages)
    }

    /// Keeps a board on the reader, or lets it go.
    fn toggle_board_offline(&mut self, context: &mut Context) {
        let id = self.board.id.clone();
        if id.is_empty() {
            return;
        }
        if let Some(at) = self.cache.offline.iter().position(|held| *held == id) {
            self.cache.offline.remove(at);
            self.cache.board_lists.retain(|(held, _)| *held != id);
            self.keep_cache(context);
            self.keep_offline(context);
        } else {
            self.cache.offline.push(id.clone());
            if self.spawn(
                context,
                api::board_bookmarks(&id, 50, 0),
                Awaiting::BoardKeep(id),
            ) {
                self.notice = Some((BannerLevel::Info, "Keeping this board offline…".into()));
            }
            self.keep_cache(context);
        }
    }

    /// Makes the open feed always available offline, or lets it go.
    fn toggle_feed_offline(&mut self, context: &mut Context) {
        let id = self.feed.id.clone();
        if id.is_empty() {
            return;
        }
        if let Some(at) = self.cache.offline_feeds.iter().position(|held| *held == id) {
            self.cache.offline_feeds.remove(at);
            self.cache.feed_lists.retain(|(held, _)| *held != id);
            self.keep_cache(context);
            self.keep_offline(context);
        } else {
            self.cache.offline_feeds.push(id.clone());
            if self.spawn(
                context,
                api::items(&Source::Feed(id.clone()), None),
                Awaiting::FeedKeep(id, Vec::new(), 0),
            ) {
                self.notice = Some((BannerLevel::Info, "Keeping this feed offline…".into()));
            }
            self.keep_cache(context);
        }
    }

    fn feed_kept(
        &mut self,
        context: &mut Context,
        id: &str,
        mut staged: Vec<Item>,
        hops: u8,
        outcome: &TaskOutcome,
    ) {
        self.notice = None;
        if !self.cache.offline_feeds.iter().any(|held| held == id) {
            // Let go of while it was on its way.
            return;
        }
        let page = match outcome {
            TaskOutcome::Completed(bytes) => api::parse_items(bytes).ok(),
            _ => None,
        };
        let Some(page) = page else {
            if staged.is_empty() {
                // It could not be fetched, so it is not kept.
                self.cache.offline_feeds.retain(|held| held != id);
                self.keep_cache(context);
                self.say(context, outcome, "Could not keep this feed offline.");
                return;
            }
            // The first pages did arrive: keep those.
            self.keep_feed_items(context, id, staged);
            return;
        };
        for item in page.items {
            if staged.iter().all(|held| held.id != item.id) {
                staged.push(item);
            }
        }
        if page.next.is_some() && staged.len() < model::MAX_FEED_ITEMS && hops < MAX_HOPS {
            let task = api::items(&Source::Feed(id.to_owned()), page.next.as_deref());
            let pending = staged.clone();
            if self.spawn(
                context,
                task,
                Awaiting::FeedKeep(id.to_owned(), pending, hops + 1),
            ) {
                self.notice = Some((BannerLevel::Info, "Keeping this feed offline…".into()));
                return;
            }
        }
        self.keep_feed_items(context, id, staged);
    }

    fn keep_feed_items(&mut self, context: &mut Context, id: &str, mut items: Vec<Item>) {
        items.truncate(model::MAX_FEED_ITEMS);
        self.cache.feed_lists.retain(|(held, _)| held != id);
        self.cache.feed_lists.push((id.to_owned(), items));
        self.keep_cache(context);
        self.keep_offline(context);
    }

    fn board_kept(&mut self, context: &mut Context, id: &str, outcome: &TaskOutcome) {
        self.notice = None;
        let softened = refusal_as_missing(outcome);
        let outcome = softened.as_ref().unwrap_or(outcome);
        let page = match outcome {
            TaskOutcome::Completed(bytes) => api::parse_board_page(bytes).ok(),
            _ => None,
        };
        let Some((items, _)) = page else {
            // It could not be fetched, so it is not kept.
            self.cache.offline.retain(|held| held != id);
            self.keep_cache(context);
            self.say(context, outcome, "Could not keep this board offline.");
            return;
        };
        self.cache.board_lists.retain(|(held, _)| held != id);
        self.cache.board_lists.push((id.to_owned(), items));
        self.keep_cache(context);
        self.keep_offline(context);
    }

    // --- Notes ------------------------------------------------------------------

    fn note_action(&mut self, context: &mut Context, action: ActionId) {
        match self.note.handle(action) {
            Some(Typing::Submitted(text)) => {
                let text = text.trim().to_owned();
                if text.is_empty() {
                    return;
                }
                if self.spawn(context, api::note(&text), Awaiting::Note(text)) {
                    self.notice = Some((BannerLevel::Info, "Saving your note…".into()));
                }
            }
            None if action == ActionId::BACK => self.note.close(),
            _ => {}
        }
    }

    fn note_saved(&mut self, context: &mut Context, text: &str, outcome: &TaskOutcome) {
        if matches!(outcome, TaskOutcome::Completed(_)) {
            self.notice = Some((BannerLevel::Success, "Note saved.".into()));
            // The new note is at the top of everything saved once it is fetched.
            self.begin_sync(context);
        } else {
            self.notice = None;
            self.say(context, outcome, "Could not save the note.");
            // What was typed is put back, not thrown away.
            self.note.open_with(text);
        }
    }

    /// Back from waiting for, or reading, an article.
    fn leave_article(&mut self, context: &mut Context) {
        self.kept.stop_opening();
        self.cancel(context, |a| {
            matches!(
                a,
                Awaiting::Detail(_) | Awaiting::File(_) | Awaiting::Extract(_)
            )
        });
        self.close_reading(context);
        self.ended = false;
        self.next_up = None;
        self.opening = None;
        self.view = match self.returns_to.take() {
            Some(View::Feed) => Some(View::Feed),
            Some(View::Board) => Some(View::Board),
            _ => None,
        };
    }

    fn close_reading(&mut self, context: &mut Context) {
        self.stop_figures(context);
        self.keep_position(context);
        self.book.close(context);
        self.reading_id = None;
    }

    fn keep_position(&mut self, context: &mut Context) {
        if let (Some(id), Some(memory)) = (&self.reading_id, self.book.memory()) {
            self.progress.keep(context, id.clone(), memory.clone());
        }
    }

    // --- Screens ----------------------------------------------------------------

    fn show(&mut self, context: &mut Context) {
        if self.signed_in() && self.note.is_open() {
            let screen = ScreenBuilder::new("webbites-note")
                .top_bar("New note")
                .owns_back(true);
            let screen = self
                .banner(screen)
                .text_entry(&self.note, "Write a note", "Save")
                .build();
            context.set_screen(screen);
            return;
        }
        let (screen, pages) = match &self.auth {
            Auth::SignedIn if self.confirm.is_some() => (self.confirmation(), 1),
            Auth::SignedIn => match self.current() {
                View::Home => self.home(context),
                View::Feed => self.feed_screen(context),
                View::Opening => (self.opening_screen(), 1),
                View::Reading => (self.reading_screen(), 1),
                View::Options => (self.options_screen(), 1),
                View::Offline => (self.offline_screen(), 1),
                View::Board => self.board_screen(context),
            },
            _ => (self.sign_in_screen(context), 1),
        };
        // Pictures for the rows on this page, and none when they are off or a
        // list is not what is on screen.
        self.thumbs.for_cards(context, self.settings.grid);
        if self.settings.thumbnails
            && matches!(self.current(), View::Home | View::Feed | View::Board)
        {
            let rows = self.shown.take();
            self.thumbs.show(context, &rows);
        }
        self.pages = pages;
        self.page = self.page.min(pages.saturating_sub(1));
        let own_back = self.signed_in()
            && (self.current() != View::Home || self.menu.is_some() || self.confirm.is_some());
        context.set_screen(screen.with_own_back(own_back));
    }

    fn banner(&self, screen: ScreenBuilder) -> ScreenBuilder {
        match self.notice() {
            Some((level, notice)) if self.retryable() => screen
                .banner(level, notice)
                .banner_action("retry-save", "Retry saving"),
            Some((level, notice)) => screen.banner(level, notice),
            None if self.retryable() => screen
                .banner(
                    BannerLevel::Error,
                    "Some changes are not saved on this Kobo.",
                )
                .banner_action("retry-save", "Retry saving"),
            None => screen,
        }
    }

    /// The one line a list says about itself: what happened last, or how many
    /// changes are still on their way.
    fn notice(&self) -> Option<(BannerLevel, String)> {
        if let Some(notice) = &self.notice {
            return Some(notice.clone());
        }
        match (self.pending.len(), self.unreachable) {
            (0, _) => None,
            (1, false) => Some((BannerLevel::Info, "1 change waiting for WebBites.".into())),
            (waiting, false) => Some((
                BannerLevel::Info,
                format!("{waiting} changes waiting for WebBites."),
            )),
            (waiting, true) => Some((
                BannerLevel::Attention,
                format!(
                    "WebBites did not answer. {waiting} change{} kept and go{} out on the next sync.",
                    if waiting == 1 { " is" } else { "s are" },
                    if waiting == 1 { "es" } else { "" }
                ),
            )),
        }
    }

    fn home_prefix(&self) -> ScreenBuilder {
        let mut screen = ScreenBuilder::new("webbites")
            .top_bar(self.tab.title())
            .top_bar_glyph("sync", "Sync", Glyph::Refresh);
        if matches!(self.tab, Tab::Unread) && self.cache.total_unread > 0 {
            screen = screen.top_bar_glyph("mark-all", "Mark all read", Glyph::Check);
        }
        if matches!(self.tab, Tab::Bookmarks) {
            screen = screen.top_bar_glyph("new-note", "New note", Glyph::Plus);
        }
        self.banner(screen)
    }

    fn nav(screen: ScreenBuilder, tab: Tab) -> ScreenBuilder {
        screen.nav_bar_marked(
            Tab::ORDER.iter().position(|t| *t == tab),
            Tab::ORDER.map(|t| (t.action(), t.label(), t.glyph())),
        )
    }

    fn home(&self, context: &Context) -> (Screen, usize) {
        let (rows, listing) = match self.tab {
            Tab::Account => return (self.account(context), 1),
            Tab::Feeds => (self.feed_rows(), None),
            Tab::Unread => (
                self.item_rows(&self.unread_items(), false),
                self.cache.unread_next.as_ref().map(|_| Listing::Unread),
            ),
            Tab::Later => (
                self.item_rows(&self.cache.later.iter().collect::<Vec<_>>(), true),
                self.cache.later_next.as_ref().map(|_| Listing::Later),
            ),
            Tab::Bookmarks => (
                self.library_rows(),
                self.cache
                    .bookmarks_next
                    .as_ref()
                    .map(|_| Listing::Bookmarks),
            ),
        };
        let empty = rows.is_empty() || (self.tab == Tab::Feeds && self.cache.subs.is_empty());
        if empty && listing.is_none() {
            let (heading, detail) = self.nothing_here();
            let screen = self
                .home_prefix()
                .splash(Some(self.tab.glyph()), heading, detail);
            return (Self::nav(screen, self.tab).build(), 1);
        }
        let rows = Self::with_more(rows, listing.is_some());
        let (screen, pages) = self.list(context, || self.home_prefix(), &rows, true);
        (Self::nav(screen, self.tab).build(), pages)
    }

    fn nothing_here(&self) -> (&'static str, &'static str) {
        let failed = self.notice.as_ref().is_some_and(|(level, _)| {
            *level != BannerLevel::Info && *level != BannerLevel::Success
        });
        if failed {
            return (
                "Nothing on this reader yet",
                "Your feeds show here after a sync that works.",
            );
        }
        match self.tab {
            Tab::Feeds => (
                "No feeds yet",
                "Add feeds in WebBites on the web, then sync.",
            ),
            Tab::Unread => ("All caught up", "Sync to check for new articles."),
            Tab::Later => (
                "Nothing saved for later",
                "Use the menu on an article to save it here.",
            ),
            Tab::Bookmarks => ("No bookmarks yet", "Save a page in WebBites, then sync."),
            Tab::Account => ("", ""),
        }
    }

    fn unread_items(&self) -> Vec<&Item> {
        self.cache.unread.iter().filter(|item| !item.read).collect()
    }

    fn with_more(mut rows: Vec<Row>, more: bool) -> Vec<Row> {
        if more {
            rows.push(Row {
                action: "more".into(),
                title: "Load more".into(),
                summary: String::new(),
                glyph: Glyph::Plus,
                menu: String::new(),
                thumb: None,
            });
        }
        rows
    }

    fn feed_rows(&self) -> Vec<Row> {
        let all = Row {
            action: "all-unread".into(),
            title: "All unread".into(),
            summary: unread_words(self.cache.total_unread),
            glyph: Glyph::News,
            menu: String::new(),
            thumb: None,
        };
        let mut rows = vec![all];
        rows.extend(self.cache.subs.iter().map(|sub| Row {
            action: format!("feed-{}", sub.id),
            title: sub.title.clone(),
            summary: unread_words(sub.unread),
            glyph: Glyph::Rss,
            menu: String::new(),
            thumb: self.feed_icon(&sub.id),
        }));
        rows
    }

    fn item_rows(&self, items: &[&Item], on_shelf: bool) -> Vec<Row> {
        items
            .iter()
            .map(|item| self.item_row(item, on_shelf))
            .collect()
    }

    fn item_row(&self, item: &Item, on_shelf: bool) -> Row {
        let mut parts = vec![item.feed.clone(), model::day(&item.published)];
        if !item.read && on_shelf {
            parts.push("Unread".into());
        }
        if item.later && !on_shelf {
            parts.push("Read later".into());
        }
        parts.retain(|part| !part.is_empty());
        Row {
            action: format!("article-{}", item.id),
            title: item.title.clone(),
            summary: parts.join(" - "),
            glyph: if item.read { Glyph::Check } else { Glyph::News },
            menu: format!("menu-{}", item.id),
            // An article with no picture of its own wears its feed's icon.
            thumb: if self.settings.thumbnails && !item.image.is_empty() {
                Some((item.id.clone(), item.image.clone()))
            } else {
                self.feed_icon(&item.feed_id)
            },
        }
    }

    /// The feed's own icon as a list picture, when pictures in lists are on.
    fn feed_icon(&self, feed_id: &str) -> Option<(String, String)> {
        if !self.settings.thumbnails {
            return None;
        }
        let sub = self.cache.subs.iter().find(|sub| sub.id == feed_id)?;
        (!sub.icon.is_empty()).then(|| (format!("icon-{}", sub.id), sub.icon.clone()))
    }

    fn bookmark_rows(&self, bookmarks: &[Bookmark]) -> Vec<Row> {
        bookmarks
            .iter()
            .map(|bookmark| Row {
                action: format!("bookmark-{}", bookmark.id),
                title: bookmark.title.clone(),
                summary: [model::day(&bookmark.created), host_of(&bookmark.url)]
                    .into_iter()
                    .filter(|part| !part.is_empty())
                    .collect::<Vec<_>>()
                    .join(" - "),
                glyph: Glyph::Bookmark,
                menu: String::new(),
                thumb: (self.settings.thumbnails && !bookmark.image.is_empty())
                    .then(|| (format!("bm-{}", bookmark.id), bookmark.image.clone())),
            })
            .collect()
    }

    /// A paged list under whatever `prefix` builds, with the open row menu.
    /// Also says how many pages the list has.
    fn list(
        &self,
        context: &Context,
        prefix: impl Fn() -> ScreenBuilder,
        rows: &[Row],
        nav_bar: bool,
    ) -> (ScreenBuilder, usize) {
        if self.settings.grid {
            let shape = if self.current() == View::Home && self.tab == Tab::Feeds {
                kobo_sdk::TileShape::Square
            } else {
                kobo_sdk::TileShape::Card
            };
            return self.grid(context, prefix, rows, nav_bar, shape);
        }
        // A row with a picture leads with a wider column than a glyph does, so
        // its words are clamped to what is left of the row, not to a glyph's.
        let metrics = context.metrics();
        let beside_picture = {
            let area = metrics.prose_area(true, nav_bar);
            (kobo_ui::cover_row_text_width(&metrics, area) - metrics.touch_target_default()).max(1)
        };
        let clamp = |text: &str, size, lines| {
            kobo_ui::with_text_scale(metrics.text_scale, || {
                kobo_ui::clamp_lines(text, beside_picture, size, lines)
            })
        };
        // One picture widens the leading column of every row in the list, so
        // every row is clamped to what is left of it.
        let any_picture = rows.iter().any(|row| row.thumb.is_some());
        let clamped: Vec<(String, String)> = rows
            .iter()
            .map(|row| {
                if any_picture {
                    (
                        clamp(&row.title, kobo_ui::FontSize::Body, 2),
                        clamp(&row.summary, kobo_ui::FontSize::Caption, 1),
                    )
                } else {
                    (
                        context.clamped_row_with_menu(&row.title, 2, nav_bar),
                        context.one_line_row_with_menu(&row.summary, nav_bar),
                    )
                }
            })
            .collect();
        // The paginator measures every row against a mark's column, which is
        // narrower than a picture's, so a title that wraps at the real width
        // can look one line shorter to it and the page would overflow. Hard
        // line breaks at the real width make it count the lines drawn.
        let measured: Vec<(String, String)> = if any_picture {
            kobo_ui::with_text_scale(metrics.text_scale, || {
                let broken =
                    |text: &str, size| kobo_ui::wrap_text(text, beside_picture, size).join("\n");
                clamped
                    .iter()
                    .map(|(title, summary)| {
                        (
                            broken(title, kobo_ui::FontSize::Body),
                            broken(summary, kobo_ui::FontSize::Caption),
                        )
                    })
                    .collect()
            })
        } else {
            clamped.clone()
        };
        let borrowed: Vec<(&str, &str)> = measured
            .iter()
            .map(|(title, summary)| (title.as_str(), summary.as_str()))
            .collect();
        let mut pages = context.paginate_rows_with_menu_under(
            &borrowed,
            nav_bar,
            Position::AtTheFoot,
            &prefix().build(),
        );
        if pages.is_empty() {
            pages.push(Vec::new());
        }
        let page = self.page.min(pages.len() - 1);
        let shown = &pages[page];
        *self.shown.borrow_mut() = shown
            .iter()
            .filter_map(|&row| rows[row].thumb.clone())
            .collect();
        let mut screen = prefix().rows_with_menu(shown.iter().map(|&row| {
            let lead = rows[row].thumb.as_ref().map_or_else(
                || RowLead::Icon(rows[row].glyph),
                |(id, _)| self.thumbs.lead(id, rows[row].glyph),
            );
            (
                rows[row].action.clone(),
                clamped[row].0.clone(),
                clamped[row].1.clone(),
                lead,
                rows[row].menu.clone(),
            )
        }));
        // The menu belongs to the row that opened it, and only while that row
        // is on the page being drawn.
        if let Some(open) = &self.menu {
            let anchor = format!("menu-{open}");
            if shown.iter().any(|&row| rows[row].menu == anchor) {
                screen = screen.row_overflow(anchor, true, self.menu_items(open));
            }
        }
        if pages.len() > 1 {
            screen = screen.page_turns("previous", "next").page_position(
                u16::try_from(page + 1).unwrap_or(u16::MAX),
                u16::try_from(pages.len()).unwrap_or(u16::MAX),
            );
        }
        (screen, pages.len())
    }

    /// The same list as a grid of cards: a picture over a name and a line of
    /// detail. A card has no row menu, so an article is marked from the
    /// reader or the top bar.
    fn grid(
        &self,
        context: &Context,
        prefix: impl Fn() -> ScreenBuilder,
        rows: &[Row],
        nav_bar: bool,
        shape: kobo_sdk::TileShape,
    ) -> (ScreenBuilder, usize) {
        let mut pages = context.paginate_tiles_under(rows.len(), shape, nav_bar, &prefix().build());
        if pages.is_empty() {
            pages.push(Vec::new());
        }
        let page = self.page.min(pages.len() - 1);
        let shown = &pages[page];
        *self.shown.borrow_mut() = shown
            .iter()
            .filter_map(|&row| rows[row].thumb.clone())
            .collect();
        let mut screen = prefix().tile_grid(
            shape,
            shown.iter().map(|&at| {
                let row = &rows[at];
                let picture = row
                    .thumb
                    .as_ref()
                    .and_then(|(id, _)| self.thumbs.picture(id));
                let read = row.glyph == Glyph::Check;
                let subtitle = row.summary.clone();
                (
                    row.action.clone(),
                    row.title.clone(),
                    row.glyph,
                    move |tile: kobo_sdk::Tile| {
                        let tile = tile.with_subtitle(subtitle);
                        let tile = match picture {
                            Some(picture) => tile.with_picture(picture),
                            None => tile,
                        };
                        if read {
                            tile.with_state(kobo_sdk::TileState::Held)
                        } else {
                            tile
                        }
                    },
                )
            }),
        );
        if pages.len() > 1 {
            screen = screen.page_turns("previous", "next").page_position(
                u16::try_from(page + 1).unwrap_or(u16::MAX),
                u16::try_from(pages.len()).unwrap_or(u16::MAX),
            );
        }
        (screen, pages.len())
    }

    /// What the row menu of an article offers, given what is true of it now.
    fn menu_items(&self, id: &str) -> Vec<(&'static str, &'static str, Glyph)> {
        let item = self
            .cache
            .unread
            .iter()
            .chain(&self.cache.later)
            .chain(&self.feed.items)
            .find(|item| item.id == id);
        let Some(item) = item else {
            return Vec::new();
        };
        vec![
            if item.read {
                ("keep-unread", "Keep unread", Glyph::Circle)
            } else {
                ("mark-read", "Mark read", Glyph::Check)
            },
            if item.later {
                ("not-later", "Remove from Read later", Glyph::Close)
            } else {
                ("later", "Read later", Glyph::Download)
            },
        ]
    }

    /// A question that takes the whole screen, as the SDK asks of one.
    fn confirmation(&self) -> Screen {
        let (title, question, yes) = match &self.confirm {
            Some(Confirm::MarkAll(Some(_))) => (
                "Mark this feed read?",
                "Every article in this feed will be marked read.",
                "Mark all read",
            ),
            Some(Confirm::MarkAll(None)) => (
                "Mark everything read?",
                "Every article in every feed will be marked read.",
                "Mark all read",
            ),
            _ => (
                "Sign out?",
                "Your feeds are removed from this Kobo. Sign in again with a QR code any time.",
                "Sign out",
            ),
        };
        ScreenBuilder::new("webbites")
            .top_bar("WebBites")
            .confirmation(
                title,
                question,
                kobo_sdk::DialogAction::new("confirm-yes", yes),
                kobo_sdk::DialogAction::new("confirm-no", "Cancel"),
            )
            .build()
    }

    fn feed_prefix(&self) -> ScreenBuilder {
        self.banner(
            ScreenBuilder::new("webbites")
                .top_bar(self.feed.title.clone())
                .top_bar_glyph("mark-all", "Mark all read", Glyph::Check)
                .toggle(
                    "feed-offline",
                    "Always available offline",
                    "Keep this feed's latest articles on the reader, on top of the limit in the offline settings.",
                    self.cache.offline_feeds.contains(&self.feed.id),
                ),
        )
    }

    fn feed_screen(&self, context: &Context) -> (Screen, usize) {
        if self.feed.items.is_empty() {
            let screen = if self.has(|a| matches!(a, Awaiting::Page(Listing::Feed, _))) {
                self.feed_prefix()
                    .activity("Loading articles…", None)
                    .skeleton(4)
            } else {
                self.feed_prefix().splash(
                    Some(Glyph::Rss),
                    "Nothing here yet",
                    "This feed has no articles to show.",
                )
            };
            return (screen.build(), 1);
        }
        let rows = Self::with_more(
            self.item_rows(&self.feed.items.iter().collect::<Vec<_>>(), true),
            self.feed.next.is_some(),
        );
        let (screen, pages) = self.list(context, || self.feed_prefix(), &rows, false);
        (screen.build(), pages)
    }

    fn opening_screen(&self) -> Screen {
        let title = self
            .opening
            .as_ref()
            .map_or_else(String::new, |opening| opening.title.clone());
        ScreenBuilder::new("webbites")
            .top_bar(title)
            .activity("Opening the article…", None)
            .skeleton(6)
            .build()
    }

    fn reading_screen(&self) -> Screen {
        if self.ended {
            return self.end_screen();
        }
        self.book.screen(&self.reading_title).unwrap_or_else(|| {
            ScreenBuilder::new("webbites")
                .top_bar(self.reading_title.clone())
                .empty_state("This one arrived empty. Open it on the web to read it.")
                .build()
        })
    }

    /// The account page, with less on it as the text gets larger: every
    /// control stays, the facts and the note go first.
    fn account(&self, context: &Context) -> Screen {
        let build = |level: u8| {
            let mut facts = vec![
                ("Feeds".to_owned(), self.cache.subs.len().to_string()),
                ("Unread".to_owned(), self.cache.total_unread.to_string()),
                ("Waiting to send".to_owned(), self.pending.len().to_string()),
            ];
            if level == 0 {
                facts.insert(
                    2,
                    (
                        "Bookmarks kept".to_owned(),
                        self.cache.bookmarks.len().to_string(),
                    ),
                );
            }
            let mut screen = self.banner(
                ScreenBuilder::new("webbites")
                    .top_bar(Tab::Account.title())
                    .top_bar_glyph("sync", "Sync", Glyph::Refresh),
            );
            if level < 2 {
                screen = screen.section("Signed in to WebBites").facts(facts);
            }
            screen = screen
                .primary_button("sync", "Sync now")
                .button("options", "Reading options")
                .button("sign-out", "Sign out");
            if level == 0 {
                screen = screen.secondary(
                    "To revoke this Kobo's key, remove it in WebBites under Settings, API keys.",
                );
            }
            Self::nav(screen, Tab::Account).build()
        };
        let metrics = context.metrics();
        let chrome = kobo_sdk::Chrome::measuring(true);
        [0, 1]
            .into_iter()
            .map(build)
            .find(|screen| !screen.diagnostics(&metrics, &chrome).has_errors())
            .unwrap_or_else(|| build(2))
    }

    fn options_screen(&self) -> Screen {
        let on = self.settings;
        self.banner(ScreenBuilder::new("webbites").top_bar("Reading options"))
            .toggle(
                "opt-images",
                "Pictures in articles",
                "Show an article's pictures while reading.",
                on.images,
            )
            .toggle(
                "opt-thumbnails",
                "Pictures in lists",
                "Show a small picture beside each article.",
                on.thumbnails,
            )
            .toggle(
                "opt-grid",
                "Cards instead of rows",
                "Show feeds, articles and bookmarks as a grid of cards.",
                on.grid,
            )
            .toggle(
                "opt-offline",
                "Keep articles offline",
                "When the app opens, download articles and their pictures to read without Wi-Fi.",
                on.offline,
            )
            .button("offline-settings", "Offline reading")
            .secondary(if on.offline {
                kobo_bookview::offline::ready_offline(
                    self.kept.count(),
                    self.kept.bytes(),
                    "article",
                    "articles",
                )
            } else {
                "Pictures are drawn in colour on a colour reader and in grey on any other."
                    .to_owned()
            })
            .build()
    }

    /// How much is kept to read without Wi-Fi: how many of the latest
    /// articles, and how recent they must be.
    fn offline_screen(&self) -> Screen {
        let on = self.settings;
        let chosen = |choices: &[u8], value: u8| {
            choices
                .iter()
                .position(|choice| *choice == value)
                .unwrap_or(usize::MAX)
        };
        self.banner(ScreenBuilder::new("webbites").top_bar("Offline reading"))
            .section("Latest articles to keep")
            .segmented(
                chosen(&settings::KEEP_CHOICES, on.keep_latest),
                settings::KEEP_CHOICES
                    .iter()
                    .map(|count| (format!("keep-{count}"), count.to_string())),
            )
            .section("Keep articles from the last")
            .segmented(
                chosen(&settings::AGE_CHOICES, on.max_age_days),
                settings::AGE_CHOICES
                    .iter()
                    .map(|days| (format!("age-{days}"), age_words(*days))),
            )
            .secondary(if on.offline {
                "When newer articles arrive, the oldest drop off. A feed set to always be available offline keeps its own latest articles as well, and they do not count towards this."
            } else {
                "Turn on Keep articles offline in Reading options to use these. A feed set to always be available offline is kept either way."
            })
            .build()
    }

    fn offline_action(&mut self, context: &mut Context, action: ActionId) {
        if action == ActionId::BACK {
            self.view = Some(View::Options);
            return;
        }
        let mut settings = self.settings;
        if let Some(count) = settings::KEEP_CHOICES
            .into_iter()
            .find(|count| action == action_id(&format!("keep-{count}")))
        {
            settings.keep_latest = count;
        } else if let Some(days) = settings::AGE_CHOICES
            .into_iter()
            .find(|days| action == action_id(&format!("age-{days}")))
        {
            settings.max_age_days = days;
        } else {
            return;
        }
        self.settings = settings;
        context.store().save(settings::KEY, settings.encode());
        self.keep_offline(context);
    }

    fn options_action(&mut self, context: &mut Context, action: ActionId) {
        if action == ActionId::BACK {
            self.view = None;
            return;
        }
        if action == action_id("offline-settings") {
            self.view = Some(View::Offline);
            return;
        }
        let mut settings = self.settings;
        if action == action_id("opt-images") {
            settings.images = !settings.images;
        } else if action == action_id("opt-thumbnails") {
            settings.thumbnails = !settings.thumbnails;
        } else if action == action_id("opt-grid") {
            settings.grid = !settings.grid;
            self.page = 0;
        } else if action == action_id("opt-offline") {
            settings.offline = !settings.offline;
        } else {
            return;
        }
        self.settings = settings;
        if !settings.thumbnails {
            self.thumbs.clear(context);
        }
        context.store().save(settings::KEY, settings.encode());
        // Turning it on keeps what is already listed; turning pictures on or
        // off makes what is kept again with or without them.
        self.keep_offline(context);
    }

    fn sign_in_screen(&self, context: &Context) -> Screen {
        let build = |compact: bool| {
            let mut screen = ScreenBuilder::new("webbites").top_bar("WebBites");
            if let Some((level, notice)) = &self.notice {
                screen = screen.banner(*level, notice.clone());
            }
            match &self.auth {
                Auth::Checking => screen
                    .splash(Some(Glyph::Rss), "WebBites", "Opening…")
                    .build(),
                Auth::SignedOut => screen
                    .splash(
                        Some(Glyph::Person),
                        "Sign in to WebBites",
                        "Scan a QR code with your phone to connect this Kobo to your account.",
                    )
                    .primary_button("sign-in", "Show QR code")
                    .build(),
                Auth::Starting => screen.activity("Getting a sign-in code…", None).build(),
                Auth::Saving(_) => screen.activity("Saving your sign-in…", None).build(),
                Auth::Waiting(waiting) => {
                    if !compact {
                        screen = screen.text(
                            "Scan this code with your phone, then approve the sign-in in WebBites.",
                        );
                    }
                    screen = screen
                        .code(waiting.pairing.url.clone(), "Open the camera on your phone")
                        .heading(waiting.pairing.user_code.clone());
                    if !compact {
                        screen =
                            screen.secondary("Check that this code matches the one on your phone.");
                    }
                    screen.button("sign-in", "Get a new code").build()
                }
                Auth::SignedIn => screen.build(),
            }
        };
        let metrics = context.metrics();
        let chrome = kobo_sdk::Chrome::measuring(true);
        let roomy = build(false);
        if !roomy.diagnostics(&metrics, &chrome).has_errors() {
            return roomy;
        }
        build(true)
    }
}

impl App {
    /// A tap on the sign-in screen: only one thing there can be tapped.
    fn sign_in_action(&mut self, context: &mut Context, action: ActionId) {
        if action == action_id("sign-in") {
            self.begin_sign_in(context, None);
        }
    }

    /// The article an action names, whichever list it is in.
    fn item_for(&self, action: ActionId, prefix: &str) -> Option<Item> {
        self.cache
            .unread
            .iter()
            .chain(&self.cache.later)
            .chain(&self.feed.items)
            .find(|item| action == action_id(&format!("{prefix}-{}", item.id)))
            .cloned()
    }

    fn list_action(&mut self, context: &mut Context, action: ActionId) {
        if let Some(confirm) = self.confirm.take() {
            if action == action_id("confirm-yes") {
                match confirm {
                    Confirm::SignOut => self.sign_out(context),
                    Confirm::MarkAll(feed) => self.mark_all_read(context, feed),
                }
            }
            return;
        }
        if action == ActionId::BACK {
            if self.menu.take().is_none() && matches!(self.current(), View::Feed | View::Board) {
                self.view = None;
                self.page = 0;
                self.notice = None;
            }
        } else if action == action_id("sync") {
            self.notice = None;
            self.begin_sync(context);
        } else if action == action_id("retry-save") {
            self.retry(context);
        } else if action == action_id("previous") {
            self.page = self.page.saturating_sub(1);
        } else if action == action_id("next") {
            self.page = self
                .page
                .saturating_add(1)
                .min(self.pages.saturating_sub(1));
        } else if action == action_id("mark-all") {
            self.confirm = Some(Confirm::MarkAll(
                (self.current() == View::Feed).then(|| self.feed.id.clone()),
            ));
        } else if action == action_id("new-note") {
            self.note.open();
        } else if action == action_id("board-offline") {
            self.toggle_board_offline(context);
        } else if action == action_id("feed-offline") {
            self.toggle_feed_offline(context);
        } else if action == action_id("options") {
            self.view = Some(View::Options);
        } else if action == action_id("sign-out") {
            self.confirm = Some(Confirm::SignOut);
        } else if action == action_id("more") {
            let listing = match (self.current(), self.tab) {
                (View::Feed, _) => Listing::Feed,
                (View::Board, _) if self.board.id.is_empty() => Listing::Bookmarks,
                (View::Board, _) => Listing::Board,
                (_, Tab::Later) => Listing::Later,
                (_, Tab::Bookmarks) => Listing::Bookmarks,
                _ => Listing::Unread,
            };
            self.load_more(context, listing);
        } else {
            self.row_action(context, action);
        }
    }

    fn row_action(&mut self, context: &mut Context, action: ActionId) {
        if self.current() == View::Home {
            if let Some(tab) = Tab::ORDER
                .into_iter()
                .find(|tab| action == action_id(tab.action()))
            {
                self.tab = tab;
                self.page = 0;
                self.menu = None;
                self.notice = None;
                return;
            }
            if action == action_id("all-unread") {
                self.tab = Tab::Unread;
                self.page = 0;
                return;
            }
            let subscription = self
                .cache
                .subs
                .iter()
                .find(|sub| action == action_id(&format!("feed-{}", sub.id)))
                .cloned();
            if let Some(subscription) = subscription {
                self.notice = None;
                self.open_feed(context, &subscription);
                return;
            }
            if self.tab == Tab::Bookmarks {
                let board = self
                    .cache
                    .boards
                    .iter()
                    .find(|board| action == action_id(&format!("board-{}", board.id)))
                    .map(|board| board.id.clone());
                if let Some(id) = board {
                    self.notice = None;
                    self.open_board(context, &id);
                    return;
                }
            }
        }
        if self.current() == View::Board
            || (self.current() == View::Home && self.tab == Tab::Bookmarks)
        {
            let held: Vec<Bookmark> = if self.current() == View::Home || self.board.id.is_empty() {
                self.cache.bookmarks.clone()
            } else {
                self.board.items.clone()
            };
            if let Some(bookmark) = held
                .iter()
                .find(|bookmark| action == action_id(&format!("bookmark-{}", bookmark.id)))
            {
                self.open_saved(context, &bookmark.id, &bookmark.title);
                return;
            }
        }
        if let Some(item) = self.item_for(action, "menu") {
            self.menu = Some(item.id);
        } else if let Some(item) = self.item_for(action, "article") {
            self.open_article(context, &item.id, &item.title);
        } else if let Some(id) = self.menu.clone() {
            let mark = [
                ("mark-read", Mark::Read),
                ("keep-unread", Mark::Unread),
                ("later", Mark::Later),
                ("not-later", Mark::NotLater),
            ]
            .into_iter()
            .find(|(name, _)| action == action_id(name))
            .map(|(_, mark)| mark);
            if let Some(mark) = mark {
                self.menu = None;
                self.change(context, &id, mark);
            }
        }
    }

    /// Page turns and the reader's own controls, then Back.
    fn reading_action(&mut self, context: &mut Context, action: ActionId) {
        // The bar stays, so the reader's own switch for hiding it does nothing.
        if action == action_id(kobo_read::action::FULL_PAGE) {
            return;
        }
        if self.ended {
            self.ended_action(context, action);
            return;
        }
        // Turning on from the last page is how an article ends.
        if action == action_id(kobo_read::action::FORWARD)
            && self
                .book
                .reader_mut()
                .is_some_and(|reader| !reader.can_go_forward())
        {
            self.ended = true;
            return;
        }
        if self.book.memory().is_some() {
            match self.book.act(context, action) {
                Some(kobo_read::Outcome::Close) => self.leave_article(context),
                Some(kobo_read::Outcome::Save) => self.keep_position(context),
                Some(kobo_read::Outcome::Light(level)) => {
                    context.device().set_frontlight(level);
                    self.keep_position(context);
                }
                None if action == ActionId::BACK => self.leave_article(context),
                _ => {}
            }
        } else if action == ActionId::BACK {
            self.leave_article(context);
        }
    }

    /// What the end-of-article screen answers: on to the next article, back to
    /// the list, or back onto the last page.
    fn ended_action(&mut self, context: &mut Context, action: ActionId) {
        if action == action_id("next-article") || action == action_id(kobo_read::action::FORWARD) {
            self.open_next(context);
        } else if action == action_id("article-list") {
            self.leave_article(context);
        } else if action == ActionId::BACK || action == action_id(kobo_read::action::BACK) {
            self.ended = false;
        }
    }

    fn end_screen(&self) -> Screen {
        let screen = ScreenBuilder::new("webbites").top_bar(self.reading_title.clone());
        let screen = match &self.next_up {
            Some(next) => screen
                .splash(
                    Some(Glyph::Check),
                    "End of article",
                    format!("Next: {}", next.title),
                )
                .primary_button("next-article", "Next article"),
            None => screen.splash(
                Some(Glyph::Check),
                "End of article",
                "That was the last one in this list.",
            ),
        };
        screen.button("article-list", "Back to the list").build()
    }

    /// Closes this article and opens the one after it, from the same list.
    fn open_next(&mut self, context: &mut Context) {
        let Some(next) = self.next_up.take() else {
            self.leave_article(context);
            return;
        };
        let back = self.returns_to.take();
        self.kept.stop_opening();
        self.close_reading(context);
        self.ended = false;
        // Opening reads the list it was opened from, so the view is put back.
        self.view = back.filter(|view| !matches!(view, View::Home));
        if next.bookmark {
            self.open_saved(context, &next.id, &next.title);
        } else {
            self.open_article(context, &next.id, &next.title);
        }
    }

    /// The article after `id` in the list on screen: unread ones only in a
    /// list of what is unread.
    fn article_after(&self, id: &str) -> Option<NextUp> {
        let unread_only = |item: &&Item| !item.read || item.id == id;
        let items: Vec<&Item> = match (self.current(), self.tab) {
            (View::Feed, _) => self.feed.items.iter().filter(unread_only).collect(),
            (_, Tab::Later) => self.cache.later.iter().collect(),
            _ => self.cache.unread.iter().filter(unread_only).collect(),
        };
        let at = items.iter().position(|item| item.id == id)?;
        items.get(at + 1).map(|item| NextUp {
            id: item.id.clone(),
            title: item.title.clone(),
            bookmark: false,
        })
    }

    fn bookmark_after(&self, id: &str) -> Option<NextUp> {
        let items: &[Bookmark] = if self.current() == View::Board && !self.board.id.is_empty() {
            &self.board.items
        } else {
            &self.cache.bookmarks
        };
        let at = items.iter().position(|bookmark| bookmark.id == id)?;
        items.get(at + 1).map(|bookmark| NextUp {
            id: bookmark.id.clone(),
            title: bookmark.title.clone(),
            bookmark: true,
        })
    }

    fn returned(&mut self, context: &mut Context) {
        if std::mem::take(&mut self.resume_sign_in) {
            self.begin_sign_in(context, None);
        }
    }
}

impl KoboApp for App {
    fn on_start(&mut self, context: &mut Context) {
        self.auth = Auth::Checking;
        // Ask the runtime whether a key is already kept, and the store whether
        // the owner signed out. Nothing is shown as signed in until both agree.
        context.secrets().check(&[api::SECRET]);
        context.store().load(SESSION);
        context.store().load(pending::KEY);
        context.store().load(READING);
        context.store().load(settings::KEY);
        Keeper::start(context);
        self.open_snapshot(context);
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
        self.keep_position(context);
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
        match request {
            DeviceRequest::CheckSecrets { .. } => self.on_key_check(context, &result),
            DeviceRequest::SetServerSecret { .. } => {
                if let Auth::Saving(saving) = self.auth {
                    self.saved_key(context, saving, &result);
                }
            }
            _ => {}
        }
        self.show(context);
    }

    fn on_load(&mut self, context: &mut Context, key: &str, result: StoreResult) {
        if key == SESSION {
            self.signed_out_flag = Some(matches!(
                &result,
                StoreResult::Loaded { value: Some(value), .. } if value == b"out"
            ));
            self.decide(context);
        } else if key == kept::KEY {
            self.kept.loaded(context, &result);
            self.keep_offline(context);
        } else if key == settings::KEY {
            if let StoreResult::Loaded {
                value: Some(bytes), ..
            } = &result
            {
                self.settings = Settings::decode(bytes);
            }
        } else if key.starts_with(kobo_sdk::CACHE_PREFIX) {
            self.thumbs.looked(context, key, &result);
        } else if key == READING {
            self.progress.load(result);
        } else if key == pending::KEY {
            self.pending.load(&result);
            self.flush_changes(context);
            if self.latch.sync_when_sent && self.pending.is_empty() {
                self.latch.sync_when_sent = false;
                self.begin_sync(context);
            }
        } else if let Some(snapshot) = self.snapshot.as_mut().filter(|s| s.key == key) {
            let event = snapshot.stored(context, &result);
            self.snapshot_event(context, event);
        }
        self.show(context);
    }

    fn on_save(&mut self, context: &mut Context, key: &str, result: StoreResult) {
        if key == kept::KEY {
            self.kept.saved(context, &result);
        } else if key == READING {
            self.progress.saved(context, result);
        } else if key == pending::KEY {
            self.pending.stored(context, &result);
        } else if let Some(snapshot) = self.snapshot.as_mut().filter(|s| s.key == key) {
            let event = snapshot.stored(context, &result);
            self.snapshot_event(context, event);
        }
        self.show(context);
    }

    fn on_shelf(&mut self, context: &mut Context, name: &str, result: StoreResult) {
        match self.kept.shelf(context, name, &result) {
            Heard::Elsewhere => {}
            Heard::Opened(id, kept) => {
                self.kept_arrived(context, &id, kept);
                self.show(context);
                return;
            }
            Heard::Unreadable(id) => {
                if self.current() == View::Opening {
                    self.fetch_article(context, &id);
                }
                self.show(context);
                return;
            }
            Heard::Quiet | Heard::Changed => {
                self.show(context);
                return;
            }
        }
        if let Some(snapshot) = self.snapshot.as_mut().filter(|s| s.owns_file(name)) {
            let event = snapshot.shelf(context, &result);
            self.snapshot_event(context, event);
            self.show(context);
        }
    }

    fn on_action(&mut self, context: &mut Context, action: ActionId) {
        if self.signed_in() && self.note.is_open() {
            self.note_action(context, action);
            self.show(context);
            return;
        }
        if self.signed_in() {
            match self.current() {
                View::Reading => self.reading_action(context, action),
                View::Opening => {
                    if action == ActionId::BACK {
                        self.leave_article(context);
                    }
                }
                View::Home | View::Feed | View::Board => self.list_action(context, action),
                View::Options => self.options_action(context, action),
                View::Offline => self.offline_action(context, action),
            }
        } else {
            self.sign_in_action(context, action);
        }
        self.show(context);
    }

    fn on_task(&mut self, context: &mut Context, task: TaskId, outcome: TaskOutcome) {
        if self.kept.owns(task) {
            self.kept.task(context, task, &outcome);
            self.show(context);
            return;
        }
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
        if self.book.woke(context, task, &outcome) != Step::Elsewhere {
            if self.current() == View::Reading {
                self.show(context);
            }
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
            Awaiting::Sync => self.synced(context, &outcome),
            Awaiting::Page(listing, hops) => self.paged(context, listing, hops, &outcome),
            Awaiting::Detail(id) => self.detail_arrived(context, &id, &outcome),
            Awaiting::File(_) => self.file_arrived(context, &outcome),
            Awaiting::Change(..) => self.changed(context, &outcome),
            Awaiting::MarkAll(feed) => self.marked_all(context, feed.as_deref(), &outcome),
            Awaiting::Figure(name) => self.figure_arrived(context, &name, &outcome),
            Awaiting::BoardKeep(id) => self.board_kept(context, &id, &outcome),
            Awaiting::Note(text) => self.note_saved(context, &text, &outcome),
            Awaiting::FeedKeep(id, staged, hops) => {
                self.feed_kept(context, &id, staged, hops, &outcome);
            }
            Awaiting::Extract(id) => self.extract_arrived(context, &id, &outcome),
        }
        // A lane the keeper could not have a moment ago may be free now.
        self.kept.pump(context);
        self.show(context);
    }
}

/// A refusal from a board route is the route being unavailable, not the key
/// being revoked: boards are a bonus, and the routes that decide the sign-in
/// are asked first in every sync. A server that does not take the key on
/// those routes yet must not sign the reader out.
fn refusal_as_missing(outcome: &TaskOutcome) -> Option<TaskOutcome> {
    matches!(outcome, TaskOutcome::Failed(TaskError::Unauthorized))
        .then_some(TaskOutcome::Failed(TaskError::NotFound))
}

/// How long ago an article may have been published, in words.
fn age_words(days: u8) -> String {
    match days {
        0 => "Any time".into(),
        1 => "Day".into(),
        7 => "Week".into(),
        30 => "Month".into(),
        days => format!("{days} days"),
    }
}

/// The reader's own clock, in milliseconds since 1970, when it has one.
fn now_millis() -> Option<u64> {
    use kobo_sdk::clock::Clock as _;
    kobo_sdk::clock::SystemClock::reader()
        .now()
        .ok()
        .map(|moment| moment.unix_millis)
}

/// Whether something published at `published` is no older than `days` days at
/// `now`. Anything that cannot be told is kept, so a reader with a wrong clock
/// or an odd date is never left with nothing.
fn within_days(published: &str, days: u8, now: Option<u64>) -> bool {
    if days == 0 {
        return true;
    }
    let (Some(now), Some(then)) = (now, kobo_sdk::when::stamp_millis(published)) else {
        return true;
    };
    now.saturating_sub(then) <= u64::from(days) * 86_400_000
}

/// What a reading position is kept under.
fn reading_name(id: &str, bookmark: bool) -> String {
    if bookmark {
        format!("webbites-bookmark:{id}")
    } else {
        format!("webbites:{id}")
    }
}

fn unread_words(count: u32) -> String {
    match count {
        0 => "All read".into(),
        count => format!("{count} unread"),
    }
}

/// `example.com` from `https://example.com/a/b`, or nothing.
fn host_of(url: &str) -> String {
    url.strip_prefix("https://")
        .or_else(|| url.strip_prefix("http://"))
        .and_then(|rest| rest.split(['/', '?', '#']).next())
        .map(|host| host.trim_start_matches("www.").to_owned())
        .filter(|host| !host.is_empty() && host.len() <= 80)
        .unwrap_or_default()
}

fn main() -> ExitCode {
    kobo_sdk::run("webbites", App::default()).map_or_else(
        |e| {
            eprintln!("webbites: {e}");
            ExitCode::FAILURE
        },
        |()| ExitCode::SUCCESS,
    )
}
