//! The Printed pile: documents sent to the reader with Print on a phone or
//! a computer.
//!
//! The runtime receives them and keeps each as a file of page pictures in a
//! folder of its own, with a list beside them. Books owns none of it. It is
//! handed a read-only view of that folder through its shelf, reads the list
//! from there, and opens a document in the reader that already turns page
//! pictures. So this file is small: a list, one document on its way in, and
//! one open.
//!
//! Nothing about a printed document is kept here, not even the page it was
//! left on. The runtime drops the oldest when the pile is full, and a place
//! kept for a document that has gone would be kept for good.

use kobo_bookview::comic::{ComicView, Outcome};
use kobo_sdk::clock::Clock as _;
use kobo_sdk::printed::{self, Document};
use kobo_sdk::{
    ActionId, BannerLevel, Context, Glyph, Position, Screen, ScreenBuilder, ShelfDownload,
    ShelfProgress, Space, StoreResult, TaskId, TaskOutcome,
};

/// The pile's tile on the home screen, named as the other piles are.
pub const PILE: &str = "shelf-printed";
/// What the pile is called, on its tile and over its list.
pub const TITLE: &str = "Printed";
/// Said over the list when the document tapped did not open.
pub const UNOPENED: &str = "That document could not be opened.";

/// What an answer from the shelf, or a tap, did to the pile.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Heard {
    /// Not the pile's.
    Elsewhere,
    /// Taken, and nothing on the panel changed.
    Quiet,
    /// The list was read again.
    Listed,
    /// The document being opened moved, or was refused.
    Moved,
    /// A document is open.
    Opened,
    /// The open document was closed.
    Closed,
}

/// A document on its way in from the shelf.
#[derive(Debug)]
struct Arriving {
    document: Document,
    download: ShelfDownload,
    done: u32,
    total: Option<u32>,
}

#[derive(Debug, Default)]
pub struct State {
    /// What the runtime's list named, newest first.
    documents: Vec<Document>,
    listing: Option<ShelfDownload>,
    arriving: Option<Arriving>,
    open: Option<ComicView>,
    /// A document a notice asked for, by its file, until a list that names
    /// it has been read. The notice is newer than any list already held.
    asked: Option<String>,
    /// Shelf names with one answer still owed to a read that was given up.
    /// That answer is passed over when it comes, so it is never taken for
    /// the first piece of the same document asked for again.
    given_up: Vec<String>,
    unopened: bool,
    page: usize,
}

fn list_name() -> String {
    format!("{}{}", printed::WINDOW, printed::INDEX)
}

/// How many documents the pile holds, as its tile says it.
pub fn documents_word(count: usize) -> String {
    if count == 1 {
        "1 document".to_owned()
    } else {
        format!("{count} documents")
    }
}

fn pages_word(pages: u16) -> String {
    if pages == 1 {
        "1 page".to_owned()
    } else {
        format!("{pages} pages")
    }
}

impl State {
    pub fn count(&self) -> usize {
        self.documents.len()
    }

    /// Reads the list again. One read at a time: a second asked for while
    /// the first is on its way would be answered by the same file.
    pub fn refresh(&mut self, context: &mut Context) {
        if self.listing.is_some() {
            return;
        }
        let mut listing = ShelfDownload::new(list_name()).at_most(printed::MAX_INDEX_BYTES);
        listing.start(context);
        self.listing = Some(listing);
    }

    /// Whether the list is being read.
    pub const fn reading_list(&self) -> bool {
        self.listing.is_some()
    }

    /// Opens `file` once a list that names it has been read.
    pub fn ask_for(&mut self, context: &mut Context, file: &str) {
        self.asked = Some(file.to_owned());
        self.refresh(context);
    }

    /// Starts reading the document in `row` of the list.
    pub fn open_row(&mut self, context: &mut Context, row: usize) {
        if let Some(document) = self.documents.get(row).cloned() {
            self.begin(context, document);
        }
    }

    fn begin(&mut self, context: &mut Context, document: Document) {
        self.give_up();
        self.unopened = false;
        let mut download =
            ShelfDownload::new(document.shelf_name()).at_most(printed::MAX_DOCUMENT_BYTES);
        download.start(context);
        self.arriving = Some(Arriving {
            document,
            download,
            done: 0,
            total: None,
        });
    }

    /// Stops waiting for the document on its way in.
    pub fn give_up(&mut self) {
        if let Some(arriving) = self.arriving.take() {
            self.given_up.push(arriving.download.name().to_owned());
        }
    }

    /// Whether a document is on its way in.
    pub const fn arriving(&self) -> bool {
        self.arriving.is_some()
    }

    /// Takes one shelf answer. Every name under the pile's prefix is the
    /// pile's, whether or not anything is waiting for it.
    pub fn on_shelf(&mut self, context: &mut Context, name: &str, result: &StoreResult) -> Heard {
        if !name.starts_with(printed::WINDOW) {
            return Heard::Elsewhere;
        }
        if let Some(owed) = self.given_up.iter().position(|given| given == name) {
            self.given_up.remove(owed);
            return Heard::Quiet;
        }
        if name == list_name() {
            return self.on_list(context, result);
        }
        let Some(arriving) = self
            .arriving
            .as_mut()
            .filter(|arriving| arriving.download.name() == name)
        else {
            return Heard::Quiet;
        };
        match arriving.download.advance(context, result) {
            ShelfProgress::Moving { done, total } => {
                arriving.done = done;
                arriving.total = Some(total);
                Heard::Moved
            }
            ShelfProgress::Done => {
                let Some(arriving) = self.arriving.take() else {
                    return Heard::Quiet;
                };
                if let Ok(view) =
                    ComicView::open(context, arriving.download.take(), &arriving.document.title)
                {
                    self.open = Some(view);
                    Heard::Opened
                } else {
                    self.unopened = true;
                    Heard::Moved
                }
            }
            ShelfProgress::Failed(_) => {
                self.arriving = None;
                self.unopened = true;
                Heard::Moved
            }
            ShelfProgress::Elsewhere => Heard::Quiet,
        }
    }

    fn on_list(&mut self, context: &mut Context, result: &StoreResult) -> Heard {
        let Some(listing) = self.listing.as_mut() else {
            return Heard::Quiet;
        };
        let listed = match listing.advance(context, result) {
            ShelfProgress::Moving { .. } | ShelfProgress::Elsewhere => return Heard::Quiet,
            ShelfProgress::Done => printed::decode(listing.bytes()),
            // No list is a reader nothing has been printed to, and a list
            // that cannot be read shows nothing that could then be opened.
            ShelfProgress::Failed(_) => Vec::new(),
        };
        self.listing = None;
        let asked = self
            .asked
            .take()
            .and_then(|file| listed.iter().find(|document| document.file == file))
            .cloned();
        // The list is read at every start and every return to the front,
        // and nearly always says what it said before. Nothing is redrawn
        // for that: a panel that flashes to show the same shelf is worse
        // than one that does nothing.
        if listed == self.documents && asked.is_none() {
            return Heard::Quiet;
        }
        if listed != self.documents {
            self.documents = listed;
            self.page = 0;
        }
        // A document a notice named is opened. One gone since it was
        // announced is not, and the pile as it stands is the honest answer.
        if let Some(document) = asked {
            self.begin(context, document);
        }
        Heard::Listed
    }

    /// The bar and what is said under it, which the list is measured
    /// beneath.
    fn prefix(&self) -> ScreenBuilder {
        let screen = ScreenBuilder::new("books-printed")
            .top_bar(TITLE)
            .owns_back(true);
        if self.unopened {
            screen.banner(BannerLevel::Error, UNOPENED)
        } else {
            screen
        }
    }

    /// The pile: every document by its name, with how long it is and when
    /// it arrived, newest first.
    ///
    /// A list rather than covers, because a printed page's first page is
    /// mostly white and the name the sender gave it is what tells one from
    /// the next. Two prints of the same thing are told apart by the day.
    pub fn list(&mut self, context: &Context, cancel: &str, previous: &str, next: &str) -> Screen {
        if let Some(arriving) = &self.arriving {
            // A document of several pieces would otherwise leave the owner
            // looking at a list that had ignored their tap.
            if arriving.total.is_some() {
                return ScreenBuilder::new("books-printed-opening")
                    .top_bar(TITLE)
                    .owns_back(true)
                    .heading_at_level(2, arriving.document.title.clone())
                    .secondary(pages_word(arriving.document.pages))
                    .spacer(Space::Medium)
                    .transfer(
                        "Opening",
                        u64::from(arriving.done),
                        arriving.total.map(u64::from),
                    )
                    .cancellable(cancel, "Cancel")
                    .build();
            }
        }
        let now = kobo_sdk::clock::SystemClock::reader().now().ok();
        let rows: Vec<(String, String)> = self
            .documents
            .iter()
            .map(|document| {
                let length = pages_word(document.pages);
                let about =
                    match now.and_then(|now| kobo_sdk::when::spoken(document.printed_at, now)) {
                        Some(when) => format!("{length} · {when}"),
                        None => length,
                    };
                (
                    context.clamped_row(&document.title, 2, false),
                    context.one_line_row(&about, false),
                )
            })
            .collect();
        let borrowed: Vec<(&str, &str)> = rows
            .iter()
            .map(|(title, about)| (title.as_str(), about.as_str()))
            .collect();
        let pages = context.paginate_rows_under(
            &borrowed,
            false,
            Position::AtTheFoot,
            &self.prefix().build(),
        );
        let pages = if pages.is_empty() {
            vec![Vec::new()]
        } else {
            pages
        };
        self.page = self.page.min(pages.len() - 1);
        let mut screen = self.prefix().rows(pages[self.page].iter().map(|&row| {
            (
                row_name(row),
                rows[row].0.clone(),
                rows[row].1.clone(),
                Glyph::Note,
            )
        }));
        if pages.len() > 1 {
            screen = screen.page_turns(previous, next).page_position(
                u16::try_from(self.page + 1).unwrap_or(u16::MAX),
                u16::try_from(pages.len()).unwrap_or(u16::MAX),
            );
        }
        screen.build()
    }

    /// Turns the list a page. The list itself holds the page to what there
    /// is the next time it is drawn.
    pub fn turn_list(&mut self, forward: bool) {
        self.page = if forward {
            self.page.saturating_add(1)
        } else {
            self.page.saturating_sub(1)
        };
    }

    /// The row a tap on the list named, if it named one.
    pub fn row_of(&self, action: ActionId) -> Option<usize> {
        (0..self.documents.len()).find(|&row| action == kobo_sdk::action_id(&row_name(row)))
    }

    /// The open document's page.
    pub fn reading_screen(&self) -> Option<Screen> {
        self.open.as_ref().map(ComicView::screen)
    }

    /// A tap while a document is open.
    pub fn act(&mut self, context: &mut Context, action: ActionId) -> Heard {
        let Some(view) = self.open.as_mut() else {
            return Heard::Elsewhere;
        };
        match view.act(context, action) {
            Outcome::Exit => {
                self.close(context);
                Heard::Closed
            }
            Outcome::Changed => Heard::Moved,
            // Nothing is kept for a printed document, so there is never a
            // save to try again.
            Outcome::RetrySave | Outcome::Elsewhere => Heard::Quiet,
        }
    }

    /// A page turn from the reader's buttons or a swipe.
    pub fn turn(&mut self, context: &mut Context, forward: bool) -> bool {
        self.open
            .as_mut()
            .is_some_and(|view| view.turn(context, forward))
    }

    /// A finished task, which may be the next page's. False for one that was
    /// not.
    pub fn woke(&mut self, context: &mut Context, task: TaskId, outcome: &TaskOutcome) -> bool {
        self.open
            .as_mut()
            .is_some_and(|view| view.woke(context, task, outcome))
    }

    /// Puts the open document away and gives its pictures back.
    pub fn close(&mut self, context: &mut Context) {
        if let Some(mut view) = self.open.take() {
            view.close(context);
        }
    }
}

fn row_name(row: usize) -> String {
    format!("printed-{row}")
}

#[cfg(test)]
#[path = "printed_tests.rs"]
mod tests;
