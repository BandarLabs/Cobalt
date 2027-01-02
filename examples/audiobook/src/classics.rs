//! Books that anybody may have: one that comes with the application, and
//! well-known ones to download.
//!
//! The recordings are from `LibriVox`, which gives them and their covers to the
//! public domain. The books are out of copyright too: each author died in
//! 1944 or before, and none of them is a translation, whose translator
//! would have rights of their own.
//!
//! A book is one M4B with its chapters in it, some tens of megabytes, and so
//! is one that a search found (see [`super::adding`]), which comes the same
//! way. It arrives in pieces that go straight to the card, so no more of it than one
//! piece is ever in memory, and what has arrived is written down, so losing
//! Wi-Fi or closing the application costs a piece and not the book.

use super::held::SHELF_FOLDER;
use super::{action_id, librivox, write_places, Audiobook, Place, Stage, PLACES_KEY};
use kobo_sdk::{
    Context, Failure, StoreError, StoreResult, Task, TaskError, TaskId, TaskOutcome,
    MAX_SHELF_CHUNK,
};
use std::time::Duration;

/// The book that comes with the application, so there is something to play
/// on a reader with nothing on it, with no account, computer or Wi-Fi.
pub struct Free {
    /// What it is called on the shelf once it has been saved there.
    pub file: &'static str,
    pub title: &'static str,
    pub author: &'static str,
    pub length: &'static str,
    pub sound: &'static [u8],
    pub cover: &'static [u8],
}

pub const FREE: Free = Free {
    file: "the-gift-of-the-magi.opus",
    title: "The Gift of the Magi",
    author: "O. Henry",
    length: "13 min",
    sound: include_bytes!("../assets/the-gift-of-the-magi.opus"),
    cover: include_bytes!("../assets/the-gift-of-the-magi.jpg"),
};

/// A book to download.
#[derive(Debug)]
pub struct Classic {
    pub file: &'static str,
    pub title: &'static str,
    pub author: &'static str,
    pub reader: &'static str,
    pub minutes: u32,
    pub bytes: u32,
    pub cover: &'static [u8],
    /// Where the Internet Archive has it.
    from: &'static str,
}

macro_rules! classic {
    ($file:literal, $title:literal, $author:literal, $reader:literal, $minutes:literal,
     $bytes:literal, $cover:literal, $from:literal) => {
        Classic {
            file: $file,
            title: $title,
            author: $author,
            reader: $reader,
            minutes: $minutes,
            bytes: $bytes,
            cover: include_bytes!(concat!("../assets/classics/", $cover, ".jpg")),
            from: $from,
        }
    };
}

/// In the order they are offered. Each has one reader for the whole book.
#[rustfmt::skip]
pub const CLASSICS: [Classic; 8] = [
    classic!("alice-in-wonderland.m4b", "Alice’s Adventures in Wonderland", "Lewis Carroll",
        "Kara Shallenberg", 167, 80_669_520, "alice",
        "alices_adventures_1003/AlicesAdventuresInWonderlandVer4_librivox.m4b"),
    classic!("a-christmas-carol.m4b", "A Christmas Carol", "Charles Dickens",
        "Glen Hallstrom", 164, 79_186_842, "carol",
        "christmascarol_librivox/ChristmasCarol_librivox.m4b"),
    classic!("the-wonderful-wizard-of-oz.m4b", "The Wonderful Wizard of Oz", "L. Frank Baum",
        "J. Hall", 225, 82_097_686, "oz",
        "wizard_of_oz/WonderfulWizardOfOz-48kb_librivox.m4b"),
    classic!("the-call-of-the-wild.m4b", "The Call of the Wild", "Jack London",
        "Mark F. Smith", 204, 98_483_046, "wild",
        "call_ofthe_wild_1010_librivox/CallOfTheWildVer3_librivox.m4b"),
    classic!("the-legend-of-sleepy-hollow.m4b", "The Legend of Sleepy Hollow", "Washington Irving",
        "Bob Neufeld", 82, 38_574_952, "hollow",
        "sleepyhollow_1206_librivox/LegendOfSleepyHollowV2_librivox.m4b"),
    classic!("the-jungle-book.m4b", "The Jungle Book", "Rudyard Kipling",
        "Meredith Hughes", 302, 101_302_180, "jungle",
        "jungle_book_mh_0808_librivox/JungleBook-48kb_librivox.m4b"),
    classic!("the-canterville-ghost.m4b", "The Canterville Ghost", "Oscar Wilde",
        "David Barnes", 83, 40_015_231, "ghost",
        "canterville_ghost_librivox/CantervilleGhost_librivox.m4b"),
    classic!("the-velveteen-rabbit.m4b", "The Velveteen Rabbit", "Margery Williams",
        "Marlo Dianne", 29, 13_905_422, "rabbit",
        "velveteen_rabbit_librivox/velveteen_rabbit_librivox.m4b"),
];

/// A book to fetch, whether it is one of the classics or one a search found:
/// all that is needed to fetch it, to say what it is while it comes, and to
/// name it once it is here.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct Wanted {
    /// What it is called on the shelf.
    pub file: String,
    pub title: String,
    pub author: String,
    /// Who reads it, or nothing where that is not known.
    pub reader: String,
    /// How long the whole of the book is, or 0 where that is not known.
    pub minutes: u32,
    pub bytes: u32,
    /// Where the Internet Archive has it: its item, and its file in that.
    pub from: String,
    /// Which part it is of a book that comes in `of` of them. One that comes
    /// whole is the first of one.
    pub part: u16,
    pub of: u16,
}

impl Wanted {
    pub fn classic(nth: usize) -> Self {
        let classic = &CLASSICS[nth];
        Self {
            file: classic.file.to_owned(),
            title: classic.title.to_owned(),
            author: classic.author.to_owned(),
            reader: classic.reader.to_owned(),
            minutes: classic.minutes,
            bytes: classic.bytes,
            from: classic.from.to_owned(),
            part: 1,
            of: 1,
        }
    }

    /// What it is called in the library, where the parts of a book are apart.
    pub fn name(&self) -> String {
        if self.of > 1 {
            format!("{}, part {} of {}", self.title, self.part, self.of)
        } else {
            self.title.clone()
        }
    }

    /// The item of the archive it is in.
    pub fn item(&self) -> &str {
        self.from.split('/').next().unwrap_or_default()
    }

    /// What is written down of it, with how much of it is here.
    fn written(&self, at: u32) -> String {
        [
            self.file.clone(),
            at.to_string(),
            self.bytes.to_string(),
            self.from.clone(),
            self.title.clone(),
            self.author.clone(),
            self.reader.clone(),
            self.minutes.to_string(),
            self.part.to_string(),
            self.of.to_string(),
        ]
        .map(|field| field.replace(['\t', '\n'], " "))
        .join("\t")
    }
}

/// Which of the classics this file is, if it is one.
pub fn nth_of(file: &str) -> Option<usize> {
    CLASSICS.iter().position(|classic| classic.file == file)
}

/// Which of the classics is this item of the archive, for one that a search
/// found: it has a page already, and is not to be on the reader twice.
pub fn in_item(item: &str) -> Option<usize> {
    CLASSICS
        .iter()
        .position(|classic| classic.from.split('/').next() == Some(item))
}

/// What the runtime's listing calls a file on this application's own shelf.
pub fn shelf_id(file: &str) -> String {
    format!("{SHELF_FOLDER}{file}")
}

/// Whether a file on the shelf is one this fetched. Nothing else that is
/// kept there is an M4B.
#[allow(
    clippy::case_sensitive_file_extension_comparisons,
    reason = "a name on a shelf has no capitals"
)]
pub fn is_fetched(file: &str) -> bool {
    file.ends_with(".m4b")
}

/// Whether two identifiers are of one file that a search found. Its name ends
/// in what no other recording has, so it is the same book in whatever folder
/// the runtime lists it, and its cover and author are found again there.
pub fn same_found(left: &str, right: &str) -> bool {
    let file = file_of(left);
    let mark = file
        .strip_suffix(".m4b")
        .and_then(|name| name.rsplit_once('-'))
        .map_or("", |(_, mark)| mark);
    mark.len() == 8 && mark.bytes().all(|b| b.is_ascii_hexdigit()) && file == file_of(right)
}

/// Downloads or carries on with the book whose page is open.
pub const GET: &str = "classic-get";
/// Pauses a download without dropping the part already on the card.
pub const STOP: &str = "classic-stop";
pub(super) enum Removal {
    Discard,
    Replace(Wanted),
}
/// Where what has arrived of a download is written down.
pub const GETTING_KEY: &str = "getting";
/// How much is asked for at once. Less, and a connection is made for every
/// second of it; more, and more is lost with each connection.
const PIECE: u32 = 2 * 1024 * 1024;
/// The reader stays awake this long after each piece, and no longer.
const AWAKE: Duration = Duration::from_secs(120);

#[derive(Debug, PartialEq, Eq)]
enum AfterWrite {
    Continue,
    Pause,
}

/// A download, going on or stopped part way.
#[derive(Debug)]
pub struct Getting {
    pub wanted: Wanted,
    /// How much of the book is on the card.
    pub at: u32,
    /// The piece that arrived and how much of it has been written.
    piece: Vec<u8>,
    written: usize,
    /// Whether the piece in hand is the end of the book.
    last: bool,
    task: Option<TaskId>,
    writing: Option<AfterWrite>,
    /// Whether the next piece waits for a place among the few requests an
    /// application may have out at once.
    waits: bool,
    /// Why it stopped, when something stopped it.
    pub trouble: Option<Failure>,
}

impl Getting {
    #[cfg(test)]
    pub fn task(&self) -> Option<TaskId> {
        self.task
    }

    const fn stopped_at(wanted: Wanted, at: u32) -> Self {
        Self {
            wanted,
            at,
            piece: Vec::new(),
            written: 0,
            last: false,
            task: None,
            writing: None,
            waits: false,
            trouble: None,
        }
    }

    pub fn is_for(&self, file: &str) -> bool {
        self.wanted.file == file
    }

    pub const fn is_running(&self) -> bool {
        self.task.is_some() || self.writing.is_some() || self.waits
    }

    /// Of a thousand.
    pub fn done(&self) -> u16 {
        let whole = u64::from(self.wanted.bytes.max(1));
        u16::try_from(u64::from(self.at) * 1000 / whole).unwrap_or(1000)
    }
}

/// Whether as much is being asked for as may be at once. A request that is
/// let go of keeps its place until it has ended, so somebody who looks into
/// one book after another gets here with nothing gone wrong.
pub fn no_place(context: &Context) -> bool {
    context.tasks_in_flight() >= context.tasks_at_once()
}

pub fn classic_action(nth: usize) -> String {
    format!("classic-{nth}")
}

/// Downloads a classic from its row in a list, or carries on with it.
pub fn get_action(nth: usize) -> String {
    format!("get-{nth}")
}

/// The name of a file on the reader, whatever folder or shelf it is in.
pub fn file_of(id: &str) -> &str {
    let name = id.rsplit('/').next().unwrap_or(id);
    name.strip_prefix("shelf:").unwrap_or(name)
}

/// The author and cover of one of these, by the file it is kept in.
pub fn ours(id: &str) -> Option<(&'static str, &'static [u8])> {
    let file = file_of(id);
    if file == FREE.file {
        return Some((FREE.author, FREE.cover));
    }
    CLASSICS
        .iter()
        .find(|classic| classic.file == file)
        .map(|classic| (classic.author, classic.cover))
}

/// How long a classic is, as the player says such things.
pub fn length(classic: &Classic) -> String {
    super::span(classic.minutes * 60_000)
}

impl Audiobook {
    /// Whether the reader has this file.
    pub(super) fn has_file(&self, file: &str) -> bool {
        self.index_of_file(file).is_some()
    }

    /// Where the book with this file is in the library.
    pub(super) fn index_of_file(&self, file: &str) -> Option<usize> {
        self.library
            .as_ref()?
            .iter()
            .position(|book| file_of(&book.id) == file)
    }

    /// Opens the page of a classic.
    pub(super) fn open_classic(&mut self, context: &mut Context, nth: usize) {
        self.remember_way_back();
        self.stage = Stage::Classic(nth);
        self.show(context);
    }

    /// The button of a classic in a list. It goes to the page of the book,
    /// where a download can be watched, stopped and put right. While another
    /// is on its way it only goes there: starting this one would let go of
    /// all that had arrived of that, which a small button should not do.
    pub(super) fn on_get(&mut self, context: &mut Context, action: kobo_sdk::ActionId) -> bool {
        if !matches!(self.stage, Stage::Library | Stage::Classic(_) | Stage::Add) {
            return false;
        }
        let Some(nth) = (0..CLASSICS.len()).find(|n| action == action_id(&get_action(*n))) else {
            return false;
        };
        self.remember_way_back();
        self.stage = Stage::Classic(nth);
        if self
            .getting
            .as_ref()
            .is_none_or(|getting| getting.is_for(CLASSICS[nth].file))
        {
            self.get(context, Wanted::classic(nth));
        }
        self.show(context);
        true
    }

    pub(super) fn on_this_classic(
        &mut self,
        context: &mut Context,
        action: kobo_sdk::ActionId,
    ) -> bool {
        let Stage::Classic(nth) = self.stage else {
            return false;
        };
        self.on_classic_action(context, nth, action)
    }

    /// A tap on the page of a classic. Says whether it was one.
    fn on_classic_action(
        &mut self,
        context: &mut Context,
        nth: usize,
        action: kobo_sdk::ActionId,
    ) -> bool {
        if let Some(other) = (0..CLASSICS.len()).find(|n| action == action_id(&classic_action(*n)))
        {
            self.open_classic(context, other);
        } else if action == action_id(STOP) {
            self.pause_download(context);
            self.show(context);
        } else if action == action_id(GET) {
            if let Some(index) = self.index_of_file(CLASSICS[nth].file) {
                self.play(context, index);
            } else {
                self.get(context, Wanted::classic(nth));
            }
            self.show(context);
        } else {
            return false;
        }
        true
    }

    /// Starts on a book, or carries on with it.
    pub(super) fn get(&mut self, context: &mut Context, wanted: Wanted) {
        if self
            .getting
            .as_ref()
            .is_some_and(|getting| getting.is_for(&wanted.file))
        {
            if self.getting.as_ref().is_some_and(Getting::is_running) {
                return;
            }
        } else {
            if self.getting.is_some() {
                self.removal = Some(Removal::Replace(wanted));
                return;
            }
            self.getting = Some(Getting::stopped_at(wanted, 0));
        }
        self.ask(context);
    }

    pub(super) fn checkpoint_failed(&mut self, context: &mut Context, error: StoreError) {
        if let Some(g) = self.getting.as_mut() {
            // The next chunk may already be in flight. Its acknowledgement
            // still belongs to the shelf, even if saving the offset failed.
            if let Some(task) = g.task.take() {
                context.cancel(task);
            }
            g.waits = false;
            g.writing = g.writing.as_ref().map(|_| AfterWrite::Pause);
            g.trouble = Some(Failure::storing(error));
            context.device().allow_sleep();
            self.show_getting(context);
        }
    }

    pub(super) fn pause_download(&mut self, context: &mut Context) {
        let Some(g) = self.getting.as_mut() else {
            return;
        };
        if let Some(task) = g.task.take() {
            context.cancel(task);
        }
        g.waits = false;
        g.writing = g.writing.as_ref().map(|_| AfterWrite::Pause);
        if g.writing.is_none() {
            context.store().save(GETTING_KEY, g.wanted.written(g.at));
        }
        context.device().allow_sleep();
    }

    fn ask(&mut self, context: &mut Context) {
        let Some(getting) = self.getting.as_mut() else {
            return;
        };
        getting.trouble = None;
        getting.task = context.spawn_retrying(Task::Fetch {
            url: librivox::file_url(&getting.wanted.from),
            offset: getting.at,
            max_bytes: PIECE,
            credential: None,
            headers: Vec::new(),
        });
        getting.waits = getting.task.is_none() && no_place(context);
        if getting.task.is_none() && !getting.waits {
            getting.trouble = Some(Failure::of(TaskError::Unreachable));
        }
        context.device().keep_awake(AWAKE);
    }

    /// Asks for the piece that waited, now that another request is over.
    pub(super) fn ask_what_waited(&mut self, context: &mut Context) {
        if self.getting.as_ref().is_some_and(|getting| getting.waits) {
            self.ask(context);
        }
    }

    /// Stops a download and lets go of what has arrived of it.
    pub(super) fn give_up(&mut self, context: &mut Context) {
        let Some(getting) = self.getting.take() else {
            return;
        };
        if let Some(task) = getting.task {
            context.cancel(task);
        }
        context.device().allow_sleep();
        context.store().forget(GETTING_KEY);
        if nth_of(&getting.wanted.file).is_none() {
            self.forget_art(context, &shelf_id(&getting.wanted.file));
        }
        if getting.at > 0 || getting.writing.is_some() {
            // Beginning again with nothing is how a shelf drops what has
            // arrived of a file it does not list yet.
            context
                .shelf()
                .write(getting.wanted.file, 0, Vec::new(), false);
        }
    }

    /// Takes the answer to a piece. Says whether it was one.
    pub(super) fn piece_arrived(
        &mut self,
        context: &mut Context,
        task: TaskId,
        outcome: &TaskOutcome,
    ) -> bool {
        let Some(getting) = self
            .getting
            .as_mut()
            .filter(|getting| getting.task == Some(task))
        else {
            return false;
        };
        getting.task = None;
        match outcome {
            TaskOutcome::Completed(bytes) => {
                let whole = getting.wanted.bytes;
                let size = u32::try_from(bytes.len()).unwrap_or(u32::MAX);
                let until = getting.at.saturating_add(size);
                getting.last = until == whole;
                // One that ends early or runs past its size is not the file
                // that was asked for, and would play as far as it is one.
                if bytes.is_empty() || until > whole {
                    getting.trouble = Some(Failure::of(TaskError::Unreachable));
                } else {
                    getting.piece.clone_from(bytes);
                    getting.written = 0;
                    self.write_piece(context);
                }
            }
            TaskOutcome::Failed(error) => getting.trouble = Some(Failure::of(*error)),
            TaskOutcome::Cancelled => {}
        }
        self.show_getting(context);
        true
    }

    fn write_piece(&mut self, context: &mut Context) {
        let Some(getting) = self.getting.as_mut() else {
            return;
        };
        let to = (getting.written + MAX_SHELF_CHUNK).min(getting.piece.len());
        let bytes = getting.piece[getting.written..to].to_vec();
        let last = getting.last && to == getting.piece.len();
        getting.written = to;
        getting.writing = Some(AfterWrite::Continue);
        let file = getting.wanted.file.clone();
        context.shelf().write(file, getting.at, bytes, last);
    }

    /// Takes a store answer about the download. Says whether it was one.
    pub(super) fn piece_written(&mut self, context: &mut Context, result: &StoreResult) -> bool {
        match result {
            StoreResult::Loaded { key, value } if key == GETTING_KEY => {
                if self.getting.is_none() {
                    self.getting = value.as_deref().and_then(read_getting);
                    if let Some(getting) = &self.getting {
                        Self::load_art_of(context, &getting.wanted.file);
                    }
                    // One that was searched for has a row of its own.
                    self.repage(context);
                }
                self.show_getting(context);
                return true;
            }
            _ => {}
        }
        let Some(getting) = self.getting.as_mut() else {
            return matches!(result, StoreResult::ShelfWritten { name, .. }
                if is_fetched(name));
        };
        match result {
            // The answer to letting go of another, or of this one before it
            // was asked for again.
            StoreResult::ShelfWritten { name, .. }
                if getting.writing.is_none() && is_fetched(name) =>
            {
                true
            }
            StoreResult::ShelfWritten { name, size } if *name == getting.wanted.file => {
                let pause = getting.writing.take() == Some(AfterWrite::Pause);
                getting.at = *size;
                if getting.last && getting.written == getting.piece.len() {
                    self.arrived(context);
                    return true;
                }
                // The shelf acknowledges a chunk, not a whole network response.
                context
                    .store()
                    .save(GETTING_KEY, getting.wanted.written(getting.at));
                if pause {
                    getting.piece = Vec::new();
                    self.show_getting(context);
                    return true;
                }
                if getting.written < getting.piece.len() {
                    self.write_piece(context);
                    return true;
                }
                getting.piece = Vec::new();
                self.ask(context);
                self.show_getting(context);
                true
            }
            StoreResult::Denied(error) if getting.writing.is_some() => {
                getting.writing = None;
                getting.piece = Vec::new();
                if *error == StoreError::Missing && getting.at > 0 {
                    // The card has less of it than was written down.
                    getting.at = 0;
                    self.ask(context);
                } else {
                    getting.trouble = Some(Failure::storing(*error));
                }
                self.show_getting(context);
                true
            }
            _ => false,
        }
    }

    /// The whole of it is on the reader, and is a book like any other.
    fn arrived(&mut self, context: &mut Context) {
        let Some(getting) = self.getting.take() else {
            return;
        };
        self.removal = None;
        let wanted = getting.wanted;
        context.store().forget(GETTING_KEY);
        context.device().allow_sleep();
        self.name_file(context, &wanted.file, &wanted.name());
        if nth_of(&wanted.file).is_none() {
            self.note_arrival(context, &wanted);
        }
        context.device().list_audio();
        // Until that is answered it is neither on its way nor here.
        self.repage(context);
    }

    /// Writes down who a book is by and how long it is, which its row says
    /// before it is ever opened. Of a classic that is known without.
    fn note_arrival(&mut self, context: &mut Context, wanted: &Wanted) {
        let id = shelf_id(&wanted.file);
        if self.place_of(&id).is_some() {
            return;
        }
        let whole = wanted.of <= 1;
        self.places.push(Place {
            id,
            duration_ms: if whole {
                wanted.minutes.saturating_mul(60_000)
            } else {
                0
            },
            author: wanted.author.clone(),
            ..Place::default()
        });
        context.store().save(PLACES_KEY, write_places(&self.places));
    }

    fn show_getting(&mut self, context: &mut Context) {
        if self.stage.lists_books() {
            self.show(context);
        }
    }

    /// How a download goes, in a few words, and how much of it is here.
    pub(super) fn getting_says(&self, file: &str) -> Option<(String, u16)> {
        let getting = self.getting.as_ref().filter(|it| it.is_for(file))?;
        // To the nearest twentieth: a page of the panel is not redrawn for
        // every piece of a hundred megabytes.
        let step = if getting.is_running() { 50 } else { 10 };
        let done = getting.done() / step * step;
        let said = if getting.is_running() {
            "Downloading"
        } else {
            "Paused"
        };
        Some((format!("{said}, {}%", done / 10), done))
    }
}

/// Reads what was written down of a download. Before a book could be searched
/// for, that was the file of a classic and how much of it was here.
fn read_getting(saved: &[u8]) -> Option<Getting> {
    let saved = std::str::from_utf8(saved).ok()?;
    let fields: Vec<&str> = saved.split('\t').collect();
    let at: u32 = fields.get(1)?.parse().ok()?;
    let wanted = if let Some(nth) = nth_of(fields[0]) {
        Wanted::classic(nth)
    } else {
        let [file, _, bytes, from, title, author, reader, minutes, part, of] = fields[..] else {
            return None;
        };
        Wanted {
            file: file.to_owned(),
            title: title.to_owned(),
            author: author.to_owned(),
            reader: reader.to_owned(),
            minutes: minutes.parse().ok()?,
            bytes: bytes.parse().ok()?,
            from: from.to_owned(),
            part: part.parse().ok()?,
            of: of.parse().ok()?,
        }
    };
    let whole = kobo_sdk::is_valid_key(&wanted.file)
        && is_fetched(&wanted.file)
        && librivox::is_item(wanted.item())
        && at < wanted.bytes;
    whole.then(|| Getting::stopped_at(wanted, at))
}

#[cfg(test)]
#[path = "classics_tests.rs"]
mod tests;
