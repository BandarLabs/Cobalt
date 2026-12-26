//! The adult's screens. Everything here is behind the hold on the child's
//! page, except the first screen, which has nothing to lock.

use crate::day::{Activity, Book, Kept, Options, Pair};
use crate::symbols;
use kobo_sdk::keyboard::TextEntry;
use kobo_sdk::{
    action_id, Chrome, Context, Glyph, Position, RowLead, Screen, ScreenBuilder, Space,
    TilePicture, TileShape,
};

/// The part of a list that is on screen.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct Shown {
    pub entries: Vec<usize>,
    pub page: usize,
    pub pages: usize,
}

impl Shown {
    fn of(pages: &[Vec<usize>], page: usize) -> Self {
        let page = page.min(pages.len().saturating_sub(1));
        Self {
            entries: pages.get(page).cloned().unwrap_or_default(),
            page,
            pages: pages.len().max(1),
        }
    }

    fn turns(&self, screen: ScreenBuilder) -> ScreenBuilder {
        if self.pages < 2 {
            return screen;
        }
        screen
            .page_turns("page-back", "page-on")
            .page_position(self.page as u16 + 1, self.pages as u16)
    }
}

pub fn count(number: usize, one: &str, many: &str) -> String {
    if number == 1 {
        format!("1 {one}")
    } else {
        format!("{number} {many}")
    }
}

/// A row as it is measured and drawn: its action, title and second line.
pub type Line = (String, String, String);

fn page_lines(context: &Context, lines: &[Line], placed: &ScreenBuilder, page: usize) -> Shown {
    let words: Vec<(&str, &str)> = lines
        .iter()
        .map(|(_, title, fact)| (title.as_str(), fact.as_str()))
        .collect();
    let pages =
        context.paginate_rows_under(&words, true, Position::AtTheFoot, &placed.clone().build());
    Shown::of(&pages, page)
}

/// The rows of a page, each led by its picture.
fn pictured(
    lines: &[Line],
    shown: &Shown,
    pictures: &[Option<TilePicture>],
) -> Vec<(String, String, String, RowLead)> {
    shown
        .entries
        .iter()
        .enumerate()
        .filter_map(|(place, index)| {
            let (name, title, fact) = lines.get(*index)?.clone();
            let lead = match pictures.get(place).copied().flatten() {
                Some(picture) => RowLead::Picture(picture, Glyph::Photo),
                None => RowLead::Icon(Glyph::Photo),
            };
            Some((name, title, fact, lead))
        })
        .collect()
}

pub fn opening() -> Screen {
    ScreenBuilder::new("schedule-opening")
        .top_bar("Picture Schedule")
        .activity("Opening the schedule", None)
        .build()
}

pub fn unreadable() -> Screen {
    ScreenBuilder::new("schedule-unreadable")
        .top_bar("Picture Schedule")
        .splash(
            None,
            "The schedule could not be read",
            "The reader did not hand over what was saved. Nothing has been changed.",
        )
        .primary_button("try-again", "Try again")
        .build()
}

/// The child's page before there is a day to show.
pub fn no_day() -> Screen {
    ScreenBuilder::new("schedule-empty")
        .top_bar("Picture Schedule")
        .splash(
            None,
            "No day is set up",
            "Build a day from pictures, or start from one of the saved days.",
        )
        .primary_button("change-day", "Set up a day")
        .build()
}

fn day_lines(context: &Context, book: &Book) -> Vec<Line> {
    let day = &book.day;
    let pair = book.options.pair.words();
    day.activities
        .iter()
        .enumerate()
        .map(|(index, activity)| {
            let mut facts = Vec::new();
            if index < day.at {
                facts.push("Done");
            } else if index == day.at {
                facts.push(pair.0);
            } else if index == day.at + 1 {
                facts.push(pair.1);
            }
            if activity.change {
                facts.push("Marked as a change");
            }
            (
                format!("activity-{index}"),
                context.clamped_cover_row(&activity.words, 1, true),
                facts.join(" \u{b7} "),
            )
        })
        .collect()
}

fn day_head(book: &Book, notice: Option<&str>) -> ScreenBuilder {
    let day = &book.day;
    let fact = match notice {
        Some(notice) => notice.to_owned(),
        None => format!(
            "{} of {} done",
            day.at,
            count(day.activities.len(), "activity", "activities")
        ),
    };
    ScreenBuilder::new("schedule-day")
        .top_bar("The day")
        .top_bar_action("options", "Options")
        .owns_back(true)
        .secondary(fact)
}

/// Which activities of the day are on page `page` of its list.
pub fn day_shown(context: &Context, book: &Book, notice: Option<&str>, page: usize) -> Shown {
    page_lines(
        context,
        &day_lines(context, book),
        &day_head(book, notice),
        page,
    )
}

pub fn day(
    context: &Context,
    book: &Book,
    notice: Option<&str>,
    shown: &Shown,
    pictures: &[Option<TilePicture>],
) -> Screen {
    if book.day.activities.is_empty() {
        let screen = ScreenBuilder::new("schedule-day")
            .top_bar("The day")
            .top_bar_action("options", "Options")
            .owns_back(true);
        let screen = match notice {
            Some(notice) => screen.secondary(notice),
            None => screen,
        };
        return screen
            .splash(
                None,
                "Nothing in the day yet",
                "Add pictures in the order they happen, or use a saved day.",
            )
            .action_bar([("add", "Add"), ("kept", "Saved days")])
            .build();
    }
    let lines = day_lines(context, book);
    let screen = day_head(book, notice).rows(pictured(&lines, shown, pictures));
    shown
        .turns(screen)
        .action_bar([
            ("add", "Add"),
            ("start-again", "Start again"),
            ("kept", "Saved days"),
        ])
        .build()
}

/// One activity of the day, and everything that can be done with it.
pub fn activity(
    activity: &Activity,
    place: (usize, usize),
    is_now: bool,
    picture: Option<TilePicture>,
) -> Screen {
    let (index, of) = place;
    let mut screen = ScreenBuilder::new("schedule-activity")
        .top_bar(format!("{} of {of}", index + 1))
        .owns_back(true);
    if let Some(picture) = picture {
        screen = screen.unframed_picture(picture, 26);
    }
    screen = screen.heading(activity.words.as_str());
    if !is_now {
        screen = screen.primary_button("make-now", "Make this now");
    }
    screen
        .button("rename", "Change the words")
        .button("add-after", "Add one after this")
        .toggle(
            "is-change",
            "Mark as a change",
            "Shows the word Change beside it",
            activity.change,
        )
        .action_bar([
            ("earlier", "Earlier"),
            ("later", "Later"),
            ("remove", "Remove"),
        ])
        .build()
}

fn group_lines(photos: usize) -> Vec<Line> {
    let mut lines: Vec<Line> = symbols::groups()
        .enumerate()
        .map(|(index, name)| (format!("group-{index}"), name.to_owned(), String::new()))
        .collect();
    let fact = if photos == 0 {
        "None yet".to_owned()
    } else {
        count(photos, "photo", "photos")
    };
    lines.push(("photos".to_owned(), "Your photos".to_owned(), fact));
    lines
}

fn groups_head() -> ScreenBuilder {
    ScreenBuilder::new("schedule-groups")
        .top_bar("Add an activity")
        .owns_back(true)
}

pub fn groups_shown(context: &Context, photos: usize, page: usize) -> Shown {
    page_lines(context, &group_lines(photos), &groups_head(), page)
}

pub fn groups(photos: usize, shown: &Shown, pictures: &[Option<TilePicture>]) -> Screen {
    let screen = groups_head().rows(pictured(&group_lines(photos), shown, pictures));
    shown
        .turns(screen)
        .bottom_action("to-day", "See the day")
        .build()
}

fn tiles_head(title: &str, fact: &str) -> ScreenBuilder {
    ScreenBuilder::new("schedule-pictures")
        .top_bar(title.to_owned())
        .owns_back(true)
        .secondary(fact)
}

/// Which of the pictures with these words are on page `page`.
///
/// The usual grid keeps its pictures as tall as they are wide and leaves the
/// rest of the page white. A grid given one row more draws them a little
/// smaller, which is worth it when there are two hundred to look through, so
/// that is tried first and kept while they stay close to square.
pub fn tiles_shown(
    context: &Context,
    words: &[String],
    head: (&str, &str),
    foot: (&str, &str),
    page: usize,
) -> Shown {
    let placed = tiles_head(head.0, head.1).build();
    let pages = context.paginate_tiles_under(words.len(), TileShape::Square, true, &placed);
    if pages.len() < 2 {
        return Shown::of(&pages, page);
    }
    let metrics = context.metrics();
    let all: Vec<usize> = (0..words.len()).collect();
    let more: Vec<Vec<usize>> = all
        .chunks(pages[0].len() + metrics.grid_columns(TileShape::Square))
        .map(<[usize]>::to_vec)
        .collect();
    let first = Shown {
        entries: more[0].clone(),
        page: 0,
        pages: 2,
    };
    let trial = first
        .entries
        .iter()
        .map(|index| (format!("tile-{index}"), words[*index].clone(), None))
        .collect();
    let screen = tiles(head, trial, &first, foot, None);
    let measured = screen.diagnostics(&metrics, &Chrome::measuring(true));
    let near_square = measured
        .layout
        .rect_of_action(action_id("tile-0"))
        .is_some_and(|tile| tile.height * 10 >= tile.width * 9);
    if near_square && measured.issues.is_empty() {
        Shown::of(&more, page)
    } else {
        Shown::of(&pages, page)
    }
}

/// A grid of pictures to choose from. Each is its action, its words and the
/// picture itself.
pub fn tiles(
    (title, fact): (&str, &str),
    tiles: Vec<(String, String, Option<TilePicture>)>,
    shown: &Shown,
    foot: (&str, &str),
    asking: Option<&Question>,
) -> Screen {
    let screen = tiles_head(title, fact).picture_tiles(
        TileShape::Square,
        tiles
            .into_iter()
            .map(|(name, words, picture)| (name, words, Glyph::Photo, picture)),
    );
    let screen = shown.turns(screen).bottom_action(foot.0, foot.1);
    asked(screen, asking).build()
}

pub fn no_photos(notice: Option<&str>) -> Screen {
    let mut screen = ScreenBuilder::new("schedule-photos")
        .top_bar("Your photos")
        .owns_back(true);
    if let Some(notice) = notice {
        screen = screen.secondary(notice);
    }
    screen
        .splash(
            None,
            "No photos yet",
            "Send a JPEG or PNG picture from your computer, then open Picture Schedule again. The name of the file becomes the words under it.",
        )
        .command("kobo send FILE --to pictureschedule")
        .bottom_action("to-day", "See the day")
        .build()
}

fn kept_lines(context: &Context, kept: &[Kept]) -> Vec<Line> {
    kept.iter()
        .enumerate()
        .map(|(index, day)| {
            (
                format!("kept-{index}"),
                context.clamped_cover_row(&day.name, 1, true),
                count(day.activities.len(), "activity", "activities"),
            )
        })
        .collect()
}

fn kept_head(notice: Option<&str>) -> ScreenBuilder {
    let screen = ScreenBuilder::new("schedule-kept")
        .top_bar("Saved days")
        .owns_back(true);
    match notice {
        Some(notice) => screen.secondary(notice),
        None => screen,
    }
}

pub fn kept_shown(context: &Context, kept: &[Kept], notice: Option<&str>, page: usize) -> Shown {
    page_lines(
        context,
        &kept_lines(context, kept),
        &kept_head(notice),
        page,
    )
}

pub fn kept(
    context: &Context,
    book: &Book,
    notice: Option<&str>,
    shown: &Shown,
    pictures: &[Option<TilePicture>],
) -> Screen {
    let lines = kept_lines(context, &book.kept);
    let screen = kept_head(notice);
    let screen = if lines.is_empty() {
        screen.splash(
            None,
            "No saved days",
            "Build a day, then save it here to use it again.",
        )
    } else {
        shown.turns(screen.rows(pictured(&lines, shown, pictures)))
    };
    if book.day.activities.is_empty() {
        screen.build()
    } else {
        screen.bottom_action("keep", "Save this day").build()
    }
}

/// A saved day: what is in it, and using or removing it.
pub fn kept_day(kept: &Kept, asking: Option<&Question>) -> Screen {
    let words: Vec<&str> = kept
        .activities
        .iter()
        .map(|activity| activity.words.as_str())
        .collect();
    let screen = ScreenBuilder::new("schedule-kept-day")
        .top_bar("Saved day")
        .owns_back(true)
        .heading(kept.name.as_str())
        .text(shortened(&words))
        .spacer(Space::Small)
        .primary_button("use-day", "Use this day")
        .button("remove-day", "Remove it");
    asked(screen, asking).build()
}

/// The activities in a line, cut after the first dozen: enough to tell one
/// day from another, and never more than the page holds.
fn shortened(words: &[&str]) -> String {
    const MOST: usize = 12;
    let line = words
        .iter()
        .take(MOST)
        .copied()
        .collect::<Vec<_>>()
        .join(", ");
    match words.len().saturating_sub(MOST) {
        0 => line,
        more => format!("{line} and {more} more"),
    }
}

/// Something asked before it is done, because it cannot be undone.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Question {
    /// Using a saved day over one that is not saved.
    UseDay,
    RemoveDay,
    /// Removing a photo that this many activities show.
    RemovePhoto {
        index: usize,
        uses: usize,
    },
}

fn asked(screen: ScreenBuilder, question: Option<&Question>) -> ScreenBuilder {
    let (title, text, verb) = match question {
        None => return screen,
        Some(Question::UseDay) => (
            "Replace the day?",
            "The day you have now is not saved, and will be gone.".to_owned(),
            "Replace",
        ),
        Some(Question::RemoveDay) => (
            "Remove this saved day?",
            "The day on the first page stays as it is.".to_owned(),
            "Remove",
        ),
        Some(Question::RemovePhoto { uses: 0, .. }) => (
            "Remove this photo?",
            "No activity uses it.".to_owned(),
            "Remove",
        ),
        Some(Question::RemovePhoto { uses, .. }) => (
            "Remove this photo?",
            format!(
                "It is used by {}. The words stay, with a question mark for the picture.",
                count(*uses, "activity", "activities")
            ),
            "Remove",
        ),
    };
    screen.confirm_loss(title, text, ("yes", verb), ("no", "Cancel"))
}

pub fn naming(entry: &TextEntry) -> Screen {
    ScreenBuilder::new("schedule-naming")
        .top_bar("Save this day")
        .owns_back(true)
        .text_entry_with_hint(
            entry,
            "Name of the day",
            "The name of a saved day replaces that day.",
            "Save",
        )
        .build()
}

pub fn renaming(entry: &TextEntry) -> Screen {
    ScreenBuilder::new("schedule-renaming")
        .top_bar("Change the words")
        .owns_back(true)
        .text_entry_with_hint(
            entry,
            "Words under the picture",
            "One or two words are easiest to recognise.",
            "Save",
        )
        .build()
}

pub fn options(options: Options) -> Screen {
    ScreenBuilder::new("schedule-options")
        .top_bar("Options")
        .owns_back(true)
        .section("Words over the pictures")
        .segmented(
            usize::from(options.pair == Pair::FirstThen),
            [("now-next", "Now, Next"), ("first-then", "First, Then")],
        )
        .toggle(
            "show-next",
            "Show what comes next",
            "Off shows one picture at a time",
            options.next,
        )
        .toggle(
            "reminder",
            "Show how to change the day",
            "The line at the foot of the first page",
            options.reminder,
        )
        .toggle(
            "each-morning",
            "Start again each morning",
            "From 4:00, at the first activity",
            options.each_morning,
        )
        .button("sources", "About the pictures")
        .build()
}

pub fn sources() -> Screen {
    ScreenBuilder::new("schedule-sources")
        .top_bar("About the pictures")
        .owns_back(true)
        .text("The symbols are Mulberry Symbols, copyright 2018 to 2026 Steve Lee, used under the Creative Commons Attribution-ShareAlike 4.0 licence.")
        .text("They were cut to size and turned to grey for this app. The grey copies are under the same licence.")
        .facts([
            ("Set", "mulberrysymbols.org"),
            ("Licence", "creativecommons.org/licenses/by-sa/4.0"),
        ])
        .build()
}
