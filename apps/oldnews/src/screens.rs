//! What the panel shows, for each thing the application can be doing.

use crate::calendar::MONTHS;
use crate::issues::{self, Issue};
use crate::region::Size;
use crate::saved::{Place, View};
use crate::{calendar, part_key, OldNews, Show, Want};
use kobo_sdk::failure::{Cause, Problem, Service};
use kobo_sdk::prelude::*;
use kobo_sdk::{Glyph, PictureLink, Position, RowLead, TaskError, JOIN_WIFI};

/// Page numbers on one screen: six rows of six, each a finger wide.
pub const PAGES_SHOWN: usize = 36;

const NAME: &str = "Old Newspapers";
const LIBRARY: Service<'static> = Service::new("The Library of Congress");

/// Stands at the head of every part's words.
pub const WARNING: &str =
    "A computer read these words from the picture. Some are wrong and some are missing.";
pub const NO_WORDS: &str = "The computer found no words in this part of the page.";

/// A failure in the terms an owner can act on. The general sentences speak of
/// a server address, which nobody typed here.
pub fn explained(error: TaskError) -> Problem {
    let mut problem = LIBRARY.explain(error);
    let message = match problem.cause {
        Cause::NotFound => {
            "The Library of Congress has no file for this page. Choose another paper."
        }
        Cause::Unreachable => "The Library of Congress did not answer. Try again in a minute.",
        Cause::TimedOut => {
            "The Library of Congress is still preparing this page. Try again in a minute."
        }
        Cause::TooLarge => "This page is too large for the reader. Choose another one.",
        // The Library refuses for a while when it has been asked too often.
        Cause::Rejected | Cause::Forbidden | Cause::Blocked => {
            "The Library of Congress refused to send this page. Try again in an hour."
        }
        _ => return problem,
    };
    message.clone_into(&mut problem.message);
    problem.retryable = !matches!(problem.cause, Cause::NotFound | Cause::TooLarge);
    problem
}

/// For a file that arrived and was not what it should have been.
pub fn unreadable() -> Problem {
    let mut problem = LIBRARY.explain(TaskError::Unreachable);
    "The file the Library of Congress sent could not be read. Try again, or choose another paper."
        .clone_into(&mut problem.message);
    problem
}

fn count(value: usize) -> u16 {
    u16::try_from(value).unwrap_or(u16::MAX)
}

/// A count with its thousands set apart, as 28,708.
fn grouped(value: usize) -> String {
    if value < 1_000 {
        value.to_string()
    } else {
        format!("{},{:03}", grouped(value / 1_000), value % 1_000)
    }
}

/// The day and the town, as they stand under a paper's name.
fn dateline(issue: &Issue) -> String {
    format!(
        "{} {}, {}",
        issue.day.weekday(),
        issue.day.words(),
        issue.paper().place
    )
}

/// The strip along the top of the panel where the runtime takes no touch for an
/// application. A target that reaches into it is left out whole, so the one
/// over the picture starts below it, and its points are counted from there.
pub fn margin(context: &Context) -> u32 {
    u32::try_from(context.metrics().screen_margin()).unwrap_or(0)
}

impl OldNews {
    pub(crate) fn draw(&mut self, context: &mut Context) {
        let screen = match self.show {
            Show::Page => self.page_screen(margin(context)),
            Show::Papers(at) => self.papers_screen(context, at),
            Show::Pages(at) => self.pages_screen(at),
            Show::Months => self.months_screen(),
            Show::Days(month) => self.days_screen(month),
        };
        context.set_screen(screen);
    }

    fn page_screen(&self, margin: u32) -> Screen {
        let Some(place) = &self.saved.place else {
            return ScreenBuilder::new("oldnews")
                .top_bar(NAME)
                .splash(
                    None,
                    "No newspaper is open",
                    "Choose one from the papers of this day.",
                )
                .bottom_action("papers", "Papers")
                .build();
        };
        if let Some((want, problem)) = &self.failure {
            if *want != Want::Part {
                return self.failure_screen(place, *want, problem);
            }
        }
        if let View::Words(..) = place.view {
            return self.words_screen(place);
        }
        let key = place.key().map(|key| match place.view {
            View::Part(part, _) => part_key(&key, part),
            _ => key,
        });
        match &self.shown {
            Some(shown) if key.as_ref() == Some(&shown.key) => {
                self.picture_screen(place, shown, margin)
            }
            _ => Self::waiting_screen(place),
        }
    }

    /// The newspaper on the whole panel, over the controls and nothing else.
    fn picture_screen(&self, place: &Place, shown: &crate::Shown, margin: u32) -> Screen {
        let (width, height) = shown.picture.source;
        let screen = ScreenBuilder::new("oldnews-page")
            .top_bar(place.issue.paper().title)
            .full_bleed_picture(shown.picture, 500)
            .picture_links(vec![PictureLink {
                action: ActionId::PICTURE_POINT,
                x: 0,
                y: margin,
                width,
                height: height.saturating_sub(margin),
            }]);
        let part = match place.view {
            View::Part(_, size) => Some(size),
            _ => None,
        };
        let mut actions = Vec::new();
        if let Some(size) = part {
            actions.push(("whole", "Whole page".to_owned()));
            actions.push((
                "size",
                match size {
                    Size::Columns => "Larger",
                    Size::Large => "Smaller",
                }
                .to_owned(),
            ));
            if place
                .pages
                .get(place.page)
                .is_some_and(|page| page.has_words)
            {
                actions.push(("words", "Text".to_owned()));
            }
        } else {
            actions.push(("papers", "Papers".to_owned()));
            actions.push((
                "pages",
                format!("{} of {}", place.page + 1, place.pages.len()),
            ));
            if place.page + 1 < place.pages.len() {
                actions.push(("next-page", "Next page".to_owned()));
            }
        }
        let mut screen = screen.action_bar(actions);
        if let Some((_, problem)) = &self.failure {
            // The soft picture is still worth looking at, so the reason there
            // is no sharp one stands over it and can be put away.
            screen = screen.dialog("No sharp picture", "close", |dialog| {
                let dialog = dialog.text(&problem.message);
                if problem.cause == Cause::Offline {
                    dialog.buttons([(JOIN_WIFI, "Join Wi-Fi"), ("close", "Close")])
                } else {
                    dialog.buttons([("retry", "Try again"), ("close", "Close")])
                }
            });
        }
        screen
            .build()
            .with_reading(true)
            .with_auto_hidden_top_bar(true)
            .with_own_back(part.is_some())
    }

    /// Names the paper while its page is on the way, so that the wait already
    /// says what it is for.
    fn waiting_screen(place: &Place) -> Screen {
        let paper = place.issue.paper();
        let what = if place.pages.len() > 1 {
            format!("Getting page {} of {}", place.page + 1, place.pages.len())
        } else {
            "Getting the page".to_owned()
        };
        ScreenBuilder::new("oldnews-wait")
            .top_bar(NAME)
            .splash(Some(Glyph::News), paper.title, dateline(&place.issue))
            .activity(what, None)
            .secondary("Tap any part of the page to read it large. Tap an edge to move along.")
            .bottom_action("papers", "Papers")
            .build()
            .with_own_back(!matches!(place.view, View::Whole))
    }

    fn failure_screen(&self, place: &Place, want: Want, problem: &Problem) -> Screen {
        let screen = ScreenBuilder::new("oldnews-failure").top_bar(place.issue.paper().title);
        let mut screen = if problem.cause == Cause::NotFound {
            // The usual heading for this speaks of an address, and nobody
            // typed one.
            screen.splash(Some(Glyph::News), "This page is missing", &problem.message)
        } else {
            screen.problem_state(problem, "retry")
        };
        if want == Want::Words {
            return screen
                .bottom_action("whole", "Whole page")
                .build()
                .with_own_back(true);
        }
        if self.saved.earlier.is_some() {
            screen = screen.button("earlier", "Open the last page read");
        }
        screen
            .bottom_action("papers", "Papers")
            .build()
            .with_own_back(!matches!(place.view, View::Whole))
    }

    fn words_screen(&self, place: &Place) -> Screen {
        let View::Words(part, _, at) = place.view else {
            return Self::waiting_screen(place);
        };
        let key = place.key().map(|key| part_key(&key, part));
        let Some((_, pages)) = self
            .text
            .as_ref()
            .filter(|(held, _)| key.as_ref() == Some(held))
        else {
            return ScreenBuilder::new("oldnews-words")
                .top_bar(place.issue.paper().title)
                .activity("Getting the text", None)
                .build()
                .with_own_back(true);
        };
        let at = at.min(pages.len().saturating_sub(1));
        let mut screen = ScreenBuilder::new("oldnews-words")
            .top_bar(place.issue.paper().title)
            .reading(true)
            .page_turns("previous", "next")
            .page_position(count(at + 1), count(pages.len().max(1)));
        for paragraph in pages.get(at).into_iter().flatten() {
            screen = screen.text(paragraph);
        }
        screen.build().with_own_back(true)
    }

    fn papers_screen(&mut self, context: &Context, at: usize) -> Screen {
        // The years stand in a column down the left edge, which is how the
        // list is read: how long ago first, then where.
        let mut rows: Vec<(String, String, String, u16, &str)> = Vec::new();
        let year = |issue: &Issue| u16::try_from(issue.day.date().0).unwrap_or(0);
        if let Some(earlier) = &self.saved.earlier {
            rows.push((
                "earlier".to_owned(),
                earlier.issue.paper().title.to_owned(),
                format!("{}, page {}", earlier.issue.day.words(), earlier.page + 1),
                year(&earlier.issue),
                "Last read",
            ));
        }
        for (index, issue) in self.issues.iter().enumerate() {
            rows.push((
                format!("issue-{index}"),
                issue.paper().title.to_owned(),
                format!("{}, {}", issue.day.weekday(), issue.paper().place),
                year(issue),
                "",
            ));
        }
        let measured: Vec<(&str, &str, &str)> = rows
            .iter()
            .map(|(_, title, summary, _, value)| (title.as_str(), summary.as_str(), *value))
            .collect();
        let pages =
            context.paginate_ranked_rows_with_trailing(&measured, true, 1930, Position::AtTheFoot);
        let at = at.min(pages.len().saturating_sub(1));
        self.show = Show::Papers(at);
        let shown = pages.get(at).cloned().unwrap_or_default();
        ScreenBuilder::new("oldnews-papers")
            .top_bar(format!("Printed on {}", self.listed.words()))
            .rows_with_trailing(shown.into_iter().filter_map(|index| {
                let (name, title, summary, year, value) = rows.get(index)?;
                Some((
                    name.as_str(),
                    title.as_str(),
                    summary.as_str(),
                    RowLead::Number(*year),
                    *value,
                ))
            }))
            .page_turns("previous", "next")
            .page_position(count(at + 1), count(pages.len().max(1)))
            .action_bar([
                ("day-before", "Day before"),
                ("another-day", "Calendar"),
                ("day-after", "Day after"),
            ])
            .build()
            .with_own_back(true)
    }

    fn pages_screen(&mut self, at: usize) -> Screen {
        let (pages, open, title) = self.saved.place.as_ref().map_or((0, 0, NAME), |place| {
            (place.pages.len(), place.page, place.issue.paper().title)
        });
        let screens = pages.div_ceil(PAGES_SHOWN).max(1);
        let at = at.min(screens - 1);
        self.show = Show::Pages(at);
        let first = at * PAGES_SHOWN;
        let screen = ScreenBuilder::new("oldnews-pages")
            .top_bar(title)
            .section("Pages")
            .grid_with_selection(
                6,
                false,
                (first..pages.min(first + PAGES_SHOWN))
                    .map(|page| (format!("page-{page}"), (page + 1).to_string(), page == open)),
            );
        let screen = if screens > 1 {
            screen
                .page_turns("previous", "next")
                .page_position(count(at + 1), count(screens))
        } else {
            screen
        };
        screen.build().with_own_back(true)
    }

    fn months_screen(&self) -> Screen {
        let (issues, papers, first, last) = issues::extent();
        ScreenBuilder::new("oldnews-months")
            .top_bar("Choose a day")
            .grid_with_selection(
                3,
                false,
                MONTHS.iter().enumerate().map(|(index, month)| {
                    (
                        format!("month-{}", index + 1),
                        *month,
                        index + 1 == usize::from(self.listed.month),
                    )
                }),
            )
            .button("today", format!("Today, {}", self.todays().words()))
            .secondary(format!(
                "{} issues of {papers} papers, {first} to {last}, from the Library of Congress",
                grouped(issues)
            ))
            .build()
            .with_own_back(true)
    }

    fn days_screen(&self, month: u8) -> Screen {
        let month = month.clamp(1, 12);
        ScreenBuilder::new("oldnews-days")
            .top_bar(MONTHS[usize::from(month) - 1])
            .grid_with_selection(
                7,
                false,
                // A leap year, because the last day of February has papers.
                (1..=calendar::month_length(1904, month)).map(|day| {
                    (
                        format!("day-{day}"),
                        day.to_string(),
                        month == self.listed.month && day == self.listed.day,
                    )
                }),
            )
            .build()
            .with_own_back(true)
    }
}
