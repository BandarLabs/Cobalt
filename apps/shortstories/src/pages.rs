//! What goes on the drawn pages: the words of each and where its parts lead.

use crate::nights::{spoken, tonight};
use crate::prints::{self, Front, Lengths};
use crate::sheet::{Cell, Entry, Item, Place as Target, Printed, Type};
use crate::shelves::{authors, Shelf, ANY_LENGTH, EVERY_KIND};
use crate::stories::{self, Story, KINDS, PARAGRAPH};
use crate::{place_in, views, App, Place};
use kobo_sdk::prelude::*;
use kobo_sdk::{DisplayMetrics, Glyph, PictureLink, TilePicture};
use std::collections::BTreeSet;

/// How a story starts, a paragraph to a line and without the signs that mark
/// slanted type.
pub(crate) fn start_of(story: &Story) -> String {
    story
        .start
        .replace(PARAGRAPH, "\n")
        .replace(['_', '\t'], "")
}

/// A count of stories, in words.
pub(crate) fn many_stories(count: usize) -> String {
    match count {
        1 => "1 story".to_owned(),
        _ => format!("{} stories", grouped(count)),
    }
}

/// A number with a comma where people look for one.
pub(crate) fn grouped(count: usize) -> String {
    if count < 1_000 {
        count.to_string()
    } else {
        format!("{},{:03}", count / 1_000, count % 1_000)
    }
}

/// The panel less the bar above a page that has one.
pub(crate) fn under_the_bar(metrics: &DisplayMetrics) -> DisplayMetrics {
    DisplayMetrics {
        height: metrics.height - metrics.top_bar_height() - metrics.tenth_mm(52),
        ..*metrics
    }
}

/// The lengths to choose between: all four, and "any" before them on a page
/// that one of them has been chosen for.
fn cells(any: bool) -> Vec<Cell> {
    let cell = |band: usize, figure, unit| Cell {
        action: format!("{}{band}", views::BAND),
        figure,
        unit,
    };
    let mut cells = vec![
        cell(0, "10", "minutes"),
        cell(1, "20", "minutes"),
        cell(2, "40", "minutes"),
        cell(3, "An hour", ""),
    ];
    if any {
        cells.insert(0, cell(ANY_LENGTH, "Any", "length"));
        for cell in &mut cells {
            if cell.unit == "minutes" {
                cell.unit = "min";
            }
            if cell.figure == "An hour" {
                (cell.figure, cell.unit) = ("60", "min");
            }
        }
    }
    cells
}

/// Where the cell of a length stands in the strip that has "any" in it.
fn cell_of(band: usize) -> usize {
    if band == ANY_LENGTH {
        0
    } else {
        band + 1
    }
}

impl App {
    /// The page for where the owner is, or nothing where an ordinary screen
    /// does it better, because something has to be said first.
    pub(crate) fn printed(&self, metrics: &DisplayMetrics) -> Option<Printed> {
        let quiet = self.awaited.is_empty()
            && !self.asking
            && !self.typing.is_open()
            && self.notice.is_none()
            && self.unsaved.is_none()
            && !self.progress.failed;
        if !quiet {
            return None;
        }
        let mut face = self.face.borrow_mut();
        if face.is_none() {
            *face = Type::new().ok();
        }
        let face = face.as_mut()?;
        match self.here() {
            Place::Front => self.front_page(face, metrics),
            Place::Kinds(band) => Some(self.kinds_page(face, &under_the_bar(metrics), band)),
            Place::Shelf(group) => self.shelf_page(face, &under_the_bar(metrics), group),
            Place::Authors => Some(self.authors_page(face, &under_the_bar(metrics))),
            Place::About => self.about_page(face, &under_the_bar(metrics)),
            _ => None,
        }
    }

    /// The screen a drawn page is shown on.
    pub(crate) fn printed_screen(&self, picture: TilePicture, places: &[Target]) -> Screen {
        let links = places
            .iter()
            .map(|place| PictureLink {
                action: action_id(&place.action),
                x: place.x,
                y: place.y,
                width: place.width,
                height: place.height,
            })
            .collect();
        let is_front = self.here() == Place::Front;
        let mut screen = ScreenBuilder::new("stories")
            .full_bleed_picture(picture, 1_000)
            .picture_links(links)
            .top_bar(self.name_of_page())
            .owns_back(self.trail.len() > 1);
        if is_front || self.here() == Place::Shelf(Shelf::Found) {
            screen = screen.top_bar_glyph(views::FIND, "Find a story", Glyph::Search);
        } else if matches!(self.here(), Place::Shelf(_)) && !self.not_kept().is_empty() {
            screen =
                screen.top_bar_glyph(views::KEEP_SHELF, "Fetch these stories", Glyph::Download);
        }
        let (_, pages) = self.listed.get();
        if pages > 1 {
            screen = screen.page_turns(views::EARLIER, views::LATER);
        }
        screen
            .build()
            .with_reading(true)
            .with_auto_hidden_top_bar(is_front)
    }

    /// What stands in the bar above a page.
    pub(crate) fn name_of_page(&self) -> String {
        match self.here() {
            Place::Kinds(_) => "Kinds of story".to_owned(),
            Place::Shelf(Shelf::Found) => self.wanted.clone(),
            Place::Shelf(group) => group.name().to_owned(),
            Place::Authors => "By author".to_owned(),
            Place::About => "About".to_owned(),
            _ => "Short Stories".to_owned(),
        }
    }

    /// The page of a list to show, of as many as it makes.
    fn turned_to(&self, count: usize, each: usize) -> (usize, usize) {
        let pages = count.div_ceil(each.max(1)).max(1);
        let page = self
            .turned
            .get(&self.here())
            .copied()
            .unwrap_or(0)
            .min(pages - 1);
        self.listed.set((page, pages));
        (page, pages)
    }

    /// The ways to the stories, as they stand at the foot of the front.
    pub(crate) fn ways_in(&self) -> Vec<Entry> {
        let here = self.saved.kept.len();
        let aloud = KINDS.len() - 1;
        vec![
            Entry::new(views::KINDS, "Kinds of story", KINDS.len().to_string()),
            Entry::new(views::AUTHORS, "By author", authors().len().to_string()),
            Entry::new(
                views::shelf_action(Shelf::Kind(aloud, ANY_LENGTH)),
                KINDS[aloud].1,
                Shelf::Kind(aloud, ANY_LENGTH).stories().len().to_string(),
            ),
            Entry::new(views::FIND, "Find a story", ""),
            Entry::new(
                views::shelf_action(Shelf::Here),
                Shelf::Here.name(),
                if here == 0 {
                    "None yet".to_owned()
                } else {
                    grouped(here)
                },
            ),
            Entry::new(views::ABOUT, "Where they come from", ""),
        ]
    }

    fn front_page(&self, face: &mut Type, metrics: &DisplayMetrics) -> Option<Printed> {
        let today = (self.today)();
        let story = tonight(today)?;
        let date = today.map_or_else(String::new, spoken);
        self.listed.set((0, 1));
        Some(prints::front(
            face,
            metrics,
            &Front {
                facts: (&date, &many_stories(stories::all().len())),
                story,
                action: &format!("{}{}", views::STORY, story.key),
                opening: &start_of(story),
                lengths: &cells(false),
                index: &self.ways_in(),
            },
        ))
    }

    /// The kinds that have stories of a length, and the way to all of them.
    pub(crate) fn kinds(band: usize) -> Vec<Entry> {
        // A story of several kinds is named under the first of them only, so
        // that the page does not say the same few titles over and over.
        let mut named = BTreeSet::new();
        (0..=EVERY_KIND)
            .map(|kind| {
                let group = Shelf::Kind(kind, band);
                let stories = group.stories();
                Entry::new(
                    views::shelf_action(group),
                    group.name(),
                    grouped(stories.len()),
                )
                .such_as(some_of(&stories, &mut named))
            })
            .collect()
    }

    fn kinds_page(&self, face: &mut Type, metrics: &DisplayMetrics, band: usize) -> Printed {
        self.listed.set((0, 1));
        let mut entries = Self::kinds(band);
        entries.push(
            Entry::new(views::AUTHORS, "By author", authors().len().to_string())
                .such_as("Everybody on the list, by last name"),
        );
        prints::kinds(
            face,
            metrics,
            &Lengths {
                cells: &cells(true),
                chosen: cell_of(band),
            },
            &entries,
        )
    }

    fn shelf_page(
        &self,
        face: &mut Type,
        metrics: &DisplayMetrics,
        group: Shelf,
    ) -> Option<Printed> {
        let stories = self.on_shelf_named(group);
        if stories.is_empty() {
            return None;
        }
        let strip = cells(true);
        let lengths = match group {
            Shelf::Kind(_, band) => Some(Lengths {
                cells: &strip,
                chosen: cell_of(band),
            }),
            _ => None,
        };
        let each = prints::shelf_holds(face, metrics, lengths.as_ref());
        let (page, pages) = self.turned_to(stories.len(), each);
        let shown: Vec<&'static Story> = stories.into_iter().skip(page * each).take(each).collect();
        let items: Vec<Item> = shown
            .iter()
            .map(|story| Item {
                action: format!("{}{}", views::STORY, story.key),
                title: story.title.to_owned(),
                by: self.standing(story, story.by()),
                note: format!("{} min", story.minutes()),
                opening: start_of(story).replace('\n', " "),
            })
            .collect();
        *self.on_show.borrow_mut() = shown;
        Some(prints::shelf(
            face,
            metrics,
            lengths.as_ref(),
            &items,
            (page, pages),
            each,
        ))
    }

    /// Who wrote a story, and how far the owner is in it.
    pub(crate) fn standing(&self, story: &Story, by: String) -> String {
        if self.is_begun(story) {
            format!("{by}. Left part way")
        } else if self.saved.read.contains(story.key) {
            format!("{by}. Read")
        } else if self.saved.kept.contains(story.key) {
            format!("{by}. On this reader")
        } else {
            by
        }
    }

    pub(crate) fn is_begun(&self, story: &Story) -> bool {
        let place = self.progress.memory(&place_in(story));
        place.at > 0 || place.within > 0
    }

    /// What there is to say about where the texts come from.
    pub(crate) fn about() -> [&'static str; 3] {
        [
            "Every story is fetched from Project Gutenberg, which has given away books since \
             1971. It is fetched once and then read without a network.",
            "They are in the public domain in the United States: nobody holds the rights there \
             any more, so they can be read and copied freely. Other countries count the years \
             differently. Where you live, check the law before you fetch one.",
            "Each was measured in the file it comes from, and nothing is shortened. A story first \
             told in another language names who put it into English.",
        ]
    }

    fn about_page(&self, face: &mut Type, metrics: &DisplayMetrics) -> Option<Printed> {
        self.listed.set((0, 1));
        let files: BTreeSet<u32> = stories::all().iter().map(|story| story.file).collect();
        let counts = [
            Entry::new("", "Stories", grouped(stories::all().len())),
            Entry::new("", "Authors", authors().len().to_string()),
            Entry::new("", "Books they come from", files.len().to_string()),
        ];
        let title = "Where they come from";
        prints::colophon(face, metrics, title, &Self::about().join("\n"), &counts)
    }

    pub(crate) fn authors_index() -> Vec<Entry> {
        authors()
            .iter()
            .enumerate()
            .map(|(at, author)| {
                Entry::new(
                    views::shelf_action(Shelf::Author(at)),
                    author.listed.clone(),
                    author.count.to_string(),
                )
            })
            .collect()
    }

    fn authors_page(&self, face: &mut Type, metrics: &DisplayMetrics) -> Printed {
        let each = prints::index_holds(metrics);
        let entries = Self::authors_index();
        let (page, pages) = self.turned_to(entries.len(), each);
        let shown: Vec<Entry> = entries.into_iter().skip(page * each).take(each).collect();
        prints::index(face, metrics, &shown, (page, pages))
    }
}

/// The titles of the first few stories on a shelf that have not been named
/// yet, for the page that leads to it.
fn some_of(stories: &[&'static Story], named: &mut BTreeSet<&'static str>) -> String {
    const FEW: usize = 4;
    let titles: Vec<&str> = stories
        .iter()
        .filter(|story| named.insert(story.key))
        .take(FEW)
        .map(|story| story.title)
        .collect();
    titles.join(", ")
}

#[cfg(test)]
mod tests {
    use super::{grouped, start_of};
    use crate::stories;

    #[test]
    fn nothing_that_marks_the_type_is_left_in_an_opening() {
        for story in stories::all() {
            let start = start_of(story);
            assert!(!start.contains(['_', '\u{1}', '\t']), "{}", story.key);
            assert!(start.split_whitespace().count() >= 20, "{}", story.key);
        }
    }

    #[test]
    fn a_thousand_has_a_comma_in_it() {
        assert_eq!(grouped(999), "999");
        assert_eq!(grouped(1_361), "1,361");
        assert_eq!(grouped(2_004), "2,004");
    }
}
