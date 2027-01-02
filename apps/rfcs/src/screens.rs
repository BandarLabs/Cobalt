//! Every screen but the page of a memo, which the shared reader draws.

use crate::figure::Plates;
use crate::index::{Entry, MOST_FOUND};
use crate::library::Place;
use crate::picks::SHELVES;
use crate::{
    App, List, Want, CONTINUE, EARLIER, KEEP, LATER, LIBRARY, OPEN, PUT_AWAY, READ, RELATED,
    REMOVE, RENEW, RETRY, SEARCH, SUBJECT,
};
use kobo_sdk::prelude::*;
use kobo_sdk::{
    BannerLevel, Chrome, DiagnosticSeverity, Glyph, Orientation, PictureLink, Position, RowLead,
};

/// One row of a list: its action, its title, what is under it, its mark.
type Row = (String, String, String, Glyph);

/// The most related memos listed on a memo's own page.
const RELATED_SHOWN: usize = 6;

/// What there is to say under a memo's title in a list.
fn facts_line(entry: &Entry) -> String {
    let mut line = format!("RFC {}", entry.number);
    if !entry.date.is_empty() {
        line.push_str(", ");
        line.push_str(&entry.date);
    }
    if let Some(by) = entry.replaced_by.last() {
        line.push_str(&format!(", replaced by RFC {by}"));
    } else if !entry.status.is_empty() {
        line.push_str(", ");
        line.push_str(&entry.standing().to_lowercase());
    }
    line
}

/// "RFCs 2616, 7230".
fn numbers(memos: &[u32]) -> String {
    let names: Vec<String> = memos.iter().map(u32::to_string).collect();
    format!("RFCs {}", names.join(", "))
}

/// The memos an entry names, with what each has to do with it, the newer
/// ones first.
fn related(entry: &Entry) -> Vec<(u32, &'static str)> {
    let groups = [
        (&entry.replaced_by, "Replaces this one"),
        (&entry.changed_by, "Changes this one"),
        (&entry.replaces, "Replaced by this one"),
        (&entry.changes, "Changed by this one"),
    ];
    let mut all = Vec::new();
    for (memos, how) in groups {
        for number in memos.iter().rev() {
            all.push((*number, how));
        }
    }
    all
}

/// A number with its thousands apart, as it is written in a sentence.
fn grouped(number: usize) -> String {
    let digits = number.to_string();
    let mut out = String::new();
    for (at, digit) in digits.chars().enumerate() {
        if at > 0 && (digits.len() - at) % 3 == 0 {
            out.push(',');
        }
        out.push(digit);
    }
    out
}

fn fits(context: &Context, screen: &Screen) -> bool {
    screen
        .diagnostics(&context.metrics(), &Chrome::measuring(true))
        .issues
        .iter()
        .all(|issue| issue.severity != DiagnosticSeverity::Error)
}

/// Marks a title set at the size of prose and not as a heading. It is for one
/// so long that no heading of it fits a page in the largest text.
const PROSE: u8 = 0;

/// Which part of what is known about a memo is on a page.
///
/// It is all on one page wherever it fits. A long title in the largest text
/// takes most of a small panel, and then the facts are on a second page.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Part {
    Whole,
    Title,
    Facts,
}

/// What a memo is called and who wrote it, at the head of its own page.
fn titled(
    context: &Context,
    screen: ScreenBuilder,
    entry: &Entry,
    level: u8,
    lines: usize,
) -> ScreenBuilder {
    if entry.title.is_empty() {
        return screen.heading(format!("RFC {}", entry.number)).text(
            "Its title is not known yet. The list of RFCs has not been fetched to this reader, \
             or has no such number.",
        );
    }
    let title = context.clamped_row(&entry.title, lines, true);
    let screen = match level {
        PROSE => screen.text(title),
        _ => screen.heading_at_level(level, title),
    };
    if entry.authors.is_empty() {
        return screen;
    }
    screen.text(context.clamped_row(&entry.authors, lines.min(3), true))
}

impl App {
    /// Whether the page on the panel is the last of its list.
    pub(crate) fn at_the_end(&self, context: &Context) -> bool {
        let turns = self.screen(context).page_turns;
        turns
            .and_then(|turns| turns.position)
            .is_none_or(|(page, of)| page >= of)
    }

    pub(crate) fn screen(&self, context: &Context) -> Screen {
        match self.trail.here() {
            Place::Home => self.home(context),
            Place::Subject(at) => self.subject(context, at),
            Place::Search => self.asking(),
            Place::Found => self.results(context),
            Place::Library => self.on_this_reader(context),
            Place::Memo(number) => self.memo(context, number),
            Place::Related(number) => self.all_related(context, number),
            Place::Reading(number) => self.waiting(number),
            // Drawn by `figure`, which has to hand its picture over.
            Place::Figure(_) => ScreenBuilder::new("rfc-figure").top_bar("Figure").build(),
        }
    }

    /// The memo to go on with.
    pub(crate) fn last_read(&self) -> Option<u32> {
        self.library.iter().next().map(|held| held.entry.number)
    }

    /// A list, a page at a time, under whatever `screen` has already.
    fn list(&self, context: &Context, screen: ScreenBuilder, rows: &[Row], bar: bool) -> Screen {
        let rows: Vec<(&str, String, &str, Glyph)> = rows
            .iter()
            .map(|(action, title, under, mark)| {
                let title = context.clamped_row(title, 2, bar);
                (action.as_str(), title, under.as_str(), *mark)
            })
            .collect();
        let measured: Vec<(&str, &str)> = rows
            .iter()
            .map(|(_, title, under, _)| (title.as_str(), *under))
            .collect();
        let pages = context.paginate_rows_under(
            &measured,
            bar,
            Position::AtTheFoot,
            &screen.clone().build(),
        );
        let page = self.trail.page().min(pages.len().saturating_sub(1));
        let shown = pages.get(page).map(Vec::as_slice).unwrap_or_default();
        let screen = screen.rows(shown.iter().filter_map(|at| {
            let (action, title, under, mark) = rows.get(*at)?;
            Some((
                *action,
                title.clone(),
                (*under).to_owned(),
                RowLead::Icon(*mark),
            ))
        }));
        if pages.len() < 2 {
            return screen.build();
        }
        let short = |count: usize| u16::try_from(count).unwrap_or(u16::MAX);
        screen
            .page_turns(EARLIER, LATER)
            .page_position(short(page + 1), short(pages.len()))
            .build()
    }

    /// A memo in a list. The mark says whether it is on this reader.
    fn memo_row(&self, entry: &Entry) -> Row {
        let mark = match self.library.get(entry.number) {
            Some(held) if held.kept => Glyph::Bookmark,
            Some(_) => Glyph::Book,
            None => Glyph::Note,
        };
        let title = if entry.title.is_empty() {
            format!("RFC {}", entry.number)
        } else {
            entry.title.clone()
        };
        (
            format!("{OPEN}{}", entry.number),
            title,
            facts_line(entry),
            mark,
        )
    }

    /// Follows a row of whichever list is on the panel.
    pub(crate) fn row(&mut self, context: &mut Context, action: ActionId) {
        if let Some(at) =
            (0..SHELVES.len()).find(|at| action_id(&format!("{SUBJECT}{at}")) == action)
        {
            self.go(context, Place::Subject(at));
            return;
        }
        let offered: Vec<u32> = match self.trail.here() {
            Place::Subject(at) => SHELVES
                .get(at)
                .map(|shelf| shelf.memos.to_vec())
                .unwrap_or_default(),
            Place::Found => self.found.iter().map(|entry| entry.number).collect(),
            Place::Library => self.library.iter().map(|held| held.entry.number).collect(),
            Place::Memo(number) | Place::Related(number) => related(&self.entry(number))
                .into_iter()
                .map(|(number, _)| number)
                .collect(),
            _ => Vec::new(),
        };
        let chosen = offered
            .into_iter()
            .find(|number| action_id(&format!("{OPEN}{number}")) == action);
        if let Some(number) = chosen {
            self.go(context, Place::Memo(number));
        }
    }

    /// Adds what went wrong, when something did.
    fn warned(&self, screen: ScreenBuilder) -> ScreenBuilder {
        if let Some((problem, _)) = &self.trouble {
            screen.problem_banner_with(problem, RETRY, None)
        } else if let Some(notice) = &self.notice {
            screen.banner(BannerLevel::Attention, notice.clone())
        } else if self.progress.failed {
            let words = if self.progress.out_of_room() {
                "There is no room left for your places in more RFCs."
            } else {
                "Your places in RFCs could not be read or saved on this reader."
            };
            screen.banner(BannerLevel::Attention, words)
        } else {
            screen
        }
    }

    fn home(&self, context: &Context) -> Screen {
        let screen = self
            .warned(ScreenBuilder::new("rfcs").top_bar("RFCs"))
            .top_bar_glyph(LIBRARY, "On this reader", Glyph::Bookmark)
            .bottom_action_marked(SEARCH, "Search", Glyph::Search);
        let mut rows = Vec::new();
        if let Some(held) = self.library.iter().next() {
            let (_, title, _, _) = self.memo_row(&held.entry);
            rows.push((
                CONTINUE.to_owned(),
                title,
                format!("RFC {}, opened last", held.entry.number),
                Glyph::Book,
            ));
        }
        for (at, shelf) in SHELVES.iter().enumerate() {
            rows.push((
                format!("{SUBJECT}{at}"),
                shelf.name.to_owned(),
                numbers(shelf.memos),
                Glyph::Folder,
            ));
        }
        self.list(context, screen, &rows, true)
    }

    fn subject(&self, context: &Context, at: usize) -> Screen {
        let Some(subject) = SHELVES.get(at) else {
            return self.home(context);
        };
        let rows: Vec<Row> = subject
            .memos
            .iter()
            .map(|number| self.memo_row(&self.entry(*number)))
            .collect();
        let screen = self.warned(ScreenBuilder::new("rfc-subject").top_bar(subject.name));
        self.list(context, screen, &rows, false)
    }

    fn asking(&self) -> Screen {
        ScreenBuilder::new("rfc-search")
            .top_bar("RFCs")
            .text_entry_with_hint(
                &self.entry,
                "Search RFCs",
                "A number, or words from a title or an author",
                "Search",
            )
            .build()
    }

    fn results(&self, context: &Context) -> Screen {
        let screen = ScreenBuilder::new("rfc-results").top_bar(self.query.clone());
        if self.list_state != List::Ready {
            if let Some((problem, _)) = &self.trouble {
                return screen.problem_state(problem, RETRY).build();
            }
            if self.notice.is_some() {
                return self
                    .warned(screen)
                    .primary_button(RENEW, "Try again")
                    .build();
            }
            let words = if self.list_state == List::Loading {
                "Opening the list of RFCs"
            } else {
                "Fetching the list of every RFC, 2 MB. It is kept on this reader."
            };
            return screen.activity(words, None).build();
        }
        let renewing = matches!(self.fetching, Some((_, Want::List)));
        let mut screen = self.warned(screen);
        if !renewing {
            screen = screen.top_bar_glyph(RENEW, "Fetch a newer list", Glyph::Refresh);
        }
        let count = self.found.len();
        let from = format!(
            "{}{} of {} RFCs, as listed on {}",
            // The search stops counting there, so more may have the words.
            if count == MOST_FOUND { "First " } else { "" },
            grouped(count),
            grouped(self.list.len()),
            self.list.made()
        );
        screen = screen.secondary(if renewing {
            "Fetching a newer list".to_owned()
        } else {
            from
        });
        if count == 0 {
            return screen
                .splash(
                    None,
                    "No RFC found",
                    "No title or author has these words. Try fewer, or type a number.",
                )
                .build();
        }
        let rows: Vec<Row> = self
            .found
            .iter()
            .map(|entry| self.memo_row(entry))
            .collect();
        self.list(context, screen, &rows, false)
    }

    fn on_this_reader(&self, context: &Context) -> Screen {
        let screen = self.warned(ScreenBuilder::new("rfc-library").top_bar("On this reader"));
        if self.library.is_empty() {
            return screen
                .empty_state(
                    "RFCs you open are kept here for reading without a network, the last 12 \
                     by themselves and others when you tap the download mark.",
                )
                .build();
        }
        let mut rows = Vec::new();
        // The ones asked for first, because those are the ones looked for.
        for kept in [true, false] {
            for held in self.library.iter().filter(|held| held.kept == kept) {
                rows.push(self.memo_row(&held.entry));
            }
        }
        self.list(context, screen, &rows, false)
    }

    fn memo(&self, context: &Context, number: u32) -> Screen {
        let entry = self.entry(number);
        let related = related(&entry);
        let page =
            |part, title, rows| self.memo_with(context, &entry, &related, (part, title, rows));
        // The most that fits is shown: first fewer of the other memos, then
        // the whole title set smaller, and then a page for the title and
        // another for the rest. A title is cut only if it is longer than a
        // page of its own.
        let listed: Vec<usize> = (0..=related.len().min(RELATED_SHOWN)).rev().collect();
        let whole = listed.iter().map(|rows| ((1, 12), *rows));
        for (title, rows) in whole.chain([((2, 12), 0)]) {
            let screen = page(Part::Whole, title, rows);
            if fits(context, &screen) {
                return screen;
            }
        }
        if self.trail.page() == 0 {
            for title in [
                (1, 12),
                (2, 12),
                (PROSE, 12),
                (PROSE, 8),
                (PROSE, 6),
                (PROSE, 4),
            ] {
                let screen = page(Part::Title, title, 0);
                if fits(context, &screen) {
                    return screen;
                }
            }
            return page(Part::Title, (PROSE, 2), 0);
        }
        for rows in listed {
            let screen = page(Part::Facts, (1, 1), rows);
            if fits(context, &screen) {
                return screen;
            }
        }
        page(Part::Facts, (1, 1), 0)
    }

    fn memo_with(
        &self,
        context: &Context,
        entry: &Entry,
        related: &[(u32, &'static str)],
        (part, (level, lines), rows): (Part, (u8, usize), usize),
    ) -> Screen {
        let number = entry.number;
        let mut screen =
            self.warned(ScreenBuilder::new("rfc-memo").top_bar(format!("RFC {number}")));
        let held = self.library.get(number);
        let keeping = self.keeping == Some(number) && self.fetching.is_some();
        if held.is_some_and(|held| held.kept) {
            screen = screen.top_bar_glyph(REMOVE, "Remove from this reader", Glyph::Trash);
        } else if !keeping && entry.has_text {
            screen = screen.top_bar_glyph(KEEP, "Keep on this reader", Glyph::Download);
        }
        if part != Part::Whole {
            let page = if part == Part::Title { 1 } else { 2 };
            screen = screen.page_turns(EARLIER, LATER).page_position(page, 2);
        }
        if entry.has_text {
            screen = screen.bottom_action_marked(READ, "Read", Glyph::Book);
        }
        if part != Part::Facts {
            screen = titled(context, screen, entry, level, lines);
        }
        if part != Part::Title {
            screen = self.standing(context, screen, entry, related, rows);
        }
        screen.build()
    }

    /// When a memo was published, how it stands now, and the memos that
    /// replaced or changed it.
    fn standing(
        &self,
        context: &Context,
        mut screen: ScreenBuilder,
        entry: &Entry,
        related: &[(u32, &'static str)],
        rows: usize,
    ) -> ScreenBuilder {
        let held = self.library.get(entry.number);
        let keeping = self.keeping == Some(entry.number) && self.fetching.is_some();
        let mut facts = Vec::new();
        if !entry.date.is_empty() {
            facts.push(("Published", entry.date.clone()));
        }
        if !entry.status.is_empty() {
            facts.push(("Standing", entry.standing().to_owned()));
        }
        // Said even when the rows below have no room for it: whether a
        // standard still stands is the first thing to know about it.
        if let Some(by) = entry.replaced_by.last().filter(|_| rows == 0) {
            facts.push(("Replaced by", format!("RFC {by}")));
        }
        facts.push((
            "Kept",
            match held {
                Some(held) if held.kept => "Yes",
                Some(_) => "Until 12 others are opened",
                None if keeping => "Being fetched",
                None => "No",
            }
            .to_owned(),
        ));
        screen = screen.facts(facts);
        let every = rows == related.len();
        let named = if every { rows } else { rows.saturating_sub(1) };
        let mut list: Vec<Row> = related
            .iter()
            .take(named)
            .map(|(number, how)| {
                let (action, title, under, mark) = self.related_row(*number, how);
                (action, context.one_line_row(&title, true), under, mark)
            })
            .collect();
        if !every {
            list.push((
                RELATED.to_owned(),
                format!("All {} related RFCs", related.len()),
                "Replaced or changed".to_owned(),
                Glyph::Stack,
            ));
        }
        if !list.is_empty() {
            screen =
                screen.rows(list.into_iter().map(|(action, title, under, mark)| {
                    (action, title, under, RowLead::Icon(mark))
                }));
        }
        if entry.has_text {
            return screen;
        }
        screen.text("Only a scan of this RFC was published, so it cannot be set as pages.")
    }

    /// A memo that replaced or changed another, or was replaced or changed by
    /// it. One whose title is not known is already called by its number.
    fn related_row(&self, number: u32, how: &str) -> Row {
        let entry = self.entry(number);
        let (action, title, _, mark) = self.memo_row(&entry);
        let under = if entry.title.is_empty() {
            how.to_owned()
        } else {
            format!("RFC {number}. {how}")
        };
        (action, title, under, mark)
    }

    fn all_related(&self, context: &Context, number: u32) -> Screen {
        let rows: Vec<Row> = related(&self.entry(number))
            .into_iter()
            .map(|(number, how)| self.related_row(number, how))
            .collect();
        let screen = self
            .warned(ScreenBuilder::new("rfc-related").top_bar(format!("Related to RFC {number}")));
        self.list(context, screen, &rows, false)
    }

    /// A memo that is not ready to be read yet, or could not be fetched.
    fn waiting(&self, number: u32) -> Screen {
        let screen = ScreenBuilder::new("rfc-waiting").top_bar(format!("RFC {number}"));
        if let Some((problem, _)) = &self.trouble {
            return screen.problem_state(problem, RETRY).build();
        }
        if self.notice.is_some() {
            return self.warned(screen).build();
        }
        let labour = self
            .labour
            .iter()
            .find(|labour| labour.memo() == Some(number));
        if let Some(labour) = labour {
            let progress = labour.progress() / 25 * 25;
            return screen.activity("Setting the pages", Some(progress)).build();
        }
        let words = if matches!(self.fetching, Some((_, Want::Memo(_)))) {
            format!("Fetching RFC {number}")
        } else {
            format!("Opening RFC {number}")
        };
        screen.activity(words, None).build()
    }

    /// One figure by itself, with the page on its side.
    pub(crate) fn figure(&mut self, context: &mut Context, index: usize) -> Screen {
        let screen = ScreenBuilder::new("rfc-figure").top_bar(match self.open {
            Some(number) => format!("RFC {number}, figure"),
            None => "Figure".to_owned(),
        });
        let picture = self
            .figures
            .get(index)
            .and_then(|rows| self.plates.large(context, rows));
        let Some(picture) = picture else {
            Plates::put_large_away(context);
            return screen
                .splash(
                    None,
                    "Figure not drawn",
                    "There was no room to draw this figure larger.",
                )
                .build();
        };
        context.set_orientation(Orientation::Landscape);
        let (width, height) = picture.source;
        screen
            .unframed_picture(picture, 200)
            .picture_links(vec![PictureLink {
                action: action_id(PUT_AWAY),
                x: 0,
                y: 0,
                width,
                height,
            }])
            .build()
    }
}
