//! An authenticated OPDS 1.2 library client for calibre-web.
mod books;
mod catalog;
mod reading;
mod settings;
use kobo_bookview::covers::{Cover, Covers, Source};
use kobo_sdk::credentials::CredentialSetup;
use kobo_sdk::failure::Problem;
use kobo_sdk::keyboard::{TextEntry, Typing};
use kobo_sdk::{
    action_id, ActionId, Context, Credential, Glyph, KoboApp, Position, Screen, ScreenBuilder,
    StoreResult, Task, TaskError, TaskId, TaskOutcome, Tile, TileShape,
};
use std::process::ExitCode;
const REGISTRY: &str = "catalog";
const BYTES: u32 = 256 * 1024;
/// A cover as the publisher made it can be far larger than a catalog page.
const COVER_BYTES: u32 = 4 * 1024 * 1024;
/// Clear of the pages and pictures of an open book.
const COVERS: u32 = 5000;
/// Adding a library, named on each of its screens: the catalog address,
/// whether it needs an account and which, and the first catalog request that
/// checks both.
const STEPS: [&str; 3] = ["Address", "Account", "Check"];

/// The account flow. `adding` puts it in its place among [`STEPS`]; signing
/// in again to a library already added is the account alone.
fn account(adding: bool) -> CredentialSetup {
    let account = CredentialSetup::new("calibre", "calibre-web")
        .with_basic()
        .with_computer_command("kobo connect calibre-web");
    if adding {
        account.with_steps(1, STEPS)
    } else {
        account
    }
}
#[derive(Clone, Copy, Debug, PartialEq)]
enum View {
    Libraries,
    Url,
    Credential,
    Library,
    Failure,
    Book,
}
struct Calibre {
    view: View,
    /// The catalog address, typed on the runtime's keyboard.
    address: TextEntry,
    url: String,
    credential: Option<String>,
    task: Option<TaskId>,
    loaded: bool,
    settings: settings::Settings,
    account: CredentialSetup,
    page: Option<catalog::Page>,
    history: Vec<catalog::Page>,
    pending_url: String,
    /// What [`catalog::Page::before`] will be for the page being fetched.
    pending_before: usize,
    notice: String,
    selected: usize,
    reading: reading::Reading,
    /// The covers of the page of books on screen.
    covers: Covers,
    /// Why the last catalog request failed, shown over the catalog on screen.
    failure: Option<Problem>,
    /// A reload of the saved library asked for on coming back to the front.
    reloading: bool,
}
impl Default for Calibre {
    fn default() -> Self {
        Self {
            view: View::Libraries,
            address: TextEntry::new().address(),
            url: String::new(),
            credential: None,
            task: None,
            loaded: false,
            settings: settings::Settings::default(),
            account: account(true),
            page: None,
            history: Vec::new(),
            pending_url: String::new(),
            pending_before: 0,
            notice: String::new(),
            selected: 0,
            reading: reading::Reading::default(),
            covers: Covers::new(COVERS),
            failure: None,
            reloading: false,
        }
    }
}
impl Calibre {
    fn fetch(&mut self, c: &mut Context) {
        if let Some(url) = catalog::endpoint(&self.url) {
            self.pending_before = 0;
            self.fetch_url(c, url);
        }
    }
    fn fetch_url(&mut self, c: &mut Context, url: String) {
        if !catalog::allowed(&self.url, &url) {
            self.notice =
                "This link leaves your library. Its account cannot be sent to another server."
                    .into();
            self.view = View::Failure;
            return;
        }
        if let Some(task) = self.task.take() {
            c.cancel(task);
        }
        self.pending_url.clone_from(&url);
        self.notice.clear();
        self.failure = None;
        self.view = View::Library;
        self.task = c.spawn(Task::Fetch {
            url,
            offset: 0,
            max_bytes: BYTES,
            credential: self.credential.as_ref().map(Credential::basic),
            headers: vec![kobo_sdk::Header::new("Accept", kobo_opds::ACCEPT)],
        });
        if self.task.is_none() {
            self.notice = "The request could not start. Try again.".into();
            self.view = View::Failure;
        }
    }
    /// The title and subtitle each catalog entry is drawn with.
    fn entries(page: &catalog::Page) -> Vec<(String, String)> {
        (0..page.count())
            .map(|index| {
                let (title, subtitle) = if let Some(nav) = page.feed.navigation.get(index) {
                    (nav.title.clone(), nav.summary.clone().unwrap_or_default())
                } else if let Some(book) = page.book(index) {
                    (book.title.clone(), book.authors.join(", "))
                } else {
                    (String::new(), String::new())
                };
                (
                    title.chars().take(65).collect(),
                    subtitle.chars().take(75).collect(),
                )
            })
            .collect()
    }
    /// What sits above the entries: a failure with the control that fixes
    /// it, or the state of the setup with Retry saving when it failed.
    ///
    /// Built once for drawing and once for measuring, so the page of entries
    /// under it is counted under the banner as it is drawn, with its mark and
    /// its action line.
    fn library_notice(&self, s: ScreenBuilder) -> ScreenBuilder {
        if let Some(failure) = &self.failure {
            return s.problem_banner_with(failure, "retry", Some("sign-in-again"));
        }
        match self.settings.state {
            // An unsaved setup waits on the owner, so it is an Error; a save
            // in flight is news, not trouble.
            settings::State::Failed => s
                .banner(kobo_sdk::BannerLevel::Error, "Library setup is not saved.")
                .banner_action("settings-save", "Retry saving"),
            settings::State::Saving => {
                s.banner(kobo_sdk::BannerLevel::Info, "Saving library setup.")
            }
            _ => s,
        }
    }
    /// Entries per screen, measured, rather than a fixed two: two rows left
    /// most of the panel white and made a catalog of forty books twenty
    /// screens long. Sections are a list and books are covers, and a screen
    /// holds one kind or the other.
    fn entry_pages(&self, c: &Context, page: &catalog::Page) -> Vec<Vec<usize>> {
        let sections = page.feed.navigation.len();
        let mut entries = Self::entries(page);
        entries.truncate(sections);
        let rows: Vec<(&str, &str)> = entries
            .iter()
            .map(|(title, subtitle)| (title.as_str(), subtitle.as_str()))
            .collect();
        let notice = self
            .library_notice(ScreenBuilder::new("calibre-measure").top_bar("Library"))
            .build();
        let mut pages = c.paginate_rows_under(&rows, true, Position::AtTheFoot, &notice);
        pages.retain(|indices| !indices.is_empty());
        let books = page.feed.publications.len();
        pages.extend(
            c.paginate_tiles_under(books, TileShape::Portrait, true, &notice)
                .into_iter()
                .map(|indices| {
                    indices
                        .into_iter()
                        .map(|i| i + sections)
                        .collect::<Vec<_>>()
                })
                .filter(|indices| !indices.is_empty()),
        );
        if pages.is_empty() {
            vec![Vec::new()]
        } else {
            pages
        }
    }
    /// The screen of entries that holds `page.offset`.
    fn current_screen(pages: &[Vec<usize>], offset: usize) -> usize {
        pages
            .iter()
            .position(|indices| indices.contains(&offset))
            .unwrap_or(0)
    }
    fn shows_books(page: &catalog::Page, indices: &[usize]) -> bool {
        indices.first().is_some_and(|&i| page.book(i).is_some())
    }
    fn cover_key(page: &catalog::Page, index: usize) -> String {
        format!("{index} {}", page.url)
    }
    /// Where the cover of a book is, if it can be asked for. The account goes
    /// only to the library's own server.
    fn cover(&self, page: &catalog::Page, index: usize) -> Option<Cover> {
        let book = page.book(index)?;
        let source = book.cover().and_then(|image| match &image.href {
            kobo_opds::ImageSource::Inline { bytes, .. } => Some(Source::Bytes(bytes.clone())),
            kobo_opds::ImageSource::Url(url) => catalog::allowed(&self.url, url).then(|| {
                Source::Fetch(Task::Fetch {
                    url: url.clone(),
                    offset: 0,
                    max_bytes: COVER_BYTES,
                    credential: self.credential.as_ref().map(Credential::basic),
                    headers: Vec::new(),
                })
            }),
        });
        Some(Cover {
            title: book.title.clone(),
            author: book.authors.first().cloned(),
            source,
        })
    }
    /// Asks for the covers now on screen and draws it. Anywhere but the
    /// catalog and the book picked from it gives them all back.
    fn show(&mut self, c: &mut Context) {
        let browsing = matches!(self.view, View::Library | View::Book)
            && !self.reading.visible
            && !self.account.is_open()
            && self.task.is_none();
        let mut covers = std::mem::replace(&mut self.covers, Covers::new(COVERS));
        if let Some(page) = self.page.as_ref().filter(|_| browsing) {
            let pages = self.entry_pages(c, page);
            let indices = &pages[Self::current_screen(&pages, page.offset)];
            let books: Vec<usize> = indices
                .iter()
                .copied()
                .filter(|&index| page.book(index).is_some())
                .collect();
            let keys: Vec<String> = books.iter().map(|&i| Self::cover_key(page, i)).collect();
            covers.show(c, &keys, |at| self.cover(page, books[at]));
        } else {
            covers.show(c, &[], |_| None);
        }
        self.covers = covers;
        c.set_screen(self.screen(c));
    }
    fn library_screen(&self, c: &Context) -> Screen {
        let Some(page) = &self.page else {
            let s = ScreenBuilder::new("calibre-library")
                .top_bar("Library")
                .owns_back(true);
            if self.task.is_some() {
                let s = if self.settings.checking() {
                    s.steps(2, 3, STEPS)
                } else {
                    s
                };
                return s
                    .secondary("Opening catalog…")
                    .button("cancel", "Cancel")
                    .build();
            }
            return s
                .secondary("No catalog loaded.")
                .button("retry", "Try again")
                .build();
        };
        let title: String = page
            .feed
            .title
            .as_deref()
            .unwrap_or("Library")
            .chars()
            .take(40)
            .collect();
        let mut s = ScreenBuilder::new("calibre-library")
            .top_bar(title)
            .owns_back(true);
        if self.task.is_some() {
            return s
                .secondary("Opening catalog…")
                .button("cancel", "Cancel")
                .build();
        }
        s = self.library_notice(s);
        if page.count() == 0 {
            s = s.text("No books or sections in this catalog.");
        }
        let entries = Self::entries(page);
        let pages = self.entry_pages(c, page);
        let shown = Self::current_screen(&pages, page.offset);
        let on_screen = pages[shown].iter().map(|&index| {
            let (title, subtitle) = entries[index].clone();
            (index, format!("entry-{index}"), title, subtitle)
        });
        s = if Self::shows_books(page, &pages[shown]) {
            s.tile_grid(
                TileShape::Portrait,
                on_screen.map(|(index, action, title, authors)| {
                    let picture = self.covers.picture(&Self::cover_key(page, index));
                    (action, title, Glyph::Book, move |item: Tile| {
                        let item = item.with_subtitle(authors);
                        match picture {
                            Some(picture) => item.with_picture(picture),
                            None => item,
                        }
                    })
                }),
            )
        } else {
            s.rows(
                on_screen
                    .map(|(_, action, title, summary)| (action, title, summary, Glyph::Folder)),
            )
        };
        // Results that go on at the server count one screen more, since there
        // is at least that, and the arrow to it is drawn only for a count.
        let total = page.before + pages.len() + usize::from(page.feed.next().is_some());
        if total > 1 {
            s = s.page_turns("page-back", "page-next").page_position(
                u16::try_from(page.before + shown + 1).unwrap_or(u16::MAX),
                u16::try_from(total).unwrap_or(u16::MAX),
            );
        }
        s.bottom_action("libraries", "Libraries").build()
    }
    fn setup_or_library_action(&mut self, c: &mut Context, a: ActionId) {
        match self.view {
            View::Url => match self.address.handle(a) {
                Some(Typing::Submitted(url)) => {
                    if let Some(url) = catalog::endpoint(&url) {
                        self.url = url;
                        self.notice.clear();
                        self.account = account(true);
                        self.view = View::Credential;
                    } else {
                        // The field comes back with the address in it and
                        // the reason under its prompt.
                        self.address.open_with(url);
                        self.notice =
                            "Use an address that starts with https://, or http:// for a server at home, and has no username or password in it.".into();
                    }
                }
                Some(Typing::Cancelled) => {
                    self.notice.clear();
                    self.view = View::Libraries;
                }
                _ => {}
            },
            _ => {
                if a == action_id("add") {
                    self.view = View::Url;
                    self.notice.clear();
                    self.address.open();
                } else if a == action_id("library") {
                    self.view = View::Library;
                    self.page = None;
                    self.history.clear();
                    self.fetch(c);
                } else if a == action_id("libraries") || a == ActionId::BACK {
                    self.view = View::Libraries;
                }
            }
        }
    }
    fn settings_action(&mut self, c: &mut Context, a: ActionId) -> bool {
        if self.account.is_open() {
            self.account.on_action(c, a);
            return true;
        }
        if self.view == View::Credential {
            if a == action_id("sign-in") {
                let origin = self.url.split('/').take(3).collect::<Vec<_>>().join("/");
                match self.account.bind_server(&origin) {
                    Ok(()) => self.account.open(),
                    // The address is what has to change, so it is shown with
                    // the reason under it.
                    Err(problem) => {
                        self.view = View::Url;
                        self.address.open_with(self.url.clone());
                        self.notice = problem;
                    }
                }
                return true;
            }
            if a == action_id("public-library") {
                self.credential = None;
                if self.settings.prepare(&self.url, None) {
                    self.fetch(c);
                }
                return true;
            }
        }
        if a == action_id("settings-save") {
            self.settings.retry(c);
            return true;
        }
        if a == action_id("settings-load") {
            self.loaded = false;
            self.settings.state = settings::State::Loading;
            c.store().load(REGISTRY);
            return true;
        }
        a == action_id("add") && !self.settings.can_edit()
    }
    fn catalog_action(&mut self, c: &mut Context, a: ActionId) {
        if self.view != View::Library || self.task.is_some() {
            return;
        }
        let Some(page) = self.page.as_ref() else {
            return;
        };
        let pages = self.entry_pages(c, page);
        let shown = Self::current_screen(&pages, page.offset);
        let next_catalog = page.feed.next().map(|link| link.href.clone());
        let tapped = pages[shown]
            .iter()
            .copied()
            .find(|i| a == action_id(&format!("entry-{i}")));
        let passed = page.before + pages.len();
        let continued = page.before > 0;
        let navigation =
            tapped.and_then(|index| page.feed.navigation.get(index).map(|nav| nav.href.clone()));
        if a == action_id("page-back") {
            if let (Some(earlier), Some(page)) = (shown.checked_sub(1), self.page.as_mut()) {
                page.offset = pages[earlier].first().copied().unwrap_or(0);
            } else if continued {
                // The results this screen continues are the last page left.
                if let Some(page) = self.history.pop() {
                    self.page = Some(page);
                }
            }
        } else if a == action_id("page-next") {
            if let Some(later) = pages.get(shown + 1) {
                if let Some(page) = self.page.as_mut() {
                    page.offset = later.first().copied().unwrap_or(0);
                }
            } else if let Some(url) = next_catalog {
                self.pending_before = passed;
                self.fetch_url(c, url);
            }
        } else if let Some(url) = navigation {
            self.pending_before = 0;
            self.fetch_url(c, url);
        } else if let Some(index) = tapped {
            self.selected = index;
            self.view = View::Book;
        }
    }
    /// The section this one was opened from, past any results this one
    /// carries on from: those are turned back to, with the arrow.
    fn section_before(&mut self) -> Option<catalog::Page> {
        let mut continued = self.page.as_ref().is_some_and(|page| page.before > 0);
        while continued {
            continued = self.history.pop()?.before > 0;
        }
        self.history.pop()
    }
    fn sign_in_again(&mut self) {
        let origin = self.url.split('/').take(3).collect::<Vec<_>>().join("/");
        self.account = account(false);
        if self.account.bind_server(&origin).is_ok() {
            self.account.open();
        }
    }
    #[allow(
        clippy::too_many_lines,
        reason = "one arm per view, each building its own screen, reads better whole than split"
    )]
    fn screen(&self, c: &Context) -> Screen {
        if self.account.is_open() {
            return self.account.screen("Library account");
        }
        if self.reading.visible {
            return self.reading.screen(c);
        }
        match self.view {
            View::Libraries => {
                let mut s = ScreenBuilder::new("calibre-libraries").top_bar("Libraries");
                // With no library yet, Add library is the screen's one
                // button, so the bar carries Check again instead of a second
                // Add: it is how a library set up from a computer shows up
                // while this screen is open.
                // Settings that could not be read carry their own retry on the
                // banner, so the bar offers nothing beside it.
                s = if self.settings.state == settings::State::Blocked {
                    s
                } else if self.loaded && self.url.is_empty() {
                    s.top_bar_action("check-again", "Check again")
                } else {
                    s.top_bar_action("add", "Add")
                };
                if !self.loaded {
                    s = s.secondary("Loading libraries…");
                } else if self.settings.state == settings::State::Blocked {
                    s = s
                        .banner(
                            kobo_sdk::BannerLevel::Error,
                            "Saved library settings could not be read. They have been left untouched.",
                        )
                        .banner_action("settings-load", "Retry loading settings");
                } else if self.url.is_empty() {
                    s = s
                        .splash(
                            Some(kobo_sdk::Glyph::Book),
                            "No libraries",
                            "Add the address you open calibre-web at, or run kobo connect calibre-web on your computer.",
                        )
                        .primary_button("add", "Add library");
                } else {
                    s = s.rows([(
                        "library",
                        self.url.as_str(),
                        self.credential.as_ref().map_or("Open catalog", |n| {
                            if n.is_empty() {
                                "Open catalog"
                            } else {
                                "Account connected"
                            }
                        }),
                        kobo_sdk::Glyph::Book,
                    )]);
                }
                s.button("offline", "Downloaded books").build()
            }
            // The runtime draws the field and its keys under this title.
            View::Url => ScreenBuilder::new("calibre-url")
                .top_bar("Library address")
                .owns_back(true)
                .text_entry_with_hint(
                    &self.address,
                    "Library address",
                    if self.notice.is_empty() {
                        "The address you open calibre-web at, such as http://192.168.1.20:8083."
                    } else {
                        &self.notice
                    },
                    "Continue",
                )
                .build(),
            View::Credential => ScreenBuilder::new("calibre-account-choice")
                .top_bar("Library account")
                .owns_back(true)
                .steps(1, 3, STEPS)
                .text("Does this library require a username and password?")
                .primary_button("sign-in", "Sign in")
                .outlined_button("public-library", "Use public library")
                .build(),
            View::Library => self.library_screen(c),
            View::Book => {
                let book = self.page.as_ref().and_then(|p| p.book(self.selected));
                let mut s = ScreenBuilder::new("calibre-book")
                    .top_bar("Book details")
                    .owns_back(true);
                if let Some(book) = book {
                    s = s.heading(&book.title).secondary(book.authors.join(", "));
                    let cover = self.page.as_ref().and_then(|page| {
                        self.covers.picture(&Self::cover_key(page, self.selected))
                    });
                    if let Some(cover) = cover {
                        s = s.unframed_picture(cover, 42);
                    }
                    s = s.secondary(if book.best_acquisition().is_some() {
                        "EPUB or text edition available"
                    } else {
                        "No supported download in this catalog"
                    });
                }
                if book.is_some_and(|b| b.best_acquisition().is_some()) {
                    s = s.primary_button("download-book", "Download");
                }
                s.bottom_action("catalog-back", "Catalog").build()
            }
            View::Failure => self.failure_screen(c),
        }
    }
    /// A catalog that could not be opened, why, and what to do about it.
    ///
    /// The fix sits under the reason and Libraries in the bar. Held sideways
    /// at the largest text size the reason takes the panel down to the bar,
    /// so there the fix joins Libraries in the bar instead of falling off
    /// the foot; the words and both controls stay.
    fn failure_screen(&self, c: &Context) -> Screen {
        let build = |in_bar: bool| {
            let s = ScreenBuilder::new("calibre-failure")
                .top_bar("Library")
                .owns_back(true);
            let Some(failure) = &self.failure else {
                return s
                    .heading("Cannot open library")
                    .text(&self.notice)
                    .button("retry", "Try again")
                    .bottom_action("libraries", "Libraries")
                    .build();
            };
            if in_bar {
                let fix = if failure.needs_account() {
                    ("sign-in-again", "Sign in again")
                } else {
                    ("retry", "Try again")
                };
                return s
                    .standard_state(failure.state, &failure.message)
                    .action_bar([fix, ("libraries", "Libraries")])
                    .build();
            }
            let s = s.problem_state(failure, "retry");
            let s = if failure.needs_account() {
                s.primary_button("sign-in-again", "Sign in again")
            } else if failure.retryable {
                s
            } else {
                s.button("retry", "Try again")
            };
            s.bottom_action("libraries", "Libraries").build()
        };
        let preferred = build(false);
        if preferred
            .diagnostics(&c.metrics(), &kobo_sdk::Chrome::measuring(true))
            .has_errors()
        {
            build(true)
        } else {
            preferred
        }
    }
}
impl Calibre {
    /// Coming back to the front is when a fix made on the computer arrives.
    fn returned(&mut self, c: &mut Context) {
        self.account.recheck(c);
        if self.task.is_none()
            && matches!(
                self.settings.state,
                settings::State::Ready | settings::State::Failed
            )
            && !self.account.is_open()
        {
            self.reloading = true;
            c.store().load(REGISTRY);
        }
    }
}
impl KoboApp for Calibre {
    fn on_foreground(&mut self, c: &mut Context) {
        self.returned(c);
    }
    fn on_resume(&mut self, c: &mut Context) {
        self.returned(c);
    }
    fn on_start(&mut self, c: &mut Context) {
        c.store().load(REGISTRY);
        self.reading.start(c);
        self.show(c);
    }
    fn on_load(&mut self, c: &mut Context, key: &str, result: StoreResult) {
        if key == REGISTRY && !matches!(result, StoreResult::Loaded { .. }) {
            self.loaded = true;
            self.settings.state = settings::State::Blocked;
            self.show(c);
        } else if key == books::KEY && !matches!(result, StoreResult::Loaded { .. }) {
            self.reading.load_failed();
            self.show(c);
        } else {
            self.on_store(c, result);
        }
    }
    fn on_device_result(
        &mut self,
        c: &mut Context,
        request: kobo_sdk::DeviceRequest,
        result: kobo_sdk::DeviceResult,
    ) {
        if let kobo_sdk::DeviceResult::Frontlight { percent } = result {
            if self.reading.took_light(percent) {
                self.show(c);
            }
            return;
        }
        if matches!(
            self.account.on_device_result(&request, &result),
            Some(
                kobo_sdk::credentials::CredentialEvent::Saved
                    | kobo_sdk::credentials::CredentialEvent::TryAccount
            )
        ) {
            self.credential = Some("calibre".into());
            if self.settings.prepare(&self.url, self.credential.as_deref()) {
                self.fetch(c);
            }
        }
        self.show(c);
    }
    fn on_save(&mut self, c: &mut Context, key: &str, result: StoreResult) {
        if key == REGISTRY {
            self.settings.finish(&result);
            self.show(c);
        } else {
            self.on_store(c, result);
        }
    }
    fn on_store(&mut self, c: &mut Context, r: StoreResult) {
        if self.reading.store(c, &r) {
            self.show(c);
            return;
        }
        if let StoreResult::Loaded { key, value } = r {
            if key == REGISTRY {
                let before = (self.url.clone(), self.credential.clone());
                let reloading = std::mem::take(&mut self.reloading);
                match value.as_deref().map(settings::decode) {
                    None => {
                        self.settings.state = settings::State::Ready;
                        self.url.clear();
                        self.credential = None;
                    }
                    Some(Some((url, account))) => {
                        self.url = url;
                        self.credential = account;
                        self.settings.state = settings::State::Ready;
                    }
                    Some(None) => self.settings.state = settings::State::Blocked,
                }
                self.loaded = true;
                // A library set up from the computer while the app was away
                // opens straight away, and a fixed account is tried again.
                if reloading && !self.url.is_empty() {
                    if before != (self.url.clone(), self.credential.clone()) {
                        self.page = None;
                        self.history.clear();
                        self.fetch(c);
                    } else if self.failure.as_ref().is_some_and(Problem::needs_account) {
                        self.fetch(c);
                    }
                }
                self.show(c);
            }
        }
    }
    fn on_action(&mut self, c: &mut Context, a: ActionId) {
        if self.settings_action(c, a) {
            self.show(c);
            return;
        }
        if self.reading.visible {
            if a == action_id("offline-repair") {
                self.reading.repair(c, &self.url, self.credential.clone());
            } else {
                self.reading.action(c, a);
            }
            self.show(c);
            return;
        }
        if a == action_id("offline") {
            self.reading.visible = true;
            self.show(c);
            return;
        }
        if a == action_id("download-book") && self.view == View::Book {
            if let Some(book) = self.page.as_ref().and_then(|p| p.book(self.selected)) {
                self.reading
                    .download(c, book, &self.url, self.credential.clone());
            }
            self.show(c);
            return;
        }
        if a == ActionId::BACK || a == action_id("catalog-back") || a == action_id("cancel") {
            if let Some(task) = self.task.take() {
                c.cancel(task);
                self.settings.cancel_check();
            }
            if self.view == View::Book || self.view == View::Failure || a == action_id("cancel") {
                self.view = if self.page.is_some() {
                    View::Library
                } else {
                    View::Libraries
                };
            } else if self.view == View::Library {
                if let Some(page) = self.section_before() {
                    self.page = Some(page);
                } else {
                    self.view = View::Libraries;
                }
            } else {
                self.view = View::Libraries;
            }
            self.show(c);
            return;
        }
        if a == action_id("sign-in-again") {
            self.sign_in_again();
            self.show(c);
            return;
        }
        if a == action_id("check-again") {
            self.reloading = true;
            c.store().load(REGISTRY);
            self.show(c);
            return;
        }
        if a == action_id("retry") {
            let url = if self.pending_url.is_empty() {
                self.url.clone()
            } else {
                self.pending_url.clone()
            };
            self.fetch_url(c, url);
            self.show(c);
            return;
        }
        self.catalog_action(c, a);
        self.setup_or_library_action(c, a);
        self.show(c);
    }
    fn on_task(&mut self, c: &mut Context, id: TaskId, o: TaskOutcome) {
        if self.reading.task(c, id, &o) {
            self.show(c);
            return;
        }
        if self.covers.on_task(c, id, &o) {
            self.show(c);
            return;
        }
        if self.task == Some(id) {
            self.task = None;
            match o {
                TaskOutcome::Completed(bytes) => {
                    match catalog::Page::parse(&bytes, &self.pending_url) {
                        Ok(mut page) => {
                            page.before = self.pending_before;
                            if let Some(previous) = self.page.take() {
                                if previous.url != page.url {
                                    if self.history.len() == catalog::HISTORY {
                                        // Results that only carry others on
                                        // go before a section does, which is
                                        // where Back leads.
                                        let oldest = self
                                            .history
                                            .iter()
                                            .position(|page| page.before > 0)
                                            .unwrap_or(0);
                                        self.history.remove(oldest);
                                    }
                                    self.history.push(previous);
                                }
                            }
                            self.page = Some(page);
                            self.settings.verified(c);
                            self.view = View::Library;
                        }
                        Err(message) => {
                            self.notice = message.into();
                            self.view = View::Failure;
                        }
                    }
                }
                TaskOutcome::Failed(error) => {
                    // A library that is only out of reach for now is still
                    // the owner's library. It used to be listed until the app
                    // closed and then lost without a word, because only a
                    // catalog that answered was saved.
                    if matches!(
                        error,
                        TaskError::Offline
                            | TaskError::Unreachable
                            | TaskError::TimedOut
                            | TaskError::RateLimited(_)
                    ) {
                        self.settings.verified(c);
                    }
                    let problem = catalog::problem(&self.url, error);
                    self.notice.clone_from(&problem.message);
                    self.failure = Some(problem);
                    // Over the catalog already on screen when there is one:
                    // a library that could not be refreshed is still there.
                    self.view = if self.page.is_some() {
                        View::Library
                    } else {
                        View::Failure
                    };
                }
                TaskOutcome::Cancelled => {
                    self.notice = "Request cancelled.".into();
                    self.view = View::Failure;
                }
            }
            self.show(c);
        }
    }
}
fn main() -> ExitCode {
    match kobo_sdk::run("calibre-web", Calibre::default()) {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("calibre-web: {e}");
            ExitCode::FAILURE
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    use kobo_ui::{Chrome, CLARA_BW_METRICS};
    fn loaded_catalog() -> Calibre {
        Calibre {
            loaded: true,
            url: "https://library.test/opds".into(),
            view: View::Library,
            page: Some(
                catalog::Page::parse(
                    include_bytes!("../fixtures/root.xml"),
                    "https://library.test/opds",
                )
                .unwrap(),
            ),
            ..Calibre::default()
        }
    }
    #[test]
    fn catalog_taps_fetch_real_links_and_back_keeps_parent_position() {
        let mut app = loaded_catalog();
        let mut c = Context::default();
        app.on_action(&mut c, action_id("entry-0"));
        assert_eq!(app.pending_url, "https://library.test/opds/authors");
        let task = app.task.unwrap();
        app.on_task(
            &mut c,
            task,
            TaskOutcome::Completed(
                b"<feed xmlns=\"http://www.w3.org/2005/Atom\"><title>Authors</title></feed>"
                    .to_vec(),
            ),
        );
        assert_eq!(app.page.as_ref().unwrap().count(), 0);
        assert_eq!(app.history.len(), 1);
        app.on_action(&mut c, ActionId::BACK);
        assert_eq!(app.page.as_ref().unwrap().count(), 3);
        // The book is a cover on a screen of its own, after the sections.
        app.on_action(&mut c, action_id("page-next"));
        app.on_action(&mut c, action_id("entry-2"));
        assert!(app.view == View::Book);
        app.on_action(&mut c, ActionId::BACK);
        assert!(app.view == View::Library);
    }
    #[test]
    fn a_long_catalog_shows_a_screen_of_entries_and_turns_to_the_next() {
        let mut entries = String::new();
        for i in 0..30 {
            entries.push_str(&format!("<entry><title>Book {i}</title><id>urn:{i}</id><author><name>Writer {i}</name></author><link rel=\"http://opds-spec.org/acquisition/open-access\" href=\"/books/{i}.epub\" type=\"application/epub+zip\"/></entry>"));
        }
        let feed = format!(
            "<feed xmlns=\"http://www.w3.org/2005/Atom\"><title>All books</title>{entries}</feed>"
        );
        let mut app = Calibre {
            page: Some(catalog::Page::parse(feed.as_bytes(), "https://library.test/opds").unwrap()),
            ..loaded_catalog()
        };
        let c = Context::default();
        let pages = app.entry_pages(&c, app.page.as_ref().unwrap());
        assert!(pages[0].len() >= 6, "{pages:?}");
        let drawn = format!("{:?}", app.screen(&c));
        assert!(drawn.contains("Book 5"), "{drawn}");
        let mut c = Context::default();
        app.on_action(&mut c, action_id("page-next"));
        assert_eq!(app.page.as_ref().unwrap().offset, pages[1][0]);
        app.on_action(&mut c, action_id("page-back"));
        assert_eq!(app.page.as_ref().unwrap().offset, 0);
    }
    #[test]
    fn results_that_go_on_at_the_server_say_so_and_turn_both_ways() {
        let feed = |title: &str, link: &str| {
            format!(
                "<feed xmlns=\"http://www.w3.org/2005/Atom\"><title>All</title>{link}<entry><title>{title}</title><id>urn:{title}</id><link rel=\"http://opds-spec.org/acquisition\" href=\"/books/1.epub\" type=\"application/epub+zip\"/></entry></feed>"
            )
        };
        let first = feed(
            "Emma",
            "<link rel=\"next\" href=\"/opds/books?offset=60\"/>",
        );
        let mut app = Calibre {
            page: Some(
                catalog::Page::parse(first.as_bytes(), "https://library.test/opds/books").unwrap(),
            ),
            ..loaded_catalog()
        };
        let position =
            |app: &Calibre, c: &Context| app.screen(c).page_turns.and_then(|turns| turns.position);
        let mut c = Context::default();
        assert_eq!(position(&app, &c), Some((1, 2)));
        app.on_action(&mut c, action_id("page-next"));
        let task = app.task.expect("the next results");
        let second = TaskOutcome::Completed(feed("Kim", "").into_bytes());
        app.on_task(&mut c, task, second);
        assert_eq!(position(&app, &c), Some((2, 2)));
        app.on_action(&mut c, action_id("page-back"));
        assert_eq!(position(&app, &c), Some((1, 2)));
        assert_eq!(app.page.as_ref().unwrap().book(0).unwrap().title, "Emma");
    }
    /// However far somebody has turned, and with more results than are kept.
    #[test]
    fn back_leaves_a_section_from_any_of_its_results() {
        let mut app = loaded_catalog();
        let mut c = Context::default();
        app.on_action(&mut c, action_id("entry-0"));
        for at in 0..20 {
            let feed = format!(
                "<feed xmlns=\"http://www.w3.org/2005/Atom\"><title>All</title><link rel=\"next\" href=\"/opds/books?offset={at}\"/><entry><title>Book {at}</title><id>urn:{at}</id><link rel=\"http://opds-spec.org/acquisition\" href=\"/books/1.epub\" type=\"application/epub+zip\"/></entry></feed>"
            );
            let task = app.task.expect("the next results");
            // One that has nothing under way, as it is once this has come.
            c = Context::default();
            app.on_task(&mut c, task, TaskOutcome::Completed(feed.into_bytes()));
            assert_eq!(app.page.as_ref().unwrap().before, at);
            app.on_action(&mut c, action_id("page-next"));
        }
        // The first asks no more for the results after these.
        app.on_action(&mut c, action_id("cancel"));
        app.on_action(&mut c, ActionId::BACK);
        assert_eq!(app.page.as_ref().unwrap().count(), 3, "the section list");
        app.on_action(&mut c, ActionId::BACK);
        assert!(app.view == View::Libraries);
    }
    /// The address and the account a cover is asked for with.
    fn covers_asked_for(c: &mut Context) -> Vec<(String, bool)> {
        c.take_commands()
            .into_iter()
            .filter_map(|command| match command {
                kobo_sdk::Command::Spawn {
                    work:
                        Task::Fetch {
                            url, credential, ..
                        },
                    ..
                } => Some((url, credential.is_some())),
                _ => None,
            })
            .collect()
    }
    #[test]
    fn covers_on_screen_are_fetched_with_the_account_and_never_from_another_server() {
        let entry = |title: &str, cover: &str| {
            format!(
                "<entry><title>{title}</title><id>urn:{title}</id><link rel=\"http://opds-spec.org/image\" href=\"{cover}\" type=\"image/jpeg\"/><link rel=\"http://opds-spec.org/acquisition\" href=\"/books/1.epub\" type=\"application/epub+zip\"/></entry>"
            )
        };
        let feed = format!(
            "<feed xmlns=\"http://www.w3.org/2005/Atom\"><title>All</title>{}{}</feed>",
            entry("Emma", "/opds/cover/1"),
            entry("Cranford", "https://elsewhere.test/cover.jpg"),
        );
        let mut app = Calibre {
            credential: Some("calibre".into()),
            page: Some(catalog::Page::parse(feed.as_bytes(), "https://library.test/opds").unwrap()),
            ..loaded_catalog()
        };
        let mut c = Context::default();
        app.show(&mut c);
        assert_eq!(
            covers_asked_for(&mut c),
            [("https://library.test/opds/cover/1".to_owned(), true)]
        );
        let page = app.page.as_ref().unwrap();
        assert!(
            app.covers.picture(&Calibre::cover_key(page, 1)).is_some(),
            "a cover on another server is set from the title"
        );
        // Opening Downloaded books gives the covers and the request back.
        app.on_action(&mut c, action_id("offline"));
        let page = app.page.as_ref().unwrap();
        assert!(app.covers.picture(&Calibre::cover_key(page, 1)).is_none());
    }
    #[test]
    fn a_failed_refresh_keeps_the_catalog_and_a_home_server_away_says_so() {
        let mut app = loaded_catalog();
        let mut c = Context::default();
        app.on_action(&mut c, action_id("entry-0"));
        let task = app.task.unwrap();
        app.on_task(
            &mut c,
            task,
            TaskOutcome::Failed(kobo_sdk::TaskError::Unreachable),
        );
        assert!(app.view == View::Library);
        app.on_action(&mut c, action_id("page-next"));
        let drawn = format!("{:?}", app.screen(&c));
        assert!(
            drawn.contains("A Walk by the River"),
            "the catalog stays: {drawn}"
        );
        assert!(drawn.contains("did not answer"), "{drawn}");
        let away = catalog::problem(
            "https://192.168.1.4:8083/opds",
            kobo_sdk::TaskError::Unreachable,
        )
        .message;
        assert!(away.contains("home network"), "{away}");
        assert!(!away.contains("address"), "{away}");
    }
    #[test]
    fn failures_preserve_catalog_and_cancelled_tasks_cannot_replace_it() {
        let mut app = loaded_catalog();
        let mut c = Context::default();
        app.on_action(&mut c, action_id("entry-0"));
        let task = app.task.unwrap();
        app.on_task(
            &mut c,
            task,
            TaskOutcome::Failed(kobo_sdk::TaskError::Unauthorized),
        );
        assert!(app.notice.contains("did not accept your account"));
        assert!(format!("{:?}", app.screen(&c)).contains("Sign in again"));
        assert_eq!(app.page.as_ref().unwrap().count(), 3);
        app.on_action(&mut c, action_id("retry"));
        let task = app.task.unwrap();
        app.on_action(&mut c, action_id("cancel"));
        app.on_task(
            &mut c,
            task,
            TaskOutcome::Completed(b"<html>Login</html>".to_vec()),
        );
        assert!(app.view == View::Library);
        assert_eq!(app.page.as_ref().unwrap().count(), 3);
        app.fetch_url(&mut c, "https://different.test/catalog".into());
        assert!(app.task.is_none());
        assert!(app.view == View::Failure);
    }
    #[test]
    fn catalog_and_setup_fit_actual_fonts_at_all_text_scales() {
        for (text_scale, orientation) in kobo_ui::TextScale::STEPS.into_iter().flat_map(|scale| {
            [
                kobo_ui::Orientation::Portrait,
                kobo_ui::Orientation::Landscape,
            ]
            .map(|orientation| (scale, orientation))
        }) {
            let metrics = kobo_sdk::DisplayMetrics {
                text_scale,
                ..CLARA_BW_METRICS
            }
            .oriented(orientation);
            // The catalog is paged by the context it is built with. A default
            // context paged it at the default size, so a page measured here at
            // a larger one could hold rows only the default size has room for.
            let runner = kobo_sdk::AppRunner::with_metrics(Calibre::default(), metrics);
            let context = runner.context();
            let mut app = loaded_catalog();
            // A refused account, a server that does not answer and an
            // address with nothing at it are the three longest reasons, and
            // each comes with a different fix.
            for (error, fix) in [
                (kobo_sdk::TaskError::Unauthorized, "sign-in-again"),
                (kobo_sdk::TaskError::Unreachable, "retry"),
                (kobo_sdk::TaskError::NotFound, "retry"),
                (kobo_sdk::TaskError::Offline, kobo_sdk::JOIN_WIFI),
            ] {
                for view in [
                    View::Libraries,
                    View::Url,
                    View::Credential,
                    View::Library,
                    View::Failure,
                    View::Book,
                ] {
                    app.view = view;
                    app.selected = 2;
                    app.failure = Some(catalog::problem("https://library.test/opds", error));
                    let diagnostics = app
                        .screen(&context)
                        .diagnostics(&metrics, &Chrome::measuring(true));
                    assert!(
                        diagnostics.issues.is_empty(),
                        "{text_scale:?} {orientation:?} {view:?} {error:?}: {:?}",
                        diagnostics.issues
                    );
                    if view == View::Failure {
                        for action in [fix, "libraries"] {
                            assert!(
                                diagnostics
                                    .layout
                                    .rect_of_action(action_id(action))
                                    .is_some(),
                                "{text_scale:?} {orientation:?} {error:?}: {action}"
                            );
                        }
                    }
                }
            }
            // The setup's own banners: an unsaved setup over the catalog,
            // with its retry line, and unreadable settings on Libraries.
            app.failure = None;
            for (state, view, retry) in [
                (settings::State::Failed, View::Library, "settings-save"),
                (settings::State::Blocked, View::Libraries, "settings-load"),
            ] {
                app.settings.state = state;
                app.view = view;
                let diagnostics = app
                    .screen(&context)
                    .diagnostics(&metrics, &Chrome::measuring(true));
                assert!(
                    diagnostics.issues.is_empty(),
                    "{text_scale:?} {orientation:?} {retry}: {:?}",
                    diagnostics.issues
                );
                assert!(diagnostics
                    .layout
                    .rect_of_action(action_id(retry))
                    .is_some());
            }
            app.settings.state = settings::State::Loading;
        }
    }
    #[test]
    fn an_unsaved_setup_and_unreadable_settings_are_error_banners_carrying_their_retry() {
        let mut app = loaded_catalog();
        let c = Context::default();
        let banner = |app: &Calibre| {
            app.screen(&c).nodes.iter().find_map(|node| match node {
                kobo_sdk::Node::Banner {
                    level,
                    action: Some(action),
                    ..
                } => Some((*level, action.action, action.label.clone())),
                _ => None,
            })
        };
        app.settings.state = settings::State::Failed;
        assert_eq!(
            banner(&app),
            Some((
                kobo_sdk::BannerLevel::Error,
                action_id("settings-save"),
                "Retry saving".to_owned()
            ))
        );
        app.settings.state = settings::State::Blocked;
        app.view = View::Libraries;
        assert_eq!(
            banner(&app),
            Some((
                kobo_sdk::BannerLevel::Error,
                action_id("settings-load"),
                "Retry loading settings".to_owned()
            ))
        );
        assert!(!app.screen(&c).nodes.iter().any(|node| matches!(
            node,
            kobo_sdk::Node::Button { action, .. } if *action == action_id("settings-load")
        )));
    }
    #[test]
    fn a_public_library_whose_catalog_is_out_of_reach_is_still_saved() {
        let mut app = Calibre {
            loaded: true,
            url: "https://library.test/opds".into(),
            view: View::Credential,
            ..Calibre::default()
        };
        app.settings.state = settings::State::Ready;
        let mut c = Context::default();
        app.on_action(&mut c, action_id("public-library"));
        let task = app.task.expect("the catalog was not asked for");
        app.on_task(&mut c, task, TaskOutcome::Failed(TaskError::Unreachable));
        assert!(
            app.settings.state == settings::State::Saving,
            "the library was not saved"
        );
        assert!(c.commands().iter().any(|command| matches!(
            command,
            kobo_sdk::Command::Store(kobo_sdk::StoreRequest::Save { key, .. }) if key == REGISTRY
        )));
    }

    #[test]
    fn unreadable_settings_offer_one_retry_rather_than_two() {
        let mut app = Calibre {
            loaded: true,
            view: View::Libraries,
            ..Calibre::default()
        };
        app.settings.state = settings::State::Blocked;
        let screen = app.screen(&Context::default());
        let bar = format!("{:?}", screen.top_bar);
        assert!(!bar.contains("Check again"), "{bar}");
    }

    #[test]
    fn setup_save_retry_and_unreadable_settings_guard() {
        let mut app = loaded_catalog();
        let mut c = Context::default();
        app.settings.state = settings::State::Ready;
        assert!(app.settings.prepare(&app.url, None));
        app.settings.verified(&mut c);
        app.on_save(
            &mut c,
            REGISTRY,
            StoreResult::Denied(kobo_sdk::StoreError::TooFull),
        );
        assert!(app.settings.state == settings::State::Failed);
        app.on_action(&mut c, action_id("settings-save"));
        assert!(app.settings.state == settings::State::Saving);
        app.on_save(
            &mut c,
            REGISTRY,
            StoreResult::Saved {
                key: REGISTRY.into(),
            },
        );
        assert!(app.settings.state == settings::State::Ready);
        app.on_load(
            &mut c,
            REGISTRY,
            StoreResult::Denied(kobo_sdk::StoreError::TooFull),
        );
        assert!(app.settings.state == settings::State::Blocked);
        app.on_action(&mut c, action_id("add"));
        assert!(app.view == View::Library);
    }
    #[test]
    fn basic_credential_never_contains_password() {
        let c = Credential::basic("calibre");
        assert_eq!(c.secret, "calibre");
        assert_eq!(c.header_name(), "Authorization");
    }
    #[test]
    fn adding_a_library_types_its_address_on_the_runtime_and_names_each_step() {
        let mut runner = kobo_sdk::AppRunner::new(Calibre::default());
        runner.start();
        runner.store_result(StoreResult::Loaded {
            key: REGISTRY.into(),
            value: None,
        });
        let commands = runner.action(action_id("add"));
        assert!(
            commands.iter().any(|c| matches!(
                c,
                kobo_sdk::Command::Device(kobo_sdk::DeviceRequest::TypeText {
                    kind: kobo_sdk::FieldKind::Address,
                    initial,
                    submit,
                    ..
                }) if initial.is_empty() && submit == "Continue"
            )),
            "{commands:?}"
        );
        let commands = runner.type_text("http://library.test/opds");
        assert!(
            commands.iter().any(|c| matches!(
                c,
                kobo_sdk::Command::Device(kobo_sdk::DeviceRequest::TypeText { initial, hint, .. })
                    if initial == "http://library.test/opds" && hint.contains("starts with https://")
            )),
            "a refused address comes back to mend with the reason: {commands:?}"
        );
        runner.type_text("https://library.test/opds");
        let app = runner.app_mut();
        assert!(app.view == View::Credential);
        let choice = app.screen(&Context::default());
        assert!(
            choice.nodes.iter().any(|node| matches!(
                node,
                kobo_sdk::Node::Steps {
                    current: 1,
                    total: 3,
                    ..
                }
            )),
            "{choice:?}"
        );
    }
    #[test]
    fn a_refused_account_puts_sign_in_again_on_the_banner_over_the_catalog() {
        let mut app = loaded_catalog();
        let mut c = Context::default();
        app.on_action(&mut c, action_id("entry-0"));
        let task = app.task.unwrap();
        app.on_task(
            &mut c,
            task,
            TaskOutcome::Failed(kobo_sdk::TaskError::Unauthorized),
        );
        let screen = app.screen(&c);
        assert!(
            screen.nodes.iter().any(|node| matches!(
                node,
                kobo_sdk::Node::Banner { level: kobo_sdk::BannerLevel::Error, action: Some(action), .. }
                    if action.action == action_id("sign-in-again") && action.label == "Sign in again"
            )),
            "{screen:?}"
        );
        assert!(
            screen
                .top_bar
                .as_ref()
                .is_some_and(|bar| bar.actions.is_empty()),
            "one way to sign in again: {screen:?}"
        );
        app.on_action(&mut c, action_id("sign-in-again"));
        assert!(
            !format!("{:?}", app.screen(&c)).contains("Steps {"),
            "signing in again is not the add-a-library flow"
        );
    }
    #[test]
    fn an_empty_library_list_offers_add_once_and_keeps_check_again_in_the_bar() {
        let mut runner = kobo_sdk::AppRunner::new(Calibre::default());
        runner.start();
        runner.store_result(StoreResult::Loaded {
            key: REGISTRY.into(),
            value: None,
        });
        let screen = runner.app().screen(&Context::default());
        let drawn = format!("{screen:?}");
        let bar = screen.top_bar.as_ref().expect("a top bar");
        assert_eq!(
            bar.actions
                .iter()
                .map(|action| action.label.as_str())
                .collect::<Vec<_>>(),
            ["Check again"]
        );
        let buttons = screen
            .nodes
            .iter()
            .filter_map(|node| match node {
                kobo_sdk::Node::Button { label, .. } => Some(label.as_str()),
                _ => None,
            })
            .collect::<Vec<_>>();
        assert_eq!(buttons, ["Add library", "Downloaded books"], "{drawn}");
        assert!(!drawn.contains("OPDS"), "{drawn}");
    }
    #[test]
    fn library_add_fits() {
        let a = Calibre::default();
        assert!(a
            .screen(&Context::default())
            .diagnostics(&CLARA_BW_METRICS, &Chrome::default())
            .issues
            .is_empty());
        assert!(a
            .screen(&Context::default())
            .layout_with(&CLARA_BW_METRICS, &Chrome::default())
            .rect_of_action(action_id("add"))
            .is_some());
    }
}
