//! Adding audiobooks: the page behind the plus sign, a search of what
//! `LibriVox` has recorded, and the page of a book that a search found.
//!
//! What [`super::librivox`] reads out of the archive's answers is put on the
//! panel here. A book found is downloaded by [`super::classics`], as those
//! offered without a search are, so there is one download on the reader at a
//! time and one record of it whichever way the book was chosen.
//!
//! The reader has one slow core. So a page is drawn when something on it that
//! matters has changed: once for the file of a book, which brings the button,
//! and once more for its cover and who reads it together.

use super::classics::{in_item, no_place, Wanted, GET, STOP};
use super::librivox::{self, Files, Found, Hit};
use super::plan::{self, EDGE, HEAD};
const GUIDE: i32 = 304;
use super::shelf::{self, BookPlan, Cover, Entry, Get, Offer, Said, BLACK, QUIET, STOPS};
use super::{action_id, archive_name, size_on_disk, span, Audiobook, Stage, ARCHIVE_SUFFIX};
use kobo_sdk::keyboard::{TextEntry, Typing};
use kobo_sdk::{
    drawable, ActionId, Context, Drawing, Failure, Glyph, Letters, NowPlaying, Part, Place, Room,
    RowLead, Screen, ScreenBuilder, Task, TaskError, TaskId, TaskOutcome,
};

/// The field for what to look for.
pub const FIELD: &str = "add-search";
/// Asks again for what did not come.
pub const AGAIN: &str = "add-again";
/// The pages of whichever list is up.
pub const BACK: &str = "add-back";
pub const NEXT: &str = "add-next";
/// The row of the book on its way, where it was found by a search.
pub const FETCHING: &str = "add-fetching";

/// The top of a page here, under the bar with the way back.
const TOP: i32 = 28;
/// How tall the field is.
const TALL: i32 = 92;
/// Down to the line over the rows of a page with the field on it.
const UNDER_FIELD: i32 = TOP + TALL + 8;
/// The least left bare at the foot of a page.
const FOOT: i32 = 12;

/// What is being added, and how far that has got.
#[derive(Debug, Default)]
pub struct Adding {
    send_guide: bool,
    entry: TextEntry,
    /// What was last looked for.
    typed: String,
    /// The search on its way, and whether it is the second one, for words
    /// near those that were typed.
    search: Option<TaskId>,
    near: bool,
    /// Whether it still has to be asked for, when there was no place for it.
    waits: bool,
    found: Option<Found>,
    trouble: Option<Failure>,
    /// Which page of the well-known books, and which of what was found.
    classics: usize,
    page: usize,
    open: Option<Open>,
    /// Where the page of a book was opened from, which Back leads to.
    back: Stage,
}

/// The book a search found whose page is up.
#[derive(Debug, Default)]
struct Open {
    hit: Hit,
    reader: String,
    files: Option<Files>,
    /// What is still to come of it.
    asked: Asked,
    trouble: Option<Failure>,
    /// Its cover as it came, for the library to keep if the book is
    /// downloaded, and as it is shown.
    art: Vec<u8>,
    cover: Option<Cover>,
    /// Which page of its parts.
    page: usize,
}

#[derive(Debug, Default)]
struct Asked {
    files: Option<TaskId>,
    about: Option<TaskId>,
    cover: Option<TaskId>,
}

pub fn hit_action(nth: usize) -> String {
    format!("hit-{nth}")
}

pub fn part_action(nth: usize) -> String {
    format!("part-{nth}")
}

/// What a part of a book is called on the shelf. It begins as the title does,
/// for somebody who looks through the folder with a computer, and ends in
/// what tells one recording of a book from another.
fn shelf_file(title: &str, (part, of): (u16, u16), from: &str) -> String {
    let named = archive_name(title);
    let named = named.strip_suffix(ARCHIVE_SUFFIX).unwrap_or(&named);
    let words = match named.char_indices().nth(40) {
        Some((at, _)) => named[..at]
            .rsplit_once('-')
            .map_or(&named[..at], |(words, _)| words),
        None => named,
    };
    let part = if of > 1 {
        format!("-{part}of{of}")
    } else {
        String::new()
    };
    format!("{words}{part}-{:08x}.m4b", action_id(from).0)
}

fn fetch(context: &mut Context, url: String, max_bytes: u32) -> Option<TaskId> {
    context.spawn_retrying(Task::Fetch {
        url,
        offset: 0,
        max_bytes,
        credential: None,
        headers: Vec::new(),
    })
}

/// Which of `count` rows go on each page: as many as have room, with
/// `least` fewer units of it on the first.
fn paged(room: Room, top: i32, less: i32, count: usize) -> Vec<std::ops::Range<usize>> {
    let pages = paged_over(room, top, less, count, foot(1));
    if pages.len() < 2 {
        return pages;
    }
    paged_over(room, top, less, count, foot(pages.len()))
}

fn paged_over(
    room: Room,
    top: i32,
    less: i32,
    count: usize,
    foot: i32,
) -> Vec<std::ops::Range<usize>> {
    let fit = |taken: i32| {
        let rows = Room::fit(room.down() - taken - foot, plan::LEAST, 1);
        usize::try_from(rows).unwrap_or(1)
    };
    let mut pages = Vec::new();
    let mut from = 0;
    while from < count {
        let most = fit(if from == 0 { top + less } else { top });
        let to = (from + most).min(count);
        pages.push(from..to);
        from = to;
    }
    pages
}

/// What a page of `pages` leaves bare at its foot, or has the way to the
/// others on.
fn foot(pages: usize) -> i32 {
    if pages > 1 {
        FOOT + Drawing::TURN
    } else {
        FOOT
    }
}

fn turn_links(size: Room, turned: (usize, usize)) -> Vec<kobo_sdk::PictureLink> {
    Drawing::listed_links(size, turned, (action_id(BACK), action_id(NEXT)))
}

fn field_part(size: Room) -> Part {
    Part::new(EDGE, TOP, size.across - 2 * EDGE, TALL)
}

/// The field, with what was looked for in it or what may be.
fn draw_field(page: &mut Drawing, typed: &str) {
    let part = field_part(page.room());
    page.button(part, "", 31, None);
    let glass = Part::new(part.x + 28, part.y + 28, 36, 36);
    page.glass(glass, 4, BLACK);
    let (words, ink) = if typed.is_empty() {
        ("Search free audiobooks on LibriVox", QUIET)
    } else {
        (typed, BLACK)
    };
    let room = part.width - 88 - 28;
    let words = page.shortened(words, Letters::Plain, 31, room);
    page.words((part.x + 88, part.y + 27), &words, Letters::Plain, 31, ink);
}

impl Open {
    /// Who reads it and how long it takes, as far as either is known.
    fn read(&self) -> String {
        let long = long(&self.hit);
        match (self.reader.is_empty(), long.is_empty()) {
            (true, _) => long,
            (false, true) => format!("Read by {}", self.reader),
            (false, false) => format!("Read by {}, {long}", self.reader),
        }
    }

    /// The cover and the name, which decide where everything else goes.
    fn block(&self) -> NowPlaying<'_> {
        NowPlaying {
            art: shelf::jacket(self.cover.as_ref()),
            title: &self.hit.title,
            author: &self.hit.author,
            part: "",
            state: "",
            playing: None,
            place: None,
        }
    }
}

impl Audiobook {
    /// Notes where the page of a book is about to be opened from. From one
    /// book to another, Back still leads to the list they were in.
    pub(super) fn remember_way_back(&mut self) {
        if matches!(self.stage, Stage::Library | Stage::Add | Stage::Results) {
            self.adding.back = self.stage;
        }
    }

    pub(super) fn open_adding(&mut self, context: &mut Context) {
        self.adding = Adding::default();
        self.stage = Stage::Add;
        self.show(context);
    }

    /// Every tap on the pages here, and the keyboard over them. Says whether
    /// it was one.
    pub(super) fn on_adding(&mut self, context: &mut Context, action: ActionId) -> bool {
        if !self.stage.adds() {
            return false;
        }
        if self.adding.send_guide || action == action_id("send-audio") {
            self.adding.send_guide = !self.adding.send_guide;
            self.show(context);
            return true;
        }
        if self.on_typing(context, action) {
            return true;
        }
        if action == ActionId::BACK {
            return self.back_from_adding(context);
        }
        match self.stage {
            Stage::Add if action == action_id(super::COMPOSE) => {
                self.stage = Stage::Compose;
                self.show(context);
                return true;
            }
            Stage::Add => {
                let offered = self.offered_classics();
                if let Some(nth) = offered
                    .into_iter()
                    .find(|nth| action == action_id(&super::classics::classic_action(*nth)))
                {
                    self.open_classic(context, nth);
                    return true;
                }
            }
            Stage::Results if action == action_id(AGAIN) => {
                self.look_for(context, false);
                self.show(context);
                return true;
            }
            Stage::Results | Stage::Found => {
                if let Some(hit) = self.hit_of(action) {
                    self.open_found(context, hit);
                    return true;
                }
                if self.stage == Stage::Found && self.on_found(context, action) {
                    return true;
                }
            }
            _ => {}
        }
        self.turn(context, action)
    }

    fn on_typing(&mut self, context: &mut Context, action: ActionId) -> bool {
        if self.adding.entry.is_open() {
            if action == ActionId::BACK {
                self.adding.entry.close();
                self.show(context);
                return true;
            }
            let Some(typing) = self.adding.entry.handle(action) else {
                return false;
            };
            if let Typing::Submitted(typed) = typing {
                self.adding.typed = typed;
                self.stage = Stage::Results;
                self.look_for(context, false);
            }
            self.show(context);
            return true;
        }
        if action != action_id(FIELD) || !matches!(self.stage, Stage::Add | Stage::Results) {
            return false;
        }
        // What was looked for is there to be put right, on the page that
        // says it.
        let typed = if self.stage == Stage::Results {
            self.adding.typed.clone()
        } else {
            String::new()
        };
        self.adding.entry.open_with(typed);
        self.show(context);
        true
    }

    /// Back to the list a page was opened from. Not from the first of them:
    /// the library is where that one leads, and `main` goes there.
    fn back_from_adding(&mut self, context: &mut Context) -> bool {
        match self.stage {
            Stage::Results => {
                if let Some(task) = self.adding.search.take() {
                    context.cancel(task);
                }
                self.stage = Stage::Add;
            }
            Stage::Classic(_) | Stage::Found if self.adding.back != Stage::Library => {
                self.close_found(context);
                self.stage = self.adding.back;
            }
            _ => {
                self.close_found(context);
                return false;
            }
        }
        self.show(context);
        true
    }

    /// Lets go of the page of a book, and of what it still waits for.
    fn close_found(&mut self, context: &mut Context) {
        let Some(open) = self.adding.open.take() else {
            return;
        };
        let asked = [open.asked.files, open.asked.about, open.asked.cover];
        for task in asked.into_iter().flatten() {
            context.cancel(task);
        }
    }

    fn turn(&mut self, context: &mut Context, action: ActionId) -> bool {
        let forward = action == action_id(NEXT);
        if !forward && action != action_id(BACK) {
            return false;
        }
        let last = self.pages_here(context).saturating_sub(1);
        let page = match (self.stage, self.adding.open.as_mut()) {
            (Stage::Add, _) => &mut self.adding.classics,
            (Stage::Results, _) => &mut self.adding.page,
            (_, Some(open)) => &mut open.page,
            _ => return true,
        };
        let to = if forward {
            (*page + 1).min(last)
        } else {
            page.saturating_sub(1)
        };
        if std::mem::replace(page, to) != to {
            self.show(context);
        }
        true
    }

    /// How many pages the list that is up has.
    fn pages_here(&self, context: &Context) -> usize {
        match self.stage {
            Stage::Add => self.classic_pages(context).len(),
            Stage::Results => self.hit_pages(context).len(),
            _ => self.part_pages(context).len(),
        }
    }

    // The search.

    fn look_for(&mut self, context: &mut Context, near: bool) {
        let adding = &mut self.adding;
        if let Some(task) = adding.search.take() {
            context.cancel(task);
        }
        adding.near = near;
        adding.found = None;
        adding.trouble = None;
        adding.page = 0;
        let Some(url) = librivox::search_url(&adding.typed, near) else {
            adding.found = Some(Found::default());
            return;
        };
        adding.search = fetch(context, url, librivox::SEARCH_BYTES);
        adding.waits = adding.search.is_none() && no_place(context);
        if adding.search.is_none() && !adding.waits {
            adding.trouble = Some(Failure::of(TaskError::Unreachable));
        }
    }

    fn search_answered(&mut self, context: &mut Context, outcome: &TaskOutcome) {
        let found = match outcome {
            TaskOutcome::Completed(bytes) => {
                librivox::read_found(bytes).ok_or(TaskError::Unreachable)
            }
            TaskOutcome::Failed(error) => Err(*error),
            TaskOutcome::Cancelled => return,
        };
        match found {
            Ok(found) if found.hits.is_empty() && !self.adding.near => {
                // The page says the same while it looks again.
                self.look_for(context, true);
                return;
            }
            Ok(found) => self.adding.found = Some(found),
            Err(error) => self.adding.trouble = Some(Failure::of(error)),
        }
        if self.stage == Stage::Results {
            self.show(context);
        }
    }

    /// What was found that a tap is on.
    fn hit_of(&self, action: ActionId) -> Option<Hit> {
        let hits = &self.adding.found.as_ref()?.hits;
        (0..hits.len())
            .find(|nth| action == action_id(&hit_action(*nth)))
            .map(|nth| hits[nth].clone())
    }

    // The page of a book.

    /// Opens the page of a book that was found. One of the classics has a
    /// page, and a cover that need not be asked for.
    fn open_found(&mut self, context: &mut Context, hit: Hit) {
        self.close_found(context);
        if let Some(nth) = in_item(&hit.item) {
            self.open_classic(context, nth);
            return;
        }
        self.remember_way_back();
        self.adding.open = Some(Open {
            hit,
            ..Open::default()
        });
        self.stage = Stage::Found;
        self.ask_about(context);
        self.show(context);
    }

    /// Opens the page of the book on its way, from its row in the library.
    pub(super) fn open_fetching(&mut self, context: &mut Context, action: ActionId) -> bool {
        if self.stage != Stage::Library || action != action_id(FETCHING) {
            return false;
        }
        let Some(wanted) = self.getting.as_ref().map(|getting| getting.wanted.clone()) else {
            return true;
        };
        let hit = Hit {
            item: wanted.item().to_owned(),
            title: wanted.title,
            author: wanted.author,
            minutes: wanted.minutes,
        };
        self.open_found(context, hit);
        if let Some(open) = &mut self.adding.open {
            open.reader = wanted.reader;
        }
        self.show(context);
        true
    }

    /// Asks for whatever is not known yet of the book whose page is up.
    fn ask_about(&mut self, context: &mut Context) {
        let Some(open) = &mut self.adding.open else {
            return;
        };
        open.trouble = None;
        if open.files.is_none() && open.asked.files.is_none() {
            let url = librivox::files_url(&open.hit.item);
            open.asked.files = fetch(context, url, librivox::FILES_BYTES);
            if open.asked.files.is_none() && !no_place(context) {
                open.trouble = Some(Failure::of(TaskError::Unreachable));
            }
        }
        if open.reader.is_empty() && open.asked.about.is_none() {
            let url = librivox::about_url(&open.hit.item);
            open.asked.about = fetch(context, url, librivox::ABOUT_BYTES);
        }
    }

    /// Asks for what there was no place for before, now that another request
    /// is over.
    pub(super) fn look_for_what_waited(&mut self, context: &mut Context) {
        if self.adding.waits && self.stage == Stage::Results {
            self.look_for(context, self.adding.near);
        }
        let waits = self.adding.open.as_ref().is_some_and(|open| {
            open.files.is_none() && open.asked.files.is_none() && open.trouble.is_none()
        });
        if waits {
            self.ask_about(context);
        }
    }

    /// Takes an answer to anything asked for here. Says whether it was one.
    pub(super) fn adding_answered(
        &mut self,
        context: &mut Context,
        task: TaskId,
        outcome: &TaskOutcome,
    ) -> bool {
        if self.adding.search == Some(task) {
            self.adding.search = None;
            self.search_answered(context, outcome);
            return true;
        }
        let Some(open) = &mut self.adding.open else {
            return false;
        };
        let came = match outcome {
            TaskOutcome::Completed(bytes) => Some(bytes),
            _ => None,
        };
        if open.asked.files == Some(task) {
            open.asked.files = None;
            open.files = came.and_then(|bytes| librivox::read_files(bytes));
            if open.files.is_none() {
                open.trouble = Some(Failure::of(match outcome {
                    TaskOutcome::Failed(error) => *error,
                    _ => TaskError::Unreachable,
                }));
            }
            let cover = open.files.as_ref().and_then(|files| files.cover.as_ref());
            if let Some(name) = cover.filter(|_| open.cover.is_none()) {
                let url = librivox::file_url(&format!("{}/{name}", open.hit.item));
                open.asked.cover = fetch(context, url, librivox::COVER_BYTES);
            }
        } else if open.asked.about == Some(task) {
            open.asked.about = None;
            if let Some(reader) = came.and_then(|bytes| librivox::reader(bytes)) {
                open.reader = reader;
            }
            if open.asked.files.is_some() || open.asked.cover.is_some() {
                return true;
            }
        } else if open.asked.cover == Some(task) {
            open.asked.cover = None;
            if let Some(bytes) = came {
                let shown = shelf::cover(bytes, context.panel_shows_colour());
                if let Some((cover, _)) = shown {
                    open.cover = Some(cover);
                    open.art.clone_from(bytes);
                }
            }
            self.keep_cover_of_fetched(context);
            if self
                .adding
                .open
                .as_ref()
                .is_some_and(|open| open.asked.about.is_some())
            {
                return true;
            }
        } else {
            return false;
        }
        if self.stage == Stage::Found {
            self.show(context);
        }
        true
    }

    /// Gives the library the cover of the book on its way, for its row there
    /// and for when it is here.
    fn keep_cover_of_fetched(&mut self, context: &mut Context) {
        let (Some(open), Some(getting)) = (&mut self.adding.open, &self.getting) else {
            return;
        };
        if open.art.is_empty() || getting.wanted.item() != open.hit.item {
            return;
        }
        let id = super::classics::shelf_id(&getting.wanted.file);
        let art = open.art.clone();
        self.keep_art(context, &id, &art);
    }

    /// The parts of the book whose page is up, which are one for most. Until
    /// the archive has said what they are, the one on its way is known.
    fn parts(&self) -> Vec<Wanted> {
        let Some(open) = &self.adding.open else {
            return Vec::new();
        };
        let Some(files) = &open.files else {
            return self
                .getting
                .iter()
                .map(|getting| getting.wanted.clone())
                .filter(|wanted| wanted.item() == open.hit.item)
                .collect();
        };
        let of = u16::try_from(files.parts.len()).unwrap_or(u16::MAX);
        (1..)
            .zip(&files.parts)
            .map(|(part, file)| {
                let from = format!("{}/{}", open.hit.item, file.name);
                Wanted {
                    file: shelf_file(&open.hit.title, (part, of), &from),
                    title: open.hit.title.clone(),
                    author: open.hit.author.clone(),
                    reader: open.reader.clone(),
                    minutes: open.hit.minutes,
                    bytes: file.bytes,
                    from,
                    part,
                    of,
                }
            })
            .collect()
    }

    /// The part that the one button is about: the one on its way, else the
    /// first that is not here, else the first there is still to hear.
    fn part_in_hand(&self, parts: &[Wanted]) -> Option<usize> {
        let on_its_way = |part: &Wanted| {
            self.getting
                .as_ref()
                .is_some_and(|getting| getting.is_for(&part.file))
        };
        let heard = |part: &Wanted| {
            self.place_of(&super::classics::shelf_id(&part.file))
                .is_some_and(|place| place.finished)
        };
        parts
            .iter()
            .position(on_its_way)
            .or_else(|| parts.iter().position(|part| !self.has_file(&part.file)))
            .or_else(|| parts.iter().position(|part| !heard(part)))
            .or(if parts.is_empty() { None } else { Some(0) })
    }

    /// What the one button of a found book's page says, if it has one yet.
    fn found_says(&self, parts: &[Wanted]) -> Option<String> {
        let open = self.adding.open.as_ref()?;
        let Some(part) = self.part_in_hand(parts).map(|nth| &parts[nth]) else {
            return open.trouble.map(|_| "Try again".to_owned());
        };
        let getting = self
            .getting
            .as_ref()
            .filter(|getting| getting.is_for(&part.file));
        let size = size_on_disk(u64::from(part.bytes));
        Some(match getting {
            Some(getting) if getting.is_running() => STOPS.to_owned(),
            Some(_) => "Resume".to_owned(),
            None if self.has_file(&part.file) => "Play".to_owned(),
            None if part.of > 1 => format!("Download part {}, {size}", part.part),
            None => format!("Download, {size}"),
        })
    }

    /// What is said under the cover of a found book.
    fn found_said(&self, parts: &[Wanted]) -> Option<Said> {
        if let Some(nth) = self.part_in_hand(parts) {
            return self.said_of(&parts[nth].file);
        }
        let open = self.adding.open.as_ref()?;
        Some(match (&open.trouble, &open.files) {
            (Some(trouble), _) => Said::trouble(trouble.advice),
            (None, None) => Said::plainly("Looking for the file."),
            (None, Some(_)) => Said::trouble(
                "LibriVox has this book only as separate chapters, which cannot be downloaded \
                 here.",
            ),
        })
    }

    pub(super) fn found_download(&self) -> bool {
        self.getting
            .as_ref()
            .is_some_and(|g| self.parts().iter().any(|p| g.is_for(&p.file)))
    }

    /// A tap on the page of a found book. Says whether it was one.
    fn on_found(&mut self, context: &mut Context, action: ActionId) -> bool {
        let parts = self.parts();
        if action == action_id(STOP) {
            self.pause_download(context);
            self.show(context);
            return true;
        }
        if action == action_id(GET) {
            match self.part_in_hand(&parts) {
                Some(nth) => self.get_or_play(context, &parts[nth]),
                None => self.ask_about(context),
            }
            self.show(context);
            return true;
        }
        let Some(nth) = (0..parts.len()).find(|nth| action == action_id(&part_action(*nth))) else {
            return false;
        };
        let part = &parts[nth];
        // As on the button of a row in the library, a small button does not
        // let go of what has arrived of another.
        let free = self
            .getting
            .as_ref()
            .is_none_or(|getting| getting.is_for(&part.file));
        if free || self.has_file(&part.file) {
            self.get_or_play(context, part);
            self.show(context);
        }
        true
    }

    fn get_or_play(&mut self, context: &mut Context, wanted: &Wanted) {
        if let Some(index) = self.index_of_file(&wanted.file) {
            self.play(context, index);
        } else {
            self.get(context, wanted.clone());
            self.keep_cover_of_fetched(context);
        }
    }

    // What is on each page.

    fn offered_classics(&self) -> Vec<usize> {
        self.offered()
            .into_iter()
            .filter_map(|offer| match offer {
                Offer::Classic(nth) => Some(nth),
                Offer::Free | Offer::Fetching => None,
            })
            .collect()
    }

    fn classic_pages(&self, context: &Context) -> Vec<std::ops::Range<usize>> {
        let count = self.offered_classics().len();
        if !self.draws_library(context) {
            let rows = self.classic_words();
            return laid_out_pages(context, &rows, |screen| self.add_top(screen));
        }
        paged(
            context.page_room(true, true),
            UNDER_FIELD + HEAD,
            GUIDE,
            count,
        )
    }

    fn hit_pages(&self, context: &Context) -> Vec<std::ops::Range<usize>> {
        let hits = self.adding.found.as_ref().map_or(&[][..], |it| &it.hits);
        if !self.draws_library(context) {
            let rows: Vec<_> = hits.iter().map(hit_words).collect();
            return laid_out_pages(context, &rows, |screen| self.results_top(screen));
        }
        let room = context.page_room(true, true);
        paged(room, UNDER_FIELD + HEAD, 0, hits.len())
    }

    fn part_pages(&self, context: &Context) -> Vec<std::ops::Range<usize>> {
        let parts = self.parts();
        if parts.len() < 2 {
            return Vec::new();
        }
        if !self.draws_library(context) {
            let rows: Vec<_> = parts.iter().map(|part| self.part_words(part)).collect();
            return laid_out_pages(context, &rows, |screen| self.found_top(screen, &parts));
        }
        let size = context.page_room(true, true);
        let said = self.found_said(&parts).is_some();
        paged(size, shelf::under_book(size, said) + HEAD, 0, parts.len())
    }

    /// The line over what was found: how many there are, and why they are
    /// not just what was asked for when they are not.
    fn found_head(&self, found: &Found) -> String {
        if self.adding.near {
            return "Nothing matches exactly. These are close.".to_owned();
        }
        let shown = found.hits.len();
        if u32::try_from(shown).unwrap_or(u32::MAX) < found.all {
            return format!("The {shown} most downloaded of {}", found.all);
        }
        match shown {
            1 => "1 audiobook".to_owned(),
            shown => format!("{shown} audiobooks"),
        }
    }

    /// What there is to say where the list would be.
    fn instead_of_hits(&self) -> Option<Said> {
        if let Some(trouble) = &self.adding.trouble {
            return Some(Said::trouble(trouble.advice));
        }
        match &self.adding.found {
            None => Some(Said::plainly("Searching LibriVox.")),
            Some(found) if found.hits.is_empty() => Some(Said::trouble(format!(
                "LibriVox has nothing with \u{201c}{}\u{201d} in its title or author.",
                self.adding.typed
            ))),
            Some(_) => None,
        }
    }

    fn part_entry(&self, nth: usize, part: &Wanted) -> Entry {
        let (state, read, get) = if self.has_file(&part.file) {
            let play = Get::Button {
                label: "Play",
                action: part_action(nth),
            };
            (None, None, play)
        } else {
            self.end_of(&part.file, part_action(nth))
        };
        // While one comes there is no button for the others.
        let waits = self.getting.is_some() && read.is_none() && !self.has_file(&part.file);
        Entry {
            title: format!("Part {}", part.part),
            author: size_on_disk(u64::from(part.bytes)),
            state: state.unwrap_or_default(),
            read,
            get: if waits { Get::Here } else { get },
            action: part_action(nth),
            ..Entry::default()
        }
    }

    fn hit_entry(nth: usize, hit: &Hit) -> Entry {
        Entry {
            title: hit.title.clone(),
            author: hit.author.clone(),
            state: long(hit),
            action: hit_action(nth),
            ..Entry::default()
        }
    }

    // The pages, drawn.

    /// Whichever of the pages here is up, drawn, or `None` to have it laid
    /// out.
    pub(super) fn drawn_adding(&mut self, context: &mut Context) -> Option<Screen> {
        if !self.stage.adds() || self.adding.entry.is_open() || !self.draws_library(context) {
            return None;
        }
        match self.stage {
            Stage::Add => self.drawn_add(context),
            Stage::Results => self.drawn_results(context),
            Stage::Found => self.drawn_found(context),
            _ => None,
        }
    }

    fn studio(&self, screen: ScreenBuilder) -> ScreenBuilder {
        screen.top_bar_action(
            super::COMPOSE,
            if self.checkpoint.is_some() {
                "Resume"
            } else {
                "Studio"
            },
        )
    }

    fn drawn_add(&mut self, context: &mut Context) -> Option<Screen> {
        let size = context.page_room(true, true);
        let colour = context.panel_shows_colour();
        let pages = self.classic_pages(context);
        self.adding.classics = self.adding.classics.min(pages.len().saturating_sub(1));
        let nth = self.adding.classics;
        let turned = (nth, pages.len());
        let entries: Vec<Entry> = self
            .offered_classics()
            .get(pages.get(nth).cloned().unwrap_or_default())?
            .iter()
            .map(|nth| self.offer_entry(Offer::Classic(*nth)))
            .collect();
        self.lend(entries.iter().map(|entry| entry.id.as_str()), colour);
        let under = if nth == 0 { GUIDE } else { 0 };
        let from = UNDER_FIELD + HEAD + under;
        let each = plan::shared(size.down() - from - foot(turned.1), entries.len());
        let rows: Vec<Part> = plan::rows(size.across, from, entries.len(), each).collect();
        let key = format!(
            "add{size:?}{colour}{turned:?}{entries:?}{}",
            self.checkpoint.is_some()
        );
        let picture = if let Some(picture) = self.placed(&key) {
            picture
        } else {
            let mut page = Drawing::new(size, colour)?;
            draw_field(&mut page, "");
            if !rows.is_empty() {
                shelf::head(&mut page, UNDER_FIELD + under, "Free classics");
                page.listed(UNDER_FIELD, turned.0, turned.1);
            }
            for (entry, part) in entries.iter().zip(&rows) {
                self.row(&mut page, *part, entry, colour);
            }
            if nth == 0 {
                for (i, (glyph, title, detail)) in (0..).zip([
                    (
                        Glyph::Terminal,
                        "Send from computer",
                        "Use Send to Kobo in the Cobalt app.",
                    ),
                    (
                        Glyph::Headphones,
                        if self.checkpoint.is_some() {
                            "Resume creation"
                        } else {
                            "Create from a topic"
                        },
                        "Uses paid accounts, including ElevenLabs.",
                    ),
                ]) {
                    let y = UNDER_FIELD + i * GUIDE / 2;
                    page.rule((EDGE, y), size.across - 2 * EDGE);
                    page.glyph((EDGE + 18, y + 44), glyph, 58, BLACK);
                    page.words((EDGE + 118, y + 22), title, Letters::Title, 37, BLACK);
                    page.words((EDGE + 118, y + 78), detail, Letters::Plain, 29, BLACK);
                    page.words(
                        (size.across - EDGE - 35, y + 36),
                        "›",
                        Letters::Plain,
                        48,
                        BLACK,
                    );
                }
                page.rule((EDGE, UNDER_FIELD + under), size.across - 2 * EDGE);
            }
            self.put_down(context, key, page)?
        };
        let mut links = self.turning();
        links.extend(shelf::row_links(size, entries.iter().zip(&rows)));
        links.push(Drawing::link(size, field_part(size), action_id(FIELD)));
        links.extend(turn_links(size, turned));
        if nth == 0 {
            for (i, action) in (0..).zip(["send-audio", super::COMPOSE]) {
                links.push(Drawing::link(
                    size,
                    Part::new(
                        EDGE,
                        UNDER_FIELD + i * GUIDE / 2,
                        size.across - 2 * EDGE,
                        GUIDE / 2,
                    ),
                    action_id(action),
                ));
            }
        }
        let screen = ScreenBuilder::new("audiobook-add")
            .top_bar("Add audiobooks")
            .owns_back(true)
            .places(Place::Library)
            .full_bleed_picture(picture, 500)
            .picture_links(links)
            .page_turns(BACK, NEXT);
        let screen = if self.adding.send_guide {
            screen.dialog("Send from computer", "close-guide", |s| {
                s.text(shelf::GUIDE)
            })
        } else {
            screen
        };
        Some(screen.build())
    }

    fn drawn_results(&mut self, context: &mut Context) -> Option<Screen> {
        let size = context.page_room(true, true);
        let colour = context.panel_shows_colour();
        let pages = self.hit_pages(context);
        self.adding.page = self.adding.page.min(pages.len().saturating_sub(1));
        let nth = self.adding.page;
        let turned = (nth, pages.len());
        let instead = self.instead_of_hits();
        let found = self.adding.found.as_ref();
        let entries: Vec<Entry> = pages
            .get(nth)
            .cloned()
            .unwrap_or_default()
            .filter_map(|nth| Some(Self::hit_entry(nth, found?.hits.get(nth)?)))
            .collect();
        let head = found.map_or_else(String::new, |found| self.found_head(found));
        let from = UNDER_FIELD + HEAD;
        let each = plan::shared(size.down() - from - foot(turned.1), entries.len());
        let rows: Vec<Part> = plan::rows(size.across, from, entries.len(), each).collect();
        let again = self.adding.trouble.is_some();
        let button = Part::new(EDGE, UNDER_FIELD + 128, 240, 84);
        let typed = &self.adding.typed;
        let key = format!("results{size:?}{colour}{typed}{instead:?}{head}{turned:?}{entries:?}");
        let picture = if let Some(picture) = self.placed(&key) {
            picture
        } else {
            let mut page = Drawing::new(size, colour)?;
            draw_field(&mut page, typed);
            if let Some(said) = &instead {
                let ink = if said.matters { BLACK } else { QUIET };
                let room = size.across - 2 * EDGE;
                let at = (EDGE, UNDER_FIELD + 28);
                page.lines(at, &said.words, Letters::Plain, 29, (room, 38), 2, ink);
                if again {
                    page.button(button, "Try again", 31, Some(shelf::accent(colour)));
                }
            } else {
                shelf::head(&mut page, UNDER_FIELD, &head);
                page.listed(UNDER_FIELD, turned.0, turned.1);
            }
            for (entry, part) in entries.iter().zip(&rows) {
                shelf::plain_row(&mut page, *part, entry, colour);
            }
            self.put_down(context, key, page)?
        };
        let mut links = self.turning();
        links.extend(shelf::row_links(size, entries.iter().zip(&rows)));
        links.push(Drawing::link(size, field_part(size), action_id(FIELD)));
        if again {
            links.push(Drawing::link(size, button, action_id(AGAIN)));
        }
        links.extend(turn_links(size, turned));
        Some(
            ScreenBuilder::new("audiobook-results")
                .top_bar("Search LibriVox")
                .owns_back(true)
                .places(Place::Library)
                .full_bleed_picture(picture, 500)
                .picture_links(links)
                .page_turns(BACK, NEXT)
                .build(),
        )
    }

    fn drawn_found(&mut self, context: &mut Context) -> Option<Screen> {
        let size = context.page_room(true, true);
        let colour = context.panel_shows_colour();
        let parts = self.parts();
        let pages = self.part_pages(context);
        if let Some(open) = &mut self.adding.open {
            open.page = open.page.min(pages.len().saturating_sub(1));
        }
        let open = self.adding.open.as_ref()?;
        let says = self.found_says(&parts);
        let said = self.found_said(&parts);
        let turned = (open.page, pages.len());
        // A book in parts has those under it, and one that is whole has what
        // else was found.
        let (head, entries) = match pages.get(open.page) {
            Some(shown) => (
                format!("In {} parts", parts.len()),
                shown
                    .clone()
                    .map(|nth| self.part_entry(nth, &parts[nth]))
                    .collect(),
            ),
            None => (
                "More from this search".to_owned(),
                self.others_found(&open.hit, size, said.is_some()),
            ),
        };
        let label = says.as_deref().unwrap_or_default();
        let mut page = Drawing::new(size, colour)?;
        let at = BookPlan::of(
            &page,
            &open.block(),
            label,
            said.is_some(),
            (entries.len(), foot(turned.1)),
        );
        let art = open.cover.as_ref().map(|cover| (cover.width, cover.height));
        let (hit, read) = (&open.hit, open.read());
        let key = format!(
            "found{size:?}{colour}{hit:?}{read}{says:?}{said:?}{turned:?}{art:?}{entries:?}"
        );
        let picture = if let Some(picture) = self.placed(&key) {
            picture
        } else {
            let what = NowPlaying {
                part: &read,
                ..open.block()
            };
            Self::draw_book(&mut page, &at, &what, says.as_deref(), said.as_ref());
            if !entries.is_empty() {
                shelf::head(&mut page, at.head, &head);
                page.listed(at.head, turned.0, turned.1);
            }
            for (entry, part) in entries.iter().zip(&at.rows) {
                shelf::plain_row(&mut page, *part, entry, colour);
            }
            self.put_down(context, key, page)?
        };
        let mut links = self.turning();
        links.extend(shelf::row_links(size, entries.iter().zip(&at.rows)));
        if let Some(says) = &says {
            let does = if says == STOPS { STOP } else { GET };
            links.push(Drawing::link(size, at.button, action_id(does)));
        }
        links.extend(turn_links(size, turned));
        Some(
            ScreenBuilder::new("audiobook-found")
                .top_bar("LibriVox")
                .owns_back(true)
                .places(Place::Library)
                .full_bleed_picture(picture, 500)
                .picture_links(links)
                .page_turns(BACK, NEXT)
                .build(),
        )
    }

    /// What was found besides this one, from the one after it on, as many as
    /// go under it.
    fn others_found(&self, hit: &Hit, size: Room, said: bool) -> Vec<Entry> {
        let hits = self.adding.found.as_ref().map_or(&[][..], |it| &it.hits);
        let from = hits
            .iter()
            .position(|other| other.item == hit.item)
            .map_or(0, |at| at + 1);
        (from..hits.len())
            .chain(0..from.saturating_sub(1))
            .take(plan::under(size, shelf::under_book(size, said)))
            .map(|nth| Self::hit_entry(nth, &hits[nth]))
            .collect()
    }

    // The same pages laid out, for large text and for a reader on its side.

    fn classic_words(&self) -> Vec<(String, String)> {
        self.offered_classics()
            .into_iter()
            .map(|nth| {
                let entry = self.offer_entry(Offer::Classic(nth));
                (entry.title, entry.author)
            })
            .collect()
    }

    fn part_words(&self, part: &Wanted) -> (String, String) {
        let size = size_on_disk(u64::from(part.bytes));
        let state = if self.has_file(&part.file) {
            "Play".to_owned()
        } else {
            self.getting_says(&part.file).map_or(size, |(said, _)| said)
        };
        (format!("Part {}", part.part), state)
    }

    fn add_top(&self, screen: ScreenBuilder) -> ScreenBuilder {
        let screen = screen
            .field(FIELD, "", "Search LibriVox by title or author")
            .section("Add your own audiobooks")
            .text(shelf::GUIDE);
        if self.offered_classics().is_empty() {
            return screen;
        }
        screen.section("Well-known books")
    }

    fn results_top(&self, screen: ScreenBuilder) -> ScreenBuilder {
        let screen = screen.field(FIELD, &self.adding.typed, "Title or author");
        match (self.instead_of_hits(), &self.adding.found) {
            (Some(said), _) => screen.text(drawable(&said.words)),
            (None, Some(found)) => screen.section(self.found_head(found)),
            (None, None) => screen,
        }
    }

    fn found_top(&self, screen: ScreenBuilder, parts: &[Wanted]) -> ScreenBuilder {
        let Some(open) = &self.adding.open else {
            return screen;
        };
        let mut screen = screen
            .heading(drawable(&open.hit.title))
            .text(drawable(&open.hit.author));
        let read = open.read();
        if !read.is_empty() {
            screen = screen.secondary(drawable(&read));
        }
        let says = self.found_says(parts);
        if let Some(nth) = self.part_in_hand(parts) {
            let part = &parts[nth];
            return self.download_controls(screen, &part.file, part.bytes, says);
        }
        if let Some(said) = self.found_said(parts) {
            screen = screen.text(said.words);
        }
        match says {
            Some(says) => screen.primary_button(GET, says),
            None => screen,
        }
    }

    pub(super) fn adding_screen(&self, context: &Context) -> Screen {
        let (name, title) = match self.stage {
            Stage::Results => ("audiobook-results", "Search LibriVox"),
            Stage::Found => ("audiobook-found", "LibriVox"),
            _ => ("audiobook-add", "Add audiobooks"),
        };
        let screen = ScreenBuilder::new(name).top_bar(title).owns_back(true);
        if self.adding.entry.is_open() {
            return screen
                .text_entry(&self.adding.entry, "Title or author", "Search")
                .build();
        }
        let screen = if self.stage == Stage::Add {
            self.studio(screen)
        } else {
            screen
        };
        let screen = screen.places(Place::Library);
        let row = |action: String, words: (String, String)| {
            (
                action,
                drawable(&words.0).into_owned(),
                drawable(&words.1).into_owned(),
                RowLead::from(Glyph::Headphones),
            )
        };
        let (screen, pages, at, rows): (_, _, _, Vec<_>) = match self.stage {
            Stage::Results => {
                let hits = self.adding.found.as_ref().map_or(&[][..], |it| &it.hits);
                let mut screen = self.results_top(screen);
                if self.adding.trouble.is_some() {
                    screen = screen.primary_button(AGAIN, "Try again");
                }
                let rows = hits.iter().enumerate();
                (
                    screen,
                    self.hit_pages(context),
                    self.adding.page,
                    rows.map(|(nth, hit)| row(hit_action(nth), hit_words(hit)))
                        .collect(),
                )
            }
            Stage::Found => {
                let parts = self.parts();
                let rows = parts.iter().enumerate();
                (
                    self.found_top(screen, &parts),
                    self.part_pages(context),
                    self.adding.open.as_ref().map_or(0, |open| open.page),
                    rows.map(|(nth, part)| row(part_action(nth), self.part_words(part)))
                        .collect(),
                )
            }
            _ => {
                let names = self.offered_classics().into_iter();
                let rows = names.zip(self.classic_words());
                (
                    self.add_top(screen),
                    self.classic_pages(context),
                    self.adding.classics,
                    rows.map(|(nth, words)| row(super::classics::classic_action(nth), words))
                        .collect(),
                )
            }
        };
        let at = at.min(pages.len().saturating_sub(1));
        let shown = pages.get(at).cloned().unwrap_or_default();
        let mut screen = screen;
        if !shown.is_empty() {
            screen = screen.rows(rows.into_iter().skip(shown.start).take(shown.len()));
        }
        if pages.len() > 1 {
            screen = screen.page_turns(BACK, NEXT).page_position(
                u16::try_from(at + 1).unwrap_or(u16::MAX),
                u16::try_from(pages.len()).unwrap_or(u16::MAX),
            );
        }
        screen.build()
    }
}

/// How long it takes to hear, if that is known.
fn long(hit: &Hit) -> String {
    match hit.minutes {
        0 => String::new(),
        minutes => span(minutes.saturating_mul(60_000)),
    }
}

/// What a laid out row says of what was found: its title, and under that its
/// author and length.
fn hit_words(hit: &Hit) -> (String, String) {
    let long = long(hit);
    let under = match (hit.author.is_empty(), long.is_empty()) {
        (false, false) => format!("{}, {long}", hit.author),
        (true, _) => long,
        (false, true) => hit.author.clone(),
    };
    (hit.title.clone(), under)
}

/// Which rows go on each laid out page, under what `top` puts at the head of
/// it: as many as the layout itself has room for.
fn laid_out_pages(
    context: &Context,
    rows: &[(String, String)],
    top: impl Fn(ScreenBuilder) -> ScreenBuilder,
) -> Vec<std::ops::Range<usize>> {
    let metrics = context.metrics();
    let fits = |shown: &[(String, String)]| {
        let screen = top(ScreenBuilder::new("audiobook-measured")
            .top_bar("Audiobooks")
            .places(Place::Library))
        .rows(shown.iter().enumerate().map(|(nth, (title, under))| {
            (
                format!("measured-{nth}"),
                drawable(title).into_owned(),
                drawable(under).into_owned(),
                RowLead::from(Glyph::Headphones),
            )
        }))
        .page_turns(BACK, NEXT)
        .page_position(1, 2)
        .build();
        screen.validate(&metrics).is_empty()
    };
    let mut pages = Vec::new();
    let mut from = 0;
    while from < rows.len() {
        let mut to = from + 1;
        while to < rows.len() && fits(&rows[from..=to]) {
            to += 1;
        }
        pages.push(from..to);
        from = to;
    }
    pages
}

#[cfg(test)]
#[path = "adding_tests.rs"]
mod tests;
