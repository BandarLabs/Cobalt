//! What each screen says. Nothing here changes the log.

use super::{Answer, App, Ask, Load, View, When, TABS, TAB_FINISHED};
use crate::day::{Day, MONTHS};
use crate::log::{counted, rating_words, Book, Shelf};
use crate::reviews::readable;
use crate::sent::{self, Stage};
use crate::spines;
use kobo_sdk::{
    drawable, BannerLevel, Chrome, Context, Glyph, PictureHandle, PictureLink, Position, RowLead,
    Screen, ScreenBuilder,
};

const SEND: &str = "kobo send FILE --to readinglog";
const ART: PictureHandle = PictureHandle(1);
/// Rows one screen may hold, whatever its size.
const MOST_ROWS: usize = 32;

/// The shelves a book new to the log can go on, in the order offered.
pub const NEW_SHELVES: [(&str, Shelf); 3] = [
    ("new-reading", Shelf::Reading),
    ("new-to-read", Shelf::ToRead),
    ("new-finished", Shelf::Finished),
];

/// What a drawn shelf was drawn from. The same key is the same picture.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct ArtKey {
    year: u16,
    page: usize,
    revision: u64,
    height: i32,
}

pub fn book_action(id: u32) -> String {
    format!("book-{id}")
}

pub const fn shelf_action(shelf: Shelf) -> &'static str {
    match shelf {
        Shelf::ToRead => "shelf-to-read",
        Shelf::Reading => "shelf-reading",
        Shelf::Finished => "shelf-finished",
        Shelf::Aside => "shelf-aside",
    }
}

struct Line {
    action: String,
    title: String,
    summary: String,
    lead: RowLead,
}

/// The facts that are there, with a dot between them.
fn joined(facts: impl IntoIterator<Item = Option<String>>) -> String {
    facts
        .into_iter()
        .flatten()
        .filter(|fact| !fact.is_empty())
        .collect::<Vec<_>>()
        .join(" · ")
}

fn author(book: &Book) -> Option<String> {
    (!book.author.is_empty()).then(|| drawable(&book.author).into_owned())
}

fn pages(book: &Book) -> Option<String> {
    book.pages.map(|pages| counted(u32::from(pages), "page"))
}

/// What a title is filed under: "The Trial" is looked for at T for trial.
fn filed(title: &str) -> String {
    let lower = title.to_lowercase();
    ["the ", "a ", "an "]
        .iter()
        .find_map(|article| lower.strip_prefix(article))
        .unwrap_or(&lower)
        .to_owned()
}

fn page_number(page: usize) -> u16 {
    u16::try_from(page).unwrap_or(u16::MAX)
}

fn fits(screen: &Screen, context: &Context) -> bool {
    let metrics = context.metrics();
    kobo_ui::with_text_scale(metrics.text_scale, || {
        !screen
            .diagnostics(&metrics, &Chrome::measuring(true))
            .has_errors()
    })
}

/// The full screen, or the shorter one on a small panel set in large type.
fn full_or_short(context: &Context, draw: impl Fn(bool) -> Screen) -> Screen {
    let full = draw(true);
    if fits(&full, context) {
        full
    } else {
        draw(false)
    }
}

fn with_place(mut screen: ScreenBuilder, page: usize, count: usize) -> ScreenBuilder {
    if count > 1 {
        screen = screen
            .page_turns("previous", "next")
            .page_position(page_number(page + 1), page_number(count));
    }
    screen
}

impl App {
    pub(super) fn screen(&mut self, context: &mut Context) -> Screen {
        self.page_count = 1;
        if let Some(export) = &self.export {
            return export.screen();
        }
        match &self.load {
            Load::Ready => {}
            Load::Refused(why) => return refused_screen(why),
            Load::Place | Load::Counting | Load::Records(_) => {
                return ScreenBuilder::new("log-loading")
                    .top_bar("Reading Log")
                    .skeleton(6)
                    .build();
            }
        }
        if self.entry.is_open() {
            if let Some(ask) = self.ask {
                return self.entry_screen(ask);
            }
        }
        match self.view().clone() {
            View::Shelf => self.shelf_screen(context),
            View::Book(id) => self.book_screen(context, id),
            View::Readings(id) => self.readings_screen(id),
            View::Review(id) => self.review_screen(context, id),
            View::Copy => full_or_short(context, copy_screen),
            View::When(when) => full_or_short(context, |full| self.when_screen(&when, full)),
            View::Looking => self.looking_screen(context),
            View::ByHand { title, author } => by_hand_screen(&title, &author),
            View::Shelve(book) => shelve_screen(context, &book),
            View::Year(year) => self.year_screen(context, year),
            View::Sent => full_or_short(context, |full| self.sent_screen(full)),
        }
    }

    fn entry_screen(&self, ask: Ask) -> Screen {
        let (title, prompt, submit) = match ask {
            Ask::Words => ("Add a book", "Title or author", "Search"),
            Ask::HandTitle | Ask::Title(_) => ("Title", "The title on the cover", "Save"),
            Ask::HandAuthor | Ask::Author(_) => ("Author", "Who wrote it", "Save"),
            Ask::Pages(_) => ("Pages", "The number on the last page", "Save"),
            Ask::Note(_) => ("Note", "Anything to remember about it", "Save"),
            Ask::Goal(_) => ("Goal", "How many books you mean to finish", "Save"),
        };
        ScreenBuilder::new("log-typing")
            .top_bar(title)
            .owns_back(true)
            .text_entry(&self.entry, prompt, submit)
            .build()
    }

    /// The bar, and what every tab says over its list.
    fn shelf_top(&self) -> ScreenBuilder {
        let mut menu = Vec::new();
        if self.place.tab == 1 || self.place.tab == TAB_FINISHED {
            menu.push(if self.place.by_title {
                ("sort-latest", "Sort by date")
            } else {
                ("sort-title", "Sort by title")
            });
        }
        menu.push(("bring", "Bring in a list"));
        if self.log.len() > 0 {
            menu.push(("copy", "Save a copy"));
        }
        let mut screen = ScreenBuilder::new("log-shelf")
            .top_bar("Reading Log")
            .top_bar_glyph("add", "Add a book", Glyph::Plus)
            .top_bar_overflow("menu", self.menu_open, menu)
            .owns_back(self.menu_open);
        // One notice at a time, the one that needs the owner most.
        if let Some(why) = self.keeper.failure() {
            screen = screen
                .banner(
                    BannerLevel::Attention,
                    format!(
                        "The last change is not saved: {why}. Keep the app open and try again."
                    ),
                )
                .banner_action("save-again", "Save again");
        } else if self.log.is_missing_books() {
            screen = screen.banner(
                BannerLevel::Attention,
                "Part of the log could not be read, so some books are missing here. What is \
                 left of it is untouched.",
            );
        } else if self.sent.wants_an_answer() {
            screen = screen
                .banner(BannerLevel::Info, "A list from your computer is here.")
                .banner_action("look-at-sent", "Look at it");
        } else if let Some(done) = &self.done {
            screen = screen.banner(BannerLevel::Info, done.clone());
        }
        screen
    }

    fn shelf_screen(&mut self, context: &Context) -> Screen {
        match self.place.tab {
            0 => self.reading_tab(context),
            1 => self.list_tab(context, Shelf::ToRead),
            TAB_FINISHED => self.list_tab(context, Shelf::Finished),
            _ => self.years_tab(context),
        }
    }

    /// Books in hand, and under them the ones put aside.
    fn reading_tab(&mut self, context: &Context) -> Screen {
        let today = Day::today();
        let mut lines: Vec<(Option<&'static str>, Line)> = Vec::new();
        for (shelf, section) in [(Shelf::Reading, "Reading"), (Shelf::Aside, "Set aside")] {
            let mut books = self.log.on(shelf);
            books.sort_by_key(|book| {
                std::cmp::Reverse((book.latest().and_then(|reading| reading.started), book.id))
            });
            for (index, book) in books.into_iter().enumerate() {
                let started = book
                    .latest()
                    .and_then(|reading| reading.started)
                    .map(|day| format!("since {}", day.said(today)));
                lines.push((
                    (index == 0).then_some(section),
                    Line {
                        action: book_action(book.id),
                        title: context.clamped_row(&drawable(&book.title), 2, true),
                        summary: context.clamped_row(&joined([author(book), started]), 2, true),
                        lead: Glyph::Book.into(),
                    },
                ));
            }
        }
        // With nothing set aside the tab already says what the list is.
        if lines
            .iter()
            .filter(|(section, _)| section.is_some())
            .count()
            == 1
        {
            let aside = lines.first().and_then(|(section, _)| *section) == Some("Set aside");
            if !aside {
                lines[0].0 = None;
            }
        }
        let top = self.shelf_top();
        if lines.is_empty() {
            return full_or_short(context, |full| self.empty_reading(top.clone(), full));
        }
        let measured: Vec<(Option<&str>, &str, &str)> = lines
            .iter()
            .map(|(section, line)| (*section, line.title.as_str(), line.summary.as_str()))
            .collect();
        let layout = context.paginate_rows_in_sections_under(
            &measured,
            true,
            Position::AtTheFoot,
            &top.clone().build(),
        );
        self.page_count = layout.len().max(1);
        let page = self.place.pages[0].min(self.page_count - 1);
        self.place.pages[0] = page;
        let shown = layout.get(page).cloned().unwrap_or_default();
        let mut screen = top;
        let mut run: Vec<(String, String, String, RowLead)> = Vec::new();
        for index in shown {
            let (section, line) = &lines[index];
            if let Some(section) = section {
                if !run.is_empty() {
                    screen = screen.rows(std::mem::take(&mut run));
                }
                screen = screen.section(*section);
            }
            run.push((
                line.action.clone(),
                line.title.clone(),
                line.summary.clone(),
                line.lead,
            ));
        }
        with_place(screen.rows(run), page, self.page_count)
            .nav_bar(self.place.tab, TABS)
            .build()
    }

    fn empty_reading(&self, top: ScreenBuilder, full: bool) -> Screen {
        if self.log.len() > 0 {
            return top
                .splash(
                    Some(Glyph::Book),
                    "No book in hand",
                    "Open a book under To read when you start it, or add the one you have.",
                )
                .button("add", "Add a book")
                .nav_bar(self.place.tab, TABS)
                .build();
        }
        if !full {
            return top
                .text("Send the list you kept on Goodreads or StoryGraph, or add a book with the plus:")
                .command(SEND)
                .nav_bar(self.place.tab, TABS)
                .build();
        }
        top.splash(
            Some(Glyph::Book),
            "The log is empty",
            "Bring the list you kept on Goodreads or StoryGraph, with its dates, ratings and \
             reviews. Export it there as a CSV file and send it from your computer:",
        )
        .command(SEND)
        .buttons([("bring", "How to export it"), ("add", "Add one book")])
        .nav_bar(self.place.tab, TABS)
        .build()
    }

    /// To read and Finished, which can run to thousands. Every row is one
    /// line and one line, so a page is measured from a few rows and only the
    /// books on it are looked at.
    fn list_tab(&mut self, context: &Context, which: Shelf) -> Screen {
        let tab = self.place.tab;
        let mut books = self.log.on(which);
        if books.is_empty() {
            let (title, summary) = if which == Shelf::ToRead {
                (
                    "Nothing to read next",
                    "Books you want to read are listed here, latest first.",
                )
            } else {
                (
                    "No finished books",
                    "A book moves here when you mark it finished, with the day you finished it.",
                )
            };
            return self
                .shelf_top()
                .splash(Some(Glyph::Books), title, summary)
                .button("add", "Add a book")
                .nav_bar(tab, TABS)
                .build();
        }
        if self.place.by_title {
            books.sort_by_cached_key(|book| (filed(&book.title), book.id));
        } else {
            books.sort_by_key(|book| {
                let day = if which == Shelf::Finished {
                    book.last_finished()
                } else {
                    book.added
                };
                std::cmp::Reverse((day, book.id))
            });
        }
        let highest = page_number(books.len());
        let top = self
            .shelf_top()
            .section_with_value(which.label(), counted(u32::from(highest), "book"));
        let sample = [("Title", "Author"); MOST_ROWS];
        let each = context
            .paginate_ranked_rows_under(
                &sample,
                true,
                highest,
                Position::AtTheFoot,
                &top.clone().build(),
            )
            .first()
            .map_or(1, |page| page.len().max(1));
        self.page_count = books.len().div_ceil(each);
        let page = self.place.pages[tab].min(self.page_count - 1);
        let today = Day::today();
        let rows: Vec<(String, String, String, RowLead)> = books
            .iter()
            .enumerate()
            .skip(page * each)
            .take(each)
            .map(|(index, book)| {
                let summary = if which == Shelf::Finished {
                    joined([
                        book.last_finished().map(|day| day.said(today)),
                        rating_words(book.rating),
                        author(book),
                    ])
                } else {
                    joined([author(book), pages(book)])
                };
                (
                    book_action(book.id),
                    context.one_line_row(&drawable(&book.title), true),
                    context.one_line_row(
                        if summary.is_empty() {
                            "Author not given"
                        } else {
                            &summary
                        },
                        true,
                    ),
                    page_number(index + 1).into(),
                )
            })
            .collect();
        self.place.pages[tab] = page;
        with_place(top.rows(rows), page, self.page_count)
            .nav_bar(tab, TABS)
            .build()
    }

    fn years_tab(&mut self, context: &Context) -> Screen {
        let tab = self.place.tab;
        let years = self.log.years();
        let undated = self.log.finished_without_a_date();
        let mut top = self.shelf_top();
        if undated > 0 {
            top = top.secondary(format!(
                "{} with no date, listed in no year.",
                counted(u32::try_from(undated).unwrap_or(u32::MAX), "finished book")
            ));
        }
        if years.is_empty() {
            return top
                .splash(
                    Some(Glyph::Books),
                    "No years yet",
                    "Each year you finish a book in is drawn here as a shelf of the books.",
                )
                .nav_bar(tab, TABS)
                .build();
        }
        let lines: Vec<(String, String, String, u16)> = years
            .iter()
            .map(|total| {
                let words = total.words();
                let (books, rest) = words.split_once(", ").unwrap_or((&words, ""));
                let goal = self
                    .place
                    .goals
                    .get(&total.year)
                    .map(|goal| format!("goal {goal}"));
                (
                    format!("year-{}", total.year),
                    books.to_owned(),
                    joined([
                        Some(if rest.is_empty() {
                            "No page counts".to_owned()
                        } else {
                            rest.to_owned()
                        }),
                        goal,
                    ]),
                    total.year,
                )
            })
            .collect();
        let measured: Vec<(&str, &str)> = lines
            .iter()
            .map(|(_, title, summary, _)| (title.as_str(), summary.as_str()))
            .collect();
        let layout = context.paginate_ranked_rows_under(
            &measured,
            true,
            years[0].year,
            Position::AtTheFoot,
            &top.clone().build(),
        );
        self.page_count = layout.len().max(1);
        let page = self.place.pages[tab].min(self.page_count - 1);
        self.place.pages[tab] = page;
        let shown = layout.get(page).cloned().unwrap_or_default();
        let screen = top.rows(shown.into_iter().map(|index| lines[index].clone()));
        with_place(screen, page, self.page_count)
            .nav_bar(tab, TABS)
            .build()
    }

    fn book_screen(&mut self, context: &Context, id: u32) -> Screen {
        let Some(book) = self.log.get(id) else {
            return ScreenBuilder::new("log-book")
                .top_bar("Reading Log")
                .owns_back(true)
                .empty_state("This book is not in the log.")
                .build();
        };
        if self.removing {
            return ScreenBuilder::new("log-remove")
                .top_bar("Reading Log")
                .owns_back(true)
                .confirm_loss(
                    "Remove this book?",
                    format!(
                        "{} goes out of the log with its dates and what you wrote about it.",
                        context.clamped_row(&drawable(&book.title), 3, false)
                    ),
                    ("remove-yes", "Remove"),
                    ("remove-no", "Keep it"),
                )
                .build();
        }
        // A long title and a long note both fit on most readers. Where they
        // do not, the note gives way first: its row opens the whole of it.
        for (title, note) in [(4, 8), (3, 4), (2, 2)] {
            let screen = self.book_page(context, book, title, note);
            if fits(&screen.clone().build(), context) {
                return screen.build();
            }
        }
        // Then the page runs on to another, a group of controls at a time.
        let mut pages = Vec::new();
        for (title, note) in [(3, 8), (2, 5), (2, 3), (1, 1)] {
            pages = self.book_pages(context, book, title, note);
            if pages
                .iter()
                .all(|page| fits(&with_place(page.clone(), 0, 2).build(), context))
            {
                break;
            }
        }
        let count = pages.len();
        let page = self.page.min(count.saturating_sub(1));
        let screen = pages
            .into_iter()
            .nth(page)
            .unwrap_or_else(|| self.book_top(context, book, 1));
        self.page = page;
        self.page_count = count;
        with_place(screen, page, count).build()
    }

    /// The bar and the heading of a book's page, the same on each when it
    /// takes several.
    fn book_top(&self, context: &Context, book: &Book, title: usize) -> ScreenBuilder {
        let mut menu = vec![
            ("edit-title", "Change the title"),
            ("edit-author", "Change the author"),
            ("edit-pages", "Set the page count"),
        ];
        if !book.note.is_empty() {
            menu.push(("clear-note", "Clear the note"));
        }
        menu.push(("remove", "Remove"));
        let mut screen = ScreenBuilder::new("log-book")
            .top_bar(book.shelf.label())
            .owns_back(true)
            .top_bar_overflow("menu", self.menu_open, menu);
        if let Some(done) = &self.done {
            screen = screen.banner(BannerLevel::Info, done.clone());
        }
        screen = screen.heading(context.clamped_row(&drawable(&book.title), title, false));
        match author(book) {
            Some(author) => screen.text(context.clamped_row(&author, 2, false)),
            None => screen,
        }
    }

    /// Everything about a book on one page, whether or not it fits.
    fn book_page(
        &self,
        context: &Context,
        book: &Book,
        title: usize,
        note: usize,
    ) -> ScreenBuilder {
        let screen = shelved(context, self.book_top(context, book, title), book);
        let mut rows = date_rows(book);
        rows.extend(self.word_rows(context, book, note));
        rated(screen.rows(rows), book)
    }

    /// The same on as many pages as it takes, with no group of controls
    /// split between two of them.
    fn book_pages(
        &self,
        context: &Context,
        book: &Book,
        title: usize,
        note: usize,
    ) -> Vec<ScreenBuilder> {
        let top = self.book_top(context, book, title);
        let mut pages = Vec::new();
        let mut page = shelved(context, top.clone(), book);
        let dates = date_rows(book);
        let words = self.word_rows(context, book, note);
        let is_rated = matches!(book.shelf, Shelf::Finished | Shelf::Aside);
        for (is_there, group) in [(!dates.is_empty(), 0), (is_rated, 1), (true, 2)] {
            if !is_there {
                continue;
            }
            let put = |screen: ScreenBuilder| match group {
                0 => screen.rows(dates.clone()),
                1 => rated(screen, book),
                _ => screen.rows(words.clone()),
            };
            let longer = put(page.clone());
            if fits(&with_place(longer.clone(), 0, 2).build(), context) {
                page = longer;
            } else {
                pages.push(std::mem::replace(&mut page, put(top.clone())));
            }
        }
        pages.push(page);
        pages
    }

    /// What the owner wrote about a book, each row opening the whole of it.
    fn word_rows(&self, context: &Context, book: &Book, note: usize) -> Vec<Row> {
        let mut rows: Vec<Row> = Vec::new();
        if let Some(review) = self.log.reviews.get(book.id) {
            // The start is enough to know which review it is.
            let start: String = readable(review).chars().take(400).collect();
            rows.push((
                "review",
                "Review".to_owned(),
                context.clamped_row(&drawable(&start), note.min(3), false),
                Glyph::Quote,
            ));
        }
        rows.push((
            "note",
            "Note".to_owned(),
            if book.note.is_empty() {
                "Nothing written".to_owned()
            } else {
                context.clamped_row(&drawable(&book.note), note, false)
            },
            Glyph::Feather,
        ));
        rows
    }

    fn readings_screen(&self, id: u32) -> Screen {
        let mut screen = ScreenBuilder::new("log-readings")
            .top_bar("Times read")
            .owns_back(true);
        let today = Day::today();
        let readings = self
            .log
            .get(id)
            .map(|book| book.readings.clone())
            .unwrap_or_default();
        // The last few. Each is two dates to tap, and nobody has corrected
        // the ninth reading of a book from the bottom of a second page.
        let from = readings.len().saturating_sub(5);
        for (index, reading) in readings.iter().enumerate().skip(from).rev() {
            let said =
                |day: Option<Day>| day.map_or_else(|| "No date".to_owned(), |day| day.said(today));
            screen = screen.rows([
                (
                    format!("start-{index}"),
                    format!("Started {}", said(reading.started)),
                    String::new(),
                    page_number(index + 1),
                ),
                (
                    format!("finish-{index}"),
                    format!("Finished {}", said(reading.finished)),
                    String::new(),
                    page_number(index + 1),
                ),
            ]);
        }
        screen.build()
    }

    /// The whole of a review, on as many pages as it takes.
    fn review_screen(&mut self, context: &Context, id: u32) -> Screen {
        let top = ScreenBuilder::new("log-review")
            .top_bar("Review")
            .owns_back(true);
        let Some(review) = self.log.reviews.get(id) else {
            return top
                .empty_state("There is no review of this book in the log.")
                .build();
        };
        let pages = context.paginate(&drawable(&readable(review)), false);
        self.page_count = pages.len().max(1);
        self.page = self.page.min(self.page_count - 1);
        let mut screen = top;
        for paragraph in pages.get(self.page).into_iter().flatten() {
            screen = screen.text(paragraph.clone());
        }
        with_place(screen, self.page, self.page_count).build()
    }

    fn when_screen(&self, when: &When, full: bool) -> Screen {
        let draft = when.draft;
        let mut screen = ScreenBuilder::new("log-date")
            .top_bar(if when.finish { "Finished" } else { "Started" })
            .owns_back(true);
        if full {
            screen = screen.heading(draft.said(None));
        }
        if when.refused {
            screen = screen.banner(
                BannerLevel::Attention,
                "The finish is before the start. Change one of them.",
            );
        } else if let Some(done) = &self.done {
            screen = screen.banner(BannerLevel::Info, done.clone());
        }
        let month = usize::from(draft.month)
            .checked_sub(1)
            .and_then(|index| MONTHS.get(index))
            .map_or_else(|| "Month not known".to_owned(), |name| (*name).to_owned());
        let day = if draft.day == 0 {
            "Day not known".to_owned()
        } else {
            draft.day.to_string()
        };
        for (name, label, lowest) in [
            ("year", draft.year.to_string(), false),
            ("month", month, draft.month == 0),
            ("day", day, draft.day == 0),
        ] {
            screen = screen
                .stepper(
                    label,
                    format!("{name}-less"),
                    Glyph::Minus,
                    format!("{name}-more"),
                    Glyph::Plus,
                )
                .stepper_ends(!lowest, true);
        }
        if !full {
            return screen
                .action_bar([
                    ("when-none", "No date"),
                    ("when-today", "Today"),
                    ("when-save", "Save"),
                ])
                .build();
        }
        screen
            .buttons([("when-today", "Today"), ("when-yesterday", "Yesterday")])
            .action_bar([("when-none", "No date"), ("when-save", "Save")])
            .build()
    }

    /// The found books, as rows with the section each group begins.
    fn found(&self) -> Vec<(Option<&'static str>, Line)> {
        let line = |book: &Book, action: String, summary: String| Line {
            action,
            title: drawable(&book.title).into_owned(),
            summary,
            lead: Glyph::Book.into(),
        };
        let mut lines: Vec<(Option<&'static str>, Line)> = self
            .log
            .matching(&self.words)
            .into_iter()
            .rev()
            .take(5)
            .enumerate()
            .map(|(index, book)| {
                (
                    (index == 0).then_some("In your log"),
                    line(
                        book,
                        book_action(book.id),
                        joined([author(book), Some(book.shelf.label().to_owned())]),
                    ),
                )
            })
            .collect();
        if let Answer::Found(books) = &self.answer {
            lines.extend(books.iter().enumerate().map(|(index, book)| {
                (
                    (index == 0).then_some("On Open Library"),
                    line(
                        book,
                        format!("found-{index}"),
                        joined([
                            author(book),
                            book.year.map(|year| year.to_string()),
                            pages(book),
                        ]),
                    ),
                )
            }));
        }
        lines
    }

    fn looking_screen(&mut self, context: &Context) -> Screen {
        let mut top = ScreenBuilder::new("log-looking")
            .top_bar("Add a book")
            .owns_back(true)
            .field("words", drawable(&self.words), "Title or author")
            .bottom_action("by-hand", "Write it in by hand");
        match &self.answer {
            Answer::None => top = top.button("ask-again", "Look on Open Library"),
            Answer::Asked(_) => top = top.activity("Asking Open Library", None),
            Answer::Failed(problem) => {
                top = top.problem_banner_with(problem, "ask-again", None);
            }
            Answer::Found(books) if books.is_empty() => {
                top = top.text(
                    "Open Library has no book under these words. Try fewer of them, or write \
                     the book in by hand.",
                );
            }
            Answer::Found(_) => {}
        }
        let mut lines = self.found();
        for (_, line) in &mut lines {
            line.title = context.clamped_row(&line.title, 2, true);
            line.summary = context.clamped_row(&line.summary, 2, true);
        }
        if lines.is_empty() {
            return top.build();
        }
        let measured: Vec<(Option<&str>, &str, &str)> = lines
            .iter()
            .map(|(section, line)| (*section, line.title.as_str(), line.summary.as_str()))
            .collect();
        let layout = context.paginate_rows_in_sections_under(
            &measured,
            true,
            Position::AtTheFoot,
            &top.clone().build(),
        );
        self.page_count = layout.len().max(1);
        self.page = self.page.min(self.page_count - 1);
        let mut screen = top;
        let mut run: Vec<(String, String, String, RowLead)> = Vec::new();
        for index in layout.get(self.page).cloned().unwrap_or_default() {
            let (section, line) = &lines[index];
            if let Some(section) = section {
                if !run.is_empty() {
                    screen = screen.rows(std::mem::take(&mut run));
                }
                screen = screen.section(*section);
            }
            run.push((
                line.action.clone(),
                line.title.clone(),
                line.summary.clone(),
                line.lead,
            ));
        }
        if !run.is_empty() {
            screen = screen.rows(run);
        }
        with_place(screen, self.page, self.page_count).build()
    }

    fn year_top(&self, year: u16) -> ScreenBuilder {
        let goal = self.place.goals.get(&year).copied();
        let mut menu = vec![(
            "goal",
            if goal.is_some() {
                "Change the goal"
            } else {
                "Set a goal"
            },
        )];
        if goal.is_some() {
            menu.push(("no-goal", "Take the goal off"));
        }
        let total = self
            .log
            .years()
            .into_iter()
            .find(|total| total.year == year)
            .unwrap_or_default();
        let mut words = total.words();
        if let Some(goal) = goal {
            words = format!("{words}. Goal {}", counted(goal, "book"));
        }
        let mut screen = ScreenBuilder::new("log-year")
            .top_bar(year.to_string())
            .owns_back(true)
            .top_bar_overflow("menu", self.menu_open, menu);
        if let Some(done) = &self.done {
            screen = screen.banner(BannerLevel::Info, done.clone());
        }
        screen.secondary(format!("{words}."))
    }

    /// A year as the books on their shelves, in the order they were
    /// finished. Tapping a spine opens the book.
    fn year_screen(&mut self, context: &mut Context, year: u16) -> Screen {
        let metrics = context.metrics();
        let top = self.year_top(year);
        let (width, height, millimetres) = kobo_ui::with_text_scale(metrics.text_scale, || {
            let area = metrics.prose_area(true, false);
            let used = top
                .clone()
                .build()
                .layout_with(&metrics, &Chrome::measuring(true))
                .content_used();
            let room = area.height - used - 2 * area.gap - metrics.page_position_band();
            let millimetres = (room / metrics.tenth_mm(10).max(1)).clamp(20, 400);
            (
                metrics.content_width(),
                metrics.tenth_mm(millimetres * 10),
                millimetres,
            )
        });
        let books = self.log.finished_in(year);
        let pages_of: Vec<Option<u16>> = books.iter().map(|book| book.pages).collect();
        let shelves = spines::arrange(&pages_of, width, height, &metrics);
        self.page_count = shelves.len();
        self.page = self.page.min(self.page_count - 1);
        let standing = &shelves[self.page];
        let key = ArtKey {
            year,
            page: self.page,
            revision: self.revision,
            height,
        };
        let ready = match &self.art {
            Some((drawn, picture)) if *drawn == key => Some(*picture),
            _ => spines::draw(&books, standing, width, height, &metrics).and_then(|surface| {
                let wide = u32::try_from(surface.width).ok()?;
                let high = u32::try_from(surface.height).ok()?;
                context.put_picture(ART, wide, high, surface.pixels)
            }),
        };
        let links: Vec<PictureLink> = standing
            .iter()
            .filter_map(|spine| {
                let pixels = |value: i32| u32::try_from(value).ok();
                Some(PictureLink {
                    action: kobo_sdk::action_id(&book_action(books.get(spine.book)?.id)),
                    x: pixels(spine.place.x)?,
                    y: pixels(spine.place.y)?,
                    width: pixels(spine.place.width)?,
                    height: pixels(spine.place.height)?,
                })
            })
            .collect();
        self.art = ready.map(|picture| (key, picture));
        let screen = match ready {
            Some(picture) => top
                .unframed_picture(picture, u16::try_from(millimetres).unwrap_or(u16::MAX))
                .picture_links(links),
            None => top.text("The standing could not be drawn. The books are under Finished."),
        };
        with_place(screen, self.page, self.page_count).build()
    }

    fn sent_screen(&self, full: bool) -> Screen {
        let mut screen = ScreenBuilder::new("log-sent")
            .top_bar("Bring in a list")
            .owns_back(true);
        match &self.sent.stage {
            Stage::Nothing if !full => screen
                .text(
                    "Export your books from Goodreads or StoryGraph as a CSV file. Then, on \
                     your computer:",
                )
                .command(SEND)
                .build(),
            Stage::Nothing => screen
                .text(
                    "Goodreads and StoryGraph both let you export your books as a CSV file. On \
                     Goodreads it is under My Books, Import and export. On StoryGraph it is \
                     under Manage Account.",
                )
                .text("Then, on the computer you use with this reader:")
                .command(SEND)
                .secondary("You see what the file holds before anything is added.")
                .build(),
            Stage::List(_) => screen.activity("Looking for a file", None).build(),
            Stage::File { .. } => screen.activity("Reading the file", None).build(),
            Stage::Saving(_) => screen.activity("Saving the books", None).build(),
            Stage::Broken { sent, why } => screen
                .heading("This file cannot be read")
                .text(format!("{}: {why}", drawable(&sent.title)))
                .action_bar([("sent-later", "Not now"), ("sent-remove", "Remove file")])
                .build(),
            Stage::Ready {
                import,
                paper_only,
                count,
                ..
            } => {
                let total = u32::try_from(count.total).unwrap_or(u32::MAX);
                if full {
                    screen = screen.heading(sent::heading(import.source()));
                }
                screen = screen.facts(sent::facts(count, import.skipped));
                if count.not_paper > 0 {
                    screen = screen.toggle(
                        "paper-only",
                        "Paper books only",
                        if count.not_paper == 1 {
                            "1 ebook or audiobook in the file".to_owned()
                        } else {
                            format!("{} ebooks and audiobooks in the file", count.not_paper)
                        },
                        *paper_only,
                    );
                }
                if full && count.own_shelves > 0 {
                    screen = screen.secondary(format!(
                        "{} on shelves you named yourself. The ones with a date go under \
                         Finished, the rest under To read.",
                        counted(u32::try_from(count.own_shelves).unwrap_or(u32::MAX), "book")
                    ));
                }
                if total > 0 {
                    screen = screen
                        .primary_button("sent-add", format!("Add {}", counted(total, "book")));
                }
                screen
                    .action_bar([("sent-later", "Not now"), ("sent-remove", "Remove file")])
                    .build()
            }
        }
    }
}

fn refused_screen(why: &str) -> Screen {
    ScreenBuilder::new("log-refused")
        .top_bar("Reading Log")
        .splash(
            Some(Glyph::Books),
            "The log could not be opened",
            format!("{why} Nothing has been changed."),
        )
        .button("load-again", "Try again")
        .build()
}

fn by_hand_screen(title: &str, author: &str) -> Screen {
    ScreenBuilder::new("log-by-hand")
        .top_bar("Write it in")
        .owns_back(true)
        .field("hand-title", drawable(title), "The title on the cover")
        .field_label("Title")
        .field("hand-author", drawable(author), "Who wrote it")
        .field_label("Author")
        .primary_button("hand-next", "Next")
        .build()
}

/// A row of a book's page: its control, its two lines and its mark.
type Row = (&'static str, String, String, Glyph);

/// The facts of a book, and the shelf it is on.
fn shelved(context: &Context, mut screen: ScreenBuilder, book: &Book) -> ScreenBuilder {
    let facts = joined([
        book.year.map(|year| year.to_string()),
        pages(book),
        (!book.shelves.is_empty()).then(|| drawable(&book.shelves.join(", ")).into_owned()),
    ]);
    if !facts.is_empty() {
        screen = screen.secondary(context.clamped_row(&facts, 2, false));
    }
    let selected = Shelf::ALL
        .iter()
        .position(|shelf| *shelf == book.shelf)
        .unwrap_or(0);
    screen.segmented(
        selected,
        Shelf::ALL.map(|shelf| (shelf_action(shelf), shelf.label())),
    )
}

fn date_rows(book: &Book) -> Vec<Row> {
    let today = Day::today();
    let latest = book.latest().unwrap_or_default();
    let said = |day: Option<Day>| day.map_or_else(|| "No date".to_owned(), |day| day.said(today));
    let mut rows: Vec<Row> = Vec::new();
    if book.shelf != Shelf::ToRead || latest.started.is_some() {
        rows.push((
            "started",
            "Started".to_owned(),
            said(latest.started),
            Glyph::CalendarCheck,
        ));
    }
    if book.shelf == Shelf::Finished || latest.finished.is_some() {
        rows.push((
            "finished",
            "Finished".to_owned(),
            said(latest.finished),
            Glyph::Check,
        ));
    }
    if book.readings.len() > 1 {
        rows.push((
            "readings",
            format!("Read {} times", book.readings.len()),
            "Each start and finish".to_owned(),
            Glyph::Stack,
        ));
    }
    rows
}

fn rated(mut screen: ScreenBuilder, book: &Book) -> ScreenBuilder {
    if matches!(book.shelf, Shelf::Finished | Shelf::Aside) {
        let label = rating_words(book.rating).map_or_else(
            || "No rating".to_owned(),
            |rating| format!("You gave it {rating}"),
        );
        screen = screen
            .stepper(label, "rate-less", Glyph::Minus, "rate-more", Glyph::Plus)
            .stepper_ends(book.rating > 0, book.rating < crate::log::FULL_RATING);
    }
    screen
}

/// Which copy to save, and what each is for.
fn copy_screen(full: bool) -> Screen {
    let mut screen = ScreenBuilder::new("log-copy")
        .top_bar("Save a copy")
        .owns_back(true)
        .choose(
            "What is the copy for?",
            [
                ("copy-markdown", "Reading it"),
                ("copy-csv", "Another reading tracker"),
            ],
        );
    if full {
        screen = screen.text(
            "The one for reading is Markdown and has everything, with every date. The one for a \
             tracker is a CSV file with the columns of a Goodreads export. Those have room for \
             whole stars only, and for the last time a book was finished.",
        );
    }
    screen
        .secondary("The CSV file arrives with a name ending in .txt. Change that to .csv.")
        .build()
}

fn shelve_screen(context: &Context, book: &Book) -> Screen {
    let mut screen = ScreenBuilder::new("log-shelve")
        .top_bar("Add a book")
        .owns_back(true)
        .heading(context.clamped_row(&drawable(&book.title), 3, false));
    let facts = joined([
        author(book),
        book.year.map(|year| year.to_string()),
        pages(book),
    ]);
    if !facts.is_empty() {
        screen = screen.secondary(facts);
    }
    screen
        .choose(
            "Where does it go?",
            [
                (NEW_SHELVES[0].0, "Reading it now"),
                (NEW_SHELVES[1].0, "Want to read it"),
                (NEW_SHELVES[2].0, "Finished it"),
            ],
        )
        .build()
}
