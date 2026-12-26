//! Two Languages: read a book in two languages, paragraph beside paragraph.

mod book;
mod page;
mod saved;
mod screens;
mod sent;
#[cfg(test)]
mod tests;

use book::{Book, Head, MAX_BOOK};
use kobo_sdk::prelude::*;
use kobo_sdk::{BannerLevel, Orientation, TextHit};
use kobo_ui::TextScale;
use page::{Layout, Page, Pager, Place};
use saved::{Reading, Saved};
use sent::{Desk, Outcome};
use std::process::ExitCode;

/// A book that comes with the app.
struct Bundled {
    id: &'static str,
    text: &'static str,
}

/// The shortest first, which is the one to start a language with.
static BUNDLED: [Bundled; 4] = [
    Bundled {
        id: "immensee",
        text: include_str!("../books/immensee.tsv"),
    },
    Bundled {
        id: "pinocchio",
        text: include_str!("../books/pinocchio.tsv"),
    },
    Bundled {
        id: "marianela",
        text: include_str!("../books/marianela.tsv"),
    },
    Bundled {
        id: "verne",
        text: include_str!("../books/verne.tsv"),
    },
];

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
enum Route {
    #[default]
    Library,
    /// How to put another book on the reader.
    Add,
    Opening,
    Book,
    Chapters,
}

/// A book that is open.
struct Open {
    id: String,
    book: Book,
}

/// A book in the library's list.
struct Listed {
    id: String,
    title: String,
    /// Who wrote it, who translated it, and the languages.
    about: String,
}

/// What is known of the places saved last time.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
enum Memory {
    /// Not read yet. Nothing is written before it is, or a slow store would
    /// be answered with an empty list.
    #[default]
    Awaited,
    /// Read, and written again at every change.
    Kept,
    /// Could not be read, and is left as it is rather than written over.
    Unreadable,
}

#[derive(Default)]
struct Parallel {
    saved: Saved,
    memory: Memory,
    route: Route,
    open: Option<Open>,
    fetching: Option<(String, ShelfDownload)>,
    page: Page,
    menu: bool,
    asking: bool,
    /// The pair whose translation is over the page.
    held: Option<usize>,
    list_page: usize,
    desk: Desk,
    notice: Option<(BannerLevel, String)>,
    /// The way up the runtime was last asked for.
    asked: Orientation,
}

impl Parallel {
    fn save(&self, context: &mut Context) {
        if self.memory == Memory::Kept {
            context.store().save(saved::KEY, self.saved.encode());
        }
    }

    /// The library, with the owner's own books first.
    fn listed(&self) -> Vec<Listed> {
        let own = self.saved.shelf.iter().map(|own| Listed {
            id: own.id.clone(),
            title: own.title.clone(),
            about: own.about.clone(),
        });
        let bundled = BUNDLED.iter().map(|bundled| {
            let head = Head::read(bundled.text);
            Listed {
                id: bundled.id.to_owned(),
                title: head.title(),
                about: format!("{} · {}", head.people(), head.languages()),
            }
        });
        own.chain(bundled).collect()
    }

    fn title_of(&self, id: &str) -> String {
        self.listed()
            .into_iter()
            .find(|listed| listed.id == id)
            .map_or_else(String::new, |listed| listed.title)
    }

    fn is_own(&self, id: &str) -> bool {
        self.saved.shelf.iter().any(|own| own.id == id)
    }

    fn reading(&self) -> Option<&Reading> {
        self.saved.reading(&self.open.as_ref()?.id)
    }

    fn is_swapped(&self) -> bool {
        self.reading().is_some_and(|reading| reading.swapped)
    }

    /// The language that stands first on the page, or second.
    fn language(&self, place: usize) -> String {
        let side = if self.is_swapped() { 1 - place } else { place };
        self.open
            .as_ref()
            .map_or_else(String::new, |open| open.book.head.languages[side].clone())
    }

    /// What says the same as a pair on the page in the language that is not
    /// shown.
    fn opposite(&self, pair: usize) -> String {
        let side = usize::from(!self.is_swapped());
        let (Some(open), Some(reading)) = (&self.open, self.reading()) else {
            return String::new();
        };
        let words = if pair == page::NAME {
            let chapter = open.book.chapter_at(reading.place.pair);
            open.book.chapters[chapter].titles[side].as_str()
        } else {
            open.book.words(pair, side)
        };
        if words.is_empty() {
            "This passage is not in the other edition.".to_owned()
        } else {
            words.to_owned()
        }
    }

    /// Which way up the screen being shown wants the reader.
    fn orientation(&self) -> Orientation {
        if self.route == Route::Book {
            self.saved.layout.orientation()
        } else {
            Orientation::Portrait
        }
    }

    fn choose(&mut self, context: &mut Context, id: &str) {
        self.notice = None;
        self.close_panels();
        if let Some(bundled) = BUNDLED.iter().find(|bundled| bundled.id == id) {
            self.opened(context, id, Book::parse(bundled.text));
            return;
        }
        let mut download = ShelfDownload::new(id).at_most(MAX_BOOK);
        download.start(context);
        self.fetching = Some((id.to_owned(), download));
        self.route = Route::Opening;
    }

    fn opened(&mut self, context: &mut Context, id: &str, book: Result<Book, String>) {
        let book = match book {
            Ok(book) => book,
            Err(reason) => {
                self.route = Route::Library;
                self.saved.open = None;
                self.notice = Some((
                    BannerLevel::Error,
                    format!("{} could not be opened. {reason}", self.title_of(id)),
                ));
                return;
            }
        };
        self.saved.open = Some(id.to_owned());
        self.saved.reading_mut(id).fit(book.count());
        self.open = Some(Open {
            id: id.to_owned(),
            book,
        });
        self.route = Route::Book;
        let place = self.place();
        self.turn_to(context, place, None);
        self.save(context);
    }

    fn place(&self) -> Place {
        self.reading()
            .map(|reading| reading.place)
            .unwrap_or_default()
    }

    /// Does something with the open book measured for the page it is on.
    fn paged<T>(&self, context: &Context, body: impl FnOnce(&Pager<'_>) -> T) -> Option<T> {
        let open = self.open.as_ref()?;
        Some(Pager::with(
            &open.book,
            self.saved.layout,
            self.is_swapped(),
            context.metrics_at(self.saved.scale),
            body,
        ))
    }

    /// Fills the page that starts at `from`.
    fn turn_to(&mut self, context: &Context, from: Place, until: Option<Place>) {
        let filled = self.paged(context, |pager| {
            let from = pager.settle(from);
            (from, pager.page(from, until))
        });
        let (Some((from, page)), Some(id)) = (filled, self.open_id()) else {
            return;
        };
        let reading = self.saved.reading_mut(&id);
        reading.place = from;
        reading.ended = page.next.is_none();
        self.page = page;
    }

    fn open_id(&self) -> Option<String> {
        self.open.as_ref().map(|open| open.id.clone())
    }

    /// Sets the page again after a change to how pages are set. A part of a
    /// long sentence is counted in lines, so it starts again from the first.
    fn set_again(&mut self, context: &mut Context) {
        let place = Place::at(self.place().pair);
        self.turn_to(context, place, None);
        self.save(context);
    }

    fn next_page(&mut self, context: &mut Context) -> bool {
        let Some(next) = self.page.next else {
            return false;
        };
        self.turn_to(context, next, None);
        self.save(context);
        true
    }

    fn previous_page(&mut self, context: &mut Context) -> bool {
        let from = self.place();
        let before = self.paged(context, |pager| pager.before(from));
        let Some(before) = before.filter(|before| *before < from) else {
            return false;
        };
        self.turn_to(context, before, Some(from));
        self.save(context);
        true
    }

    fn close_panels(&mut self) -> bool {
        let menu = std::mem::take(&mut self.menu);
        let asking = std::mem::take(&mut self.asking);
        let held = self.held.take().is_some();
        menu || asking || held
    }

    fn swap(&mut self, context: &mut Context) {
        if let Some(id) = self.open_id() {
            let reading = self.saved.reading_mut(&id);
            reading.swapped = !reading.swapped;
            let place = reading.place;
            self.turn_to(context, place, None);
            self.save(context);
        }
    }

    fn resize(&mut self, context: &mut Context, scale: Option<TextScale>) {
        if let Some(scale) = scale {
            self.saved.scale = scale;
            self.set_again(context);
        }
    }

    fn remove_open(&mut self, context: &mut Context) {
        let Some(open) = self.open.take() else {
            return;
        };
        context.shelf().remove(&open.id);
        // The receipt the import kept beside it.
        context.store().forget(&open.id);
        self.saved.forget(&open.id);
        self.route = Route::Library;
        self.list_page = 0;
        self.save(context);
    }

    fn back(&mut self, context: &mut Context) {
        if self.close_panels() {
            return;
        }
        match self.route {
            Route::Library => {}
            Route::Chapters => self.route = Route::Book,
            Route::Add | Route::Opening | Route::Book => {
                self.fetching = None;
                self.open = None;
                self.saved.open = None;
                self.route = Route::Library;
                self.list_page = 0;
                self.save(context);
            }
        }
    }

    /// Answers a tap on a page of a book or on its menu.
    fn act_on_book(&mut self, context: &mut Context, action: ActionId) {
        let had_menu = self.menu;
        self.close_panels();
        let layout = Layout::ALL
            .into_iter()
            .find(|layout| action == action_id(layout.name()));
        if let Some(layout) = layout {
            self.saved.layout = layout;
            self.set_again(context);
        } else if action == action_id("next") {
            self.next_page(context);
        } else if action == action_id("previous") {
            self.previous_page(context);
        } else if action == action_id("menu") {
            self.menu = !had_menu;
        } else if action == action_id("swap") {
            self.swap(context);
        } else if action == action_id("smaller") {
            self.menu = true;
            self.resize(context, self.saved.scale.smaller());
        } else if action == action_id("larger") {
            self.menu = true;
            self.resize(context, self.saved.scale.larger());
        } else if action == action_id("chapters") {
            self.route = Route::Chapters;
            self.list_page = self.chapter_page(context);
        } else if action == action_id("remove") {
            self.asking = true;
        } else if action == action_id("remove-now") {
            self.remove_open(context);
        }
    }

    fn act_on_list(&mut self, context: &mut Context, action: ActionId) {
        if action == action_id("list-next") {
            self.list_page += 1;
            return;
        }
        if action == action_id("list-previous") {
            self.list_page = self.list_page.saturating_sub(1);
            return;
        }
        match self.route {
            Route::Library if action == action_id("add") => {
                self.notice = None;
                self.route = Route::Add;
            }
            Route::Library => {
                let chosen = self
                    .listed()
                    .into_iter()
                    .enumerate()
                    .find(|(index, _)| action == action_id(&format!("book-{index}")));
                if let Some((_, listed)) = chosen {
                    self.choose(context, &listed.id);
                }
            }
            Route::Chapters => {
                let Some(open) = &self.open else {
                    return;
                };
                let chosen = (0..open.book.chapters.len())
                    .find(|chapter| action == action_id(&format!("chapter-{chapter}")));
                if let Some(chapter) = chosen {
                    let place = Place::at(open.book.chapters[chapter].pairs.start);
                    self.route = Route::Book;
                    self.turn_to(context, place, None);
                    self.save(context);
                }
            }
            _ => {}
        }
    }

    /// Takes in a book that has just been put on the shelf.
    fn settle(&mut self, context: &mut Context, outcome: Outcome) {
        match outcome {
            Outcome::Elsewhere | Outcome::Nothing => {}
            Outcome::Added(own) => {
                self.saved.shelf.retain(|known| known.id != own.id);
                self.notice = Some((BannerLevel::Success, format!("Added {}.", own.title)));
                self.saved.shelf.insert(0, own);
                self.save(context);
                self.show(context);
            }
            Outcome::Refused => {
                if let Some(reason) = self.desk.refused.take() {
                    self.notice = Some((BannerLevel::Attention, reason));
                }
                self.show(context);
            }
        }
    }

    fn show(&mut self, context: &mut Context) {
        let orientation = self.orientation();
        if orientation != self.asked {
            context.set_orientation(orientation);
            self.asked = orientation;
        }
        let screen = self.screen(context);
        context.set_screen(screen);
    }
}

impl KoboApp for Parallel {
    fn on_start(&mut self, context: &mut Context) {
        context.store().load(saved::KEY);
        self.show(context);
    }

    fn on_foreground(&mut self, context: &mut Context) {
        if self.memory != Memory::Awaited {
            self.desk.look(context);
        }
        self.show(context);
    }

    fn on_action(&mut self, context: &mut Context, action: ActionId) {
        if action == ActionId::BACK {
            self.back(context);
        } else if self.route == Route::Book {
            self.act_on_book(context, action);
        } else {
            self.act_on_list(context, action);
        }
        self.show(context);
    }

    fn on_text_hold(&mut self, context: &mut Context, action: ActionId, hit: TextHit) {
        if self.route != Route::Book || action != action_id(page::HOLD) {
            return;
        }
        let pair = usize::try_from(hit.context)
            .ok()
            .and_then(|row| self.page.rows.get(row))
            .and_then(|row| row.sides[0].pair_at(hit.start as usize));
        if pair.is_some() {
            self.close_panels();
            self.held = pair;
            self.show(context);
        }
    }

    fn on_page_turn(&mut self, context: &mut Context, forward: bool) {
        match self.route {
            Route::Book => {
                if self.close_panels() {
                    self.show(context);
                    return;
                }
                let turned = if forward {
                    self.next_page(context)
                } else {
                    self.previous_page(context)
                };
                if !turned {
                    return;
                }
            }
            Route::Library | Route::Chapters => {
                let name = if forward {
                    "list-next"
                } else {
                    "list-previous"
                };
                self.act_on_list(context, action_id(name));
            }
            Route::Add | Route::Opening => return,
        }
        self.show(context);
    }

    fn on_load(&mut self, context: &mut Context, key: &str, result: StoreResult) {
        if key != saved::KEY || self.memory != Memory::Awaited {
            return;
        }
        if let StoreResult::Loaded { value, .. } = result {
            self.memory = Memory::Kept;
            self.saved = value.map(|bytes| Saved::decode(&bytes)).unwrap_or_default();
        } else {
            self.memory = Memory::Unreadable;
            self.notice = Some((
                BannerLevel::Attention,
                "The places you had reached could not be read, and new ones are not being \
                     saved. Close Two Languages and open it again."
                    .to_owned(),
            ));
        }
        if let Some(id) = self.saved.open.clone() {
            self.choose(context, &id);
        }
        self.desk.look(context);
        self.show(context);
    }

    fn on_save(&mut self, context: &mut Context, key: &str, result: StoreResult) {
        if key == saved::KEY {
            if matches!(result, StoreResult::Saved { .. }) {
                self.desk.tidy(context);
            } else if self.notice.is_none() {
                self.notice = Some((
                    BannerLevel::Attention,
                    "Your place could not be saved. The reader may be out of room.".to_owned(),
                ));
            }
            return;
        }
        let outcome = self.desk.on_save(context, key, &result);
        self.settle(context, outcome);
    }

    fn on_shelf(&mut self, context: &mut Context, name: &str, result: StoreResult) {
        if let Some((id, download)) = &mut self.fetching {
            if id == name {
                match download.advance(context, &result) {
                    ShelfProgress::Done => {
                        if let Some((id, download)) = self.fetching.take() {
                            let book = String::from_utf8(download.take())
                                .map_err(|_| "The copy on the reader is damaged.".to_owned())
                                .and_then(Book::parse);
                            self.opened(context, &id, book);
                            self.show(context);
                        }
                    }
                    ShelfProgress::Failed(_) => {
                        let id = id.clone();
                        self.fetching = None;
                        self.opened(
                            context,
                            &id,
                            Err("Its file could not be read. Send it again.".to_owned()),
                        );
                        self.show(context);
                    }
                    ShelfProgress::Moving { .. } | ShelfProgress::Elsewhere => {}
                }
                return;
            }
        }
        let outcome = self
            .desk
            .on_shelf(context, name, &result, &self.saved.shelf);
        self.settle(context, outcome);
    }
}

fn main() -> ExitCode {
    match kobo_sdk::run("parallel", Parallel::default()) {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("kobo-parallel: {error}");
            ExitCode::FAILURE
        }
    }
}
