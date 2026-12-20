//! The reading shelf and the private, title-free card a reader can export.
use super::{
    action_id, articles, articles_word, books_word, position_id, ActionId, BandAlign, Books,
    Context, Glyph, Screen, ScreenBuilder, Shelf, SlotWidth, Space, TileShape, View, HERO_HANDLE,
};
use kobo_sdk::exports::{Export, Format};
use kobo_ui::{Chrome, DisplayMetrics, Surface, TextScale};

#[derive(Default)]
struct Stats {
    books: usize,
    opened: usize,
    finished: usize,
    bookmarks: usize,
    highlights: usize,
    notes: usize,
}

impl Stats {
    fn summary(&self, screen: ScreenBuilder) -> ScreenBuilder {
        let row = |screen: ScreenBuilder, values: [(usize, &'static str); 3]| {
            screen.band(
                BandAlign::Top,
                values.map(|(n, label)| {
                    (SlotWidth::Fill, move |slot: ScreenBuilder| {
                        slot.heading(n.to_string()).secondary(label)
                    })
                }),
            )
        };
        let screen = row(
            screen.section("Recent books"),
            [
                (self.opened, "Opened"),
                (self.opened.saturating_sub(self.finished), "In progress"),
                (self.finished, "Finished"),
            ],
        );
        row(
            screen
                .spacer(Space::Medium)
                .section_with_value("In the library", books_word(self.books)),
            [
                (self.bookmarks, "Bookmarks"),
                (self.highlights, "Highlights"),
                (self.notes, "Notes"),
            ],
        )
    }

    fn image(&self) -> Option<Export> {
        // The card deliberately omits titles, passages, filenames and system chrome.
        let metrics = DisplayMetrics::for_panel(1080, 1350, 300, TextScale::Default);
        let screen = self
            .summary(
                ScreenBuilder::new("reading-card")
                    .fill()
                    .heading("My reading")
                    .spacer(Space::Large),
            )
            .spacer(Space::Large)
            .divider()
            .secondary("Cobalt")
            .fill()
            .build();
        let mut surface = Surface::new(1080, 1350);
        kobo_ui::render_with(
            &screen,
            &metrics,
            &Chrome::with_back(false),
            &mut surface,
            None,
        );
        let png = kobo_image::encode_png_grey(1080, 1350, &surface.pixels).ok()?;
        Export::new("My reading", Format::Png, png).ok()
    }
}

impl Books {
    pub(super) fn reading_home(
        &mut self,
        context: &mut Context,
        screen: ScreenBuilder,
        current: Option<usize>,
    ) -> Option<Screen> {
        let metrics = context.metrics();
        let library = self.members(Shelf::Library);
        if self.printed.count() > 0
            || metrics.height < metrics.width
            || library.is_empty()
            || metrics.text_scale.percent() > 110
        {
            return None;
        }
        let count = library.len();
        let columns = metrics.grid_columns(TileShape::Portrait);
        let selection: Vec<_> = library
            .into_iter()
            .filter(|&i| Some(i) != current)
            .take(columns * if current.is_some() { 1 } else { 2 })
            .collect();
        let mut places = vec![("reading-home", "Reading", Glyph::Book)];
        for (shelf, glyph) in [
            (Shelf::Library, Glyph::Books),
            (Shelf::Articles, Glyph::News),
            (Shelf::Recent, Glyph::Clock),
            (Shelf::KoboReader, Glyph::Reader),
        ] {
            if !self.members(shelf).is_empty()
                || (shelf == Shelf::Articles
                    && (self.articles.computer.is_some()
                        || !self.members(Shelf::Archive).is_empty()))
            {
                places.push((shelf.name(), shelf.title(), glyph));
            }
        }
        let mut more = Vec::new();
        let stories = self.members(Shelf::Articles);
        if !stories.is_empty() || self.articles.computer.is_some() {
            more.push(format!(
                "Articles · {}",
                articles_word(&stories, |i| self.is_unread(i))
            ));
        }
        let elsewhere = self.members(Shelf::KoboReader).len();
        if elsewhere > 0 {
            more.push(format!("Kobo reader · {}", books_word(elsewhere)));
        }
        if places.len() > 5 {
            return None;
        }
        if places.len() < 5 {
            places.push(("shelf-audio", "Audio", Glyph::Headphones));
        }
        let base = screen.nav_bar_marked(0, places);
        let attempt = |app: &mut Self, context: &mut Context, indices: &[usize]| {
            let mut page = base.clone();
            let compact = indices.len() > columns && !more.is_empty();
            let mut count_label = books_word(count);
            if compact {
                count_label.push_str("     ");
                count_label.push_str(&more.join("     "));
            }
            if !indices.is_empty() {
                page = page
                    .section_with_value(
                        if current.is_some() {
                            "Your books"
                        } else {
                            "Start reading"
                        },
                        count_label,
                    )
                    .tile_grid(TileShape::Portrait, app.tiles(context, indices));
            }
            // With a single book, show the reader's actual place and marks
            // instead of repeating its cover in a second shelf.
            if indices.is_empty() && current.is_some() {
                page = page.spacer(Space::Medium).rows([(
                    "reading-summary",
                    "Reading stats",
                    app.marks_summary(),
                    Glyph::Chart,
                )]);
            }
            if !compact && !more.is_empty() {
                page = page
                    .fill()
                    .section_with_value("Also on this device", more.join("     "));
            }
            let result = page.build();
            (!result
                .diagnostics(&metrics, &Chrome::measuring(true))
                .has_errors())
            .then_some(result)
        };
        attempt(self, context, &selection).or_else(|| {
            if selection.len() > columns {
                attempt(self, context, &selection[..columns])
            } else {
                None
            }
        })
    }

    fn stats(&self) -> Stats {
        let mut stats = Stats::default();
        for doc in self
            .documents
            .iter()
            .filter(|doc| doc.belongs_here() && !articles::is_article(&doc.id))
        {
            stats.books += 1;
            if let Some(entry) = self
                .recent
                .iter()
                .find(|item| item.id == doc.id && item.opened())
            {
                stats.opened += 1;
                stats.finished += usize::from(entry.page >= entry.pages);
            }
            let memory = self.progress.memory(&position_id(&doc.id));
            stats.bookmarks += memory.bookmarks.len();
            stats.highlights += memory.highlights.len() + memory.annotations.len();
            stats.notes += memory
                .annotations
                .values()
                .filter(|a| a.note.is_some())
                .count();
        }
        stats
    }

    pub(super) fn stats_screen(&mut self, context: &mut Context) -> Screen {
        let summary = self.stats();
        let base = ScreenBuilder::new("reading-stats")
            .top_bar("Reading stats")
            .owns_back(true)
            .top_bar_action("share-stats", "Export PNG");
        let metrics = context.metrics();
        if let Some(index) = self
            .current()
            .filter(|&i| !articles::is_article(&self.documents[i].id))
        {
            let cover = self.cover(context, HERO_HANDLE, index);
            let doc = &self.documents[index];
            let percent = self.percent_read(&doc.id).unwrap_or(0);
            let page = base
                .clone()
                .section_with_value("Last opened", format!("{percent}% read"))
                .hero(
                    cover,
                    22,
                    doc.title.clone(),
                    doc.author.clone(),
                    Vec::<(String, String)>::new(),
                )
                .progress(percent)
                .spacer(Space::Medium);
            let screen = summary.summary(page).build();
            if !screen
                .diagnostics(&metrics, &Chrome::measuring(true))
                .has_errors()
            {
                return screen;
            }
        }
        summary.summary(base).build()
    }

    fn marks_summary(&self) -> String {
        let stats = self.stats();
        let count = |n, label| format!("{n} {label}{}", if n == 1 { "" } else { "s" });
        [
            count(stats.bookmarks, "bookmark"),
            count(stats.highlights, "highlight"),
            count(stats.notes, "note"),
        ]
        .join(" · ")
    }

    pub(super) fn stats_action(&mut self, context: &mut Context, action: ActionId) -> bool {
        match self.view {
            View::Home
                if action == action_id("stats") || action == action_id("reading-summary") =>
            {
                self.view = View::Stats;
            }
            View::Stats if action == action_id("share-stats") => {
                self.stats_export = self.stats().image();
                self.view = View::Share;
            }
            View::Share if action == ActionId::BACK => self.view = View::Stats,
            View::Share
                if action == action_id("export-confirm") || action == action_id("export-retry") =>
            {
                if let Some(copy) = &mut self.stats_export {
                    copy.begin(context);
                }
            }
            _ => return false,
        }
        self.show(context);
        true
    }
}
