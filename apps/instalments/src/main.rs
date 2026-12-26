//! Instalments: a classic novel read in dated parts.
//!
//! Many of these novels first came out a part at a time, and were written to
//! be read that way. One is chosen, it is fetched once from Project Gutenberg
//! and cut where its chapters and scenes end, and from then on the app opens
//! on today's part. The part ends on a last page, and so does the day.
//!
//! - `novels`, `catalogue` and `shelves` hold the novels there are to choose
//!   from and the ways they are put together,
//! - `fetch`, `whole` and `carry` bring one over, find the book in its file
//!   and keep it, and `own` and `inbox` do that for a file the owner sent,
//! - `course` works out the parts, their dates and what is due,
//! - `store` writes down what has been read,
//! - `sheet` and `prints` set the pages that are drawn, and `views` makes
//!   every screen but the page of a part itself,
//! - this file is the application: what is open, what is on its way and what
//!   a tap does.

mod carry;
mod catalogue;
mod course;
mod days;
mod fetch;
mod inbox;
mod novels;
mod own;
mod pages;
mod prints;
mod sheet;
mod shelves;
mod store;
#[cfg(test)]
mod tests;
mod views;
mod whole;

use carry::{Carry, Trouble};
use catalogue::Catalogue;
use course::{Course, Part, Standing, Turn};
use days::Days;
use inbox::{Inbox, Note};
use kobo_bookview::positions::{self, Progress};
use kobo_bookview::{BookView, Step};
use kobo_classics::{page, Front, Map};
use kobo_read::Outcome;
use kobo_sdk::clock::{Clock, SystemClock};
use kobo_sdk::keyboard::{TextEntry, Typing};
use kobo_sdk::prelude::*;
use kobo_sdk::{PictureHandle, TaskId, TaskOutcome, TextHit, TextSweep};
use novels::Novel;
use sheet::Type;
use shelves::Shelf;
use std::cell::{Cell, RefCell};
use std::collections::{BTreeMap, BTreeSet};
use std::process::ExitCode;
use store::Saved;

/// A map is a few tens of thousands of bytes. More than this is not one.
const MOST_MAP: usize = 512 * 1024;

/// The most of a text asked for at once, which is what the shelf hands over
/// in one piece. The longest part of these novels is under a third of it.
const MOST_PART: u32 = 256 * 1024;

/// How much of a part is read to print the start of it on today's page.
const LEAD: u32 = 6 * 1024;

/// A screen of the application.
#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub(crate) enum Place {
    /// The front, with the novel of the week and the ways to the others.
    Novels,
    /// Novels that belong together.
    Shelf(Shelf),
    /// The lengths there are to choose from.
    Spans,
    /// Everybody who wrote one.
    Authors,
    /// Where the texts come from.
    About,
    /// One novel, before or while it is read.
    Novel(u32),
    /// The length of its parts and the days they are for.
    Schedule(u32),
    /// Its text on the way to this reader.
    Fetching(u32),
    /// The next part of the novel being read.
    Today,
    /// Every part of it.
    Parts,
    /// A part, open.
    Reading,
}

/// A question that has to be answered before anything else.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum Ask {
    /// Remove this novel from the reader?
    Remove(u32),
    /// Go on to this part and leave out those between?
    Jump(usize),
    /// Read this novel from the start again?
    Again(u32),
}

pub(crate) struct App {
    /// The day it is, on the reader's own calendar. Held as a function so a
    /// test can say what day it is.
    today: fn() -> Option<i64>,
    pub(crate) saved: Saved,
    /// The records asked for at the start that have not come back yet.
    awaited: BTreeSet<&'static str>,
    /// Whether the record of what is read could be read itself. Until it has
    /// been, nothing is written over it.
    keeps: bool,
    progress: Progress,
    book: BookView,
    /// Where the owner is and how they got there. Never empty.
    trail: Vec<Place>,
    /// The pages the owner turned to, for each list that is still behind
    /// what is on show.
    turned: BTreeMap<Place, usize>,
    /// Which page of how many the list on show was last drawn at.
    listed: Cell<(usize, usize)>,
    asking: Option<Ask>,
    /// The length and the days for a novel that has not been started.
    draft: (u16, Days),
    /// The map of the novel being read, once it has come off the shelf.
    map: Option<(u32, Map)>,
    map_coming: Option<(u32, ShelfDownload)>,
    /// The novel whose text or map turned out not to be on the shelf whole.
    missing: Option<u32>,
    /// The part to open when its words arrive.
    coming: Option<Part>,
    /// The part in the book.
    open: Option<Part>,
    carry: Option<Carry>,
    /// What is known about the novel being carried.
    getting: Option<Novel>,
    inbox: Inbox,
    /// Something to say about a book that was sent.
    note: Option<Note>,
    trouble: Option<Trouble>,
    /// Why the last change was not written down.
    unsaved: Option<&'static str>,
    /// What was wrong with the record this opened from.
    notice: Option<&'static str>,
    /// The day the screen was last drawn for.
    drawn_for: Option<i64>,
    /// Whether a novel has just been chosen, so that its part opens as soon
    /// as there is a map to find it with.
    chosen: bool,
    /// The start of the next part, for today's page: its novel, where it
    /// begins, and its words.
    lead: Option<(u32, u32, String)>,
    lead_coming: Option<(u32, u32)>,
    /// The field a novel is looked for with.
    typing: TextEntry,
    /// What was looked for last, and what came of it.
    wanted: String,
    found: Vec<Novel>,
    /// The type the drawn pages are set in, once one has been needed.
    face: RefCell<Option<Type>>,
    /// Which of two pictures is on the screen. One that keeps its name is
    /// not drawn again, so a new page takes the other.
    picture: PictureHandle,
}

fn reader_day() -> Option<i64> {
    SystemClock::reader().now().ok()?.local_day()
}

impl Default for App {
    fn default() -> Self {
        Self {
            today: reader_day,
            saved: Saved::default(),
            awaited: BTreeSet::new(),
            keeps: false,
            progress: Progress::default(),
            book: BookView::new().keeping_copies().sweeping(),
            trail: vec![Place::Novels],
            turned: BTreeMap::new(),
            listed: Cell::new((0, 0)),
            asking: None,
            draft: (novels::LENGTHS[1], Days::EVERY),
            map: None,
            map_coming: None,
            missing: None,
            coming: None,
            open: None,
            carry: None,
            getting: None,
            inbox: Inbox::default(),
            note: None,
            trouble: None,
            unsaved: None,
            notice: None,
            drawn_for: None,
            chosen: false,
            lead: None,
            lead_coming: None,
            typing: TextEntry::new().opened_by(views::FIND),
            wanted: String::new(),
            found: Vec::new(),
            face: RefCell::new(None),
            picture: PictureHandle::typeset(1),
        }
    }
}

impl App {
    fn here(&self) -> Place {
        self.trail.last().copied().unwrap_or(Place::Novels)
    }

    fn go(&mut self, place: Place) {
        self.turned.remove(&place);
        self.trail.push(place);
    }

    /// Starts the way back again from the first screen: today's part while a
    /// novel is being read, the list of them when none is.
    fn go_home(&mut self) {
        self.turned.clear();
        self.trail = vec![if self.saved.current.is_some() {
            Place::Today
        } else {
            Place::Novels
        }];
    }

    fn back(&mut self, context: &mut Context) {
        if self.asking.take().is_some() {
            return;
        }
        if matches!(self.here(), Place::Fetching(_)) {
            self.stop_carrying(context);
        }
        if self.trail.len() > 1 {
            self.trail.pop();
        } else {
            self.go_home();
        }
    }

    fn show(&mut self, context: &mut Context) {
        if self.waits_for_lead(context) {
            return;
        }
        self.drawn_for = (self.today)();
        let screen = match self.printed(&context.metrics()) {
            Some(printed) => {
                let handle = if self.picture == PictureHandle::typeset(1) {
                    PictureHandle::typeset(2)
                } else {
                    PictureHandle::typeset(1)
                };
                let places = printed.places;
                let picture =
                    context.put_picture(handle, printed.width, printed.height, printed.grey);
                picture.map(|picture| {
                    self.picture = handle;
                    self.printed_screen(picture, &places)
                })
            }
            None => None,
        };
        // A reader with no memory left for a picture still gets a screen.
        let screen = screen.unwrap_or_else(|| self.screen(context));
        context.set_screen(screen);
    }

    /// Asks for the start of the next part before today's page is drawn, so
    /// that the page is drawn once and whole. Says whether to wait for it.
    fn waits_for_lead(&mut self, context: &mut Context) -> bool {
        if self.here() != Place::Today || self.asking.is_some() || self.missing.is_some() {
            return false;
        }
        let (Some(id), Some(part)) = (self.saved.current, self.next_part()) else {
            return false;
        };
        let here = |known: (u32, u32)| known == (id, part.from);
        if self
            .lead
            .as_ref()
            .is_some_and(|lead| here((lead.0, lead.1)))
        {
            return false;
        }
        if !self.lead_coming.is_some_and(here) {
            let length = (part.to - part.from).min(LEAD);
            context
                .shelf()
                .read(novels::text_name(id), part.from, length);
            self.lead_coming = Some((id, part.from));
        }
        true
    }

    fn lead_arrived(&mut self, context: &mut Context, result: StoreResult) {
        let Some((id, from)) = self.lead_coming.take() else {
            return;
        };
        let length = self.map_of(id).map(Map::length);
        match result {
            StoreResult::ShelfRead {
                offset,
                bytes,
                size,
                ..
            } if offset == from && Some(size) == length => {
                let words = views::opening_of(&String::from_utf8_lossy(&bytes));
                self.lead = Some((id, from, words));
            }
            // The text and its map are not of one piece.
            _ => {
                self.missing = Some(id);
                self.map = None;
            }
        }
        if self.coming.is_none() && self.here() == Place::Today {
            self.show(context);
        }
    }

    fn save(&mut self, context: &mut Context) {
        if self.keeps {
            context.store().save(store::KEY, self.saved.encode());
        }
    }

    fn current(&self) -> Option<&Course> {
        self.saved.course(self.saved.current?)
    }

    fn current_novel(&self) -> Option<&Novel> {
        self.novel(self.saved.current?)
    }

    /// What is known about a novel, wherever it is known from.
    fn novel(&self, id: u32) -> Option<&Novel> {
        self.saved
            .book(id)
            .or_else(|| novels::find(id))
            .or_else(|| self.found.iter().find(|novel| novel.id == id))
            .or_else(|| self.getting.as_ref().filter(|novel| novel.id == id))
    }

    /// The map of a novel, if it is the one in memory.
    fn map_of(&self, id: u32) -> Option<&Map> {
        self.map
            .as_ref()
            .filter(|(known, _)| *known == id)
            .map(|(_, map)| map)
    }

    /// Every part of the novel being read, once its map is here.
    fn parts(&self) -> Option<Vec<Part>> {
        let course = self.current()?;
        Some(course.parts(self.map_of(course.id)?, (self.today)()))
    }

    fn next_part(&self) -> Option<Part> {
        self.parts()?
            .into_iter()
            .find(|part| matches!(part.turn, Turn::Next(_)))
    }

    // ---- Getting at the text -------------------------------------------

    /// Asks the shelf for the map of the novel being read, unless it is here,
    /// on its way or known not to be there. [`Self::map_found`] goes on.
    fn look_for_map(&mut self, context: &mut Context) {
        let Some(id) = self.saved.current else {
            return;
        };
        if self.map_of(id).is_some() || self.missing == Some(id) {
            return;
        }
        if self
            .map_coming
            .as_ref()
            .is_some_and(|(known, _)| *known == id)
        {
            return;
        }
        let mut download = ShelfDownload::new(novels::map_name(id)).at_most(MOST_MAP);
        download.start(context);
        self.map_coming = Some((id, download));
    }

    fn map_arrived(&mut self, context: &mut Context, result: &StoreResult) {
        let Some((id, mut download)) = self.map_coming.take() else {
            return;
        };
        match download.advance(context, result) {
            ShelfProgress::Elsewhere | ShelfProgress::Moving { .. } => {
                self.map_coming = Some((id, download));
            }
            ShelfProgress::Failed(_) => {
                self.missing = Some(id);
                self.show(context);
            }
            ShelfProgress::Done => {
                if let Some(map) = Map::decode(&download.take()) {
                    self.map_found(context, id, map);
                } else {
                    self.missing = Some(id);
                }
                if self.coming.is_none() {
                    self.show(context);
                }
            }
        }
    }

    /// The map is here, so the part that was open or is due can be.
    fn map_found(&mut self, context: &mut Context, id: u32, map: Map) {
        if let Some(course) = self.saved.course_mut(id) {
            course.settle(&map);
        }
        self.map = Some((id, map));
        if self.saved.current != Some(id) || self.here() != Place::Today {
            return;
        }
        // A part left open when the reader was put down is opened again. A
        // new one waits on today's page to be started.
        let was_open = self.saved.open;
        let part = self
            .parts()
            .unwrap_or_default()
            .into_iter()
            .find(|part| Some(part.from) == was_open);
        let chosen = std::mem::take(&mut self.chosen);
        if let Some(part) = part {
            self.fetch_part(context, part);
        } else if chosen {
            self.open_if_due(context);
        }
    }

    /// Opens the next part if today is its day, for somebody who has just
    /// chosen the novel.
    fn open_if_due(&mut self, context: &mut Context) {
        let due = self
            .current()
            .is_some_and(|course| course.standing((self.today)()) == Standing::Due);
        if due {
            self.open_next(context);
        }
    }

    fn open_next(&mut self, context: &mut Context) {
        if let Some(part) = self.next_part() {
            self.fetch_part(context, part);
        }
    }

    /// Asks the shelf for the words of a part.
    fn fetch_part(&mut self, context: &mut Context, part: Part) {
        let Some(id) = self.saved.current else {
            return;
        };
        let length = (part.to - part.from).min(MOST_PART);
        context
            .shelf()
            .read(novels::text_name(id), part.from, length);
        self.coming = Some(part);
    }

    fn part_arrived(&mut self, context: &mut Context, result: StoreResult) {
        let Some(part) = self.coming.take() else {
            return;
        };
        let Some(novel) = self.current_novel().cloned() else {
            return;
        };
        let length = self.map_of(novel.id).map(Map::length);
        let text = match result {
            StoreResult::ShelfRead {
                offset,
                bytes,
                size,
                ..
            } if offset == part.from
                && Some(size) == length
                && u32::try_from(bytes.len()) == Ok(part.to - part.from) =>
            {
                String::from_utf8(bytes).ok()
            }
            _ => None,
        };
        let Some(text) = text else {
            // The text and its map are not of one piece. Opening a part cut
            // at the wrong places would be worse than asking for it again.
            self.missing = Some(novel.id);
            self.map = None;
            self.go_home();
            self.show(context);
            return;
        };
        let facts = self.facts_of(&part);
        let ending = self.ending_of(&novel, &part);
        let title = views::title_of(&novel, &part);
        let heading = self.heading_of(&part);
        let document = page::document(
            &text,
            &Front {
                title: &title,
                author: &novel.author,
                language: &novel.language,
                heading: &heading,
                facts: &facts,
                ending: &ending,
            },
        );
        let memory = self.progress.memory(&place_in(novel.id, part.from));
        self.book.open(context, document, memory);
        self.saved.open = Some(part.from);
        self.open = Some(part);
        self.save(context);
        self.go(Place::Reading);
        self.show(context);
    }

    // ---- Reading -------------------------------------------------------

    fn keep_position(&mut self, context: &mut Context) {
        let (Some(part), Some(id)) = (&self.open, self.saved.current) else {
            return;
        };
        self.progress.choose_line_ends(self.book.line_ends());
        if let Some(memory) = self.book.memory() {
            self.progress
                .keep(context, place_in(id, part.from), memory.clone());
        }
    }

    /// Whether the page showing is the last of its part, with nothing over it.
    fn on_last_page(&self) -> bool {
        self.book
            .reader()
            .is_some_and(|reader| !reader.can_go_forward())
    }

    /// Closes the part. One left on its last page has been read.
    fn close_part(&mut self, context: &mut Context) {
        self.keep_position(context);
        let read = self.on_last_page();
        self.book.close(context);
        self.saved.open = None;
        let part = self.open.take();
        self.back(context);
        if let Some(part) = part.filter(|_| read) {
            if let Some(id) = self.saved.current {
                // Opened again some day, it starts at its first page.
                self.progress.restart(context, &place_in(id, part.from));
            }
            self.finish(&part);
        }
        self.save(context);
        self.show(context);
    }

    /// Marks a part as read, whichever way it came to be.
    fn finish(&mut self, part: &Part) {
        let today = (self.today)();
        let Some(id) = self.saved.current else {
            return;
        };
        let Some((_, map)) = self.map.as_ref().filter(|(known, _)| *known == id) else {
            return;
        };
        let Some(course) = self.saved.course_mut(id) else {
            return;
        };
        match part.turn {
            Turn::Next(_) => course.finish(part, map, today),
            Turn::LeftOut => course.catch_up(part.from, today),
            Turn::Read(_) | Turn::Later(_) => {}
        }
    }

    fn after_reader(&mut self, context: &mut Context, outcome: Outcome) {
        match outcome {
            Outcome::Close => {
                self.close_part(context);
                return;
            }
            Outcome::Light(level) => {
                context.device().set_frontlight(level);
                self.keep_position(context);
            }
            Outcome::Save => self.keep_position(context),
            _ => {}
        }
        self.show(context);
    }

    fn act_on_page(&mut self, context: &mut Context, action: ActionId) {
        let plain = self
            .book
            .reader()
            .is_some_and(|reader| reader.chrome() == kobo_read::Chrome::Hidden);
        // Going on from the last page is how a part is finished.
        if action == action_id(kobo_read::action::FORWARD) && plain && self.on_last_page() {
            self.close_part(context);
            return;
        }
        match self.book.act(context, action) {
            Some(outcome) => self.after_reader(context, outcome),
            None if action == ActionId::BACK => self.close_part(context),
            None => self.show(context),
        }
    }

    // ---- What a tap does -----------------------------------------------

    fn answer(&mut self, context: &mut Context, ask: Ask, action: ActionId) {
        self.asking = None;
        if action != action_id(views::YES) {
            return;
        }
        match ask {
            Ask::Remove(id) => {
                context.shelf().remove(novels::map_name(id));
                context.shelf().remove(novels::text_name(id));
                self.saved.remove(id);
                if self.map_of(id).is_some() {
                    self.map = None;
                }
                self.missing = self.missing.filter(|missing| *missing != id);
                // Back to wherever it was chosen from.
                self.trail.retain(|place| *place != Place::Novel(id));
                if self.trail.is_empty() || self.saved.current.is_none() {
                    self.trail.retain(|place| *place != Place::Today);
                }
                if self.trail.is_empty() {
                    self.go_home();
                }
            }
            Ask::Jump(number) => {
                let id = self.saved.current.unwrap_or(0);
                let map = self.map.take();
                if let (Some((_, map)), Some(course)) = (&map, self.saved.course_mut(id)) {
                    course.jump_to(number, map);
                }
                self.map = map;
                self.go_home();
                self.open_next(context);
            }
            Ask::Again(id) => {
                if let Some(course) = self.saved.course_mut(id) {
                    *course = Course::new(id, course.minutes, course.days);
                }
                self.start_novel(context, id);
            }
        }
        self.save(context);
    }

    /// Changes the length or the days of a novel, started or not.
    fn reschedule(&mut self, context: &mut Context, id: u32, action: ActionId) {
        let (mut minutes, mut days) = self.schedule_of(id);
        let length = novels::LENGTHS
            .into_iter()
            .find(|length| action == action_id(&format!("{}{length}", views::LENGTH)));
        let weekday = (0..7).find(|day| action == action_id(&format!("{}{day}", views::WEEKDAY)));
        if let Some(length) = length {
            minutes = length;
        } else if let Some(weekday) = weekday {
            days.toggle(weekday);
        } else {
            return;
        }
        self.draft = (minutes, days);
        if let Some(course) = self.saved.course_mut(id) {
            course.minutes = minutes;
            course.days = days;
            self.save(context);
        }
    }

    /// The length and the days of a novel.
    fn schedule_of(&self, id: u32) -> (u16, Days) {
        self.saved
            .course(id)
            .map_or(self.draft, |course| (course.minutes, course.days))
    }

    /// A tap on a row of the list of parts.
    fn choose_part(&mut self, context: &mut Context, number: usize) {
        let part = self
            .parts()
            .and_then(|parts| parts.into_iter().find(|part| part.number == number));
        let Some(part) = part else {
            return;
        };
        if matches!(part.turn, Turn::Later(_)) {
            self.asking = Some(Ask::Jump(number));
        } else {
            self.fetch_part(context, part);
        }
    }

    /// Looks for novels in the whole catalogue.
    fn look_for(&mut self, wanted: &str) {
        let wanted = wanted.split_whitespace().collect::<Vec<_>>().join(" ");
        if wanted.is_empty() {
            return;
        }
        // Opened for the search and let go of after it. It is most of a
        // megabyte, and a novel being read has a use for the room.
        self.found = Catalogue::open().search(&wanted);
        self.wanted = wanted;
        self.trail
            .retain(|place| *place != Place::Shelf(Shelf::Found));
        self.go(Place::Shelf(Shelf::Found));
    }

    /// The novels on a shelf, in the order they stand on it.
    fn on_shelf_named(&self, group: Shelf) -> Vec<&Novel> {
        match group {
            Shelf::Found => self.found.iter().collect(),
            Shelf::Here => {
                let begun = self.saved.courses.iter().map(|course| course.id);
                let waiting = self
                    .saved
                    .books
                    .iter()
                    .map(|book| book.id)
                    .filter(|id| self.saved.course(*id).is_none());
                // What was sent last is what is being looked for.
                let mut ids: Vec<u32> = waiting.collect();
                ids.reverse();
                ids.extend(begun);
                ids.into_iter().filter_map(|id| self.novel(id)).collect()
            }
            group => group.novels(self.draft.0),
        }
    }

    fn act(&mut self, context: &mut Context, action: ActionId) {
        let here = self.here();
        if action == action_id(views::LATER) || action == action_id(views::EARLIER) {
            let (page, pages) = self.listed.get();
            let to = if action == action_id(views::LATER) {
                (page + 1).min(pages.saturating_sub(1))
            } else {
                page.saturating_sub(1)
            };
            self.turned.insert(here, to);
        } else if action == action_id(views::NOVELS) {
            self.go(Place::Novels);
        } else if action == action_id(views::PARTS) {
            self.go(Place::Parts);
        } else if action == action_id(views::SCHEDULE) {
            let id = match here {
                Place::Novel(id) => Some(id),
                _ => self.saved.current,
            };
            if let Some(id) = id {
                self.go(Place::Schedule(id));
            }
        } else if action == action_id(views::READ) {
            self.open_next(context);
        } else if action == action_id(views::MARK_READ) {
            if let Some(part) = self.next_part() {
                self.finish(&part);
                self.save(context);
            }
        } else if action == action_id(views::FETCH_AGAIN) {
            if let Some(id) = self.missing {
                self.start_novel(context, id);
            }
        } else if action == action_id(views::RETRY_SAVING) {
            self.save(context);
            self.progress.retry(context);
        } else {
            self.act_on_novel(context, here, action);
        }
    }

    /// A tap that names one of the novels, or is about the one on show.
    fn act_on_novel(&mut self, context: &mut Context, here: Place, action: ActionId) {
        match here {
            Place::Novels => {
                let group = novels::KINDS
                    .iter()
                    .map(|(kind, _)| Shelf::Kind(*kind))
                    .chain([Shelf::Serials, Shelf::Here])
                    .find(|group| action == action_id(&views::shelf_action(*group)));
                if let Some(group) = group {
                    self.go(Place::Shelf(group));
                } else if action == action_id(views::SPANS) {
                    self.go(Place::Spans);
                } else if action == action_id(views::AUTHORS) {
                    self.go(Place::Authors);
                } else if action == action_id(views::ABOUT) {
                    self.go(Place::About);
                } else if let Some(novel) = shelves::this_week((self.today)()) {
                    if action == action_id(&format!("{}{}", views::NOVEL, novel.id)) {
                        self.go(Place::Novel(novel.id));
                    }
                }
            }
            Place::Spans => {
                let chosen = (0..shelves::SPANS.len())
                    .map(Shelf::Span)
                    .find(|group| action == action_id(&views::shelf_action(*group)));
                if let Some(group) = chosen {
                    self.go(Place::Shelf(group));
                }
            }
            Place::Authors => {
                let chosen = (0..shelves::authors().len())
                    .map(Shelf::Author)
                    .find(|group| action == action_id(&views::shelf_action(*group)));
                if let Some(group) = chosen {
                    self.go(Place::Shelf(group));
                }
            }
            Place::Shelf(group) => {
                let chosen = self
                    .on_shelf_named(group)
                    .iter()
                    .map(|novel| novel.id)
                    .find(|id| action == action_id(&format!("{}{id}", views::NOVEL)));
                if let Some(id) = chosen {
                    self.go(Place::Novel(id));
                }
            }
            Place::Novel(id) | Place::Fetching(id) => {
                if action == action_id(views::START) {
                    self.start_novel(context, id);
                } else if action == action_id(views::AGAIN) {
                    self.asking = Some(Ask::Again(id));
                } else if action == action_id(views::REMOVE) {
                    self.asking = Some(Ask::Remove(id));
                } else if action == action_id(views::STOP) {
                    self.back(context);
                } else if action == action_id(views::RETRY) {
                    self.fetch(context, id);
                }
            }
            Place::Schedule(id) => self.reschedule(context, id, action),
            Place::Parts => {
                let count = self.parts().map_or(0, |parts| parts.len());
                let chosen = (1..=count)
                    .find(|number| action == action_id(&format!("{}{number}", views::PART)));
                if let Some(number) = chosen {
                    self.choose_part(context, number);
                }
            }
            Place::Today => {
                if action == action_id(views::AGAIN) {
                    self.asking = self.saved.current.map(Ask::Again);
                }
            }
            Place::About | Place::Reading => {}
        }
    }
}

/// The name the place in a part is kept under. A part is known by where it
/// starts, so a new length for the parts to come keeps the page reached in
/// the one being read.
fn place_in(id: u32, from: u32) -> String {
    positions::identity(&format!("instalments:{id}:{from}"))
}

impl App {
    /// The record of what has been read has come out of the store.
    fn record_arrived(&mut self, context: &mut Context, result: StoreResult) {
        let StoreResult::Loaded { value, .. } = result else {
            self.notice = Some(
                "What you have read could not be opened, so nothing new is being saved. Close \
                 Instalments and open it again.",
            );
            return;
        };
        self.keeps = true;
        let Some(bytes) = value else {
            return;
        };
        if let Some(saved) = Saved::decode(&bytes) {
            self.saved = saved;
        } else {
            // Put by under another name, so writing a new record does not
            // destroy one that a later version might make sense of.
            context.store().save(store::UNREAD_KEY, bytes);
            self.notice = Some(
                "The record of what you had read is damaged. Choose the novel again to go on \
                 with it.",
            );
        }
    }
}

impl KoboApp for App {
    fn on_start(&mut self, context: &mut Context) {
        self.awaited = [store::KEY, positions::KEY].into();
        for key in &self.awaited {
            context.store().load(*key);
        }
        self.show(context);
    }

    fn on_action(&mut self, context: &mut Context, action: ActionId) {
        if self.here() == Place::Reading && self.book.is_open() {
            self.act_on_page(context, action);
            return;
        }
        if !self.awaited.is_empty() || self.coming.is_some() {
            // Something is about to be drawn over whatever was tapped.
            return;
        }
        if self.keeps {
            // Said once, on the first screen, where it was read.
            self.notice = None;
        }
        self.note = None;
        if let Some(typing) = self.typing.handle(action) {
            if let Typing::Submitted(wanted) = typing {
                self.look_for(&wanted);
            }
            self.show(context);
            return;
        }
        if action == ActionId::BACK {
            self.back(context);
        } else if let Some(ask) = self.asking {
            self.answer(context, ask, action);
        } else {
            self.act(context, action);
        }
        // A part asked for just now draws itself when its words are here.
        if self.coming.is_none() {
            self.show(context);
        }
    }

    fn on_page_turn(&mut self, context: &mut Context, forward: bool) {
        let name = match (self.here(), forward) {
            (Place::Reading, true) => kobo_read::action::FORWARD,
            (Place::Reading, false) => kobo_read::action::BACK,
            (_, true) => views::LATER,
            (_, false) => views::EARLIER,
        };
        if self.asking.is_some() || self.typing.is_open() {
            return;
        }
        self.on_action(context, action_id(name));
    }

    fn on_text_hold(&mut self, context: &mut Context, action: ActionId, hit: TextHit) {
        if self.here() == Place::Reading {
            if let Some(outcome) = self.book.hold(context, action, hit) {
                self.after_reader(context, outcome);
                return;
            }
        }
        self.on_action(context, action);
    }

    fn on_text_sweep(&mut self, context: &mut Context, action: ActionId, sweep: TextSweep) {
        if self.here() == Place::Reading {
            if let Some(outcome) = self.book.sweep(context, action, sweep) {
                self.after_reader(context, outcome);
                return;
            }
        }
        self.show(context);
    }

    fn on_device_result(
        &mut self,
        context: &mut Context,
        request: DeviceRequest,
        result: DeviceResult,
    ) {
        let changed = if let DeviceResult::Frontlight { percent } = result {
            self.book.took_light(percent)
        } else {
            self.book.took_definition(&request, &result)
        };
        if changed && self.here() == Place::Reading {
            self.show(context);
        }
    }

    fn on_task(&mut self, context: &mut Context, task: TaskId, outcome: TaskOutcome) {
        if self.piece_arrived(context, task, &outcome) {
            return;
        }
        let step = self.book.woke(context, task, &outcome);
        if step == Step::Repaint && self.here() == Place::Reading {
            self.show(context);
        }
    }

    fn on_load(&mut self, context: &mut Context, key: &str, result: StoreResult) {
        if key == positions::KEY {
            self.progress.load(result);
            if let Some(ends) = self.progress.line_ends() {
                self.book.set_line_ends(ends);
            }
        } else if key == store::KEY {
            self.record_arrived(context, result);
        }
        if !self.awaited.remove(key) || !self.awaited.is_empty() {
            return;
        }
        self.go_home();
        self.look_for_map(context);
        self.look_for_sent(context);
        self.show(context);
    }

    fn on_save(&mut self, context: &mut Context, key: &str, result: StoreResult) {
        let drawn_for_saving = self.unsaved.is_some() || self.progress.failed;
        if key == positions::KEY {
            self.progress.saved(context, result);
        } else if key == store::KEY {
            self.unsaved = match result {
                StoreResult::Denied(error) => Some(Failure::storing(error).advice),
                _ => None,
            };
        } else {
            if self.book.saved(context, key, &result) && self.here() == Place::Reading {
                self.show(context);
            }
            return;
        }
        let failing = self.unsaved.is_some() || self.progress.failed;
        if failing != drawn_for_saving && self.here() != Place::Reading && self.coming.is_none() {
            self.show(context);
        }
    }

    fn on_shelf(&mut self, context: &mut Context, name: &str, result: StoreResult) {
        if matches!(result, StoreResult::ShelfRemoved { .. }) {
            // Nobody is waiting to hear that a file is gone.
            return;
        }
        let is_map = self
            .map_coming
            .as_ref()
            .is_some_and(|(_, download)| download.name() == name);
        if is_map {
            self.map_arrived(context, &result);
            return;
        }
        if self.sent_answer(context, name, &result) || self.written(context, name, &result) {
            return;
        }
        if self.book.shelved(context, name, &result) {
            self.show(context);
            return;
        }
        // Answers come in the order they were asked for, and the start of a
        // part is always asked for before the whole of it.
        if self
            .lead_coming
            .is_some_and(|(id, _)| novels::text_name(id) == name)
        {
            self.lead_arrived(context, result);
            return;
        }
        let text = self.saved.current.map(novels::text_name);
        if self.coming.is_some() && text.as_deref() == Some(name) {
            self.part_arrived(context, result);
        }
    }

    fn on_background(&mut self, context: &mut Context) {
        self.keep_position(context);
    }

    fn on_foreground(&mut self, context: &mut Context) {
        self.look_for_sent(context);
        // A reader left on today's page overnight has a new day in front of it.
        if self.awaited.is_empty() && self.coming.is_none() {
            self.show(context);
        }
    }

    fn on_exit(&mut self, context: &mut Context) {
        self.keep_position(context);
    }
}

fn main() -> ExitCode {
    match kobo_sdk::run("instalments", App::default()) {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("kobo-instalments: {error}");
            ExitCode::FAILURE
        }
    }
}
