mod miniflux;
mod pending;

use kobo_bookview::illustrations::Illustrations;
use kobo_bookview::positions::{Progress, KEY as READING};
use kobo_bookview::BookView;
use kobo_sdk::keyboard::{TextEntry, Typing};
use kobo_sdk::snapshot::{Snapshot, SnapshotEvent};
use kobo_sdk::{
    action_id, ActionId, BannerLevel, Context, DeviceRequest, DeviceResult, FieldKind, Glyph,
    KoboApp, Position, Screen, ScreenBuilder, StoreResult, TaskId, TaskOutcome,
};
use miniflux::{Article, Status};
use pending::{Change, Pending};
use std::process::ExitCode;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum View {
    Shelf,
    Reading,
    Settings,
    Directory,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Setting {
    Server,
}

/// The fix for every account problem, said where the owner reads it.
const ACCOUNT_FIX: &str =
    "Run kobo connect rss-miniflux on your computer to tie the key to your server.";

/// How much of the first-run screen the panel has room for, most first.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Shape {
    Marked,
    Plain,
    Compact,
}

/// What Check again says when the computer has sent nothing. The banner that
/// says it carries Check again itself, so the sentence need not tell the
/// owner to check again.
const NO_ACCOUNT_YET: &str = "No account has arrived yet.";

/// Which articles the shelf is showing.
///
/// Three views of one downloaded batch rather than three requests. A reader on
/// a train who taps Starred is not owed a spinner: everything the tabs draw
/// arrived together and is already on the device.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
enum Tab {
    #[default]
    Unread,
    Starred,
    History,
}

impl Tab {
    const ORDER: [Self; 3] = [Self::Unread, Self::Starred, Self::History];

    const fn index(self) -> usize {
        match self {
            Self::Unread => 0,
            Self::Starred => 1,
            Self::History => 2,
        }
    }

    const fn action(self) -> &'static str {
        match self {
            Self::Unread => "unread",
            Self::Starred => "starred",
            Self::History => "history",
        }
    }

    const fn label(self) -> &'static str {
        match self {
            Self::Unread => "Unread",
            Self::Starred => "Starred",
            Self::History => "History",
        }
    }

    const fn nothing_here(self) -> (&'static str, &'static str) {
        match self {
            Self::Unread => ("No unread articles", "Sync to check for new ones."),
            Self::Starred => (
                "No starred articles",
                "Star an article and it is kept here.",
            ),
            Self::History => (
                "Nothing read yet",
                "Articles you have read appear here after they are opened.",
            ),
        }
    }
}

/// What the outstanding request will answer.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Awaiting {
    /// One of the three lists a sync is made of, by its place in the order.
    Sync(usize),
    /// The page behind a summary-only article.
    Full(u64),
    /// The change at the head of the queue.
    Change(u64, Change),
    /// Whether the article is starred now, for a Miniflux that can only flip it.
    StarState(u64, Change),
    /// The same change put the other way this Miniflux takes it.
    Instead(u64, Change),
    /// Where a chosen feed can be filed.
    Categories(usize),
    /// Following a chosen feed.
    Subscribe(usize),
}

/// Public feeds, opened only after the reader chooses one.
const STARTER_FEEDS: &[(&str, &str, &str)] = &[
    (
        "BBC Science & Environment",
        "Science and environmental reporting",
        "https://feeds.bbci.co.uk/news/science_and_environment/rss.xml",
    ),
    (
        "NASA Science",
        "Space, Earth and discoveries from NASA",
        "https://science.nasa.gov/feed/",
    ),
];

const CONFIG: &str = "config";

#[derive(Default)]
struct Reader {
    server: String,
    credential: String,
    articles: Vec<Article>,
    /// The lists of a sync in progress, merged as they arrive.
    arriving: Vec<Article>,
    tab: Tab,
    page: usize,
    open: Option<usize>,
    menu_open: Option<usize>,
    view: Option<View>,
    /// Suggested feeds can be opened from setup or settings; Back retraces that step.
    directory_return: Option<(View, usize)>,
    snapshot: Option<Snapshot>,
    book: BookView,
    illustrations: Illustrations,
    progress: Progress,
    reading_id: Option<String>,
    changes: Pending,
    /// Whether the last change sent came back unanswered.
    unreachable: bool,
    task: Option<(TaskId, Awaiting)>,
    /// The last thing the app has to say, at the level its meaning asks
    /// for: a finished sync is a success, an unsaved write an error, and a
    /// Miniflux out of reach something to attend to.
    notice: Option<(BannerLevel, String)>,
    /// The server address, typed on the runtime's keyboard.
    address: TextEntry,
    editing: Option<Setting>,
    /// A Check again is waiting for the saved address to come back.
    checking: bool,
    /// Whether an account that arrived from the computer still has its first
    /// sync to come.
    first_sync: FirstSync,
}

/// The first sync of an account `kobo connect` has just put on the reader.
///
/// Connecting used to land on "No unread articles. Sync to check for new
/// ones.", which no sync had said. The sync now starts by itself, but only
/// once the key is known to be on the reader as well as the address: an
/// address typed on the reader before the key arrives is half an account,
/// and syncing it said "No Miniflux account is on this reader" in the middle
/// of setting one up.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
enum FirstSync {
    /// Nothing to start: no account has arrived, it has synced before, or
    /// its first sync has begun.
    #[default]
    Idle,
    /// Waiting for the saved articles to open and the runtime to say
    /// whether the key is installed.
    Due { key: Option<bool> },
}

impl Reader {
    fn service(&self) -> kobo_sdk::failure::Service<'_> {
        let service = kobo_sdk::failure::Service::new("Miniflux").fixed_by(ACCOUNT_FIX);
        if self.server.is_empty() {
            service
        } else {
            service.at(&self.server)
        }
    }

    fn configured(&self) -> bool {
        kobo_sdk::is_server_address(&self.server) && !self.credential.is_empty()
    }

    fn open_snapshot(&mut self, context: &mut Context) {
        if !self.configured() {
            return;
        }
        let snapshot = Snapshot::new(&format!(
            "miniflux-articles-v1:{}\n{}",
            self.server, self.credential
        ))
        .at_most(miniflux::MAX_RESPONSE);
        snapshot.start(context);
        self.snapshot = Some(snapshot);
    }

    /// Starts the first sync of a newly connected account once everything
    /// it needs is known: the account has nothing saved on this reader yet,
    /// and the key `kobo connect` checked against the server is installed.
    /// A key that is missing, or a runtime that cannot say, leaves the shelf
    /// waiting for Sync as before, so setup never ends on an account error.
    fn start_first_sync(&mut self, context: &mut Context) {
        let FirstSync::Due { key } = self.first_sync else {
            return;
        };
        let Some(snapshot) = &self.snapshot else {
            return;
        };
        if snapshot.busy() {
            return;
        }
        let never_synced =
            snapshot.bytes.is_none() && !snapshot.retryable() && self.articles.is_empty();
        if !never_synced || self.task.is_some() || key == Some(false) {
            self.first_sync = FirstSync::Idle;
            return;
        }
        if key == Some(true) {
            self.first_sync = FirstSync::Idle;
            self.sync(context);
        }
    }

    /// Whether the shelf is empty only because the first articles are still
    /// on their way, so it says when they come rather than that there are
    /// none.
    ///
    /// Not while the saved articles are still opening: on every launch they
    /// are, and most of the time they are there.
    fn first_articles_coming(&self) -> bool {
        let opened_empty = self
            .snapshot
            .as_ref()
            .is_some_and(|snapshot| !snapshot.busy() && snapshot.bytes.is_none());
        self.articles.is_empty()
            && (matches!(self.task, Some((_, Awaiting::Sync(_))))
                || (opened_empty
                    && matches!(
                        self.first_sync,
                        FirstSync::Due {
                            key: None | Some(true)
                        }
                    )))
    }

    fn snapshot_event(&mut self, event: Option<SnapshotEvent>) {
        match event {
            Some(SnapshotEvent::Loaded) => {
                if let Some(bytes) = self.snapshot.as_ref().and_then(|s| s.bytes.as_deref()) {
                    match miniflux::parse_entries(bytes) {
                        Ok(articles) => {
                            self.articles = articles;
                            self.page = 0;
                        }
                        Err(_) => {
                            self.notice = Some((
                                BannerLevel::Error,
                                "Saved articles could not be read. Sync to download them again."
                                    .into(),
                            ));
                        }
                    }
                }
            }
            Some(SnapshotEvent::Failed) => {
                self.notice = Some((
                    BannerLevel::Error,
                    "Articles could not be saved or opened. Retry saving before closing.".into(),
                ));
            }
            // A save that landed says nothing: the articles were already on
            // screen, and a line congratulating the store would push the
            // reader's list down a row for no news at all.
            Some(SnapshotEvent::Saved) | None => {}
        }
    }

    /// Writes the batch back out, including anything fetched since the sync.
    fn keep_articles(&mut self, context: &mut Context) {
        let bytes = miniflux::encode_entries(&self.articles);
        if !self
            .snapshot
            .as_mut()
            .is_some_and(|snapshot| snapshot.save(context, bytes))
        {
            self.notice = Some((
                BannerLevel::Error,
                "New articles are not saved. Retry saving before closing.".into(),
            ));
        }
    }

    // What the reader sees, which is the downloaded article with every local
    // change laid over it. A change that has not reached Miniflux is still
    // something this reader did, and a star that disappeared until the next
    // sync would read as the tap having missed.

    fn shown_status(&self, article: &Article) -> Status {
        self.changes
            .changes_to(article.id)
            .fold(article.status, |status, change| match change {
                Change::Read => Status::Read,
                Change::Unread => Status::Unread,
                Change::Archive => Status::Removed,
                Change::Star | Change::Unstar => status,
            })
    }

    fn shown_starred(&self, article: &Article) -> bool {
        self.changes
            .changes_to(article.id)
            .fold(article.starred, |starred, change| match change {
                Change::Star => true,
                Change::Unstar => false,
                _ => starred,
            })
    }

    /// The articles this tab draws, as indices into the downloaded batch.
    fn listed(&self) -> Vec<usize> {
        self.articles
            .iter()
            .enumerate()
            .filter(|(_, article)| {
                let status = self.shown_status(article);
                match self.tab {
                    _ if status == Status::Removed => false,
                    Tab::Unread => status == Status::Unread,
                    Tab::Starred => self.shown_starred(article),
                    Tab::History => status == Status::Read,
                }
            })
            .map(|(index, _)| index)
            .collect()
    }

    fn retryable(&self) -> bool {
        self.snapshot.as_ref().is_some_and(Snapshot::retryable)
            || self.changes.failed
            || self.progress.failed
            || self.illustrations.can_retry()
    }

    /// The one line the shelf says about itself.
    ///
    /// Ordered by what a reader can do something about: something that needs
    /// retrying comes before a count of changes still to go out, which is only
    /// news.
    ///
    /// A write that did not land is an error, because it stays lost until
    /// the owner taps Retry saving; changes kept for a Miniflux that did not
    /// answer go out by themselves on the next sync, so they only ask for
    /// attention.
    fn notice(&self) -> Option<(BannerLevel, String)> {
        if let Some(notice) = &self.notice {
            return Some(notice.clone());
        }
        let error = |text: &str| Some((BannerLevel::Error, text.to_owned()));
        if self.changes.failed {
            return error("Your changes are not saved on this Kobo yet.");
        }
        if self.progress.failed {
            return error("Reading positions are not saved.");
        }
        if self.illustrations.can_retry() {
            return error("Some article images are not saved.");
        }
        // One sentence for both halves of the same fact. A reader whose train
        // went into a tunnel is owed "it did not go, and it is not lost",
        // which two separate lines said less clearly than one does.
        let waiting = self.changes.len();
        match (waiting, self.unreachable) {
            (0, _) => None,
            (1, false) => Some((BannerLevel::Info, "1 change waiting for Miniflux.".into())),
            (waiting, false) => Some((
                BannerLevel::Info,
                format!("{waiting} changes waiting for Miniflux."),
            )),
            (1, true) => Some((
                BannerLevel::Attention,
                "Miniflux did not answer. 1 change is kept and goes out on the next sync.".into(),
            )),
            (waiting, true) => Some((
                BannerLevel::Attention,
                format!(
                    "Miniflux did not answer. {waiting} changes are kept and go out on the next sync."
                ),
            )),
        }
    }

    fn shelf_prefix(&self, notice: Option<&(BannerLevel, String)>) -> ScreenBuilder {
        let screen = ScreenBuilder::new("rss-miniflux")
            .top_bar("Digest")
            .top_bar_glyph("sync", "Sync", Glyph::Refresh)
            .top_bar_glyph("settings", "Settings", Glyph::Settings)
            .tabs(
                self.tab.index(),
                Tab::ORDER.map(|tab| (tab.action(), tab.label())),
            );
        match notice {
            // Retry saving is the fix for what the banner says, so it is the
            // banner's own action rather than a control at the foot.
            Some((level, notice)) if self.retryable() => screen
                .banner(*level, notice)
                .banner_action("retry-save", "Retry saving"),
            Some((level, notice)) => screen.banner(*level, notice),
            None if self.retryable() => {
                screen.bottom_action_marked("retry-save", "Retry saving", Glyph::Refresh)
            }
            None => screen,
        }
    }

    fn shelf_rows(&self, context: &Context, listed: &[usize]) -> Vec<(String, String)> {
        listed
            .iter()
            .map(|&index| {
                let article = &self.articles[index];
                let mut summary = article.feed.clone();
                if self.shown_starred(article) {
                    summary.push_str(" · Starred");
                }
                if self.tab != Tab::Unread && self.shown_status(article) == Status::Unread {
                    summary.push_str(" · Unread");
                }
                (
                    context.clamped_row_with_menu(&article.title, 2, self.nav_bar()),
                    context.one_line_row_with_menu(&summary, self.nav_bar()),
                )
            })
            .collect()
    }

    fn nav_bar(&self) -> bool {
        self.retryable()
    }

    fn shelf_pages(
        &self,
        context: &Context,
        rows: &[(String, String)],
        notice: Option<&(BannerLevel, String)>,
    ) -> Vec<Vec<usize>> {
        let borrowed = rows
            .iter()
            .map(|(title, summary)| (title.as_str(), summary.as_str()))
            .collect::<Vec<_>>();
        let pages = context.paginate_rows_with_menu_under(
            &borrowed,
            self.nav_bar(),
            Position::AtTheFoot,
            &self.shelf_prefix(notice).build(),
        );
        if pages.is_empty() {
            vec![Vec::new()]
        } else {
            pages
        }
    }

    fn shelf(&self, context: &Context) -> Screen {
        let notice = self.notice();
        let screen = self.shelf_prefix(notice.as_ref());
        let listed = self.listed();
        if listed.is_empty() {
            // Under a failure on the banner, "No unread articles" is a guess:
            // the list is empty because nothing arrived, not because nothing
            // is there.
            let failed = notice
                .as_ref()
                .is_some_and(|(level, _)| *level != BannerLevel::Info);
            let (heading, detail) = if failed {
                (
                    "Nothing on this reader yet",
                    "Articles show here after a sync that works.",
                )
            } else if self.first_articles_coming() {
                (
                    "Nothing on this reader yet",
                    "Articles show here when the sync finishes.",
                )
            } else {
                self.tab.nothing_here()
            };
            return screen.splash(Some(Glyph::Rss), heading, detail).build();
        }
        let rows = self.shelf_rows(context, &listed);
        let pages = self.shelf_pages(context, &rows, notice.as_ref());
        let page = self.page.min(pages.len().saturating_sub(1));
        let shown = pages.get(page).cloned().unwrap_or_default();
        let mut screen = screen.rows_with_menu(shown.iter().map(|&row| {
            let index = listed[row];
            (
                format!("article-{index}"),
                rows[row].0.clone(),
                rows[row].1.clone(),
                if self.shown_starred(&self.articles[index]) {
                    Glyph::Bookmark
                } else {
                    Glyph::Rss
                },
                format!("article-menu-{index}"),
            )
        }));
        // The menu belongs to the row that opened it, and only while that row
        // is on the panel: a page turn with one open would hang a popover off
        // a control that is no longer drawn.
        if let Some(open) = self
            .menu_open
            .filter(|open| shown.iter().any(|&row| listed[row] == *open))
        {
            let article = &self.articles[open];
            let mut items = vec![if self.shown_starred(article) {
                ("unstar", "Remove star", Glyph::Bookmark)
            } else {
                ("star", "Star", Glyph::Bookmark)
            }];
            items.push(if self.shown_status(article) == Status::Unread {
                ("mark-read", "Mark read", Glyph::Check)
            } else {
                ("keep-unread", "Keep unread", Glyph::Circle)
            });
            items.push(("full-article", "Load full article", Glyph::Download));
            items.push(("archive", "Archive", Glyph::Trash));
            screen = screen.row_overflow(format!("article-menu-{open}"), true, items);
        }
        if pages.len() > 1 {
            screen = screen.page_turns("previous", "next").page_position(
                u16::try_from(page + 1).unwrap_or(u16::MAX),
                u16::try_from(pages.len()).unwrap_or(u16::MAX),
            );
        }
        screen.build()
    }

    fn settings(&self) -> Screen {
        ScreenBuilder::new("rss-miniflux")
            .top_bar("Digest settings")
            .field("server", &self.server, "https://miniflux.example")
            .field_label("Server address")
            .field_kind(FieldKind::Address)
            .secondary(
                "To change the account, run kobo connect rss-miniflux on your computer. \
                 It checks the token, ties it to your server and fills in the address here.",
            )
            .button("directory", "Suggested feeds")
            .build()
    }

    fn directory(&self, context: &Context) -> Screen {
        let rows: Vec<_> = STARTER_FEEDS
            .iter()
            .map(|(title, description, _)| (*title, *description))
            .collect();
        let pages = context.paginate_rows(&rows, false);
        let page = self.page.min(pages.len().saturating_sub(1));
        let mut screen = ScreenBuilder::new("rss-miniflux").top_bar("Suggested feeds");
        // The answer to Check again on the connect screen stays there: over
        // this list it read as news about the feeds.
        if let Some((level, notice)) = self
            .notice
            .as_ref()
            .filter(|(_, notice)| notice != NO_ACCOUNT_YET)
        {
            screen = screen.banner(*level, notice.clone());
        }
        screen = screen.rows(pages.get(page).into_iter().flatten().map(|&index| {
            (
                format!("starter-{index}"),
                rows[index].0,
                rows[index].1,
                Glyph::Rss,
            )
        }));
        screen
            .secondary("A feed is added to your Miniflux account after you choose it.")
            .build()
    }

    fn reading(&self) -> Screen {
        let title = self
            .open
            .and_then(|index| self.articles.get(index))
            .map_or_else(String::new, |article| article.title.clone());
        self.book.screen(&title).unwrap_or_else(|| {
            ScreenBuilder::new("rss-miniflux")
                .top_bar(title)
                .empty_state("This article arrived empty. Load the full article to read it.")
                .build()
        })
    }

    fn show(&mut self, context: &mut Context) {
        let view = self.view.unwrap_or(View::Shelf);
        if let Some(setting) = self.editing {
            let prompt = match setting {
                Setting::Server => "Miniflux server",
            };
            context.set_screen(
                ScreenBuilder::new("rss-miniflux")
                    .top_bar("Digest settings")
                    .text_entry(&self.address, prompt, "Save")
                    .build()
                    .with_own_back(true),
            );
            return;
        }
        let screen = match view {
            View::Shelf if !self.configured() => self.connect(context),
            View::Shelf => self.shelf(context),
            View::Reading => self.reading(),
            View::Settings => self.settings(),
            View::Directory => self.directory(context),
        };
        // Every view except the shelf was reached from another one, so Back
        // unwinds this application first and leaves it only from the shelf.
        context.set_screen(screen.with_own_back(view != View::Shelf || self.menu_open.is_some()));
    }

    /// The first-run screen: the one computer command, and the two things an
    /// owner can do without it.
    ///
    /// Once a check has found nothing, Check again is the action of the
    /// banner that says so, and the button under the command goes, so the
    /// control is offered once and the banner costs little more room than
    /// the button it replaces. Where even that does not fit, held sideways at
    /// the larger text sizes, the feed mark goes first, since it says nothing
    /// the heading does not, and then the heading is set as a section over
    /// the full width with the two other ways in side by side. Every word and
    /// every control is kept at every size.
    fn connect(&self, context: &Context) -> Screen {
        const TEXT: &str = "Connect here or on a computer. It asks for your server and API token.";
        let checked = self
            .notice
            .as_ref()
            .is_some_and(|(_, notice)| notice == NO_ACCOUNT_YET);
        let build = |shape: Shape| {
            let mut screen = ScreenBuilder::new("rss-miniflux").top_bar("Digest");
            if let Some((level, notice)) = &self.notice {
                screen = screen.banner(*level, notice.clone());
                if checked {
                    screen = screen.banner_action("check-again", "Check again");
                }
            }
            screen = match shape {
                Shape::Marked => screen.splash(Some(Glyph::Rss), "Connect Miniflux", TEXT),
                Shape::Plain => screen.splash(None, "Connect Miniflux", TEXT),
                Shape::Compact => screen.section("Connect Miniflux").secondary(TEXT),
            }
            .primary_button("settings", "Type the address here")
            .command("kobo connect rss-miniflux");
            if checked {
                screen
                    .outlined_button("directory", "Suggested feeds")
                    .build()
            } else {
                screen
                    .choices([
                        ("check-again", "Check again"),
                        ("directory", "Suggested feeds"),
                    ])
                    .build()
            }
        };
        let metrics = context.metrics();
        [Shape::Marked, Shape::Plain]
            .into_iter()
            .map(build)
            .find(|screen| {
                !screen
                    .diagnostics(&metrics, &kobo_sdk::Chrome::measuring(true))
                    .has_errors()
            })
            .unwrap_or_else(|| build(Shape::Compact))
    }

    fn spawn(&mut self, context: &mut Context, task: kobo_sdk::Task, awaiting: Awaiting) -> bool {
        if self.task.is_some() {
            return false;
        }
        // A change is sent once even through the retrying helper, because a
        // lost reply can follow an applied change.
        let started = context.spawn_retrying(task);
        if let Some(id) = started {
            self.task = Some((id, awaiting));
            return true;
        }
        self.notice = Some((
            BannerLevel::Attention,
            "This Kobo could not start the request. Try again.".into(),
        ));
        false
    }

    fn sync(&mut self, context: &mut Context) {
        if !self.configured() {
            self.view = Some(View::Settings);
            return;
        }
        if self.task.is_some() {
            return;
        }
        if self.snapshot.is_none() {
            self.open_snapshot(context);
            self.notice = Some((
                BannerLevel::Info,
                "Opening saved articles. Choose Sync when they are ready.".into(),
            ));
            return;
        }
        if self.snapshot.as_ref().is_some_and(Snapshot::busy) {
            self.notice = Some((
                BannerLevel::Info,
                "Saved articles are still being opened or updated. Try Sync again shortly.".into(),
            ));
            return;
        }
        // Changes first. A sync that ran before them would download the state
        // they are about to change and show the reader their own tap undone.
        if self.flush_changes(context) {
            self.notice = Some((
                BannerLevel::Info,
                "Sending your changes to Miniflux…".into(),
            ));
            return;
        }
        self.notice = Some((BannerLevel::Info, "Syncing articles…".into()));
        self.unreachable = false;
        self.arriving.clear();
        self.fetch_part(context, 0);
    }

    /// Asks for one of the three lists a sync is made of.
    fn fetch_part(&mut self, context: &mut Context, at: usize) {
        let Some((part, depth)) = miniflux::Part::ORDER.get(at).copied() else {
            self.batch_arrived(context);
            return;
        };
        let task = miniflux::entries(&self.server, &self.credential, part, depth);
        self.spawn(context, task, Awaiting::Sync(at));
    }

    /// Sends the change at the head of the queue, if there is one to send.
    fn flush_changes(&mut self, context: &mut Context) -> bool {
        if !self.configured() || self.task.is_some() {
            return false;
        }
        let Some((id, change)) = self.changes.next_change() else {
            return false;
        };
        let task = match change {
            Change::Read => miniflux::set_status(&self.server, &self.credential, id, Status::Read),
            Change::Unread => {
                miniflux::set_status(&self.server, &self.credential, id, Status::Unread)
            }
            Change::Archive => {
                miniflux::set_status(&self.server, &self.credential, id, Status::Removed)
            }
            Change::Star => miniflux::set_starred(&self.server, &self.credential, id, true),
            Change::Unstar => miniflux::set_starred(&self.server, &self.credential, id, false),
        };
        if self.spawn(context, task, Awaiting::Change(id, change)) {
            self.changes.begin();
            return true;
        }
        false
    }

    fn change(&mut self, context: &mut Context, index: usize, change: Change) {
        let Some(article) = self.articles.get(index) else {
            return;
        };
        let id = article.id;
        if !self.changes.push(context, id, change) {
            self.notice = Some((
                BannerLevel::Error,
                "This Kobo cannot hold more unsent changes. Sync first.".into(),
            ));
            return;
        }
        self.flush_changes(context);
    }

    fn open_article(&mut self, context: &mut Context, index: usize) {
        let Some(article) = self.articles.get(index) else {
            return;
        };
        self.menu_open = None;
        self.open = Some(index);
        self.view = Some(View::Reading);
        self.book.close(context);
        self.illustrations.close(context);
        let id = kobo_net::sha256::hex_digest(
            format!("miniflux:{}:{}", self.server, article.id).as_bytes(),
        );
        // Until this app could change the front light, its light button moved a
        // number and nothing else, and that number was saved. Obeying it now
        // would dim the lamp, or put it out, on opening an article. The page
        // takes the level the lamp is already at instead.
        let mut memory = self.progress.memory(&id);
        memory.light = None;
        self.reading_id = Some(id);
        let body = article.content.clone();
        let origin = article.url.clone();
        let unread = self.shown_status(article) == Status::Unread;
        if body.trim().is_empty() {
            self.notice = Some((
                BannerLevel::Info,
                "This feed supplied a summary only. Choose Load full article to fetch the rest."
                    .into(),
            ));
        }
        self.book
            .open(context, kobo_doc::html::parse(&body), memory);
        self.book.set_web_source(&origin);
        self.illustrations.open(context, &mut self.book, &origin);
        self.keep_position(context);
        // Opening an article is what marks it read, the way it does in every
        // feed reader. Doing it here rather than on the way out means an
        // article read on a train is already queued when the Wi-Fi returns.
        if unread {
            self.change(context, index, Change::Read);
        }
    }

    fn close_article(&mut self, context: &mut Context) {
        self.keep_position(context);
        self.illustrations.close(context);
        self.book.close(context);
        self.view = Some(View::Shelf);
        self.open = None;
        self.reading_id = None;
    }

    fn keep_position(&mut self, context: &mut Context) {
        if let (Some(id), Some(memory)) = (&self.reading_id, self.book.memory()) {
            self.progress.keep(context, id.clone(), memory.clone());
        }
    }

    fn persist_config(&self, context: &mut Context) {
        context
            .store()
            .save(CONFIG, format!("{}\n{}", self.server, self.credential));
    }

    fn settings_are_safe_to_change(&self) -> bool {
        !self
            .snapshot
            .as_ref()
            .is_some_and(|snapshot| snapshot.busy() || snapshot.retryable())
            && self.changes.len() == 0
    }
}

impl KoboApp for Reader {
    fn on_foreground(&mut self, context: &mut Context) {
        self.returned(context);
    }

    fn on_resume(&mut self, context: &mut Context) {
        self.returned(context);
    }

    fn on_start(&mut self, context: &mut Context) {
        self.credential = "miniflux".into();
        context.store().load(CONFIG);
        context.store().load(pending::KEY);
        context.store().load(READING);
        self.show(context);
    }

    fn on_load(&mut self, context: &mut Context, key: &str, result: StoreResult) {
        if self
            .illustrations
            .store(context, &mut self.book, key, &result, false)
        {
            self.show(context);
            return;
        }
        if key == READING {
            self.progress.load(result);
            self.show(context);
            return;
        }
        if key == pending::KEY {
            self.changes.load(&result);
            self.flush_changes(context);
            self.show(context);
            return;
        }
        if let Some(snapshot) = self.snapshot.as_mut().filter(|s| s.key == key) {
            let event = snapshot.stored(context, &result);
            self.snapshot_event(event);
            self.start_first_sync(context);
            self.show(context);
            return;
        }
        self.on_store(context, result);
    }

    fn on_device_result(
        &mut self,
        context: &mut Context,
        request: DeviceRequest,
        result: DeviceResult,
    ) {
        if let DeviceResult::Frontlight { percent } = result {
            if self.book.took_light(percent) {
                self.show(context);
            }
            return;
        }
        let DeviceRequest::CheckSecrets { names } = request else {
            return;
        };
        if let FirstSync::Due { key } = &mut self.first_sync {
            // Only an answer about this account's key counts; a refusal or
            // an old runtime that cannot check reads as no key.
            if names.contains(&self.credential) {
                *key = Some(matches!(
                    &result,
                    DeviceResult::Secrets { present } if present.contains(&self.credential)
                ));
            }
        }
        self.start_first_sync(context);
        self.show(context);
    }

    fn on_save(&mut self, context: &mut Context, key: &str, result: StoreResult) {
        if self
            .illustrations
            .store(context, &mut self.book, key, &result, false)
        {
            self.show(context);
            return;
        }
        if key == READING {
            self.progress.saved(context, result);
            self.show(context);
            return;
        }
        if key == pending::KEY {
            self.changes.stored(context, &result);
            self.show(context);
            return;
        }
        if let Some(snapshot) = self.snapshot.as_mut().filter(|s| s.key == key) {
            let event = snapshot.stored(context, &result);
            self.snapshot_event(event);
            self.show(context);
        }
    }

    fn on_shelf(&mut self, context: &mut Context, name: &str, result: StoreResult) {
        if self
            .illustrations
            .store(context, &mut self.book, name, &result, true)
        {
            self.show(context);
            return;
        }
        if let Some(snapshot) = self.snapshot.as_mut().filter(|s| s.owns_file(name)) {
            let event = snapshot.shelf(context, &result);
            self.snapshot_event(event);
            self.start_first_sync(context);
            self.show(context);
        }
    }

    fn on_store(&mut self, context: &mut Context, result: StoreResult) {
        if let StoreResult::Loaded { key, value } = result {
            if key == CONFIG {
                let before = (self.server.clone(), self.credential.clone());
                if let Some(value) = &value {
                    let saved = String::from_utf8_lossy(value);
                    let mut values = saved.lines();
                    values
                        .next()
                        .unwrap_or_default()
                        .clone_into(&mut self.server);
                    // A name typed under the old Settings field is still
                    // honoured; new setups always use "miniflux".
                    values
                        .next()
                        .filter(|name| !name.trim().is_empty())
                        .unwrap_or("miniflux")
                        .clone_into(&mut self.credential);
                }
                let changed = before != (self.server.clone(), self.credential.clone());
                if self.snapshot.is_none() || changed {
                    if changed {
                        self.articles.clear();
                        self.open = None;
                    }
                    self.snapshot = None;
                    self.open_snapshot(context);
                }
                // An account read back from the reader's state, which is
                // where `kobo connect` writes one once the server has
                // accepted its key. Whether that key is still installed is
                // asked before anything is synced with it.
                if changed && self.configured() {
                    self.first_sync = FirstSync::Due { key: None };
                    let name = self.credential.clone();
                    context.secrets().check(&[name.as_str()]);
                }
                if std::mem::take(&mut self.checking) && !self.configured() {
                    self.notice = Some((BannerLevel::Attention, NO_ACCOUNT_YET.into()));
                }
            }
            self.show(context);
        }
    }

    #[allow(clippy::too_many_lines)]
    fn on_action(&mut self, context: &mut Context, action: ActionId) {
        if let Some(setting) = self.editing {
            self.edit(context, setting, action);
            self.show(context);
            return;
        }
        // The open document answers its own page turns and controls first.
        if self.view == Some(View::Reading) && self.book.memory().is_some() {
            match self.book.act(context, action) {
                Some(kobo_read::Outcome::Close) => self.close_article(context),
                Some(kobo_read::Outcome::Save) => self.keep_position(context),
                Some(kobo_read::Outcome::Light(level)) => {
                    context.device().set_frontlight(level);
                    self.keep_position(context);
                }
                None if action == ActionId::BACK => self.close_article(context),
                _ => {}
            }
            self.show(context);
            return;
        }
        // An open menu takes Back before the view does, or the tap beside the
        // popover leaves the application instead of closing the menu.
        if action == ActionId::BACK && self.menu_open.is_some() {
            self.menu_open = None;
        } else if action == action_id("settings") {
            self.view = Some(View::Settings);
        } else if action == action_id("server") {
            self.address = TextEntry::new().address();
            self.address.open_with(&self.server);
            self.editing = Some(Setting::Server);
        } else if action == action_id("check-again") {
            self.notice = None;
            self.checking = true;
            context.store().load(CONFIG);
        } else if action == action_id("directory") {
            if self.view != Some(View::Directory) {
                self.directory_return = Some((self.view.unwrap_or(View::Shelf), self.page));
            }
            self.page = 0;
            self.view = Some(View::Directory);
        } else if action == action_id("back") || action == ActionId::BACK {
            if self.view == Some(View::Directory) {
                let (view, page) = self.directory_return.take().unwrap_or((View::Shelf, 0));
                self.view = Some(view);
                self.page = page;
            } else {
                self.view = Some(View::Shelf);
            }
        } else if action == action_id("previous") {
            self.page = self.page.saturating_sub(1);
        } else if action == action_id("next") {
            let listed = self.listed();
            let rows = self.shelf_rows(context, &listed);
            let pages = self.shelf_pages(context, &rows, self.notice().as_ref());
            self.page = self
                .page
                .saturating_add(1)
                .min(pages.len().saturating_sub(1));
        } else if let Some(tab) = Tab::ORDER
            .into_iter()
            .find(|tab| action == action_id(tab.action()))
        {
            self.tab = tab;
            self.page = 0;
            self.menu_open = None;
        } else if action == action_id("retry-save") {
            self.retry(context);
        } else if action == action_id("sync") {
            self.notice = None;
            self.sync(context);
        } else if let Some(index) = indexed(action, "starter", STARTER_FEEDS.len()) {
            self.follow(context, index);
        } else if let Some(index) = indexed(action, "article-menu", self.articles.len()) {
            self.menu_open = Some(index);
        } else if let Some(index) = indexed(action, "article", self.articles.len()) {
            self.open_article(context, index);
        } else if let Some(index) = self.menu_open {
            self.menu_action(context, index, action);
        }
        self.show(context);
    }

    fn on_task(&mut self, context: &mut Context, task: TaskId, outcome: TaskOutcome) {
        if self
            .illustrations
            .task(context, &mut self.book, task, &outcome)
        {
            self.show(context);
            return;
        }
        if self.book.woke(context, task, &outcome) != kobo_bookview::Step::Elsewhere {
            if self.view == Some(View::Reading) {
                self.show(context);
            }
            return;
        }
        let Some((outstanding, awaiting)) = self.task else {
            return;
        };
        if outstanding != task {
            return;
        }
        self.task = None;
        match awaiting {
            Awaiting::Sync(at) => self.synced(context, at, outcome),
            Awaiting::Change(id, change) => self.changed(context, id, change, &outcome),
            Awaiting::StarState(id, change) => self.star_seen(context, id, change, &outcome),
            Awaiting::Instead(id, change) => self.instead(context, id, change, &outcome),
            Awaiting::Full(id) => self.fetched(context, id, &outcome),
            Awaiting::Categories(index) => self.categorised(context, index, &outcome),
            Awaiting::Subscribe(index) => self.subscribed(index, &outcome),
        }
        self.show(context);
    }
}

impl Reader {
    /// `kobo connect rss-miniflux` writes the address while the app is away;
    /// reading it again on return picks it up without a restart. Only while
    /// nothing is waiting to be sent, which is when the account may change.
    fn returned(&mut self, context: &mut Context) {
        if self.editing.is_none() && self.settings_are_safe_to_change() {
            context.store().load(CONFIG);
        }
    }

    fn edit(&mut self, context: &mut Context, setting: Setting, action: ActionId) {
        match self.address.handle(action) {
            Some(Typing::Submitted(value)) => {
                if !self.settings_are_safe_to_change() {
                    self.notice = Some((
                        BannerLevel::Error,
                        "Finish saving and syncing before changing accounts.".into(),
                    ));
                    self.editing = None;
                    self.view = Some(View::Shelf);
                    return;
                }
                if let Some((task, _)) = self.task.take() {
                    context.cancel(task);
                }
                if !value.is_empty() {
                    match setting {
                        Setting::Server => self.server = kobo_sdk::server_address(&value),
                    }
                    // An address typed here was never checked against a
                    // key, so its first sync waits for Sync.
                    self.first_sync = FirstSync::Idle;
                    self.articles.clear();
                    self.open = None;
                    self.snapshot = None;
                    self.open_snapshot(context);
                    self.persist_config(context);
                }
                self.editing = None;
            }
            Some(Typing::Cancelled) => self.editing = None,
            Some(_) => {}
            None => {
                if action == ActionId::BACK {
                    self.address.close();
                    self.editing = None;
                }
            }
        }
    }

    fn menu_action(&mut self, context: &mut Context, index: usize, action: ActionId) {
        let choice = [
            ("star", Some(Change::Star)),
            ("unstar", Some(Change::Unstar)),
            ("mark-read", Some(Change::Read)),
            ("keep-unread", Some(Change::Unread)),
            ("archive", Some(Change::Archive)),
            ("full-article", None),
        ]
        .into_iter()
        .find(|(name, _)| action == action_id(name));
        let Some((_, change)) = choice else {
            return;
        };
        self.menu_open = None;
        match change {
            Some(change) => self.change(context, index, change),
            None => self.load_full_article(context, index),
        }
    }

    fn load_full_article(&mut self, context: &mut Context, index: usize) {
        let Some(article) = self.articles.get(index) else {
            return;
        };
        if !self.configured() {
            self.view = Some(View::Settings);
            return;
        }
        let id = article.id;
        let task = miniflux::full_content(&self.server, &self.credential, id);
        if self.spawn(context, task, Awaiting::Full(id)) {
            self.notice = Some((
                BannerLevel::Info,
                "Asking Miniflux for the full article…".into(),
            ));
        } else {
            self.notice = Some((
                BannerLevel::Info,
                "Finish the request in progress, then try again.".into(),
            ));
        }
    }

    fn retry(&mut self, context: &mut Context) {
        if let Some(snapshot) = &mut self.snapshot {
            snapshot.retry(context);
        }
        if self.changes.failed {
            self.changes.retry(context);
        }
        if self.progress.failed {
            self.progress.retry(context);
            self.keep_position(context);
        }
        if self.illustrations.can_retry() {
            self.illustrations.retry(context);
        }
    }

    fn follow(&mut self, context: &mut Context, index: usize) {
        if !self.configured() {
            self.view = Some(View::Settings);
            return;
        }
        let task = miniflux::categories(&self.server, &self.credential);
        if self.spawn(context, task, Awaiting::Categories(index)) {
            self.notice = Some((
                BannerLevel::Info,
                format!("Adding {} to Miniflux…", STARTER_FEEDS[index].0),
            ));
        }
    }

    /// Takes one of the three lists and asks for the next.
    ///
    /// A part that fails ends the sync rather than saving half a batch over a
    /// whole one: the saved copy a reader already has is worth more than a
    /// fresher copy missing its Starred tab.
    fn synced(&mut self, context: &mut Context, at: usize, outcome: TaskOutcome) {
        match outcome {
            TaskOutcome::Completed(bytes) => match miniflux::parse_entries(&bytes) {
                Ok(articles) => {
                    for article in articles {
                        if !self
                            .arriving
                            .iter()
                            .any(|held: &Article| held.id == article.id)
                        {
                            self.arriving.push(article);
                        }
                    }
                    self.fetch_part(context, at + 1);
                }
                Err(error) => {
                    self.arriving.clear();
                    self.notice = Some((BannerLevel::Error, error.message().into()));
                }
            },
            TaskOutcome::Failed(error) => {
                let problem = self.service().explain(error);
                if at > 0 && !self.arriving.is_empty() {
                    // Unread arrived and a later list was refused. The fresh
                    // unread list is worth more than a perfect batch, so it
                    // is kept, and what was saved for the other tabs stays.
                    self.keep_partial_batch(context);
                    self.notice = Some((
                        problem.level(),
                        format!(
                            "Unread is up to date. Starred and History were not: {}",
                            problem.message
                        ),
                    ));
                } else {
                    self.arriving.clear();
                    // The saved articles are on screen under the banner, so
                    // only the cause and the fix are said.
                    self.notice = Some((
                        problem.level(),
                        format!("Could not sync. {}", problem.message),
                    ));
                }
            }
            TaskOutcome::Cancelled => {
                self.arriving.clear();
                self.notice = Some((BannerLevel::Info, "Sync cancelled.".into()));
            }
        }
    }

    /// Publishes the lists that did arrive over the saved batch, keeping the
    /// saved copy of every article the missing lists would have carried.
    fn keep_partial_batch(&mut self, context: &mut Context) {
        let mut arrived = std::mem::take(&mut self.arriving);
        self.keep_archived(&mut arrived);
        for article in &self.articles {
            if article.status != Status::Unread && !arrived.iter().any(|held| held.id == article.id)
            {
                arrived.push(article.clone());
            }
        }
        self.articles = arrived;
        self.page = 0;
        self.keep_articles(context);
    }

    /// Keeps what was archived here out of the tabs.
    ///
    /// Miniflux 2.3 has no archived state, so it hands an article archived on
    /// this reader back as one that has been read.
    fn keep_archived(&self, arrived: &mut [Article]) {
        for article in arrived {
            if article.status == Status::Read
                && self
                    .articles
                    .iter()
                    .any(|held| held.id == article.id && held.status == Status::Removed)
            {
                article.status = Status::Removed;
            }
        }
    }

    /// Publishes the merged batch once all three lists have arrived.
    fn batch_arrived(&mut self, context: &mut Context) {
        let mut arrived = std::mem::take(&mut self.arriving);
        self.keep_archived(&mut arrived);
        self.articles = arrived;
        self.page = 0;
        self.notice = Some((
            BannerLevel::Success,
            match self.articles.len() {
                1 => "Synced 1 article.".to_owned(),
                count => format!("Synced {count} articles."),
            },
        ));
        self.keep_articles(context);
    }

    fn changed(&mut self, context: &mut Context, id: u64, change: Change, outcome: &TaskOutcome) {
        match outcome {
            TaskOutcome::Completed(_) => self.settled(context, id, change),
            TaskOutcome::Failed(kobo_sdk::TaskError::NotFound) => {
                // An answer, and the answer is no. Archiving was taken out in
                // Miniflux 2.3.0 and setting a star outright arrived in
                // 2.3.2, so each is asked for again in the other version's
                // words before it is given up.
                let (server, credential) = (&self.server, &self.credential);
                let (task, next) = match change {
                    Change::Archive => (
                        miniflux::set_status(server, credential, id, Status::Read),
                        Awaiting::Instead(id, change),
                    ),
                    Change::Star | Change::Unstar => (
                        miniflux::entry(server, credential, id),
                        Awaiting::StarState(id, change),
                    ),
                    Change::Read | Change::Unread => {
                        self.refused(context);
                        return;
                    }
                };
                if !self.spawn(context, task, next) {
                    self.changes.unresolved();
                }
            }
            TaskOutcome::Failed(_) | TaskOutcome::Cancelled => self.unanswered(outcome),
        }
    }

    /// Flips the star only if it is not already as the reader left it.
    fn star_seen(&mut self, context: &mut Context, id: u64, change: Change, outcome: &TaskOutcome) {
        match outcome {
            TaskOutcome::Completed(bytes) => match miniflux::parse_starred(bytes) {
                Some(starred) if starred == (change == Change::Star) => {
                    self.settled(context, id, change);
                }
                Some(_) => {
                    let task = miniflux::toggle_star(&self.server, &self.credential, id);
                    if !self.spawn(context, task, Awaiting::Instead(id, change)) {
                        self.changes.unresolved();
                    }
                }
                None => self.refused(context),
            },
            // An older Cobalt does not let Digest flip a star, and will say
            // so every time, which is as final as Miniflux saying it.
            TaskOutcome::Failed(kobo_sdk::TaskError::NotFound | kobo_sdk::TaskError::Denied) => {
                self.refused(context);
            }
            TaskOutcome::Failed(_) | TaskOutcome::Cancelled => self.unanswered(outcome),
        }
    }

    fn instead(&mut self, context: &mut Context, id: u64, change: Change, outcome: &TaskOutcome) {
        match outcome {
            TaskOutcome::Completed(_) => self.settled(context, id, change),
            // An older Cobalt does not let Digest flip a star, and will say
            // so every time, which is as final as Miniflux saying it.
            TaskOutcome::Failed(kobo_sdk::TaskError::NotFound | kobo_sdk::TaskError::Denied) => {
                self.refused(context);
            }
            TaskOutcome::Failed(_) | TaskOutcome::Cancelled => self.unanswered(outcome),
        }
    }

    /// Miniflux has the change: the saved article says so too, and the next
    /// one goes out.
    fn settled(&mut self, context: &mut Context, id: u64, change: Change) {
        self.changes.applied(context);
        self.unreachable = false;
        if let Some(article) = self.articles.iter_mut().find(|a| a.id == id) {
            match change {
                Change::Read => article.status = Status::Read,
                Change::Unread => article.status = Status::Unread,
                Change::Archive => article.status = Status::Removed,
                Change::Star => article.starred = true,
                Change::Unstar => article.starred = false,
            }
        }
        self.keep_articles(context);
        self.notice = None;
        self.flush_changes(context);
    }

    fn refused(&mut self, context: &mut Context) {
        self.changes.refused(context);
        self.unreachable = false;
        self.flush_changes(context);
        self.notice = Some((
            BannerLevel::Attention,
            "Miniflux did not accept one change. Sync to see what it has.".into(),
        ));
    }

    fn unanswered(&mut self, outcome: &TaskOutcome) {
        self.changes.unresolved();
        if matches!(outcome, TaskOutcome::Failed(_)) {
            // Said by the count of waiting changes rather than here, so
            // the shelf carries one sentence about them instead of two.
            self.unreachable = true;
            self.notice = None;
        }
    }

    fn fetched(&mut self, context: &mut Context, id: u64, outcome: &TaskOutcome) {
        let TaskOutcome::Completed(bytes) = outcome else {
            self.notice = Some(match outcome {
                TaskOutcome::Failed(error) => {
                    let problem = self.service().explain(*error);
                    (
                        problem.level(),
                        format!(
                            "The full article could not be fetched. The summary is kept. {}",
                            problem.message
                        ),
                    )
                }
                _ => (
                    BannerLevel::Info,
                    "The full article could not be fetched. The summary is kept.".into(),
                ),
            });
            return;
        };
        match miniflux::parse_content(bytes) {
            Ok(body) if !body.trim().is_empty() => {
                let Some(index) = self.articles.iter().position(|a| a.id == id) else {
                    return;
                };
                self.articles[index].content = body;
                self.keep_articles(context);
                self.notice = Some((BannerLevel::Success, "The full article is here.".into()));
                if self.open == Some(index) {
                    self.open_article(context, index);
                }
            }
            Ok(_) => {
                self.notice = Some((
                    BannerLevel::Info,
                    "Miniflux fetched the page and found no article text in it.".into(),
                ));
            }
            Err(error) => self.notice = Some((BannerLevel::Error, error.message().into())),
        }
    }

    fn categorised(&mut self, context: &mut Context, index: usize, outcome: &TaskOutcome) {
        let TaskOutcome::Completed(bytes) = outcome else {
            self.notice = Some(match outcome {
                TaskOutcome::Failed(error) => {
                    let problem = self.service().explain(*error);
                    (problem.level(), problem.message)
                }
                _ => (
                    BannerLevel::Attention,
                    "Could not reach Miniflux to add this feed.".into(),
                ),
            });
            return;
        };
        match miniflux::parse_categories(bytes) {
            Ok(categories) => {
                let Some((category, _)) = categories.first() else {
                    self.notice = Some((
                        BannerLevel::Error,
                        "Your Miniflux account has no category to file a feed under.".into(),
                    ));
                    return;
                };
                let task = miniflux::subscribe(
                    &self.server,
                    &self.credential,
                    STARTER_FEEDS[index].2,
                    *category,
                );
                self.spawn(context, task, Awaiting::Subscribe(index));
            }
            Err(error) => self.notice = Some((BannerLevel::Error, error.message().into())),
        }
    }

    fn subscribed(&mut self, index: usize, outcome: &TaskOutcome) {
        self.notice = Some(match outcome {
            TaskOutcome::Completed(_) => (
                BannerLevel::Success,
                format!(
                    "{} was added to your Miniflux account. Sync to read it.",
                    STARTER_FEEDS[index].0
                ),
            ),
            _ => (
                BannerLevel::Error,
                format!(
                    "{} was not added. Check the feed in Miniflux before trying again.",
                    STARTER_FEEDS[index].0
                ),
            ),
        });
    }
}

/// The index in `name-<index>`, when the action is one of those.
fn indexed(action: ActionId, name: &str, count: usize) -> Option<usize> {
    (0..count).find(|index| action == action_id(&format!("{name}-{index}")))
}

fn main() -> ExitCode {
    kobo_sdk::run("rss-miniflux", Reader::default()).map_or_else(
        |e| {
            eprintln!("rss-miniflux: {e}");
            ExitCode::FAILURE
        },
        |()| ExitCode::SUCCESS,
    )
}

#[cfg(test)]
mod tests {
    #[test]
    fn suggested_feeds_do_not_repeat_the_connect_screens_no_account_answer() {
        let app = Reader {
            view: Some(View::Directory),
            notice: Some((BannerLevel::Attention, NO_ACCOUNT_YET.to_owned())),
            ..Reader::default()
        };
        let context = kobo_sdk::AppRunner::new(Reader::default()).context();
        let drawn = format!("{:?}", app.directory(&context));
        assert!(!drawn.contains(NO_ACCOUNT_YET), "{drawn}");
    }

    #[test]
    fn an_empty_tab_under_a_failed_sync_does_not_claim_there_is_nothing_unread() {
        let app = Reader {
            server: "https://flux.example".into(),
            credential: "miniflux".into(),
            notice: Some((
                BannerLevel::Attention,
                "Could not sync. It did not answer.".into(),
            )),
            ..Reader::default()
        };
        let context = kobo_sdk::AppRunner::new(Reader::default()).context();
        let drawn = format!("{:?}", app.shelf(&context));
        assert!(!drawn.contains("No unread articles"), "{drawn}");
        assert!(drawn.contains("Nothing on this reader yet"), "{drawn}");
    }

    #[test]
    fn suggested_feeds_return_to_their_entry_point_without_losing_the_list_page() {
        for origin in [View::Shelf, View::Settings] {
            let mut app = Reader {
                view: Some(origin),
                page: 3,
                ..Reader::default()
            };
            let mut context = kobo_sdk::AppRunner::new(Reader::default()).context();
            for _ in 0..3 {
                app.on_action(&mut context, action_id("directory"));
                assert_eq!(app.view, Some(View::Directory));
                assert_eq!(app.page, 0);
                app.on_action(&mut context, ActionId::BACK);
                assert_eq!(app.view, Some(origin));
                assert_eq!(app.page, 3);
                assert!(app.directory_return.is_none());
            }
            if origin == View::Settings {
                app.on_action(&mut context, ActionId::BACK);
                assert_eq!(app.view, Some(View::Shelf));
                assert_eq!(app.page, 3);
            }
        }
    }

    #[test]
    fn settings_and_suggested_feeds_have_one_unambiguous_runtime_back() {
        for text_scale in kobo_ui::TextScale::STEPS {
            let metrics = kobo_sdk::DisplayMetrics {
                text_scale,
                ..kobo_sdk::CLARA_BW_METRICS
            };
            let mut context =
                kobo_sdk::AppRunner::with_metrics(Reader::default(), metrics).context();
            let mut app = Reader::default();
            for view in [View::Settings, View::Directory] {
                app.view = Some(view);
                app.show(&mut context);
                let screen = context
                    .commands()
                    .iter()
                    .rev()
                    .find_map(|command| {
                        if let kobo_sdk::Command::SetScreen(screen) = command {
                            Some(screen)
                        } else {
                            None
                        }
                    })
                    .unwrap();
                assert!(screen.owns_back);
                let diagnostics = screen.diagnostics(&metrics, &kobo_sdk::Chrome::measuring(true));
                assert!(
                    diagnostics.issues.is_empty(),
                    "{text_scale:?}: {:?}",
                    diagnostics.issues
                );
                assert!(diagnostics
                    .layout
                    .rect_of_action(action_id("back"))
                    .is_none());
                assert!(diagnostics.layout.rect_of_action(ActionId::BACK).is_some());
            }
        }
    }

    use super::*;
    use kobo_sdk::{AppRunner, Command, StoreRequest, Task};
    use kobo_ui::{Chrome, Orientation, TextScale, CLARA_BW_METRICS};

    #[test]
    fn an_unsaved_write_is_an_error_and_an_added_feed_a_success() {
        let mut app = Reader::default();
        app.changes.failed = true;
        assert_eq!(
            app.notice().map(|(level, _)| level),
            Some(BannerLevel::Error),
            "a write that did not land stays lost until Retry saving"
        );
        let mut app = Reader::default();
        app.subscribed(0, &TaskOutcome::Completed(Vec::new()));
        assert_eq!(
            app.notice.as_ref().map(|(level, _)| *level),
            Some(BannerLevel::Success)
        );
        app.subscribed(0, &TaskOutcome::Failed(kobo_sdk::TaskError::NotFound));
        assert_eq!(
            app.notice.as_ref().map(|(level, _)| *level),
            Some(BannerLevel::Error)
        );
    }

    const SAVED_ARTICLE: &[u8] = br#"{"entries":[{"id":7,"title":"A saved article","content":"<h2>A heading</h2><p>The complete article body.</p>","starred":true,"status":"unread","url":"https://example.com/story","feed":{"title":"Journal"}}]}"#;
    const NOTHING: &[u8] = br#"{"entries":[]}"#;

    fn connected_with(queue: Option<Vec<u8>>) -> AppRunner<Reader> {
        let mut runner = AppRunner::new(Reader::default());
        runner.start();
        runner.store_result(StoreResult::Loaded {
            key: CONFIG.into(),
            value: Some(b"https://flux.example\nminiflux".to_vec()),
        });
        runner.store_result(StoreResult::Loaded {
            key: pending::KEY.into(),
            value: queue,
        });
        runner.store_result(StoreResult::Loaded {
            key: READING.into(),
            value: None,
        });
        runner
    }

    fn connected() -> AppRunner<Reader> {
        connected_with(None)
    }

    /// Answers the snapshot load with the empty store a new reader has.
    fn opened(runner: &mut AppRunner<Reader>) {
        let key = runner.app().snapshot.as_ref().unwrap().key.clone();
        runner.store_result(StoreResult::Loaded { key, value: None });
    }

    fn saved(commands: &[Command], key: &str) -> Option<Vec<u8>> {
        commands.iter().find_map(|command| match command {
            Command::Store(StoreRequest::Save { key: named, value }) if named == key => {
                Some(value.clone())
            }
            _ => None,
        })
    }

    fn sent(commands: &[Command]) -> Option<Task> {
        commands.iter().find_map(|command| match command {
            Command::Spawn { work, .. } => Some(work.clone()),
            _ => None,
        })
    }

    fn written(commands: &[Command]) -> Option<(String, Vec<u8>)> {
        commands.iter().find_map(|command| match command {
            Command::Store(StoreRequest::ShelfWrite { name, bytes, .. }) => {
                Some((name.clone(), bytes.clone()))
            }
            _ => None,
        })
    }

    /// Answers the outstanding request, whatever it is.
    fn answer(runner: &mut AppRunner<Reader>, body: &[u8]) -> Vec<Command> {
        let (task, _) = runner.app().task.expect("a request was made");
        runner.task_outcome(task, TaskOutcome::Completed(body.to_vec()))
    }

    /// Publishes whatever the application just wrote to the shelf.
    fn acknowledge(runner: &mut AppRunner<Reader>, commands: &[Command]) -> (String, Vec<u8>) {
        let (name, bytes) = written(commands).expect("the batch is written to the shelf");
        let key = runner.app().snapshot.as_ref().unwrap().key.clone();
        let published = runner.store_result(StoreResult::ShelfWritten {
            name: name.clone(),
            size: u32::try_from(bytes.len()).unwrap(),
        });
        let pointer = saved(&published, &key).expect("the pointer is published");
        runner.store_result(StoreResult::Saved { key });
        (name, pointer)
    }

    /// Drives a whole sync: the three lists, then the two acknowledgements
    /// that publish the saved batch. Answers with what a restart would find.
    fn synced(runner: &mut AppRunner<Reader>, unread: &[u8]) -> (String, Vec<u8>, Vec<u8>) {
        runner.action(action_id("sync"));
        answer(runner, unread);
        answer(runner, NOTHING);
        let writes = answer(runner, NOTHING);
        let (_, bytes) = written(&writes).expect("the merged batch is written");
        let (name, pointer) = acknowledge(runner, &writes);
        (name, pointer, bytes)
    }

    /// Reopens a saved batch the way a restart does: pointer, then file.
    fn reopened(runner: &mut AppRunner<Reader>, name: &str, pointer: Vec<u8>, body: &[u8]) {
        let key = runner.app().snapshot.as_ref().unwrap().key.clone();
        runner.store_result(StoreResult::Loaded {
            key,
            value: Some(pointer),
        });
        runner.store_result(StoreResult::ShelfRead {
            name: name.to_owned(),
            offset: 0,
            bytes: body.to_vec(),
            size: u32::try_from(body.len()).unwrap(),
        });
    }

    #[test]
    fn every_article_is_reachable_through_measured_pages_at_all_text_sizes() {
        for scale in kobo_ui::TextScale::STEPS {
            let mut metrics = CLARA_BW_METRICS;
            metrics.text_scale = scale;
            let article = miniflux::parse_entries(SAVED_ARTICLE).unwrap().remove(0);
            let articles = (0..100)
                .map(|i| Article {
                    id: i + 1,
                    title: format!(
                        "Article {i}: a long headline about the places and people along the river"
                    ),
                    starred: false,
                    ..article.clone()
                })
                .collect();
            let mut runner = AppRunner::with_metrics(
                Reader {
                    server: "https://flux.example".into(),
                    credential: "miniflux".into(),
                    articles,
                    notice: Some((
                        BannerLevel::Attention,
                        "Could not sync. Saved articles are still available.".into(),
                    )),
                    ..Reader::default()
                },
                metrics,
            );
            let mut seen = std::collections::BTreeSet::new();
            let mut commands = runner.action(action_id("previous"));
            for _ in 0..101 {
                for command in &commands {
                    if let Command::SetScreen(screen) = command {
                        let diagnostics = screen.diagnostics(&metrics, &Chrome::default());
                        assert!(
                            !diagnostics
                                .issues
                                .iter()
                                .any(|issue| issue.severity == kobo_ui::DiagnosticSeverity::Error),
                            "{scale:?}: {:?}",
                            diagnostics.issues
                        );
                        let layout = screen.layout_with(&metrics, &Chrome::default());
                        for i in 0..100 {
                            if layout
                                .rect_of_action(action_id(&format!("article-{i}")))
                                .is_some()
                            {
                                seen.insert(i);
                            }
                        }
                    }
                }
                let page = runner.app().page;
                commands = runner.action(action_id("next"));
                if runner.app().page == page {
                    break;
                }
            }
            assert_eq!(seen.len(), 100, "{scale:?}: not all articles reached");
        }
    }

    #[test]
    fn a_sync_collects_the_three_lists_the_tabs_are_drawn_from() {
        let mut runner = connected();
        opened(&mut runner);
        let asking = runner.action(action_id("sync"));
        let Some(Task::Fetch { url, .. }) = sent(&asking) else {
            panic!("nothing was requested")
        };
        assert!(url.contains("status=unread"), "{url}");
        let asking = answer(&mut runner, SAVED_ARTICLE);
        let Some(Task::Fetch { url, .. }) = sent(&asking) else {
            panic!("the starred list was not requested")
        };
        assert!(url.contains("starred=true"), "{url}");
        let asking = answer(&mut runner, NOTHING);
        let Some(Task::Fetch { url, .. }) = sent(&asking) else {
            panic!("the read list was not requested")
        };
        assert!(url.contains("status=read"), "{url}");
        let writes = answer(&mut runner, br#"{"entries":[{"id":9,"title":"Read elsewhere","content":"<p>Body</p>","starred":false,"status":"read"}]}"#);
        let (_, bytes) = written(&writes).expect("the merged batch is written");
        let batch = miniflux::parse_entries(&bytes).unwrap();
        assert_eq!(batch.len(), 2, "the lists were not merged");
        assert!(runner.app().task.is_none(), "a fourth request was made");
        assert_eq!(
            runner.app().listed(),
            vec![0],
            "Unread showed a read article"
        );
        runner.action(action_id("history"));
        assert_eq!(runner.app().listed(), vec![1]);
    }

    #[test]
    fn the_saved_batch_reopens_after_a_restart_without_a_single_request() {
        let mut runner = connected();
        opened(&mut runner);
        let (name, pointer, bytes) = synced(&mut runner, SAVED_ARTICLE);

        let mut restarted = connected();
        let first = restarted.store_result(StoreResult::Loaded {
            key: restarted.app().snapshot.as_ref().unwrap().key.clone(),
            value: Some(pointer),
        });
        let second = restarted.store_result(StoreResult::ShelfRead {
            name,
            offset: 0,
            bytes: bytes.clone(),
            size: u32::try_from(bytes.len()).unwrap(),
        });
        assert!(!first
            .iter()
            .chain(&second)
            .any(|command| matches!(command, Command::Spawn { .. })));
        assert_eq!(restarted.app().articles, runner.app().articles);
        assert!(restarted.app().articles[0]
            .content
            .contains("complete article body"));
    }

    #[test]
    fn the_server_is_typed_on_the_runtime_and_backing_out_keeps_the_old_one() {
        let mut runner = connected();
        runner.action(action_id("settings"));
        let commands = runner.action(action_id("server"));
        assert!(commands.iter().any(|c| matches!(
            c,
            Command::Device(kobo_sdk::DeviceRequest::TypeText { kind: FieldKind::Address, initial, submit, .. })
                if initial == "https://flux.example" && submit == "Save"
        )));
        runner.cancel_text();
        assert!(runner.app().editing.is_none());
        assert_eq!(runner.app().server, "https://flux.example");
        runner.action(action_id("server"));
        runner.type_text("https://other.example");
        assert!(
            runner.app().editing.is_none(),
            "a submitted address closes the field"
        );
    }

    #[test]
    fn a_failed_save_keeps_the_articles_and_retry_does_not_download_them_again() {
        let mut runner = connected();
        let key = runner.app().snapshot.as_ref().unwrap().key.clone();
        opened(&mut runner);
        runner.action(action_id("sync"));
        answer(&mut runner, SAVED_ARTICLE);
        answer(&mut runner, NOTHING);
        answer(&mut runner, NOTHING);
        runner.store_result(StoreResult::Denied(kobo_sdk::StoreError::NoRoom));
        assert!(runner.app().snapshot.as_ref().unwrap().retryable());
        assert_eq!(runner.app().articles.len(), 1);
        let shelf = runner.app().shelf(&runner.context());
        let banner_retries = shelf.nodes.iter().any(|node| {
            matches!(node, kobo_sdk::Node::Banner { action: Some(action), .. }
                if action.action == action_id("retry-save"))
        });
        let foot_retries = shelf
            .bottom_action
            .as_ref()
            .is_some_and(|bottom| format!("{bottom:?}").contains("Retry saving"));
        assert!(
            banner_retries != foot_retries,
            "Retry saving is offered once, on the banner when there is one: {shelf:?}"
        );
        let retry = runner.action(action_id("retry-save"));
        assert!(retry.iter().any(
            |c| matches!(c, Command::Store(StoreRequest::Load { key: loaded }) if loaded == &key)
        ));
        assert!(!retry.iter().any(|c| matches!(c, Command::Spawn { .. })));
    }

    #[test]
    fn a_malformed_answer_preserves_the_previous_articles_and_reports_why() {
        let mut runner = connected();
        opened(&mut runner);
        synced(&mut runner, SAVED_ARTICLE);
        let previous = runner.app().articles.clone();
        runner.action(action_id("sync"));
        answer(&mut runner, b"<html>Log in</html>");
        assert_eq!(runner.app().articles, previous);
        assert!(
            runner.app().task.is_none(),
            "the sync carried on regardless"
        );
        assert!(runner
            .app()
            .notice
            .as_ref()
            .map(|(_, text)| text.as_str())
            .unwrap()
            .contains("valid Miniflux response"));
    }

    #[test]
    fn a_part_that_fails_leaves_the_saved_batch_alone() {
        let mut runner = connected();
        opened(&mut runner);
        synced(&mut runner, SAVED_ARTICLE);
        let previous = runner.app().articles.clone();
        runner.action(action_id("sync"));
        answer(&mut runner, NOTHING);
        let (task, _) = runner.app().task.unwrap();
        let after = runner.task_outcome(task, TaskOutcome::Failed(kobo_sdk::TaskError::Offline));
        assert!(
            written(&after).is_none(),
            "half a sync was written over a whole one"
        );
        assert_eq!(runner.app().articles, previous);
    }

    #[test]
    fn a_refused_list_keeps_the_fresh_unread_and_names_the_fix_instead_of_wifi() {
        let mut runner = connected();
        opened(&mut runner);
        runner.action(action_id("sync"));
        answer(&mut runner, SAVED_ARTICLE);
        let (task, _) = runner.app().task.unwrap();
        let after = runner.task_outcome(task, TaskOutcome::Failed(kobo_sdk::TaskError::Denied));
        assert!(written(&after).is_some(), "the unread list is kept");
        assert!(!runner.app().articles.is_empty());
        let notice = runner.app().notice().unwrap().1;
        assert!(notice.contains("Unread is up to date"), "{notice}");
        assert!(notice.contains("kobo connect rss-miniflux"), "{notice}");
        assert!(!notice.contains("Wi-Fi"), "{notice}");
    }

    #[test]
    fn a_rejected_token_blames_the_account_and_never_the_wifi() {
        let mut runner = connected();
        opened(&mut runner);
        runner.action(action_id("sync"));
        let (task, _) = runner.app().task.unwrap();
        runner.task_outcome(task, TaskOutcome::Failed(kobo_sdk::TaskError::Unauthorized));
        let notice = runner.app().notice().unwrap().1;
        assert!(notice.contains("did not accept your account"), "{notice}");
        assert!(!notice.contains("Wi-Fi"), "{notice}");
    }

    #[test]
    fn settings_ask_only_for_the_address_and_name_the_command_in_plain_words() {
        let mut runner = connected();
        let commands = runner.action(action_id("settings"));
        let drawn = format!("{commands:?}");
        assert!(!drawn.contains("Credential name"), "{drawn}");
        assert!(!drawn.contains('`'), "{drawn}");
        assert!(drawn.contains("kobo connect rss-miniflux"), "{drawn}");
    }

    /// The first-run screen is the only way in, so every part of it has to
    /// be on the panel at every size: the command, Check again, typing the
    /// address and the suggested feeds. Checked before and after a check
    /// that found nothing, because the banner that check adds is the tallest
    /// thing on the screen.
    #[test]
    fn the_connect_screen_keeps_every_control_on_a_clara_at_every_size_held_either_way() {
        for text_scale in TextScale::STEPS {
            for orientation in [Orientation::Portrait, Orientation::Landscape] {
                let metrics = kobo_sdk::DisplayMetrics {
                    text_scale,
                    ..CLARA_BW_METRICS
                }
                .oriented(orientation);
                let runner = AppRunner::with_metrics(Reader::default(), metrics);
                for checked in [false, true] {
                    let app = Reader {
                        notice: checked
                            .then(|| (BannerLevel::Attention, NO_ACCOUNT_YET.to_owned())),
                        ..Reader::default()
                    };
                    let screen = app.connect(&runner.context());
                    let at = format!("{text_scale:?} {orientation:?} checked {checked}");
                    let diagnostics = screen.diagnostics(&metrics, &Chrome::measuring(true));
                    assert!(
                        diagnostics.issues.is_empty(),
                        "{at}: {:?}",
                        diagnostics.issues
                    );
                    let drawn = format!("{screen:?}");
                    assert!(drawn.contains("kobo connect rss"), "{at}");
                    assert!(
                        drawn.contains("It asks for your server and API token."),
                        "{at}"
                    );
                    for action in ["check-again", "settings", "directory"] {
                        assert!(
                            diagnostics
                                .layout
                                .rect_of_action(action_id(action))
                                .is_some(),
                            "{at}: {action}"
                        );
                    }
                    // Check again is offered once: on the banner after a
                    // check, as the button under the command before one.
                    let offered = diagnostics
                        .layout
                        .nodes
                        .iter()
                        .filter(|node| node.kind.acts_on() == Some(action_id("check-again")))
                        .count();
                    assert_eq!(offered, 1, "{at}");
                    let on_banner = screen.nodes.iter().any(|node| {
                        matches!(
                            node,
                            kobo_ui::Node::Banner { action: Some(action), .. }
                                if action.action == action_id("check-again")
                        )
                    });
                    assert_eq!(on_banner, checked, "{at}");
                }
            }
        }
    }

    #[test]
    fn an_account_set_up_from_the_computer_is_found_by_check_again_and_on_return() {
        let mut runner = AppRunner::new(Reader::default());
        runner.start();
        for key in [CONFIG, pending::KEY, READING] {
            runner.store_result(StoreResult::Loaded {
                key: key.into(),
                value: None,
            });
        }
        let commands = runner.action(action_id("check-again"));
        assert!(format!("{commands:?}").contains("Load { key: \"config\" }"));
        let commands = runner.store_result(StoreResult::Loaded {
            key: CONFIG.into(),
            value: None,
        });
        assert!(format!("{commands:?}").contains("No account has arrived"));
        runner.lifecycle(kobo_sdk::Lifecycle::Foreground);
        runner.store_result(StoreResult::Loaded {
            key: CONFIG.into(),
            value: Some(b"https://flux.example\nminiflux".to_vec()),
        });
        assert!(runner.app().configured());
        assert!(runner.app().snapshot.is_some());
    }

    /// The light button moved a number and not the lamp before this app could
    /// change the light, so an article may carry a level nobody ever saw.
    #[test]
    fn a_light_level_kept_before_the_button_worked_leaves_the_lamp_alone() {
        let mut runner = connected();
        opened(&mut runner);
        synced(&mut runner, SAVED_ARTICLE);
        runner.action(action_id("article-0"));
        for _ in 0..5 {
            runner.action(action_id(kobo_read::action::DIMMER));
        }
        assert_eq!(runner.app().book.memory().expect("open").light, Some(0));
        runner.action(ActionId::BACK);
        runner.action(action_id("history"));
        let commands = runner.action(action_id("article-0"));
        assert_eq!(runner.app().view, Some(View::Reading));
        assert!(
            !commands.iter().any(|command| matches!(
                command,
                Command::Device(DeviceRequest::SetFrontlight { .. })
            )),
            "opening an article moved the lamp"
        );
        runner.device_result(DeviceResult::Frontlight { percent: 40 });
        assert_eq!(runner.app().book.memory().expect("open").light, Some(40));
    }

    #[test]
    fn opening_an_article_marks_it_read_once_and_moves_it_out_of_unread() {
        let mut runner = connected();
        opened(&mut runner);
        synced(&mut runner, SAVED_ARTICLE);
        let sending = runner.action(action_id("article-0"));
        assert_eq!(runner.app().view, Some(View::Reading));
        let Some(Task::Update { url, body, .. }) = sent(&sending) else {
            panic!("opening an article did not send a read mark")
        };
        assert!(url.ends_with("/v1/entries"));
        assert_eq!(body, r#"{"entry_ids":[7],"status":"read"}"#);
        assert_eq!(runner.app().changes.len(), 1);
        assert!(
            runner.app().listed().is_empty(),
            "a read article stayed in Unread"
        );
        runner.action(ActionId::BACK);
        assert_eq!(runner.app().view, Some(View::Shelf));
        runner.action(action_id("history"));
        assert_eq!(runner.app().listed(), vec![0]);

        let landed = answer(&mut runner, b"{}");
        assert_eq!(runner.app().changes.len(), 0);
        assert_eq!(runner.app().articles[0].status, Status::Read);
        assert!(
            written(&landed).is_some(),
            "the acknowledged change was not saved for offline reading"
        );
        let again = runner.action(action_id("article-0"));
        assert!(
            sent(&again).is_none(),
            "reopening queued a second read mark"
        );
    }

    #[test]
    fn a_star_made_offline_is_shown_and_still_queued_after_a_restart() {
        let mut runner = connected();
        opened(&mut runner);
        let (name, pointer, bytes) = synced(&mut runner, SAVED_ARTICLE);
        // This article arrives starred, so the reader takes the star off.
        runner.action(action_id("article-menu-0"));
        let queued = runner.action(action_id("unstar"));
        let written_queue = saved(&queued, pending::KEY).expect("the change is written down");
        let Some(Task::Update { body, .. }) = sent(&queued) else {
            panic!("the star was not sent")
        };
        assert_eq!(body, r#"{"entry_ids":[7],"starred":false}"#);
        assert!(!runner.app().shown_starred(&runner.app().articles[0]));
        assert!(
            runner.app().articles[0].starred,
            "the downloaded batch was rewritten before Miniflux answered"
        );

        let mut restarted = connected_with(Some(written_queue));
        reopened(&mut restarted, &name, pointer, &bytes);
        assert_eq!(
            restarted.app().changes.len(),
            1,
            "the unsent star did not survive the restart"
        );
        assert!(!restarted.app().shown_starred(&restarted.app().articles[0]));
        restarted.action(action_id("starred"));
        assert!(
            restarted.app().listed().is_empty(),
            "an unstarred article stayed in Starred"
        );
    }

    #[test]
    fn a_change_whose_reply_never_arrived_goes_out_again_on_the_next_sync() {
        let mut runner = connected();
        opened(&mut runner);
        synced(&mut runner, SAVED_ARTICLE);
        runner.action(action_id("article-menu-0"));
        runner.action(action_id("unstar"));
        let (task, _) = runner.app().task.expect("the star was sent");
        runner.task_outcome(task, TaskOutcome::Failed(kobo_sdk::TaskError::Unreachable));
        assert_eq!(runner.app().changes.len(), 1);
        assert!(runner
            .app()
            .notice()
            .unwrap()
            .1
            .contains("goes out on the next sync"));

        let again = runner.action(action_id("sync"));
        assert!(
            matches!(sent(&again), Some(Task::Update { body, .. })
                if body == r#"{"entry_ids":[7],"starred":false}"#),
            "the unsent change was not tried again before the sync"
        );
        answer(&mut runner, b"{}");
        assert_eq!(runner.app().changes.len(), 0);
    }

    /// What the runtime reports for any answer in the 400s.
    const REFUSED: TaskOutcome = TaskOutcome::Failed(kobo_sdk::TaskError::NotFound);

    fn refuse(runner: &mut AppRunner<Reader>) -> Vec<Command> {
        let (task, _) = runner.app().task.expect("something was sent");
        runner.task_outcome(task, REFUSED)
    }

    /// Miniflux 2.3.0 took the archived state out and answers it with a 400.
    #[test]
    fn archiving_on_a_miniflux_without_an_archive_marks_read_and_stays_archived_here() {
        let mut runner = connected();
        opened(&mut runner);
        synced(&mut runner, SAVED_ARTICLE);
        runner.action(action_id("article-menu-0"));
        runner.action(action_id("archive"));
        let instead = refuse(&mut runner);
        assert!(
            matches!(sent(&instead), Some(Task::Update { body, .. })
                if body == r#"{"entry_ids":[7],"status":"read"}"#),
            "{instead:?}"
        );
        let writes = answer(&mut runner, b"");
        // The store answers in the order it was asked: the queued change, the
        // articles, the queue emptied, and then where the articles are.
        let (name, bytes) = written(&writes).expect("the articles are saved");
        let key = runner.app().snapshot.as_ref().unwrap().key.clone();
        let queue = || StoreResult::Saved {
            key: pending::KEY.into(),
        };
        runner.store_result(queue());
        runner.store_result(StoreResult::ShelfWritten {
            name,
            size: u32::try_from(bytes.len()).unwrap(),
        });
        runner.store_result(queue());
        runner.store_result(StoreResult::Saved { key });
        assert_eq!(runner.app().changes.len(), 0);
        assert_eq!(runner.app().articles[0].status, Status::Removed);
        assert!(runner.app().notice.is_none());

        // The server only knows it as read, and says so on the next sync.
        let read = String::from_utf8(SAVED_ARTICLE.to_vec())
            .unwrap()
            .replace(r#""status":"unread""#, r#""status":"read""#);
        synced(&mut runner, read.as_bytes());
        assert_eq!(runner.app().articles[0].status, Status::Removed);
    }

    /// Miniflux before 2.3.2 can only flip a star, so it is looked at first.
    #[test]
    fn a_star_on_an_older_miniflux_is_flipped_only_when_it_differs() {
        for (held, flips) in [("true", true), ("false", false)] {
            let mut runner = connected();
            opened(&mut runner);
            synced(&mut runner, SAVED_ARTICLE);
            runner.action(action_id("article-menu-0"));
            runner.action(action_id("unstar"));
            let look = refuse(&mut runner);
            assert!(
                matches!(sent(&look), Some(Task::Fetch { url, .. }) if url.ends_with("/v1/entries/7")),
                "{look:?}"
            );
            let next = answer(
                &mut runner,
                format!(r#"{{"id":7,"starred":{held}}}"#).as_bytes(),
            );
            assert_eq!(
                matches!(sent(&next), Some(Task::Update { url, .. }) if url.ends_with("/v1/entries/7/bookmark")),
                flips,
                "{next:?}"
            );
            if flips {
                answer(&mut runner, b"");
            }
            assert_eq!(runner.app().changes.len(), 0);
            assert!(!runner.app().articles[0].starred);
        }
    }

    #[test]
    fn a_change_miniflux_will_never_take_is_given_up_and_said_so() {
        let mut runner = connected();
        opened(&mut runner);
        synced(&mut runner, SAVED_ARTICLE);
        runner.action(action_id("article-menu-0"));
        runner.action(action_id("archive"));
        refuse(&mut runner);
        refuse(&mut runner);
        assert_eq!(runner.app().changes.len(), 0, "the queue is still blocked");
        assert!(runner
            .app()
            .notice()
            .unwrap()
            .1
            .contains("did not accept one change"));
    }

    #[test]
    fn a_full_article_replaces_the_summary_and_is_saved_for_offline_reading() {
        const SUMMARY: &[u8] = br#"{"entries":[{"id":7,"title":"A summary","content":"<p>Only the first line.</p>","starred":false,"status":"unread","url":"https://example.com/story","feed":{"title":"Journal"}}]}"#;
        let mut runner = connected();
        opened(&mut runner);
        synced(&mut runner, SUMMARY);
        runner.action(action_id("article-menu-0"));
        let asking = runner.action(action_id("full-article"));
        let Some(Task::Fetch { url, .. }) = sent(&asking) else {
            panic!("the full article was not requested")
        };
        assert!(url.ends_with("/v1/entries/7/fetch-content?update_content=false"));
        let writes = answer(
            &mut runner,
            br#"{"content":"<h2>All of it</h2><p>Every paragraph of the page.</p>"}"#,
        );
        assert!(runner.app().articles[0].content.contains("Every paragraph"));
        let (_, bytes) = written(&writes).expect("the upgraded article was not saved");
        let restored = miniflux::parse_entries(&bytes).expect("the saved batch reads back");
        assert!(restored[0].content.contains("Every paragraph"));
        assert_eq!(restored[0].title, "A summary");
    }

    #[test]
    fn the_account_cannot_be_changed_while_changes_are_still_unsent() {
        let mut runner = connected();
        opened(&mut runner);
        synced(&mut runner, SAVED_ARTICLE);
        runner.action(action_id("article-menu-0"));
        runner.action(action_id("unstar"));
        assert_eq!(runner.app().changes.len(), 1);
        runner.action(action_id("settings"));
        runner.action(action_id("server"));
        let refused = runner.type_text("https://other.example");
        assert_eq!(runner.app().server, "https://flux.example");
        assert!(saved(&refused, CONFIG).is_none(), "the account was changed");
        assert!(runner
            .app()
            .notice
            .as_ref()
            .map(|(_, text)| text.as_str())
            .unwrap()
            .contains("Finish saving and syncing"));
    }

    /// What the shelf says when it has no articles to list.
    fn empty_shelf(runner: &AppRunner<Reader>) -> String {
        format!("{:?}", runner.app().shelf(&runner.context()))
    }

    #[test]
    fn a_newly_connected_account_syncs_by_itself_once_its_key_is_known() {
        let mut runner = connected();
        opened(&mut runner);
        assert!(
            runner.app().task.is_none(),
            "synced before the key was known"
        );
        let waiting = empty_shelf(&runner);
        assert!(waiting.contains("Nothing on this reader yet"), "{waiting}");
        assert!(!waiting.contains("No unread articles"), "{waiting}");

        let asking = runner.device_result(DeviceResult::Secrets {
            present: vec!["miniflux".into()],
        });
        let Some(Task::Fetch { url, .. }) = sent(&asking) else {
            panic!("connecting did not start a sync")
        };
        assert!(url.contains("status=unread"), "{url}");
        let syncing = empty_shelf(&runner);
        assert!(syncing.contains("Nothing on this reader yet"), "{syncing}");
        assert!(
            syncing.contains("Articles show here when the sync finishes."),
            "{syncing}"
        );
        assert!(syncing.contains("Syncing articles"), "{syncing}");
    }

    #[test]
    fn an_address_whose_key_has_not_arrived_waits_for_sync_without_an_account_error() {
        let mut runner = connected();
        let answered = runner.device_result(DeviceResult::Secrets {
            present: Vec::new(),
        });
        assert!(sent(&answered).is_none());
        opened(&mut runner);
        assert!(runner.app().task.is_none(), "half an account was synced");
        let shelf = empty_shelf(&runner);
        assert!(shelf.contains("No unread articles"), "{shelf}");
        assert!(!shelf.contains("No Miniflux account"), "{shelf}");

        // An address typed on the reader was never checked against a key,
        // so nothing asks after the key and nothing syncs.
        let mut runner = AppRunner::new(Reader::default());
        runner.start();
        runner.store_result(StoreResult::Loaded {
            key: CONFIG.into(),
            value: None,
        });
        runner.action(action_id("settings"));
        runner.action(action_id("server"));
        let typed = runner.type_text("https://typed.example");
        assert!(
            !typed.iter().any(|command| matches!(
                command,
                Command::Device(DeviceRequest::CheckSecrets { .. })
            )),
            "{typed:?}"
        );
        assert_eq!(runner.app().first_sync, FirstSync::Idle);
        opened(&mut runner);
        assert!(
            runner.app().task.is_none(),
            "a typed address synced by itself"
        );
    }

    #[test]
    fn an_account_that_has_synced_before_opens_on_what_it_saved_and_waits() {
        let mut runner = connected();
        opened(&mut runner);
        runner.device_result(DeviceResult::Secrets {
            present: vec!["miniflux".into()],
        });
        answer(&mut runner, SAVED_ARTICLE);
        answer(&mut runner, NOTHING);
        let writes = answer(&mut runner, NOTHING);
        let (name, pointer) = acknowledge(&mut runner, &writes);

        let mut restarted = connected();
        restarted.device_result(DeviceResult::Secrets {
            present: vec!["miniflux".into()],
        });
        reopened(
            &mut restarted,
            &name,
            pointer,
            &miniflux::encode_entries(&miniflux::parse_entries(SAVED_ARTICLE).unwrap()),
        );
        assert!(
            restarted.app().task.is_none(),
            "a synced account synced by itself"
        );
        assert_eq!(restarted.app().articles.len(), 1);
    }

    #[test]
    fn a_chosen_feed_is_filed_under_an_existing_category() {
        let mut runner = connected();
        opened(&mut runner);
        runner.action(action_id("directory"));
        let asking = runner.action(action_id("starter-0"));
        let Some(Task::Fetch { url, .. }) = sent(&asking) else {
            panic!("the categories were not read first")
        };
        assert!(url.ends_with("/v1/categories"));
        let following = answer(&mut runner, br#"[{"id":3,"title":"News"}]"#);
        let Some(Task::Post { url, body, .. }) = sent(&following) else {
            panic!("the feed was not added")
        };
        assert!(url.ends_with("/v1/feeds"));
        assert!(body.contains(STARTER_FEEDS[0].2));
        assert!(body.contains("\"category_id\":3"));
    }

    #[test]
    fn setup_actions_are_reachable_before_an_account_is_added() {
        let mut runner = AppRunner::new(Reader::default());
        let commands = runner.start();
        let Some(Command::SetScreen(screen)) = commands
            .iter()
            .rev()
            .find(|command| matches!(command, Command::SetScreen(_)))
            .cloned()
        else {
            panic!("nothing was drawn")
        };
        let layout = screen.layout_with(&CLARA_BW_METRICS, &Chrome::default());
        assert!(layout.rect_of_action(action_id("settings")).is_some());
        assert!(layout.rect_of_action(action_id("directory")).is_some());
    }
}
