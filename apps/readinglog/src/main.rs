//! Reading Log: the paper books an owner has read, is reading and wants to
//! read.
//!
//! Books on paper are the ones the reader knows nothing about, so this is a
//! list the owner keeps by hand or brings over from Goodreads or `StoryGraph`.
//! It dates what it is told and counts nothing that was not asked for.

mod catalog;
mod columns;
mod csv;
mod day;
mod import;
mod keep;
mod log;
mod reviews;
mod screens;
mod sent;
mod spines;

use day::{Day, Part};
use keep::{Keeper, Open, Place, Record, PLACE_KEY};
use kobo_sdk::exports::{Export, Format};
use kobo_sdk::failure::{Problem, Service};
use kobo_sdk::keyboard::{TextEntry, Typing};
use kobo_sdk::{
    action_id, ActionId, Context, KoboApp, Navigator, StoreResult, TaskId, TaskOutcome, TilePicture,
};
use log::{Book, Log, Reading, Shelf};
use std::collections::VecDeque;
use std::process::ExitCode;

const TABS: [(&str, &str); 4] = [
    ("tab-reading", "Reading"),
    ("tab-to-read", "To read"),
    ("tab-finished", "Finished"),
    ("tab-years", "Years"),
];
const TAB_FINISHED: usize = 2;

/// How the log stands between being asked for and being whole.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
enum Load {
    #[default]
    Place,
    /// The place was damaged, so the records are being counted instead.
    Counting,
    /// The records still to be read, the first of them asked for.
    Records(VecDeque<Record>),
    Ready,
    /// The reader refused to give the log up. Nothing is written until it
    /// does, or the empty log on screen would replace the real one.
    Refused(String),
}

/// The screens over the shelf.
#[derive(Clone, Debug, Eq, PartialEq)]
enum View {
    Shelf,
    Book(u32),
    /// What the owner wrote about it at length.
    Review(u32),
    /// What kind of copy to save for the computer.
    Copy,
    /// Every time a book was read, for one read more than once.
    Readings(u32),
    When(When),
    /// Looking for a book in the log and on Open Library.
    Looking,
    /// Writing a book in by hand.
    ByHand {
        title: String,
        author: String,
    },
    /// Which shelf a book not yet in the log goes on.
    Shelve(Box<Book>),
    Year(u16),
    Sent,
}

/// A date being set.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
struct When {
    book: u32,
    reading: usize,
    /// The finish rather than the start.
    finish: bool,
    draft: Day,
    /// Whether the date as it stands was refused.
    refused: bool,
}

/// What the keyboard is open for.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Ask {
    Words,
    HandTitle,
    HandAuthor,
    Title(u32),
    Author(u32),
    Pages(u32),
    Note(u32),
    Goal(u16),
}

/// What Open Library has said about the words on screen.
#[derive(Debug, Default)]
enum Answer {
    #[default]
    None,
    Asked(TaskId),
    Found(Vec<Book>),
    Failed(Problem),
}

#[derive(Default)]
struct App {
    log: Log,
    load: Load,
    keeper: Keeper,
    place: Place,
    nav: Option<Navigator<View>>,
    entry: TextEntry,
    ask: Option<Ask>,
    menu_open: bool,
    removing: bool,
    /// The words last looked for, in the log and on Open Library.
    words: String,
    answer: Answer,
    /// The page of the screen standing over the shelf.
    page: usize,
    /// How many pages the list or shelf on screen came to, for the page
    /// turns to stop at.
    page_count: usize,
    /// The year's shelf as last drawn, and what it was drawn from.
    art: Option<(screens::ArtKey, TilePicture)>,
    /// Counts changes to the log, so a drawn shelf knows when it is old.
    revision: u64,
    sent: sent::Inbox,
    export: Option<Export>,
    /// What the last step did, said once.
    done: Option<String>,
}

impl App {
    fn view(&self) -> &View {
        self.nav.as_ref().map_or(&View::Shelf, |nav| nav.current())
    }

    fn open(&mut self, view: View) {
        self.page = 0;
        self.menu_open = false;
        self.nav
            .get_or_insert_with(|| Navigator::new(View::Shelf))
            .push(view);
    }

    fn change_view(&mut self, view: View) {
        if let Some(nav) = &mut self.nav {
            if nav.can_go_back() {
                nav.replace(view);
            }
        }
    }

    fn back(&mut self) {
        self.menu_open = false;
        self.page = 0;
        if let Some(nav) = &mut self.nav {
            let _root = nav.back();
        }
    }

    fn home(&mut self) {
        self.page = 0;
        self.menu_open = false;
        self.nav = None;
    }

    fn is_ready(&self) -> bool {
        self.load == Load::Ready
    }

    /// Marks a book as changed, to be written.
    fn touched(&mut self, id: u32) {
        self.revision += 1;
        self.keeper.change(Record::Books(log::record_of(id)));
    }

    /// Writes whatever is waiting, one record at a time.
    fn flush(&mut self, context: &mut Context) {
        if !self.is_ready() {
            return;
        }
        for record in self.log.reviews.take_changed() {
            self.keeper.change(Record::Reviews(record));
        }
        self.place.records = self.log.records();
        self.place.reviews = self.log.reviews.records();
        self.place.open = match self.view() {
            View::Book(id) | View::Readings(id) | View::Review(id) => Open::Book(*id),
            View::When(when) => Open::Book(when.book),
            View::Year(year) => Open::Year(*year),
            View::Looking => Open::Looking(self.words.clone()),
            View::Shelf | View::ByHand { .. } | View::Shelve(_) | View::Copy | View::Sent => {
                Open::Nothing
            }
        };
        if let Ok(bytes) = self.place.encode() {
            self.keeper.set_place(bytes);
        }
        if let Some((key, bytes)) = self.keeper.next(&self.log) {
            context.store().save(key, bytes);
        }
    }

    fn show(&mut self, context: &mut Context) {
        self.flush(context);
        let screen = self.screen(context);
        context.set_screen(screen);
    }

    fn start_loading(&mut self, context: &mut Context) {
        self.load = Load::Place;
        context.store().load(PLACE_KEY);
    }

    fn read_next(&mut self, context: &mut Context) {
        let Load::Records(left) = &self.load else {
            return;
        };
        if let Some(record) = left.front() {
            context.store().load(record.key());
            return;
        }
        self.load = Load::Ready;
        self.restore_place(context);
        self.look_for_sent(context);
    }

    /// Takes the record that was asked for. One that cannot be read is
    /// closed, so what is left of it is never written over.
    fn take_record(&mut self, record: Record, value: Result<Option<Vec<u8>>, String>) {
        let bytes = match value {
            Ok(None) => return,
            Ok(Some(bytes)) => Some(bytes),
            Err(_) => None,
        };
        match record {
            Record::Books(number) => match bytes.map(|bytes| log::decode_record(&bytes)) {
                Some(Ok(books)) => self.log.restore(books),
                _ => self.log.close(number),
            },
            Record::Reviews(number) => {
                let whole =
                    bytes.is_some_and(|bytes| self.log.reviews.restore(number, &bytes).is_ok());
                if !whole {
                    self.log.reviews.close(number);
                }
            }
        }
    }

    /// Opens the screen the owner left, if what it showed is still there.
    fn restore_place(&mut self, context: &mut Context) {
        match self.place.open.clone() {
            Open::Book(id) if self.log.get(id).is_some() => self.open(View::Book(id)),
            Open::Year(year) if !self.log.finished_in(year).is_empty() => {
                self.open(View::Year(year));
            }
            Open::Looking(words) if !words.is_empty() => {
                self.words = words;
                self.open(View::Looking);
                context.store().load(keep::FOUND_KEY);
            }
            _ => {}
        }
    }

    fn type_into(&mut self, ask: Ask, initial: String) {
        self.entry = if matches!(ask, Ask::Pages(_) | Ask::Goal(_)) {
            TextEntry::new().numeric()
        } else {
            TextEntry::new()
        };
        self.entry.open_with(initial);
        self.ask = Some(ask);
        self.menu_open = false;
    }

    fn look_up(&mut self, context: &mut Context) {
        // One search is out at a time. Its answer frees the next.
        if matches!(self.answer, Answer::Asked(_)) {
            return;
        }
        let words = self.words.clone();
        self.answer = context
            .spawn(catalog::search(&words))
            .map_or(Answer::None, Answer::Asked);
    }

    fn typed(&mut self, context: &mut Context, text: String) {
        let Some(ask) = self.ask.take() else {
            return;
        };
        match ask {
            Ask::Words => {
                self.words = text.chars().take(120).collect();
                if let Answer::Asked(task) = self.answer {
                    context.cancel(task);
                }
                self.answer = Answer::None;
                self.page = 0;
                if *self.view() != View::Looking {
                    self.open(View::Looking);
                }
                self.look_up(context);
            }
            Ask::HandTitle | Ask::HandAuthor => {
                if let View::ByHand { title, author } = self.view().clone() {
                    self.change_view(if ask == Ask::HandTitle {
                        View::ByHand {
                            title: text,
                            author,
                        }
                    } else {
                        View::ByHand {
                            title,
                            author: text,
                        }
                    });
                }
            }
            Ask::Title(id) => self.edit(id, |book| book.set_title(&text)),
            Ask::Author(id) => self.edit(id, |book| book.set_author(&text)),
            Ask::Note(id) => self.edit(id, |book| book.set_note(&text)),
            Ask::Pages(id) => match text.parse::<u16>() {
                Ok(pages) if pages > 0 => self.edit(id, |book| book.pages = Some(pages)),
                _ => self.done = Some("A page count is a number up to 65,535.".to_owned()),
            },
            Ask::Goal(year) => match text.parse::<u32>() {
                Ok(books) if (1..=9999).contains(&books) => {
                    self.place.goals.insert(year, books);
                }
                _ => self.done = Some("A goal is a number of books, up to 9,999.".to_owned()),
            },
        }
    }

    fn edit(&mut self, id: u32, change: impl FnOnce(&mut Book)) {
        if let Some(book) = self.log.get_mut(id) {
            let before = book.clone();
            change(book);
            if *book != before {
                self.touched(id);
            }
        }
    }

    /// Puts a found or written-in book in the log and opens it.
    fn shelve(&mut self, mut book: Book, to: Shelf) {
        let today = Day::today();
        book.added = today;
        if to == Shelf::Reading {
            book.move_to(to, today);
        } else {
            book.shelf = to;
        }
        let Some(id) = self.log.add(book) else {
            self.done = Some(format!(
                "The log is full at {}.",
                log::counted(u32::try_from(log::MAX_BOOKS).unwrap_or(u32::MAX), "book")
            ));
            return;
        };
        self.touched(id);
        self.home();
        self.open(View::Book(id));
        // A book added as finished was most likely read some other day, so
        // the day is asked for rather than taken to be today.
        if to == Shelf::Finished {
            self.set_date(id, 0, true);
        }
    }

    fn set_date(&mut self, book: u32, reading: usize, finish: bool) {
        let Some(today) = Day::today() else {
            self.done =
                Some("The reader does not know what day it is. Join Wi-Fi to set it.".to_owned());
            return;
        };
        let kept = self
            .log
            .get(book)
            .and_then(|book| book.readings.get(reading))
            .and_then(|kept| if finish { kept.finished } else { kept.started });
        self.open(View::When(When {
            book,
            reading,
            finish,
            draft: kept.unwrap_or(today),
            refused: false,
        }));
    }

    /// Writes the date on screen into the log, or takes it out with `None`.
    fn save_date(&mut self, mut when: When, date: Option<Day>) {
        let mut reading = self
            .log
            .get(when.book)
            .and_then(|book| book.readings.get(when.reading))
            .copied()
            .unwrap_or_default();
        if when.finish {
            reading.finished = date;
        } else {
            reading.started = date;
        }
        if let Reading {
            started: Some(started),
            finished: Some(finished),
        } = reading
        {
            if finished.surely_before(started) {
                when.refused = true;
                self.change_view(View::When(when));
                return;
            }
        }
        self.edit(when.book, |book| {
            match book.readings.get_mut(when.reading) {
                Some(kept) => *kept = reading,
                None => book.readings.push(reading),
            }
            // A reading with neither date says nothing the shelf does not.
            book.readings.retain(|kept| *kept != Reading::default());
        });
        self.back();
    }

    fn step_date(&mut self, action: ActionId) -> bool {
        let View::When(mut when) = *self.view() else {
            return false;
        };
        let Some(today) = Day::today() else {
            return false;
        };
        let steps = [
            ("year", Part::Year),
            ("month", Part::Month),
            ("day", Part::Day),
        ];
        for (name, part) in steps {
            for (way, up) in [("less", false), ("more", true)] {
                if action == action_id(&format!("{name}-{way}")) {
                    when.draft = when.draft.stepped(part, up, today);
                    when.refused = false;
                    self.change_view(View::When(when));
                    return true;
                }
            }
        }
        if action == action_id("when-today") || action == action_id("when-yesterday") {
            when.draft = if action == action_id("when-today") {
                today
            } else {
                today.yesterday()
            };
            self.save_date(when, Some(when.draft));
        } else if action == action_id("when-save") {
            self.save_date(when, Some(when.draft));
        } else if action == action_id("when-none") {
            self.save_date(when, None);
        } else {
            return false;
        }
        true
    }

    /// The controls on a book's own page. Returns whether this was one.
    fn act_on_book(&mut self, id: u32, action: ActionId) -> bool {
        let Some(book) = self.log.get(id).cloned() else {
            return false;
        };
        let latest = book.readings.len().saturating_sub(1);
        if let Some(shelf) = Shelf::ALL
            .into_iter()
            .find(|shelf| action == action_id(screens::shelf_action(*shelf)))
        {
            self.edit(id, |book| book.move_to(shelf, Day::today()));
        } else if action == action_id("started") {
            self.set_date(id, latest, false);
        } else if action == action_id("finished") {
            self.set_date(id, latest, true);
        } else if action == action_id("rate-less") {
            // Half stars: an imported quarter goes to the half below it.
            self.edit(id, |book| {
                book.rating = book.rating.saturating_sub(1) / 2 * 2;
            });
        } else if action == action_id("rate-more") {
            self.edit(id, |book| {
                book.rating = ((book.rating / 2 + 1) * 2).min(log::FULL_RATING);
            });
        } else if action == action_id("note") {
            self.type_into(Ask::Note(id), book.note);
        } else if action == action_id("edit-title") {
            self.type_into(Ask::Title(id), book.title);
        } else if action == action_id("edit-author") {
            self.type_into(Ask::Author(id), book.author);
        } else if action == action_id("edit-pages") {
            let pages = book.pages.map(|pages| pages.to_string());
            self.type_into(Ask::Pages(id), pages.unwrap_or_default());
        } else if action == action_id("clear-note") {
            self.edit(id, |book| book.note.clear());
        } else if action == action_id("review") {
            self.open(View::Review(id));
        } else if action == action_id("readings") {
            self.open(View::Readings(id));
        } else if action == action_id("remove") {
            self.removing = true;
        } else if action == action_id("remove-yes") {
            self.removing = false;
            if self.log.remove(id) {
                self.touched(id);
                self.back();
                self.done = Some(format!(
                    "{} is out of the log.",
                    kobo_sdk::drawable(&book.title)
                ));
            }
        } else if action == action_id("remove-no") {
            self.removing = false;
        } else {
            return false;
        }
        self.menu_open = false;
        true
    }

    fn act_on_year(&mut self, year: u16, action: ActionId) -> bool {
        if action == action_id("goal") {
            let goal = self.place.goals.get(&year).map(ToString::to_string);
            self.type_into(Ask::Goal(year), goal.unwrap_or_default());
        } else if action == action_id("no-goal") {
            self.place.goals.remove(&year);
            self.menu_open = false;
        } else {
            return false;
        }
        true
    }

    fn act_on_new(&mut self, context: &mut Context, action: ActionId) -> bool {
        match self.view().clone() {
            View::Looking => {
                if action == action_id("words") {
                    let words = self.words.clone();
                    self.type_into(Ask::Words, words);
                    return true;
                }
                if action == action_id("ask-again") {
                    self.look_up(context);
                    return true;
                }
                if action == action_id("by-hand") {
                    let title = self.words.clone();
                    self.open(View::ByHand {
                        title,
                        author: String::new(),
                    });
                    return true;
                }
                let chosen = match &self.answer {
                    Answer::Found(books) => books
                        .iter()
                        .enumerate()
                        .find(|(index, _)| action == action_id(&format!("found-{index}")))
                        .map(|(_, book)| book.clone()),
                    _ => None,
                };
                if let Some(book) = chosen {
                    self.open(View::Shelve(Box::new(book)));
                    return true;
                }
            }
            View::ByHand { title, author } => {
                if action == action_id("hand-title") {
                    self.type_into(Ask::HandTitle, title);
                    return true;
                }
                if action == action_id("hand-author") {
                    self.type_into(Ask::HandAuthor, author);
                    return true;
                }
                let book = Book::new(&title, &author);
                if action == action_id("hand-next") && !book.title.is_empty() {
                    self.open(View::Shelve(Box::new(book)));
                    return true;
                }
            }
            View::Shelve(book) => {
                for (name, shelf) in screens::NEW_SHELVES {
                    if action == action_id(name) {
                        self.shelve(*book, shelf);
                        return true;
                    }
                }
            }
            _ => {}
        }
        false
    }

    /// Tabs, page turns and what else is the same on every list.
    fn move_about(&mut self, action: ActionId) -> bool {
        if let Some(tab) = TABS.iter().position(|(name, _)| action == action_id(name)) {
            self.home();
            if tab == self.place.tab {
                self.place.pages[tab] = 0;
            }
            self.place.tab = tab;
            return true;
        }
        if action == action_id("previous") || action == action_id("next") {
            self.turn(action == action_id("next"));
            return true;
        }
        if action == action_id("sort-latest") || action == action_id("sort-title") {
            self.place.by_title = action == action_id("sort-title");
            self.place.pages = [0; 4];
            self.menu_open = false;
            return true;
        }
        if action == action_id("menu") {
            self.menu_open = !self.menu_open;
            return true;
        }
        if action == action_id("add") {
            self.type_into(Ask::Words, String::new());
            return true;
        }
        if let Some(id) = self
            .log
            .books()
            .iter()
            .map(|book| book.id)
            .find(|id| action == action_id(&screens::book_action(*id)))
        {
            self.open(View::Book(id));
            return true;
        }
        if let Some(year) = self
            .log
            .years()
            .iter()
            .map(|total| total.year)
            .find(|year| action == action_id(&format!("year-{year}")))
        {
            self.open(View::Year(year));
            return true;
        }
        false
    }

    fn turn(&mut self, forward: bool) {
        let last = self.page_count.saturating_sub(1);
        let page = if *self.view() == View::Shelf {
            &mut self.place.pages[self.place.tab]
        } else {
            &mut self.page
        };
        *page = if forward {
            (*page + 1).min(last)
        } else {
            (*page).min(last).saturating_sub(1)
        };
    }

    fn save_a_copy(&mut self, context: &mut Context, as_columns: bool) {
        // The computer is told what kind of file it is getting, and CSV is
        // not one of the kinds there are. It is plain text, so it goes as
        // that.
        let (title, format, text) = if as_columns {
            ("Reading log CSV", Format::Text, columns::csv(&self.log))
        } else {
            (
                "Reading log",
                Format::Markdown,
                keep::markdown(&self.log, Day::today()),
            )
        };
        match Export::new(title, format, text.into_bytes()) {
            Ok(mut export) => {
                export.begin(context);
                self.export = Some(export);
            }
            Err(why) => self.done = Some(why),
        }
    }

    fn go_back(&mut self) {
        if self.menu_open {
            self.menu_open = false;
        } else if self.removing {
            self.removing = false;
        } else if self.export.is_some() {
            self.export = None;
        } else {
            self.back();
        }
    }

    fn act(&mut self, context: &mut Context, action: ActionId) {
        if action == ActionId::BACK {
            self.go_back();
            return;
        }
        if let Some(export) = &mut self.export {
            if action == action_id("export-confirm") || action == action_id("export-retry") {
                export.begin(context);
            }
            return;
        }
        if action == action_id("save-again") {
            self.keeper.retry();
            return;
        }
        if action == action_id("load-again") {
            self.start_loading(context);
            return;
        }
        if !self.is_ready() {
            return;
        }
        if action == action_id("copy") {
            self.open(View::Copy);
            return;
        }
        if action == action_id("copy-markdown") || action == action_id("copy-csv") {
            self.save_a_copy(context, action == action_id("copy-csv"));
            return;
        }
        if self.act_on_sent(context, action) || self.step_date(action) {
            return;
        }
        match self.view().clone() {
            View::Book(id) if self.act_on_book(id, action) => return,
            View::Readings(id) => {
                let count = self.log.get(id).map_or(0, |book| book.readings.len());
                for reading in 0..count {
                    for (name, finish) in [("start", false), ("finish", true)] {
                        if action == action_id(&format!("{name}-{reading}")) {
                            self.set_date(id, reading, finish);
                            return;
                        }
                    }
                }
            }
            View::Year(year) if self.act_on_year(year, action) => return,
            _ => {}
        }
        if self.act_on_new(context, action) {
            return;
        }
        self.move_about(action);
    }
}

impl KoboApp for App {
    fn on_start(&mut self, context: &mut Context) {
        self.start_loading(context);
        self.show(context);
    }

    fn on_foreground(&mut self, context: &mut Context) {
        self.look_for_sent(context);
        self.show(context);
    }

    fn can_suspend(&self) -> bool {
        self.keeper.is_settled()
    }

    fn on_page_turn(&mut self, context: &mut Context, forward: bool) {
        if self.export.is_none() && !self.entry.is_open() {
            self.turn(forward);
            self.show(context);
        }
    }

    fn on_action(&mut self, context: &mut Context, action: ActionId) {
        self.done = None;
        if let Some(typing) = self.entry.handle(action) {
            if let Typing::Submitted(text) = typing {
                self.typed(context, text);
            } else if matches!(typing, Typing::Cancelled) {
                self.ask = None;
            }
        } else {
            self.act(context, action);
        }
        self.show(context);
    }

    fn on_task(&mut self, context: &mut Context, task: TaskId, outcome: TaskOutcome) {
        if !matches!(self.answer, Answer::Asked(asked) if asked == task) {
            return;
        }
        let service = Service::new("Open Library");
        self.answer = if let Some(problem) = service.problem(&outcome) {
            Answer::Failed(problem)
        } else if let TaskOutcome::Completed(bytes) = outcome {
            match catalog::results(&bytes) {
                Some(books) => {
                    if let Some(kept) = keep::found(&self.words, &bytes) {
                        context.store().save(keep::FOUND_KEY, kept);
                    }
                    Answer::Found(books)
                }
                None => Answer::Failed(service.explain(kobo_sdk::TaskError::Unreachable)),
            }
        } else {
            Answer::None
        };
        if *self.view() == View::Looking && !self.entry.is_open() {
            self.show(context);
        }
    }

    fn on_load(&mut self, context: &mut Context, key: &str, result: StoreResult) {
        let value = match result {
            StoreResult::Loaded { value, .. } => Ok(value),
            StoreResult::Denied(why) => Err(why.to_string()),
            _ => return,
        };
        if key == keep::FOUND_KEY {
            // The results the owner was looking through, unless they have
            // asked for something else since.
            let books = value
                .ok()
                .flatten()
                .and_then(|kept| catalog::results(keep::found_for(&self.words, &kept)?));
            if let (Some(books), Answer::None) = (books, &self.answer) {
                self.answer = Answer::Found(books);
                self.show(context);
            }
            return;
        }
        if key == PLACE_KEY {
            match value {
                Ok(None) => self.load = Load::Records(VecDeque::new()),
                Ok(Some(bytes)) => match Place::decode(&bytes) {
                    Ok(place) => {
                        self.load = Load::Records(Record::all(place.records, place.reviews));
                        self.place = place;
                        self.keeper.found_place(bytes);
                    }
                    Err(kobo_state::record::Error::NewerVersion) => {
                        self.load = Load::Refused(
                            "A newer version of this app wrote it. Update Reading Log in the Store."
                                .to_owned(),
                        );
                    }
                    Err(_) => {
                        self.load = Load::Counting;
                        context.store().list();
                    }
                },
                Err(why) => self.load = Load::Refused(format!("The reader said: {why}.")),
            }
        } else {
            let Load::Records(left) = &mut self.load else {
                return;
            };
            let Some(record) = Record::from_key(key).filter(|asked| left.front() == Some(asked))
            else {
                return;
            };
            left.pop_front();
            self.take_record(record, value);
        }
        self.read_next(context);
        if !matches!(self.load, Load::Records(_)) {
            self.show(context);
        }
    }

    fn on_store(&mut self, context: &mut Context, result: StoreResult) {
        if self.load != Load::Counting {
            return;
        }
        match result {
            StoreResult::Keys(keys) => {
                let mut records: Vec<Record> = keys
                    .iter()
                    .filter_map(|key| Record::from_key(key))
                    .collect();
                records.sort_unstable();
                self.load = Load::Records(records.into());
                self.read_next(context);
            }
            StoreResult::Denied(why) => {
                self.load = Load::Refused(format!("The reader said: {why}."));
            }
            _ => return,
        }
        if !matches!(self.load, Load::Records(_)) {
            self.show(context);
        }
    }

    fn on_save(&mut self, context: &mut Context, key: &str, result: StoreResult) {
        let answer = match &result {
            StoreResult::Denied(why) => Err(why.to_string()),
            _ => Ok(()),
        };
        if self.keeper.answer(key, answer) {
            let failed = self.keeper.failure().is_some();
            self.flush(context);
            let tidied = self.tidy_sent(context);
            // An ordinary save is not news and repaints nothing.
            if failed || tidied {
                self.show(context);
            }
            return;
        }
        if let Some(export) = &mut self.export {
            if export.on_save(context, key, &result) {
                self.show(context);
            }
        }
    }

    fn on_shelf(&mut self, context: &mut Context, name: &str, result: StoreResult) {
        if let Some(export) = &mut self.export {
            if export.on_shelf(context, name, &result) {
                self.show(context);
                return;
            }
        }
        if self.advance_sent(context, name, &result) && !self.entry.is_open() {
            self.show(context);
        }
    }
}

fn main() -> ExitCode {
    match kobo_sdk::run("readinglog", App::default()) {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("kobo-readinglog: {error}");
            ExitCode::FAILURE
        }
    }
}

#[cfg(test)]
mod tests;
