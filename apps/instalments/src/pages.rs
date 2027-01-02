//! What goes on the drawn pages: the words of each and where its parts lead.

use crate::course::{Course, Part, Standing, Turn};
use crate::days::spoken;
use crate::novels::{Novel, KINDS};
use crate::prints::{self, Daily, Front, Plate};
use crate::sheet::{Entry, Item, Printed, Type};
use crate::shelves::{authors, this_week, Shelf, SPANS};
use crate::{novels, place_in, views, App, Place};
use kobo_classics::page::blocks;
use kobo_sdk::prelude::*;
use kobo_sdk::{DisplayMetrics, Glyph, PictureLink, TilePicture};

/// How a part opens, a paragraph to a line, without its heading. The last
/// line is left out when it was cut in the middle.
pub(crate) fn opening_of(kept: &str) -> String {
    let whole = kept.rfind('\n').map_or(kept, |end| &kept[..=end]);
    let kept = if whole.contains(' ') { whole } else { kept };
    let mut out = String::new();
    for block in blocks(kept).filter(|block| block.kind.is_prose()) {
        if !out.is_empty() {
            out.push('\n');
        }
        out.push_str(&block.text.replace('_', "").replace('\t', " "));
    }
    out
}

/// How many novels the catalogue has, in round hundreds. A test holds it to
/// the catalogue itself, which is not opened only to be counted.
pub(crate) const ALL_NOVELS: &str = "17,700";

/// How many novels a shelf has, in words.
pub(crate) fn many_novels(count: usize) -> String {
    match count {
        0 => "None yet".to_owned(),
        1 => "1 novel".to_owned(),
        _ => format!("{count} novels"),
    }
}

/// The panel less the bar above a page that has one.
pub(crate) fn under_the_bar(metrics: &DisplayMetrics) -> DisplayMetrics {
    DisplayMetrics {
        height: metrics.height - metrics.top_bar_height() - metrics.tenth_mm(52),
        ..*metrics
    }
}

impl App {
    /// The page for where the owner is, or nothing where an ordinary screen
    /// does it better: something has to be said first, or the words are in a
    /// script the face of these pages does not have.
    pub(crate) fn printed(&self, metrics: &DisplayMetrics) -> Option<Printed> {
        let quiet = self.awaited.is_empty()
            && self.asking.is_none()
            && !self.typing.is_open()
            && self.notice.is_none()
            && self.note.is_none()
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
            Place::Novels => self.front_page(face, metrics),
            Place::Shelf(group) => self.shelf_page(face, &under_the_bar(metrics), group),
            Place::Spans => Some(self.spans_page(face, &under_the_bar(metrics))),
            Place::Authors => Some(self.authors_page(face, &under_the_bar(metrics))),
            Place::Novel(id) => self.novel_page(face, &under_the_bar(metrics), id),
            Place::About => self.about_page(face, &under_the_bar(metrics)),
            Place::Today => self.today_page(face, metrics),
            _ => None,
        }
    }

    /// The screen a drawn page is shown on.
    pub(crate) fn printed_screen(
        &self,
        picture: TilePicture,
        places: &[crate::sheet::Place],
    ) -> Screen {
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
        let (name, title, whole) = match self.here() {
            Place::Novels => ("novels", "Instalments".to_owned(), true),
            Place::Today => ("today", "Instalments".to_owned(), true),
            Place::Shelf(Shelf::Found) => ("shelf", self.wanted.clone(), false),
            Place::Shelf(group) => ("shelf", group.name(), false),
            Place::Spans => ("spans", "By length".to_owned(), false),
            Place::Authors => ("authors", "By author".to_owned(), false),
            Place::About => ("about", "About".to_owned(), false),
            _ => ("novel", "Novel".to_owned(), false),
        };
        let mut screen = ScreenBuilder::new(name)
            .full_bleed_picture(picture, 1_000)
            .picture_links(links)
            .top_bar(title)
            .owns_back(self.trail.len() > 1);
        if let Place::Novel(id) = self.here() {
            if self.is_here(id) {
                screen =
                    screen.top_bar_glyph(views::REMOVE, "Remove from this reader", Glyph::Trash);
            }
        }
        if matches!(self.here(), Place::Novels | Place::Shelf(Shelf::Found)) {
            screen = screen.top_bar_glyph(views::FIND, "Find a novel", Glyph::Search);
        }
        let (_, pages) = self.listed.get();
        if pages > 1 && !whole && !matches!(self.here(), Place::Novel(_)) {
            screen = screen.page_turns(views::EARLIER, views::LATER);
        }
        screen
            .build()
            .with_reading(true)
            .with_auto_hidden_top_bar(whole)
    }

    /// Whether the text of a novel is on the reader.
    pub(crate) fn is_here(&self, id: u32) -> bool {
        self.saved.course(id).is_some() || self.saved.book(id).is_some()
    }

    /// The page of a list to show, of as many as it makes, and what is on it.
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

    // ---- Choosing a novel ----------------------------------------------

    /// The ways into the novels, as they stand on the front.
    pub(crate) fn ways_in(&self) -> Vec<Entry> {
        let minutes = self.draft.0;
        let way = |group: Shelf| {
            Entry::new(
                views::shelf_action(group),
                group.name(),
                group.novels(minutes).len().to_string(),
            )
        };
        let mut ways: Vec<Entry> = KINDS
            .iter()
            .map(|(kind, _)| way(Shelf::Kind(*kind)))
            .collect();
        ways.push(Entry::new(views::SPANS, "By length", ""));
        ways.push(Entry::new(
            views::AUTHORS,
            "By author",
            authors().len().to_string(),
        ));
        ways.push(way(Shelf::Serials));
        ways.push(Entry::new(views::FIND, "Find any novel", ALL_NOVELS));
        let here = self.on_shelf_named(Shelf::Here).len();
        ways.push(Entry::new(
            views::shelf_action(Shelf::Here),
            Shelf::Here.name(),
            if here == 0 {
                "None yet".to_owned()
            } else {
                here.to_string()
            },
        ));
        ways.push(Entry::new(views::ABOUT, "Where they come from", ""));
        ways
    }

    fn front_page(&self, face: &mut Type, metrics: &DisplayMetrics) -> Option<Printed> {
        let today = (self.today)();
        let novel = this_week(today)?;
        let date = today.map_or_else(String::new, |day| spoken(day, None));
        let chosen = format!("{} chosen novels", novels::all().len());
        let page = Front {
            facts: (&date, &chosen),
            novel,
            action: &format!("{}{}", views::NOVEL, novel.id),
            kicker: "The novel of the week",
            length: &format!("{} minutes a day, {}", self.draft.0, self.days_of(novel)),
            index: &self.ways_in(),
        };
        self.listed.set((0, 1));
        Some(prints::front(face, metrics, &page))
    }

    /// How many days a novel takes at the length that was chosen last.
    pub(crate) fn days_of(&self, novel: &Novel) -> String {
        let days = novel.parts_at(self.draft.0);
        let about = if novel.counted { "" } else { "about " };
        if days == 1 {
            format!("{about}1 day")
        } else {
            format!("{about}{days} days")
        }
    }

    fn shelf_page(
        &self,
        face: &mut Type,
        metrics: &DisplayMetrics,
        group: Shelf,
    ) -> Option<Printed> {
        let novels = self.on_shelf_named(group);
        if novels.is_empty()
            || !novels
                .iter()
                .take(40)
                .all(|novel| face.can_set(&novel.title))
        {
            return None;
        }
        // Most of what a search finds has nothing to quote.
        let openings = group != Shelf::Found;
        let each = prints::shelf_holds(metrics, openings);
        let (page, pages) = self.turned_to(novels.len(), each);
        let items: Vec<Item> = novels
            .iter()
            .skip(page * each)
            .take(each)
            .map(|novel| Item {
                action: format!("{}{}", views::NOVEL, novel.id),
                title: novel.title.clone(),
                by: if group == Shelf::Serials {
                    format!("{}. {}", novel.author, novel.printed)
                } else {
                    novel.by()
                },
                note: self.standing_of(novel),
                opening: if openings {
                    novel.opening.clone()
                } else {
                    String::new()
                },
            })
            .collect();
        Some(prints::shelf(face, metrics, &items, (page, pages), each))
    }

    /// Where the owner is in a novel, or how many days it takes.
    pub(crate) fn standing_of(&self, novel: &Novel) -> String {
        match self.saved.course(novel.id) {
            Some(course) if course.finished => "Read".to_owned(),
            Some(course) if !course.past.is_empty() => format!("Part {}", course.past.len() + 1),
            _ => self.days_of(novel),
        }
    }

    pub(crate) fn spans(&self) -> Vec<Entry> {
        (0..SPANS.len())
            .map(|at| {
                let group = Shelf::Span(at);
                let novels = group.novels(self.draft.0);
                let few: Vec<&str> = novels
                    .iter()
                    .take(9)
                    .map(|novel| novel.title.as_str())
                    .collect();
                Entry::new(
                    views::shelf_action(group),
                    group.name(),
                    many_novels(novels.len()),
                )
                .such_as(few.join(", "))
            })
            .collect()
    }

    fn spans_page(&self, face: &mut Type, metrics: &DisplayMetrics) -> Printed {
        self.listed.set((0, 1));
        prints::lengths(face, metrics, &self.spans())
    }

    fn authors_page(&self, face: &mut Type, metrics: &DisplayMetrics) -> Printed {
        let columns = 2;
        let each = prints::index_holds(metrics, columns);
        let (page, pages) = self.turned_to(authors().len(), each);
        let entries: Vec<Entry> = authors()
            .iter()
            .enumerate()
            .skip(page * each)
            .take(each)
            .map(|(at, author)| {
                Entry::new(
                    views::shelf_action(Shelf::Author(at)),
                    author.listed.clone(),
                    author.count.to_string(),
                )
            })
            .collect();
        prints::index(face, metrics, &entries, columns, (page, pages))
    }

    /// What there is to say about where the texts come from.
    pub(crate) fn about() -> [String; 5] {
        [
            "Every novel is fetched from Project Gutenberg, which has given away books since \
             1971. It is fetched once and then read without a network."
                .to_owned(),
            "They are in the public domain in the United States: nobody holds the rights there \
             any more, so they can be read and copied freely. Other countries count the years \
             differently. Where you live, check the law before you fetch one."
                .to_owned(),
            "Books that Project Gutenberg gives out with the permission of an owner are left out."
                .to_owned(),
            "The parts are divided by us, by length. Where a novel first came out in parts was \
             found in Wikipedia and in At the Circulating Library, a database by Troy J. Bassett \
             that may be used under the licence CC BY 4.0."
                .to_owned(),
            format!(
                "Send an EPUB or a text file from a computer, and it is cut into parts the same \
                 way: {}",
                views::SEND
            ),
        ]
    }

    fn about_page(&self, face: &mut Type, metrics: &DisplayMetrics) -> Option<Printed> {
        self.listed.set((0, 1));
        let counts = [
            Entry::new("", "Chosen novels", novels::all().len().to_string()),
            Entry::new("", "Novels that can be found", ALL_NOVELS),
        ];
        let title = "Where they come from";
        prints::colophon(face, metrics, title, &Self::about().join("\n"), &counts)
    }

    fn novel_page(&self, face: &mut Type, metrics: &DisplayMetrics, id: u32) -> Option<Printed> {
        let novel = self.novel(id)?;
        if !face.can_set(&novel.title) || !face.can_set(&novel.opening) {
            return None;
        }
        let course = self.saved.course(id);
        let mut facts = Vec::new();
        if !novel.printed.is_empty() {
            facts.push(format!("First printed in parts: {}", novel.printed));
        }
        facts.push(Self::length_of(novel));
        // Whatever parts it once came out in, these are not they.
        let outlook = self.outlook(novel);
        facts.push(if course.is_none() {
            format!("Divided by us into {outlook}")
        } else {
            outlook
        });
        let schedule = Entry::new(views::SCHEDULE, "Schedule", self.schedule_words(id));
        let finished = course.is_some_and(|course| course.finished);
        let begun = course.map_or(0, |course| course.past.len());
        let (action, words) = if finished {
            (views::AGAIN, "Read it again".to_owned())
        } else if begun > 0 {
            (views::START, format!("Go on with part {}", begun + 1))
        } else {
            (views::START, "Start reading".to_owned())
        };
        let note = if self.is_here(id) {
            "On this reader".to_owned()
        } else {
            format!("{} to fetch", novel.size())
        };
        self.listed.set((0, 1));
        Some(prints::plate(
            face,
            metrics,
            &Plate {
                novel,
                facts: &facts,
                index: &[schedule],
                band: (action, &words, &note),
            },
        ))
    }

    // ---- Today ---------------------------------------------------------

    fn today_page(&self, face: &mut Type, metrics: &DisplayMetrics) -> Option<Printed> {
        let (novel, course) = (self.current_novel()?, self.current()?);
        if self.missing == Some(novel.id) || course.finished {
            return None;
        }
        let parts = self.parts()?;
        let part = parts
            .iter()
            .find(|part| matches!(part.turn, Turn::Next(_)))?;
        let (_, _, opening) = self.lead.as_ref()?;
        if !face.can_set(&novel.title) || !face.can_set(opening) {
            return None;
        }
        let today = (self.today)();
        let read_today = course.standing(today) == Standing::ReadToday;
        let begun = self.is_begun(novel.id, part);
        let (action, words) = match (begun, read_today) {
            (true, _) => (views::READ, "Go on reading"),
            (false, true) => (views::READ, "Read it now"),
            (false, false) => (views::READ, "Read"),
        };
        let date = match part.turn {
            Turn::Next(Some(day)) => spoken(day, None),
            _ => String::new(),
        };
        let mut index = vec![
            Entry::new(views::PARTS, "Parts", parts.len().to_string()),
            Entry::new(
                views::SCHEDULE,
                "Schedule",
                format!("{} min", course.minutes),
            ),
            Entry::new(views::NOVELS, "Novels", ""),
        ];
        if begun {
            index.insert(2, Entry::new(views::MARK_READ, "Mark as read", ""));
        }
        self.listed.set((0, 1));
        Some(prints::daily(
            face,
            metrics,
            &Daily {
                date: &date,
                number: &format!("Part {} of {}", part.number, parts.len()),
                title: &novel.title,
                author: &novel.by(),
                chapter: &part.starts_in(),
                opening,
                band: (action, words, &format!("{} minutes", part.minutes())),
                next: &Self::comes_next(course, part, &parts, today),
                index: &index,
            },
        ))
    }

    /// Whether some of a part has been read already.
    pub(crate) fn is_begun(&self, id: u32, part: &Part) -> bool {
        let place = self.progress.memory(&place_in(id, part.from));
        place.at > 0 || place.within > 0
    }

    /// The line under today's part: what was read today, or what is next.
    fn comes_next(course: &Course, part: &Part, parts: &[Part], today: Option<i64>) -> String {
        if course.standing(today) == Standing::ReadToday {
            return format!("Part {} was read today.", part.number - 1);
        }
        let Some(next) = parts.get(part.number) else {
            return "This is the last part.".to_owned();
        };
        // A day that has already gone by would only be wrong.
        match (next.turn, today) {
            (Turn::Later(Some(day)), Some(now)) if day > now => {
                format!("Next, part {} on {}.", next.number, spoken(day, today))
            }
            _ => format!("Next, part {}.", next.number),
        }
    }
}
