//! Every screen the app draws, built from state alone.
//!
//! The panel is small and the owner may have raised the text size, so each
//! screen that carries more than a list is built at several levels of detail
//! and the first that the layout check accepts is the one drawn: every control
//! stays, the facts and notes go first.

use crate::{
    model::{self, Entry, Status},
    offline::Offline,
    settings::Section,
    thumbs::Shape,
    App, Auth, Confirm, Row, Tab, View,
};
use kobo_sdk::{
    BandAlign, BannerLevel, Chrome, Context, Glyph, Position, RowLead, RowState, Screen,
    ScreenBuilder, SlotWidth, Space, Tile, TileShape, TileState,
};

/// The first of the builds `build` draws that fits.
pub(crate) fn fit(context: &Context, last: u8, build: impl Fn(u8) -> Screen) -> Screen {
    let metrics = context.metrics();
    let chrome = Chrome::measuring(true);
    (0..last)
        .map(&build)
        .find(|screen| screen.diagnostics(&metrics, &chrome).issues.is_empty())
        .unwrap_or_else(|| build(last))
}

impl App {
    /// Draws whatever the state calls for.
    pub(crate) fn show(&mut self, context: &mut Context) {
        self.note_reading(context);
        // Every change comes through here, so the next book of a batch
        // starts as soon as the one before is saved, whatever saved it.
        self.pump_batch(context);
        self.thumbs.set_shape(
            context,
            // Home is always covers in a grid, so it wants the big ones.
            if self.settings.grid || self.tab == Tab::Home {
                Shape::Grid
            } else {
                Shape::List
            },
        );
        let (mut screen, mut pages) = self.build(context);
        // Covers for the books on this page and the next, and none when a
        // list is not what is on screen. A book without a cover yet gets a
        // card with its title, which means drawing the screen again.
        let ids = self.shown.take();
        let ahead = self.ahead.take();
        if !ids.is_empty() && self.signed_in() {
            let named: Vec<(u64, String, String)> = ids
                .iter()
                .filter_map(|id| {
                    self.find_entry(*id)
                        .map(|entry| (*id, entry.title, entry.authors))
                })
                .collect();
            let server = self.server().to_owned();
            if self
                .thumbs
                .show(context, &server, self.settings.covers, &named, &ahead)
            {
                (screen, pages) = self.build(context);
                self.shown.take();
                self.ahead.take();
            }
        }
        self.thumbs.next(context);
        self.pages = pages;
        self.page = self.page.min(pages.saturating_sub(1));
        self.autoload(context);
        let own_back = self.entering
            || self.searching
            || self.guest
            || self.login.stage != crate::login::Stage::Closed
            || (self.signed_in()
                && (self.current() != View::Home
                    || (self.tab == Tab::Home && self.home_open.is_some())
                    || self.menu.is_some()
                    || self.bar_menu
                    || self.confirm.is_some()
                    || self.status_menu))
            || self.light_open;
        context.set_screen(screen.with_own_back(own_back));
    }

    fn build(&self, context: &Context) -> (Screen, usize) {
        self.shown.borrow_mut().clear();
        self.ahead.borrow_mut().clear();
        if self.entering {
            return (self.server_screen(), 1);
        }
        if self.searching {
            return (self.search_screen(), 1);
        }
        if self.offline.is_open() {
            return (self.reading_screen(), 1);
        }
        if !self.signed_in() {
            if self.login.stage != crate::login::Stage::Closed {
                return (self.login_screen(context), 1);
            }
            return if self.guest {
                self.guest_screen(context)
            } else {
                (self.sign_in_screen(context), 1)
            };
        }
        if self.confirm.is_some() {
            return (self.confirmation(), 1);
        }
        match self.current() {
            View::Home => self.home(context),
            View::Book if self.status_menu => (self.status_screen(), 1),
            View::Book => (self.book_screen(context), 1),
            View::Reading => (self.reading_screen(), 1),
            View::Libraries => self.libraries_screen(context),
            View::Shelf => self.shelf_screen(context),
            View::Customise => self.customise_screen(context),
            View::Words => self.words_screen(context),
            View::Dictionaries => self.dictionaries_screen(context),
        }
    }

    // --- Pieces ----------------------------------------------------------------

    /// What waits on the owner or went wrong, above the content.
    pub(crate) fn banner(&self, screen: ScreenBuilder) -> ScreenBuilder {
        let retry = if self.pending.failed {
            Some("retry-save")
        } else {
            self.offline.standing().map(|(_, action, _)| action)
        };
        let standing = self.offline.standing();
        match (self.notice(), retry) {
            (Some((level, notice)), Some(action)) => screen.banner(level, notice).banner_action(
                action,
                standing.map_or("Retry saving", |(_, _, label)| label),
            ),
            (Some((level, notice)), None) => screen.banner(level, notice),
            (None, Some(action)) => screen
                .banner(
                    BannerLevel::Error,
                    standing.map_or(
                        "Some changes are not saved on this Kobo.",
                        |(text, _, _)| text,
                    ),
                )
                .banner_action(
                    action,
                    standing.map_or("Retry saving", |(_, _, label)| label),
                ),
            (None, None) => match &self.batch {
                Some(batch) => {
                    let (at, total) = batch.place();
                    screen
                        .banner(
                            BannerLevel::Info,
                            format!("Downloading book {at} of {total}\u{2026}"),
                        )
                        .banner_action("batch-stop", "Stop")
                }
                None => screen,
            },
        }
    }

    fn nav(screen: ScreenBuilder, tab: Tab) -> ScreenBuilder {
        screen.nav_bar_marked(
            Tab::ORDER.iter().position(|t| *t == tab),
            Tab::ORDER.map(|t| (t.action(), t.label(), t.glyph())),
        )
    }

    fn book_row(&self, entry: &Entry) -> Row {
        Row {
            action: format!("book-{}", entry.id),
            title: entry.title.clone(),
            summary: entry.summary(),
            glyph: if entry.status == Status::Read {
                Glyph::Check
            } else {
                Glyph::Book
            },
            menu: String::new(),
            cover: self.settings.covers.then_some(entry.id),
        }
    }

    /// The last row of a list that goes on: the way to the rest of it, or,
    /// when it ends, the way to start it over.
    ///
    /// While the list goes on there is none: the next page is fetched as the
    /// owner nears the end, and only a page that failed to come is offered.
    fn tail_row(&self) -> Option<Row> {
        let (action, title, glyph) = if !self.listing.more {
            ("refresh", "Refresh the list", Glyph::Refresh)
        } else if self.listing.stalled {
            ("more", "Load more", Glyph::Plus)
        } else {
            return None;
        };
        Some(Row {
            action: action.into(),
            title: title.into(),
            summary: String::new(),
            glyph,
            menu: String::new(),
            cover: None,
        })
    }

    fn downloaded_rows(&self) -> Vec<Row> {
        self.offline
            .books()
            .iter()
            .map(|book| {
                let mut parts = Vec::new();
                if !book.authors.is_empty() {
                    parts.push(book.authors.clone());
                }
                if self.offline.is_damaged(book.id) {
                    parts.push("Needs a new download".into());
                } else {
                    if book.tenths > 0 {
                        parts.push(format!("{}%", book.tenths / 10));
                    }
                    parts.push(model::size_words(
                        u64::try_from(book.weight() / 1024).unwrap_or(0),
                    ));
                }
                Row {
                    action: format!("dl-{}", book.id),
                    title: book.title.clone(),
                    summary: parts.join(" - "),
                    glyph: Glyph::Book,
                    menu: format!("menu-{}", book.id),
                    cover: None,
                }
            })
            .collect()
    }

    /// A paged list under whatever `prefix` builds, with the open row menu.
    /// Also says how many pages the list has.
    #[allow(clippy::too_many_lines)]
    pub(crate) fn list(
        &self,
        context: &Context,
        prefix: impl Fn() -> ScreenBuilder,
        rows: &[Row],
        nav_bar: bool,
    ) -> (ScreenBuilder, usize) {
        // A row with a cover leads with a wider column than a glyph does, so
        // its words are clamped to what is left of the row, not to a glyph's.
        let metrics = context.metrics();
        let any_menu = rows.iter().any(|row| !row.menu.is_empty());
        let beside_cover = {
            let area = metrics.prose_area(true, nav_bar);
            let mark = if any_menu {
                metrics.touch_target_default()
            } else {
                0
            };
            (kobo_ui::cover_row_text_width(&metrics, area) - mark).max(1)
        };
        let clamp = |text: &str, size, lines| {
            kobo_ui::with_text_scale(metrics.text_scale, || {
                kobo_ui::clamp_lines(text, beside_cover, size, lines)
            })
        };
        let any_cover = rows.iter().any(|row| row.cover.is_some());
        let clamped: Vec<(String, String)> = rows
            .iter()
            .map(|row| {
                if any_cover {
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
        // narrower than a cover's, so a title that wraps at the real width can
        // look one line shorter to it and the page would overflow. Hard line
        // breaks at the real width make it count the lines drawn.
        let measured: Vec<(String, String)> = if any_cover {
            kobo_ui::with_text_scale(metrics.text_scale, || {
                let broken =
                    |text: &str, size| kobo_ui::wrap_text(text, beside_cover, size).join("\n");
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
            &self.select_foot(prefix()).build(),
        );
        if pages.is_empty() {
            pages.push(Vec::new());
        }
        let page = self.page.min(pages.len() - 1);
        let shown = &pages[page];
        *self.shown.borrow_mut() = shown.iter().filter_map(|&row| rows[row].cover).collect();
        *self.ahead.borrow_mut() = pages
            .get(page + 1)
            .map(|next| next.iter().filter_map(|&row| rows[row].cover).collect())
            .unwrap_or_default();
        self.page_books.replace(
            shown
                .iter()
                .filter_map(|&row| rows[row].action.strip_prefix("book-")?.parse().ok())
                .collect(),
        );
        let lead = |row: usize| {
            rows[row].cover.map_or_else(
                || RowLead::Icon(rows[row].glyph),
                |id| self.thumbs.lead(id, rows[row].glyph),
            )
        };
        let mut screen = if self.selecting_books() {
            let books = self.page_books.borrow();
            let screen = prefix().checked_rows(shown.iter().zip(books.iter()).map(|(&row, id)| {
                // A book already on this Kobo keeps its cover and no box.
                let state = if self.offline.has(*id) {
                    RowState::Open
                } else if self.chosen.contains(id) {
                    RowState::Checked
                } else {
                    RowState::Unchecked
                };
                (
                    rows[row].action.clone(),
                    clamped[row].0.clone(),
                    clamped[row].1.clone(),
                    lead(row),
                    state,
                )
            }));
            self.select_foot(screen.fill())
        } else {
            prefix().rows_with_menu(shown.iter().map(|&row| {
                (
                    rows[row].action.clone(),
                    clamped[row].0.clone(),
                    clamped[row].1.clone(),
                    lead(row),
                    rows[row].menu.clone(),
                )
            }))
        };
        // The menu belongs to the row that opened it, and only while that row
        // is on the page being drawn.
        if let Some(open) = self.menu {
            let anchor = format!("menu-{open}");
            if shown.iter().any(|&row| rows[row].menu == anchor) {
                screen = screen.row_overflow(anchor, true, self.menu_items());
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

    /// What the menu on a downloaded book offers, or on a part of Home.
    fn menu_items(&self) -> Vec<(&'static str, &'static str, Glyph)> {
        if self.current() == View::Customise {
            return vec![
                ("sec-up", "Move up", Glyph::Previous),
                ("sec-down", "Move down", Glyph::Next),
                ("sec-span-1", "One column wide", Glyph::Settings),
                ("sec-span-2", "Two columns wide", Glyph::Settings),
                ("sec-span-3", "Three columns wide", Glyph::Settings),
            ];
        }
        let mut items = Vec::new();
        if self.signed_in() {
            items.push(("details", "Book details", Glyph::Book));
        }
        items.push(("remove", "Remove from this Kobo", Glyph::Trash));
        items
    }

    // --- Home ---------------------------------------------------------------------

    fn home_prefix(&self, title: String) -> ScreenBuilder {
        self.banner(ScreenBuilder::new("grimmory").top_bar(title))
    }

    /// The light, as an icon in a bar with room for one. The popover hangs
    /// off it when open.
    pub(crate) fn light_glyph(&self, screen: ScreenBuilder) -> ScreenBuilder {
        self.light_popover(
            screen.top_bar_glyph("light", "Light", Glyph::Light),
            "light",
        )
    }

    /// The brightness and warmth of the front light, over whatever screen,
    /// hanging off `anchor`: the light icon, or the three dots on a bar whose
    /// two places are taken.
    pub(crate) fn light_popover(&self, screen: ScreenBuilder, anchor: &str) -> ScreenBuilder {
        if !self.light_open {
            return screen;
        }
        let (light, warmth) = (self.light.unwrap_or(0), self.warmth);
        screen.popover(anchor, move |popover| {
            let popover = popover
                .stepper(
                    format!("Brightness {light}%"),
                    "light-dim",
                    Glyph::Minus,
                    "light-brighten",
                    Glyph::Plus,
                )
                .stepper_ends(light > 0, light < 100);
            // A light with no warm bank says nothing about warmth, so it
            // offers none.
            match warmth {
                Some(warmth) => popover
                    .stepper(
                        format!("Warmth {warmth}%"),
                        "light-cooler",
                        Glyph::Minus,
                        "light-warmer",
                        Glyph::Plus,
                    )
                    .stepper_ends(warmth > 0, warmth < 100),
                None => popover,
            }
        })
    }

    fn home(&self, context: &Context) -> (Screen, usize) {
        match self.tab {
            Tab::Home => self.home_tab(context),
            Tab::Account => (self.account(context), 1),
            Tab::Library => self.library_tab(context),
            Tab::Shelves => self.shelves_tab(context),
            Tab::Downloaded => self.downloaded_tab(context),
        }
    }

    fn library_title(&self) -> String {
        if let Some(library) = self
            .library_id
            .and_then(|id| self.libraries.iter().find(|library| library.id == id))
        {
            return library.name.clone();
        }
        "Library".into()
    }

    fn library_prefix(&self) -> ScreenBuilder {
        if self.selecting_books() {
            return self.home_prefix("Select books".into()).top_bar_glyph(
                "select-done",
                "Done",
                Glyph::Close,
            );
        }
        let screen = self
            .home_prefix(self.library_title())
            .top_bar_glyph("search", "Search", Glyph::Search)
            .top_bar_overflow(
                "bar-menu",
                self.bar_menu,
                [
                    ("select", "Select books"),
                    ("view", self.view_label()),
                    ("audiobooks", self.audiobooks_label()),
                    ("libraries", "Choose a library"),
                    ("words", "Words and dictionaries"),
                    ("light", "Light"),
                ],
            );
        let screen = self.light_popover(screen, "bar-menu");
        match (&self.notice, &self.query) {
            (None, Some(query)) if !self.retryable() => screen
                .banner(
                    BannerLevel::Info,
                    format!("Matching \u{201c}{query}\u{201d}."),
                )
                .banner_action("clear-search", "Clear search"),
            _ => screen,
        }
    }

    fn library_tab(&self, context: &Context) -> (Screen, usize) {
        // Select mode is a screen of its own: the tabs give way to the bar
        // at the foot, and Done or Back returns to them.
        let selecting = self.selecting_books();
        let nav = |screen: ScreenBuilder| {
            if selecting {
                screen
            } else {
                Self::nav(screen, Tab::Library)
            }
        };
        let books = self.listed_books(&self.listing.entries);
        // A page of nothing but audiobooks is not an empty library while there is more.
        let waiting = books.is_empty() && self.listing.more && !self.listing.stalled;
        if books.is_empty() {
            let prefix = self.library_prefix();
            let screen = if !self.listing.loaded || waiting {
                prefix.activity("Loading your library…", None).skeleton(4)
            } else if self.unreachable && self.query.is_none() {
                // The server did not answer: what is on this Kobo is still there.
                prefix
                    .splash(
                        Some(Glyph::Download),
                        "Grimmory is out of reach",
                        "Your downloaded books open without it.",
                    )
                    .button("tab-downloaded", "Open downloaded books")
            } else if self.query.is_some() {
                prefix.splash(
                    Some(Glyph::Search),
                    "No matches",
                    "Nothing in this library matches. Clear the search to see every book.",
                )
            } else {
                prefix.splash(
                    Some(Glyph::Book),
                    "Nothing to show yet",
                    "Your books show here once Grimmory answers. Check your Wi-Fi, then refresh.",
                )
            };
            let screen = if self.listing.loaded {
                screen.button("refresh", "Refresh")
            } else {
                screen
            };
            return (nav(screen).build(), 1);
        }
        if self.settings.grid {
            let (screen, pages) =
                self.book_grid(context, || self.library_prefix(), &books, !selecting);
            return (nav(screen).build(), pages);
        }
        let mut rows: Vec<Row> = books.iter().map(|entry| self.book_row(entry)).collect();
        if !self.selecting_books() {
            rows.extend(self.tail_row());
        }
        let (screen, pages) = self.list(context, || self.library_prefix(), &rows, !selecting);
        (nav(screen).build(), pages)
    }

    fn audiobooks_label(&self) -> &'static str {
        if self.settings.audiobooks {
            "Hide audiobooks"
        } else {
            "Show audiobooks"
        }
    }

    /// The books of a list that are listed, audiobooks being left out unless asked for.
    fn listed_books(&self, entries: &[Entry]) -> Vec<Entry> {
        entries
            .iter()
            .filter(|entry| self.listed(entry))
            .cloned()
            .collect()
    }

    /// What the button that changes the layout of the books offers.
    fn view_label(&self) -> &'static str {
        if self.settings.grid {
            "Show as a list"
        } else {
            "Show as a grid"
        }
    }

    /// The books as a grid of covers, paged to what fits under the prefix.
    /// Also says how many pages there are.
    fn book_grid(
        &self,
        context: &Context,
        prefix: impl Fn() -> ScreenBuilder,
        entries: &[Entry],
        nav_bar: bool,
    ) -> (ScreenBuilder, usize) {
        let mut pages = context.paginate_tiles_under(
            entries.len(),
            TileShape::Cover,
            nav_bar,
            // The select bar is measured in whether or not anything is ticked,
            // so the first tick does not push a row of covers off the page.
            &self.select_foot(prefix()).build(),
        );
        if pages.is_empty() {
            pages.push(Vec::new());
        }
        let page = self.page.min(pages.len() - 1);
        let shown = &pages[page];
        *self.shown.borrow_mut() = shown.iter().map(|&at| entries[at].id).collect();
        self.page_books.replace(self.shown.borrow().clone());
        *self.ahead.borrow_mut() = pages
            .get(page + 1)
            .map(|next| next.iter().map(|&at| entries[at].id).collect())
            .unwrap_or_default();
        let tiles = self.cover_tiles(entries, shown, None);
        let mut screen = prefix().tile_grid(TileShape::Cover, tiles);
        if self.selecting_books() {
            screen = self.select_foot(screen.fill());
        }
        if pages.len() > 1 {
            screen = screen.page_turns("previous", "next").page_position(
                u16::try_from(page + 1).unwrap_or(u16::MAX),
                u16::try_from(pages.len()).unwrap_or(u16::MAX),
            );
        }
        (screen, pages.len())
    }

    /// The tiles of the books at `shown`: the cover, or a card for it, the
    /// author under the title, how far in, and a mark on the cover of a book
    /// that is kept on this Kobo.
    fn cover_tiles<'a>(
        &'a self,
        entries: &'a [Entry],
        shown: &'a [usize],
        size: Option<(u32, u32)>,
    ) -> impl Iterator<Item = (String, String, Glyph, impl FnOnce(Tile) -> Tile)> + 'a {
        shown.iter().map(move |&at| {
            let entry = &entries[at];
            // Drawn at `size` when one is asked for: the runtime scales the
            // cover it holds into whatever box the tile gives it.
            let picture = self.thumbs.tile(entry.id).map(|picture| {
                size.map_or(picture, |(wide, high)| {
                    kobo_ui::TilePicture::new(picture.handle, wide, high)
                })
            });
            let author = entry.authors.clone();
            let kept = self.offline.has(entry.id);
            // In select mode the tick is the mark of a ticked book alone.
            let ticked = self.selecting_books() && self.chosen.contains(&entry.id);
            let read = entry.status == Status::Read && !self.selecting_books();
            let badge = match (entry.status, entry.tenths) {
                (Status::Reading, Some(tenths)) => format!("{}%", tenths / 10),
                // A kept book shows its mark in place of the tick.
                (Status::Read, _) if kept => "Read".into(),
                _ => String::new(),
            };
            (
                format!("book-{}", entry.id),
                entry.title.clone(),
                Glyph::Book,
                move |tile: Tile| {
                    let tile = tile.with_subtitle(author).with_badge(badge);
                    let tile = match picture {
                        Some(picture) => tile.with_picture(picture),
                        None => tile,
                    };
                    if kept {
                        tile.with_state(TileState::Offline)
                    } else if ticked || read {
                        tile.with_state(TileState::Held)
                    } else {
                        tile
                    }
                },
            )
        })
    }

    /// Home: one part at a time, each a grid of covers, turned through like
    /// the pages of the library. A part with nothing in it is not there.
    fn home_tab(&self, context: &Context) -> (Screen, usize) {
        let prefix_for = |title: &str| {
            self.home_prefix(title.into())
                .top_bar_glyph("sync", "Sync", Glyph::Refresh)
                .top_bar_overflow(
                    "bar-menu",
                    self.bar_menu,
                    [
                        ("customise", "Customise Home"),
                        ("audiobooks", self.audiobooks_label()),
                        ("words", "Words and dictionaries"),
                        ("light", "Light"),
                    ],
                )
                .compose(|screen| self.light_popover(screen, "bar-menu"))
        };
        let sections: Vec<(Section, Vec<Entry>)> = self
            .settings
            .visible_sections()
            .into_iter()
            .map(|section| (section, self.section_books(section)))
            .filter(|(_, books)| !books.is_empty())
            .collect();
        if sections.is_empty() {
            let prefix = prefix_for("Home");
            let answered =
                self.listing.loaded && self.lists.reading_loaded && self.lists.recent_loaded;
            let screen = if self.settings.visible_sections().is_empty() {
                prefix
                    .splash(
                        Some(Glyph::Settings),
                        "Home is empty",
                        "Every part of Home is hidden. Choose which to show.",
                    )
                    .button("customise", "Customise Home")
            } else if !answered && !self.unreachable {
                prefix.activity("Loading your books…", None).skeleton(4)
            } else if self.unreachable {
                prefix
                    .splash(
                        Some(Glyph::Download),
                        "Grimmory is out of reach",
                        "Books you download open without it.",
                    )
                    .button("tab-downloaded", "Open downloaded books")
            } else {
                prefix
                    .splash(
                        Some(Glyph::Book),
                        "Nothing here yet",
                        "Start a book, or download one to read without Wi-Fi.",
                    )
                    .button("refresh", "Refresh")
            };
            return (Self::nav(screen, Tab::Home).build(), 1);
        }
        if let Some(open) = self.home_open {
            if let Some((section, books)) = sections.iter().find(|(held, _)| *held == open) {
                return self.section_screen(context, *section, books, &prefix_for);
            }
        }
        self.home_page(context, &sections, &prefix_for)
    }

    /// Every part of Home on one page, as a grid of three columns: each part
    /// spans one to three of them, its name at the top and a cover to each
    /// column beneath. The name opens the whole of the part. Parts that do not
    /// fit in one row of three columns start another.
    #[allow(clippy::too_many_lines)]
    fn home_page(
        &self,
        context: &Context,
        sections: &[(Section, Vec<Entry>)],
        prefix_for: &dyn Fn(&str) -> ScreenBuilder,
    ) -> (Screen, usize) {
        type Fill<'a> = Box<dyn FnOnce(ScreenBuilder) -> ScreenBuilder + 'a>;
        let metrics = context.metrics();
        let gap = metrics.space(Space::Small);
        let unit = (metrics.content_width() - gap * 2) / 3;
        let units = |section: Section| usize::from(self.settings.span(section));
        let mut rows: Vec<Vec<usize>> = vec![Vec::new()];
        let mut used = 0;
        for (at, (section, _)) in sections.iter().enumerate() {
            if used + units(*section) > 3 && !rows[rows.len() - 1].is_empty() {
                rows.push(Vec::new());
                used = 0;
            }
            let last = rows.len() - 1;
            rows[last].push(at);
            used += units(*section);
        }
        let width_of = |section: Section| {
            let n = i32::try_from(units(section)).unwrap_or(1);
            unit * n + gap * (n - 1)
        };
        let tenths_of = |pixels: i32| {
            u16::try_from((pixels * 254 / metrics.pixels_per_inch - 1).max(0)).unwrap_or(0)
        };
        // A part runs across, never down: one cover to each column it spans.
        // More parts take more rows; the name opens the rest of a part.
        let mut counts: Vec<usize> = sections
            .iter()
            .map(|(section, books)| units(*section).min(books.len()))
            .collect();
        // The runtime holds only so many covers at once.
        while counts.iter().sum::<usize>() > crate::thumbs::Shape::Grid.most() as usize {
            let Some(most) = counts.iter_mut().max() else {
                break;
            };
            *most -= 1;
        }
        // Every row is laid out with covers of one size, the largest at which
        // none of them is squeezed: two rows of full-size covers do not fit,
        // and a first row at full size left the second a stamp.
        let build = |size: (u32, u32)| {
            let mut ids: Vec<u64> = Vec::new();
            let mut screen = prefix_for("Home");
            for row in &rows {
                // The names, each as wide as its part.
                let names: Vec<(SlotWidth, Fill)> = row
                    .iter()
                    .map(|&at| {
                        let section = sections[at].0;
                        let name = format!("home-{}", section.index());
                        let fill: Fill =
                            Box::new(move |slot| slot.quiet_button(name, section.label()));
                        (SlotWidth::Fixed(tenths_of(width_of(section))), fill)
                    })
                    .collect();
                screen = screen.band(BandAlign::Top, names);
                // Then the covers, a column to each of the three, filled across: the
                // first book at the left, the second beside it.
                let mut columns: Vec<(SlotWidth, Fill)> = Vec::new();
                for &at in row {
                    let (section, books) = &sections[at];
                    let across = units(*section);
                    for column in 0..across {
                        let shown: Vec<usize> =
                            (0..counts[at]).filter(|i| i % across == column).collect();
                        ids.extend(shown.iter().map(|&i| books[i].id));
                        let fill: Fill = Box::new(move |slot| {
                            if shown.is_empty() {
                                slot
                            } else {
                                // Air under the covers, reserved inside the slot
                                // so the grid shrinks for it: the captions of the
                                // last row stay clear of the bar at the foot.
                                slot.tile_grid(
                                    TileShape::Cover,
                                    self.cover_tiles(books, &shown, Some(size)),
                                )
                                .spacer(Space::Large)
                            }
                        });
                        columns.push((SlotWidth::Fixed(tenths_of(unit)), fill));
                    }
                }
                screen = screen.band(BandAlign::Top, columns);
            }
            (screen, ids)
        };
        let card = crate::thumbs::Shape::Grid.card();
        let chrome = Chrome::measuring(true);
        let mut high = card.1;
        let (screen, mut ids) = loop {
            let size = (high * card.0 / card.1, high);
            let (screen, ids) = build(size);
            let page = Self::nav(screen, Tab::Home).build();
            let tall = i32::try_from(high).unwrap_or(i32::MAX);
            let squeezed = page
                .layout_with(&metrics, &chrome)
                .nodes
                .iter()
                .any(|node| {
                    matches!(node.kind, kobo_ui::LayoutKind::RoundedPicture(_))
                        && node.rect.height < tall
                });
            // A row the grid had no room for is dropped, not squeezed, so the
            // whole screen must also fit.
            let fits = page.diagnostics(&metrics, &chrome).issues.is_empty();
            if (!squeezed && fits) || high <= card.1 / 3 {
                break (page, ids);
            }
            high -= 10;
        };
        let mut seen = Vec::new();
        ids.retain(|id| {
            let fresh = !seen.contains(id);
            seen.push(*id);
            fresh
        });
        *self.shown.borrow_mut() = ids;
        (screen, 1)
    }

    /// All of one part of Home, a page of covers at a time.
    fn section_screen(
        &self,
        context: &Context,
        section: Section,
        books: &[Entry],
        prefix_for: &dyn Fn(&str) -> ScreenBuilder,
    ) -> (Screen, usize) {
        let prefix = prefix_for(section.label()).owns_back(true).build();
        let pages = context.paginate_tiles_under(books.len(), TileShape::Cover, true, &prefix);
        let page = self.page.min(pages.len().saturating_sub(1));
        let shown = &pages[page];
        *self.shown.borrow_mut() = shown.iter().map(|&i| books[i].id).collect();
        *self.ahead.borrow_mut() = pages
            .get(page + 1)
            .map(|held| held.iter().map(|&i| books[i].id).collect())
            .unwrap_or_default();
        let mut screen = prefix_for(section.label())
            .owns_back(true)
            .tile_grid(TileShape::Cover, self.cover_tiles(books, shown, None));
        if pages.len() > 1 {
            screen = screen.page_turns("previous", "next").page_position(
                u16::try_from(page + 1).unwrap_or(u16::MAX),
                u16::try_from(pages.len()).unwrap_or(u16::MAX),
            );
        }
        (Self::nav(screen, Tab::Home).build(), pages.len())
    }

    /// Which parts of Home are shown. A tap shows or hides one; its menu moves it.
    fn customise_screen(&self, context: &Context) -> (Screen, usize) {
        let prefix = || {
            self.banner(
                ScreenBuilder::new("grimmory-customise")
                    .top_bar("Customise Home")
                    .owns_back(true),
            )
        };
        let rows: Vec<Row> = self
            .settings
            .home
            .iter()
            .map(|(section, shown)| Row {
                action: format!("sec-{}", section.index()),
                title: section.label().into(),
                summary: format!(
                    "{}, {} wide. {}",
                    if *shown { "Shown" } else { "Hidden" },
                    match self.settings.span(*section) {
                        1 => "one column",
                        2 => "two columns",
                        _ => "three columns",
                    },
                    section.hint()
                ),
                glyph: if *shown { Glyph::Check } else { Glyph::Circle },
                menu: format!("menu-{}", section.index()),
                cover: None,
            })
            .collect();
        let (screen, pages) = self.list(context, prefix, &rows, false);
        (screen.build(), pages)
    }

    fn shelves_tab(&self, context: &Context) -> (Screen, usize) {
        let prefix = || {
            self.light_glyph(self.home_prefix("Shelves".into()).top_bar_glyph(
                "sync",
                "Sync",
                Glyph::Refresh,
            ))
        };
        if self.shelves.is_empty() {
            let screen = if self.shelves_loaded {
                prefix().splash(
                    Some(Glyph::Folder),
                    "No shelves",
                    "Make a shelf in Grimmory on the web and it shows here.",
                )
            } else {
                prefix().activity("Loading your shelves…", None).skeleton(3)
            };
            return (Self::nav(screen, Tab::Shelves).build(), 1);
        }
        let rows: Vec<Row> = self
            .shelves
            .iter()
            .map(|shelf| Row {
                action: format!("shelf-{}", shelf.id),
                title: shelf.name.clone(),
                summary: match (shelf.count, self.settings.kept_shelf == Some(shelf.id)) {
                    (1, false) => "1 book".into(),
                    (1, true) => "1 book \u{b7} Downloaded automatically".into(),
                    (count, false) => format!("{count} books"),
                    (count, true) => format!("{count} books \u{b7} Downloaded automatically"),
                },
                glyph: Glyph::Folder,
                menu: String::new(),
                cover: None,
            })
            .collect();
        let (screen, pages) = self.list(context, prefix, &rows, true);
        (Self::nav(screen, Tab::Shelves).build(), pages)
    }

    fn downloaded_tab(&self, context: &Context) -> (Screen, usize) {
        let prefix = || {
            self.light_glyph(self.home_prefix("Downloaded".into()).top_bar_glyph(
                "view",
                self.view_label(),
                Glyph::Grid,
            ))
        };
        let rows = self.downloaded_rows();
        if rows.is_empty() {
            let screen = if self.offline.is_loading() {
                prefix().activity("Opening your downloaded books…", None)
            } else {
                prefix().splash(
                    Some(Glyph::Download),
                    "Nothing downloaded",
                    "Open a book and choose Download to read it without Wi-Fi.",
                )
            };
            return (Self::nav(screen, Tab::Downloaded).build(), 1);
        }
        if self.settings.grid {
            // The same covers as the library and Home's "On this device":
            // a tap opens the book's page, where it is read or removed.
            let books = self.section_books(Section::Device);
            let (screen, pages) = self.book_grid(context, prefix, &books, true);
            return (Self::nav(screen, Tab::Downloaded).build(), pages);
        }
        let (screen, pages) = self.list(context, prefix, &rows, true);
        (Self::nav(screen, Tab::Downloaded).build(), pages)
    }

    /// The account page, with less on it as the text gets larger: every
    /// control stays, the facts and the note go first.
    fn account(&self, context: &Context) -> Screen {
        fit(context, 2, |level| {
            let mut screen = self.light_glyph(
                self.banner(
                    ScreenBuilder::new("grimmory")
                        .top_bar(Tab::Account.label())
                        .top_bar_glyph("sync", "Sync", Glyph::Refresh),
                ),
            );
            if level < 2 {
                let mut facts = vec![
                    (
                        "Server".to_owned(),
                        self.server().trim_start_matches("https://").to_owned(),
                    ),
                    (
                        "Signed in as".to_owned(),
                        if self.user.is_empty() {
                            "…".to_owned()
                        } else {
                            self.user.clone()
                        },
                    ),
                ];
                if level == 0 {
                    facts.push((
                        "Downloaded".to_owned(),
                        self.offline.books().len().to_string(),
                    ));
                    facts.push(("Waiting to send".to_owned(), self.pending.len().to_string()));
                }
                screen = screen.section("Grimmory").facts(facts);
            }
            screen = screen
                .toggle(
                    "opt-covers",
                    "Covers in lists",
                    "Show a small cover beside each book.",
                    self.settings.covers,
                )
                .toggle(
                    "opt-grid",
                    "Books as a grid",
                    "Lay books out as covers in a grid instead of a list.",
                    self.settings.grid,
                )
                .primary_button("sync", "Sync now")
                .button("sign-out", "Sign out")
                .button("change-server", "Change server");
            Self::nav(screen, Tab::Account).build()
        })
    }

    // --- Other lists ----------------------------------------------------------------

    fn libraries_screen(&self, context: &Context) -> (Screen, usize) {
        let prefix = || {
            self.light_glyph(
                self.banner(
                    ScreenBuilder::new("grimmory-libraries")
                        .top_bar("Libraries")
                        .owns_back(true),
                ),
            )
        };
        let mut rows = vec![Row {
            action: "lib-all".into(),
            title: "All libraries".into(),
            summary: if self.library_id.is_none() {
                "Showing".into()
            } else {
                String::new()
            },
            glyph: if self.library_id.is_none() {
                Glyph::Check
            } else {
                Glyph::Folder
            },
            menu: String::new(),
            cover: None,
        }];
        rows.extend(self.libraries.iter().map(|library| Row {
            action: format!("lib-{}", library.id),
            title: library.name.clone(),
            summary: if self.library_id == Some(library.id) {
                "Showing".into()
            } else {
                String::new()
            },
            glyph: if self.library_id == Some(library.id) {
                Glyph::Check
            } else {
                Glyph::Folder
            },
            menu: String::new(),
            cover: None,
        }));
        let (screen, pages) = self.list(context, prefix, &rows, false);
        (screen.build(), pages)
    }

    fn shelf_screen(&self, context: &Context) -> (Screen, usize) {
        let prefix = || {
            self.light_popover(
                self.banner(
                    ScreenBuilder::new("grimmory-shelf")
                        .top_bar(self.shelf.name.clone())
                        .top_bar_glyph("sync", "Sync", Glyph::Refresh)
                        .top_bar_overflow(
                            "bar-menu",
                            self.bar_menu,
                            [
                                ("view", self.view_label()),
                                (
                                    "keep-shelf",
                                    if self.settings.kept_shelf == Some(self.shelf.id) {
                                        "Stop downloading this shelf"
                                    } else {
                                        "Download this shelf automatically"
                                    },
                                ),
                                ("light", "Light"),
                            ],
                        )
                        .owns_back(true),
                ),
                "bar-menu",
            )
        };
        let books = self.listed_books(&self.shelf.entries);
        if books.is_empty() {
            let screen = if self.shelf.loaded {
                prefix().splash(
                    Some(Glyph::Folder),
                    "Nothing on this shelf",
                    "Add books to it in Grimmory and sync.",
                )
            } else {
                prefix().activity("Loading the shelf…", None).skeleton(4)
            };
            return (screen.build(), 1);
        }
        if self.settings.grid {
            let (screen, pages) = self.book_grid(context, prefix, &books, false);
            return (screen.build(), pages);
        }
        let rows: Vec<Row> = books.iter().map(|entry| self.book_row(entry)).collect();
        let (screen, pages) = self.list(context, prefix, &rows, false);
        (screen.build(), pages)
    }

    /// The downloaded books of a reader nobody is signed in on.
    fn guest_screen(&self, context: &Context) -> (Screen, usize) {
        let prefix = || {
            self.banner(
                ScreenBuilder::new("grimmory-guest")
                    .top_bar("Downloaded books")
                    .owns_back(true),
            )
        };
        if self.confirm.is_some() {
            return (self.confirmation(), 1);
        }
        let rows = self.downloaded_rows();
        if rows.is_empty() {
            return (
                prefix()
                    .splash(
                        Some(Glyph::Download),
                        "Nothing downloaded",
                        "Sign in, open a book and choose Download to read it without Wi-Fi.",
                    )
                    .build(),
                1,
            );
        }
        let (screen, pages) = self.list(context, prefix, &rows, false);
        (screen.build(), pages)
    }

    // --- One book ---------------------------------------------------------------------

    fn book_screen(&self, context: &Context) -> Screen {
        let Some(book) = &self.book else {
            return ScreenBuilder::new("grimmory-book")
                .top_bar("Book")
                .owns_back(true)
                .empty_state("This book is not available.")
                .build();
        };
        let cover = self.thumbs.cover(book.id).filter(|_| self.settings.covers);
        fit(context, 3, |level| {
            let mut screen = self.light_glyph(
                self.banner(
                    ScreenBuilder::new("grimmory-book")
                        .top_bar("Book")
                        .owns_back(true),
                ),
            );
            let mut facts: Vec<(String, String)> = Vec::new();
            if !book.series.is_empty() {
                facts.push(("Series".into(), book.series.clone()));
            }
            let mut format = book.format.label().to_owned();
            if book.size_kb > 0 {
                format = format!("{format}, {}", model::size_words(book.size_kb));
            }
            facts.push(("Format".into(), format));
            facts.push(("Status".into(), book.status.label().into()));
            if let Some(words) = book.progress_words() {
                facts.push(("Progress".into(), words));
            }
            if level >= 1 {
                facts.retain(|(label, _)| label != "Series" && label != "Format");
            }
            if level == 0 {
                facts.push((
                    "On this Kobo".into(),
                    if self.offline.has(book.id) {
                        "Downloaded"
                    } else {
                        "Not downloaded"
                    }
                    .into(),
                ));
            }
            let subtitle = (!book.authors.is_empty()).then(|| book.authors.clone());
            screen = screen.hero(cover, 30, book.title.clone(), subtitle, facts);
            if level == 0 && !book.description.is_empty() {
                screen = screen.text(book.description.chars().take(420).collect::<String>());
            }
            screen = self.book_controls(screen, book, level);
            screen.build()
        })
    }

    fn book_controls(&self, screen: ScreenBuilder, book: &Entry, level: u8) -> ScreenBuilder {
        if let Some((id, received, total)) = self.offline.progress().filter(|p| p.0 == book.id) {
            let _ = id;
            let label = self
                .offline
                .progress_label()
                .unwrap_or_else(|| "Downloading".to_owned());
            // A comic is counted in parts, an EPUB in bytes; either way a bar.
            let comic = self.offline.comic_percent();
            let screen = match comic {
                Some(percent) => screen.activity(label, Some(percent)),
                None => screen.transfer(label, received as u64, total),
            };
            // How much has come of how much, and how long it will take. A
            // byte bar already says the first for a book; a comic's size is a guess.
            let screen = match self.offline.pace_info() {
                Some((have, whole, left)) if level < 2 => {
                    let size = |bytes: usize| model::size_words(bytes as u64 / 1024);
                    let mut line = match (comic, whole) {
                        (Some(_), Some(whole)) => {
                            format!("{} of about {}", size(have), size(whole))
                        }
                        (Some(_), None) => size(have),
                        (None, _) => String::new(),
                    };
                    if let Some(secs) = left {
                        let words = crate::comic::left_words(secs);
                        line = if line.is_empty() {
                            format!("{words} left")
                        } else {
                            format!("{line} - {words} left")
                        };
                    }
                    if line.is_empty() {
                        screen
                    } else {
                        screen.secondary(line)
                    }
                }
                _ => screen,
            };
            // Side by side and half a row each, so Cancel is no longer a wide bar.
            return screen.buttons([
                (
                    "pause",
                    if self.offline.paused() {
                        "Resume"
                    } else {
                        "Pause"
                    },
                ),
                ("cancel", "Cancel"),
            ]);
        }
        if self.offline.working_on(book.id) {
            return screen.activity("Working on it…", None);
        }
        let mut screen = screen;
        if book.format.readable() {
            let kept = self.offline.has(book.id);
            if book.format == model::Format::Comic && !kept {
                // How hard the server squeezes the pages, before either way of reading.
                let quality = self.settings.quality;
                screen = screen.button("quality", format!("Image quality: {}", quality.label()));
                if level < 2 {
                    screen = screen.secondary(quality.hint());
                }
            }
            screen = screen.primary_button("read", if kept { "Read" } else { "Read now" });
            screen = if kept {
                screen.button("remove", "Remove from this Kobo")
            } else {
                screen.button("download", "Download for offline")
            };
        } else if level < 2 {
            screen = screen.secondary(format!(
                "This is a {} file. Cobalt reads EPUB books and CBZ comics only; open this one in Grimmory.",
                book.format.label()
            ));
        }
        screen = screen.button("status", format!("Status: {}", book.status.label()));
        if book.status != Status::Unread || book.tenths.is_some() {
            screen = screen.button("reset", "Reset progress");
        }
        screen
    }

    /// The three states a book can be marked as, on a screen of their own.
    fn status_screen(&self) -> Screen {
        let current = self.book.as_ref().map(|book| book.status);
        let row = |action: &str, status: Status, hint: &str| {
            (
                action.to_owned(),
                status.label().to_owned(),
                hint.to_owned(),
                if current == Some(status) {
                    Glyph::Check
                } else {
                    Glyph::Circle
                },
            )
        };
        ScreenBuilder::new("grimmory-status")
            .top_bar("Reading status")
            .owns_back(true)
            .rows([
                row(
                    "st-unread",
                    Status::Unread,
                    "Not started. Forgets how far you got.",
                ),
                row("st-reading", Status::Reading, "Started, not finished."),
                row("st-read", Status::Read, "Finished."),
            ])
            .build()
    }

    fn reading_screen(&self) -> Screen {
        let title = self.offline.open_title().to_owned();
        self.offline.reading_screen(&title).unwrap_or_else(|| {
            ScreenBuilder::new("grimmory-reading")
                .top_bar(title)
                .empty_state("This book arrived empty. Open it in Grimmory to read it.")
                .build()
        })
    }

    /// A question that takes the whole screen, as the SDK asks of one.
    fn confirmation(&self) -> Screen {
        let (title, question, yes): (String, String, &str) = match &self.confirm {
            Some(Confirm::ChangeServer) => (
                "Change server?".into(),
                "You are signed out here, the books you downloaded are removed from this Kobo, and changes not yet sent are lost.".into(),
                "Change server",
            ),
            Some(Confirm::Remove(_)) => (
                "Remove this book?".into(),
                "It is removed from this Kobo, and your place in it is forgotten here. It stays in Grimmory.".into(),
                "Remove",
            ),
            Some(Confirm::Reset(_)) => (
                "Reset progress?".into(),
                "Grimmory forgets how far you got and marks the book unread.".into(),
                "Reset",
            ),
            Some(Confirm::GetDictionary(code)) => (
                format!("Download {}?", crate::dictionaries::name_of(code)),
                format!(
                    "A free dictionary made from Wiktionary by reader.dict, about {} MB. Preparing it takes a few minutes and the Kobo is busy until it is ready, so keep Wi-Fi on.",
                    crate::dictionaries::size_of(code)
                ),
                "Download",
            ),
            Some(Confirm::RemoveDictionary(_)) => (
                "Remove this dictionary?".into(),
                "Words are no longer looked up in it. It can be downloaded again.".into(),
                "Remove",
            ),
            _ => (
                "Sign out?".into(),
                "You can still read the books you downloaded. Sign in again with a QR code or password any time.".into(),
                "Sign out",
            ),
        };
        ScreenBuilder::new("grimmory")
            .top_bar("Grimmory")
            .confirmation(
                title,
                question,
                kobo_sdk::DialogAction::new("confirm-yes", yes),
                kobo_sdk::DialogAction::new("confirm-no", "Cancel"),
            )
            .build()
    }

    // --- Signing in ---------------------------------------------------------------------

    fn server_screen(&self) -> Screen {
        ScreenBuilder::new("grimmory-server")
            .top_bar("Grimmory server")
            .owns_back(true)
            .text_entry_with_hint(
                &self.address,
                "Server address",
                if self.address_note.is_empty() {
                    "The address you open Grimmory at, starting with https://."
                } else {
                    &self.address_note
                },
                "Continue",
            )
            .build()
    }

    fn search_screen(&self) -> Screen {
        ScreenBuilder::new("grimmory-search")
            .top_bar("Search")
            .owns_back(true)
            .text_entry_with_hint(
                &self.search,
                "Search your library",
                "Title, author, series or ISBN.",
                "Search",
            )
            .build()
    }

    fn sign_in_screen(&self, context: &Context) -> Screen {
        let downloaded = !self.offline.books().is_empty();
        fit(context, 1, |level| {
            let compact = level > 0;
            let mut screen = ScreenBuilder::new("grimmory").top_bar("Grimmory");
            if let Some((notice_level, notice)) = &self.notice {
                screen = screen.banner(*notice_level, notice.clone());
            }
            match &self.auth {
                Auth::Checking => screen
                    .splash(Some(Glyph::Book), "Grimmory", "Opening…")
                    .build(),
                Auth::SignedOut => {
                    let (heading, detail, button) = if self.server.is_some() {
                        (
                            "Sign in to Grimmory",
                            "Scan a QR code with your phone to connect this Kobo to your account.",
                            ("sign-in", "Show QR code"),
                        )
                    } else {
                        (
                            "Connect to Grimmory",
                            "Tell this Kobo the address of your Grimmory server.",
                            ("server", "Enter server address"),
                        )
                    };
                    let mut screen = if compact {
                        screen.heading(heading)
                    } else {
                        screen.splash(Some(Glyph::Person), heading, detail)
                    }
                    .primary_button(button.0, button.1);
                    if self.server.is_some() {
                        screen = screen
                            .button("password", "Sign in with password")
                            .button("server", "Change server");
                    }
                    if downloaded {
                        screen = screen.button("guest", "Downloaded books");
                    }
                    screen.build()
                }
                Auth::Starting => screen.activity("Getting a sign-in code…", None).build(),
                Auth::LoggingIn => screen.activity("Signing in…", None).build(),
                Auth::Saving(_) => screen.activity("Saving your sign-in…", None).build(),
                Auth::Waiting(waiting) => {
                    if !compact {
                        screen = screen.text(
                            "Scan this code with your phone, then approve the sign-in in Grimmory.",
                        );
                    }
                    screen = screen
                        .code(waiting.pairing.url.clone(), "Open the camera on your phone")
                        .heading(waiting.pairing.user_code.clone());
                    if !compact {
                        screen =
                            screen.secondary("Check that this code matches the one on your phone.");
                    }
                    screen
                        .button("sign-in", "Get a new code")
                        .button("password", "Sign in with password")
                        .button("server", "Change server")
                        .build()
                }
                Auth::SignedIn => screen.build(),
            }
        })
    }
}

#[allow(dead_code)]
fn _uses(_: &Offline) {}
