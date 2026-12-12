//! Downloading a book, keeping it on the reader, and opening it, whether it was
//! kept or read straight from the server.
//!
//! A book is fetched in pieces (the runtime turns the offset into a `Range`
//! header) into memory. To *read* it, it is opened from there and nothing is
//! kept. To *keep* it, it is checked, written to the shelf, and only once the
//! shelf has acknowledged the file does its record join the library, so the
//! library never names a file that is not there.

use crate::api;
use crate::books::{self, Book, Library};
use crate::comic::{self, Comics};
use crate::model::{Entry, Format};
use crate::settings::Quality;
use kobo_bookview::{BookView, Step};
use kobo_read::{Memory, Outcome, Pace, Progress};
use kobo_sdk::{
    ActionId, BannerLevel, Context, ShelfDownload, ShelfProgress, ShelfUpload, StoreResult,
    TaskError, TaskId, TaskOutcome, TextHit,
};

/// What a download is for.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Goal {
    /// Open it from memory and keep nothing.
    Read,
    /// Keep it on the reader.
    Keep,
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
enum Load {
    #[default]
    Loading,
    Ready,
    /// The saved library could not be read. Nothing is written over it.
    Blocked,
}

/// A book on its way, and what has arrived of it.
struct Transfer {
    book: Entry,
    server: String,
    goal: Goal,
    bytes: Vec<u8>,
    task: Option<TaskId>,
    /// Stopped after the chunk in hand, until it is carried on.
    paused: bool,
    pace: comic::Pace,
}

/// The book that is open for reading.
struct Open {
    id: u64,
    file_id: u64,
    title: String,
    /// Opened from the library on the shelf, so its place is kept there.
    kept: bool,
    /// How far in the server was last told, in tenths of a percent.
    reported: u16,
}

/// What happened, for the app to say or act on.
#[derive(Debug, Eq, PartialEq)]
pub enum Event {
    Quiet,
    /// Something to draw again.
    Repaint,
    Said(BannerLevel, String),
    /// A download failed for a reason the app may need to act on.
    Failed(TaskError),
    /// The book is open and ready to read.
    Opened,
    /// The book joined the library.
    Kept(u64),
    /// The comic on screen could not go on, so reading it is over.
    Left,
}

/// What an action did to the book being read.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Acted {
    /// Not the reader's.
    Elsewhere,
    /// The reader took it, and nothing else is to be done.
    Handled,
    /// A place worth sending: the book's id, its file, how far in.
    Place(u64, u64, u16),
    /// The book was closed, and how far in it was if that is a place not yet sent.
    Closed(u64, u64, Option<u16>),
}

#[derive(Default)]
pub struct Offline {
    library: Library,
    load: Load,
    saved: Vec<u8>,
    write: Option<Vec<u8>>,
    save_failed: bool,
    transfer: Option<Transfer>,
    upload: Option<(ShelfUpload, Book)>,
    local: Option<(ShelfDownload, Book)>,
    removing: Vec<String>,
    /// The book whose file is damaged, so its row offers a new download.
    damaged: Option<u64>,
    open: Option<Open>,
    pub view: BookView,
    /// Comics, which are fetched, kept and read in parts.
    pub comics: Comics,
    /// How hard comics are squeezed, as the owner last chose.
    pub quality: Quality,
    /// What the header and footer of a page say, and how fast the owner reads: the
    /// same for every book, so kept here and given to each one opened.
    pub foot: Progress,
    pub pace: Pace,
}

/// Where the header and footer choice is kept: one byte of [`Progress::bits`].
pub const FOOT_KEY: &str = "reader-foot";
/// Where the reading pace is kept: [`Pace::encode`].
pub const PACE_KEY: &str = "reading-pace";

impl Offline {
    pub fn start(&mut self, context: &mut Context) {
        self.load = Load::Loading;
        context.store().load(books::KEY);
    }

    // --- What the screens ask ------------------------------------------------------

    #[must_use]
    pub fn books(&self) -> &[Book] {
        &self.library.books
    }

    #[must_use]
    pub fn has(&self, id: u64) -> bool {
        self.library.find(id).is_some()
    }

    #[must_use]
    pub fn is_loading(&self) -> bool {
        self.load == Load::Loading
    }

    #[must_use]
    pub fn is_damaged(&self, id: u64) -> bool {
        self.damaged == Some(id) || self.comics.damaged == Some(id)
    }

    /// The failure that waits on the owner, with the action that mends it.
    #[must_use]
    pub fn standing(&self) -> Option<(&'static str, &'static str, &'static str)> {
        if self.load == Load::Blocked {
            Some((
                "The downloaded books could not be read. They have been left untouched.",
                "offline-reload",
                "Retry loading",
            ))
        } else if self.save_failed {
            Some((
                "Your downloaded books are not saved. Free some space, then retry.",
                "offline-save",
                "Retry saving",
            ))
        } else {
            None
        }
    }

    /// Whether a download or a write is under way.
    #[must_use]
    pub fn busy(&self) -> bool {
        self.transfer.is_some()
            || self.upload.is_some()
            || self.local.is_some()
            || self.write.is_some()
            || self.comics.busy()
    }

    /// The book being fetched, how much has arrived, and how much there will
    /// be when the server said.
    #[must_use]
    pub fn progress(&self) -> Option<(u64, usize, Option<u64>)> {
        if let Some((id, have, _)) = self.comics.progress() {
            return Some((id, have, None));
        }
        self.transfer.as_ref().map(|transfer| {
            (
                transfer.book.id,
                transfer.bytes.len(),
                (transfer.book.size_kb > 0).then(|| transfer.book.size_kb * 1024),
            )
        })
    }

    /// What the download in progress is doing, when it has more to say than
    /// that it is downloading.
    #[must_use]
    pub fn progress_label(&self) -> Option<String> {
        if let Some((_, _, label)) = self.comics.progress() {
            return Some(label);
        }
        self.transfer
            .as_ref()
            .filter(|transfer| transfer.paused)
            .map(|_| "Paused".to_owned())
    }

    /// How far a comic download has got, in whole percent, by its parts.
    #[must_use]
    pub fn comic_percent(&self) -> Option<u8> {
        self.comics.percent()
    }

    /// What has arrived, the whole size when it is known (a guess for a
    /// comic), and the seconds left at the pace so far.
    #[must_use]
    pub fn pace_info(&self) -> Option<(usize, Option<usize>, Option<u64>)> {
        if let Some(info) = self.comics.pace_info() {
            return Some(info);
        }
        self.transfer.as_ref().map(|transfer| {
            let have = transfer.bytes.len();
            let total = (transfer.book.size_kb > 0)
                .then(|| usize::try_from(transfer.book.size_kb * 1024).unwrap_or(usize::MAX));
            let left = total
                .filter(|_| !transfer.paused)
                .and_then(|total| transfer.pace.left(have, total));
            (have, total, left)
        })
    }

    /// Whether the download in progress is paused or about to be.
    #[must_use]
    pub fn paused(&self) -> bool {
        self.comics.paused() || self.transfer.as_ref().is_some_and(|t| t.paused)
    }

    /// Pauses the download in progress, or carries it on.
    pub fn pause(&mut self, context: &mut Context) -> Event {
        match self.comics.pause(context) {
            comic::Step::Elsewhere => {}
            step => return self.comic_step(context, step),
        }
        let Some(transfer) = &mut self.transfer else {
            return Event::Quiet;
        };
        transfer.paused = !transfer.paused;
        if transfer.paused {
            transfer.pace.stop();
        } else {
            transfer.pace.go();
        }
        if !transfer.paused && transfer.task.is_none() && !self.fetch(context) {
            self.transfer = None;
            return Event::Said(
                BannerLevel::Error,
                "The download could not continue. Try again.".into(),
            );
        }
        Event::Repaint
    }

    /// The screen of the book being read.
    #[must_use]
    pub fn reading_screen(&self, title: &str) -> Option<kobo_sdk::Screen> {
        if self.comics.reading() {
            self.comics.screen(title)
        } else {
            self.view.screen(title)
        }
    }

    /// Whether this book is being fetched, written or opened now.
    #[must_use]
    pub fn working_on(&self, id: u64) -> bool {
        self.comics.working_on(id)
            || self.transfer.as_ref().is_some_and(|t| t.book.id == id)
            || self.upload.as_ref().is_some_and(|(_, book)| book.id == id)
            || self.local.as_ref().is_some_and(|(_, book)| book.id == id)
    }

    #[must_use]
    pub const fn is_open(&self) -> bool {
        self.open.is_some()
    }

    /// The book on screen, if one is.
    #[must_use]
    pub fn open_id(&self) -> Option<u64> {
        self.open.as_ref().map(|open| open.id)
    }

    #[must_use]
    pub fn open_title(&self) -> &str {
        self.open
            .as_ref()
            .map_or("Book", |open| open.title.as_str())
    }

    // --- Fetching ------------------------------------------------------------------

    /// Starts fetching a book. `Some` is the reason it could not start.
    pub fn begin(
        &mut self,
        context: &mut Context,
        server: &str,
        book: &Entry,
        goal: Goal,
    ) -> Option<&'static str> {
        if self.busy() || self.open.is_some() {
            return Some("Wait for the book that is open or downloading to finish first.");
        }
        if self.load != Load::Ready {
            return Some("The downloaded books are not ready yet. Try again in a moment.");
        }
        if !book.format.readable() {
            return Some("This reader can open EPUB books and CBZ comics only.");
        }
        let comic = book.format == Format::Comic;
        if !comic && book.size_kb.saturating_mul(1024) > books::MAX_BYTES as u64 {
            return Some("This book is larger than the 32 MB this reader can hold.");
        }
        if goal == Goal::Keep && !self.library.has_room_for(book.id) {
            return Some("The reader holds 64 downloaded books. Remove one first.");
        }
        self.damaged = None;
        self.comics.damaged = None;
        if comic {
            let started = match goal {
                Goal::Read => self.comics.read(context, server, book, self.quality),
                Goal::Keep => self.comics.keep(context, server, book, self.quality),
            };
            return (!started).then_some("The download could not start. Try again.");
        }
        self.transfer = Some(Transfer {
            book: book.clone(),
            server: server.to_owned(),
            goal,
            bytes: Vec::new(),
            task: None,
            paused: false,
            pace: comic::Pace::started(),
        });
        if self.fetch(context) {
            None
        } else {
            self.transfer = None;
            Some("The download could not start. Try again.")
        }
    }

    fn fetch(&mut self, context: &mut Context) -> bool {
        let Some(transfer) = &mut self.transfer else {
            return false;
        };
        let offset = u32::try_from(transfer.bytes.len()).unwrap_or(u32::MAX);
        transfer.task =
            context.spawn_retrying(api::content(&transfer.server, transfer.book.id, offset));
        transfer.task.is_some()
    }

    pub fn cancel(&mut self, context: &mut Context) {
        for file in self.comics.cancel(context) {
            context.shelf().remove(file.clone());
            self.removing.push(file);
        }
        if let Some(transfer) = self.transfer.take() {
            if let Some(task) = transfer.task {
                context.cancel(task);
            }
        }
    }

    /// A task finished. `None` when it was not this module's.
    pub fn task(
        &mut self,
        context: &mut Context,
        id: TaskId,
        outcome: &TaskOutcome,
    ) -> Option<Event> {
        if self.transfer.as_ref().and_then(|t| t.task) == Some(id) {
            return Some(self.chunk(context, outcome));
        }
        match self.comics.task(context, id, outcome) {
            comic::Step::Elsewhere => {}
            step => return Some(self.comic_step(context, step)),
        }
        (self.view.woke(context, id, outcome) != Step::Elsewhere).then_some(Event::Repaint)
    }

    fn chunk(&mut self, context: &mut Context, outcome: &TaskOutcome) -> Event {
        let Some(transfer) = &mut self.transfer else {
            return Event::Quiet;
        };
        transfer.task = None;
        match outcome {
            TaskOutcome::Completed(bytes) => {
                let chunk = api::CHUNK as usize;
                if bytes.len() > chunk || transfer.bytes.len() + bytes.len() > books::MAX_BYTES {
                    self.transfer = None;
                    return Event::Said(
                        BannerLevel::Error,
                        "This book is larger than the 32 MB this reader can hold.".into(),
                    );
                }
                transfer.bytes.extend_from_slice(bytes);
                if bytes.len() == chunk {
                    if transfer.paused {
                        return Event::Repaint;
                    }
                    if self.fetch(context) {
                        Event::Repaint
                    } else {
                        self.transfer = None;
                        Event::Said(
                            BannerLevel::Error,
                            "The download could not continue. Try again.".into(),
                        )
                    }
                } else {
                    self.finish(context)
                }
            }
            TaskOutcome::Failed(error) => {
                self.transfer = None;
                Event::Failed(*error)
            }
            TaskOutcome::Cancelled => {
                self.transfer = None;
                Event::Said(BannerLevel::Info, "Download cancelled.".into())
            }
        }
    }

    fn finish(&mut self, context: &mut Context) -> Event {
        let Some(transfer) = self.transfer.take() else {
            return Event::Quiet;
        };
        let Transfer {
            book, goal, bytes, ..
        } = transfer;
        if goal == Goal::Read {
            return match self
                .view
                .open_bytes(context, "book.epub", &bytes, Memory::default())
            {
                Ok(()) => {
                    self.opened(context, &book.title, book.id, book.file_id, false);
                    Event::Opened
                }
                Err(_) => Event::Said(
                    BannerLevel::Error,
                    "This is not a book this reader can open.".into(),
                ),
            };
        }
        let Ok(record) =
            Book::from_bytes(book.id, book.file_id, &book.title, &book.authors, &bytes)
        else {
            return Event::Said(
                BannerLevel::Error,
                "The downloaded book is empty or has invalid details.".into(),
            );
        };
        // Opened once to be sure the file is a book before it takes room on the shelf.
        if self
            .view
            .open_bytes(context, &record.file, &bytes, Memory::default())
            .is_err()
        {
            return Event::Said(
                BannerLevel::Error,
                "This is not a book this reader can open.".into(),
            );
        }
        self.view.close(context);
        let mut upload = ShelfUpload::new(&record.file, bytes);
        upload.start(context);
        self.upload = Some((upload, record));
        Event::Said(BannerLevel::Info, "Saving the book…".into())
    }

    /// The light's brightness as the device last said it, for both readers.
    pub fn light_is(&mut self, percent: u8) {
        self.comics.light = Some(percent);
        self.view.took_light(percent);
    }

    /// The light's warmth as the device last said it, for both readers.
    pub fn warmth_is(&mut self, percent: Option<u8>) {
        self.comics.warmth = percent;
        if let Some(reader) = self.view.reader_mut() {
            reader.offer_warmth(percent);
        }
    }

    fn opened(&mut self, context: &mut Context, title: &str, id: u64, file_id: u64, kept: bool) {
        let panel = context.metrics();
        if let Some(reader) = self.view.reader_mut() {
            reader.set_progress(self.foot, &panel);
            reader.set_turn_style(self.comics.turns);
            reader.set_display(self.comics.display, self.comics.colour);
            reader.set_pace(self.pace);
            reader.offer_warmth(self.comics.warmth);
            // The level the light is at, not the one this book was last read
            // at: a step starts from what the reader can see.
            if let Some(light) = self.comics.light {
                reader.seed_light(light);
            }
        }
        self.view.set_look(context, self.comics.look);
        self.orient(context);
        let reported = self.tenths().unwrap_or(0);
        self.open = Some(Open {
            id,
            file_id,
            title: title.to_owned(),
            kept,
            reported,
        });
    }

    /// How far into the open book the page on screen is, in tenths of a percent.
    fn tenths(&self) -> Option<u16> {
        if self.comics.reading() {
            return self.comics.tenths();
        }
        let reader = self.view.reader()?;
        let (page, count) = (reader.page_number(), reader.page_count().max(1));
        u16::try_from((page * 1000 / count).min(1000)).ok()
    }

    // --- Opening a kept book ---------------------------------------------------------

    pub fn open_kept(&mut self, context: &mut Context, id: u64) -> Option<&'static str> {
        if self.busy() || self.open.is_some() {
            return Some("Wait for the book that is open or downloading to finish first.");
        }
        let Some(book) = self.library.find(id).cloned() else {
            return Some("That book is not on this reader any more.");
        };
        if book.comic.is_some() {
            self.comics.damaged = None;
            return (!self.comics.read_kept(context, &book))
                .then_some("The saved comic could not be opened. Download it again.");
        }
        let mut local = ShelfDownload::new(&book.file).at_most(books::MAX_BYTES);
        local.start(context);
        self.local = Some((local, book));
        None
    }

    // --- Removing --------------------------------------------------------------------

    /// Takes a book off the reader. Its file goes from the shelf unless
    /// another record still uses the same file.
    pub fn remove(&mut self, context: &mut Context, id: u64) -> bool {
        if self.busy() || self.open.is_some() || self.load != Load::Ready {
            return false;
        }
        self.drop_book(context, id)
    }

    fn drop_book(&mut self, context: &mut Context, id: u64) -> bool {
        let Some((_, orphaned)) = self.library.remove(id) else {
            return false;
        };
        for file in orphaned {
            context.shelf().remove(file.clone());
            self.removing.push(file);
        }
        if self.damaged == Some(id) {
            self.damaged = None;
        }
        if self.comics.damaged == Some(id) {
            self.comics.damaged = None;
        }
        self.save(context);
        true
    }

    /// Takes every book off the reader, for a change of server.
    pub fn clear_all(&mut self, context: &mut Context) {
        self.cancel(context);
        self.transfer = None;
        self.upload = None;
        self.local = None;
        if self.load != Load::Ready {
            return;
        }
        let ids: Vec<u64> = self.library.books.iter().map(|book| book.id).collect();
        for id in ids {
            self.drop_book(context, id);
        }
    }

    /// Closes the open book without saying where it got to.
    pub fn close_quietly(&mut self, context: &mut Context) {
        self.keep_position(context);
        self.view.close(context);
        self.comics.close(context);
        self.open = None;
    }

    // --- The store -------------------------------------------------------------------

    fn save(&mut self, context: &mut Context) {
        if self.write.is_some() || self.save_failed || self.load != Load::Ready {
            return;
        }
        match self.library.encode() {
            Ok(bytes) if bytes != self.saved => {
                context.store().save(books::KEY, bytes.clone());
                self.write = Some(bytes);
            }
            Ok(_) => {}
            Err(_) => self.save_failed = true,
        }
    }

    pub fn retry(&mut self, context: &mut Context, action: &str) {
        if action == "offline-reload" {
            self.start(context);
        } else {
            self.save_failed = false;
            self.save(context);
        }
    }

    /// The runtime's answer to a load. Returns whether it was this module's.
    pub fn loaded(&mut self, key: &str, result: &StoreResult) -> bool {
        if key != books::KEY {
            return false;
        }
        match result {
            StoreResult::Loaded { value, .. } => match Library::restore(value.as_deref()) {
                Ok(library) => {
                    self.library = library;
                    self.saved = value.clone().unwrap_or_default();
                    self.load = Load::Ready;
                }
                Err(_) => self.load = Load::Blocked,
            },
            _ => self.load = Load::Blocked,
        }
        true
    }

    /// The runtime's answer to a save. Returns whether it was this module's.
    pub fn saved(&mut self, context: &mut Context, key: &str, result: &StoreResult) -> bool {
        if key != books::KEY {
            return false;
        }
        if let Some(bytes) = self.write.take() {
            if matches!(result, StoreResult::Saved { .. }) {
                self.saved = bytes;
                self.save(context);
            } else {
                self.save_failed = true;
            }
        }
        true
    }

    /// The runtime's answer about a file on the shelf. `None` when it was not
    /// one of this module's.
    pub fn shelf(
        &mut self,
        context: &mut Context,
        name: &str,
        result: &StoreResult,
    ) -> Option<Event> {
        if let Some(index) = self.removing.iter().position(|file| file == name) {
            self.removing.remove(index);
            return Some(Event::Quiet);
        }
        match self.comics.shelf(context, name, result) {
            comic::Step::Elsewhere => {}
            step => return Some(self.comic_step(context, step)),
        }
        if let Some((upload, _)) = &mut self.upload {
            match upload.advance(context, result) {
                ShelfProgress::Done => {
                    let (_, book) = self.upload.take()?;
                    let id = book.id;
                    return Some(if let Ok(dropped) = self.library.insert(book) {
                        for file in dropped {
                            context.shelf().remove(file.clone());
                            self.removing.push(file);
                        }
                        self.save(context);
                        Event::Kept(id)
                    } else {
                        self.save_failed = true;
                        Event::Said(
                            BannerLevel::Error,
                            "The book was saved, but the library could not be updated.".into(),
                        )
                    });
                }
                ShelfProgress::Failed(_) => {
                    self.upload = None;
                    return Some(Event::Said(
                        BannerLevel::Error,
                        "The book was not saved. Free some space and download it again.".into(),
                    ));
                }
                ShelfProgress::Moving { .. } => return Some(Event::Repaint),
                ShelfProgress::Elsewhere => {}
            }
        }
        if let Some((local, _)) = &mut self.local {
            match local.advance(context, result) {
                ShelfProgress::Done => {
                    let (local, book) = self.local.take()?;
                    let bytes = local.take();
                    let memory = Memory::decode(book.memory.as_bytes());
                    return Some(
                        if book.verifies(&bytes)
                            && self
                                .view
                                .open_bytes(context, &book.file, &bytes, memory)
                                .is_ok()
                        {
                            self.opened(context, &book.title, book.id, book.file_id, true);
                            Event::Opened
                        } else {
                            self.damaged = Some(book.id);
                            Event::Said(
                                BannerLevel::Error,
                                "The saved book is incomplete or unreadable. Download it again."
                                    .into(),
                            )
                        },
                    );
                }
                ShelfProgress::Failed(_) => {
                    let (_, book) = self.local.take()?;
                    self.damaged = Some(book.id);
                    return Some(Event::Said(
                        BannerLevel::Error,
                        "The saved book could not be loaded. Try opening it again.".into(),
                    ));
                }
                ShelfProgress::Moving { .. } => return Some(Event::Repaint),
                ShelfProgress::Elsewhere => {}
            }
        }
        None
    }

    // --- Reading ---------------------------------------------------------------------

    /// What the owner's tap did to a comic.
    fn comic_act(
        &mut self,
        context: &mut Context,
        action: ActionId,
        id: u64,
        file_id: u64,
    ) -> Acted {
        match self.comics.act(context, action) {
            comic::Acted::Exit => Acted::Closed(id, file_id, self.close(context)),
            comic::Acted::Moved => {
                self.keep_position(context);
                let tenths = self.tenths().unwrap_or(0);
                // A place is worth sending once it has moved a whole percent.
                match &mut self.open {
                    Some(open) if tenths.abs_diff(open.reported) >= 10 => {
                        open.reported = tenths;
                        Acted::Place(id, file_id, tenths)
                    }
                    _ => Acted::Handled,
                }
            }
            comic::Acted::Handled => Acted::Handled,
            comic::Acted::Elsewhere => Acted::Elsewhere,
        }
    }

    /// What a comic's part arriving, or a download of one, means for the app.
    fn comic_step(&mut self, context: &mut Context, step: comic::Step) -> Event {
        match step {
            comic::Step::Elsewhere => Event::Quiet,
            comic::Step::Event(Event::Opened) => {
                // The first part of a comic is open. Later parts replace it
                // under the same reading session.
                if self.open.is_none() {
                    if let Some((title, id, file_id, kept)) = self.comics.opened() {
                        self.opened(context, &title, id, file_id, kept);
                    }
                }
                Event::Opened
            }
            comic::Step::Event(Event::Left) => {
                self.open = None;
                Event::Left
            }
            comic::Step::Event(event) => event,
            comic::Step::Kept(book) => {
                let id = book.id;
                if let Ok(dropped) = self.library.insert(book) {
                    for file in dropped {
                        context.shelf().remove(file.clone());
                        self.removing.push(file);
                    }
                    self.save(context);
                    Event::Kept(id)
                } else {
                    self.save_failed = true;
                    Event::Said(
                        BannerLevel::Error,
                        "The comic was saved, but the library could not be updated.".into(),
                    )
                }
            }
            comic::Step::Abort(files, event) => {
                for file in files {
                    context.shelf().remove(file.clone());
                    self.removing.push(file);
                }
                event
            }
        }
    }

    /// Offers an action to the open book.
    pub fn act(&mut self, context: &mut Context, action: ActionId) -> Acted {
        let Some(open) = &self.open else {
            return Acted::Elsewhere;
        };
        let (id, file_id) = (open.id, open.file_id);
        if self.comics.reading() {
            return self.comic_act(context, action, id, file_id);
        }
        let outcome = self.view.act(context, action);
        self.acted(context, action, outcome, id, file_id)
    }

    /// A finger held on the page of the book being read: a word to look up,
    /// or a paragraph to mark.
    pub fn hold(&mut self, context: &mut Context, action: ActionId, hit: TextHit) -> Acted {
        let Some(open) = &self.open else {
            return Acted::Elsewhere;
        };
        if self.comics.reading() {
            return Acted::Elsewhere;
        }
        let (id, file_id) = (open.id, open.file_id);
        let outcome = self.view.hold(context, action, hit);
        self.acted(context, action, outcome, id, file_id)
    }

    /// What the reader's answer to a tap or a hold means for the app.
    fn acted(
        &mut self,
        context: &mut Context,
        action: ActionId,
        outcome: Option<Outcome>,
        id: u64,
        file_id: u64,
    ) -> Acted {
        self.keep_reading_choices(context);
        if let Some(level) = self
            .view
            .reader_mut()
            .and_then(kobo_read::Reader::take_warmth_change)
        {
            context.device().set_warmth(level);
            self.comics.warmth = Some(level);
        }
        match outcome {
            None if action == ActionId::BACK => Acted::Closed(id, file_id, self.close(context)),
            Some(Outcome::Close) => Acted::Closed(id, file_id, self.close(context)),
            Some(Outcome::Save) => {
                self.keep_position(context);
                let tenths = self.tenths().unwrap_or(0);
                // A place is worth sending once it has moved a whole percent.
                if self
                    .open
                    .as_ref()
                    .is_some_and(|open| tenths.abs_diff(open.reported) >= 10)
                {
                    if let Some(open) = &mut self.open {
                        open.reported = tenths;
                    }
                    Acted::Place(id, file_id, tenths)
                } else {
                    Acted::Handled
                }
            }
            Some(Outcome::Light(level)) => {
                context.device().set_frontlight(level);
                self.keep_position(context);
                Acted::Handled
            }
            Some(_) => Acted::Handled,
            None => Acted::Elsewhere,
        }
    }

    /// Keeps what the line under the page says and the pace learned, when
    /// the reader has changed them, so the next book starts from them.
    fn keep_reading_choices(&mut self, context: &mut Context) {
        let Some(reader) = self.view.reader() else {
            return;
        };
        let (foot, pace) = (reader.progress(), reader.pace());
        if foot != self.foot {
            self.foot = foot;
            context.store().save(FOOT_KEY, vec![foot.bits()]);
        }
        if pace != self.pace {
            self.pace = pace;
            context.store().save(PACE_KEY, pace.encode().to_vec());
        }
        let turns = reader.turn_style();
        if turns != self.comics.turns {
            self.comics.turns = turns;
            context
                .store()
                .save(crate::comic::TURNS_KEY, vec![turns.bits()]);
        }
        let look = reader.look();
        if look != self.comics.look {
            self.comics.look = look;
            context
                .store()
                .save(crate::comic::LOOK_KEY, look.bits().to_le_bytes().to_vec());
        }
        let display = reader.display();
        if display != self.comics.display {
            self.comics.display = display;
            context.store().save(
                crate::comic::DISPLAY_KEY,
                display.bits().to_le_bytes().to_vec(),
            );
            self.orient(context);
        }
    }

    /// Draws the open book the way up the display options ask: held fast,
    /// or turned with the reader. Returns whether the page turned.
    pub fn orient(&mut self, context: &mut Context) -> bool {
        if !self.view.is_open() {
            return false;
        }
        let way = self.comics.display.hold.orientation(self.comics.held);
        self.view.turn(context, way)
    }

    /// The reader has been turned, or has said for the first time which way
    /// up it is.
    pub fn held(
        &mut self,
        context: &mut Context,
        orientation: Option<kobo_ui::Orientation>,
    ) -> bool {
        if orientation.is_some() {
            self.comics.held = orientation;
        }
        self.orient(context)
    }

    /// Closes the book. Returns how far in it was, if that differs from what
    /// the server was last told.
    fn close(&mut self, context: &mut Context) -> Option<u16> {
        self.keep_position(context);
        let tenths = self.tenths();
        let reported = self.open.as_ref().map_or(0, |open| open.reported);
        self.view.close(context);
        self.comics.close(context);
        self.open = None;
        tenths.filter(|tenths| *tenths != reported)
    }

    /// Writes the place, and how far in it is, to the library record of a
    /// kept book. A book read straight from the server has no record.
    pub fn keep_position(&mut self, context: &mut Context) {
        let Some(open) = &self.open else {
            return;
        };
        if !open.kept {
            return;
        }
        let (id, tenths) = (open.id, self.tenths());
        if let Some((page, _)) = self.comics.place() {
            if let Some(book) = self.library.books.iter_mut().find(|book| book.id == id) {
                if let Some(copy) = &mut book.comic {
                    copy.page = page;
                }
                if let Some(tenths) = tenths {
                    book.tenths = tenths;
                }
            }
            self.save(context);
            return;
        }
        let memory = self
            .view
            .memory()
            .map(|memory| String::from_utf8(memory.encode()).unwrap_or_default());
        if let Some(book) = self.library.books.iter_mut().find(|book| book.id == id) {
            if let Some(memory) = memory.filter(|memory| memory.len() <= 16 * 1024) {
                book.memory = memory;
            }
            if let Some(tenths) = tenths {
                book.tenths = tenths;
            }
        }
        self.save(context);
    }

    /// Keeps the place of the open book, for the app going to the background,
    /// and says how far in it is if that is a place the server was not told.
    pub fn checkpoint(&mut self, context: &mut Context) -> Option<(u64, u64, u16)> {
        self.keep_position(context);
        let tenths = self.tenths()?;
        let open = self.open.as_mut()?;
        if tenths == open.reported {
            return None;
        }
        open.reported = tenths;
        Some((open.id, open.file_id, tenths))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::Format;

    fn entry(size_kb: u64, format: Format) -> Entry {
        Entry {
            id: 4,
            title: "River".into(),
            file_id: 9,
            size_kb,
            format,
            ..Entry::default()
        }
    }

    fn ready() -> Offline {
        Offline {
            load: Load::Ready,
            ..Offline::default()
        }
    }

    #[test]
    fn a_book_that_cannot_be_held_is_refused_before_a_byte_is_fetched() {
        let mut context = Context::default();
        let mut offline = ready();
        let server = "https://books.example.com";
        assert!(offline
            .begin(&mut context, server, &entry(100, Format::Pdf), Goal::Read)
            .is_some());
        assert!(offline
            .begin(
                &mut context,
                server,
                &entry(40 * 1024, Format::Epub),
                Goal::Read
            )
            .is_some());
        assert!(!offline.busy());
        let mut loading = Offline::default();
        assert!(loading
            .begin(&mut context, server, &entry(100, Format::Epub), Goal::Read)
            .is_some());
        assert!(offline
            .begin(&mut context, server, &entry(100, Format::Epub), Goal::Keep)
            .is_none());
        assert!(offline.busy());
        assert_eq!(
            offline.progress().map(|(id, got, _)| (id, got)),
            Some((4, 0))
        );
    }
}
