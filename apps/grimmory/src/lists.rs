//! Fetching and acting on the library, the shelves and one book.

use crate::{
    api::{self, Change},
    model::{Entry, Status, MAX_ENTRIES},
    offline::Goal,
    settings::Section,
    App, Awaiting, Confirm, Tab, View,
};
use kobo_sdk::{action_id, ActionId, BannerLevel, Context, StoreResult, TaskError, TaskOutcome};

/// The longest search the policy lets the token go with, in characters.
const MAX_QUERY: usize = 60;

impl App {
    // --- Fetching ---------------------------------------------------------------

    /// Fetches the lists again: who is signed in, the libraries, the first page
    /// of books, and the shelves if they are being looked at.
    pub(crate) fn sync(&mut self, context: &mut Context) {
        if !self.signed_in() {
            return;
        }
        self.notice = None;
        self.unreachable = false;
        self.cancel(context, |a| {
            matches!(
                a,
                Awaiting::Me
                    | Awaiting::Page(_)
                    | Awaiting::Libraries
                    | Awaiting::Shelves
                    | Awaiting::Reading
                    | Awaiting::Recent
                    | Awaiting::ShelfBooks(_)
                    | Awaiting::KeptShelf(_)
            )
        });
        let server = self.server().to_owned();
        self.spawn(context, api::me(&server), Awaiting::Me);
        self.spawn(context, api::libraries(&server), Awaiting::Libraries);
        // The list as it was last time is drawn while the fresh one is on its
        // way, so the library is there the moment the app opens.
        if !self.listing.loaded && self.query.is_none() && self.library_id.is_none() {
            context.store().load_cached(self.list_key());
        }
        self.load_page(context, 0);
        // The two lists on Home go out as lanes come free, after the page.
        self.later = vec![
            (api::continue_reading(&server), Awaiting::Reading),
            (api::recently_added(&server), Awaiting::Recent),
        ];
        for section in [Section::Reading, Section::Recent] {
            if !self.home_loaded(section) {
                context.store().load_cached(self.home_key(section));
            }
        }
        self.start_later(context);
        if self.tab == Tab::Shelves || self.shelves_loaded {
            self.spawn(context, api::shelves(&server), Awaiting::Shelves);
        }
        // The kept shelf's new books are downloaded after the lists are in.
        self.check_kept_shelf(context);
        if self.current() == View::Shelf {
            let id = self.shelf.id;
            self.spawn(
                context,
                api::shelf_books(&server, id),
                Awaiting::ShelfBooks(id),
            );
        }
        self.flush_changes(context);
    }

    /// Asks for the kept shelf's books, and the shelves' names to say which
    /// shelf they came from, unless they are already on their way.
    pub(crate) fn check_kept_shelf(&mut self, context: &mut Context) {
        let Some(id) = self.settings.kept_shelf else {
            return;
        };
        let server = self.server().to_owned();
        let asked = |awaiting: &Awaiting| matches!(awaiting, Awaiting::KeptShelf(_));
        if !self.has(asked) && !self.later.iter().any(|(_, awaiting)| asked(awaiting)) {
            self.later
                .push((api::shelf_books(&server, id), Awaiting::KeptShelf(id)));
        }
        if !self.shelves_loaded && !self.has(|awaiting| matches!(awaiting, Awaiting::Shelves)) {
            self.spawn(context, api::shelves(&server), Awaiting::Shelves);
        }
        self.start_later(context);
    }

    /// The cache key the first page of the unfiltered library is kept under.
    pub(crate) fn list_key(&self) -> String {
        format!("l{:x}", crate::thumbs::digest(self.server()))
    }

    /// Starts the requests that waited, while there is room to leave a lane
    /// for the covers.
    pub(crate) fn start_later(&mut self, context: &mut Context) {
        while self.tasks.len() < 3 && !self.later.is_empty() {
            let (task, awaiting) = self.later.remove(0);
            self.spawn(context, task, awaiting);
        }
    }

    /// The cache key a list of Home is kept under.
    pub(crate) fn home_key(&self, section: Section) -> String {
        format!(
            "{}{:x}",
            if section == Section::Reading {
                'r'
            } else {
                'n'
            },
            crate::thumbs::digest(self.server())
        )
    }

    /// The list of Home a cache answer is for, if it is for one.
    pub(crate) fn home_cache_of(&self, key: &str) -> Option<Section> {
        self.server.as_ref()?;
        [Section::Reading, Section::Recent]
            .into_iter()
            .find(|section| key == kobo_sdk::cache_key(self.home_key(*section)))
    }

    fn home_loaded(&self, section: Section) -> bool {
        match section {
            Section::Reading => self.lists.reading_loaded,
            _ => self.lists.recent_loaded,
        }
    }

    /// A list of Home as it was last time, if nothing newer has come yet.
    pub(crate) fn cached_home(&mut self, section: Section, result: &StoreResult) {
        let StoreResult::Loaded {
            value: Some(bytes), ..
        } = result
        else {
            return;
        };
        if !self.home_loaded(section) {
            self.keep_home(section, bytes);
        }
    }

    fn keep_home(&mut self, section: Section, bytes: &[u8]) -> bool {
        let Ok(mut entries) = api::parse_summaries(bytes) else {
            return false;
        };
        for entry in &mut entries {
            self.overlay(entry);
        }
        if section == Section::Reading {
            self.lists.reading = entries;
            self.lists.reading_loaded = true;
        } else {
            self.lists.recent = entries;
            self.lists.recent_loaded = true;
        }
        true
    }

    pub(crate) fn home_arrived(
        &mut self,
        context: &mut Context,
        section: Section,
        outcome: &TaskOutcome,
    ) {
        match outcome {
            TaskOutcome::Completed(bytes) => {
                if self.keep_home(section, bytes) && bytes.len() <= 200 * 1024 {
                    context.store().cache(self.home_key(section), bytes.clone());
                }
            }
            TaskOutcome::Failed(error) => {
                // Nothing came: Home shows what is on this Kobo without it.
                if section == Section::Reading {
                    self.lists.reading_loaded = true;
                } else {
                    self.lists.recent_loaded = true;
                }
                self.failed(context, *error);
            }
            TaskOutcome::Cancelled => {}
        }
    }

    /// Whether a book is listed: audiobooks are left out until asked for.
    pub(crate) fn listed(&self, entry: &Entry) -> bool {
        self.settings.audiobooks || entry.format != crate::model::Format::Audio
    }

    /// The books of one part of Home, in the order they are shown.
    pub(crate) fn section_books(&self, section: Section) -> Vec<Entry> {
        let mut books: Vec<Entry> = match section {
            // What the server says is being read, then anything else this
            // app knows is: a book marked as reading in the library, and a
            // kept book with a place in it. The server only lists a book it
            // has a reading time for, so on its own it can leave this empty
            // while the owner is half way through something, and offline it
            // has nothing to say at all.
            Section::Reading => {
                let mut books = self.lists.reading.clone();
                let more = self
                    .listing
                    .entries
                    .iter()
                    .filter(|entry| entry.status == Status::Reading)
                    .cloned()
                    .chain(
                        self.section_books(Section::Device)
                            .into_iter()
                            .filter(|entry| entry.tenths.is_some()),
                    );
                for entry in more {
                    if !books.iter().any(|held| held.id == entry.id) {
                        books.push(entry);
                    }
                }
                // Latest read on this Kobo first; the rest in the order above.
                books.sort_by_key(|entry| {
                    self.recent
                        .iter()
                        .position(|id| *id == entry.id)
                        .unwrap_or(usize::MAX)
                });
                books
            }
            Section::Recent => self.lists.recent.clone(),
            Section::Device => self
                .offline
                .books()
                .iter()
                .map(|book| {
                    let mut entry = Entry {
                        id: book.id,
                        title: book.title.clone(),
                        authors: book.authors.clone(),
                        format: crate::model::Format::Epub,
                        file_id: book.file_id,
                        size_kb: u64::try_from(book.weight() / 1024).unwrap_or(0),
                        tenths: (book.tenths > 0).then_some(book.tenths),
                        ..Entry::default()
                    };
                    if entry.tenths.is_some() {
                        entry.status = Status::Reading;
                    }
                    entry
                })
                .collect(),
            Section::Unread => self
                .listing
                .entries
                .iter()
                .filter(|entry| entry.status == Status::Unread)
                .take(12)
                .cloned()
                .collect(),
        };
        if section != Section::Device {
            books.retain(|entry| self.listed(entry));
        }
        for entry in &mut books {
            self.overlay(entry);
        }
        books
    }

    /// A book the app has on one of its lists, by id.
    pub(crate) fn find_entry(&self, id: u64) -> Option<Entry> {
        self.listing
            .entries
            .iter()
            .chain(&self.shelf.entries)
            .chain(&self.lists.reading)
            .chain(&self.lists.recent)
            .find(|entry| entry.id == id)
            .cloned()
            .or_else(|| {
                self.section_books(Section::Device)
                    .into_iter()
                    .find(|entry| entry.id == id)
            })
    }

    /// The first page as it was last time, if nothing newer has come yet.
    pub(crate) fn cached_listing(&mut self, result: &StoreResult) {
        let StoreResult::Loaded {
            value: Some(bytes), ..
        } = result
        else {
            return;
        };
        if self.listing.loaded || !self.listing.entries.is_empty() {
            return;
        }
        let Ok(parsed) = api::parse_page(bytes) else {
            return;
        };
        let mut entries = parsed.entries;
        for entry in &mut entries {
            self.overlay(entry);
        }
        self.listing.entries = entries;
        self.listing.next = 1;
        self.listing.more = parsed.more;
        self.listing.total = parsed.total;
        self.listing.loaded = true;
    }

    /// Asks for one page of the library under the filter that is set.
    pub(crate) fn load_page(&mut self, context: &mut Context, page: u32) {
        self.cancel(
            context,
            |a| matches!(a, Awaiting::Page(held) if *held >= page),
        );
        let task = api::page(self.server(), page, self.library_id, self.query.as_deref());
        self.spawn(context, task, Awaiting::Page(page));
    }

    /// Fetches the next page of the library when the owner is within three pages
    /// of the end of what is held, so the list simply goes on as it is paged
    /// through. A page that failed to come waits to be asked for.
    pub(crate) fn autoload(&mut self, context: &mut Context) {
        if self.listing.more
            && !self.listing.stalled
            && self.tab == Tab::Library
            && self.current() == View::Home
            && self.signed_in()
            && self.page + 3 >= self.pages
            && !self.has(|a| matches!(a, Awaiting::Page(_)))
        {
            let next = self.listing.next;
            self.load_page(context, next);
        }
    }

    /// What is true locally about a book wins over what the server last said,
    /// until the server has been told.
    fn overlay(&self, entry: &mut Entry) {
        if let Some(status) = self.pending.status_of(entry.id) {
            entry.status = status;
        }
        if let Some(tenths) = self.pending.progress_of(entry.id) {
            entry.tenths = Some(tenths);
            if entry.status == Status::Unread && tenths > 0 {
                entry.status = Status::Reading;
            }
        }
    }

    pub(crate) fn me_arrived(&mut self, context: &mut Context, outcome: &TaskOutcome) {
        match outcome {
            TaskOutcome::Completed(bytes) => {
                if let Ok(name) = api::parse_me(bytes) {
                    self.user = name;
                }
            }
            TaskOutcome::Failed(error) => self.failed(context, *error),
            TaskOutcome::Cancelled => {}
        }
    }

    pub(crate) fn libraries_arrived(&mut self, context: &mut Context, outcome: &TaskOutcome) {
        match outcome {
            TaskOutcome::Completed(bytes) => {
                if let Ok(libraries) = api::parse_libraries(bytes) {
                    self.libraries = libraries;
                }
            }
            TaskOutcome::Failed(error) => self.failed(context, *error),
            TaskOutcome::Cancelled => {}
        }
    }

    /// A failure that was not asked for by a tap: the app says it once.
    fn failed(&mut self, context: &mut Context, error: TaskError) {
        if error != TaskError::Unauthorized {
            self.unreachable = true;
        }
        if self.notice.is_none() {
            self.say_error(context, error, "Could not sync.");
        }
    }

    pub(crate) fn page_arrived(&mut self, context: &mut Context, page: u32, outcome: &TaskOutcome) {
        let TaskOutcome::Completed(bytes) = outcome else {
            if let TaskOutcome::Failed(error) = outcome {
                self.listing.loaded = true;
                self.listing.stalled = true;
                self.failed(context, *error);
            }
            return;
        };
        let parsed = match api::parse_page(bytes) {
            Ok(parsed) => parsed,
            Err(error) => {
                self.notice = Some((BannerLevel::Error, error.message().into()));
                self.listing.loaded = true;
                self.listing.stalled = true;
                return;
            }
        };
        self.unreachable = false;
        self.listing.stalled = false;
        let mut fresh = parsed.entries;
        for entry in &mut fresh {
            self.overlay(entry);
        }
        if page == 0 {
            self.listing.entries = fresh;
            self.page = 0;
        } else {
            for entry in fresh {
                if self.listing.entries.iter().all(|held| held.id != entry.id)
                    && self.listing.entries.len() < MAX_ENTRIES
                {
                    self.listing.entries.push(entry);
                }
            }
        }
        if page == 0
            && self.query.is_none()
            && self.library_id.is_none()
            && bytes.len() <= 200 * 1024
        {
            context.store().cache(self.list_key(), bytes.clone());
        }
        self.listing.next = page + 1;
        self.listing.more = parsed.more && self.listing.entries.len() < MAX_ENTRIES;
        self.listing.total = parsed.total;
        self.listing.loaded = true;
    }

    pub(crate) fn shelves_arrived(&mut self, context: &mut Context, outcome: &TaskOutcome) {
        match outcome {
            TaskOutcome::Completed(bytes) => match api::parse_shelves(bytes) {
                Ok(shelves) => {
                    self.shelves = shelves;
                    self.shelves_loaded = true;
                }
                Err(error) => self.notice = Some((BannerLevel::Error, error.message().into())),
            },
            TaskOutcome::Failed(error) => {
                self.shelves_loaded = true;
                self.failed(context, *error);
            }
            TaskOutcome::Cancelled => {}
        }
    }

    pub(crate) fn shelf_arrived(&mut self, context: &mut Context, id: u64, outcome: &TaskOutcome) {
        if self.shelf.id != id {
            return;
        }
        match outcome {
            TaskOutcome::Completed(bytes) => match api::parse_books(bytes) {
                Ok(mut entries) => {
                    for entry in &mut entries {
                        self.overlay(entry);
                    }
                    self.shelf.entries = entries;
                    self.shelf.loaded = true;
                }
                Err(error) => {
                    self.shelf.loaded = true;
                    self.notice = Some((BannerLevel::Error, error.message().into()));
                }
            },
            TaskOutcome::Failed(error) => {
                self.shelf.loaded = true;
                self.failed(context, *error);
            }
            TaskOutcome::Cancelled => {}
        }
    }

    pub(crate) fn detail_arrived(&mut self, context: &mut Context, id: u64, outcome: &TaskOutcome) {
        let TaskOutcome::Completed(bytes) = outcome else {
            if let TaskOutcome::Failed(error) = outcome {
                // Offline, the list's own details are what there is.
                if *error == TaskError::Unauthorized {
                    self.sign_in_lost(context);
                }
            }
            return;
        };
        let Ok(mut full) = api::parse_detail(bytes) else {
            return;
        };
        self.overlay(&mut full);
        if self.book.as_ref().is_some_and(|book| book.id == id) {
            self.book = Some(full);
        }
    }

    // --- Changes the owner makes ---------------------------------------------------

    /// Applies a local change to every copy of a book that is on screen or
    /// waiting to be.
    pub(crate) fn patch(&mut self, id: u64, apply: impl Fn(&mut Entry)) {
        for entry in self
            .listing
            .entries
            .iter_mut()
            .chain(self.shelf.entries.iter_mut())
            .chain(self.lists.reading.iter_mut())
            .chain(self.lists.recent.iter_mut())
            .chain(self.book.iter_mut())
            .filter(|entry| entry.id == id)
        {
            apply(entry);
        }
    }

    fn set_status(&mut self, context: &mut Context, id: u64, status: Status) {
        if !self.change(context, id, Change::Status(status)) {
            return;
        }
        self.patch(id, |entry| {
            entry.status = status;
            if status == Status::Unread {
                entry.tenths = None;
            }
        });
        self.notice = Some((
            BannerLevel::Success,
            format!("Marked as {}.", status.label().to_lowercase()),
        ));
    }

    pub(crate) fn reset_progress(&mut self, context: &mut Context, id: u64) {
        if !self.change(context, id, Change::Reset) {
            return;
        }
        self.patch(id, |entry| {
            entry.status = Status::Unread;
            entry.tenths = None;
        });
        self.notice = Some((BannerLevel::Success, "Progress reset.".into()));
    }

    /// A search, typed. Nothing typed clears it.
    pub(crate) fn search_for(&mut self, context: &mut Context, text: &str) {
        let query: String = text
            .chars()
            .filter(|c| !c.is_control())
            .take(MAX_QUERY)
            .collect();
        let query = query.trim().to_owned();
        self.query = (!query.is_empty()).then_some(query);
        self.tab = Tab::Library;
        self.view = None;
        self.page = 0;
        self.notice = None;
        self.load_page(context, 0);
    }

    // --- Taps -----------------------------------------------------------------------

    /// Opens the screen of one book.
    pub(crate) fn open_book(&mut self, context: &mut Context, mut entry: Entry) {
        self.overlay(&mut entry);
        let id = entry.id;
        self.menu = None;
        self.status_menu = false;
        self.book_from = Some(self.current());
        self.list_page = self.page;
        self.view = Some(View::Book);
        self.notice = None;
        self.book = Some(entry);
        if self.settings.covers {
            let server = self.server().to_owned();
            self.thumbs.want_cover(context, &server, id);
        }
        self.cancel(context, |a| matches!(a, Awaiting::Detail(_)));
        let task = api::detail(self.server(), id);
        self.spawn(context, task, Awaiting::Detail(id));
    }

    fn leave_book(&mut self, context: &mut Context) {
        self.thumbs.drop_cover(context);
        self.cancel(context, |a| matches!(a, Awaiting::Detail(_)));
        self.view = match self.book_from.take() {
            Some(View::Shelf) => Some(View::Shelf),
            _ => None,
        };
        self.book = None;
        self.status_menu = false;
        self.notice = None;
        self.page = self.list_page;
    }

    /// A tap on a screen of lists: a tab, a row, a page turn, the bar.
    pub(crate) fn list_action(&mut self, context: &mut Context, action: ActionId) {
        // The menu behind the three dots closes on whatever is tapped next; a
        // tap outside it, which arrives as back, is all that closes it then.
        let menu_was_open = std::mem::take(&mut self.bar_menu);
        if action == action_id("bar-menu") {
            self.bar_menu = !menu_was_open;
            return;
        }
        if action == ActionId::BACK && menu_was_open {
            return;
        }
        if self.select_action(context, action) {
            return;
        }
        if action == ActionId::BACK {
            if self.menu.take().is_none() {
                if self.current() == View::Shelf {
                    self.view = None;
                    self.page = 0;
                    self.notice = None;
                } else if self.home_open.take().is_some() {
                    self.page = 0;
                }
            }
        } else if action == action_id("previous") {
            self.page = self.page.saturating_sub(1);
        } else if action == action_id("next") {
            // At the end of a list whose next page failed, turning on asks again.
            if self.page + 1 >= self.pages && self.listing.stalled {
                self.listing.stalled = false;
            }
            self.page = self
                .page
                .saturating_add(1)
                .min(self.pages.saturating_sub(1));
        } else if action == action_id("view") {
            self.toggle_grid(context);
        } else if action == action_id("keep-shelf") && self.current() == View::Shelf {
            self.toggle_kept_shelf(context);
        } else if action == action_id("sync") || action == action_id("refresh") {
            self.sync(context);
        } else if action == action_id("retry-save") || action == action_id("offline-reload") {
            self.retry(context, "offline-reload");
        } else if action == action_id("offline-save") {
            self.retry(context, "offline-save");
        } else if action == action_id("search") {
            self.searching = true;
            self.search = kobo_sdk::keyboard::TextEntry::new();
            self.search
                .open_with(self.query.clone().unwrap_or_default());
        } else if action == action_id("clear-search") {
            self.query = None;
            self.notice = None;
            self.page = 0;
            self.load_page(context, 0);
        } else if action == action_id("audiobooks") {
            self.settings.audiobooks = !self.settings.audiobooks;
            self.page = 0;
            context
                .store()
                .save(crate::settings::KEY, self.settings.encode());
        } else if action == action_id("customise") {
            self.view = Some(View::Customise);
            self.menu = None;
            self.home_open = None;
            self.page = 0;
        } else if action == action_id("words") {
            self.open_words();
        } else if action == action_id("libraries") {
            self.view = Some(View::Libraries);
            self.page = 0;
        } else if action == action_id("more") {
            self.listing.stalled = false;
            if self.listing.more && !self.has(|a| matches!(a, Awaiting::Page(_))) {
                let next = self.listing.next;
                self.load_page(context, next);
            }
        } else if self.current() == View::Home {
            self.home_action(context, action);
        } else {
            self.row_action(context, action);
        }
    }

    fn home_action(&mut self, context: &mut Context, action: ActionId) {
        if let Some(tab) = Tab::ORDER
            .into_iter()
            .find(|tab| action == action_id(tab.action()))
        {
            self.tab = tab;
            self.page = 0;
            self.menu = None;
            self.home_open = None;
            self.leave_select();
            self.notice = None;
            if tab == Tab::Shelves && !self.shelves_loaded && !self.has(|a| *a == Awaiting::Shelves)
            {
                let task = api::shelves(self.server());
                self.spawn(context, task, Awaiting::Shelves);
            }
            return;
        }
        if self.tab == Tab::Home {
            // A tap on the name of a part of Home opens all of it.
            if let Some(section) = Section::ALL
                .into_iter()
                .find(|section| action == action_id(&format!("home-{}", section.index())))
            {
                self.home_open = Some(section);
                self.page = 0;
                return;
            }
        }
        match self.tab {
            Tab::Account => self.account_action(context, action),
            Tab::Downloaded => self.downloaded_action(context, action),
            Tab::Shelves => {
                let opened = self
                    .shelves
                    .iter()
                    .find(|shelf| action == action_id(&format!("shelf-{}", shelf.id)))
                    .cloned();
                if let Some(shelf) = opened {
                    self.open_shelf(context, shelf.id, &shelf.name);
                }
            }
            Tab::Home | Tab::Library => self.row_action(context, action),
        }
    }

    fn open_shelf(&mut self, context: &mut Context, id: u64, name: &str) {
        self.shelf = crate::OpenShelf {
            id,
            name: name.to_owned(),
            entries: Vec::new(),
            loaded: false,
        };
        self.view = Some(View::Shelf);
        self.page = 0;
        self.notice = None;
        self.cancel(context, |a| matches!(a, Awaiting::ShelfBooks(_)));
        let task = api::shelf_books(self.server(), id);
        self.spawn(context, task, Awaiting::ShelfBooks(id));
    }

    /// A tap on one of the books of the library or of a shelf.
    fn row_action(&mut self, context: &mut Context, action: ActionId) {
        let entry = self
            .listing
            .entries
            .iter()
            .chain(&self.shelf.entries)
            .chain(&self.lists.reading)
            .chain(&self.lists.recent)
            .map(|entry| entry.id)
            .chain(self.offline.books().iter().map(|book| book.id))
            .find(|id| action == action_id(&format!("book-{id}")))
            .and_then(|id| self.find_entry(id));
        if let Some(entry) = entry {
            self.open_book(context, entry);
        }
    }

    /// A tap on the Downloaded tab, or on the same books when signed out.
    pub(crate) fn downloaded_action(&mut self, context: &mut Context, action: ActionId) {
        let books: Vec<u64> = self.offline.books().iter().map(|book| book.id).collect();
        for id in books {
            if action == action_id(&format!("dl-{id}")) {
                self.open_downloaded(context, id);
                return;
            }
            if action == action_id(&format!("menu-{id}")) {
                self.menu = Some(id);
                return;
            }
            // A cover in the grid opens the book's page, as it does elsewhere.
            if action == action_id(&format!("book-{id}")) {
                self.menu = Some(id);
                self.downloaded_action(context, action_id("details"));
                return;
            }
        }
        let Some(id) = self.menu else {
            return;
        };
        if action == action_id("details") {
            self.menu = None;
            if let Some(book) = self.offline.books().iter().find(|book| book.id == id) {
                let entry = Entry {
                    id,
                    title: book.title.clone(),
                    authors: book.authors.clone(),
                    format: crate::model::Format::Epub,
                    file_id: book.file_id,
                    size_kb: u64::try_from(book.weight() / 1024).unwrap_or(0),
                    tenths: (book.tenths > 0).then_some(book.tenths),
                    ..Entry::default()
                };
                self.open_book(context, entry);
            }
        } else if action == action_id("remove") {
            self.menu = None;
            self.confirm = Some(Confirm::Remove(id));
        }
    }

    fn open_downloaded(&mut self, context: &mut Context, id: u64) {
        if self.offline.is_damaged(id) && self.signed_in() {
            // A damaged copy is mended from the book's own screen.
            self.menu = Some(id);
            self.downloaded_action(context, action_id("details"));
            self.notice = Some((
                BannerLevel::Attention,
                "This saved copy is damaged. Download the book again.".into(),
            ));
            return;
        }
        self.reading_from = None;
        self.notice = Some(match self.offline.open_kept(context, id) {
            Some(reason) => (BannerLevel::Attention, reason.into()),
            None => (BannerLevel::Info, "Opening the saved book…".into()),
        });
    }

    fn account_action(&mut self, context: &mut Context, action: ActionId) {
        if action == action_id("sign-out") {
            self.confirm = Some(Confirm::SignOut);
        } else if action == action_id("change-server") {
            self.confirm = Some(Confirm::ChangeServer);
        } else if action == action_id("opt-grid") {
            self.toggle_grid(context);
        } else if action == action_id("opt-covers") {
            self.settings.covers = !self.settings.covers;
            if !self.settings.covers {
                self.thumbs.clear(context);
            }
            context
                .store()
                .save(crate::settings::KEY, self.settings.encode());
        }
    }

    /// Switches the books between a list and a grid, and remembers it.
    fn toggle_grid(&mut self, context: &mut Context) {
        self.settings.grid = !self.settings.grid;
        self.page = 0;
        context
            .store()
            .save(crate::settings::KEY, self.settings.encode());
    }

    /// A tap on the screen that says which parts of Home are shown: a row
    /// shows or hides its part, and its menu moves it.
    pub(crate) fn customise_action(&mut self, context: &mut Context, action: ActionId) {
        let save = |app: &Self, context: &mut Context| {
            context
                .store()
                .save(crate::settings::KEY, app.settings.encode());
        };
        if action == ActionId::BACK {
            if self.menu.take().is_none() {
                self.view = None;
                self.page = 0;
            }
            return;
        }
        for section in Section::ALL {
            let n = u64::from(section.index());
            if action == action_id(&format!("sec-{n}")) {
                self.settings.toggle_section(section);
                save(self, context);
                return;
            }
            if action == action_id(&format!("menu-{n}")) {
                self.menu = Some(n);
                return;
            }
            if self.menu == Some(n) {
                if let Some(span) =
                    (1..=3u8).find(|span| action == action_id(&format!("sec-span-{span}")))
                {
                    self.settings.set_span(section, span);
                    self.menu = None;
                    save(self, context);
                    return;
                }
                let moved = action == action_id("sec-up");
                if moved || action == action_id("sec-down") {
                    self.settings.shift_section(section, moved);
                    self.menu = None;
                    save(self, context);
                    return;
                }
            }
        }
    }

    /// A tap on the libraries the list can be narrowed to.
    pub(crate) fn libraries_action(&mut self, context: &mut Context, action: ActionId) {
        let choice = if action == action_id("lib-all") {
            Some(None)
        } else {
            self.libraries
                .iter()
                .find(|library| action == action_id(&format!("lib-{}", library.id)))
                .map(|library| Some(library.id))
        };
        if let Some(library) = choice {
            self.library_id = library;
            self.view = None;
            self.tab = Tab::Library;
            self.page = 0;
            self.notice = None;
            self.load_page(context, 0);
        } else if action == ActionId::BACK {
            self.view = None;
            self.page = 0;
        } else if action == action_id("previous") {
            self.page = self.page.saturating_sub(1);
        } else if action == action_id("next") {
            self.page = self
                .page
                .saturating_add(1)
                .min(self.pages.saturating_sub(1));
        }
    }

    /// A tap on one book's own screen.
    pub(crate) fn book_action(&mut self, context: &mut Context, action: ActionId) {
        let Some(book) = self.book.clone() else {
            self.view = None;
            return;
        };
        if action == ActionId::BACK {
            if self.status_menu {
                self.status_menu = false;
            } else {
                self.leave_book(context);
            }
            return;
        }
        let working = self.offline.working_on(book.id);
        if action == action_id("cancel") {
            self.offline.cancel(context);
            return;
        }
        if action == action_id("pause") {
            let event = self.offline.pause(context);
            self.offline_event(context, event);
            return;
        }
        if working {
            return;
        }
        if action == action_id("quality") {
            self.settings.quality = self.settings.quality.next();
            self.offline.quality = self.settings.quality;
            context
                .store()
                .save(crate::settings::KEY, self.settings.encode());
        } else if action == action_id("status") {
            self.status_menu = !self.status_menu;
        } else if action == action_id("reset") {
            self.status_menu = false;
            self.confirm = Some(Confirm::Reset(book.id));
        } else if self.status_menu {
            self.status_menu = false;
            if action == action_id("st-unread") {
                self.set_status(context, book.id, Status::Unread);
            } else if action == action_id("st-reading") {
                self.set_status(context, book.id, Status::Reading);
            } else if action == action_id("st-read") {
                self.set_status(context, book.id, Status::Read);
            }
        } else if action == action_id("read") {
            self.read_book(context, &book);
        } else if action == action_id("download") {
            let server = self.server().to_owned();
            if let Some(reason) = self.offline.begin(context, &server, &book, Goal::Keep) {
                self.notice = Some((BannerLevel::Attention, reason.into()));
            } else {
                self.notice = None;
            }
        } else if action == action_id("remove") {
            self.confirm = Some(Confirm::Remove(book.id));
        } else if action == action_id("retry-save") {
            self.retry(context, "offline-save");
        }
    }

    fn read_book(&mut self, context: &mut Context, book: &Entry) {
        self.reading_from = Some(View::Book);
        let reason = if self.offline.has(book.id) && !self.offline.is_damaged(book.id) {
            self.offline.open_kept(context, book.id)
        } else {
            let server = self.server().to_owned();
            self.offline.begin(context, &server, book, Goal::Read)
        };
        self.notice = Some(match reason {
            Some(reason) => (BannerLevel::Attention, reason.into()),
            None => (BannerLevel::Info, "Opening the book…".into()),
        });
    }
}
