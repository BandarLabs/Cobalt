//! `WebBites` on the public Cobalt SDK: sign in by QR code, read your RSS feeds,
//! browse your bookmarks.
//!
//! The account key is minted on the website when you approve the QR code on
//! your phone. This app hands it straight to the runtime and never holds it
//! again: every request after that names the credential `webbites`, and the
//! runtime attaches the key to requests for `api.webbites.io` and nowhere else.
mod api;
mod model;
mod pending;
#[cfg(test)]
mod tests;

use api::{Mark, Pairing, Poll, Source};
use kobo_bookview::positions::{self, Progress, KEY as READING};
use kobo_bookview::{BookView, Step};
use kobo_sdk::failure::Service;
use kobo_sdk::snapshot::{Snapshot, SnapshotEvent};
use kobo_sdk::{
    action_id, ActionId, BannerLevel, Context, DenyReason, DeviceRequest, DeviceResult, Glyph,
    KoboApp, Position, Screen, ScreenBuilder, StoreResult, Task, TaskError, TaskId, TaskOutcome,
};
use model::{Cache, Detail, Item, Subscription};
use pending::Pending;
use std::process::ExitCode;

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
            Self::Bookmarks => "Saved",
            Self::Account => "Account",
        }
    }

    const fn title(self) -> &'static str {
        match self {
            Self::Feeds => "WebBites feeds",
            Self::Unread => "Unread",
            Self::Later => "Read later",
            Self::Bookmarks => "Bookmarks",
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
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Part {
    Subscriptions,
    Unread,
    Later,
    Bookmarks,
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

/// An article being fetched for reading.
#[derive(Debug)]
struct Opening {
    title: String,
    detail: Option<Detail>,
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
    returns_to: Option<View>,
    tasks: Vec<(TaskId, Awaiting)>,
    sync: Option<Syncing>,
    unreachable: bool,
    notice: Option<(BannerLevel, String)>,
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
        self.sync = None;
        self.latch.sync_when_sent = false;
        self.close_reading(context);
        self.cache = Cache::default();
        self.feed = FeedList::default();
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
                .bookmarks
                .len()
                .max(cache.unread.len())
                .max(cache.later.len());
            if longest <= 1 {
                return Cache::default().encode();
            }
            let keep = longest / 2;
            cache.bookmarks.truncate(keep);
            cache.unread.truncate(keep);
            cache.later.truncate(keep);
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

    fn synced(&mut self, context: &mut Context, outcome: &TaskOutcome) {
        let Some(mut syncing) = self.sync.take() else {
            return;
        };
        let TaskOutcome::Completed(bytes) = outcome else {
            self.sync_failed(context, syncing.part, outcome);
            return;
        };
        match syncing.part {
            Part::Subscriptions => match api::parse_subscriptions(bytes) {
                Ok((subs, total)) => {
                    self.cache.subs = subs;
                    self.cache.total_unread = total;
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
                    self.sync_done(context);
                }
                Err(error) => {
                    self.notice = Some((BannerLevel::Error, error.message().into()));
                    self.keep_cache(context);
                }
            },
        }
    }

    fn next_part(&mut self, context: &mut Context, part: Part) {
        let task = match part {
            Part::Unread => api::items(&Source::Unread, None),
            Part::Later => api::items(&Source::Later, None),
            Part::Bookmarks => api::bookmarks(None),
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
            for item in &mut self.feed.items {
                item.read = true;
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
        };
        if self.spawn(context, task, Awaiting::Page(listing, 0)) {
            self.notice = Some((BannerLevel::Info, "Loading more…".into()));
        }
    }

    fn paged(&mut self, context: &mut Context, listing: Listing, hops: u8, outcome: &TaskOutcome) {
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
            matches!(a, Awaiting::Detail(_) | Awaiting::File(_))
        });
        self.returns_to = Some(self.current());
        self.opening = Some(Opening {
            title: title.to_owned(),
            detail: None,
        });
        self.view = Some(View::Opening);
        if !self.spawn(context, api::item(id), Awaiting::Detail(id.to_owned())) {
            self.leave_article(context);
        }
    }

    fn detail_arrived(&mut self, context: &mut Context, id: &str, outcome: &TaskOutcome) {
        if self.current() != View::Opening {
            return;
        }
        let TaskOutcome::Completed(bytes) = outcome else {
            self.leave_article(context);
            self.say(context, outcome, "This article could not be opened.");
            return;
        };
        let detail = match api::parse_detail(bytes) {
            Ok(detail) => detail,
            Err(error) => {
                self.leave_article(context);
                self.notice = Some((BannerLevel::Error, error.message().into()));
                return;
            }
        };
        // Opening an article is what marks it read, the way it does in every
        // feed reader, and it is queued here so an article read on a train
        // is already waiting when the Wi-Fi returns.
        self.change(context, id, Mark::Read);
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
        let markup = detail.markup(file);
        self.open_markup(
            context,
            &format!("webbites:{}", detail.id),
            &detail.title,
            &markup,
        );
    }

    fn open_markup(&mut self, context: &mut Context, name: &str, title: &str, markup: &str) {
        let id = positions::identity(name);
        let memory = self.progress.memory(&id);
        self.reading_id = Some(id);
        title.clone_into(&mut self.reading_title);
        self.book
            .open(context, kobo_doc::html::parse(markup), memory);
        self.view = Some(View::Reading);
        self.keep_position(context);
    }

    fn open_bookmark(&mut self, context: &mut Context, index: usize) {
        let Some(bookmark) = self.cache.bookmarks.get(index) else {
            return;
        };
        let (name, title, markup) = (
            format!("webbites-bookmark:{}", bookmark.id),
            bookmark.title.clone(),
            bookmark.markup(),
        );
        self.returns_to = Some(self.current());
        self.open_markup(context, &name, &title, &markup);
    }

    /// Back from waiting for, or reading, an article.
    fn leave_article(&mut self, context: &mut Context) {
        self.cancel(context, |a| {
            matches!(a, Awaiting::Detail(_) | Awaiting::File(_))
        });
        self.close_reading(context);
        self.opening = None;
        self.view = match self.returns_to.take() {
            Some(View::Feed) => Some(View::Feed),
            _ => None,
        };
    }

    fn close_reading(&mut self, context: &mut Context) {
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
        let (screen, pages) = match &self.auth {
            Auth::SignedIn if self.confirm.is_some() => (self.confirmation(), 1),
            Auth::SignedIn => match self.current() {
                View::Home => self.home(context),
                View::Feed => self.feed_screen(context),
                View::Opening => (self.opening_screen(), 1),
                View::Reading => (self.reading_screen(), 1),
            },
            _ => (self.sign_in_screen(context), 1),
        };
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
                Self::item_rows(&self.unread_items(), false),
                self.cache.unread_next.as_ref().map(|_| Listing::Unread),
            ),
            Tab::Later => (
                Self::item_rows(&self.cache.later.iter().collect::<Vec<_>>(), true),
                self.cache.later_next.as_ref().map(|_| Listing::Later),
            ),
            Tab::Bookmarks => (
                self.bookmark_rows(),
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
        };
        let mut rows = vec![all];
        rows.extend(self.cache.subs.iter().map(|sub| Row {
            action: format!("feed-{}", sub.id),
            title: sub.title.clone(),
            summary: unread_words(sub.unread),
            glyph: Glyph::Rss,
            menu: String::new(),
        }));
        rows
    }

    fn item_rows(items: &[&Item], shelf: bool) -> Vec<Row> {
        items
            .iter()
            .map(|item| Self::item_row(item, shelf))
            .collect()
    }

    fn item_row(item: &Item, shelf: bool) -> Row {
        let mut parts = vec![item.feed.clone(), model::day(&item.published)];
        if !item.read && shelf {
            parts.push("Unread".into());
        }
        if item.later && !shelf {
            parts.push("Read later".into());
        }
        parts.retain(|part| !part.is_empty());
        Row {
            action: format!("article-{}", item.id),
            title: item.title.clone(),
            summary: parts.join(" - "),
            glyph: if item.read { Glyph::Check } else { Glyph::News },
            menu: format!("menu-{}", item.id),
        }
    }

    fn bookmark_rows(&self) -> Vec<Row> {
        self.cache
            .bookmarks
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
        let clamped: Vec<(String, String)> = rows
            .iter()
            .map(|row| {
                (
                    context.clamped_row_with_menu(&row.title, 2, nav_bar),
                    context.one_line_row_with_menu(&row.summary, nav_bar),
                )
            })
            .collect();
        let borrowed: Vec<(&str, &str)> = clamped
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
        let mut screen = prefix().rows_with_menu(shown.iter().map(|&row| {
            (
                rows[row].action.clone(),
                clamped[row].0.clone(),
                clamped[row].1.clone(),
                rows[row].glyph,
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
                .top_bar_glyph("mark-all", "Mark all read", Glyph::Check),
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
            Self::item_rows(&self.feed.items.iter().collect::<Vec<_>>(), true),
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
            if self.menu.take().is_none() && self.current() == View::Feed {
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
        } else if action == action_id("sign-out") {
            self.confirm = Some(Confirm::SignOut);
        } else if action == action_id("more") {
            let listing = match (self.current(), self.tab) {
                (View::Feed, _) => Listing::Feed,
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
            if let Some(index) = self
                .cache
                .bookmarks
                .iter()
                .position(|bookmark| action == action_id(&format!("bookmark-{}", bookmark.id)))
            {
                self.open_bookmark(context, index);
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
        if key == READING {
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
        if let Some(snapshot) = self.snapshot.as_mut().filter(|s| s.owns_file(name)) {
            let event = snapshot.shelf(context, &result);
            self.snapshot_event(context, event);
            self.show(context);
        }
    }

    fn on_action(&mut self, context: &mut Context, action: ActionId) {
        if self.signed_in() {
            match self.current() {
                View::Reading => self.reading_action(context, action),
                View::Opening => {
                    if action == ActionId::BACK {
                        self.leave_article(context);
                    }
                }
                View::Home | View::Feed => self.list_action(context, action),
            }
        } else {
            self.sign_in_action(context, action);
        }
        self.show(context);
    }

    fn on_task(&mut self, context: &mut Context, task: TaskId, outcome: TaskOutcome) {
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
        }
        self.show(context);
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
