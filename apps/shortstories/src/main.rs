//! Short Stories: whole stories, one for tonight and the others by kind, by
//! length and by author.
//!
//! The front is a printed page with the story of the evening on it, the same
//! one on every reader. The others stand on shelves by what they are and how
//! many minutes they take, from a real count of their words. A story is
//! fetched the first time it is opened and kept, and it ends on a last page.
//!
//! - `stories` holds the list and how to find each story in its file,
//! - `shelves` puts them together by kind, length and author, and searches,
//! - `nights` chooses the story for a date,
//! - `gather` fetches files and puts the stories in them on the shelf,
//! - `store` writes down what is kept and what has been read,
//! - `sheet` sets type on a page, `prints` composes the pages of this app
//!   with it, and `pages` says what goes on them,
//! - `views` draws every other screen but the page of a story,
//! - this file is the application: what is open and what a tap does.

mod gather;
mod nights;
mod pages;
mod prints;
mod sheet;
mod shelves;
mod store;
mod stories;
#[cfg(test)]
mod tests;
mod views;

use gather::{Gather, Step as Arrived};
use kobo_bookview::positions::{self, Progress};
use kobo_bookview::{BookView, Step};
use kobo_classics::{page, Front};
use kobo_read::Outcome;
use kobo_sdk::clock::{Clock, SystemClock};
use kobo_sdk::keyboard::{TextEntry, Typing};
use kobo_sdk::prelude::*;
use kobo_sdk::{PictureHandle, TaskId, TaskOutcome, TextHit, TextSweep};
use sheet::Type;
use shelves::Shelf;
use std::cell::{Cell, RefCell};
use std::collections::{BTreeMap, BTreeSet};
use std::process::ExitCode;
use store::Saved;
use stories::Story;

/// The longest story here is a fifth of this.
const MOST_TEXT: usize = 512 * 1024;

/// A screen of the application.
#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub(crate) enum Place {
    /// The story for tonight and the ways to the others.
    Front,
    /// The kinds of story, of one length or of any.
    Kinds(usize),
    Authors,
    /// Stories that belong together.
    Shelf(Shelf),
    /// Where the texts come from.
    About,
    /// Stories on their way to this reader.
    Fetching,
    /// A story, open.
    Reading,
}

pub(crate) struct App {
    /// Which day it is, as the days since the first of January 1970.
    pub(crate) today: fn() -> Option<i64>,
    pub(crate) saved: Saved,
    /// The records asked for at the start that have not come back yet.
    awaited: BTreeSet<&'static str>,
    /// Whether the record could be read. Until it has been, nothing is
    /// written over it.
    keeps: bool,
    progress: Progress,
    book: BookView,
    /// The screens that were gone through to get here, this one last.
    trail: Vec<Place>,
    /// The page each list was left on.
    turned: BTreeMap<Place, usize>,
    /// The page of a list that was drawn last, and of how many.
    listed: Cell<(usize, usize)>,
    /// The stories on the page that was drawn last.
    on_show: RefCell<Vec<&'static Story>>,
    /// Whether the owner is being asked about fetching the stories of a page.
    asking: bool,
    gather: Option<Gather>,
    /// The story to open when its words come off the shelf.
    coming: Option<(&'static Story, ShelfDownload)>,
    /// The story in the book.
    open: Option<&'static Story>,
    /// Why the last change was not written down.
    unsaved: Option<&'static str>,
    /// Something to say once, above whatever is on the screen.
    notice: Option<String>,
    /// The field a story is looked for with.
    typing: TextEntry,
    /// What was looked for last, and what came of it.
    wanted: String,
    found: Vec<&'static Story>,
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
            trail: vec![Place::Front],
            turned: BTreeMap::new(),
            listed: Cell::new((0, 0)),
            on_show: RefCell::new(Vec::new()),
            asking: false,
            gather: None,
            coming: None,
            open: None,
            unsaved: None,
            notice: None,
            typing: TextEntry::new().opened_by(views::FIND),
            wanted: String::new(),
            found: Vec::new(),
            face: RefCell::new(None),
            picture: PictureHandle::typeset(1),
        }
    }
}

/// The name the place in a story is kept under.
fn place_in(story: &Story) -> String {
    positions::identity(&format!("shortstories:{}", story.key))
}

impl App {
    pub(crate) fn here(&self) -> Place {
        self.trail.last().copied().unwrap_or(Place::Front)
    }

    fn go(&mut self, place: Place) {
        self.turned.remove(&place);
        self.trail.push(place);
    }

    /// Goes back from a place that is done with.
    fn leave(&mut self, place: Place) {
        self.trail.retain(|known| *known != place);
        if self.trail.is_empty() {
            self.trail.push(Place::Front);
        }
    }

    fn show(&mut self, context: &mut Context) {
        let screen = self.printed(&context.metrics()).and_then(|printed| {
            let handle = if self.picture == PictureHandle::typeset(1) {
                PictureHandle::typeset(2)
            } else {
                PictureHandle::typeset(1)
            };
            let picture =
                context.put_picture(handle, printed.width, printed.height, printed.grey)?;
            self.picture = handle;
            Some(self.printed_screen(picture, &printed.places))
        });
        // A reader with no memory left for a picture still gets a screen.
        let screen = screen.unwrap_or_else(|| self.screen(context));
        context.set_screen(screen);
    }

    fn save(&mut self, context: &mut Context) {
        if self.keeps {
            context.store().save(store::KEY, self.saved.encode());
        }
    }

    /// The stories on the page that was drawn last that are not on the reader
    /// yet.
    pub(crate) fn not_kept(&self) -> Vec<&'static Story> {
        self.on_show
            .borrow()
            .iter()
            .copied()
            .filter(|story| !self.saved.kept.contains(story.key))
            .collect()
    }

    /// The stories on a shelf, in the order they stand on it.
    pub(crate) fn on_shelf_named(&self, group: Shelf) -> Vec<&'static Story> {
        match group {
            Shelf::Found => self.found.clone(),
            Shelf::Here => {
                // Those that were begun first, and those that are done last.
                let mut here: Vec<&Story> = stories::all()
                    .iter()
                    .filter(|story| self.saved.kept.contains(story.key))
                    .collect();
                here.sort_by_cached_key(|story| {
                    (!self.is_begun(story), self.saved.read.contains(story.key))
                });
                here
            }
            _ => group.stories(),
        }
    }

    // ---- Opening a story -----------------------------------------------

    fn choose(&mut self, context: &mut Context, story: &'static Story) {
        if self.keeps {
            self.notice = None;
        }
        if self.saved.kept.contains(story.key) {
            let mut download = ShelfDownload::new(story.text_name()).at_most(MOST_TEXT);
            download.start(context);
            self.coming = Some((story, download));
        } else {
            self.fetch(context, Gather::one(story));
        }
    }

    fn text_arrived(&mut self, context: &mut Context, result: &StoreResult) {
        let Some((story, mut download)) = self.coming.take() else {
            return;
        };
        match download.advance(context, result) {
            ShelfProgress::Elsewhere | ShelfProgress::Moving { .. } => {
                self.coming = Some((story, download));
            }
            ShelfProgress::Failed(_) => self.not_whole(context, story),
            ShelfProgress::Done => match String::from_utf8(download.take()) {
                Ok(text) if page::blocks(&text).next().is_some() => {
                    self.open_story(context, story, &text);
                }
                _ => self.not_whole(context, story),
            },
        }
    }

    /// A story that was kept is not there, or is damaged. It is fetched
    /// again only when the owner asks, so a shelf that never gives it back
    /// cannot send the reader to the network over and over.
    fn not_whole(&mut self, context: &mut Context, story: &'static Story) {
        self.saved.kept.remove(story.key);
        self.saved.open = None;
        self.save(context);
        self.notice = Some(format!(
            "{} is no longer whole on this reader. Tap it to fetch it again.",
            story.title
        ));
        self.leave(Place::Reading);
        self.show(context);
    }

    fn open_story(&mut self, context: &mut Context, story: &'static Story, text: &str) {
        let mut facts = vec![format!("{}, {} minutes", story.author, story.minutes())];
        if !story.translator.is_empty() {
            facts.push(format!("Translated by {}", story.translator));
        }
        let ending = [format!("The end of {}.", story.title)];
        let document = page::document(
            text,
            &Front {
                title: story.title,
                author: story.author,
                language: story.language,
                heading: story.title,
                facts: &facts,
                ending: &ending,
            },
        );
        let memory = self.progress.memory(&place_in(story));
        self.book.open(context, document, memory);
        self.open = Some(story);
        self.saved.open = Some(story.key);
        self.save(context);
        if self.here() != Place::Reading {
            self.trail.push(Place::Reading);
        }
        self.show(context);
    }

    // ---- Reading -------------------------------------------------------

    fn keep_position(&mut self, context: &mut Context) {
        let Some(story) = self.open else {
            return;
        };
        self.progress.choose_line_ends(self.book.line_ends());
        if let Some(memory) = self.book.memory() {
            self.progress.keep(context, place_in(story), memory.clone());
        }
    }

    fn on_last_page(&self) -> bool {
        self.book
            .reader()
            .is_some_and(|reader| !reader.can_go_forward())
    }

    /// Closes the story. One left on its last page has been read.
    fn close_story(&mut self, context: &mut Context) {
        self.keep_position(context);
        let read = self.on_last_page();
        self.book.close(context);
        self.saved.open = None;
        if let Some(story) = self.open.take().filter(|_| read) {
            self.saved.read.insert(story.key);
            // Opened again some day, it starts at its first page.
            self.progress.restart(context, &place_in(story));
        }
        self.save(context);
        self.leave(Place::Reading);
        self.show(context);
    }

    fn after_reader(&mut self, context: &mut Context, outcome: Outcome) {
        match outcome {
            Outcome::Close => {
                self.close_story(context);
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
        // Going on from the last page is how a story is finished.
        if action == action_id(kobo_read::action::FORWARD) && plain && self.on_last_page() {
            self.close_story(context);
            return;
        }
        match self.book.act(context, action) {
            Some(outcome) => self.after_reader(context, outcome),
            None if action == ActionId::BACK => self.close_story(context),
            None => self.show(context),
        }
    }

    // ---- Fetching ------------------------------------------------------

    fn fetch(&mut self, context: &mut Context, mut gather: Gather) {
        gather.start(context);
        self.gather = Some(gather);
        if self.here() != Place::Fetching {
            self.trail.push(Place::Fetching);
        }
    }

    fn stop_fetching(&mut self, context: &mut Context) {
        if let Some(gather) = self.gather.take() {
            gather.stop(context);
        }
        self.leave(Place::Fetching);
    }

    /// Goes on from an answer about the stories being fetched, and says
    /// whether it was about them.
    fn gathered(&mut self, context: &mut Context, step: Arrived) -> bool {
        match step {
            Arrived::Elsewhere => return false,
            Arrived::Moving | Arrived::Stopped => {}
            Arrived::Kept(story) => {
                self.saved.kept.insert(story.key);
                self.save(context);
                let next = self
                    .gather
                    .as_mut()
                    .map_or(Arrived::Moving, |gather| gather.after_kept(context));
                return self.gathered(context, next);
            }
            Arrived::Finished => {
                let Some(gather) = self.gather.take() else {
                    return true;
                };
                self.leave(Place::Fetching);
                if let Some(story) = gather.wanted {
                    // Drawn when its words are here, a moment from now.
                    self.choose(context, story);
                    return true;
                }
                if gather.lost > 0 {
                    self.notice = Some(if gather.lost == 1 {
                        "1 story was not in the file it was looked for in. Check the Store for \
                         an update."
                            .to_owned()
                    } else {
                        format!(
                            "{} stories were not in the files they were looked for in. Check \
                             the Store for an update.",
                            gather.lost
                        )
                    });
                }
            }
        }
        self.show(context);
        true
    }

    // ---- What a tap does -----------------------------------------------

    fn act_on_lists(&mut self, context: &mut Context, action: ActionId) {
        if std::mem::take(&mut self.asking) {
            if action == action_id(views::YES) {
                let stories = self.not_kept();
                self.fetch(context, Gather::many(&stories));
            }
            return;
        }
        let is = |name: &str| action == action_id(name);
        let (page, pages) = self.listed.get();
        if action == ActionId::BACK {
            if self.trail.len() > 1 {
                self.trail.pop();
            }
        } else if is(views::LATER) {
            self.turned
                .insert(self.here(), (page + 1).min(pages.saturating_sub(1)));
        } else if is(views::EARLIER) {
            self.turned.insert(self.here(), page.saturating_sub(1));
        } else if is(views::KEEP_SHELF) {
            self.asking = !self.not_kept().is_empty();
        } else if is(views::RETRY_SAVING) {
            self.save(context);
            self.progress.retry(context);
        } else if is(views::KINDS) {
            self.go(Place::Kinds(shelves::ANY_LENGTH));
        } else if is(views::AUTHORS) {
            self.go(Place::Authors);
        } else if is(views::ABOUT) {
            self.go(Place::About);
        } else if let Some(band) = (0..=shelves::ANY_LENGTH)
            .find(|band| action == action_id(&format!("{}{band}", views::BAND)))
        {
            self.narrow(band);
        } else if let Some(story) = stories::all()
            .iter()
            .find(|story| action == action_id(&format!("{}{}", views::STORY, story.key)))
        {
            self.choose(context, story);
        } else if let Some(shelf) =
            shelves::every().find(|shelf| action == action_id(&views::shelf_action(*shelf)))
        {
            self.go(Place::Shelf(shelf));
        }
    }

    /// Shows the same page for another length, or the kinds there are of it.
    fn narrow(&mut self, band: usize) {
        let place = match self.here() {
            Place::Kinds(_) => Place::Kinds(band),
            Place::Shelf(Shelf::Kind(kind, _)) => Place::Shelf(Shelf::Kind(kind, band)),
            _ => {
                self.go(Place::Kinds(band));
                return;
            }
        };
        self.trail.pop();
        self.go(place);
    }

    fn look_for(&mut self, wanted: &str) {
        let wanted = wanted.split_whitespace().collect::<Vec<_>>().join(" ");
        if wanted.is_empty() {
            return;
        }
        self.found = shelves::search(&wanted);
        self.wanted = wanted;
        self.leave(Place::Shelf(Shelf::Found));
        self.go(Place::Shelf(Shelf::Found));
    }

    fn act_on_fetching(&mut self, context: &mut Context, action: ActionId) {
        if action == action_id(views::STOP) || action == ActionId::BACK {
            self.stop_fetching(context);
        } else if action == action_id(views::RETRY) {
            if let Some(gather) = &mut self.gather {
                gather.start(context);
            }
        }
    }

    /// The record of what is kept and read has come out of the store.
    fn record_arrived(&mut self, context: &mut Context, result: StoreResult) {
        let StoreResult::Loaded { value, .. } = result else {
            self.notice = Some(
                "What you have read could not be opened, so nothing new is being saved. Close \
                 Short Stories and open it again."
                    .to_owned(),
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
                "The record of what you had read is damaged, so every story is marked as not \
                 read."
                    .to_owned(),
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
            // Said once, where it was read.
            self.notice = None;
        }
        if let Some(typing) = self.typing.handle(action) {
            if let Typing::Submitted(wanted) = typing {
                self.look_for(&wanted);
            }
            self.show(context);
            return;
        }
        if self.here() == Place::Fetching {
            self.act_on_fetching(context, action);
        } else {
            self.act_on_lists(context, action);
        }
        // A story that is kept draws itself when its words are here.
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
        if self.asking || self.typing.is_open() {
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
        let step = self.gather.as_mut().map_or(Arrived::Elsewhere, |gather| {
            gather.on_task(context, task, &outcome)
        });
        if self.gathered(context, step) {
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
        // A story that was open when the reader was switched off comes back.
        let open = self
            .saved
            .open
            .filter(|key| self.saved.kept.contains(key))
            .and_then(stories::find);
        if let Some(story) = open {
            self.choose(context, story);
        } else {
            self.show(context);
        }
    }

    fn on_save(&mut self, context: &mut Context, key: &str, result: StoreResult) {
        let was_failing = self.unsaved.is_some() || self.progress.failed;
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
        if failing != was_failing && self.here() != Place::Reading && self.coming.is_none() {
            self.show(context);
        }
    }

    fn on_shelf(&mut self, context: &mut Context, name: &str, result: StoreResult) {
        if matches!(result, StoreResult::ShelfRemoved { .. }) {
            // Nobody is waiting to hear that a file is gone.
            return;
        }
        let is_coming = self
            .coming
            .as_ref()
            .is_some_and(|(_, download)| download.name() == name);
        if is_coming {
            self.text_arrived(context, &result);
            return;
        }
        let step = self.gather.as_mut().map_or(Arrived::Elsewhere, |gather| {
            gather.on_shelf(context, name, &result)
        });
        if self.gathered(context, step) {
            return;
        }
        if self.book.shelved(context, name, &result) {
            self.show(context);
        }
    }

    fn on_background(&mut self, context: &mut Context) {
        self.keep_position(context);
    }

    fn on_foreground(&mut self, context: &mut Context) {
        // A reader left on the front overnight has a new story to show.
        if self.here() == Place::Front && self.awaited.is_empty() && self.coming.is_none() {
            self.show(context);
        }
    }

    fn on_exit(&mut self, context: &mut Context) {
        self.keep_position(context);
    }
}

fn main() -> ExitCode {
    match kobo_sdk::run("shortstories", App::default()) {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("kobo-shortstories: {error}");
            ExitCode::FAILURE
        }
    }
}
