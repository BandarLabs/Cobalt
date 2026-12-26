//! Every screen but the page of a part.

use crate::course::{Course, Part, Standing, Turn};
use crate::days::{self, spoken};
use crate::novels::{Novel, LENGTHS};
use crate::pages::many_novels;
pub(crate) use crate::pages::opening_of;
pub use crate::sheet::{EARLIER, LATER};
use crate::shelves::{authors, Shelf};
use crate::{App, Ask, Carry, Place, Trouble};
use kobo_sdk::prelude::*;
use kobo_sdk::{BannerLevel, Chrome, DiagnosticSeverity, Glyph, Position, RowEdge, RowLead};

pub const YES: &str = "yes";
const NO: &str = "no";
pub const NOVELS: &str = "novels";
pub const PARTS: &str = "parts";
pub const SCHEDULE: &str = "schedule";
pub const READ: &str = "read";
pub const MARK_READ: &str = "mark-read";
pub const FETCH_AGAIN: &str = "fetch-again";
pub const RETRY_SAVING: &str = "retry-saving";
pub const START: &str = "start";
pub const AGAIN: &str = "again";
pub const REMOVE: &str = "remove";
pub const STOP: &str = "stop";
pub const RETRY: &str = "retry";
pub const FIND: &str = "find";
pub const SPANS: &str = "spans";
pub const AUTHORS: &str = "authors";
pub const ABOUT: &str = "about";
/// Followed by the number of a novel.
pub const NOVEL: &str = "novel-";
/// Followed by the number of a part.
pub const PART: &str = "part-";
/// Followed by a number of minutes.
pub const LENGTH: &str = "length-";
/// Followed by a day of the week, counted from Monday.
pub const WEEKDAY: &str = "weekday-";

/// The one command an owner needs, exactly as it is typed.
pub(crate) const SEND: &str = "kobo send FILE --to instalments";

/// The action that opens a shelf.
pub fn shelf_action(group: Shelf) -> String {
    match group {
        Shelf::Kind(kind) => format!("kind-{}", kind.to_ascii_lowercase()),
        Shelf::Span(at) => format!("span-{at}"),
        Shelf::Author(at) => format!("author-{at}"),
        Shelf::Serials => "serials".to_owned(),
        Shelf::Here => "here".to_owned(),
        Shelf::Found => "found".to_owned(),
    }
}

/// One row of a list: its action, title, summary, mark and value.
type Row = (String, String, String, Glyph, String);

/// Whether nothing on a screen is cut off on this reader at this text size.
fn fits(context: &Context, screen: &Screen) -> bool {
    screen
        .diagnostics(&context.metrics(), &Chrome::measuring(true))
        .issues
        .iter()
        .all(|issue| issue.severity != DiagnosticSeverity::Error)
}

/// The fullest of these screens that fits. `draw` is given how many of the
/// things that can be done without to leave out.
fn fullest(context: &Context, most: usize, draw: impl Fn(usize) -> Screen) -> Screen {
    (0..most)
        .map(&draw)
        .find(|screen| fits(context, screen))
        .unwrap_or_else(|| draw(most))
}

/// A figure with its thousands set apart, as print has it.
fn grouped(figure: u32) -> String {
    if figure < 1_000 {
        figure.to_string()
    } else {
        format!("{},{:03}", figure / 1_000, figure % 1_000)
    }
}

/// A word with its first letter made a capital.
fn capital(words: &str) -> String {
    let mut letters = words.chars();
    letters.next().map_or_else(String::new, |first| {
        first.to_uppercase().chain(letters).collect()
    })
}

fn many_parts(count: usize) -> String {
    if count == 1 {
        "1 part".to_owned()
    } else {
        format!("{count} parts")
    }
}

/// What a part is called in copies and notes made from it.
pub(crate) fn title_of(novel: &Novel, part: &Part) -> String {
    format!("{}, part {}", novel.title, part.number)
}

impl App {
    pub(crate) fn screen(&self, context: &Context) -> Screen {
        if !self.awaited.is_empty() {
            return ScreenBuilder::new("instalments")
                .top_bar("Instalments")
                .activity("Opening", None)
                .build();
        }
        if self.typing.is_open() {
            return ScreenBuilder::new("find")
                .top_bar("Find a novel")
                .owns_back(true)
                .text_entry(&self.typing, "Title or author", "Find")
                .build();
        }
        let screen = match self.here() {
            Place::Novels => self.novels_screen(context),
            Place::Shelf(group) => self.shelf_screen(context, group),
            Place::Spans | Place::Authors => self.ways_screen(context),
            Place::About => self.about_screen(context),
            Place::Novel(id) => self.novel_screen(context, id),
            Place::Schedule(id) => self.schedule_screen(context, id),
            Place::Fetching(id) => self.fetching_screen(id),
            Place::Today => self.today_screen(context),
            Place::Parts => self.parts_screen(context),
            Place::Reading => {
                let title = self
                    .current_novel()
                    .map_or("", |novel| novel.title.as_str());
                return self
                    .book
                    .screen(title)
                    .unwrap_or_else(|| self.novels_screen(context));
            }
        };
        match self.asking {
            Some(ask) => self.question(ask),
            None => screen,
        }
    }

    /// Puts what went wrong above everything else, when something did.
    fn warned(&self, screen: ScreenBuilder) -> ScreenBuilder {
        if let Some(notice) = self.notice {
            return screen.banner(BannerLevel::Attention, notice);
        }
        if let Some(note) = &self.note {
            return screen.banner(note.level, note.words.clone());
        }
        if let Some(advice) = self.unsaved {
            return screen
                .banner(
                    BannerLevel::Error,
                    format!("What you have read was not saved. {advice}"),
                )
                .banner_action(RETRY_SAVING, "Try again");
        }
        if self.progress.failed {
            let screen = screen.banner(
                BannerLevel::Error,
                if self.progress.out_of_room() {
                    "There is no room left to keep your page in more parts."
                } else {
                    "Your page in this part was not saved."
                },
            );
            return if self.progress.out_of_room() {
                screen
            } else {
                screen.banner_action(RETRY_SAVING, "Try again")
            };
        }
        screen
    }

    /// A list, a page at a time, under what `screen` has already. It opens
    /// on the page that has row `first` in it.
    fn list(&self, context: &Context, screen: ScreenBuilder, rows: &[Row], first: usize) -> Screen {
        let rows: Vec<Row> = rows
            .iter()
            .map(|(action, title, under, mark, value)| {
                let title = context.clamped_row_beside(title, value, 2, false);
                (action.clone(), title, under.clone(), *mark, value.clone())
            })
            .collect();
        let measured: Vec<(&str, &str, RowEdge<'_>)> = rows
            .iter()
            .map(|(_, title, under, _, value)| {
                let edge = RowEdge {
                    trailing: value,
                    ..RowEdge::new()
                };
                (title.as_str(), under.as_str(), edge)
            })
            .collect();
        let pages = context.paginate_rows_with_edges_under(
            &measured,
            false,
            Position::AtTheFoot,
            &screen.clone().build(),
        );
        let opens_on = pages.iter().position(|page| page.contains(&first));
        let page = self
            .turned
            .get(&self.here())
            .copied()
            .or(opens_on)
            .unwrap_or(0)
            .min(pages.len().saturating_sub(1));
        self.listed.set((page, pages.len()));
        let shown = pages.get(page).map(Vec::as_slice).unwrap_or_default();
        let screen = screen.rows_with_trailing(shown.iter().filter_map(|at| {
            let (action, title, under, mark, value) = rows.get(*at)?.clone();
            Some((action, title, under, RowLead::Icon(mark), value))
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

    // ---- The novels ----------------------------------------------------

    /// The front as rows, for when something has to be said above it.
    fn novels_screen(&self, context: &Context) -> Screen {
        let rows: Vec<Row> = self
            .ways_in()
            .into_iter()
            .map(|way| {
                let mark = match way.action.as_str() {
                    FIND => Glyph::Search,

                    _ => Glyph::Book,
                };
                (way.action, way.name, String::new(), mark, way.note)
            })
            .collect();
        let deeper = self.trail.len() > 1;
        let screen = self.warned(
            ScreenBuilder::new("novels")
                .top_bar("Instalments")
                .owns_back(deeper),
        );
        self.list(context, screen, &rows, 0)
    }

    /// The lengths or the authors as rows.
    fn ways_screen(&self, context: &Context) -> Screen {
        let by_author = self.here() == Place::Authors;
        let row = |action: String, name: String, note: String| {
            (action, name, String::new(), Glyph::Book, note)
        };
        let rows: Vec<Row> = if by_author {
            authors()
                .iter()
                .enumerate()
                .map(|(at, author)| {
                    row(
                        shelf_action(Shelf::Author(at)),
                        author.listed.clone(),
                        many_novels(author.count),
                    )
                })
                .collect()
        } else {
            self.spans()
                .into_iter()
                .map(|span| row(span.action, span.name, span.note))
                .collect()
        };
        let title = if by_author { "By author" } else { "By length" };
        let screen = self.warned(ScreenBuilder::new("ways").top_bar(title).owns_back(true));
        self.list(context, screen, &rows, 0)
    }

    fn shelf_screen(&self, context: &Context, group: Shelf) -> Screen {
        let title = if group == Shelf::Found {
            self.wanted.clone()
        } else {
            group.name()
        };
        let screen = self.warned(ScreenBuilder::new("shelf").top_bar(title).owns_back(true));
        let novels = self.on_shelf_named(group);
        if novels.is_empty() {
            return match group {
                Shelf::Found => screen
                    .empty_state(format!(
                        "No novel in English at Project Gutenberg has {} in its title or its \
                         author\u{2019}s name.",
                        self.wanted
                    ))
                    .primary_button(FIND, "Look for something else")
                    .build(),
                _ => screen
                    .empty_state("Novels you start are kept here, and so are books you send.")
                    .text(format!(
                        "To send an EPUB or a text file from a computer: {SEND}"
                    ))
                    .build(),
            };
        }
        let rows: Vec<Row> = novels
            .into_iter()
            .map(|novel| {
                (
                    format!("{NOVEL}{}", novel.id),
                    novel.title.clone(),
                    novel.by(),
                    Glyph::Book,
                    self.standing_of(novel),
                )
            })
            .collect();
        self.list(context, screen, &rows, 0)
    }

    /// Where the texts come from and what may be done with them, on as many
    /// pages as the size of the text needs.
    fn about_screen(&self, context: &Context) -> Screen {
        let said = Self::about();
        let page_of = |from: usize, to: usize| {
            let mut screen = ScreenBuilder::new("about")
                .top_bar("Where they come from")
                .owns_back(true);
            for words in &said[from..to] {
                screen = screen.text(words.clone());
            }
            // Room for the numbers of the pages is measured whether or not
            // they turn out to be needed.
            screen.page_turns(EARLIER, LATER).page_position(1, 2)
        };
        let mut pages: Vec<(usize, usize)> = Vec::new();
        let mut from = 0;
        while from < said.len() {
            let to = (from + 1..=said.len())
                .rev()
                .find(|to| fits(context, &page_of(from, *to).build()))
                .unwrap_or(from + 1);
            pages.push((from, to));
            from = to;
        }
        let page = self.turned.get(&Place::About).copied().unwrap_or(0);
        let page = page.min(pages.len() - 1);
        self.listed.set((page, pages.len()));
        let short = |count: usize| u16::try_from(count).unwrap_or(u16::MAX);
        let (from, to) = pages[page];
        page_of(from, to)
            .page_position(short(page + 1), short(pages.len()))
            .build()
    }

    /// How long a novel is, in words and hours.
    pub(crate) fn length_of(novel: &Novel) -> String {
        let words = grouped((novel.words + 500) / 1_000 * 1_000);
        let about = if novel.counted { "" } else { "About " };
        format!("{about}{words} words, {}", novel.hours())
    }

    /// How many parts a novel makes from here, and when the last is for.
    pub(crate) fn outlook(&self, novel: &Novel) -> String {
        let today = (self.today)();
        let (minutes, days) = self.schedule_of(novel.id);
        let (count, last) = if let Some(course) = self.saved.course(novel.id) {
            let Some(map) = self.map_of(novel.id) else {
                return format!("Part {} is next.", course.past.len() + 1);
            };
            let parts = course.parts(map, today);
            let last = parts.last().and_then(|part| match part.turn {
                Turn::Next(day) | Turn::Later(day) => day,
                _ => None,
            });
            (parts.len(), last)
        } else {
            let count = novel.parts_at(minutes);
            let last = today.map(|today| {
                (1..count).fold(days.on_or_after(today), |day, _| days.on_or_after(day + 1))
            });
            (usize::from(count), last)
        };
        match last {
            Some(last) => format!(
                "{}, the last for {}.",
                many_parts(count),
                spoken(last, today)
            ),
            None => format!("{}.", many_parts(count)),
        }
    }

    pub(crate) fn schedule_words(&self, id: u32) -> String {
        let (minutes, days) = self.schedule_of(id);
        format!("{minutes} minutes, {}", days.words())
    }

    fn novel_screen(&self, context: &Context, id: u32) -> Screen {
        let Some(novel) = self.novel(id) else {
            return self.novels_screen(context);
        };
        let course = self.saved.course(id);
        fullest(context, 3, |without| {
            let mut screen = self.warned(
                ScreenBuilder::new("novel")
                    .top_bar(if without > 1 {
                        novel.title.as_str()
                    } else {
                        "Novel"
                    })
                    .owns_back(true),
            );
            if self.is_here(id) {
                screen = screen.top_bar_glyph(REMOVE, "Remove from this reader", Glyph::Trash);
            }
            if without < 2 {
                screen = screen.heading(novel.title.as_str());
            }
            screen = screen.text(novel.by());
            let mut facts = Vec::new();
            if without < 1 && !novel.printed.is_empty() {
                facts.push(("First printed", novel.printed.clone()));
            }
            facts.push(("Length", Self::length_of(novel)));
            facts.push((
                "On this reader",
                if course.is_some() {
                    "Yes".to_owned()
                } else {
                    format!("No, {} to fetch", novel.size())
                },
            ));
            screen = if without < 3 {
                screen.facts(facts)
            } else if course.is_some() {
                // The largest text on the smallest panel has room for a line.
                screen.text(format!("{}. On this reader.", novel.hours()))
            } else {
                screen.text(format!("{}, {} to fetch.", novel.hours(), novel.size()))
            };
            let finished = course.is_some_and(|course| course.finished);
            if finished {
                let count = course.map_or(0, |course| course.past.len());
                return screen
                    .text(format!("{}, all read.", many_parts(count)))
                    .primary_button(AGAIN, "Read it again")
                    .build();
            }
            let start = match course {
                Some(course) => format!("Go on with part {}", course.past.len() + 1),
                None => "Start reading".to_owned(),
            };
            screen
                .rows([(
                    SCHEDULE,
                    capital(&self.schedule_words(id)),
                    self.outlook(novel),
                    RowLead::Icon(Glyph::Clock),
                )])
                .primary_button(START, start)
                .build()
        })
    }

    fn schedule_screen(&self, context: &Context, id: u32) -> Screen {
        let Some(novel) = self.novel(id) else {
            return self.novels_screen(context);
        };
        let (minutes, days) = self.schedule_of(id);
        let begun = self
            .saved
            .course(id)
            .is_some_and(|course| !course.past.is_empty());
        fullest(context, 2, |without| {
            let mut screen = self.warned(
                ScreenBuilder::new("schedule")
                    .top_bar("Schedule")
                    .owns_back(true),
            );
            if without < 1 {
                screen = screen.heading(novel.title.as_str());
            }
            screen = screen
                .section("Minutes a part")
                .segmented(
                    LENGTHS
                        .iter()
                        .position(|length| *length == minutes)
                        .unwrap_or(1),
                    LENGTHS
                        .into_iter()
                        .map(|length| (format!("{LENGTH}{length}"), length.to_string())),
                )
                .section("Days")
                // Whole names. Three letters at the smallest text size are
                // narrower than a fingertip.
                .chips(
                    (0..7).map(|day| (format!("{WEEKDAY}{day}"), days::name(day), days.has(day))),
                )
                .text(self.outlook(novel));
            if begun && without < 2 {
                screen = screen.secondary("A change starts with the next part.");
            }
            screen.build()
        })
    }

    // ---- Fetching ------------------------------------------------------

    fn fetching_screen(&self, id: u32) -> Screen {
        let Some(novel) = self.novel(id) else {
            return ScreenBuilder::new("fetching").top_bar("Novel").build();
        };
        let screen = ScreenBuilder::new("fetching")
            .top_bar(novel.title.as_str())
            .owns_back(true);
        match &self.trouble {
            Some(Trouble::Fetch(problem)) => return screen.problem_state(problem, RETRY).build(),
            Some(Trouble::Keep(advice)) => {
                return screen
                    .banner(
                        BannerLevel::Error,
                        format!("The novel was not kept. {advice}"),
                    )
                    .primary_button(RETRY, "Try again")
                    .build();
            }
            None => {}
        }
        let screen = match (&self.carry, self.carry.as_ref().and_then(Carry::received)) {
            (_, Some(received)) => screen
                .transfer(
                    "Fetching from Project Gutenberg",
                    u64::from(received),
                    Some(u64::from(novel.thousands.max(received / 1_000)) * 1_000),
                )
                .cancellable(STOP, "Stop"),
            (Some(Carry::Cutting(..)), _) => screen.activity("Finding its chapters", None),
            _ => screen.activity("Keeping it on this reader", None),
        };
        screen
            .text("It is fetched once. After that it is read without a network.")
            .build()
    }

    // ---- The novel being read ------------------------------------------

    fn today_screen(&self, context: &Context) -> Screen {
        let (Some(novel), Some(course)) = (self.current_novel(), self.current()) else {
            return self.novels_screen(context);
        };
        let screen = self.warned(ScreenBuilder::new("today").top_bar(novel.title.as_str()));
        if self.missing == Some(novel.id) {
            return screen
                .banner(
                    BannerLevel::Attention,
                    "The text of this novel is no longer whole on this reader. What you have \
                     read is still marked.",
                )
                .primary_button(FETCH_AGAIN, format!("Fetch it again, {}", novel.size()))
                .action_bar([(PARTS, "Parts"), (NOVELS, "Novels")])
                .build();
        }
        let Some(parts) = self.parts() else {
            return screen.activity("Opening", None).build();
        };
        if course.finished {
            return self.finished_screen(screen, course, &parts);
        }
        let Some(part) = parts.iter().find(|part| matches!(part.turn, Turn::Next(_))) else {
            return screen.activity("Opening", None).build();
        };
        let today = (self.today)();
        let standing = course.standing(today);
        let begun = self.is_begun(novel.id, part);
        fullest(context, 3, |without| {
            let mut screen =
                screen
                    .clone()
                    .heading(format!("Part {} of {}", part.number, parts.len()));
            let mut facts = Vec::new();
            if let Turn::Next(Some(day)) = part.turn {
                let words = if Some(day) == today {
                    format!("Today, {}", spoken(day, today))
                } else {
                    spoken(day, today)
                };
                facts.push(("For", words));
            }
            let length = part.minutes();
            facts.push(("Length", format!("{length} minutes")));
            if without < 3 && !part.chapter.is_empty() {
                let lines = 3 - without;
                facts.push((
                    "Starts in",
                    context.clamped_row(&part.starts_in(), lines, true),
                ));
            }
            if standing == Standing::ReadToday && without < 2 {
                facts.push(("Read today", format!("Part {}", part.number - 1)));
            }
            if let Some(Turn::Later(Some(day))) = parts.last().map(|part| part.turn) {
                if without < 1 {
                    facts.push(("Last part", spoken(day, today)));
                }
            }
            screen = screen.facts(facts);
            screen = match (standing, begun) {
                (Standing::Due, false) => screen.primary_button(READ, "Read"),
                (_, true) => screen
                    .primary_button(READ, "Go on reading")
                    .button(MARK_READ, "Mark as read"),
                _ => screen.button(READ, "Read it now"),
            };
            screen
                .action_bar([(PARTS, "Parts"), (SCHEDULE, "Schedule"), (NOVELS, "Novels")])
                .build()
        })
    }

    fn finished_screen(&self, screen: ScreenBuilder, course: &Course, parts: &[Part]) -> Screen {
        let today = (self.today)();
        let read = course.past.iter().filter(|past| !past.left_out).count();
        let screen = screen
            .heading("All parts read")
            .text(if read == parts.len() {
                format!("{}.", many_parts(read))
            } else {
                format!(
                    "{read} of {}, the others left out.",
                    many_parts(parts.len())
                )
            });
        let screen = match course.span() {
            Some((first, last)) => screen.facts([
                ("First part", spoken(first, today)),
                ("Last part", spoken(last, today)),
            ]),
            None => screen,
        };
        screen
            .primary_button(NOVELS, "Choose another novel")
            .button(AGAIN, "Read it again")
            .action_bar([(PARTS, "Parts"), (NOVELS, "Novels")])
            .build()
    }

    fn parts_screen(&self, context: &Context) -> Screen {
        let screen = ScreenBuilder::new("parts").top_bar("Parts").owns_back(true);
        let Some(parts) = self.parts() else {
            return screen
                .empty_state("The parts are worked out from the text, which is not on this reader.")
                .build();
        };
        let today = (self.today)();
        let rows: Vec<Row> = parts
            .iter()
            .map(|part| {
                let number = part.number;
                let (mark, when) = match part.turn {
                    Turn::Read(Some(day)) => (Glyph::Check, format!("Read {}", spoken(day, today))),
                    Turn::Read(None) => (Glyph::Check, "Read".to_owned()),
                    Turn::LeftOut => (Glyph::Circle, "Left out".to_owned()),
                    Turn::Next(Some(day)) => {
                        (Glyph::Bookmark, format!("Next, {}", spoken(day, today)))
                    }
                    Turn::Next(None) => (Glyph::Bookmark, "Next".to_owned()),
                    Turn::Later(Some(day)) => (Glyph::Circle, spoken(day, today)),
                    Turn::Later(None) => (Glyph::Circle, String::new()),
                };
                let (title, under) = if part.chapter.is_empty() {
                    (format!("Part {number}"), when)
                } else if when.is_empty() {
                    (part.starts_in(), format!("Part {number}"))
                } else {
                    (part.starts_in(), format!("Part {number}. {when}"))
                };
                (
                    format!("{PART}{number}"),
                    title,
                    under,
                    mark,
                    format!("{} min", part.minutes()),
                )
            })
            .collect();
        let next = parts
            .iter()
            .position(|part| matches!(part.turn, Turn::Next(_)))
            .unwrap_or(0);
        self.list(context, screen, &rows, next)
    }

    fn question(&self, ask: Ask) -> Screen {
        let screen = ScreenBuilder::new("question")
            .top_bar("Instalments")
            .owns_back(true);
        let title = |id: u32| {
            self.novel(id)
                .map_or("this novel", |novel| novel.title.as_str())
        };
        let sent = |id: u32| self.novel(id).is_some_and(Novel::is_sent);
        let asked = match ask {
            Ask::Remove(id) => screen.confirm_loss(
                format!("Remove {}?", title(id)),
                if sent(id) {
                    "Its text and the record of what you have read in it go from this reader. \
                     To read it again, send it again."
                } else {
                    "Its text and the record of what you have read in it go from this reader. \
                     It can be fetched again."
                },
                (YES, "Remove"),
                (NO, "Keep"),
            ),
            Ask::Jump(number) => {
                let next = self.current().map_or(1, |course| course.past.len() + 1);
                let between = if next + 1 == number {
                    format!(
                        "Part {next} is marked as left out. You can still open it from the list."
                    )
                } else {
                    format!("Parts {next} to {} are marked as left out. You can still open them from the list.", number - 1)
                };
                screen.confirm(
                    format!("Go on to part {number}?"),
                    between,
                    (YES, format!("Go to part {number}")),
                    (NO, "Stay"),
                )
            }
            Ask::Again(id) => screen.confirm_loss(
                format!("Read {} again?", title(id)),
                "It starts at part 1, and the days on which you read it are forgotten.",
                (YES, "Start again"),
                (NO, "Keep"),
            ),
        };
        asked.build()
    }

    // ---- What stands round the words of a part -------------------------

    pub(crate) fn heading_of(&self, part: &Part) -> String {
        let count = self.parts().map_or(part.number, |parts| parts.len());
        format!("Part {} of {count}", part.number)
    }

    pub(crate) fn facts_of(&self, part: &Part) -> Vec<String> {
        let today = (self.today)();
        let day = match part.turn {
            Turn::Next(Some(day)) | Turn::Later(Some(day)) => Some(spoken(day, today)),
            Turn::Read(Some(day)) => Some(format!("Read {}", spoken(day, today))),
            _ => None,
        };
        let length = format!("{} minutes", part.minutes());
        let mut facts = vec![match day {
            Some(day) => format!("{day}, {length}"),
            None => length,
        }];
        // A part that starts with a chapter shows its heading just below.
        if !part.starts_chapter {
            facts.push(part.starts_in());
        }
        facts
    }

    /// What the last page says under the last words.
    pub(crate) fn ending_of(&self, novel: &Novel, part: &Part) -> Vec<String> {
        let count = self.parts().map_or(part.number, |parts| parts.len());
        if part.number >= count {
            return vec![format!("The end of {}.", novel.title)];
        }
        let mut ending = vec![format!("End of part {} of {count}.", part.number)];
        if matches!(part.turn, Turn::Next(_)) {
            let today = (self.today)();
            let (_, days) = self.schedule_of(novel.id);
            let next = part.number + 1;
            ending.push(match today {
                Some(today) => format!(
                    "Part {next} is for {}.",
                    spoken(days.on_or_after(today + 1), Some(today))
                ),
                None => format!("Part {next} is next."),
            });
        }
        ending
    }
}
