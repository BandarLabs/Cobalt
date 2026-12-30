//! Linkwarden on the public Cobalt SDK: server-bound token, recent links and readable-copy reader.
//! An independent client of the Linkwarden REST API; it uses no Linkwarden code or artwork.
use kobo_bookview::{BookView, Step};
use kobo_json::Value;
use kobo_read::{Memory, Outcome};
use kobo_sdk::credentials::{CredentialEvent, CredentialSetup};
use kobo_sdk::failure::{Problem, Service};
use kobo_sdk::keyboard::{TextEntry, Typing};
use kobo_sdk::{
    action_id, ActionId, BannerLevel, Context, Credential, DeviceRequest, DeviceResult, FieldKind,
    Glyph, KoboApp, Position, RowLead, Screen, ScreenBuilder, StoreResult, Task, TaskId,
    TaskOutcome,
};
use kobo_ui::TextScale;
use std::fmt::Write as _;
use std::process::ExitCode;

const SERVER: &str = "server";
const SCALE: &str = "reading.scale";
/// The fix for every account problem, said where the owner will read it.
const ACCOUNT_FIX: &str = "Run kobo connect linkwarden on your computer.";
/// The largest article kept for reading offline. A store value holds at most
/// 256 KiB; an article past this is read online only rather than cut short.
const KEEP_LIMIT: usize = 240 * 1024;
/// Newest links first. The server decides the page size (50 by default).
const LIST_PATH: &str = "/api/v1/search?sort=0";
/// The most links one reply may hold.
const MAX_BATCH: usize = 100;
/// The connect flow, named on each of its screens: the server address, the
/// API token kept by the runtime, and the first request that checks both.
/// The middle step is named for the field the runtime draws on it, which
/// says "Account key", so the step line and the field agree.
const STEPS: [&str; 3] = ["Address", "Key", "Check"];
/// What the account key is for Linkwarden, said under the field because the
/// reader has no browser to look it up in.
const TOKEN_GUIDANCE: &str =
    "Your Linkwarden access token. Make one on your server under Settings, Access Tokens.";
/// What a kept article's value starts with: the exact server and article it
/// came from, so two articles whose short keys collide never open as each
/// other.
const KEPT_HEADER: &str = "linkwarden-kept-v1";
/// Said in the reader when the article could not be kept for later.
const NOT_KEPT: &str =
    "This article could not be kept on the reader, so it needs Wi-Fi to open again.";
/// Said over a kept inbox while a refresh is under way.
const REFRESHING: &str = "Checking Linkwarden for new articles.";
/// Where a Linkwarden server makes API tokens, under the owner's own address.
const TOKEN_PAGE: &str = "/settings/access-tokens";
/// What a check of the store says when the computer has not written a server.
/// Checking again is the answer, so the banner that says it carries that
/// action.
const NO_SERVER_YET: &str = "No server has arrived from the computer yet.";

/// What the last check for a server written from the computer found.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum ServerCheck {
    /// No check yet, or a fresh one under way.
    Unchecked,
    /// A check found no server; the banner says so and carries Check again.
    FoundNothing,
}

/// How much the first connect step says around its field, from the most to
/// the least; each shape leaves out one more thing than the one before.
/// Held sideways at the larger text sizes the sentence, then the field's
/// hint, then the step line give way, so the command, Check again, the field
/// and Use saved token stay on the panel. A refused address keeps its reason
/// under the field in every shape.
#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
enum ServerShape {
    Full,
    WithoutSentence,
    WithoutHint,
    WithoutSteps,
}

/// The token flow. `connecting` puts it in its place among [`STEPS`]; signing
/// in again from the inbox is the token alone, so it carries none.
fn account(connecting: bool) -> CredentialSetup {
    let account = CredentialSetup::new("linkwarden", "Linkwarden API token")
        .with_computer_command("kobo connect linkwarden")
        .with_guidance(TOKEN_GUIDANCE)
        .with_key_page(
            TOKEN_PAGE,
            "Opens the API token page on your Linkwarden server.",
        );
    if connecting {
        account.with_steps(1, STEPS)
    } else {
        account
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
struct Bookmark {
    id: String,
    source: Option<String>,
    title: String,
    summary: String,
    /// Pinned in Linkwarden.
    marked: bool,
}
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
enum View {
    #[default]
    Loading,
    Server,
    Inbox,
    Search,
    Reading,
    Controls,
}
struct Search {
    query: String,
    /// The cursor the batch on screen was fetched with; `None` is the first.
    cursor: Option<u64>,
    /// The cursor Linkwarden gave for the batch after this one.
    next: Option<u64>,
    /// Cursors of the batches before this one, nearest last.
    history: Vec<Option<u64>>,
    inbox: Vec<Bookmark>,
    page: usize,
}
/// Which way a fetched batch moves through a search.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Go {
    Stay,
    Forward,
    Back,
}
struct ListRequest {
    task: TaskId,
    cursor: Option<u64>,
    going: Go,
    /// A refresh of the list already on screen, which the owner may have
    /// paged through while it ran; it keeps their page.
    keep_page: bool,
}
struct ArticleRequest {
    id: String,
    task: Option<TaskId>,
}

struct Linkwarden {
    server: Option<String>,
    pending_server: Option<String>,
    saving_server: bool,
    account: CredentialSetup,
    /// The server address being typed on the runtime's keyboard.
    address: TextEntry,
    /// The address shown in the field, kept between tries so a typing slip
    /// is mended rather than typed again.
    draft: String,
    /// Why the address in the field was refused, said under the field.
    address_error: Option<String>,
    search_entry: TextEntry,
    view: View,
    bookmarks: Vec<Bookmark>,
    page: usize,
    search: Option<Search>,
    list: Option<ListRequest>,
    article: Option<ArticleRequest>,
    open: Option<String>,
    memory: Option<Memory>,
    book: BookView,
    scale: TextScale,
    more_open: bool,
    /// What the last check for a server written from the computer found.
    server_check: ServerCheck,
    problem: Option<String>,
    /// Why the last refresh failed, shown over whatever inbox is on screen.
    failure: Option<Problem>,
    /// A reload of the server address asked for on coming back to the
    /// front, which must not pull the owner out of an article.
    reloading: bool,
}
impl Default for Linkwarden {
    fn default() -> Self {
        Self {
            server: None,
            pending_server: None,
            saving_server: false,
            account: account(true),
            address: TextEntry::new().address(),
            draft: String::new(),
            address_error: None,
            search_entry: TextEntry::new(),
            view: View::Loading,
            bookmarks: Vec::new(),
            page: 0,
            search: None,
            list: None,
            article: None,
            open: None,
            memory: None,
            book: BookView::new(),
            scale: TextScale::Medium,
            more_open: false,
            server_check: ServerCheck::Unchecked,
            problem: None,
            failure: None,
            reloading: false,
        }
    }
}
impl Linkwarden {
    fn service(&self) -> Service<'_> {
        let service = Service::new("Linkwarden").fixed_by(ACCOUNT_FIX);
        match &self.server {
            Some(server) => service.at(server),
            None => service,
        }
    }
    /// Asks for the server address again, as `kobo connect linkwarden` may
    /// have changed it while the app was away.
    fn reload_server(&mut self, context: &mut Context) {
        self.reloading = true;
        context.store().load(SERVER);
    }
    fn sign_in_again(&mut self) {
        if let Some(server) = self.server.clone() {
            self.account = account(false);
            if self.account.bind_server(&server).is_ok() {
                self.pending_server = Some(server);
                self.account.open();
            }
        }
    }
    fn show(&self, context: &mut Context) {
        context.set_screen(self.screen(context));
    }
    fn show_article(&mut self) {
        if let Some(url) = self.current().and_then(|entry| entry.source.clone()) {
            self.book.set_web_source(&url);
        }
        self.view = View::Reading;
    }

    fn current(&self) -> Option<&Bookmark> {
        self.bookmarks
            .iter()
            .find(|entry| Some(&entry.id) == self.open.as_ref())
    }
    fn pages(&self, context: &Context) -> Vec<Vec<usize>> {
        let rows: Vec<_> = self
            .bookmarks
            .iter()
            .map(|b| (b.title.as_str(), b.summary.as_str()))
            .collect();
        let (measure, bannered) =
            self.inbox_banner(ScreenBuilder::new("linkwarden-measure").top_bar("Linkwarden"));
        if bannered {
            return context.paginate_rows_under(&rows, true, Position::AtTheFoot, &measure.build());
        }
        context.paginate_rows(&rows, true)
    }
    /// The banner over a non-empty inbox, if any, and whether one was drawn.
    /// A refresh under way says so in place of the last failure, which it
    /// is about to replace.
    fn inbox_banner(&self, screen: ScreenBuilder) -> (ScreenBuilder, bool) {
        if self.list.is_some() {
            (screen.banner(BannerLevel::Info, REFRESHING), true)
        } else if let Some(failure) = &self.failure {
            (
                screen.problem_banner_with(failure, "refresh", Some("sign-in-again")),
                true,
            )
        } else {
            (screen, false)
        }
    }
    fn screen(&self, context: &Context) -> Screen {
        if self.account.is_open() {
            return self.account.screen("Linkwarden");
        }
        if let Some(problem) = &self.problem {
            return ScreenBuilder::new("linkwarden-problem")
                .top_bar("Linkwarden")
                .banner(BannerLevel::Attention, problem)
                .button("dismiss", "Continue")
                .owns_back(true)
                .build();
        }
        if self.saving_server {
            return ScreenBuilder::new("linkwarden-saving")
                .top_bar("Linkwarden")
                .steps(2, 3, STEPS)
                .activity("Saving server address", None)
                .owns_back(true)
                .build();
        }
        if self.pending_server.is_some() && !self.account.is_open() {
            return ScreenBuilder::new("linkwarden-save-retry")
                .top_bar("Linkwarden")
                .text("The server address still needs saving.")
                .button("save-server", "Retry saving address")
                .owns_back(true)
                .build();
        }
        match self.view {
            View::Loading => ScreenBuilder::new("linkwarden-loading")
                .top_bar("Linkwarden")
                .activity("Opening settings", None)
                .build(),
            View::Server => self.server_screen(context),
            View::Search => ScreenBuilder::new("linkwarden-search")
                .top_bar("Search library")
                .text_entry_with_hint(
                    &self.search_entry,
                    "Search terms",
                    "Search includes read and archived articles.",
                    "Search",
                )
                .owns_back(true)
                .build(),
            View::Reading => {
                let mut screen = self
                    .book
                    .screen(self.current().map_or("Linkwarden", |b| &b.title))
                    .unwrap_or_else(|| {
                        ScreenBuilder::new("linkwarden-empty-reader")
                            .top_bar("Linkwarden")
                            .build()
                    })
                    .with_own_back(true);
                // Do not offer local marks that could be mistaken for Linkwarden annotations.
                screen.hold = None;
                screen
            }
            View::Controls => self.controls(),
            View::Inbox => self.inbox_screen(context),
        }
    }
    /// The first step of connecting: where the server is. The runtime draws
    /// the keys; this screen is the computer route, the field, and the way
    /// to keep a token that is already on the reader.
    ///
    /// Laid out as every connect screen is: a banner first, then the
    /// command, then Check again directly under it. Once a check has found
    /// nothing, Check again moves onto the banner that says so, rather than
    /// sitting in the top bar where it is read last.
    fn server_screen(&self, context: &Context) -> Screen {
        if self.address.is_open() {
            return ScreenBuilder::new("linkwarden-server")
                .top_bar("Connect Linkwarden")
                .owns_back(true)
                .text_entry(&self.address, "Linkwarden server address", "Next")
                .build();
        }
        let build = |shape: ServerShape| {
            let mut screen = ScreenBuilder::new("linkwarden-server").top_bar("Connect Linkwarden");
            if self.server_check == ServerCheck::FoundNothing {
                screen = screen
                    .banner(BannerLevel::Attention, NO_SERVER_YET)
                    .banner_action("check-again", "Check again");
            }
            if shape < ServerShape::WithoutSteps {
                screen = screen.steps(0, 3, STEPS);
            }
            if shape == ServerShape::Full {
                screen = screen.secondary("Run this on your computer, or type your server below.");
            }
            screen = screen.command("kobo connect linkwarden");
            if self.server_check == ServerCheck::Unchecked {
                screen = screen.outlined_button("check-again", "Check again");
            }
            screen = screen
                .field("server-address", &self.draft, "https://linkwarden.example")
                .field_label("Server address")
                .field_kind(FieldKind::Address);
            if let Some(error) = &self.address_error {
                screen = screen.field_error(error);
            } else if shape < ServerShape::WithoutHint {
                screen =
                    screen.field_hint("The address you open Linkwarden at, starting with https://");
            }
            screen
                .outlined_button("saved-token", "Use saved token")
                .owns_back(true)
                .build()
        };
        let metrics = context.metrics();
        [
            ServerShape::Full,
            ServerShape::WithoutSentence,
            ServerShape::WithoutHint,
        ]
        .into_iter()
        .map(build)
        .find(|screen| {
            !screen
                .diagnostics(&metrics, &kobo_sdk::Chrome::measuring(true))
                .has_errors()
        })
        .unwrap_or_else(|| build(ServerShape::WithoutSteps))
    }
    fn controls(&self) -> Screen {
        // Type size and light are steppers rather than two bars of verbs: a
        // screen has one bottom bar, and the second replaced the first, so
        // Smaller and Larger text were never on the panel.
        let scale = self.book.memory().map_or(self.scale, |memory| memory.scale);
        let light = self.book.memory().and_then(|memory| memory.light);
        let screen = ScreenBuilder::new("linkwarden-controls")
            .top_bar("Article controls")
            .stepper(
                format!("Type size {}%", scale.percent()),
                kobo_read::action::SMALLER,
                Glyph::Minus,
                kobo_read::action::LARGER,
                Glyph::Plus,
            )
            .stepper_ends(scale.smaller().is_some(), scale.larger().is_some())
            .stepper(
                // No level until the owner sets one here: the device's own
                // is left alone, and a number would be a guess.
                light.map_or_else(|| "Light".to_owned(), |light| format!("Light {light}%")),
                kobo_read::action::DIMMER,
                Glyph::Minus,
                kobo_read::action::BRIGHTER,
                Glyph::Plus,
            )
            .stepper_ends(light != Some(0), light != Some(100));
        screen
            .divider()
            .button("return-article", "Return to article")
            .owns_back(true)
            .build()
    }
    fn inbox_screen(&self, context: &Context) -> Screen {
        let mut screen = ScreenBuilder::new("linkwarden").top_bar(
            self.search
                .as_ref()
                .map_or_else(|| "Linkwarden".into(), |s| format!("Search: {}", s.query)),
        );
        // Search spends the same refused account, so it is left out while the
        // account is the problem; the banner over the inbox carries the fix.
        if !self.failure.as_ref().is_some_and(Problem::needs_account) {
            screen = screen.top_bar_action("search", "Search");
        }
        let mut screen = screen.top_bar_overflow(
            "more",
            self.more_open,
            [
                ("refresh", "Refresh"),
                if self.search.is_some() {
                    ("inbox", "Inbox")
                } else {
                    ("settings", "Account")
                },
            ],
        );
        if self.article.is_some() {
            return screen
                .activity("Opening article", None)
                .owns_back(true)
                .build();
        }
        // A refresh over articles already on screen leaves them there: away
        // from the server it can take twenty seconds to fail, and a kept
        // inbox is worth reading in the meantime.
        if self.list.is_some() && self.bookmarks.is_empty() {
            return screen
                .activity("Loading articles", None)
                .owns_back(true)
                .build();
        }
        if self.bookmarks.is_empty() {
            if let Some(failure) = &self.failure {
                // A failed refresh with nothing kept is the failure, not an
                // empty inbox. Saying "empty" sent owners looking for
                // articles that were there all along.
                screen = screen.problem_state(failure, "refresh");
                if failure.needs_account() {
                    screen = screen.button("sign-in-again", "Sign in again");
                }
                return screen.owns_back(self.search.is_some()).build();
            }
            screen = screen.empty_state(if self.search.is_some() {
                "No readable matches in this batch. Turn back or forward to try another batch."
            } else {
                "The newest batch from Linkwarden has no links with a readable copy. Older links may have one: use Search to find them."
            });
        } else {
            let pages = self.pages(context);
            let page = self.page.min(pages.len().saturating_sub(1));
            let lead = |b: &Bookmark| {
                RowLead::Icon(if b.marked {
                    Glyph::Bookmark
                } else {
                    Glyph::News
                })
            };
            screen = self.inbox_banner(screen).0;
            screen = screen.rows(pages.get(page).into_iter().flatten().map(|index| {
                let b = &self.bookmarks[*index];
                (
                    format!("article-{index}"),
                    b.title.clone(),
                    b.summary.clone(),
                    lead(b),
                )
            }));
            // The turns first: a position given before them has nothing to
            // attach to and is dropped.
            screen = screen.page_turns("previous", "next");
            if self.search.is_none() {
                screen = screen.page_position(
                    page_number(page),
                    page_number(pages.len().saturating_sub(1)),
                );
            }
            return screen
                .owns_back(self.search.is_some() || self.more_open)
                .build();
        }
        screen
            .page_turns("previous", "next")
            .owns_back(self.search.is_some() || self.more_open)
            .build()
    }
    fn fetch_list(&mut self, context: &mut Context, cursor: Option<u64>, going: Go) {
        let Some(server) = &self.server else { return };
        let path = self
            .search
            .as_ref()
            .map_or_else(|| LIST_PATH.into(), |s| search_path(&s.query, cursor));
        let keep_page = !self.bookmarks.is_empty() && going == Go::Stay;
        self.list = context
            .spawn_retrying(fetch(format!("{server}{path}"), 1024 * 1024))
            .map(|task| ListRequest {
                task,
                cursor,
                going,
                keep_page,
            });
        if self.list.is_none() {
            self.problem = Some("The device is busy. Try Refresh again.".into());
        }
    }
    /// The cursor of the batch now on screen.
    fn here(&self) -> Option<u64> {
        self.search.as_ref().and_then(|s| s.cursor)
    }
    fn cancel_requests(&mut self, context: &mut Context) {
        if let Some(request) = self.list.take() {
            context.cancel(request.task);
        }
        if let Some(task) = self.article.take().and_then(|a| a.task) {
            context.cancel(task);
        }
        self.memory = None;
    }
    fn edit_server(&mut self, context: &mut Context) {
        self.cancel_requests(context);
        self.draft = self.server.clone().unwrap_or_default();
        self.address_error = None;
        self.more_open = false;
        self.server_check = ServerCheck::Unchecked;
        self.view = View::Server;
    }
    fn submit_server(&mut self) {
        self.prepare_server(true);
    }
    fn prepare_server(&mut self, enter_token: bool) {
        let server = match typed_server(&self.draft) {
            Ok(server) => server,
            Err(problem) => {
                self.address_error = Some(problem.into());
                return;
            }
        };
        self.draft.clone_from(&server);
        self.account = account(true);
        if let Err(problem) = self.account.bind_server(&server) {
            self.address_error = Some(problem);
            return;
        }
        self.address_error = None;
        self.pending_server = Some(server);
        if enter_token {
            self.account.open();
        }
    }
    fn save_server(&mut self, context: &mut Context) {
        if let Some(server) = &self.pending_server {
            context.store().save(SERVER, server.as_bytes().to_vec());
            self.saving_server = true;
        }
    }
    fn start_search(&mut self, context: &mut Context, query: &str) {
        let query = query.trim().to_owned();
        if query.is_empty() || query.len() > 256 || query.chars().any(char::is_control) {
            self.problem = Some("Enter a search of 1–256 bytes without control characters.".into());
            return;
        }
        self.cancel_requests(context);
        if let Some(search) = &mut self.search {
            // The rows on screen belong to the last query; clear them so they
            // never sit under this one, loading or after a failed request.
            // The inbox is kept apart in `search.inbox`.
            self.bookmarks.clear();
            search.query = query;
            search.cursor = None;
            search.next = None;
            search.history.clear();
        } else {
            self.search = Some(Search {
                query,
                cursor: None,
                next: None,
                history: Vec::new(),
                inbox: std::mem::take(&mut self.bookmarks),
                page: self.page,
            });
        }
        self.page = 0;
        self.view = View::Inbox;
        self.fetch_list(context, None, Go::Stay);
    }
    /// Back to the inbox from a screen that typed, loading it if nothing is
    /// on it yet.
    fn leave_typing(&mut self, context: &mut Context) {
        self.view = View::Inbox;
        if self.bookmarks.is_empty() {
            self.fetch_list(context, self.here(), Go::Stay);
        }
    }
    fn leave_search(&mut self, context: &mut Context) {
        self.cancel_requests(context);
        if let Some(search) = self.search.take() {
            self.bookmarks = search.inbox;
            self.page = search.page;
        }
        self.view = View::Inbox;
        self.fetch_list(context, None, Go::Stay);
    }
    fn open_article(&mut self, context: &mut Context, index: usize) {
        let Some(entry) = self.bookmarks.get(index) else {
            return;
        };
        let Some(server) = &self.server else { return };
        self.open = Some(entry.id.clone());
        self.article = Some(ArticleRequest {
            id: entry.id.clone(),
            task: None,
        });
        // Fetch only after the place has loaded; a delayed load cannot rewind a turn.
        context.store().load(place_key(server, &entry.id));
    }
    fn remember(&mut self, context: &mut Context) {
        if let Some((id, memory)) = self.open.as_ref().zip(self.book.memory()) {
            if let Some(server) = &self.server {
                context
                    .store()
                    .save(place_key(server, id), encode_place(server, memory));
            }
            self.scale = memory.scale;
            context.store().save(SCALE, vec![self.scale.wire_value()]);
        }
    }
    fn close_article(&mut self, context: &mut Context) {
        self.remember(context);
        self.book.close(context);
        self.open = None;
        self.view = View::Inbox;
    }
    fn reader_action(&mut self, context: &mut Context, action: ActionId) {
        if self.view == View::Reading && action == action_id(kobo_read::action::CONTROLS) {
            self.view = View::Controls;
            return;
        }
        if self.view == View::Controls
            && (action == ActionId::BACK || action == action_id("return-article"))
        {
            self.view = View::Reading;
            return;
        }
        // The reader has first call on Back: after a jump to a found passage
        // or to another part of the article it returns to the page that was
        // left, and only Back from the page itself closes the article.
        if let Some(outcome) = self.book.act(context, action) {
            match outcome {
                Outcome::Close => self.close_article(context),
                Outcome::Save => self.remember(context),
                Outcome::Light(level) => context.device().set_frontlight(level),
                Outcome::Elsewhere | Outcome::Repaint => {}
            }
            return;
        }
        if action == ActionId::BACK {
            self.close_article(context);
        }
    }
    fn inbox_action(&mut self, context: &mut Context, action: ActionId) {
        if self.more_open {
            self.more_open = false;
            if action == ActionId::BACK || action == action_id("more") {
                return;
            }
        }
        if action == ActionId::BACK || action == action_id("inbox") {
            if self.search.is_some() {
                self.leave_search(context);
            } else {
                self.cancel_requests(context);
            }
        } else if action == action_id("search") {
            self.cancel_requests(context);
            self.search_entry.open_with(
                self.search
                    .as_ref()
                    .map_or_else(String::new, |s| s.query.clone()),
            );
            self.view = View::Search;
        } else if action == action_id("settings") {
            self.edit_server(context);
        } else if action == action_id("sign-in-again") {
            self.sign_in_again();
        } else if self.article.is_some() { /* Ignore repeated taps. */
        } else if action == action_id("more") {
            self.more_open = true;
        } else if action == action_id("refresh") {
            // A second tap while one is under way would only start it again.
            if self.list.is_none() {
                self.fetch_list(context, self.here(), Go::Stay);
            }
        } else if action == action_id("previous") {
            if self.page > 0 {
                self.page -= 1;
            } else if let Some(before) = self
                .search
                .as_ref()
                .filter(|_| self.list.is_none())
                .and_then(|s| s.history.last().copied())
            {
                self.fetch_list(context, before, Go::Back);
            }
        } else if action == action_id("next") {
            if self.page + 1 < self.pages(context).len() {
                self.page += 1;
            } else if let Some(next) = self
                .search
                .as_ref()
                .filter(|_| self.list.is_none())
                .and_then(|s| s.next)
            {
                self.fetch_list(context, Some(next), Go::Forward);
            }
        } else if let Some(index) =
            (0..self.bookmarks.len()).find(|i| action == action_id(&format!("article-{i}")))
        {
            self.open_article(context, index);
        }
    }
}
impl KoboApp for Linkwarden {
    fn on_start(&mut self, context: &mut Context) {
        context.store().load(SERVER);
        context.store().load(SCALE);
        self.show(context);
    }
    fn on_action(&mut self, context: &mut Context, action: ActionId) {
        if self.account.is_open() {
            if self.account.on_action(context, action) == Some(CredentialEvent::Cancelled) {
                self.pending_server = None;
            }
        } else if self.problem.is_some() {
            if action == ActionId::BACK || action == action_id("dismiss") {
                self.problem = None;
            }
        } else if self.saving_server {
            return;
        } else if self.pending_server.is_some() {
            if action == action_id("save-server") {
                self.save_server(context);
            }
        } else if self.view == View::Search {
            match self.search_entry.handle(action) {
                Some(Typing::Submitted(query)) => self.start_search(context, &query),
                // Backed out of the runtime's field, or Back before it opened.
                typing
                    if typing == Some(Typing::Cancelled)
                        || (typing.is_none() && action == ActionId::BACK) =>
                {
                    self.leave_typing(context);
                }
                _ => {}
            }
        } else if self.view == View::Server {
            if let Some(typing) = self.address.handle(action) {
                if let Typing::Submitted(address) = typing {
                    self.draft = address;
                    self.submit_server();
                }
            } else if action == ActionId::BACK {
                if self.server.is_some() {
                    self.leave_typing(context);
                }
            } else if action == action_id("server-address") {
                // An empty field opens with the scheme in it, so the owner
                // types only what is theirs.
                self.address.open_with(&self.draft);
            } else if action == action_id("check-again") {
                self.server_check = ServerCheck::Unchecked;
                self.reload_server(context);
            } else if action == action_id("saved-token") {
                self.prepare_server(false);
                if self.address_error.is_none() {
                    self.save_server(context);
                }
            }
        } else if matches!(self.view, View::Reading | View::Controls) {
            self.reader_action(context, action);
        } else if self.view == View::Inbox {
            self.inbox_action(context, action);
        }
        self.show(context);
    }
    fn on_device_result(
        &mut self,
        context: &mut Context,
        request: DeviceRequest,
        result: DeviceResult,
    ) {
        match self.account.on_device_result(&request, &result) {
            Some(CredentialEvent::Saved) => self.save_server(context),
            // The runtime cannot say whether a server-bound account is there;
            // a refresh with it can, and its failure says what is missing.
            Some(CredentialEvent::TryAccount) => {
                if self.pending_server.is_some() {
                    self.save_server(context);
                } else {
                    self.fetch_list(context, None, Go::Stay);
                }
            }
            _ => {}
        }
        self.show(context);
    }
    fn on_load(&mut self, context: &mut Context, key: &str, result: StoreResult) {
        if key.starts_with(kobo_sdk::CACHE_PREFIX) && !matches!(result, StoreResult::Loaded { .. })
        {
            // A kept copy that cannot be read is only a missed shortcut.
            self.on_load(
                context,
                key,
                StoreResult::Loaded {
                    key: key.to_owned(),
                    value: None,
                },
            );
            return;
        }
        let StoreResult::Loaded { value, .. } = result else {
            self.problem = Some("Saved settings or reading position could not be read. Reopen Linkwarden to retry; nothing was overwritten.".into());
            self.show(context);
            return;
        };
        if key == SERVER {
            let loaded = value
                .as_deref()
                .and_then(|b| std::str::from_utf8(b).ok())
                .filter(|s| valid_server(s))
                .map(str::to_owned);
            if std::mem::take(&mut self.reloading) {
                self.reloaded(context, loaded);
                self.show(context);
                return;
            }
            self.server = loaded;
            if self.server.is_some() {
                if let Some(server) = &self.server {
                    context.store().load_cached(inbox_key(server));
                }
                self.view = View::Inbox;
                self.fetch_list(context, None, Go::Stay);
            } else {
                self.view = View::Server;
                if value.is_some() {
                    self.problem = Some(
                        "The saved server address could not be read. Enter it again to reconnect."
                            .into(),
                    );
                }
            }
        } else if key == SCALE {
            self.scale = value
                .as_deref()
                .and_then(|b| b.first())
                .and_then(|b| TextScale::from_wire(*b))
                .unwrap_or(TextScale::Medium);
        } else if self
            .server
            .as_ref()
            .is_some_and(|server| key == kobo_sdk::cache_key(inbox_key(server)))
        {
            // The last inbox seen, so a reader away from Wi-Fi opens on its
            // articles rather than on an error with nothing under it.
            if self.bookmarks.is_empty() && self.search.is_none() {
                if let Some((bookmarks, _)) = value.as_deref().and_then(parse_bookmarks) {
                    self.bookmarks = bookmarks;
                }
            }
        } else if let Some((server, article)) = self.server.clone().zip(self.article.as_ref()) {
            let id = article.id.clone();
            if article.task.is_some() {
            } else if key == place_key(&server, &id) {
                let mut memory = value
                    .as_deref()
                    .and_then(|b| decode_place(&server, b))
                    .unwrap_or_default();
                memory.scale = self.scale;
                self.memory = Some(memory);
                // The kept copy first: an article opened once reads the same
                // with the radio off, and saves a 4 MB fetch with it on.
                context.store().load_cached(kept_key(&server, &id));
            } else if key == kobo_sdk::cache_key(kept_key(&server, &id)) {
                if let Some(html) = value
                    .as_deref()
                    .and_then(|bytes| decode_kept(&server, &id, bytes))
                {
                    self.article = None;
                    let html = html.to_owned();
                    self.open_kept(context, &id, &html);
                } else {
                    let task = context.spawn_retrying(fetch(
                        format!("{server}{}", article_path(&id)),
                        4 * 1024 * 1024,
                    ));
                    if task.is_none() {
                        self.article = None;
                        self.problem = Some("The device is busy. Open the article again.".into());
                    } else if let Some(article) = self.article.as_mut() {
                        article.task = task;
                    }
                }
            }
        }
        self.show(context);
    }
    fn on_save(&mut self, context: &mut Context, key: &str, result: StoreResult) {
        if key == SERVER && self.saving_server {
            self.saving_server = false;
            if matches!(result, StoreResult::Saved { .. }) {
                self.server = self.pending_server.take();
                self.bookmarks.clear();
                self.search = None;
                self.page = 0;
                self.open = None;
                self.view = View::Inbox;
                self.fetch_list(context, None, Go::Stay);
            } else {
                self.problem =
                    Some("The server address could not be saved. Continue to retry.".into());
            }
        } else if !matches!(result, StoreResult::Saved { .. }) && self.is_kept_key(key) {
            // The article still reads now; what is lost is reading it again
            // away from Wi-Fi, which the owner would otherwise find out about
            // on the train.
            if let Some(reader) = self.book.reader_mut() {
                reader.report(NOT_KEPT);
            }
        } else if !matches!(result, StoreResult::Saved { .. })
            && !key.starts_with(kobo_sdk::CACHE_PREFIX)
        {
            self.problem = Some("Reading position or text size could not be saved. Turn a page to retry before closing.".into());
        }
        self.show(context);
    }
    fn on_task(&mut self, context: &mut Context, task: TaskId, outcome: TaskOutcome) {
        if self.list.as_ref().is_some_and(|r| r.task == task) {
            let request = self.list.take().expect("matched request");
            match outcome {
                TaskOutcome::Completed(bytes) => {
                    if let Some((bookmarks, next)) = parse_bookmarks(&bytes) {
                        self.failure = None;
                        if let Some(server) =
                            self.server.as_deref().filter(|_| self.search.is_none())
                        {
                            if bytes.len() <= KEEP_LIMIT {
                                context.store().cache(inbox_key(server), bytes);
                            }
                        }
                        self.bookmarks = bookmarks;
                        if let Some(search) = &mut self.search {
                            match request.going {
                                Go::Forward => search.history.push(search.cursor),
                                Go::Back => {
                                    search.history.pop();
                                }
                                Go::Stay => {}
                            }
                            search.cursor = request.cursor;
                            search.next = next;
                        }
                        let last = self.pages(context).len().saturating_sub(1);
                        self.page = if request.going == Go::Back {
                            last
                        } else if request.keep_page {
                            self.page.min(last)
                        } else {
                            0
                        };
                    } else {
                        self.problem = Some(
                            "Linkwarden returned an unreadable list. Refresh to retry.".into(),
                        );
                    }
                }
                TaskOutcome::Failed(error) => {
                    self.failure = Some(self.service().explain(error));
                }
                TaskOutcome::Cancelled => {
                    self.problem = Some("Loading was interrupted. Refresh to retry.".into());
                }
            }
        } else if self.article.as_ref().is_some_and(|r| r.task == Some(task)) {
            let article = self.article.take().expect("matched article");
            match outcome {
                TaskOutcome::Completed(bytes) => {
                    let memory = self.memory.take().unwrap_or_default();
                    let origin = format!(
                        "{}{}",
                        self.server.as_deref().unwrap_or_default(),
                        article_path(&article.id)
                    );
                    let html = readable_html(&bytes);
                    if html
                        .as_deref()
                        .is_some_and(|html| self.book.open_html(context, html, &origin, memory))
                    {
                        self.show_article();
                        if let Some((server, html)) = self.server.as_deref().zip(html) {
                            if html.len() <= KEEP_LIMIT {
                                context.store().cache(
                                    kept_key(server, &article.id),
                                    encode_kept(server, &article.id, html.as_bytes()),
                                );
                            }
                        }
                    } else {
                        self.problem = Some("This article could not be opened.".into());
                    }
                }
                TaskOutcome::Failed(error) => {
                    self.problem = Some(format!(
                        "This article is not kept on the reader yet. {}",
                        self.service().explain(error).message
                    ));
                }
                TaskOutcome::Cancelled => {
                    self.problem = Some("Opening was interrupted. Try again.".into());
                }
            }
        } else if self.book.woke(context, task, &outcome) != Step::Repaint {
            return;
        }
        self.show(context);
    }
    fn on_exit(&mut self, context: &mut Context) {
        self.remember(context);
    }
    fn on_foreground(&mut self, context: &mut Context) {
        self.returned(context);
    }
    fn on_resume(&mut self, context: &mut Context) {
        self.returned(context);
    }
}
impl Linkwarden {
    /// Coming back to the front is when a fix made on the computer arrives:
    /// a server written by `kobo connect linkwarden`, or a token replaced.
    fn returned(&mut self, context: &mut Context) {
        self.account.recheck(context);
        if !self.saving_server && self.pending_server.is_none() {
            self.reload_server(context);
        }
    }
    /// The server address as it is now, against the one in use.
    fn reloaded(&mut self, context: &mut Context, loaded: Option<String>) {
        match loaded {
            Some(server) if self.server.as_ref() != Some(&server) => {
                // An open article is saved and its reader closed before the
                // server is replaced, so the old document, its pictures and
                // their fetches do not outlive it.
                if self.open.is_some() {
                    self.close_article(context);
                }
                self.server_check = ServerCheck::Unchecked;
                self.cancel_requests(context);
                self.account.close();
                self.server = Some(server);
                self.bookmarks.clear();
                self.search = None;
                self.page = 0;
                self.open = None;
                self.failure = None;
                self.view = View::Inbox;
                if let Some(server) = &self.server {
                    context.store().load_cached(inbox_key(server));
                }
                self.fetch_list(context, None, Go::Stay);
            }
            Some(_)
                if self.view == View::Inbox && self.failure.is_some() && self.list.is_none() =>
            {
                // Retry the batch that failed, as Refresh does, not the first.
                self.fetch_list(context, self.here(), Go::Stay);
            }
            // The same server with a replaced token: nothing to reconfigure,
            // so leave the connection screen and fetch with the new token.
            Some(server) if self.view == View::Server && self.draft == server => {
                self.server_check = ServerCheck::Unchecked;
                self.account.close();
                self.view = View::Inbox;
                self.fetch_list(context, self.here(), Go::Stay);
            }
            None if self.view == View::Server => self.server_check = ServerCheck::FoundNothing,
            Some(_) | None => {}
        }
    }
    /// Whether `key` is where the open article is kept.
    fn is_kept_key(&self, key: &str) -> bool {
        self.server
            .as_deref()
            .zip(self.open.as_deref())
            .is_some_and(|(server, id)| key == kobo_sdk::cache_key(kept_key(server, id)))
    }
    fn open_kept(&mut self, context: &mut Context, id: &str, html: &str) {
        let memory = self.memory.take().unwrap_or_default();
        let origin = format!(
            "{}{}",
            self.server.as_deref().unwrap_or_default(),
            article_path(id)
        );
        if self.book.open_html(context, html, &origin, memory) {
            self.show_article();
        } else {
            self.problem = Some("This article could not be opened.".into());
        }
    }
}
/// Where the last inbox list from `server` is kept, so the app opens on it
/// without a network.
fn inbox_key(server: &str) -> String {
    let place = place_key(server, "");
    format!("inbox{}", place[1..].trim_end_matches('.'))
}
/// Where an opened article is kept for reading offline. The runtime drops
/// the oldest kept copies on its own when the cache is full, so the reader
/// keeps the most recent articles without the app counting them.
///
/// The id is hashed rather than spelled out: spelled in hex, a usual 22
/// character id made a key past the store's 64, so no article was ever kept.
/// The value names its server and id, so a collision reads as a miss.
fn kept_key(server: &str, id: &str) -> String {
    format!("a.{:016x}.{:016x}", fnv(server), fnv(id))
}
fn fnv(text: &str) -> u64 {
    text.bytes().fold(0xcbf2_9ce4_8422_2325_u64, |h, b| {
        (h ^ u64::from(b)).wrapping_mul(0x100_0000_01b3)
    })
}
/// An article as it is kept: its server and id, then the page itself.
fn encode_kept(server: &str, id: &str, html: &[u8]) -> Vec<u8> {
    let mut bytes = format!("{KEPT_HEADER}\n{server}\n{id}\n").into_bytes();
    bytes.extend_from_slice(html);
    bytes
}
/// The page kept for exactly this server and id, if that is what is kept.
fn decode_kept<'a>(server: &str, id: &str, bytes: &'a [u8]) -> Option<&'a str> {
    let html = bytes.strip_prefix(format!("{KEPT_HEADER}\n{server}\n{id}\n").as_bytes())?;
    std::str::from_utf8(html).ok()
}
fn fetch(url: String, max_bytes: u32) -> Task {
    Task::Fetch {
        url,
        offset: 0,
        max_bytes,
        credential: Some(Credential::bearer("linkwarden")),
        headers: Vec::new(),
    }
}
fn valid_server(server: &str) -> bool {
    // The network parser defaults an invalid explicit port to 443. Do not
    // save an address whose written port differs from the connection target.
    let authority = server
        .strip_prefix("https://")
        .unwrap_or("")
        .split('/')
        .next()
        .unwrap_or("");
    let valid_port = authority.ends_with(']')
        || authority
            .rsplit_once(':')
            .is_none_or(|(_, port)| port.parse::<u16>().is_ok());
    valid_port
        && kobo_protocol::valid_secret_server(server)
        && kobo_net::parse(server).is_ok()
        && !server.contains('%')
        && !server.contains('\\')
        && !server.split('/').any(|s| matches!(s, "." | ".."))
}
/// The server address the owner typed, as it is saved, or why it cannot be.
///
/// An address typed without a scheme is taken as https, which is the only
/// one Linkwarden on the reader can use; the field also opens with it typed.
fn typed_server(typed: &str) -> Result<String, &'static str> {
    let typed = typed.trim().trim_end_matches('/');
    if typed.is_empty() || typed == "https:" {
        return Err("Type the address you open Linkwarden at.");
    }
    // An address typed after a scheme that was already there, or pasted
    // twice, still means the one server.
    let mut typed = typed;
    while let Some(rest) = typed
        .strip_prefix("https://")
        .filter(|rest| rest.starts_with("https://") || rest.starts_with("http://"))
    {
        typed = rest;
    }
    let server = if typed.contains("://") {
        typed.to_owned()
    } else {
        format!("https://{typed}")
    };
    if !server.starts_with("https://") {
        return Err("Linkwarden needs an address that starts with https://.");
    }
    // Exactly the origin and base path the runtime will store a key for.
    if valid_server(&server) {
        Ok(server)
    } else {
        Err("Check the address. It should look like https://linkwarden.example.")
    }
}
fn search_path(query: &str, cursor: Option<u64>) -> String {
    let mut path = String::from(LIST_PATH);
    if let Some(cursor) = cursor {
        let _ = write!(path, "&cursor={cursor}");
    }
    path.push_str("&searchQueryString=");
    for byte in query.bytes() {
        if byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.' | b'~') {
            path.push(char::from(byte));
        } else {
            let _ = write!(path, "%{byte:02X}");
        }
    }
    path
}
/// Where a link's readable copy is, as Linkwarden's JSON.
fn article_path(id: &str) -> String {
    format!("/api/v1/archives/{id}?format=3")
}
/// The article HTML inside a readable copy, if it has any.
fn readable_html(bytes: &[u8]) -> Option<String> {
    let value = kobo_json::parse(std::str::from_utf8(bytes).ok()?).ok()?;
    let html = value.get("content")?.as_str()?;
    (!html.trim().is_empty()).then(|| html.to_owned())
}
/// The links in a search reply and the cursor for the batch after them.
fn parse_bookmarks(bytes: &[u8]) -> Option<(Vec<Bookmark>, Option<u64>)> {
    let value = kobo_json::parse(std::str::from_utf8(bytes).ok()?).ok()?;
    let data = value.get("data")?;
    // Linkwarden answers an empty search with a bare list.
    if data.as_array().is_some_and(<[Value]>::is_empty) {
        return Some((Vec::new(), None));
    }
    let list = data
        .get("links")?
        .as_array()
        .filter(|list| list.len() <= MAX_BATCH)?;
    let next = data
        .get("nextCursor")
        .and_then(Value::as_i64)
        .and_then(|n| u64::try_from(n).ok());
    Some((list.iter().filter_map(parse_bookmark).collect(), next))
}
fn parse_bookmark(value: &Value) -> Option<Bookmark> {
    let id = value.get("id")?.as_i64()?.to_string();
    if id.len() > 10 || id.starts_with('-') || id == "0" {
        return None;
    }
    // Only links Linkwarden has made a readable copy of can be read here.
    let readable = value.get("readable").and_then(Value::as_str).unwrap_or("");
    if readable.is_empty() || readable == "unavailable" {
        return None;
    }
    let url = value.get("url").and_then(Value::as_str).unwrap_or("");
    let host = host_of(url);
    let title = without_site_name(
        &clean(value.get("name").and_then(Value::as_str).unwrap_or("")),
        &host,
    );
    let title = if title.is_empty() {
        host.clone()
    } else {
        title
    };
    if title.is_empty() {
        return None;
    }
    let collection = value
        .get("collection")
        .and_then(|c| c.get("name"))
        .and_then(Value::as_str)
        .map(clean)
        .filter(|name| name != "Unorganized")
        .unwrap_or_default();
    let tags = value
        .get("tags")
        .and_then(Value::as_array)
        .map(|tags| {
            tags.iter()
                .filter_map(|tag| tag.get("name").and_then(Value::as_str))
                .map(clean)
                .filter(|name| !name.is_empty())
                .take(2)
                .map(|name| format!("#{name}"))
                .collect::<Vec<_>>()
                .join(" ")
        })
        .unwrap_or_default();
    Some(Bookmark {
        source: value
            .get("url")
            .and_then(Value::as_str)
            .filter(|url| kobo_sdk::is_web_url(url))
            .map(str::to_owned),
        id,
        title,
        summary: [host, collection, tags]
            .into_iter()
            .filter(|s| !s.is_empty())
            .collect::<Vec<_>>()
            .join(" · "),
        marked: value
            .get("pinnedBy")
            .and_then(Value::as_array)
            .is_some_and(|pinned| !pinned.is_empty()),
    })
}
/// A page title without the site name hung on its end, as in "Tide - Wikipedia",
/// when that name is the site the link is on.
fn without_site_name(title: &str, host: &str) -> String {
    let squash = |text: &str| {
        text.chars()
            .filter(char::is_ascii_alphanumeric)
            .collect::<String>()
            .to_ascii_lowercase()
    };
    let mut labels = host.split('.').collect::<Vec<_>>();
    labels.pop();
    let Some(label) = labels.pop().map(squash).filter(|l| l.len() >= 3) else {
        return title.to_owned();
    };
    for separator in [" - ", " | ", " \u{2013} ", " \u{2014} "] {
        if let Some((head, tail)) = title.rsplit_once(separator) {
            if !head.is_empty() && squash(tail).contains(&label) {
                return head.trim().to_owned();
            }
        }
    }
    title.to_owned()
}
/// The site a link is on, without `www.`.
fn host_of(url: &str) -> String {
    let rest = url.split_once("://").map_or(url, |(_, rest)| rest);
    let host = rest.split(['/', '?', '#']).next().unwrap_or("");
    let host = host.rsplit('@').next().unwrap_or("");
    clean(host.strip_prefix("www.").unwrap_or(host))
}
fn clean(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}
fn page_number(index: usize) -> u16 {
    u16::try_from(index.saturating_add(1)).unwrap_or(u16::MAX)
}
// Server-hashed key plus an exact server inside the value: even a hash collision
// cannot restore a position from another instance. IDs remain case-sensitive.
fn place_key(server: &str, id: &str) -> String {
    let mut key = format!("p.{:016x}.", fnv(server));
    for byte in id.bytes() {
        let _ = write!(key, "{byte:02x}");
    }
    key
}
fn encode_place(server: &str, memory: &Memory) -> Vec<u8> {
    let mut bytes = format!("linkwarden-place-v1\n{server}\n").into_bytes();
    bytes.extend(memory.encode());
    bytes
}
fn decode_place(server: &str, bytes: &[u8]) -> Option<Memory> {
    bytes
        .strip_prefix(format!("linkwarden-place-v1\n{server}\n").as_bytes())
        .map(Memory::decode)
}
fn main() -> ExitCode {
    match kobo_sdk::run("linkwarden", Linkwarden::default()) {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("linkwarden: {error}");
            ExitCode::FAILURE
        }
    }
}
#[cfg(test)]
mod tests;
