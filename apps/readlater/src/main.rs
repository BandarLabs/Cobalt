mod cache;
mod entry;
mod linkwarden;
mod provider;
mod readeck;
mod readwise;
mod session;
mod wallabag;

use entry::{Entry, Highlight, Tab};
use provider::{OutboxKind, Provider};

use kobo_sdk::credentials::{CredentialEvent, CredentialSetup};
use kobo_sdk::keyboard::{TextEntry, Typing};
use kobo_sdk::snapshot::{Snapshot, SnapshotEvent};
use kobo_sdk::{
    action_id, ActionId, BannerLevel, Context, Credential, DeviceRequest, DeviceResult, FieldKind,
    Glyph, KoboApp, ScreenBuilder, StoreResult, Task, TaskError, TaskId, TaskOutcome,
};
use std::process::ExitCode;

const CONFIG: &str = "config";
const ACTIONS: &str = "actions";
/// The shape this version writes to the store. The older shapes are read too;
/// see [`ReadLater::read_config`] and [`ReadLater::read_actions`].
const FORMAT: &str = "v2";
const CACHE_ERROR: &str = "Articles could not be saved or opened. Retry saving before closing.";
/// What Check again says when the computer has sent nothing for Wallabag.
const NO_SIGN_IN_YET: &str = "No sign-in has arrived yet.";
/// What a check of the runtime's store says when no key is installed yet.
const NO_KEY_YET: &str = "No account key is on this reader yet.";

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum View {
    Queue,
    Article,
    Settings,
    /// The services this application can read, offered on first run and
    /// again whenever the owner changes their mind.
    Services,
    /// The highlights Readwise reports, for the one service that has them.
    Highlights,
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Setting {
    Server,
}
#[derive(Clone, Debug, Eq, PartialEq)]
enum PendingTask {
    /// The response is authoritative only for the tab that was requested.
    Queue(Tab),
    /// Stable entry identity; replaying a fetch never carries navigation.
    Article(String),
    /// The outbox entry at index zero is in flight.
    Outbox,
    /// A token refresh; `resume` holds what to replay when it lands.
    Refresh,
    /// The highlights Readwise reports.
    Highlights,
}

/// One local change waiting for the service: archive, or star either way.
#[derive(Clone, Debug, Eq, PartialEq)]
struct OutboxAction {
    id: String,
    kind: OutboxKind,
}

impl OutboxAction {
    fn encode(&self) -> String {
        format!("{}:{}", self.kind.encode(), self.id)
    }

    fn decode(token: &str) -> Option<Self> {
        let (tag, id) = match token.split_once(':') {
            Some((tag, id)) => (tag, id),
            // The pre-provider format stored bare ids, all archives.
            None => ("a", token),
        };
        if id.is_empty() {
            return None;
        }
        Some(Self {
            id: id.to_owned(),
            kind: OutboxKind::decode(tag)?,
        })
    }
}

/// What one service keeps between visits: where its server is, and the
/// changes it has not sent yet.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
struct ServiceState {
    server: String,
    pending: Vec<OutboxAction>,
}

#[derive(Default)]
#[allow(
    clippy::struct_excessive_bools,
    reason = "independent facts about the reading list, not the states of one machine"
)]
struct ReadLater {
    snapshot: Option<Snapshot>,
    cache_dirty: bool,
    /// The service this queue reads. Nothing is offered until one is chosen.
    provider: Option<Provider>,
    /// The address typed for the service being read.
    server: String,
    /// Every service's own address and unsent changes, so changing service
    /// neither loses a change nor asks for an address twice.
    services: [ServiceState; 4],
    /// The Wallabag session installed by `kobo connect readlater`.
    session: Option<session::Session>,
    /// Account entry for the services whose key is typed on the reader.
    account: CredentialSetup,
    /// Whether the runtime holds this service's key.
    signed_in: bool,
    depth: u16,
    tab: Tab,
    queue_page: usize,
    entries: Vec<Entry>,
    entries_origin: Option<String>,
    task_origin: Option<String>,
    // Article identity survives queue reordering and cache replacement.
    open: Option<String>,
    view: Option<View>,
    pending: Vec<OutboxAction>,
    task: Option<(TaskId, PendingTask)>,
    resume: Option<PendingTask>,
    refreshing: bool,
    /// Consecutive refreshes without one succeeding request; caps the
    /// refresh-refused-refresh loop at a single renewal.
    refresh_attempts: u8,
    /// The last thing the app has to say, at the level its meaning asks
    /// for.
    notice: Option<(BannerLevel, String)>,
    /// The failure the notice was made from, while it is the notice.
    failure: Option<kobo_sdk::failure::Problem>,
    /// The server address, typed on the runtime's keyboard.
    address: TextEntry,
    editing: Option<Setting>,
    /// Whether settings is showing the code for a phone.
    phone: bool,
    /// The owner tapped Check again and is owed an answer even when no
    /// sign-in has arrived.
    checking: bool,
    /// The highlights last read from Readwise, and the page they are on.
    highlights: Vec<Highlight>,
    highlights_page: usize,
}

/// How much of the first-run screen the panel has room for, most first.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Shape {
    Marked,
    Plain,
    Compact,
}

/// The header a service's key travels under.
///
/// Readwise sends a token as `Authorization: Token …`, which the runtime has
/// no scheme for, so the owner enters the whole header value and the header
/// name is fixed here.
fn credential_for(provider: Provider) -> Credential {
    if provider == Provider::Readwise {
        Credential::in_header(provider.credential(), "Authorization")
    } else {
        Credential::bearer(provider.credential())
    }
}

impl ReadLater {
    /// The service this queue reads: the one chosen, or the Wallabag install
    /// an upgraded reader already had.
    fn chosen_provider(&self) -> Option<Provider> {
        self.provider.or_else(|| {
            (self.session.is_some() || !self.server.is_empty()).then_some(Provider::Wallabag)
        })
    }

    /// The service this queue reads, once one has been chosen.
    fn provider(&self) -> Provider {
        self.chosen_provider().unwrap_or_default()
    }

    /// Looks for a sign-in delivered from the computer.
    fn look_for_session(context: &mut Context) {
        context.shelf().read(
            session::SHELF_FILE,
            0,
            u32::try_from(session::LIMIT).unwrap_or(u32::MAX),
        );
    }

    /// Asks the runtime whether the key for the chosen service is installed.
    ///
    /// Wallabag keeps a session of its own, so this is the answer for the
    /// services whose token the runtime holds.
    fn check_key(&mut self, context: &mut Context) {
        let provider = self.provider();
        if provider == Provider::Wallabag {
            return;
        }
        let name = provider.credential();
        context.secrets().check(&[name]);
    }

    fn problem(&self, error: TaskError) -> kobo_sdk::failure::Problem {
        let server = self.server();
        let service = kobo_sdk::failure::Service::new(self.provider().name())
            .fixed_by(self.provider().account_fix());
        let service = if server.is_empty() {
            service
        } else {
            service.at(&server)
        };
        service.explain(error)
    }

    /// Says what a failed request means, at the level the failure asks for.
    fn fail(&mut self, error: TaskError) {
        let problem = self.problem(error);
        self.notice = Some((problem.level(), problem.message.clone()));
        self.failure = Some(problem);
    }

    /// Whether the notice says `text`, whatever its level.
    fn says(&self, text: &str) -> bool {
        self.notice
            .as_ref()
            .is_some_and(|(_, notice)| notice == text)
    }

    /// The page where a phone makes the key, while there is an address a
    /// phone can read off the panel.
    fn key_page(&self) -> Option<String> {
        let provider = self.provider();
        let (page, _) = provider.key_page();
        let address = if page.starts_with('/') {
            if !self.server.starts_with("https://") {
                return None;
            }
            format!("{}{page}", self.server.trim_end_matches('/'))
        } else {
            page.to_owned()
        };
        (!address.is_empty() && address.len() <= kobo_sdk::MAX_CODE_BYTES).then_some(address)
    }

    /// Where this service's offline copy lives.
    ///
    /// The key names where a copy lives, not the shape it holds: the shape is
    /// versioned inside it. It keeps the name the single-service release
    /// wrote, because an install upgraded from that release finds the
    /// articles and the reading positions it already saved under it, and the
    /// file it left behind stays in use instead of being orphaned. Services
    /// are told apart by their own server and key, not by the prefix.
    fn cache_key(&self) -> String {
        format!(
            "readlater-v1:{}\n{}",
            self.server(),
            self.provider().credential()
        )
    }

    fn open_cache(&mut self, context: &mut Context) {
        if !self.ready() {
            return;
        }
        let snapshot = Snapshot::new(&self.cache_key()).at_most(cache::LIMIT);
        snapshot.start(context);
        self.snapshot = Some(snapshot);
        self.cache_dirty = false;
    }

    fn keep_articles(&mut self, context: &mut Context) {
        self.cache_dirty = true;
        self.flush_cache(context);
    }

    fn flush_cache(&mut self, context: &mut Context) {
        if !self.cache_dirty {
            return;
        }
        let Some(snapshot) = &mut self.snapshot else {
            return;
        };
        if snapshot.busy() {
            return;
        }
        let Some(bytes) = cache::encode(&self.entries) else {
            self.notice = Some((BannerLevel::Error, "These articles exceed the offline storage limit. Keep fewer articles and sync again.".into()));
            return;
        };
        if snapshot.save(context, bytes) {
            self.cache_dirty = false;
        }
    }

    fn cache_event(&mut self, context: &mut Context, event: Option<SnapshotEvent>) {
        match event {
            Some(SnapshotEvent::Loaded) => {
                if let Some(bytes) = self
                    .snapshot
                    .as_ref()
                    .and_then(|snapshot| snapshot.bytes.as_deref())
                {
                    if let Some(mut entries) = cache::decode(bytes) {
                        if self.cache_dirty {
                            for entry in &mut self.entries {
                                if entry.content.is_empty() {
                                    if let Some(saved) =
                                        entries.iter_mut().find(|saved| saved.id == entry.id)
                                    {
                                        entry.content = std::mem::take(&mut saved.content);
                                        entry.position = saved.position;
                                    }
                                }
                            }
                        } else {
                            self.entries = entries;
                            self.reconcile_open();
                            self.entries_origin = Some(self.server());
                        }
                    } else {
                        self.notice = Some((
                            BannerLevel::Error,
                            "Saved articles could not be opened. Sync to download them again."
                                .into(),
                        ));
                    }
                }
            }
            Some(SnapshotEvent::Failed) => {
                self.notice = Some((BannerLevel::Error, CACHE_ERROR.into()));
            }
            Some(SnapshotEvent::Saved) if self.says(CACHE_ERROR) => {
                self.notice = None;
            }
            _ => {}
        }
        self.flush_cache(context);
        self.show(context);
    }

    /// Whether this service is signed in enough to read a list.
    fn ready(&self) -> bool {
        match self.provider() {
            // A Wallabag install is ready with its session, or with the
            // server an upgraded reader already typed and the token the
            // runtime still holds for it.
            Provider::Wallabag => self.session.is_some() || self.server.starts_with("https://"),
            provider => {
                self.signed_in && (!provider.needs_server() || self.server.starts_with("https://"))
            }
        }
    }

    /// The server every request and cache is scoped to: the signed-in
    /// account's own, or the address typed in settings.
    fn server(&self) -> String {
        match (&self.session, self.provider()) {
            (Some(session), Provider::Wallabag) => session.server.clone(),
            _ => self.server.clone(),
        }
    }

    fn show(&self, context: &mut Context) {
        if self.account.is_open() {
            context.set_screen(self.account.screen("Read Later"));
            return;
        }
        if self.chosen_provider().is_none() || self.view == Some(View::Services) {
            context.set_screen(self.services_screen(context));
            return;
        }
        if let Some(setting) = self.editing {
            let prompt = match setting {
                Setting::Server => "Server address",
            };
            context.set_screen(
                ScreenBuilder::new("readlater")
                    .top_bar("Read Later settings")
                    .text_entry(&self.address, prompt, "Save")
                    .owns_back(true)
                    .build(),
            );
            return;
        }
        if let Some(page) = self.key_page().filter(|_| self.phone) {
            context.set_screen(
                ScreenBuilder::new("readlater")
                    .top_bar("Read Later settings")
                    .code(page, "Open this page on a phone to make the account key.")
                    .owns_back(true)
                    .build(),
            );
            return;
        }
        let screen = match self.view.unwrap_or(View::Queue) {
            View::Services => self.services_screen(context),
            View::Highlights => self.highlights_screen(context),
            View::Queue => self.queue_screen(context),
            View::Article => {
                let entry = self.open_entry();
                let loading = entry.is_some_and(|entry| {
                    matches!(&self.task, Some((_, PendingTask::Article(id))) if *id == entry.id)
                        || (self.refreshing
                            && self.resume.as_ref()
                                == Some(&PendingTask::Article(entry.id.clone())))
                });
                match entry {
                    Some(e) if !e.content.is_empty() => self.article_screen(context, e),
                    Some(e) if loading => ScreenBuilder::new("readlater")
                        .top_bar("Read Later")
                        .heading(&e.title)
                        .secondary(&e.site)
                        .activity("Loading article", None)
                        .build(),
                    Some(e) => ScreenBuilder::new("readlater")
                        .top_bar("Read Later")
                        .heading(&e.title)
                        .text(format!(
                            "{} couldn't extract this one. Open the original URL in {}.",
                            self.provider().name(),
                            self.provider().name()
                        ))
                        .bottom_action("archive", "Archive")
                        .build(),
                    None => ScreenBuilder::new("readlater")
                        .top_bar("Read Later")
                        .splash(
                            Some(Glyph::Bookmark),
                            "Choose an article",
                            "Open one from your reading list.",
                        )
                        .build(),
                }
            }
            View::Settings => self.settings_screen(),
        };
        let owned = !matches!(self.view.unwrap_or(View::Queue), View::Queue);
        context.set_screen(screen.with_own_back(owned));
    }

    /// The services this application can read, offered as one choice.
    fn services_screen(&self, _context: &Context) -> kobo_sdk::Screen {
        let chosen = self.chosen_provider();
        let mut page = ScreenBuilder::new("readlater")
            .top_bar("Read Later")
            .section("Read saved articles from");
        for provider in Provider::ALL {
            page = page.button(
                format!("service-{}", provider.key()),
                if chosen == Some(provider) {
                    format!("{} · chosen", provider.name())
                } else {
                    provider.name().to_owned()
                },
            );
        }
        page.secondary("Each service keeps its own list and its own sign-in.")
            .build()
    }

    fn settings_screen(&self) -> kobo_sdk::Screen {
        let provider = self.provider();
        let mut page = ScreenBuilder::new("readlater")
            .top_bar("Read Later settings")
            .secondary(format!("Reading from {}.", provider.name()));
        if provider == Provider::Wallabag {
            page = if let Some(session) = &self.session {
                page.secondary(format!(
                    "Signed in to {}. Run kobo connect readlater on your computer to switch accounts.",
                    session.server
                ))
            } else {
                let page = page
                    .field("server", &self.server, "https://wallabag.example")
                    .field_label("Server address")
                    .field_kind(FieldKind::Address)
                    .secondary("Finish Wallabag setup on your computer.");
                if self.key_page().is_some() {
                    page.button("phone", "Use phone")
                } else {
                    page
                }
            };
        } else {
            if provider.needs_server() {
                page = page
                    .field("server", &self.server, provider.server_hint())
                    .field_label("Server address")
                    .field_kind(FieldKind::Address);
            }
            page = if self.signed_in {
                page.secondary(format!("Signed in to {}.", provider.name()))
            } else {
                page.button("account", "Add account key")
                    .secondary(provider.token_guidance())
            };
        }
        let page = page
            .choose(
                "Articles to keep",
                [
                    ("depth-20", "20 newest"),
                    ("depth-50", "50 newest"),
                    ("depth-100", "100 newest"),
                ],
            )
            .chosen(match self.depth {
                100 => 2,
                50 => 1,
                _ => 0,
            });
        // Readwise is the one service here that reports highlights, and its
        // screen is one tap from the queue through this button.
        let page = if provider.has_highlights() {
            page.button("highlights", "Highlights")
        } else {
            page
        };
        page.button("services", "Change service").build()
    }

    /// The first-run screen for a service whose key arrives from a computer.
    fn connect_screen(&self, context: &Context) -> kobo_sdk::Screen {
        const TEXT: &str = "Sign in from a computer. It asks for your server, a Wallabag API client and your password.";
        let checked = self.says(NO_SIGN_IN_YET);
        let build = |shape: Shape| {
            let mut page = ScreenBuilder::new("readlater").top_bar("Read Later");
            if let Some((level, note)) = &self.notice {
                page = page.banner(*level, note);
                if checked {
                    page = page.banner_action("check-again", "Check again");
                }
            }
            page = match shape {
                Shape::Marked => page.splash(Some(Glyph::Bookmark), "Connect Wallabag", TEXT),
                Shape::Plain => page.splash(None, "Connect Wallabag", TEXT),
                Shape::Compact => page.section("Connect Wallabag").secondary(TEXT),
            }
            .command(
                self.provider()
                    .computer_command()
                    .unwrap_or("kobo connect readlater"),
            );
            if !checked {
                page = page.primary_button("check-again", "Check again");
            }
            page.button("services", "Change service").build()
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

    fn queue_screen(&self, context: &Context) -> kobo_sdk::Screen {
        if !self.ready() {
            return match self.provider() {
                Provider::Wallabag => self.connect_screen(context),
                provider => self.settings_screen_with(
                    &format!("Sign in to {}.", provider.name()),
                    provider.token_guidance(),
                ),
            };
        }
        let mut page = self.queue_prefix();
        let rows = self.queue_rows(context);
        if rows.is_empty() {
            let provider = self.provider();
            return page
                .splash(
                    Some(Glyph::Bookmark),
                    match self.tab {
                        Tab::Unread => "No saved articles",
                        Tab::Later => "No articles saved for later",
                        Tab::Starred => "No starred articles",
                        Tab::Archive => "No archived articles",
                    },
                    format!("Sync {} to add some.", provider.name()),
                )
                .build();
        }
        let pages = self.queue_pages(context, &rows);
        let current = self.queue_page.min(pages.len().saturating_sub(1));
        page = page.rows(pages.get(current).into_iter().flatten().map(|&row| {
            let (index, title, summary) = &rows[row];
            (
                format!("entry-{index}"),
                title.clone(),
                summary.clone(),
                if self.entries[*index].starred {
                    Glyph::Heart
                } else {
                    Glyph::Bookmark
                },
            )
        }));
        if pages.len() > 1 {
            page = page
                .page_turns("queue-previous", "queue-next")
                .page_position(
                    u16::try_from(current + 1).unwrap_or(u16::MAX),
                    u16::try_from(pages.len()).unwrap_or(u16::MAX),
                );
        }
        page.build()
    }

    /// Settings, with a line saying why it is being shown.
    fn settings_screen_with(&self, why: &str, guidance: &str) -> kobo_sdk::Screen {
        let provider = self.provider();
        let mut page = ScreenBuilder::new("readlater")
            .top_bar("Read Later")
            .splash(
                Some(Glyph::Bookmark),
                format!("Connect {}", provider.name()),
                why,
            );
        if provider.needs_server() {
            page = page
                .field("server", &self.server, provider.server_hint())
                .field_label("Server address")
                .field_kind(FieldKind::Address);
        }
        page.button("account", "Add account key")
            .secondary(guidance)
            .button("services", "Change service")
            .build()
    }

    fn queue_prefix(&self) -> ScreenBuilder {
        let provider = self.provider();
        let tabs = provider.tabs();
        // The bar holds two controls, and Sync and Settings are the two the
        // queue needs on every service. Highlights, which only Readwise
        // reports, sits one tap in on the settings screen rather than being
        // asked for here and dropped.
        let mut page = ScreenBuilder::new("readlater")
            .top_bar("Read Later")
            .top_bar_action("sync", "Sync")
            .top_bar_glyph("settings", "Settings", Glyph::Settings);
        let selected = tabs.iter().position(|tab| *tab == self.tab).unwrap_or(0);
        page = page.tabs(
            selected,
            tabs.iter()
                .map(|tab| (tab.action(), provider.tab_label(*tab))),
        );
        let retry = self.snapshot.as_ref().is_some_and(Snapshot::retryable) || self.cache_dirty;
        let failure = self.failure.as_ref().filter(|problem| {
            self.notice
                .as_ref()
                .is_some_and(|(_, note)| *note == problem.message)
        });
        match &self.notice {
            Some((level, note)) if retry => {
                page = page
                    .banner(*level, note)
                    .banner_action("retry-save", "Retry saving");
            }
            Some(_) if failure.is_some() => {
                if let Some(problem) = failure {
                    page = page.problem_banner_with(problem, "sync", None);
                }
            }
            Some((level, note)) => page = page.banner(*level, note),
            None if retry => page = page.button("retry-save", "Retry saving"),
            None => {}
        }
        if !self.pending.is_empty() {
            page = page.secondary(format!(
                "{} change{} waiting to sync",
                self.pending.len(),
                if self.pending.len() == 1 { "" } else { "s" }
            ));
        }
        page
    }

    fn queue_rows(&self, context: &Context) -> Vec<(usize, String, String)> {
        self.entries
            .iter()
            .enumerate()
            .filter(|(_, entry)| entry.list == self.tab)
            .map(|(index, entry)| {
                let pending = self.pending.iter().any(|action| action.id == entry.id);
                let summary = format!(
                    "{}{}",
                    if pending { "Waiting to sync · " } else { "" },
                    entry.summary()
                );
                (
                    index,
                    context.clamped_row(&entry.title, 2, false),
                    context.one_line_row(&summary, false),
                )
            })
            .collect()
    }

    fn queue_pages(&self, context: &Context, rows: &[(usize, String, String)]) -> Vec<Vec<usize>> {
        let borrowed: Vec<(&str, &str)> = rows
            .iter()
            .map(|(_, title, summary)| (title.as_str(), summary.as_str()))
            .collect();
        context.paginate_rows_under(
            &borrowed,
            false,
            kobo_sdk::Position::AtTheFoot,
            &self.queue_prefix().build(),
        )
    }

    fn sync(&mut self, context: &mut Context) {
        if !self.ready() {
            self.view = Some(View::Settings);
            return;
        }
        if self.task.is_some() || self.refreshing {
            return;
        }
        // Local changes reach the service before the list is read back, so an
        // archived article is gone from the fresh list rather than reappearing.
        if !self.pending.is_empty() {
            self.post_outbox(context);
            return;
        }
        self.fetch_queue(context, self.tab);
    }

    fn switch_tab(&mut self, context: &mut Context, tab: Tab) {
        if self.tab == tab {
            return;
        }
        self.tab = tab;
        self.queue_page = 0;
        self.open = None;
        self.view = Some(View::Queue);
        self.sync(context);
    }

    fn fetch_queue(&mut self, context: &mut Context, tab: Tab) {
        self.notice = Some((
            BannerLevel::Info,
            format!("Syncing {}…", self.provider().name()),
        ));
        let provider = self.provider();
        if let Some(id) = context.spawn_retrying(Task::Fetch {
            url: provider.queue_url(&self.server(), self.depth.max(20), tab),
            offset: 0,
            max_bytes: provider::MAX_REPLY,
            credential: Some(credential_for(provider)),
            headers: Vec::new(),
        }) {
            self.task = Some((id, PendingTask::Queue(tab)));
            self.task_origin = Some(self.server());
        }
    }

    /// The service list is the truth for its requested tab; bodies and
    /// reading places carry over only within one library, never across
    /// servers by id.
    fn queue_completed(&mut self, context: &mut Context, origin: &str, tab: Tab, bytes: &[u8]) {
        let provider = self.provider();
        let Some(mut entries) = provider.parse_queue(tab, bytes) else {
            self.notice = Some((
                BannerLevel::Error,
                "Couldn't load the reading list. Current articles are unchanged.".into(),
            ));
            return;
        };
        if self.entries_origin.as_deref() == Some(origin) {
            for entry in &mut entries {
                if let Some(previous) = self.entries.iter_mut().find(|old| old.id == entry.id) {
                    entry.position = previous.position;
                    if entry.content.is_empty() {
                        entry.content = std::mem::take(&mut previous.content);
                    }
                }
            }
        }
        self.entries
            .retain(|entry| entry.list != tab || entries.iter().any(|e| e.id == entry.id));
        for entry in entries {
            if let Some(slot) = self.entries.iter_mut().find(|old| old.id == entry.id) {
                *slot = entry;
            } else {
                self.entries.push(entry);
            }
        }
        self.reconcile_open();
        self.entries_origin = Some(origin.to_owned());
        self.notice = Some((BannerLevel::Success, "Reading list synced.".to_owned()));
        self.keep_articles(context);
    }

    fn open_entry_mut(&mut self) -> Option<&mut Entry> {
        let id = self.open.clone()?;
        self.entries.iter_mut().find(|entry| entry.id == id)
    }

    fn open_entry(&self) -> Option<&Entry> {
        let id = self.open.as_ref()?;
        self.entries.iter().find(|entry| &entry.id == id)
    }

    fn reconcile_open(&mut self) {
        if self
            .open
            .as_ref()
            .is_some_and(|id| !self.entries.iter().any(|entry| &entry.id == id))
        {
            self.open = None;
            if self.view == Some(View::Article) {
                self.view = Some(View::Queue);
            }
        }
    }

    fn post_outbox(&mut self, context: &mut Context) {
        let Some(action) = self.pending.first().cloned() else {
            return;
        };
        self.notice = Some((
            BannerLevel::Info,
            format!(
                "Syncing {} change{}…",
                self.pending.len(),
                if self.pending.len() == 1 { "" } else { "s" }
            ),
        ));
        // Every service here applies a change by PATCH; the runtime allows
        // each route and each body shape the service was reviewed for.
        let provider = self.provider();
        let Some(task) = provider.write(&self.server(), &action.id, action.kind) else {
            // A service with nothing to write drops the change rather than
            // holding the queue behind it.
            self.pending.remove(0);
            self.persist_actions(context);
            self.sync(context);
            return;
        };
        if let Some(id) = context.spawn_retrying(task) {
            self.task = Some((id, PendingTask::Outbox));
            self.task_origin = Some(self.server());
        }
    }

    /// Archive is optimistic: the article leaves the list now and the service
    /// hears about it from the outbox on the next sync.
    fn archive_open(&mut self, context: &mut Context) {
        let provider = self.provider();
        let Some(entry) = self.open_entry_mut() else {
            return;
        };
        if entry.archived {
            return;
        }
        entry.archived = true;
        entry.list = if provider.tabs().contains(&Tab::Archive) {
            Tab::Archive
        } else {
            entry.list
        };
        let action = OutboxAction {
            id: entry.id.clone(),
            kind: OutboxKind::Archive,
        };
        self.pending.push(action);
        self.persist_actions(context);
        self.keep_articles(context);
        self.notice = Some((
            BannerLevel::Success,
            "Archived; sending on the next sync.".to_owned(),
        ));
        self.view = Some(View::Queue);
    }

    fn star_open(&mut self, context: &mut Context) {
        let Some(entry) = self.open_entry_mut() else {
            return;
        };
        entry.starred = !entry.starred;
        entry.list = if entry.starred {
            Tab::Starred
        } else {
            Tab::Unread
        };
        let action = OutboxAction {
            id: entry.id.clone(),
            kind: if entry.starred {
                OutboxKind::Star
            } else {
                OutboxKind::Unstar
            },
        };
        let starred = entry.starred;
        self.pending.push(action);
        self.persist_actions(context);
        self.keep_articles(context);
        self.notice = Some((
            BannerLevel::Success,
            if starred {
                "Starred; sending on the next sync.".to_owned()
            } else {
                "Unstarred; sending on the next sync.".to_owned()
            },
        ));
    }

    /// An expired token is not the end of a sync: refresh once, install the
    /// replacement through the runtime, and replay what was refused. Only
    /// Wallabag's session is renewed this way; a token the owner typed is
    /// replaced by the owner.
    fn refresh(&mut self, context: &mut Context, resume: PendingTask) {
        if self.provider() != Provider::Wallabag {
            return;
        }
        let Some(session) = &self.session else {
            return;
        };
        if self.refreshing || self.refresh_attempts > 0 {
            return;
        }
        self.refreshing = true;
        self.refresh_attempts += 1;
        self.resume = Some(resume);
        self.notice = Some((
            BannerLevel::Info,
            "Refreshing the Wallabag sign-in…".to_owned(),
        ));
        if let Some(id) = context.spawn_retrying(Task::Post {
            url: session.token_url(),
            body: session.refresh_body(),
            content_type: "application/x-www-form-urlencoded".to_owned(),
            credential: None,
            headers: Vec::new(),
            max_bytes: 16 * 1024,
        }) {
            self.task = Some((id, PendingTask::Refresh));
            self.task_origin = None;
        }
    }

    fn open_article(&mut self, context: &mut Context, index: usize) {
        let Some(entry) = self.entries.get(index) else {
            return;
        };
        let id = entry.id.clone();
        let fetched = !entry.content.is_empty();
        self.open = Some(id.clone());
        self.view = Some(View::Article);
        if self.refreshing && !fetched {
            // The newest reading request may replace a refused request, but
            // must not overwrite the renewal or race token installation.
            self.resume = Some(PendingTask::Article(id));
        } else if !fetched {
            self.fetch_article(context, &id);
        }
    }

    /// Fetch/cache an article without choosing a view. A token renewal may
    /// replay this after Back, another article, or Settings has been opened.
    fn fetch_article(&mut self, context: &mut Context, entry_id: &str) {
        let provider = self.provider();
        let Some(entry) = self.entries.iter().find(|entry| entry.id == entry_id) else {
            return;
        };
        if !entry.content.is_empty() || !self.ready() {
            return;
        }
        let url = provider.article_url(&self.server(), entry_id);
        if let Some(id) = context.spawn_retrying(Task::Fetch {
            url,
            offset: 0,
            max_bytes: provider::MAX_REPLY,
            credential: Some(credential_for(provider)),
            headers: Vec::new(),
        }) {
            self.task = Some((id, PendingTask::Article(entry_id.to_owned())));
            self.task_origin = Some(self.server());
        }
    }

    fn fetch_highlights(&mut self, context: &mut Context) {
        let provider = self.provider();
        let Some(url) = provider.highlights_url() else {
            return;
        };
        self.notice = Some((BannerLevel::Info, "Reading highlights…".to_owned()));
        if let Some(id) = context.spawn_retrying(Task::Fetch {
            url,
            offset: 0,
            max_bytes: provider::MAX_REPLY,
            credential: Some(credential_for(provider)),
            headers: Vec::new(),
        }) {
            self.task = Some((id, PendingTask::Highlights));
            self.task_origin = Some(self.server());
        }
    }

    /// The highlights Readwise reports, one row each: the words, then where
    /// and when they were made.
    fn highlights_prefix(&self) -> ScreenBuilder {
        let mut page = ScreenBuilder::new("readlater")
            .top_bar("Highlights")
            .top_bar_action("refresh-highlights", "Refresh");
        if let Some((level, note)) = &self.notice {
            page = page.banner(*level, note);
        }
        page
    }

    fn highlights_screen(&self, context: &Context) -> kobo_sdk::Screen {
        let page = self.highlights_prefix();
        if self.highlights.is_empty() {
            return page
                .splash(
                    Some(Glyph::Heart),
                    "No highlights yet",
                    "Highlights made in Readwise appear here.",
                )
                .build();
        }
        let rows: Vec<(String, String)> = self
            .highlights
            .iter()
            .map(|highlight| {
                let summary = if highlight.note.is_empty() {
                    format!("{} · {}", highlight.source, highlight.when)
                } else {
                    format!(
                        "{} · {} · {}",
                        highlight.source, highlight.when, highlight.note
                    )
                };
                (
                    context.clamped_row(&highlight.text, 2, false),
                    context.one_line_row(&summary, false),
                )
            })
            .collect();
        let borrowed: Vec<(&str, &str)> = rows
            .iter()
            .map(|(text, summary)| (text.as_str(), summary.as_str()))
            .collect();
        let prefix = self.highlights_prefix().build();
        let pages =
            context.paginate_rows_under(&borrowed, false, kobo_sdk::Position::AtTheFoot, &prefix);
        let current = self.highlights_page.min(pages.len().saturating_sub(1));
        let mut page = self
            .highlights_prefix()
            .rows(pages.get(current).into_iter().flatten().map(|&row| {
                (
                    format!("highlight-{row}"),
                    rows[row].0.clone(),
                    rows[row].1.clone(),
                    Glyph::Heart,
                )
            }));
        if pages.len() > 1 {
            page = page
                .page_turns("highlights-previous", "highlights-next")
                .page_position(
                    u16::try_from(current + 1).unwrap_or(u16::MAX),
                    u16::try_from(pages.len()).unwrap_or(u16::MAX),
                );
        }
        page.build()
    }

    fn article_screen(&self, context: &mut Context, entry: &Entry) -> kobo_sdk::Screen {
        let provider = self.provider();
        let pages = context.paginate_reading(&entry.content, true);
        let index = article_page(&pages, entry.position);
        let mut page = ScreenBuilder::new("readlater")
            .top_bar(&entry.title)
            .reading(true)
            .page_turns("previous-page", "next-page")
            .page_position(
                u16::try_from(index + 1).unwrap_or(u16::MAX),
                u16::try_from(pages.len()).unwrap_or(u16::MAX),
            );
        if provider.can_archive() {
            page = page.top_bar_action(
                "archive",
                if entry.archived {
                    "Archived"
                } else {
                    "Archive"
                },
            );
        }
        if provider.can_star() {
            page = page.top_bar_glyph(
                "star",
                if entry.starred { "Starred" } else { "Star" },
                Glyph::Heart,
            );
        }
        if let Some(paragraphs) = pages.get(index) {
            for paragraph in paragraphs {
                page = page.text(paragraph);
            }
        }
        page.build()
    }

    /// Keeps what the service being left has, so choosing another one and
    /// coming back finds it as it was.
    fn remember_service(&mut self) {
        let index = self.provider().index();
        self.services[index].server = self.server();
        self.services[index].pending.clone_from(&self.pending);
    }

    /// The changes waiting for one service: the one being read, or the one
    /// that was left earlier.
    fn waiting(&self, provider: Provider) -> &[OutboxAction] {
        if provider == self.provider() {
            &self.pending
        } else {
            &self.services[provider.index()].pending
        }
    }

    fn persist_actions(&self, context: &mut Context) {
        let mut text = String::from(FORMAT);
        for provider in Provider::ALL {
            let waiting = self.waiting(provider);
            if waiting.is_empty() {
                continue;
            }
            text.push('\n');
            text.push_str(provider.key());
            text.push('\t');
            text.push_str(
                &waiting
                    .iter()
                    .map(OutboxAction::encode)
                    .collect::<Vec<_>>()
                    .join(","),
            );
        }
        context.store().save(ACTIONS, text);
    }

    /// Reads the changes waiting for each service. A store written before the
    /// queue carried four services holds one service's changes, and the
    /// application that wrote it read Wallabag alone.
    fn read_actions(&mut self, text: &str) {
        let mut lines = text.lines();
        let first = lines.next().unwrap_or_default();
        let decode = |list: &str| -> Vec<OutboxAction> {
            list.split(',')
                .filter(|token| !token.is_empty())
                .filter_map(OutboxAction::decode)
                .collect()
        };
        if first == FORMAT {
            for line in lines {
                let Some((key, list)) = line.split_once('\t') else {
                    continue;
                };
                let Some(provider) = Provider::parse(key) else {
                    continue;
                };
                self.services[provider.index()].pending = decode(list);
            }
        } else {
            self.services[Provider::Wallabag.index()].pending = decode(text);
        }
        self.pending = self.services[self.provider().index()].pending.clone();
    }

    fn persist_config(&self, context: &mut Context) {
        let mut text = format!(
            "{FORMAT}\ncurrent={}\ndepth={}",
            self.provider().key(),
            self.depth
        );
        for provider in Provider::ALL {
            let server = if provider == self.provider() {
                self.server()
            } else {
                self.services[provider.index()].server.clone()
            };
            text.push('\n');
            text.push_str(provider.key());
            text.push('\t');
            text.push_str(&server);
        }
        context.store().save(CONFIG, text);
    }

    /// Reads the chosen service, how many articles to keep, and the address
    /// each service was last given.
    fn read_config(&mut self, text: &str) {
        let mut lines = text.lines();
        let first = lines.next().unwrap_or_default();
        if first == FORMAT {
            for line in lines {
                if let Some((name, value)) = line.split_once('=') {
                    match name {
                        "current" => self.provider = Provider::parse(value),
                        "depth" => {
                            if let Some(depth) = value
                                .trim()
                                .parse::<u16>()
                                .ok()
                                .filter(|depth| [20, 50, 100].contains(depth))
                            {
                                self.depth = depth;
                            }
                        }
                        _ => {}
                    }
                } else if let Some((key, server)) = line.split_once('\t') {
                    if let Some(provider) = Provider::parse(key) {
                        server.clone_into(&mut self.services[provider.index()].server);
                    }
                }
            }
            if let Some(provider) = self.provider {
                self.server = self.services[provider.index()].server.clone();
                self.pending = self.services[provider.index()].pending.clone();
            }
            return;
        }
        // The shapes before this one: the first line used to be the server
        // alone, then a line naming the service.
        if let Some(provider) = Provider::parse(first) {
            self.provider = Some(provider);
            self.server
                .clone_from(&lines.next().unwrap_or_default().to_owned());
        } else {
            self.server.clone_from(&first.to_owned());
            if !self.server.is_empty() {
                self.provider = Some(Provider::Wallabag);
            }
            // The old second line named a credential; the service's own key
            // is the only one used now.
            let _ = lines.next();
        }
        // The third line is how many articles to keep.
        if let Some(depth) = lines
            .next()
            .and_then(|line| line.trim().parse::<u16>().ok())
            .filter(|depth| [20, 50, 100].contains(depth))
        {
            self.depth = depth;
        }
        if self.provider == Some(Provider::Wallabag) {
            self.services[Provider::Wallabag.index()]
                .server
                .clone_from(&self.server);
        }
    }

    /// Takes the service the owner chose, and starts its sign-in.
    fn choose_provider(&mut self, context: &mut Context, provider: Provider) {
        if self.provider == Some(provider) && self.view != Some(View::Services) {
            self.view = Some(View::Queue);
            self.show(context);
            return;
        }
        self.remember_service();
        self.provider = Some(provider);
        self.tab = Tab::Unread;
        self.queue_page = 0;
        self.open = None;
        self.view = Some(View::Queue);
        self.entries.clear();
        self.entries_origin = None;
        // What this service was left with: its own address, and the changes
        // it never got to send. The Wallabag sign-in stays installed while
        // another service is shown, because it is the reader's account rather
        // than this visit's, and asking for the computer step again on the way
        // back would be asking the owner to sign in twice.
        self.server = self.services[provider.index()].server.clone();
        self.pending = std::mem::take(&mut self.services[provider.index()].pending);
        self.notice = None;
        self.signed_in = false;
        self.persist_actions(context);
        self.persist_config(context);
        self.open_cache(context);
        if provider == Provider::Wallabag {
            Self::look_for_session(context);
        } else {
            self.check_key(context);
        }
        self.show(context);
    }
}

impl KoboApp for ReadLater {
    fn on_start(&mut self, context: &mut Context) {
        self.depth = 50;
        context.store().load(CONFIG);
        context.store().load(ACTIONS);
        context.store().load(session::STORE_KEY);
        Self::look_for_session(context);
        self.show(context);
    }

    fn on_foreground(&mut self, context: &mut Context) {
        if self.provider() == Provider::Wallabag {
            Self::look_for_session(context);
        } else if !self.signed_in {
            self.check_key(context);
        }
        self.account.recheck(context);
    }

    fn on_resume(&mut self, context: &mut Context) {
        if self.provider() == Provider::Wallabag {
            Self::look_for_session(context);
        }
    }

    fn on_load(&mut self, context: &mut Context, key: &str, result: StoreResult) {
        if let Some(snapshot) = self
            .snapshot
            .as_mut()
            .filter(|snapshot| snapshot.key == key)
        {
            let event = snapshot.stored(context, &result);
            self.cache_event(context, event);
        } else {
            self.on_store(context, result);
        }
    }

    fn on_save(&mut self, context: &mut Context, key: &str, result: StoreResult) {
        if let Some(snapshot) = self
            .snapshot
            .as_mut()
            .filter(|snapshot| snapshot.key == key)
        {
            let event = snapshot.stored(context, &result);
            self.cache_event(context, event);
        }
    }

    fn on_shelf(&mut self, context: &mut Context, name: &str, result: StoreResult) {
        if name == session::SHELF_FILE {
            let checking = std::mem::take(&mut self.checking);
            if let StoreResult::ShelfRead { bytes, .. } = result {
                match session::decode_import(&bytes) {
                    Some(import) => {
                        let server = import.session.server.clone();
                        let access = import.access_token.clone();
                        self.session = Some(import.session);
                        self.provider = Some(Provider::Wallabag);
                        context.store().save(
                            session::STORE_KEY,
                            session::encode(self.session.as_ref().unwrap()),
                        );
                        context.secrets().set_server(
                            Provider::Wallabag.credential(),
                            &server,
                            access,
                        );
                        context.shelf().remove(session::SHELF_FILE);
                        self.entries_origin = None;
                        self.open_cache(context);
                        self.notice =
                            Some((BannerLevel::Success, format!("Signed in to {server}.")));
                    }
                    None => {
                        self.notice = Some((BannerLevel::Error, "The sign-in from the computer could not be read. Run kobo connect readlater again."
                                .into(),));
                    }
                }
            }
            // A missing file is the usual answer before the computer step,
            // and the owner who asked is told so rather than shown nothing.
            if checking
                && self.provider() == Provider::Wallabag
                && self.session.is_none()
                && self.notice.is_none()
            {
                self.notice = Some((BannerLevel::Attention, NO_SIGN_IN_YET.into()));
            }
        } else if let Some(snapshot) = self
            .snapshot
            .as_mut()
            .filter(|snapshot| snapshot.owns_file(name))
        {
            let event = snapshot.shelf(context, &result);
            self.cache_event(context, event);
        }
        self.show(context);
    }

    fn on_store(&mut self, context: &mut Context, result: StoreResult) {
        if let StoreResult::Loaded { key, value } = result {
            if key == CONFIG {
                if let Some(value) = &value {
                    self.read_config(&String::from_utf8_lossy(value));
                }
            }
            if key == session::STORE_KEY {
                if let Some(value) = &value {
                    self.session = session::decode(value);
                }
                // CONFIG and the session load concurrently; whichever arrives
                // last opens the cache.
                if self.snapshot.is_none() {
                    self.open_cache(context);
                }
            }
            if key == CONFIG {
                self.open_cache(context);
                if let Some(provider) = self.provider {
                    if provider == Provider::Wallabag {
                        Self::look_for_session(context);
                    } else {
                        self.check_key(context);
                    }
                }
            }
            if key == ACTIONS {
                if let Some(value) = &value {
                    self.read_actions(&String::from_utf8_lossy(value));
                }
            }
            self.show(context);
        }
    }

    #[allow(
        clippy::too_many_lines,
        reason = "one flat dispatch where each arm answers one control"
    )]
    fn on_action(&mut self, context: &mut Context, action: ActionId) {
        if self.account.is_open() {
            match self.account.on_action(context, action) {
                Some(CredentialEvent::Saved) => {
                    if !self.account.is_open() {
                        self.signed_in = true;
                        self.notice = None;
                        self.sync(context);
                    }
                }
                Some(CredentialEvent::TryAccount) => self.sync(context),
                _ => {}
            }
            self.show(context);
            return;
        }
        if let Some(setting) = self.editing {
            match self.address.handle(action) {
                Some(Typing::Submitted(value)) => {
                    if !value.is_empty() {
                        if self
                            .snapshot
                            .as_ref()
                            .is_some_and(|snapshot| snapshot.busy() || snapshot.retryable())
                        {
                            self.notice = Some((BannerLevel::Error, "Finish saving articles before changing the server. Retry saving if needed.".into()));
                            self.editing = None;
                            self.view = Some(View::Queue);
                            self.show(context);
                            return;
                        }
                        match setting {
                            Setting::Server => self.server = value,
                        }
                        self.persist_config(context);
                        self.entries.clear();
                        self.entries_origin = None;
                        self.signed_in = false;
                        self.open_cache(context);
                        self.check_key(context);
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
        } else if action == action_id("settings") {
            self.view = Some(View::Settings);
        } else if action == action_id("services") {
            self.view = Some(View::Services);
        } else if let Some(provider) = Provider::ALL
            .into_iter()
            .find(|provider| action == action_id(&format!("service-{}", provider.key())))
        {
            self.choose_provider(context, provider);
            return;
        } else if action == action_id("account") {
            let provider = self.provider();
            let mut account = CredentialSetup::new(provider.credential(), provider.name());
            let (page, caption) = provider.key_page();
            account = account.with_key_page(page, caption);
            if provider.needs_server() && !self.server.is_empty() {
                let _ = account.bind_server(&self.server);
            }
            account.open();
            self.account = account;
        } else if self.phone && action == ActionId::BACK {
            self.phone = false;
        } else if action == action_id("phone") && self.key_page().is_some() {
            self.phone = true;
        } else if action == action_id("server") {
            self.address = TextEntry::new().address();
            self.address.open_with(if self.server.is_empty() {
                "https://"
            } else {
                &self.server
            });
            self.editing = Some(Setting::Server);
        } else if action == action_id("check-again") {
            self.notice = None;
            self.checking = true;
            if self.provider() == Provider::Wallabag {
                Self::look_for_session(context);
            } else {
                self.check_key(context);
            }
        } else if action == action_id("retry-save") {
            if let Some(snapshot) = &mut self.snapshot {
                snapshot.retry(context);
            }
            self.flush_cache(context);
        } else if action == action_id("sync") {
            self.sync(context);
        } else if action == action_id("highlights") {
            self.view = Some(View::Highlights);
            self.highlights_page = 0;
            if self.highlights.is_empty() {
                self.fetch_highlights(context);
            }
        } else if action == action_id("refresh-highlights") {
            self.fetch_highlights(context);
        } else if action == action_id("highlights-previous")
            || action == action_id("highlights-next")
        {
            let last = self.highlights.len().saturating_sub(1);
            self.highlights_page = if action == action_id("highlights-next") {
                self.highlights_page.saturating_add(1).min(last)
            } else {
                self.highlights_page.saturating_sub(1)
            };
        } else if let Some(tab) = [Tab::Unread, Tab::Later, Tab::Starred, Tab::Archive]
            .into_iter()
            .find(|tab| action == action_id(tab.action()))
        {
            if self.provider().tabs().contains(&tab) {
                self.switch_tab(context, tab);
            }
        } else if action == action_id("back") || action == ActionId::BACK {
            self.view = Some(View::Queue);
        } else if self.view.unwrap_or(View::Queue) == View::Queue
            && (action == action_id("queue-previous") || action == action_id("queue-next"))
        {
            let pages = self.queue_pages(context, &self.queue_rows(context));
            let last = pages.len().saturating_sub(1);
            let current = self.queue_page.min(last);
            self.queue_page = if action == action_id("queue-next") {
                current.saturating_add(1).min(last)
            } else {
                current.saturating_sub(1)
            };
        } else if let Some(depth) = [20, 50, 100]
            .into_iter()
            .find(|depth| action == action_id(&format!("depth-{depth}")))
        {
            self.depth = depth;
            self.persist_config(context);
        } else if self.view == Some(View::Article)
            && (action == action_id("previous-page") || action == action_id("next-page"))
        {
            let mut moved = false;
            if let Some(entry) = self.open_entry_mut() {
                let pages = context.paginate_reading(&entry.content, true);
                let current = article_page(&pages, entry.position);
                let next = if action == action_id("next-page") {
                    (current + 1).min(pages.len().saturating_sub(1))
                } else {
                    current.saturating_sub(1)
                };
                if next != current {
                    entry.position = pages.iter().take(next).map(|page| page_words(page)).sum();
                    moved = true;
                }
            }
            if moved {
                self.keep_articles(context);
            }
        } else if action == action_id("archive") {
            self.archive_open(context);
        } else if action == action_id("star") {
            self.star_open(context);
        } else if let Some(index) =
            (0..self.entries.len()).find(|i| action == action_id(&format!("entry-{i}")))
        {
            self.open_article(context, index);
        }
        self.show(context);
    }

    #[allow(
        clippy::too_many_lines,
        reason = "one flat answer per task, in the order the queue asked"
    )]
    fn on_task(&mut self, context: &mut Context, task: TaskId, outcome: TaskOutcome) {
        let Some((id, kind)) = self.task.take() else {
            return;
        };
        if id != task {
            self.task = Some((id, kind));
            return;
        }
        let origin = self.server();
        if kind == PendingTask::Refresh {
            self.task_origin = None;
        } else if self
            .task_origin
            .take()
            .is_some_and(|requested| requested != origin)
        {
            return;
        }
        match (kind, outcome) {
            (PendingTask::Queue(tab), TaskOutcome::Completed(bytes)) => {
                self.refreshing = false;
                self.refresh_attempts = 0;
                self.queue_completed(context, &origin, tab, &bytes);
            }
            (PendingTask::Article(entry_id), TaskOutcome::Completed(bytes)) => {
                self.refreshing = false;
                self.refresh_attempts = 0;
                let provider = self.provider();
                if provider == Provider::Wallabag {
                    if let Some(entry) = wallabag::parse_entry_document(&bytes) {
                        if let Some(slot) = self.entries.iter_mut().find(|slot| slot.id == entry_id)
                        {
                            if slot.id == entry.id {
                                let position = slot.position;
                                let (starred, archived, list) =
                                    (slot.starred, slot.archived, slot.list);
                                *slot = entry;
                                slot.position = position;
                                slot.starred = starred;
                                slot.archived = archived;
                                slot.list = list;
                                self.keep_articles(context);
                            }
                        }
                    }
                } else if let Some(text) = provider.parse_article(&bytes) {
                    if let Some(slot) = self.entries.iter_mut().find(|slot| slot.id == entry_id) {
                        slot.content = text;
                        self.keep_articles(context);
                    }
                }
            }
            (PendingTask::Outbox, TaskOutcome::Completed(_)) => {
                self.refreshing = false;
                self.refresh_attempts = 0;
                if !self.pending.is_empty() {
                    self.pending.remove(0);
                    self.persist_actions(context);
                }
                // The rest of the outbox goes first; a fresh list follows it.
                self.sync(context);
            }
            (PendingTask::Highlights, TaskOutcome::Completed(bytes)) => {
                let provider = self.provider();
                match provider.parse_highlights(&bytes) {
                    Some(highlights) => {
                        self.highlights = highlights;
                        self.highlights_page = 0;
                        self.notice = None;
                    }
                    None => {
                        self.notice = Some((
                            BannerLevel::Error,
                            "Highlights could not be read. Try again later.".into(),
                        ));
                    }
                }
            }
            (PendingTask::Refresh, TaskOutcome::Completed(bytes)) => {
                if let Some((access, rolled)) = session::parse_token(&bytes) {
                    let server = self.server();
                    if let Some(session) = &mut self.session {
                        if let Some(rolled) = rolled {
                            session.refresh_token = rolled;
                        }
                        let stored = session::encode(session);
                        context.store().save(session::STORE_KEY, stored);
                    }
                    context
                        .secrets()
                        .set_server(Provider::Wallabag.credential(), server, access);
                    // The refused request replays when the runtime
                    // acknowledges the replacement token.
                } else {
                    self.refreshing = false;
                    self.resume = None;
                    self.notice = Some((BannerLevel::Error, "The Wallabag sign-in could not be renewed. Run kobo connect readlater on your computer."
                            .into(),));
                }
            }
            (PendingTask::Refresh, TaskOutcome::Failed(_) | TaskOutcome::Cancelled) => {
                self.refreshing = false;
                self.resume = None;
                self.notice = Some((BannerLevel::Error, "The Wallabag sign-in could not be renewed. Run kobo connect readlater on your computer."
                        .into(),));
            }
            (kind, TaskOutcome::Failed(TaskError::Unauthorized)) => {
                // An expired token: refresh once and replay, unless the
                // refusal came from a request made after a refresh.
                if self.session.is_some() && !self.refreshing {
                    self.refresh(context, kind);
                } else {
                    self.fail(TaskError::Unauthorized);
                }
            }
            // The real cause, over the cached list that is still readable.
            (_, TaskOutcome::Failed(error)) => self.fail(error),
            (_, TaskOutcome::Cancelled) => {
                self.notice = Some((BannerLevel::Info, "Sync cancelled.".to_owned()));
            }
        }
        self.show(context);
    }

    fn on_device_result(
        &mut self,
        context: &mut Context,
        request: DeviceRequest,
        result: DeviceResult,
    ) {
        if matches!(
            request,
            DeviceRequest::SetServerSecret { ref name, .. } if name == Provider::Wallabag.credential()
        ) {
            if result == DeviceResult::Done {
                self.refreshing = false;
                if let Some(resume) = self.resume.take() {
                    self.notice = Some((BannerLevel::Success, "Wallabag sign-in renewed.".into()));
                    match resume {
                        PendingTask::Queue(tab) => self.fetch_queue(context, tab),
                        PendingTask::Article(entry_id) => self.fetch_article(context, &entry_id),
                        PendingTask::Outbox => self.post_outbox(context),
                        PendingTask::Refresh | PendingTask::Highlights => {}
                    }
                }
            } else {
                self.refreshing = false;
                self.resume = None;
                self.notice = Some((
                    BannerLevel::Error,
                    "The refreshed sign-in could not be installed on this reader.".into(),
                ));
            }
            self.show(context);
            return;
        }
        let DeviceRequest::CheckSecrets { names } = request else {
            return;
        };
        // Account entry runs a presence check of its own; it hears the answer
        // first, and only then does the queue hear it.
        if self.account.is_open() {
            self.account.on_device_result(
                &DeviceRequest::CheckSecrets {
                    names: names.clone(),
                },
                &result,
            );
            self.show(context);
            return;
        }
        let provider = self.provider();
        if provider == Provider::Wallabag || !names.contains(&provider.credential().to_owned()) {
            return;
        }
        let present = matches!(
            &result,
            DeviceResult::Secrets { present } if present.contains(&provider.credential().to_owned())
        );
        self.signed_in = present;
        if present {
            if self
                .notice
                .as_ref()
                .is_some_and(|(_, note)| note == NO_KEY_YET)
            {
                self.notice = None;
            }
            self.open_cache(context);
            if self.entries.is_empty() {
                self.sync(context);
            }
        } else if self.checking {
            self.notice = Some((BannerLevel::Attention, NO_KEY_YET.into()));
        }
        self.show(context);
    }
}

fn page_words(page: &[String]) -> usize {
    page.iter()
        .map(|paragraph| paragraph.split_whitespace().count())
        .sum()
}

// A word offset survives display-size changes; old snapshots start at the beginning.
fn article_page(pages: &[Vec<String>], position: usize) -> usize {
    let mut end = 0;
    for (index, page) in pages.iter().enumerate() {
        end += page_words(page);
        if position < end {
            return index;
        }
    }
    pages.len().saturating_sub(1)
}

fn main() -> ExitCode {
    kobo_sdk::run("readlater", ReadLater::default()).map_or_else(
        |error| {
            eprintln!("readlater: {error}");
            ExitCode::FAILURE
        },
        |()| ExitCode::SUCCESS,
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use kobo_ui::{Chrome, Orientation, CLARA_BW_METRICS};
    fn reading_list(count: usize) -> ReadLater {
        ReadLater {
            provider: Some(Provider::Wallabag),
            server: "https://bag.example".into(),
            depth: 100,
            entries: (0..count)
                .map(|index| Entry {
                    id: (index + 1).to_string(),
                    title: format!("Article {}: A walk beside the river", index + 1),
                    site: "example.org".into(),
                    reading_time: 8,
                    position: 0,
                    content: "The first light reaches the bridge before the town wakes.".into(),
                    starred: false,
                    archived: false,
                    list: Tab::Unread,
                })
                .collect(),
            ..ReadLater::default()
        }
    }

    /// The screen the app sent last.
    fn sent(context: &Context) -> kobo_sdk::Screen {
        context
            .commands()
            .iter()
            .rev()
            .find_map(|command| match command {
                kobo_sdk::Command::SetScreen(screen) => Some(screen.clone()),
                _ => None,
            })
            .expect("a screen")
    }

    #[test]
    fn settings_offer_the_api_clients_page_as_a_code_once_the_server_is_known() {
        let mut app = ReadLater {
            provider: Some(Provider::Wallabag),
            view: Some(View::Settings),
            ..ReadLater::default()
        };
        let mut context = Context::default();
        app.show(&mut context);
        assert!(
            !format!("{:?}", sent(&context)).contains("Use phone"),
            "no code before the server is known"
        );
        app.server = "https://bag.example/".into();
        app.on_action(&mut context, action_id("phone"));
        let phone = sent(&context);
        assert!(phone.owns_back, "PHONE {phone:?}");
        assert!(
            phone.nodes.iter().any(|node| matches!(
                node,
                kobo_sdk::Node::Code { payload, .. } if payload == "https://bag.example/developer"
            )),
            "{phone:?}"
        );
        app.on_action(&mut context, ActionId::BACK);
        assert!(!app.phone);
        assert_eq!(app.view, Some(View::Settings));
    }

    #[test]
    fn the_server_is_typed_on_the_runtime_on_the_address_keys() {
        let mut runner = kobo_sdk::AppRunner::new(ReadLater {
            provider: Some(Provider::Wallabag),
            view: Some(View::Settings),
            ..ReadLater::default()
        });
        let commands = runner.action(action_id("server"));
        assert!(commands.iter().any(|command| matches!(
            command,
            kobo_sdk::Command::Device(DeviceRequest::TypeText { kind: FieldKind::Address, initial, .. })
                if initial == "https://"
        )), "CMDS {commands:?}");
        runner.type_text("https://bag.example");
        assert_eq!(runner.app().server, "https://bag.example");
        assert!(runner.app().editing.is_none());
    }

    #[test]
    fn a_save_that_failed_is_drawn_as_an_error_with_retry_saving_on_it() {
        let mut context = kobo_sdk::AppRunner::new(ReadLater::default()).context();
        let mut app = reading_list(3);
        app.cache_dirty = true;
        app.cache_event(&mut context, Some(SnapshotEvent::Failed));
        let screen = app.queue_prefix().build();
        assert!(
            screen.nodes.iter().any(|node| matches!(
                node,
                kobo_sdk::Node::Banner { level: BannerLevel::Error, action: Some(action), .. }
                    if action.action == action_id("retry-save")
            )),
            "an unsaved write stays lost until the owner acts: {screen:?}"
        );
    }

    #[test]
    fn retry_saving_rides_on_the_banner_that_says_saving_failed() {
        let mut app = reading_list(3);
        app.notice = Some((BannerLevel::Error, CACHE_ERROR.into()));
        app.cache_dirty = true;
        let screen = app.queue_prefix().build();
        assert!(
            screen.nodes.iter().any(|node| matches!(
                node,
                kobo_sdk::Node::Banner { action: Some(action), .. }
                    if action.action == action_id("retry-save")
            )),
            "{screen:?}"
        );
        assert!(
            !screen
                .nodes
                .iter()
                .any(|node| matches!(node, kobo_sdk::Node::Button { .. })),
            "{screen:?}"
        );
    }

    #[test]
    fn every_saved_article_is_reachable_at_every_text_size() {
        for text_scale in kobo_ui::TextScale::STEPS {
            let metrics = kobo_sdk::DisplayMetrics {
                text_scale,
                ..CLARA_BW_METRICS
            };
            let context =
                kobo_sdk::AppRunner::with_metrics(ReadLater::default(), metrics).context();
            let mut app = reading_list(100);
            app.entries[0].title.push_str(
                " through the allotments and along the old stone bridge on a quiet autumn morning",
            );
            for trouble in [false, true] {
                app.notice = trouble.then(|| {
                    (
                        BannerLevel::Error,
                        "Articles could not be saved. Retry saving before closing.".into(),
                    )
                });
                app.cache_dirty = trouble;
                app.pending = if trouble {
                    vec![OutboxAction {
                        id: "1".into(),
                        kind: OutboxKind::Star,
                    }]
                } else {
                    Vec::new()
                };
                let rows = app.queue_rows(&context);
                let pages = app.queue_pages(&context, &rows);
                assert!(pages.len() > 1);
                let mut seen = Vec::new();
                for (page, shown) in pages.iter().enumerate() {
                    app.queue_page = page;
                    let screen = app.queue_screen(&context);
                    let diagnostics = screen.diagnostics(&metrics, &Chrome::measuring(true));
                    assert!(
                        diagnostics.issues.is_empty(),
                        "{text_scale:?}, page {page}, trouble {trouble}: {:?}",
                        diagnostics.issues
                    );
                    for &row in shown {
                        let index = rows[row].0;
                        let action = action_id(&format!("entry-{index}"));
                        let rect = diagnostics
                            .layout
                            .rect_of_action(action)
                            .expect("a listed article has a touch target");
                        assert_eq!(
                            diagnostics
                                .layout
                                .hit_test(rect.x + rect.width / 2, rect.y + rect.height / 2),
                            Some(action)
                        );
                        seen.push(index);
                    }
                }
                assert_eq!(seen, (0..100).collect::<Vec<_>>());
            }
        }
    }

    #[test]
    fn runtime_back_unwinds_editing_settings_and_articles_without_leaving_the_list() {
        let mut app = reading_list(30);
        let mut context = kobo_sdk::AppRunner::new(ReadLater::default()).context();
        let last_screen = |context: &Context| {
            context
                .commands()
                .iter()
                .rev()
                .find_map(|command| {
                    if let kobo_sdk::Command::SetScreen(screen) = command {
                        Some(screen.clone())
                    } else {
                        None
                    }
                })
                .unwrap()
        };
        app.on_action(&mut context, action_id("queue-next"));
        assert_eq!(app.queue_page, 1);
        app.on_action(&mut context, action_id("settings"));
        assert!(last_screen(&context).owns_back);
        app.on_action(&mut context, action_id("server"));
        assert!(last_screen(&context).owns_back);
        app.on_action(&mut context, ActionId::BACK);
        assert!(app.editing.is_none());
        assert_eq!(app.view, Some(View::Settings));
        app.on_action(&mut context, ActionId::BACK);
        assert_eq!(app.view, Some(View::Queue));
        assert!(!last_screen(&context).owns_back);
        assert_eq!(app.queue_page, 1);
        let rows = app.queue_rows(&context);
        let pages = app.queue_pages(&context, &rows);
        let opened = rows[pages[1][0]].0;
        app.on_action(&mut context, action_id(&format!("entry-{opened}")));
        assert_eq!(app.open, Some(app.entries[opened].id.clone()));
        assert!(last_screen(&context).owns_back);
        app.on_action(&mut context, ActionId::BACK);
        assert_eq!(app.view, Some(View::Queue));
        assert_eq!(app.queue_page, 1);
        assert!(!last_screen(&context).owns_back);
    }

    #[test]
    fn list_page_turns_clamp_after_filtering_and_never_skip_articles() {
        let mut app = reading_list(30);
        let mut context = kobo_sdk::AppRunner::new(ReadLater::default()).context();
        app.on_action(&mut context, action_id("queue-previous"));
        assert_eq!(app.queue_page, 0);
        let count = app.queue_pages(&context, &app.queue_rows(&context)).len();
        for _ in 0..count + 2 {
            app.on_action(&mut context, action_id("queue-next"));
        }
        assert_eq!(app.queue_page, count - 1);
        app.entries.truncate(1);
        app.on_action(&mut context, action_id("queue-previous"));
        assert_eq!(app.queue_page, 0);
        assert!(app.queue_screen(&context).page_turns.is_none());
        app.queue_page = 8;
        app.on_action(&mut context, action_id("starred"));
        assert_eq!(app.queue_page, 0);
        assert_eq!(app.tab, Tab::Starred);
    }

    #[test]
    fn long_articles_page_without_losing_text_and_resume_after_reflow() {
        use kobo_sdk::{AppRunner, Command};
        for scale in [kobo_ui::TextScale::Default, kobo_ui::TextScale::Largest] {
            let metrics = kobo_sdk::DisplayMetrics {
                text_scale: scale,
                ..CLARA_BW_METRICS
            };
            let mut context = AppRunner::with_metrics(ReadLater::default(), metrics).context();
            let article = (0..60).map(|n| format!("Paragraph {n}. Walking beside the river, we watched the light change on the water. A narrow path followed the bank beneath the trees.")).collect::<Vec<_>>().join("\n\n");
            let mut app = ReadLater {
                provider: Some(Provider::Wallabag),
                view: Some(View::Article),
                open: Some("7".into()),
                entries: vec![Entry {
                    id: "7".into(),
                    title: "Walking beside the river".into(),
                    site: "example.org".into(),
                    reading_time: 8,
                    content: article.clone(),
                    position: 0,
                    starred: false,
                    archived: false,
                    list: Tab::Unread,
                }],
                ..ReadLater::default()
            };
            let pages = context.paginate_reading(&article, true);
            assert!(pages.len() > 3);
            assert_eq!(
                pages
                    .iter()
                    .flatten()
                    .flat_map(|p| p.split_whitespace())
                    .collect::<Vec<_>>(),
                article.split_whitespace().collect::<Vec<_>>()
            );
            app.on_action(&mut context, action_id("next-page"));
            assert_eq!(app.entries[0].position, page_words(&pages[0]));
            let saved = cache::encode(&app.entries).unwrap();
            app.entries = cache::decode(&saved).unwrap();
            assert_eq!(article_page(&pages, app.entries[0].position), 1);
            app.show(&mut context);
            let screen = context
                .commands()
                .iter()
                .rev()
                .find_map(|c| match c {
                    Command::SetScreen(s) => Some(s),
                    _ => None,
                })
                .unwrap();
            assert!(screen
                .diagnostics(&metrics, &Chrome::measuring(true))
                .issues
                .is_empty());
            if scale == kobo_ui::TextScale::Default {
                capture_queue(&app, "article-page.png");
            }
            app.on_action(&mut context, action_id("previous-page"));
            assert_eq!(app.entries[0].position, 0);
            app.on_action(&mut context, action_id("previous-page"));
            assert_eq!(app.entries[0].position, 0);
            let changed = Context::default().paginate_reading(&article, true);
            let offset = page_words(&pages[0]);
            let target = article_page(&changed, offset);
            let start: usize = changed.iter().take(target).map(|p| page_words(p)).sum();
            assert!(start <= offset && start + page_words(&changed[target]) > offset);
        }
    }

    #[test]
    fn acknowledged_article_snapshot_restores_in_a_fresh_app() {
        use kobo_sdk::{Command, StoreRequest};
        let mut app = ReadLater {
            provider: Some(Provider::Wallabag),
            server: "https://bag.example".into(),
            ..ReadLater::default()
        };
        let mut context = Context::default();
        app.open_cache(&mut context);
        let key = app.snapshot.as_ref().unwrap().key.clone();
        app.on_load(
            &mut context,
            &key,
            StoreResult::Loaded {
                key: key.clone(),
                value: None,
            },
        );
        let _ = context.take_commands();
        app.entries = vec![Entry {
            id: "7".into(),
            title: "An article".into(),
            site: "example.org".into(),
            reading_time: 2,
            position: 0,
            content: "First paragraph.\n\nUse <section> literally.".into(),
            starred: false,
            archived: false,
            list: Tab::Unread,
        }];
        app.keep_articles(&mut context);
        let (name, bytes) = context
            .take_commands()
            .into_iter()
            .find_map(|command| match command {
                Command::Store(StoreRequest::ShelfWrite {
                    name,
                    bytes,
                    last: true,
                    ..
                }) => Some((name, bytes)),
                _ => None,
            })
            .unwrap();
        assert!(app.snapshot.as_ref().unwrap().bytes.is_none());
        app.on_shelf(
            &mut context,
            &name,
            StoreResult::ShelfWritten {
                name: name.clone(),
                size: u32::try_from(bytes.len()).unwrap(),
            },
        );
        let pointer = context
            .take_commands()
            .into_iter()
            .find_map(|command| match command {
                Command::Store(StoreRequest::Save { value, .. }) => Some(value),
                _ => None,
            })
            .unwrap();
        assert!(app.snapshot.as_ref().unwrap().bytes.is_none());
        app.on_save(&mut context, &key, StoreResult::Saved { key: key.clone() });
        assert!(app.snapshot.as_ref().unwrap().bytes.is_some());
        let mut reopened = ReadLater {
            provider: Some(Provider::Wallabag),
            server: app.server.clone(),
            ..ReadLater::default()
        };
        reopened.open_cache(&mut context);
        reopened.on_load(
            &mut context,
            &key,
            StoreResult::Loaded {
                key: key.clone(),
                value: Some(pointer),
            },
        );
        reopened.on_shelf(
            &mut context,
            &name,
            StoreResult::ShelfRead {
                name: name.clone(),
                offset: 0,
                size: u32::try_from(bytes.len()).unwrap(),
                bytes,
            },
        );
        assert_eq!(reopened.entries, app.entries);
        assert_eq!(reopened.entries_origin, Some(app.server.clone()));
        failed_save_preserves_snapshot(&mut app, &mut context);
    }

    #[test]
    fn session_loaded_after_config_still_opens_the_cache() {
        let mut app = ReadLater::default();
        let mut context = Context::default();
        app.on_load(
            &mut context,
            CONFIG,
            StoreResult::Loaded {
                key: CONFIG.into(),
                value: None,
            },
        );
        assert!(app.snapshot.is_none());
        let session = session::Session {
            server: "https://bag.example".into(),
            client_id: "id".into(),
            client_secret: "secret".into(),
            refresh_token: "refresh".into(),
        };
        app.on_load(
            &mut context,
            session::STORE_KEY,
            StoreResult::Loaded {
                key: session::STORE_KEY.into(),
                value: Some(session::encode(&session)),
            },
        );
        assert!(app.snapshot.is_some());
    }

    fn failed_save_preserves_snapshot(app: &mut ReadLater, context: &mut Context) {
        use kobo_sdk::{Command, StoreRequest};
        app.entries[0].content = "Changed article".into();
        app.keep_articles(context);
        let pending_name = context
            .take_commands()
            .into_iter()
            .find_map(|command| match command {
                Command::Store(StoreRequest::ShelfWrite { name, .. }) => Some(name),
                _ => None,
            })
            .unwrap();
        app.on_shelf(
            context,
            &pending_name,
            StoreResult::Denied(kobo_sdk::StoreError::TooFull),
        );
        assert!(app.snapshot.as_ref().unwrap().retryable());
        assert_ne!(
            cache::decode(app.snapshot.as_ref().unwrap().bytes.as_deref().unwrap()).unwrap(),
            app.entries
        );
        assert!(app
            .notice
            .as_ref()
            .map(|(_, text)| text.as_str())
            .unwrap()
            .contains("Retry saving"));
        capture_queue(app, "save-failed.png");
    }

    #[test]
    fn late_snapshot_fills_bodies_without_overwriting_fresh_metadata() {
        let saved = Entry {
            id: "7".into(),
            title: "Old title".into(),
            site: "example.org".into(),
            reading_time: 2,
            position: 0,
            content: "Saved full body".into(),
            starred: false,
            archived: false,
            list: Tab::Unread,
        };
        let mut app = ReadLater {
            provider: Some(Provider::Wallabag),
            server: "https://bag.example".into(),
            ..ReadLater::default()
        };
        let mut context = Context::default();
        app.open_cache(&mut context);
        app.snapshot.as_mut().unwrap().bytes = cache::encode(&[saved]);
        app.entries = vec![Entry {
            id: "7".into(),
            title: "New title".into(),
            site: "example.org".into(),
            reading_time: 3,
            position: 0,
            content: String::new(),
            starred: false,
            archived: false,
            list: Tab::Unread,
        }];
        app.cache_dirty = true;
        app.cache_event(&mut context, Some(SnapshotEvent::Loaded));
        assert_eq!(app.entries[0].title, "New title");
        assert_eq!(app.entries[0].reading_time, 3);
        assert_eq!(app.entries[0].content, "Saved full body");
    }

    #[test]
    fn refresh_keeps_fetched_bodies_and_rejects_invalid_lists() {
        let origin = "https://bag.example".to_owned();
        let mut app = ReadLater {
            provider: Some(Provider::Wallabag),
            server: origin.clone(),
            entries_origin: Some(origin.clone()),
            entries: vec![Entry {
                id: "7".into(),
                title: "Old title".into(),
                site: "example.org".into(),
                reading_time: 2,
                position: 0,
                content: "An original saved article body.".into(),
                starred: false,
                archived: false,
                list: Tab::Unread,
            }],
            ..ReadLater::default()
        };
        let metadata = br#"{"items":[{"id":7,"title":"Updated title"}]}"#;
        let mut context = Context::default();
        app.task = Some((TaskId(1), PendingTask::Queue(Tab::Unread)));
        app.task_origin = Some(origin.clone());
        app.on_task(
            &mut context,
            TaskId(1),
            TaskOutcome::Completed(metadata.to_vec()),
        );
        assert_eq!(app.entries[0].title, "Updated title");
        assert_eq!(app.entries[0].content, "An original saved article body.");
        app.task = Some((TaskId(2), PendingTask::Queue(Tab::Unread)));
        app.task_origin = Some(origin.clone());
        app.on_task(
            &mut context,
            TaskId(2),
            TaskOutcome::Completed(b"not JSON".to_vec()),
        );
        assert_eq!(app.entries[0].content, "An original saved article body.");
        assert!(app
            .notice
            .as_ref()
            .map(|(_, text)| text.as_str())
            .unwrap()
            .contains("unchanged"));
        capture_queue(&app, "refresh-failed.png");
        app.server = "https://another.example".into();
        app.task = Some((TaskId(3), PendingTask::Queue(Tab::Unread)));
        app.task_origin = Some(origin);
        app.on_task(
            &mut context,
            TaskId(3),
            TaskOutcome::Completed(br#"{"items":[]}"#.to_vec()),
        );
        assert_eq!(
            app.entries.len(),
            1,
            "late old-server reply replaced the list"
        );
        app.task = Some((TaskId(4), PendingTask::Queue(Tab::Unread)));
        app.task_origin = Some(app.server.clone());
        app.on_task(
            &mut context,
            TaskId(4),
            TaskOutcome::Completed(metadata.to_vec()),
        );
        assert!(
            app.entries[0].content.is_empty(),
            "old-server content crossed into a new library"
        );
    }

    #[test]
    fn refused_token_refreshes_once_and_replays() {
        let mut app = ReadLater {
            provider: Some(Provider::Wallabag),
            session: Some(session::Session {
                server: "https://bag.example".into(),
                client_id: "1_abc".into(),
                client_secret: "secret".into(),
                refresh_token: "ref".into(),
            }),
            ..ReadLater::default()
        };
        let mut context = Context::default();
        app.task = Some((TaskId(1), PendingTask::Queue(Tab::Unread)));
        app.task_origin = Some(app.server());
        app.on_task(
            &mut context,
            TaskId(1),
            TaskOutcome::Failed(TaskError::Unauthorized),
        );
        assert!(app.refreshing);
        assert_eq!(app.resume, Some(PendingTask::Queue(Tab::Unread)));
        let posted = context.commands().iter().any(|command| {
            matches!(
                command,
                kobo_sdk::Command::Spawn {
                    work: Task::Post { url, credential: None, body, .. },
                    ..
                }
                if url == "https://bag.example/oauth/v2/token" && body.contains("refresh_token=ref")
            )
        });
        assert!(posted, "an uncredentialed refresh was spawned");
        // A second refusal while refreshing must not spawn another.
        app.on_task(
            &mut context,
            TaskId(2),
            TaskOutcome::Failed(TaskError::Unauthorized),
        );
        assert_eq!(app.refresh_attempts, 1);
    }

    fn capture_queue(app: &ReadLater, name: &str) {
        let Ok(directory) = std::env::var("KOBO_QUALITY_CAPTURE_DIR") else {
            return;
        };
        kobo_text::install(CLARA_BW_METRICS).unwrap();
        let mut context = Context::default();
        app.show(&mut context);
        let screen = context
            .commands()
            .iter()
            .find_map(|command| match command {
                kobo_sdk::Command::SetScreen(screen) => Some(screen),
                _ => None,
            })
            .unwrap();
        let metrics = context.metrics();
        let mut surface = kobo_ui::Surface::new(
            usize::try_from(metrics.width).unwrap(),
            usize::try_from(metrics.height).unwrap(),
        );
        kobo_ui::render(screen, &mut surface, None);
        let png = kobo_image::encode_png_grey(
            u32::try_from(metrics.width).unwrap(),
            u32::try_from(metrics.height).unwrap(),
            &surface.pixels,
        )
        .unwrap();
        std::fs::create_dir_all(&directory).unwrap();
        std::fs::write(std::path::Path::new(&directory).join(name), png).unwrap();
    }

    /// The four screens the README shows, written when a capture directory is
    /// set and skipped otherwise, like every other quality capture.
    #[test]
    fn readme_screenshots() {
        capture_queue(&ReadLater::default(), "readlater-services.png");
        capture_queue(&wallabag_queue(), "readlater-queue.png");
        capture_queue(&readwise_later(), "readlater-later.png");
        capture_queue(&readwise_highlights(), "readlater-highlights.png");
    }

    fn capture_entry(id: &str, title: &str, site: &str, minutes: u64, list: Tab) -> Entry {
        Entry {
            id: id.to_owned(),
            title: title.to_owned(),
            site: site.to_owned(),
            reading_time: minutes,
            position: 0,
            content: String::new(),
            starred: list == Tab::Starred,
            archived: list == Tab::Archive,
            list,
        }
    }

    fn wallabag_queue() -> ReadLater {
        ReadLater {
            provider: Some(Provider::Wallabag),
            server: "https://bag.example".into(),
            depth: 50,
            entries: vec![
                capture_entry(
                    "41",
                    "The quiet economics of a village bakery",
                    "theparisreview.org",
                    14,
                    Tab::Unread,
                ),
                capture_entry(
                    "40",
                    "What the tide leaves behind",
                    "granta.com",
                    9,
                    Tab::Unread,
                ),
                capture_entry(
                    "39",
                    "A short history of the pencil",
                    "laphamsquarterly.org",
                    6,
                    Tab::Unread,
                ),
                capture_entry(
                    "38",
                    "Notes on walking in winter",
                    "thecleaverquarterly.com",
                    11,
                    Tab::Unread,
                ),
            ],
            ..ReadLater::default()
        }
    }

    fn readwise_later() -> ReadLater {
        ReadLater {
            provider: Some(Provider::Readwise),
            signed_in: true,
            depth: 50,
            tab: Tab::Later,
            entries: vec![
                capture_entry(
                    "01a1b2c3d4e56f708192a3b4c5d6e7f8",
                    "The case for reading slowly",
                    "The New Yorker",
                    17,
                    Tab::Later,
                ),
                capture_entry(
                    "01a1b2c3d4e56f708192a3b4c5d6e7f9",
                    "How maps lie, politely",
                    "Aeon",
                    12,
                    Tab::Later,
                ),
                capture_entry(
                    "01a1b2c3d4e56f708192a3b4c5d6e7fa",
                    "The last lighthouse keeper",
                    "The Atlantic",
                    21,
                    Tab::Later,
                ),
            ],
            ..ReadLater::default()
        }
    }

    fn readwise_highlights() -> ReadLater {
        ReadLater {
            provider: Some(Provider::Readwise),
            signed_in: true,
            view: Some(View::Highlights),
            highlights: vec![
                Highlight {
                    text: "A map is an argument about what matters, drawn quietly enough to look like a fact.".into(),
                    note: String::new(),
                    source: "How maps lie, politely".into(),
                    when: "2026-12-08".into(),
                },
                Highlight {
                    text: "The keeper's job was never the light. It was the walking up the stairs to check it.".into(),
                    note: "For Dad.".into(),
                    source: "The last lighthouse keeper".into(),
                    when: "2026-12-06".into(),
                },
                Highlight {
                    text: "Slowness is not a virtue in itself, but it is the only way to notice what a fast reading leaves out.".into(),
                    note: String::new(),
                    source: "The case for reading slowly".into(),
                    when: "2026-12-03".into(),
                },
            ],
            ..ReadLater::default()
        }
    }

    #[test]
    fn setup_and_queue_fit_the_clara_panel() {
        for app in [
            ReadLater::default(),
            ReadLater {
                provider: Some(Provider::Wallabag),
                server: "https://bag.example".into(),
                depth: 50,
                ..ReadLater::default()
            },
        ] {
            assert!(app.sync_rect().width >= CLARA_BW_METRICS.touch_target_minimum());
        }
    }
    #[test]
    fn before_connecting_the_reader_is_sent_to_the_guided_sign_in_and_can_check_again() {
        // The guide in the manifest and the screen name the same command, and
        // the screen's only control looks for the sign-in rather than taking
        // an address that cannot sign in by itself.
        let guide = include_str!("../cobalt-app.json");
        assert!(guide.contains("kobo connect readlater"), "{guide}");
        // Held either way, before a check and after one that found nothing:
        // the banner that check adds is the tallest thing on the screen, and
        // Check again moves onto it rather than being offered twice.
        for text_scale in kobo_ui::TextScale::STEPS {
            for orientation in [Orientation::Portrait, Orientation::Landscape] {
                let metrics = kobo_sdk::DisplayMetrics {
                    text_scale,
                    ..CLARA_BW_METRICS
                }
                .oriented(orientation);
                let runner = kobo_sdk::AppRunner::with_metrics(ReadLater::default(), metrics);
                for checked in [false, true] {
                    let app = ReadLater {
                        provider: Some(Provider::Wallabag),
                        notice: checked
                            .then(|| (BannerLevel::Attention, NO_SIGN_IN_YET.to_owned())),
                        ..ReadLater::default()
                    };
                    assert!(!app.ready());
                    let at = format!("{text_scale:?} {orientation:?} checked {checked}");
                    let screen = app.queue_screen(&runner.context());
                    let shown = format!("{screen:?}");
                    assert!(shown.contains("kobo connect readlater"), "{at}: {shown}");
                    assert!(shown.contains("a Wallabag API client"), "{at}: {shown}");
                    assert!(!shown.contains("Add address"), "{at}: {shown}");
                    let diagnostics = screen.diagnostics(&metrics, &Chrome::measuring(true));
                    assert!(
                        diagnostics.issues.is_empty(),
                        "{at}: {:?}",
                        diagnostics.issues
                    );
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
        // A fresh reader offers the services first; this one is on Wallabag.
        let mut runner = kobo_sdk::AppRunner::new(ReadLater {
            provider: Some(Provider::Wallabag),
            ..ReadLater::default()
        });
        runner.start();
        for key in [CONFIG, ACTIONS, session::STORE_KEY] {
            runner.store_result(StoreResult::Loaded {
                key: key.into(),
                value: None,
            });
        }
        let quiet = runner.store_result(StoreResult::Denied(kobo_sdk::StoreError::Missing));
        assert!(
            !format!("{quiet:?}").contains("No sign-in has arrived"),
            "a start that nobody asked about stays quiet"
        );
        let commands = runner.action(action_id("check-again"));
        assert!(commands.iter().any(|command| matches!(command,
            kobo_sdk::Command::Store(kobo_sdk::StoreRequest::ShelfRead { name, .. }) if name == session::SHELF_FILE)), "CHECK {commands:?}");
        let commands = runner.store_result(StoreResult::Denied(kobo_sdk::StoreError::Missing));
        assert!(
            format!("{commands:?}").contains("No sign-in has arrived"),
            "{commands:?}"
        );
    }

    #[test]
    fn an_offline_sync_over_the_list_offers_join_wifi_on_its_banner() {
        let mut app = reading_list(3);
        app.fail(TaskError::Offline);
        let drawn = format!("{:?}", app.queue_screen(&Context::default()));
        assert!(
            drawn.contains("label: \"Join Wi-Fi\""),
            "the banner has no control: {drawn}"
        );
    }

    #[test]
    fn the_number_of_articles_to_keep_survives_a_restart() {
        let mut app = reading_list(0);
        let mut context = kobo_sdk::AppRunner::new(ReadLater::default()).context();
        app.on_action(&mut context, action_id("depth-20"));
        let saved = context
            .commands()
            .iter()
            .find_map(|command| match command {
                kobo_sdk::Command::Store(kobo_sdk::StoreRequest::Save { key, value })
                    if key == CONFIG =>
                {
                    Some(value.clone())
                }
                _ => None,
            })
            .expect("the choice was not saved");
        let mut again = ReadLater::default();
        let mut context = kobo_sdk::AppRunner::new(ReadLater::default()).context();
        again.on_start(&mut context);
        again.on_store(
            &mut context,
            StoreResult::Loaded {
                key: CONFIG.to_owned(),
                value: Some(saved),
            },
        );
        assert_eq!(again.depth, 20);
        assert_eq!(again.server, "https://bag.example");
    }

    #[test]
    fn a_failure_names_its_cause_over_the_cached_list_instead_of_off_the_air() {
        let mut app = reading_list(3);
        app.server = "https://bag.example".into();
        for (error, said) in [
            (TaskError::NotFound, "nothing at that address"),
            (TaskError::Unreachable, "did not answer"),
            (TaskError::Offline, "Join Wi-Fi"),
        ] {
            let message = app.problem(error).message;
            assert!(message.contains(said), "{error:?}: {message}");
            assert!(!message.contains("Off the air"), "{message}");
        }
        assert!(app
            .problem(TaskError::Unauthorized)
            .message
            .contains("kobo connect readlater"));
    }

    #[test]
    fn article_screens_fit_the_clara_panel() {
        let with_body = ScreenBuilder::new("readlater")
            .top_bar("Read Later")
            .heading("Why the Borrow Checker Exists")
            .secondary("example.com")
            .text("ownership is not optional")
            .action_bar([
                ("archive", "Archive"),
                ("star", "Star"),
                ("delete", "Delete"),
            ])
            .build();
        let loading = ScreenBuilder::new("readlater")
            .top_bar("Read Later")
            .heading("Why the Borrow Checker Exists")
            .secondary("example.com")
            .text("Loading article…")
            .button("back", "Back")
            .build();
        for screen in [with_body, loading] {
            let layout = screen.layout_with(&CLARA_BW_METRICS, &Chrome::default());
            assert!(
                layout.nodes.iter().any(|node| !node.text_lines.is_empty()),
                "article screen must draw"
            );
        }
    }

    #[test]
    fn archive_is_queued_without_a_secret() {
        let mut app = ReadLater {
            provider: Some(Provider::Wallabag),
            entries: vec![Entry {
                id: "1".into(),
                title: "T".into(),
                site: "S".into(),
                reading_time: 1,
                position: 0,
                content: String::new(),
                starred: false,
                archived: false,
                list: Tab::Unread,
            }],
            open: Some("1".into()),
            ..ReadLater::default()
        };
        app.pending.push(OutboxAction {
            id: app.entries[0].id.clone(),
            kind: OutboxKind::Archive,
        });
        assert_eq!(
            app.pending,
            [OutboxAction {
                id: "1".into(),
                kind: OutboxKind::Archive
            }]
        );
        assert_eq!(OutboxAction::decode("a:1"), Some(app.pending[0].clone()));
        assert_eq!(OutboxAction::decode("1"), Some(app.pending[0].clone()));
        assert_eq!(
            OutboxAction::decode("s:9"),
            Some(OutboxAction {
                id: "9".into(),
                kind: OutboxKind::Star
            })
        );
        assert_eq!(OutboxAction::decode("x:1"), None);
    }
    impl ReadLater {
        fn sync_rect(&self) -> kobo_ui::Rect {
            let screen = if self.ready() {
                ScreenBuilder::new("test")
                    .top_bar("Read Later")
                    .splash(
                        Some(Glyph::Bookmark),
                        "No saved articles",
                        "Sync Wallabag to add some.",
                    )
                    .button("sync", "Sync")
                    .build()
            } else {
                ScreenBuilder::new("test")
                    .top_bar("Read Later")
                    .splash(
                        Some(Glyph::Bookmark),
                        "Connect Wallabag",
                        "On your computer run kobo secret set wallabag, then add the HTTPS address here.",
                    )
                    .primary_button("settings", "Add address")
                    .build()
            };
            screen
                .layout_with(&CLARA_BW_METRICS, &Chrome::default())
                .rect_of_action(action_id(if self.ready() { "sync" } else { "settings" }))
                .expect("primary action must be reachable")
        }
    }

    /// The value the app last saved under `key`.
    fn saved(context: &Context, key: &str) -> String {
        context
            .commands()
            .iter()
            .rev()
            .find_map(|command| match command {
                kobo_sdk::Command::Store(kobo_sdk::StoreRequest::Save { key: name, value })
                    if name == key =>
                {
                    Some(String::from_utf8_lossy(value).into_owned())
                }
                _ => None,
            })
            .expect("a saved value")
    }

    #[test]
    fn an_install_upgraded_from_the_single_service_release_keeps_its_copy() {
        // The address the released application saved its articles under. A
        // version that renamed it would leave those articles and their reading
        // positions behind on the reader.
        assert_eq!(
            reading_list(1).cache_key(),
            "readlater-v1:https://bag.example\nwallabag"
        );
        // Each service's copy is told apart by its own key, not by the prefix.
        let readwise = ReadLater {
            provider: Some(Provider::Readwise),
            ..ReadLater::default()
        };
        assert_eq!(readwise.cache_key(), "readlater-v1:\nreadwise");
    }

    #[test]
    fn the_stores_the_single_service_release_wrote_are_read_as_they_were() {
        // The server, the credential and the depth; and, before that, the
        // server alone.
        let mut app = ReadLater::default();
        app.read_config("https://bag.example\nwallabag\n20");
        assert_eq!(app.provider, Some(Provider::Wallabag));
        assert_eq!(app.server, "https://bag.example");
        assert_eq!(app.depth, 20);
        app.read_actions("a:7,s:9");
        assert_eq!(
            app.pending,
            [
                OutboxAction {
                    id: "7".into(),
                    kind: OutboxKind::Archive
                },
                OutboxAction {
                    id: "9".into(),
                    kind: OutboxKind::Star
                }
            ],
            "the changes the released application queued are still Wallabag's"
        );
        let mut older = ReadLater::default();
        older.read_config("https://old.example\nwallabag\n50");
        assert_eq!(older.provider, Some(Provider::Wallabag));
        assert_eq!(older.server, "https://old.example");
    }

    #[test]
    fn what_this_version_writes_is_what_it_reads_back() {
        let mut app = ReadLater {
            provider: Some(Provider::Readwise),
            depth: 50,
            ..ReadLater::default()
        };
        app.services[Provider::Wallabag.index()] = ServiceState {
            server: "https://bag.example".into(),
            pending: vec![OutboxAction {
                id: "7".into(),
                kind: OutboxKind::Archive,
            }],
        };
        app.services[Provider::Readeck.index()].server = "https://read.example".into();
        app.pending = vec![OutboxAction {
            id: "abc".into(),
            kind: OutboxKind::Archive,
        }];
        let mut context = Context::default();
        app.persist_config(&mut context);
        app.persist_actions(&mut context);
        let config = saved(&context, CONFIG);
        let actions = saved(&context, ACTIONS);
        let mut read_back = ReadLater::default();
        read_back.read_config(&config);
        read_back.read_actions(&actions);
        assert_eq!(read_back.provider, Some(Provider::Readwise));
        assert_eq!(read_back.depth, 50);
        assert_eq!(read_back.pending, app.pending);
        assert_eq!(
            read_back.services[Provider::Wallabag.index()],
            app.services[Provider::Wallabag.index()]
        );
        assert_eq!(
            read_back.services[Provider::Readeck.index()].server,
            "https://read.example"
        );
    }

    #[test]
    fn changing_service_keeps_what_the_last_one_was_left_with() {
        let mut app = ReadLater {
            provider: Some(Provider::Wallabag),
            server: "https://bag.example".into(),
            ..ReadLater::default()
        };
        app.pending = vec![OutboxAction {
            id: "7".into(),
            kind: OutboxKind::Archive,
        }];
        let mut context = Context::default();
        app.choose_provider(&mut context, Provider::Readeck);
        assert!(
            app.pending.is_empty(),
            "the service just chosen starts with nothing waiting"
        );
        assert_eq!(app.server, "", "and with no address of its own yet");
        app.server = "https://read.example".into();
        app.pending = vec![OutboxAction {
            id: "0123456789ABCDEFGH".into(),
            kind: OutboxKind::Star,
        }];
        app.choose_provider(&mut context, Provider::Wallabag);
        assert_eq!(
            app.pending,
            [OutboxAction {
                id: "7".into(),
                kind: OutboxKind::Archive
            }],
            "the change Wallabag never sent is still waiting for it"
        );
        assert_eq!(app.server, "https://bag.example");
        app.choose_provider(&mut context, Provider::Readeck);
        assert_eq!(
            app.pending,
            [OutboxAction {
                id: "0123456789ABCDEFGH".into(),
                kind: OutboxKind::Star
            }]
        );
        assert_eq!(app.server, "https://read.example");
    }

    #[test]
    fn a_readwise_article_opens_by_fetching_that_one_document() {
        let mut app = ReadLater {
            provider: Some(Provider::Readwise),
            signed_in: true,
            entries: vec![Entry {
                id: "01a1b2c3-d4e5-6f70-8192-a3b4c5d6e7f8".into(),
                title: "An essay".into(),
                site: "The New Yorker".into(),
                reading_time: 17,
                content: String::new(),
                position: 0,
                starred: false,
                archived: false,
                list: Tab::Later,
            }],
            ..ReadLater::default()
        };
        let mut context = Context::default();
        app.open_article(&mut context, 0);
        let requested = context.commands().iter().find_map(|command| match command {
            kobo_sdk::Command::Spawn { work, .. } => Some(work.clone()),
            _ => None,
        });
        let Some(kobo_sdk::Task::Fetch { url, .. }) = requested else {
            panic!("a fetch of the one document");
        };
        assert_eq!(
            url,
            "https://readwise.io/api/v3/list/?id=01a1b2c3-d4e5-6f70-8192-a3b4c5d6e7f8&withHtmlContent=true"
        );
    }
}

#[cfg(test)]
mod independent_review {
    use super::*;
    use kobo_sdk::{AppRunner, Command};
    use kobo_ui::{Chrome, DisplayMetrics, CLARA_BW_METRICS};

    fn fixture() -> ReadLater {
        ReadLater {
            provider: Some(Provider::Wallabag),
            server: "https://bag.example".into(),
            depth: 50,
            entries_origin: Some("https://bag.example".into()),
            entries: (0..30)
                .map(|i| Entry {
                    id: (i + 1).to_string(),
                    title: format!("Article {i}"),
                    site: "example.org".into(),
                    reading_time: 3,
                    position: 0,
                    content: if i == 0 {
                        String::new()
                    } else {
                        "Cached reading body.".into()
                    },
                    starred: false,
                    archived: false,
                    list: Tab::Unread,
                })
                .collect(),
            ..ReadLater::default()
        }
    }
    fn latest(commands: &[Command]) -> &kobo_sdk::Screen {
        commands
            .iter()
            .rev()
            .find_map(|c| {
                if let Command::SetScreen(s) = c {
                    Some(s)
                } else {
                    None
                }
            })
            .unwrap()
    }
    fn fetch(commands: &[Command]) -> TaskId {
        commands
            .iter()
            .find_map(|c| {
                if let Command::Spawn {
                    task,
                    work: Task::Fetch { .. },
                } = c
                {
                    Some(*task)
                } else {
                    None
                }
            })
            .unwrap()
    }

    #[test]
    fn review_back_during_load_stays_on_current_navigation() {
        for text_scale in kobo_ui::TextScale::STEPS {
            let metrics = DisplayMetrics {
                text_scale,
                ..CLARA_BW_METRICS
            };
            let mut runner = AppRunner::with_metrics(fixture(), metrics);
            let task = fetch(&runner.action(action_id("entry-0")));
            let back = runner.action(ActionId::BACK);
            assert_eq!(runner.app().view, Some(View::Queue));
            assert!(!latest(&back).owns_back);
            runner.action(action_id("queue-next"));
            let page = runner.app().queue_page;
            let commands = runner.task_outcome(
                task,
                TaskOutcome::Completed(
                    br#"{"id":1,"title":"Completed article","content":"<p>Fetched body.</p>"}"#
                        .to_vec(),
                ),
            );
            assert_eq!(runner.app().view, Some(View::Queue));
            assert_eq!(runner.app().queue_page, page);
            assert!(runner.app().entries[0].content.contains("Fetched body"));
            assert!(!latest(&commands).owns_back);
            assert!(!latest(&commands)
                .diagnostics(&metrics, &Chrome::measuring(true))
                .has_errors());
        }
    }

    #[test]
    fn review_back_during_token_refresh_does_not_reopen_article() {
        let mut app = fixture();
        app.session = Some(session::Session {
            server: "https://bag.example".into(),
            client_id: "id".into(),
            client_secret: "secret".into(),
            refresh_token: "refresh".into(),
        });
        let mut runner = AppRunner::new(app);
        let task = fetch(&runner.action(action_id("entry-0")));
        runner.task_outcome(task, TaskOutcome::Failed(TaskError::Unauthorized));
        let refresh = runner.app().task.as_ref().unwrap().0;
        assert_eq!(runner.app().resume, Some(PendingTask::Article("1".into())));
        runner.action(ActionId::BACK);
        runner.action(action_id("queue-next"));
        assert_eq!(runner.app().view, Some(View::Queue));
        runner.task_outcome(
            refresh,
            TaskOutcome::Completed(
                br#"{"access_token":"replacement","refresh_token":"rolled"}"#.to_vec(),
            ),
        );
        runner.device_result(DeviceResult::Done);
        assert_eq!(
            runner.app().view,
            Some(View::Queue),
            "late credential installation must not navigate back to a dismissed article"
        );
    }

    #[test]
    fn review_inflight_queue_response_keeps_new_tab_entries() {
        let mut app = fixture();
        app.entries[1].archived = true;
        app.entries[1].list = Tab::Archive;
        let mut runner = AppRunner::new(app);
        let task = fetch(&runner.action(action_id("sync")));
        runner.action(action_id("archive-tab"));
        assert_eq!(runner.app().tab, Tab::Archive);
        assert!(runner.app().entries.iter().any(|e| e.id == "2"));
        runner.task_outcome(
            task,
            TaskOutcome::Completed(
                br#"{"items":[{"id":1,"title":"Unread","is_archived":0}]}"#.to_vec(),
            ),
        );
        assert!(
            runner.app().entries.iter().any(|e| e.id == "2"),
            "old Unread response must not erase cached Archive entries"
        );
    }
    #[test]
    fn review_saved_ack_after_back_preserves_list_page_and_view() {
        let mut app = fixture();
        let mut context = AppRunner::new(ReadLater::default()).context();
        app.open_cache(&mut context);
        let key = app.snapshot.as_ref().unwrap().key.clone();
        app.on_load(
            &mut context,
            &key,
            StoreResult::Loaded {
                key: key.clone(),
                value: None,
            },
        );
        let _ = context.take_commands();
        app.on_action(&mut context, action_id("queue-next"));
        let page = app.queue_page;
        app.on_action(&mut context, action_id("entry-8"));
        app.on_action(&mut context, action_id("star"));
        let (name, bytes) = context
            .take_commands()
            .into_iter()
            .find_map(|c| {
                if let Command::Store(kobo_sdk::StoreRequest::ShelfWrite { name, bytes, .. }) = c {
                    Some((name, bytes))
                } else {
                    None
                }
            })
            .unwrap();
        assert!(app.snapshot.as_ref().unwrap().busy());
        app.on_action(&mut context, ActionId::BACK);
        assert_eq!(app.view, Some(View::Queue));
        app.on_shelf(
            &mut context,
            &name,
            StoreResult::ShelfWritten {
                name: name.clone(),
                size: u32::try_from(bytes.len()).unwrap(),
            },
        );
        app.on_save(&mut context, &key, StoreResult::Saved { key: key.clone() });
        assert_eq!(app.view, Some(View::Queue));
        assert_eq!(app.queue_page, page);
        assert!(app.entries[8].starred);
        assert!(!latest(context.commands()).owns_back);
    }

    #[test]
    fn review_all_rows_open_and_return_via_actual_callbacks() {
        for text_scale in kobo_ui::TextScale::STEPS {
            let metrics = DisplayMetrics {
                text_scale,
                ..CLARA_BW_METRICS
            };
            let mut app = fixture();
            app.entries[0].content = "Cached body.".into();
            let mut runner = AppRunner::with_metrics(app, metrics);
            let mut visited = Vec::new();
            let page_count = runner
                .app()
                .queue_pages(
                    &runner.context(),
                    &runner.app().queue_rows(&runner.context()),
                )
                .len();
            for page in 0..page_count {
                assert_eq!(runner.app().queue_page, page);
                let rows = runner.app().queue_rows(&runner.context());
                let pages = runner.app().queue_pages(&runner.context(), &rows);
                let indices = pages[page].iter().map(|&r| rows[r].0).collect::<Vec<_>>();
                for index in indices {
                    let screen = runner.app().queue_screen(&runner.context());
                    let layout = screen.layout_with(&metrics, &Chrome::measuring(true));
                    let rect = layout
                        .rect_of_action(action_id(&format!("entry-{index}")))
                        .unwrap();
                    let action = layout
                        .hit_test(rect.x + rect.width / 2, rect.y + rect.height / 2)
                        .unwrap();
                    let opened = runner.action(action);
                    assert_eq!(
                        runner.app().open,
                        Some(runner.app().entries[index].id.clone())
                    );
                    assert_eq!(runner.app().view, Some(View::Article));
                    assert!(latest(&opened).owns_back);
                    runner.action(ActionId::BACK);
                    assert_eq!(runner.app().view, Some(View::Queue));
                    assert_eq!(runner.app().queue_page, page);
                    visited.push(index);
                }
                runner.action(action_id("queue-next"));
            }
            assert_eq!(visited, (0..30).collect::<Vec<_>>());
        }
    }

    #[test]
    fn credential_ack_and_article_completion_preserve_newer_navigation() {
        for dismiss_after_token in [false, true] {
            for destination in ["queue", "settings", "article"] {
                let mut app = fixture();
                app.session = Some(session::Session {
                    server: app.server.clone(),
                    client_id: "id".into(),
                    client_secret: "synthetic".into(),
                    refresh_token: "synthetic".into(),
                });
                let mut runner = AppRunner::new(app);
                let task = fetch(&runner.action(action_id("entry-0")));
                runner.task_outcome(task, TaskOutcome::Failed(TaskError::Unauthorized));
                let refresh = runner.app().task.as_ref().unwrap().0;
                let token =
                    || TaskOutcome::Completed(br#"{"access_token":"replacement"}"#.to_vec());
                if dismiss_after_token {
                    runner.task_outcome(refresh, token());
                }
                runner.action(ActionId::BACK);
                runner.action(action_id("queue-next"));
                let page = runner.app().queue_page;
                match destination {
                    "settings" => {
                        runner.action(action_id("settings"));
                    }
                    "article" => {
                        runner.action(action_id("entry-8"));
                    }
                    _ => {}
                }
                let navigation = (runner.app().view, runner.app().open.clone());
                if !dismiss_after_token {
                    runner.task_outcome(refresh, token());
                }
                let commands = runner.device_result(DeviceResult::Done);
                let retried = fetch(&commands);
                assert_eq!(
                    runner.app().notice.as_ref().map(|(_, text)| text.as_str()),
                    Some("Wallabag sign-in renewed.")
                );
                assert_eq!((runner.app().view, runner.app().open.clone()), navigation);
                assert_eq!(runner.app().queue_page, page);
                let mut context = runner.context();
                runner.app().show(&mut context);
                assert_eq!(latest(context.commands()).owns_back, destination != "queue");
                runner.task_outcome(retried, TaskOutcome::Completed(
                    br#"{"id":1,"title":"Finished in the background","content":"<p>Fetched body.</p>"}"#.to_vec(),
                ));
                assert_eq!((runner.app().view, runner.app().open.clone()), navigation);
                assert_eq!(runner.app().queue_page, page);
                assert!(runner.app().entries[0].content.contains("Fetched body"));
                let mut context = runner.context();
                runner.app().show(&mut context);
                assert_eq!(latest(context.commands()).owns_back, destination != "queue");
                // Repeated navigation after the late callback still returns
                // to the saved queue page rather than the resumed request.
                for _ in 0..3 {
                    runner.action(action_id("entry-8"));
                    runner.action(ActionId::BACK);
                    assert_eq!(runner.app().view, Some(View::Queue));
                    assert_eq!(runner.app().queue_page, page);
                }
            }
        }
    }

    #[test]
    fn queue_retry_keeps_requested_tab_and_preserves_other_tabs_on_disk() {
        for requested in [Tab::Unread, Tab::Starred, Tab::Archive] {
            for current in [Tab::Unread, Tab::Starred, Tab::Archive] {
                for renew in [false, true] {
                    let mut app = fixture();
                    app.entries.truncate(3);
                    app.entries[1].starred = true;
                    app.entries[2].archived = true;
                    let expected = app
                        .entries
                        .iter()
                        .filter(|entry| entry.list != requested)
                        .cloned()
                        .collect::<Vec<_>>();
                    app.tab = requested;
                    app.session = Some(session::Session {
                        server: app.server.clone(),
                        client_id: "id".into(),
                        client_secret: "synthetic".into(),
                        refresh_token: "synthetic".into(),
                    });
                    let mut context = AppRunner::new(ReadLater::default()).context();
                    app.open_cache(&mut context);
                    let key = app.snapshot.as_ref().unwrap().key.clone();
                    app.on_load(
                        &mut context,
                        &key,
                        StoreResult::Loaded {
                            key: key.clone(),
                            value: None,
                        },
                    );
                    let mut runner = AppRunner::new(app);
                    let mut task = fetch(&runner.action(action_id("sync")));
                    if renew {
                        runner.task_outcome(task, TaskOutcome::Failed(TaskError::Unauthorized));
                    }
                    runner.action(action_id(current.action()));
                    if renew {
                        let refresh = runner.app().task.as_ref().unwrap().0;
                        runner.task_outcome(
                            refresh,
                            TaskOutcome::Completed(br#"{"access_token":"replacement"}"#.to_vec()),
                        );
                        let commands = runner.device_result(DeviceResult::Done);
                        task = fetch(&commands);
                        let expected_url =
                            wallabag::queue_url("https://bag.example", 50, requested);
                        assert!(commands.iter().any(|command| matches!(command,
                            Command::Spawn {work: Task::Fetch {url, ..}, ..} if url == &expected_url)));
                    }
                    assert_eq!(
                        runner.app().task.as_ref().unwrap().1,
                        PendingTask::Queue(requested)
                    );
                    let commands = runner
                        .task_outcome(task, TaskOutcome::Completed(br#"{"items":[]}"#.to_vec()));
                    assert_eq!(runner.app().tab, current);
                    assert_eq!(runner.app().entries, expected);
                    let (name, bytes) = commands
                        .into_iter()
                        .find_map(|command| match command {
                            Command::Store(kobo_sdk::StoreRequest::ShelfWrite {
                                name,
                                bytes,
                                ..
                            }) => Some((name, bytes)),
                            _ => None,
                        })
                        .unwrap();
                    assert_eq!(cache::decode(&bytes).unwrap(), expected);
                    // Acknowledging the snapshot keeps the same tab and data.
                    let app = runner.app_mut();
                    app.on_shelf(
                        &mut context,
                        &name,
                        StoreResult::ShelfWritten {
                            name: name.clone(),
                            size: bytes.len().try_into().unwrap(),
                        },
                    );
                    app.on_save(&mut context, &key, StoreResult::Saved { key: key.clone() });
                    assert_eq!(app.tab, current);
                    assert_eq!(
                        cache::decode(app.snapshot.as_ref().unwrap().bytes.as_deref().unwrap())
                            .unwrap(),
                        expected
                    );
                }
            }
        }
    }

    #[test]
    fn article_retry_uses_identity_after_cached_entries_reorder() {
        let mut app = fixture();
        app.session = Some(session::Session {
            server: app.server.clone(),
            client_id: "id".into(),
            client_secret: "synthetic".into(),
            refresh_token: "synthetic".into(),
        });
        let mut runner = AppRunner::new(app);
        let task = fetch(&runner.action(action_id("entry-0")));
        runner.task_outcome(task, TaskOutcome::Failed(TaskError::Unauthorized));
        let refresh = runner.app().task.as_ref().unwrap().0;
        runner.action(ActionId::BACK);
        // A cache reload may move entries while a request is still pending.
        runner.app_mut().entries.rotate_left(1);
        runner.task_outcome(
            refresh,
            TaskOutcome::Completed(br#"{"access_token":"replacement"}"#.to_vec()),
        );
        let commands = runner.device_result(DeviceResult::Done);
        let retried = fetch(&commands);
        assert_eq!(
            runner.app().task.as_ref().unwrap().1,
            PendingTask::Article("1".into())
        );
        assert!(commands.iter().any(|command| matches!(command,
            Command::Spawn {work: Task::Fetch {url, ..}, ..} if url.ends_with("/entries/1.json"))));
        runner.task_outcome(
            retried,
            TaskOutcome::Completed(
                br#"{"id":1,"title":"Fetched by id","content":"<p>Correct body.</p>"}"#.to_vec(),
            ),
        );
        assert_eq!(runner.app().view, Some(View::Queue));
        assert_eq!(runner.app().entries[0].id, "2");
        assert_eq!(runner.app().entries[0].content, "Cached reading body.");
        assert!(runner
            .app()
            .entries
            .last()
            .unwrap()
            .content
            .contains("Correct body"));
    }

    #[test]
    fn newer_uncached_article_waits_for_the_inflight_renewal() {
        for initial in ["entry-0", "sync"] {
            for open_after_token in [false, true] {
                let mut app = fixture();
                app.entries[1].content.clear();
                app.session = Some(session::Session {
                    server: app.server.clone(),
                    client_id: "id".into(),
                    client_secret: "synthetic".into(),
                    refresh_token: "synthetic".into(),
                });
                let mut runner = AppRunner::new(app);
                let task = fetch(&runner.action(action_id(initial)));
                runner.task_outcome(task, TaskOutcome::Failed(TaskError::Unauthorized));
                let refresh = runner.app().task.as_ref().unwrap().0;
                let token =
                    || TaskOutcome::Completed(br#"{"access_token":"replacement"}"#.to_vec());
                if open_after_token {
                    runner.task_outcome(refresh, token());
                    assert!(runner.app().task.is_none());
                }
                runner.action(ActionId::BACK);
                // Repeated Sync cannot race an unacknowledged installation.
                runner.action(action_id("sync"));
                runner.action(action_id("sync"));
                runner.action(action_id("entry-1"));
                assert_eq!(runner.app().resume, Some(PendingTask::Article("2".into())));
                let mut context = runner.context();
                runner.app().show(&mut context);
                assert!(latest(context.commands())
                    .layout_with(&CLARA_BW_METRICS, &Chrome::measuring(true))
                    .rect_of_action(action_id("archive")).is_none(),
                    "a request awaiting credentials must remain loading, not show extraction failure");
                if !open_after_token {
                    assert_eq!(
                        runner.app().task.as_ref().unwrap(),
                        &(refresh, PendingTask::Refresh)
                    );
                    runner.task_outcome(refresh, token());
                }
                assert_eq!(runner.outstanding_requests(), 1);
                let commands = runner.device_result(DeviceResult::Done);
                let retried = fetch(&commands);
                assert_eq!(
                    runner.app().task.as_ref().unwrap().1,
                    PendingTask::Article("2".into())
                );
                assert_eq!(runner.app().open, Some("2".to_string()));
                assert_eq!(runner.app().view, Some(View::Article));
                runner.task_outcome(
                    retried,
                    TaskOutcome::Completed(
                        br#"{"id":2,"title":"Newer choice","content":"<p>Newer body.</p>"}"#
                            .to_vec(),
                    ),
                );
                assert!(runner.app().entries[1].content.contains("Newer body"));
                assert_eq!(runner.app().open, Some("2".to_string()));
                assert!(!runner.app().refreshing);
            }
        }
    }

    #[test]
    fn failed_renewal_releases_the_busy_guard_without_replaying_navigation() {
        for outcome in [
            TaskOutcome::Cancelled,
            TaskOutcome::Failed(TaskError::Unauthorized),
            TaskOutcome::Completed(b"invalid token reply".to_vec()),
        ] {
            let mut app = fixture();
            app.session = Some(session::Session {
                server: app.server.clone(),
                client_id: "id".into(),
                client_secret: "synthetic".into(),
                refresh_token: "synthetic".into(),
            });
            let mut runner = AppRunner::new(app);
            let task = fetch(&runner.action(action_id("entry-0")));
            runner.task_outcome(task, TaskOutcome::Failed(TaskError::Unauthorized));
            let refresh = runner.app().task.as_ref().unwrap().0;
            runner.action(ActionId::BACK);
            runner.task_outcome(refresh, outcome);
            assert!(!runner.app().refreshing);
            assert!(runner.app().resume.is_none());
            assert_eq!(runner.app().view, Some(View::Queue));
            // A later explicit retry is still possible after the terminal error.
            fetch(&runner.action(action_id("sync")));
        }
    }
}

#[cfg(test)]
mod identity_regression_tests {
    use super::*;
    use kobo_sdk::{AppRunner, Command};
    #[test]
    fn refreshed_queue_never_retargets_open_article_actions() {
        for action in ["archive", "star"] {
            let app = ReadLater {
                provider: Some(Provider::Wallabag),
                server: "https://bag.example".into(),
                entries_origin: Some("https://bag.example".into()),
                entries: (1..=3)
                    .map(|id| Entry {
                        id: id.to_string(),
                        title: format!("Article {id}"),
                        site: "example.org".into(),
                        reading_time: 1,
                        position: 0,
                        content: format!("Body {id}"),
                        starred: false,
                        archived: false,
                        list: Tab::Unread,
                    })
                    .collect(),
                ..ReadLater::default()
            };
            let mut runner = AppRunner::new(app);
            let commands = runner.action(action_id("sync"));
            let task = commands
                .iter()
                .find_map(|c| {
                    if let Command::Spawn { task, .. } = c {
                        Some(*task)
                    } else {
                        None
                    }
                })
                .unwrap();
            runner.action(action_id("entry-1"));
            runner.task_outcome(
                task,
                TaskOutcome::Completed(
                    br#"{"items":[{"id":2,"title":"Article 2"},{"id":3,"title":"Article 3"}]}"#
                        .to_vec(),
                ),
            );
            runner.action(action_id(action));
            assert_eq!(runner.app().pending.last().unwrap().id, "2");
        }
    }

    #[test]
    fn removed_selection_and_replaced_cache_never_target_another_article() {
        for selected_survives in [false, true] {
            for from_cache in [false, true] {
                let mut app = ReadLater {
                    provider: Some(Provider::Wallabag),
                    server: "https://bag.example".into(),
                    entries_origin: Some("https://bag.example".into()),
                    open: Some("2".into()),
                    view: Some(View::Article),
                    ..ReadLater::default()
                };
                let _runner = AppRunner::new(ReadLater::default());
                let mut context = Context::default();
                let entries: Vec<_> = (1..=3)
                    .map(|id| Entry {
                        id: id.to_string(),
                        title: format!("Article {id}"),
                        site: "example.org".into(),
                        reading_time: 1,
                        position: 0,
                        content: format!("Body {id}"),
                        starred: false,
                        archived: false,
                        list: Tab::Unread,
                    })
                    .collect();
                app.entries = entries.clone();
                let replacement: Vec<_> = entries
                    .into_iter()
                    .rev()
                    .filter(|entry| entry.id != if selected_survives { "1" } else { "2" })
                    .collect();
                if from_cache {
                    app.open_cache(&mut context);
                    app.snapshot.as_mut().unwrap().bytes = cache::encode(&replacement);
                    app.cache_event(&mut context, Some(SnapshotEvent::Loaded));
                } else {
                    let bytes = if selected_survives {
                        br#"{"items":[{"id":3,"title":"Three"},{"id":2,"title":"Two"}]}"#.as_slice()
                    } else {
                        br#"{"items":[{"id":3,"title":"Three"},{"id":1,"title":"One"}]}"#.as_slice()
                    };
                    app.queue_completed(&mut context, "https://bag.example", Tab::Unread, bytes);
                }
                assert_eq!(app.open, selected_survives.then_some("2".to_string()));
                if !selected_survives {
                    assert_eq!(app.view, Some(View::Queue));
                }
                app.star_open(&mut context);
                app.archive_open(&mut context);
                assert_eq!(app.pending.len(), if selected_survives { 2 } else { 0 });
                assert!(app.pending.iter().all(|action| action.id == "2"));
            }
        }
    }
}
