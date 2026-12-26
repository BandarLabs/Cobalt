//! Every screen that is not a drawn page: the ones that ask or explain
//! something, and the lists again as rows for when a message has to stand
//! above them.

use crate::gather::{by_file, thousands_of, Trouble};
use crate::shelves::{Shelf, ANY_LENGTH};
use crate::stories::{self, Story};
use crate::{App, Place};
use kobo_sdk::prelude::*;
use kobo_sdk::{BannerLevel, Chrome, DiagnosticSeverity, Glyph, Position, RowEdge, RowLead};

pub use crate::sheet::{EARLIER, LATER};

pub const YES: &str = "yes";
const NO: &str = "no";
pub const KEEP_SHELF: &str = "keep-shelf";
pub const RETRY_SAVING: &str = "retry-saving";
pub const STOP: &str = "stop";
pub const RETRY: &str = "retry";
pub const KINDS: &str = "kinds";
pub const AUTHORS: &str = "authors";
pub const FIND: &str = "find";
pub const ABOUT: &str = "about";
/// Followed by the number of a length, counted from nought.
pub const BAND: &str = "band-";
/// Followed by the key of a story.
pub const STORY: &str = "story-";

/// The action that opens some stories.
pub fn shelf_action(shelf: Shelf) -> String {
    match shelf {
        Shelf::Kind(kind, ANY_LENGTH) => format!("kind-{kind}"),
        Shelf::Kind(kind, band) => format!("kind-{kind}-{band}"),
        Shelf::Author(at) => format!("author-{at}"),
        Shelf::Here => "here".to_owned(),
        Shelf::Found => "found".to_owned(),
    }
}

/// One row of a list: its action, title, summary, mark and note.
type Row = (String, String, String, Glyph, String);

impl App {
    pub(crate) fn screen(&self, context: &Context) -> Screen {
        if !self.awaited.is_empty() {
            return ScreenBuilder::new("stories")
                .top_bar("Short Stories")
                .activity("Opening", None)
                .build();
        }
        if self.typing.is_open() {
            return ScreenBuilder::new("find")
                .top_bar("Find a story")
                .owns_back(true)
                .text_entry(&self.typing, "Title or author", "Find")
                .build();
        }
        if self.asking {
            return self.question();
        }
        match self.here() {
            Place::Front | Place::Kinds(_) | Place::Authors | Place::Shelf(_) => {
                self.rows_screen(context)
            }
            Place::About => self.about_screen(context),
            Place::Fetching => self.fetching_screen(),
            Place::Reading => {
                let title = self.open.map_or("", |story| story.title);
                self.book
                    .screen(title)
                    .unwrap_or_else(|| self.rows_screen(context))
            }
        }
    }

    /// Puts what went wrong above everything else, when something did.
    fn warned(&self, screen: ScreenBuilder) -> ScreenBuilder {
        if let Some(notice) = &self.notice {
            return screen.banner(BannerLevel::Attention, notice.clone());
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
            return if self.progress.out_of_room() {
                screen.banner(
                    BannerLevel::Error,
                    "There is no room left to keep your page in more stories.",
                )
            } else {
                screen
                    .banner(BannerLevel::Error, "Your page in the story was not saved.")
                    .banner_action(RETRY_SAVING, "Try again")
            };
        }
        screen
    }

    /// What a drawn page has on it, as rows.
    fn rows_screen(&self, context: &Context) -> Screen {
        let screen = self.warned(
            ScreenBuilder::new("stories")
                .top_bar(self.name_of_page())
                .owns_back(self.trail.len() > 1),
        );
        let entries = match self.here() {
            Place::Shelf(group) => {
                let stories = self.on_shelf_named(group);
                if stories.is_empty() {
                    return self.nothing_here(screen, group);
                }
                let rows: Vec<Row> = stories.into_iter().map(|story| self.row(story)).collect();
                return self.list(context, screen, &rows);
            }
            Place::Kinds(band) => Self::kinds(band),
            Place::Authors => Self::authors_index(),
            _ => self.ways_in(),
        };
        let rows: Vec<Row> = entries
            .into_iter()
            .map(|entry| {
                let mark = if entry.action == FIND {
                    Glyph::Search
                } else {
                    Glyph::Book
                };
                (entry.action, entry.name, entry.such_as, mark, entry.note)
            })
            .collect();
        self.list(context, screen, &rows)
    }

    fn row(&self, story: &Story) -> Row {
        let mark = if self.is_begun(story) {
            Glyph::Bookmark
        } else if self.saved.read.contains(story.key) {
            Glyph::Check
        } else if self.saved.kept.contains(story.key) {
            Glyph::Book
        } else {
            Glyph::Download
        };
        (
            format!("{STORY}{}", story.key),
            story.title.to_owned(),
            self.standing(story, story.author.to_owned()),
            mark,
            format!("{} min", story.minutes()),
        )
    }

    fn nothing_here(&self, screen: ScreenBuilder, group: Shelf) -> Screen {
        match group {
            Shelf::Found => screen
                .empty_state(format!(
                    "No story on the list has {} in its title or its author\u{2019}s name.",
                    self.wanted
                ))
                .primary_button(FIND, "Look for something else")
                .build(),
            _ => screen
                .empty_state(
                    "Stories you open are kept here, and can then be read without a network.",
                )
                .build(),
        }
    }

    fn list(&self, context: &Context, screen: ScreenBuilder, rows: &[Row]) -> Screen {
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
        let page = self.turned.get(&self.here()).copied().unwrap_or(0);
        let page = page.min(pages.len().saturating_sub(1));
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

    /// Where the texts come from and what may be done with them, on as many
    /// pages as the size of the text needs.
    fn about_screen(&self, context: &Context) -> Screen {
        let said = Self::about();
        let page_of = |from: usize, to: usize| {
            let mut screen = ScreenBuilder::new("about")
                .top_bar("Where they come from")
                .owns_back(true);
            for words in &said[from..to] {
                screen = screen.text(*words);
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

    /// Asks before fetching the stories of a page, which can be a few
    /// megabytes.
    fn question(&self) -> Screen {
        let stories = self.not_kept();
        let files = by_file(&stories);
        let size: u32 = files.iter().map(|file| thousands_of(file)).sum();
        let (count, from) = match (stories.len(), files.len()) {
            (1, _) => (
                "1 story on this page is".to_owned(),
                "It comes in 1 file".to_owned(),
            ),
            (count, files) => (
                format!("{count} stories on this page are"),
                if files == 1 {
                    "They come in 1 file".to_owned()
                } else {
                    format!("They come in {files} files")
                },
            ),
        };
        ScreenBuilder::new("question")
            .top_bar(self.name_of_page())
            .owns_back(true)
            .confirm(
                "Fetch the stories on this page?",
                format!(
                    "{count} not on this reader. {from}, {} in all. After that no network is \
                     needed to read them.",
                    stories::size(size)
                ),
                (YES, "Fetch"),
                (NO, "Not now"),
            )
            .build()
    }

    fn fetching_screen(&self) -> Screen {
        let title = self
            .gather
            .as_ref()
            .and_then(|gather| gather.wanted)
            .map_or("Short Stories", |story| story.title);
        let screen = ScreenBuilder::new("fetching")
            .top_bar(title)
            .owns_back(true);
        let Some(gather) = &self.gather else {
            return screen.build();
        };
        match &gather.trouble {
            Some(Trouble::Fetch(problem)) => return screen.problem_state(problem, RETRY).build(),
            Some(Trouble::Keep(advice)) => {
                return screen
                    .banner(
                        BannerLevel::Error,
                        format!("The story was not kept. {advice}"),
                    )
                    .primary_button(RETRY, "Try again")
                    .build();
            }
            None => {}
        }
        let screen = match gather.received() {
            Some((received, total)) => screen
                .transfer(
                    "Fetching from Project Gutenberg",
                    u64::from(received),
                    Some(u64::from(total)),
                )
                .cancellable(STOP, "Stop"),
            None => screen.activity("Keeping it on this reader", None),
        };
        let words = match gather.wanted {
            None => format!("File {} of {}.", gather.at, gather.files),
            Some(story) => match stories::with(story).len() - 1 {
                0 => "It is fetched once. After that it is read without a network.".to_owned(),
                1 => "It is fetched once. 1 more story on the list is in the same file and is \
                      kept too."
                    .to_owned(),
                more => format!(
                    "It is fetched once. {more} more stories on the list are in the same file \
                     and are kept too."
                ),
            },
        };
        screen.text(words).build()
    }
}

/// Whether nothing on a screen is cut off on this reader at this text size.
fn fits(context: &Context, screen: &Screen) -> bool {
    screen
        .diagnostics(&context.metrics(), &Chrome::measuring(true))
        .issues
        .iter()
        .all(|issue| issue.severity != DiagnosticSeverity::Error)
}
