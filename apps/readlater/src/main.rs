mod cache;
mod entry;
mod linkwarden;
mod provider;
mod readwise;
mod readeck;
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
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum PendingTask {
    /// The response is authoritative only for the tab that was requested.
    Queue(Tab),
    /// Stable entry identity; replaying a fetch never carries navigation.
    Article(usize),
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
        let (tag, id) = token.split_once(':')?;
        if id.is_empty() {
            return None;
        }
        Some(Self {
            id: id.to_owned(),
            kind: OutboxKind::decode(tag)?,
        })
    }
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
    /// The address typed for an owner-hosted service.
    server: String,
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
    open: Option<usize>,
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

impl ReadLater {
    /// The service this queue reads, once one has been chosen.
    fn provider(&self) -> Provider {
        self.provider.unwrap_or_default()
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
        let (page, _) = provider.key_page()?;
        let address = if page.starts_with('/') {
            format!("{}{page}", self.server.trim_end_matches('/'))
        } else {
            page.to_owned()
        };
        (!address.is_empty() && address.len() <= kobo_sdk::MAX_CODE_BYTES).then_some(address)
    }

    fn open_cache(&mut self, context: &mut Context) {
        if !self.ready() {
            return;
        }
        let snapshot = Snapshot::new(&format!(
            "readlater-v3:{}\n{}",
            self.server(),
            self.provider().credential()
        ))
        .at_most(cache::LIMIT);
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
            Provider::Wallabag => self.session.is_some(),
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
        if self.provider.is_none() || self.view == Some(View::Services) {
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
                    .code(
                        page,
                        "Open this page on a phone to make the account key.",
                    )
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
                let entry = self.open.and_then(|index| self.entries.get(index));
                let loading = entry.is_some_and(|entry| {
                    matches!(self.task, Some((_, PendingTask::Article(index))) if index == self.open.unwrap_or_default())
                        || (self.refreshing && self.resume == self.open.map(PendingTask::Article))
                });
                match entry {
                    Some(e) if !e.content.is_empty() => self.article_screen(context, e),
                    Some(e) if loading => ScreenBuilder::new("readlater").top_bar("Read Later").heading(&e.title).secondary(&e.site).activity("Loading article", None).build(),
                    Some(e) => ScreenBuilder::new("readlater").top_bar("Read Later").heading(&e.title).text(format!("{} couldn't extract this one. Open the original URL in {}.", self.provider().name(), self.provider().name())).bottom_action("archive", "Archive").build(),
                    None => ScreenBuilder::new("readlater").top_bar("Read Later").splash(Some(Glyph::Bookmark), "Choose an article", "Open one from your reading list.").build(),
                }
            }
            View::Settings => self.settings_screen(),
        };
        let owned = !matches!(self.view.unwrap_or(View::Queue), View::Queue);
        context.set_screen(screen.with_own_back(owned));
    }

    /// The services this application can read, offered as one choice.
    fn services_screen(&self, _context: &Context) -> kobo_sdk::Screen {
        let chosen = self.provider;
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
                page.button("account", "Add account key").secondary(provider.token_guidance())
            };
        }
        page.choose(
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
        })
        .button("services", "Change service")
        .build()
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
            .command("kobo connect readlater");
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
                    format!("Sign in to {}.", provider.name()),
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
                        Tab::Unread => "Nothing to read",
                        Tab::Later => "Nothing saved for later",
                        Tab::Starred => "Nothing starred",
                        Tab::Archive => "Nothing archived",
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
    fn settings_screen_with(&self, why: String, guidance: &str) -> kobo_sdk::Screen {
        let provider = self.provider();
        let mut page = ScreenBuilder::new("readlater")
            .top_bar("Read Later")
            .splash(Some(Glyph::Bookmark), format!("Connect {}", provider.name()), &why);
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
        let mut page = ScreenBuilder::new("readlater")
            .top_bar("Read Later")
            .top_bar_action("sync", "Sync")
            .top_bar_glyph("settings", "Settings", Glyph::Settings);
        if provider.has_highlights() {
            page = page.top_bar_action("highlights", "Highlights");
        }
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
            credential: Some(Credential::bearer(provider.credential())),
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
        let provider = self.provider();
        let Some(entry) = self.open_entry_mut() else {
            return;
        };
        entry.starred = !entry.starred;
        entry.list = if entry.starred {
            Tab::Starred
        } else if provider == Provider::Readwise {
            Tab::Later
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
        let fetched = !entry.content.is_empty() || !self.provider().fetches_article();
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
        if !entry.content.is_empty() || !self.ready() || !provider.fetches_article() {
            return;
        }
        let Some(url) = provider.article_url(&self.server(), entry_id) else {
            return;
        };
        if let Some(id) = context.spawn_retrying(Task::Fetch {
            url,
            offset: 0,
            max_bytes: provider::MAX_REPLY,
            credential: Some(Credential::bearer(provider.credential())),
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
            credential: Some(Credential::bearer(provider.credential())),
            headers: Vec::new(),
        }) {
            self.task = Some((id, PendingTask::Highlights));
            self.task_origin = Some(self.server());
        }
    }

    /// The highlights Readwise reports, one row each: the words, then where
    /// and when they were made.
    fn highlights_screen(&self, context: &Context) -> kobo_sdk::Screen {
        let mut page = ScreenBuilder::new("readlater")
            .top_bar("Highlights")
            .top_bar_action("refresh-highlights", "Refresh");
        if let Some((level, note)) = &self.notice {
            page = page.banner(*level, note);
        }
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
                    format!("{} · {} · {}", highlight.source, highlight.when, highlight.note)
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
        let pages = context.paginate_rows_under(
            &borrowed,
            false,
            kobo_sdk::Position::AtTheFoot,
            &page.build(),
        );
        let current = self.highlights_page.min(pages.len().saturating_sub(1));
        let mut page = page.rows(pages.get(current).into_iter().flatten().map(|&row| {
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

    fn persist_actions(&self, context: &mut Context) {
        context.store().save(
            ACTIONS,
            self.pending
                .iter()
                .map(OutboxAction::encode)
                .collect::<Vec<_>>()
                .join(","),
        );
    }

    fn persist_config(&self, context: &mut Context) {
        context.store().save(
            CONFIG,
            format!(
                "{}\n{}\n{}",
                self.provider().key(),
                self.server,
                self.depth
            ),
        );
    }

    /// Takes the service the owner chose, and starts its sign-in.
    fn choose_provider(&mut self, context: &mut Context, provider: Provider) {
        if self.provider == Some(provider) && self.view != Some(View::Services) {
            self.view = Some(View::Queue);
            self.show(context);
            return;
        }
        self.provider = Some(provider);
        self.tab = Tab::Unread;
        self.queue_page = 0;
        self.open = None;
        self.view = Some(View::Queue);
        self.entries.clear();
        self.entries_origin = None;
        self.pending.clear();
        self.persist_actions(context);
        self.notice = None;
        self.signed_in = false;
        self.session = None;
        if provider.needs_server() && !self.server.starts_with("https://") {
            self.server = String::new();
        }
        self.persist_config(context);
        self.open_cache(context);
        if provider == Provider::Wallabag {
            Self::look_for_session(context);
        } else {
            self.check_key(context);
        }
        self.show(context);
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
                        context
                            .secrets()
                            .set_server(Provider::Wallabag.credential(), &server, access);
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
                    let text = String::from_utf8_lossy(value);
                    let mut lines = text.lines();
                    let first = lines.next().unwrap_or_default();
                    // The first line used to be the server alone; a line that
                    // names a service is the shape this version writes.
                    if let Some(provider) = Provider::parse(first) {
                        self.provider = Some(provider);
                        self.server = lines.next().unwrap_or_default().to_owned();
                    } else {
                        self.server = first.to_owned();
                        if !self.server.is_empty() {
                            self.provider = Some(Provider::Wallabag);
                        }
                        // The old second line named a credential; the
                        // service's own key is the only one used now.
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
                self.pending = value
                    .as_ref()
                    .map(|v| {
                        String::from_utf8_lossy(v)
                            .split(',')
                            .filter(|token| !token.is_empty())
                            .filter_map(OutboxAction::decode)
                            .collect()
                    })
                    .unwrap_or_default();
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
            if let Some((page, caption)) = provider.key_page() {
                account = account.with_key_page(page, caption);
            }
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
        } else if let Some(tab) = [
            Tab::Unread,
            Tab::Later,
            Tab::Starred,
            Tab::Archive,
        ]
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

    fn on_task(&mut self, context: &mut Context, task: TaskId, outcome: TaskOutcome) {
        let Some((id, kind)) = self.task else {
            return;
        };
        if id != task {
            return;
        }
        self.task = None;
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
                        if let Some(slot) =
                            self.entries.iter_mut().find(|slot| slot.id == entry_id)
                        {
                            if slot.id == entry.id {
                                let position = slot.position;
                                let (starred, archived, list) = (slot.starred, slot.archived, slot.list);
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
            if self.notice.as_ref().is_some_and(|(_, note)| note == NO_KEY_YET) {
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
