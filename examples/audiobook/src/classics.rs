//! Books that anybody may have: one that comes with the application, and
//! well-known ones to download.
//!
//! The recordings are from `LibriVox`, which gives them and their covers to the
//! public domain. The books are out of copyright too: each author died in
//! 1944 or before, and none of them is a translation, whose translator
//! would have rights of their own.
//!
//! A book is one M4B with its chapters in it, some tens of megabytes. It
//! arrives in pieces that go straight to the card, so no more of it than one
//! piece is ever in memory, and what has arrived is written down, so losing
//! Wi-Fi or closing the application costs a piece and not the book.

use super::{action_id, Audiobook, Stage};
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

/// Downloads or carries on with the book whose page is open.
pub const GET: &str = "classic-get";
/// Gives up a download and what has arrived of it.
pub const STOP: &str = "classic-stop";
/// Where what has arrived of a download is written down.
pub const GETTING_KEY: &str = "getting";
/// How much is asked for at once. Less, and a connection is made for every
/// second of it; more, and more is lost with each connection.
const PIECE: u32 = 2 * 1024 * 1024;
/// The reader stays awake this long after each piece, and no longer.
const AWAKE: Duration = Duration::from_secs(120);

/// A download, going on or stopped part way.
#[derive(Debug)]
pub struct Getting {
    pub nth: usize,
    /// How much of the book is on the card.
    pub at: u32,
    /// The piece that arrived and how much of it has been written.
    piece: Vec<u8>,
    written: usize,
    /// Whether the piece in hand is the end of the book.
    last: bool,
    task: Option<TaskId>,
    writing: bool,
    /// Why it stopped, when something stopped it.
    pub trouble: Option<Failure>,
}

impl Getting {
    const fn stopped_at(nth: usize, at: u32) -> Self {
        Self {
            nth,
            at,
            piece: Vec::new(),
            written: 0,
            last: false,
            task: None,
            writing: false,
            trouble: None,
        }
    }

    pub const fn is_running(&self) -> bool {
        self.task.is_some() || self.writing
    }

    /// Of a thousand.
    pub fn done(&self) -> u16 {
        let whole = u64::from(CLASSICS[self.nth].bytes.max(1));
        u16::try_from(u64::from(self.at) * 1000 / whole).unwrap_or(1000)
    }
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
        self.library
            .as_ref()
            .is_some_and(|books| books.iter().any(|book| file_of(&book.id) == file))
    }

    /// Opens the page of a classic.
    pub(super) fn open_classic(&mut self, context: &mut Context, nth: usize) {
        self.stage = Stage::Classic(nth);
        self.show(context);
    }

    /// The button of a classic in a list. It goes to the page of the book,
    /// where a download can be watched, stopped and put right. While another
    /// is on its way it only goes there: starting this one would let go of
    /// all that had arrived of that, which a small button should not do.
    pub(super) fn on_get(&mut self, context: &mut Context, action: kobo_sdk::ActionId) -> bool {
        if !matches!(self.stage, Stage::Library | Stage::Classic(_)) {
            return false;
        }
        let Some(nth) = (0..CLASSICS.len()).find(|n| action == action_id(&get_action(*n))) else {
            return false;
        };
        self.stage = Stage::Classic(nth);
        if self
            .getting
            .as_ref()
            .is_none_or(|getting| getting.nth == nth)
        {
            self.get(context, nth);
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
            self.give_up(context);
            self.show(context);
        } else if action == action_id(GET) {
            let on_reader = self.library.as_ref().and_then(|books| {
                books
                    .iter()
                    .position(|book| file_of(&book.id) == CLASSICS[nth].file)
            });
            if let Some(index) = on_reader {
                self.play(context, index);
            } else {
                self.get(context, nth);
            }
            self.show(context);
        } else {
            return false;
        }
        true
    }

    /// Starts on a classic, or carries on with it.
    pub(super) fn get(&mut self, context: &mut Context, nth: usize) {
        if self
            .getting
            .as_ref()
            .is_some_and(|getting| getting.nth == nth)
        {
            if self.getting.as_ref().is_some_and(Getting::is_running) {
                return;
            }
        } else {
            // One at a time: two would share the same Wi-Fi and both be slow.
            self.give_up(context);
            self.getting = Some(Getting::stopped_at(nth, 0));
        }
        self.ask(context);
    }

    fn ask(&mut self, context: &mut Context) {
        let Some(getting) = self.getting.as_mut() else {
            return;
        };
        getting.trouble = None;
        let from = CLASSICS[getting.nth].from;
        getting.task = context.spawn_retrying(Task::Fetch {
            url: format!("https://archive.org/download/{from}"),
            offset: getting.at,
            max_bytes: PIECE,
            credential: None,
            headers: Vec::new(),
        });
        if getting.task.is_none() {
            getting.trouble = Some(Failure::of(TaskError::Unreachable));
        }
        context.device().keep_awake(AWAKE);
    }

    /// Stops a download and lets go of what has arrived of it.
    fn give_up(&mut self, context: &mut Context) {
        let Some(getting) = self.getting.take() else {
            return;
        };
        if let Some(task) = getting.task {
            context.cancel(task);
        }
        context.store().forget(GETTING_KEY);
        if getting.at > 0 || getting.writing {
            // Beginning again with nothing is how a shelf drops what has
            // arrived of a file it does not list yet.
            let file = CLASSICS[getting.nth].file;
            context.shelf().write(file, 0, Vec::new(), false);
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
                let whole = CLASSICS[getting.nth].bytes;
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
        getting.writing = true;
        let file = CLASSICS[getting.nth].file;
        context.shelf().write(file, getting.at, bytes, last);
    }

    /// Takes a store answer about the download. Says whether it was one.
    pub(super) fn piece_written(&mut self, context: &mut Context, result: &StoreResult) -> bool {
        match result {
            StoreResult::Loaded { key, value } if key == GETTING_KEY => {
                if self.getting.is_none() {
                    self.getting = value.as_deref().and_then(read_getting);
                }
                self.show_getting(context);
                return true;
            }
            _ => {}
        }
        let Some(getting) = self.getting.as_mut() else {
            return matches!(result, StoreResult::ShelfWritten { name, .. }
                if CLASSICS.iter().any(|classic| *name == classic.file));
        };
        let classic = &CLASSICS[getting.nth];
        match result {
            // The answer to letting go of another, or of this one before it
            // was asked for again.
            StoreResult::ShelfWritten { name, .. }
                if !getting.writing && CLASSICS.iter().any(|c| *name == c.file) =>
            {
                true
            }
            StoreResult::ShelfWritten { name, size } if *name == classic.file => {
                getting.writing = false;
                getting.at = *size;
                if getting.written < getting.piece.len() {
                    self.write_piece(context);
                    return true;
                }
                getting.piece = Vec::new();
                if getting.last {
                    self.arrived(context);
                    return true;
                }
                let kept = format!("{}\t{}", classic.file, getting.at);
                context.store().save(GETTING_KEY, kept);
                self.ask(context);
                self.show_getting(context);
                true
            }
            StoreResult::Denied(error) if getting.writing => {
                getting.writing = false;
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
        let classic = &CLASSICS[getting.nth];
        context.store().forget(GETTING_KEY);
        context.device().allow_sleep();
        self.name_file(context, classic.file, classic.title);
        context.device().list_audio();
    }

    fn show_getting(&mut self, context: &mut Context) {
        if matches!(self.stage, Stage::Library | Stage::Classic(_)) {
            self.show(context);
        }
    }

    /// How a download goes, in a few words, and how much of it is here.
    pub(super) fn getting_says(&self, nth: usize) -> Option<(String, u16)> {
        let getting = self.getting.as_ref().filter(|getting| getting.nth == nth)?;
        // To the nearest twentieth: a page of the panel is not redrawn for
        // every piece of a hundred megabytes.
        let done = getting.done() / 50 * 50;
        let said = if getting.is_running() {
            "Downloading"
        } else {
            "Carry on"
        };
        Some((format!("{said}, {}%", done / 10), done))
    }
}

fn read_getting(saved: &[u8]) -> Option<Getting> {
    let (file, at) = std::str::from_utf8(saved).ok()?.split_once('\t')?;
    let nth = CLASSICS.iter().position(|classic| classic.file == file)?;
    let at = at.parse().ok().filter(|at| *at < CLASSICS[nth].bytes)?;
    Some(Getting::stopped_at(nth, at))
}

#[cfg(test)]
#[path = "classics_tests.rs"]
mod tests;
