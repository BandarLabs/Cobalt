//! Comics and manga, which are far too big to hold in one piece.
//!
//! Cobalt will fetch at most 32 MiB in one go and reads a comic from memory,
//! so the server cuts a comic into small CBZ *parts* (squeezed to the quality
//! the owner chose) and this module works one part at a time:
//!
//! * **Reading from the server** fetches the part the owner is on, opens it
//!   in the comic reader, and fetches the neighbouring part when they turn
//!   past either end of it. Nothing is kept.
//! * **Downloading** fetches every part and writes each to the shelf, and only
//!   once the last is acknowledged does the comic join the library.
//! * **Reading a kept comic** loads its parts from the shelf the same way.
//!
//! A part's own page numbers restart at one; the title says which part it is.

use crate::api;
use crate::books::{self, Book, ComicCopy, Part};
use crate::model::Entry;
use crate::offline::Event;
use crate::settings::Quality;
use kobo_bookview::comic::{ComicView, Outcome};
use kobo_comic::profile::Profiles;
use kobo_comic::reader::Memory;
use kobo_json::Value;
use kobo_sdk::{
    action_id, ActionId, BannerLevel, Context, Screen, ScreenBuilder, ShelfDownload, ShelfProgress,
    ShelfUpload, Task, TaskId, TaskOutcome,
};
use std::time::{Duration, Instant};

/// How the server cut a comic.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Manifest {
    pub pages: u32,
    pub per_part: u32,
    pub rtl: bool,
}

impl Manifest {
    /// The server's answer, or `None` when it is not a cut this app can follow.
    #[must_use]
    pub fn parse(bytes: &[u8]) -> Option<Self> {
        let value = kobo_json::parse(std::str::from_utf8(bytes).ok()?).ok()?;
        let number = |key: &str| {
            value
                .get(key)
                .and_then(Value::as_i64)
                .and_then(|n| u32::try_from(n).ok())
        };
        let manifest = Self {
            pages: number("pageCount")?,
            per_part: number("pagesPerPart")?,
            rtl: value
                .get("rightToLeft")
                .and_then(Value::as_bool)
                .unwrap_or(false),
        };
        let parts = number("partCount")?;
        (manifest.pages >= 1
            && manifest.pages <= 100_000
            && manifest.per_part >= 1
            && parts == manifest.pages.div_ceil(manifest.per_part)
            && parts as usize <= books::MAX_PARTS)
            .then_some(manifest)
    }

    #[must_use]
    pub const fn parts(self) -> usize {
        self.pages.div_ceil(self.per_part) as usize
    }
}

/// The page to open a comic on, from how far in the owner is in tenths of a
/// percent. A comic that was finished starts again from the front.
#[must_use]
pub fn start_page(tenths: Option<u16>, pages: u32) -> u32 {
    match tenths {
        Some(tenths) if tenths < 990 => (u32::from(tenths) * pages / 1000).min(pages - 1),
        _ => 0,
    }
}

/// Which page of a part to land on when it arrives.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Land {
    Page(usize),
    Last,
}

enum Load {
    Manifest(Option<TaskId>),
    Part {
        task: Option<TaskId>,
        bytes: Vec<u8>,
    },
    Shelf(ShelfDownload),
}

/// A comic being read.
struct Run {
    id: u64,
    file_id: u64,
    title: String,
    server: String,
    quality: Quality,
    /// Set when it is read from the shelf rather than the server.
    kept: Option<Book>,
    manifest: Option<Manifest>,
    /// Where the owner is when they were last known to be, over the whole comic.
    start: u32,
    part: usize,
    land: Land,
    view: Option<ComicView>,
    load: Option<Load>,
    /// The part after this one, fetched while the owner reads the last pages
    /// of this one so that turning into it does not wait.
    next: Option<Next>,
    /// A short sleep that wakes the reader to draw ahead.
    nap: Option<TaskId>,
}

/// A part loading, or loaded, before it was asked for.
struct Next {
    part: usize,
    load: Option<Load>,
    bytes: Option<Vec<u8>>,
}

/// How near the end of a part the owner is when the next one starts to load.
const PRELOAD_PAGES: usize = 8;
/// Where the reading profiles are kept: how comics are read, and which way.
pub const PROFILES_KEY: &str = "comic-profiles";
/// Where the page-turn settings are kept, for books and comics alike: one
/// byte of [`kobo_ui::TurnStyle::bits`].
pub const TURNS_KEY: &str = "reader-turns";
/// Where the display options are kept, for books: the two bytes, low first,
/// of [`kobo_read::display::Display::bits`].
pub const DISPLAY_KEY: &str = "reader-display";
/// Where the type settings are kept, for books: the two bytes, low first,
/// of [`kobo_read::look::Look::bits`].
pub const LOOK_KEY: &str = "reader-look";
/// Where the comic reader's recent timings are kept.
const TIMING_KEY: &str = "comic-timing";

enum Stage {
    Manifest(Option<TaskId>),
    Fetch {
        task: Option<TaskId>,
        bytes: Vec<u8>,
    },
    Write(ShelfUpload, Part),
}

/// How long a download has really been running, with the time it was paused
/// left out, which is what a time left is worked out from.
#[derive(Clone, Copy, Debug)]
pub struct Pace {
    since: Option<Instant>,
    before: Duration,
}

impl Pace {
    #[must_use]
    pub fn started() -> Self {
        Self {
            since: Some(Instant::now()),
            before: Duration::ZERO,
        }
    }

    pub fn stop(&mut self) {
        if let Some(since) = self.since.take() {
            self.before += since.elapsed();
        }
    }

    pub fn go(&mut self) {
        self.since.get_or_insert_with(Instant::now);
    }

    /// Seconds left at the pace so far, once there is enough of it to judge by.
    #[must_use]
    pub fn left(&self, have: usize, total: usize) -> Option<u64> {
        let active =
            (self.before + self.since.map_or(Duration::ZERO, |s| s.elapsed())).as_secs_f64();
        if have == 0 || total <= have || active < 3.0 {
            return None;
        }
        #[allow(
            clippy::cast_precision_loss,
            clippy::cast_possible_truncation,
            clippy::cast_sign_loss
        )]
        Some((active * (total - have) as f64 / have as f64).ceil() as u64)
    }
}

/// A time left in words: "less than a minute", "about 12 min", "about 1 h 5 min".
#[must_use]
pub fn left_words(secs: u64) -> String {
    match secs {
        0..=59 => "less than a minute".to_owned(),
        60..=3599 => format!("about {} min", (secs + 30) / 60),
        _ => format!("about {} h {} min", secs / 3600, (secs % 3600 + 30) / 60),
    }
}

/// A comic being downloaded to the shelf, part by part.
struct Keep {
    entry: Entry,
    server: String,
    quality: Quality,
    manifest: Option<Manifest>,
    next: usize,
    stage: Stage,
    done: Vec<Part>,
    /// Asked to stop after the part in hand.
    paused: bool,
    /// Stopped, with no part in flight.
    idle: bool,
    pace: Pace,
}

/// What the offline module is to do with a comic's progress.
pub enum Step {
    /// Not this module's.
    Elsewhere,
    Event(Event),
    /// Every part is on the shelf: the comic may join the library.
    Kept(Book),
    /// The download stopped; these shelf files are no longer wanted.
    Abort(Vec<String>, Event),
}

/// What an action did to the comic being read.
pub enum Acted {
    Elsewhere,
    Handled,
    /// The owner moved: where they now are is worth keeping.
    Moved,
    Exit,
}

#[derive(Default)]
pub struct Comics {
    /// Whether the panel is colour, which the comic reader needs to be told.
    pub colour: bool,
    /// The kept comic with a part that is missing or unreadable.
    pub damaged: Option<u64>,
    /// How comics are read, as last kept; every comic opens with the one in use.
    pub profiles: Profiles,
    /// The front light as last known, for the reader's light button: none
    /// is offered until the light has answered.
    pub light: Option<u8>,
    pub warmth: Option<u8>,
    /// Where a tap turns the page, in books and comics alike.
    pub turns: kobo_ui::TurnStyle,
    /// How books are drawn: refreshes, which way up, dark, the rainbow.
    pub display: kobo_read::display::Display,
    /// How books are set: the face, line spacing, margins and alignment.
    pub look: kobo_read::look::Look,
    /// Which way up the reader is held, once its sensor has said.
    pub held: Option<kobo_ui::Orientation>,
    run: Option<Run>,
    keep: Option<Keep>,
}

fn fetch(
    context: &mut Context,
    server: &str,
    id: u64,
    quality: Quality,
    part: usize,
    offset: usize,
) -> Option<TaskId> {
    context.spawn_retrying(api::comic_part(
        server,
        id,
        quality,
        u32::try_from(part).ok()?,
        u32::try_from(offset).ok()?,
    ))
}

/// Whether a chunk that came back shows the part is complete, or fails it.
/// `None` is a chunk too big to be one; `Some(true)` is the last.
fn last_chunk(chunk: &[u8], so_far: usize) -> Option<bool> {
    let step = api::CHUNK as usize;
    (chunk.len() <= step && so_far + chunk.len() <= books::MAX_BYTES).then_some(chunk.len() < step)
}

impl Comics {
    // --- What the screens ask ------------------------------------------------------

    /// The comic that has just opened: its title, ids, and whether it is kept.
    #[must_use]
    pub fn opened(&self) -> Option<(String, u64, u64, bool)> {
        let run = self.run.as_ref()?;
        Some((run.title.clone(), run.id, run.file_id, run.kept.is_some()))
    }

    /// Whether a comic is on screen (as opposed to on its way).
    #[must_use]
    pub fn reading(&self) -> bool {
        self.run.as_ref().is_some_and(|run| run.view.is_some())
    }

    /// Whether a comic is being fetched, written or opened for the first time.
    #[must_use]
    pub fn busy(&self) -> bool {
        self.keep.is_some() || self.run.as_ref().is_some_and(|run| run.view.is_none())
    }

    #[must_use]
    pub fn working_on(&self, id: u64) -> bool {
        self.keep.as_ref().is_some_and(|keep| keep.entry.id == id)
            || self
                .run
                .as_ref()
                .is_some_and(|run| run.id == id && run.view.is_none())
    }

    /// The comic being downloaded, what has arrived, and which part it is on.
    #[must_use]
    pub fn progress(&self) -> Option<(u64, usize, String)> {
        let keep = self.keep.as_ref()?;
        let current = match &keep.stage {
            Stage::Fetch { bytes, .. } => bytes.len(),
            _ => 0,
        };
        let have: usize = keep.done.iter().map(|part| part.size).sum::<usize>() + current;
        let label = keep.manifest.map_or_else(
            || "Asking for the comic".to_owned(),
            |manifest| {
                let words = if keep.idle {
                    "Paused at part"
                } else if keep.paused {
                    "Pausing after part"
                } else {
                    "Downloading part"
                };
                format!(
                    "{words} {} of {}",
                    (keep.next + 1).min(manifest.parts()),
                    manifest.parts()
                )
            },
        );
        Some((keep.entry.id, have, label))
    }

    /// How much of the comic being downloaded has arrived, in whole percent,
    /// by its parts: the part in hand counts as the size of the ones before it.
    #[must_use]
    pub fn percent(&self) -> Option<u8> {
        let keep = self.keep.as_ref()?;
        let parts = keep.manifest?.parts().max(1);
        let done = keep.done.len();
        let part = match &keep.stage {
            Stage::Fetch { bytes, .. } if done > 0 => {
                let average = keep.done.iter().map(|part| part.size).sum::<usize>() / done;
                (bytes.len() * 1000 / average.max(1)).min(1000)
            }
            _ => 0,
        };
        u8::try_from(((done * 1000 + part) * 100 / (parts * 1000)).min(100)).ok()
    }

    /// What has arrived, what there will be (a guess from the parts so far),
    /// and the seconds left at the pace so far.
    #[must_use]
    pub fn pace_info(&self) -> Option<(usize, Option<usize>, Option<u64>)> {
        let keep = self.keep.as_ref()?;
        let (_, have, _) = self.progress()?;
        let done = keep.done.len();
        let total = (done > 0).then(|| {
            let finished: usize = keep.done.iter().map(|part| part.size).sum();
            finished / done * keep.manifest.map_or(1, Manifest::parts)
        });
        let left = total
            .filter(|_| !keep.idle)
            .and_then(|total| keep.pace.left(have, total));
        Some((have, total, left))
    }

    /// Whether the download has been asked to stop, or has.
    #[must_use]
    pub fn paused(&self) -> bool {
        self.keep.as_ref().is_some_and(|keep| keep.paused)
    }

    /// Pauses the download after the part in hand, or carries it on.
    pub fn pause(&mut self, context: &mut Context) -> Step {
        let Some(keep) = &mut self.keep else {
            return Step::Elsewhere;
        };
        keep.paused = !keep.paused;
        if !keep.paused && keep.idle {
            keep.idle = false;
            keep.pace.go();
            return self.keep_fetch(context);
        }
        Step::Event(Event::Repaint)
    }

    /// How far into the comic the page on screen is, in tenths of a percent.
    #[must_use]
    pub fn tenths(&self) -> Option<u16> {
        let (page, pages) = self.place()?;
        let tenths = if page + 1 >= pages {
            1000
        } else {
            page * 1000 / pages
        };
        u16::try_from(tenths.min(1000)).ok()
    }

    /// The page on screen counted over the whole comic, and how many there are.
    #[must_use]
    pub fn place(&self) -> Option<(u32, u32)> {
        let run = self.run.as_ref()?;
        let manifest = run.manifest?;
        let local = run.view.as_ref()?.reader().memory().page;
        let page = u32::try_from(run.part * manifest.per_part as usize + local).ok()?;
        Some((page.min(manifest.pages - 1), manifest.pages))
    }

    /// Whether the comic open is read right to left.
    #[cfg(test)]
    pub fn right_to_left(&self) -> Option<bool> {
        Some(
            self.run
                .as_ref()?
                .view
                .as_ref()?
                .reader()
                .memory()
                .right_to_left,
        )
    }

    /// What the reading screen shows: the comic, or a wait between its parts.
    #[must_use]
    pub fn screen(&self, title: &str) -> Option<Screen> {
        let run = self.run.as_ref()?;
        let view = run.view.as_ref()?;
        if run.load.is_some() {
            let parts = run.manifest.map_or(1, Manifest::parts);
            return Some(
                ScreenBuilder::new("grimmory-reading")
                    .top_bar(title)
                    .owns_back(true)
                    .activity(format!("Loading part {} of {parts}", run.part + 1), None)
                    .build(),
            );
        }
        Some(view.screen())
    }

    // --- Starting ----------------------------------------------------------------------

    /// Starts reading a comic straight from the server.
    pub fn read(
        &mut self,
        context: &mut Context,
        server: &str,
        entry: &Entry,
        quality: Quality,
    ) -> bool {
        let Some(task) = context.spawn_retrying(api::comic_manifest(server, entry.id, quality))
        else {
            return false;
        };
        self.run = Some(Run {
            id: entry.id,
            file_id: entry.file_id,
            title: entry.title.clone(),
            server: server.to_owned(),
            quality,
            kept: None,
            manifest: None,
            start: u32::from(entry.tenths.unwrap_or(0)),
            part: 0,
            land: Land::Page(0),
            view: None,
            load: Some(Load::Manifest(Some(task))),
            next: None,
            nap: None,
        });
        true
    }

    /// Starts reading a comic that is on the shelf.
    pub fn read_kept(&mut self, context: &mut Context, book: &Book) -> bool {
        let Some(copy) = &book.comic else {
            return false;
        };
        let manifest = Manifest {
            pages: copy.pages,
            per_part: copy.per_part,
            rtl: copy.rtl,
        };
        let part = (copy.page / copy.per_part) as usize;
        let mut run = Run {
            id: book.id,
            file_id: book.file_id,
            title: book.title.clone(),
            server: String::new(),
            quality: copy.quality,
            kept: Some(book.clone()),
            manifest: Some(manifest),
            start: copy.page,
            part,
            land: Land::Page((copy.page % copy.per_part) as usize),
            view: None,
            load: None,
            next: None,
            nap: None,
        };
        run.load = Some(Self::shelf_load(context, book, part));
        self.run = Some(run);
        true
    }

    fn shelf_load(context: &mut Context, book: &Book, part: usize) -> Load {
        let file = book.files().get(part).cloned().unwrap_or_default();
        let mut download = ShelfDownload::new(file).at_most(books::MAX_BYTES);
        download.start(context);
        Load::Shelf(download)
    }

    /// Starts downloading every part of a comic to the shelf.
    pub fn keep(
        &mut self,
        context: &mut Context,
        server: &str,
        entry: &Entry,
        quality: Quality,
    ) -> bool {
        let Some(task) = context.spawn_retrying(api::comic_manifest(server, entry.id, quality))
        else {
            return false;
        };
        self.keep = Some(Keep {
            entry: entry.clone(),
            server: server.to_owned(),
            quality,
            manifest: None,
            next: 0,
            stage: Stage::Manifest(Some(task)),
            paused: false,
            idle: false,
            pace: Pace::started(),
            done: Vec::new(),
        });
        true
    }

    // --- Stopping ----------------------------------------------------------------------

    /// Gives up whatever is on its way. Returns the shelf files a download
    /// had already written, which are no longer wanted.
    pub fn cancel(&mut self, context: &mut Context) -> Vec<String> {
        let mut unwanted = Vec::new();
        if let Some(keep) = self.keep.take() {
            match keep.stage {
                Stage::Manifest(Some(task))
                | Stage::Fetch {
                    task: Some(task), ..
                } => {
                    context.cancel(task);
                }
                _ => {}
            }
            unwanted = keep.done.iter().map(Part::file).collect();
            if let Stage::Write(_, part) = keep.stage {
                unwanted.push(part.file());
            }
        }
        if let Some(run) = &mut self.run {
            if let Some(
                Load::Manifest(Some(task))
                | Load::Part {
                    task: Some(task), ..
                },
            ) = run.load.take()
            {
                context.cancel(task);
            }
            if let Some(view) = &mut run.view {
                // Back from a wait between parts: the part that was on screen.
                view.reflow(context, context.metrics());
                return unwanted;
            }
        }
        if self.run.as_ref().is_some_and(|run| run.view.is_none()) {
            self.run = None;
        }
        unwanted
    }

    /// Puts the comic on screen away.
    pub fn close(&mut self, context: &mut Context) {
        if let Some(mut run) = self.run.take() {
            if let Some(
                Load::Manifest(Some(task))
                | Load::Part {
                    task: Some(task), ..
                },
            ) = run.load.take()
            {
                context.cancel(task);
            }
            Self::forget_next(context, &mut run);
            if let Some(nap) = run.nap.take() {
                context.cancel(nap);
            }
            if let Some(view) = &mut run.view {
                view.close(context);
            }
        }
    }

    // --- Answers -----------------------------------------------------------------------

    /// A fetch finished. `Elsewhere` when it was not this module's.
    pub fn task(&mut self, context: &mut Context, id: TaskId, outcome: &TaskOutcome) -> Step {
        if self.run.as_ref().is_some_and(|run| run.nap == Some(id)) {
            return self.woke(context);
        }
        if self.run.as_ref().is_some_and(|run| {
            matches!(&run.next, Some(Next { load: Some(Load::Part { task, .. }), .. }) if *task == Some(id))
        }) {
            return self.next_chunk(context, outcome);
        }
        if self.keep.as_ref().is_some_and(|keep| match &keep.stage {
            Stage::Manifest(task) | Stage::Fetch { task, .. } => *task == Some(id),
            Stage::Write(..) => false,
        }) {
            return self.keep_task(context, outcome);
        }
        let waiting = self.run.as_ref().is_some_and(|run| match &run.load {
            Some(Load::Manifest(task) | Load::Part { task, .. }) => *task == Some(id),
            _ => false,
        });
        if waiting {
            return self.run_task(context, outcome);
        }
        Step::Elsewhere
    }

    fn run_task(&mut self, context: &mut Context, outcome: &TaskOutcome) -> Step {
        let Some(run) = &mut self.run else {
            return Step::Elsewhere;
        };
        match (&mut run.load, outcome) {
            (Some(Load::Manifest(task)), TaskOutcome::Completed(bytes)) => {
                *task = None;
                let Some(manifest) = Manifest::parse(bytes) else {
                    return self.fail_run(
                        context,
                        "The server cut this comic in a way this reader cannot follow.",
                    );
                };
                let start = start_page(
                    u16::try_from(run.start).ok().filter(|t| *t > 0),
                    manifest.pages,
                );
                run.manifest = Some(manifest);
                run.start = start;
                run.part = (start / manifest.per_part) as usize;
                run.land = Land::Page((start % manifest.per_part) as usize);
                self.begin_part(context)
            }
            (Some(Load::Part { task, bytes }), TaskOutcome::Completed(chunk)) => {
                *task = None;
                let Some(last) = last_chunk(chunk, bytes.len()) else {
                    return self.fail_run(context, "A part of this comic is too big to hold.");
                };
                bytes.extend_from_slice(chunk);
                if last {
                    let bytes = std::mem::take(bytes);
                    return self.part_ready(context, bytes);
                }
                let (server, id, quality, part, have) = (
                    run.server.clone(),
                    run.id,
                    run.quality,
                    run.part,
                    bytes.len(),
                );
                match fetch(context, &server, id, quality, part, have) {
                    Some(next) => {
                        if let Some(Load::Part { task, .. }) = &mut run.load {
                            *task = Some(next);
                        }
                        Step::Event(Event::Repaint)
                    }
                    None => self.fail_run(context, "The download could not continue. Try again."),
                }
            }
            (_, TaskOutcome::Failed(error)) => {
                let error = *error;
                self.drop_load(context);
                Step::Event(Event::Failed(error))
            }
            _ => {
                self.drop_load(context);
                Step::Event(Event::Said(BannerLevel::Info, "Download cancelled.".into()))
            }
        }
    }

    /// Starts the part the run is now on, from the server or the shelf.
    fn begin_part(&mut self, context: &mut Context) -> Step {
        let Some(run) = &mut self.run else {
            return Step::Elsewhere;
        };
        match run.next.take() {
            Some(Next {
                part,
                bytes: Some(bytes),
                ..
            }) if part == run.part => {
                return self.part_ready(context, bytes);
            }
            Some(Next {
                part,
                load: Some(load),
                ..
            }) if part == run.part => {
                // Still on its way: it is the part being waited for now.
                run.load = Some(load);
                return Step::Event(Event::Repaint);
            }
            other => {
                if let Some(mut gone) = other {
                    Self::cancel_next(context, &mut gone);
                }
            }
        }
        if let Some(book) = run.kept.clone() {
            run.load = Some(Self::shelf_load(context, &book, run.part));
            return Step::Event(Event::Repaint);
        }
        match fetch(context, &run.server, run.id, run.quality, run.part, 0) {
            Some(task) => {
                run.load = Some(Load::Part {
                    task: Some(task),
                    bytes: Vec::new(),
                });
                Step::Event(Event::Repaint)
            }
            None => self.fail_run(context, "The download could not start. Try again."),
        }
    }

    /// A whole part is in hand: open it, on the page the run is landing on.
    fn part_ready(&mut self, context: &mut Context, bytes: Vec<u8>) -> Step {
        let (colour, profiles, light, warmth) =
            (self.colour, self.profiles, self.light, self.warmth);
        let Some(run) = &mut self.run else {
            return Step::Elsewhere;
        };
        run.load = None;
        let Some(manifest) = run.manifest else {
            return Step::Elsewhere;
        };
        // The pictures of the part on screen are let go before the next one is
        // drawn, since both are painted under the same handle.
        let before = run.view.take().map(|mut view| {
            let memory = view.reader().memory().clone();
            view.close(context);
            memory
        });
        let title = if manifest.parts() > 1 {
            format!("{} · {}/{}", run.title, run.part + 1, manifest.parts())
        } else {
            run.title.clone()
        };
        let (opening, size) = (std::time::Instant::now(), bytes.len());
        let Ok(mut view) = ComicView::open_unpainted(context, bytes, &title) else {
            self.run = None;
            return Step::Event(if before.is_some() {
                Event::Left
            } else {
                Event::Said(
                    BannerLevel::Error,
                    "This is not a comic this reader can open.".into(),
                )
            });
        };
        if colour {
            view.use_colour(true);
        }
        view.use_profiles(profiles);
        view.set_turn_style(self.turns);
        if let Some(light) = light {
            view.offer_light(light, warmth);
        }
        view.number_pages(
            run.part * manifest.per_part as usize,
            manifest.pages as usize,
        );
        let comic = view.reader().comic();
        let last = comic.pages.len().saturating_sub(1);
        let local = match run.land {
            Land::Page(page) => page.min(last),
            Land::Last => last,
        };
        let mut memory = before.unwrap_or_else(|| {
            // Read the way the profile in use reads, and right to left
            // whatever it says when the comic itself says so.
            let mut fresh = Memory::new(comic);
            profiles.look().apply(&mut fresh);
            fresh.right_to_left |= manifest.rtl;
            fresh
        });
        memory.page = local;
        // The one drawing of the page: colour and place are already chosen.
        match memory.encode(comic) {
            Ok(encoded) => view.restore(context, Some(&encoded)),
            Err(_) => view.reflow(context, context.metrics()),
        }
        view.note_timing(format!(
            "part {} opened in {}ms ({} KB)",
            run.part + 1,
            opening.elapsed().as_millis(),
            size / 1024
        ));
        run.view = Some(view);
        self.nap(context);
        Step::Event(Event::Opened)
    }

    // --- Drawing ahead ---------------------------------------------------------------

    /// Asks to be woken in a moment, to draw ahead while the owner reads. Only
    /// when the runtime has lanes to spare: the nap holds one, and the saving
    /// of the place and the fetch of the next part each need one too.
    fn nap(&mut self, context: &mut Context) {
        let spare = context.tasks_in_flight() < 2;
        if let Some(run) = &mut self.run {
            if spare && run.nap.is_none() && run.load.is_none() && run.view.is_some() {
                // No wait: the sleep only lets the turn's page go to the panel
                // before the next one is drawn. A second's nap meant a reader
                // turning every two seconds rarely found the page ready.
                run.nap = context.spawn(Task::Sleep { seconds: 0 });
            }
        }
    }

    /// The nap is over: draw the page a turn will show, and begin the next part
    /// when the owner is near the end of this one.
    fn woke(&mut self, context: &mut Context) -> Step {
        let Some(run) = &mut self.run else {
            return Step::Elsewhere;
        };
        run.nap = None;
        if run.load.is_none() {
            if let Some(view) = &mut run.view {
                view.prefetch();
                // Kept where it can be read off the reader: what each turn
                // cost, stage by stage. A few hundred bytes, once per turn.
                context
                    .store()
                    .save(TIMING_KEY, view.timings().into_bytes());
            }
            self.look_ahead(context);
        }
        Step::Event(Event::Quiet)
    }

    /// Starts loading the part after this one once the owner is near its end.
    fn look_ahead(&mut self, context: &mut Context) {
        let Some(run) = &mut self.run else {
            return;
        };
        let (Some(manifest), Some(view)) = (run.manifest, &run.view) else {
            return;
        };
        let next = run.part + 1;
        let pages = view.reader().comic().pages.len();
        if run.next.is_some()
            || next >= manifest.parts()
            || view.reader().memory().page + PRELOAD_PAGES < pages
        {
            return;
        }
        let load = if let Some(book) = run.kept.clone() {
            Self::shelf_load(context, &book, next)
        } else {
            match fetch(context, &run.server, run.id, run.quality, next, 0) {
                Some(task) => Load::Part {
                    task: Some(task),
                    bytes: Vec::new(),
                },
                None => return,
            }
        };
        run.next = Some(Next {
            part: next,
            load: Some(load),
            bytes: None,
        });
    }

    /// A chunk of the part loading ahead came from the server.
    fn next_chunk(&mut self, context: &mut Context, outcome: &TaskOutcome) -> Step {
        let Some(run) = &mut self.run else {
            return Step::Elsewhere;
        };
        let Some(next) = &mut run.next else {
            return Step::Elsewhere;
        };
        let Some(Load::Part { task, bytes }) = &mut next.load else {
            return Step::Elsewhere;
        };
        *task = None;
        // A part that fails here is simply loaded when it is asked for.
        let last = match outcome {
            TaskOutcome::Completed(chunk) => {
                last_chunk(chunk, bytes.len()).inspect(|_| bytes.extend_from_slice(chunk))
            }
            _ => None,
        };
        match last {
            Some(true) => {
                next.bytes = Some(std::mem::take(bytes));
                next.load = None;
            }
            Some(false) => {
                match fetch(
                    context,
                    &run.server,
                    run.id,
                    run.quality,
                    next.part,
                    bytes.len(),
                ) {
                    Some(more) => *task = Some(more),
                    None => next.load = None,
                }
            }
            None => next.load = None,
        }
        Step::Event(Event::Quiet)
    }

    /// The shelf answered for the part loading ahead.
    fn next_shelf(run: &mut Run, context: &mut Context, result: &kobo_sdk::StoreResult) -> Step {
        let Some(next) = &mut run.next else {
            return Step::Elsewhere;
        };
        let Some(Load::Shelf(download)) = &mut next.load else {
            return Step::Elsewhere;
        };
        match download.advance(context, result) {
            ShelfProgress::Elsewhere => Step::Elsewhere,
            ShelfProgress::Moving { .. } => Step::Event(Event::Quiet),
            ShelfProgress::Failed(_) => {
                next.load = None;
                Step::Event(Event::Quiet)
            }
            ShelfProgress::Done => {
                let Some(Load::Shelf(download)) = next.load.take() else {
                    return Step::Elsewhere;
                };
                let bytes = download.take();
                let sound = run
                    .kept
                    .as_ref()
                    .and_then(|book| book.parts().get(next.part).cloned())
                    .is_some_and(|part| part.verifies(&bytes));
                next.bytes = sound.then_some(bytes);
                Step::Event(Event::Quiet)
            }
        }
    }

    fn cancel_next(context: &mut Context, next: &mut Next) {
        if let Some(Load::Part {
            task: Some(task), ..
        }) = next.load.take()
        {
            context.cancel(task);
        }
    }

    fn forget_next(context: &mut Context, run: &mut Run) {
        if let Some(mut next) = run.next.take() {
            Self::cancel_next(context, &mut next);
        }
    }

    fn fail_run(&mut self, context: &mut Context, why: &str) -> Step {
        self.drop_load(context);
        Step::Event(Event::Said(BannerLevel::Error, why.into()))
    }

    /// Abandons what was loading. A part that was on screen is drawn again;
    /// a comic that was never opened simply ends.
    fn drop_load(&mut self, context: &mut Context) {
        let Some(run) = &mut self.run else {
            return;
        };
        run.load = None;
        if let Some(view) = &mut run.view {
            view.reflow(context, context.metrics());
        } else {
            self.run = None;
        }
    }

    /// The shelf answered. `Elsewhere` when it was not this module's.
    pub fn shelf(
        &mut self,
        context: &mut Context,
        name: &str,
        result: &kobo_sdk::StoreResult,
    ) -> Step {
        if let Some(keep) = &mut self.keep {
            if let Stage::Write(upload, _) = &mut keep.stage {
                match upload.advance(context, result) {
                    ShelfProgress::Done => return self.part_written(context),
                    ShelfProgress::Failed(error) => {
                        // Two different faults, and one message cannot be
                        // right for both: this app's allowance and the card.
                        return self.abort(
                            context,
                            if error == kobo_sdk::StoreError::TooFull {
                                "This app has no more room for downloads. Remove a downloaded book and try again."
                            } else {
                                "The comic was not saved. Free some space and download it again."
                            },
                        );
                    }
                    ShelfProgress::Moving { .. } => return Step::Event(Event::Repaint),
                    ShelfProgress::Elsewhere => {}
                }
            }
        }
        let Some(run) = &mut self.run else {
            return Step::Elsewhere;
        };
        let Some(Load::Shelf(download)) = &mut run.load else {
            return Self::next_shelf(run, context, result);
        };
        let _ = name;
        match download.advance(context, result) {
            ShelfProgress::Done => {
                let Some(Load::Shelf(download)) = run.load.take() else {
                    return Step::Elsewhere;
                };
                let bytes = download.take();
                let expected = run
                    .kept
                    .as_ref()
                    .and_then(|book| book.parts().get(run.part).cloned());
                if expected.is_some_and(|part| part.verifies(&bytes)) {
                    self.part_ready(context, bytes)
                } else {
                    self.damaged_part(context)
                }
            }
            ShelfProgress::Failed(_) => self.damaged_part(context),
            ShelfProgress::Moving { .. } => Step::Event(Event::Repaint),
            ShelfProgress::Elsewhere => Self::next_shelf(run, context, result),
        }
    }

    /// A part of a kept comic is missing or does not match what was saved.
    fn damaged_part(&mut self, context: &mut Context) -> Step {
        self.damaged = self.run.as_ref().map(|run| run.id);
        self.drop_load(context);
        Step::Event(Event::Said(
            BannerLevel::Error,
            "The saved comic is incomplete or unreadable. Download it again.".into(),
        ))
    }

    // --- Downloading ---------------------------------------------------------------

    fn keep_task(&mut self, context: &mut Context, outcome: &TaskOutcome) -> Step {
        let Some(keep) = &mut self.keep else {
            return Step::Elsewhere;
        };
        match (&mut keep.stage, outcome) {
            (Stage::Manifest(task), TaskOutcome::Completed(bytes)) => {
                *task = None;
                let Some(manifest) = Manifest::parse(bytes) else {
                    return self.abort(
                        context,
                        "The server cut this comic in a way this reader cannot follow.",
                    );
                };
                keep.manifest = Some(manifest);
                self.keep_fetch(context)
            }
            (Stage::Fetch { task, bytes }, TaskOutcome::Completed(chunk)) => {
                *task = None;
                let Some(last) = last_chunk(chunk, bytes.len()) else {
                    return self.abort(context, "A part of this comic is too big to hold.");
                };
                bytes.extend_from_slice(chunk);
                if !last {
                    let have = bytes.len();
                    return match fetch(
                        context,
                        &keep.server.clone(),
                        keep.entry.id,
                        keep.quality,
                        keep.next,
                        have,
                    ) {
                        Some(next) => {
                            if let Stage::Fetch { task, .. } = &mut keep.stage {
                                *task = Some(next);
                            }
                            Step::Event(Event::Repaint)
                        }
                        None => self.abort(context, "The download could not continue. Try again."),
                    };
                }
                let bytes = std::mem::take(bytes);
                if kobo_comic::inspect(&bytes).is_err() {
                    return self.abort(context, "A part of this comic arrived damaged. Try again.");
                }
                let part = Part::from_bytes(&bytes);
                let mut upload = ShelfUpload::new(part.file(), bytes);
                upload.start(context);
                keep.stage = Stage::Write(upload, part);
                Step::Event(Event::Repaint)
            }
            (_, TaskOutcome::Failed(error)) => {
                let error = *error;
                let files = self.discard(context);
                Step::Abort(files, Event::Failed(error))
            }
            _ => {
                let files = self.discard(context);
                Step::Abort(
                    files,
                    Event::Said(BannerLevel::Info, "Download cancelled.".into()),
                )
            }
        }
    }

    fn keep_fetch(&mut self, context: &mut Context) -> Step {
        let Some(keep) = &mut self.keep else {
            return Step::Elsewhere;
        };
        if keep.paused {
            keep.idle = true;
            keep.pace.stop();
            keep.stage = Stage::Manifest(None);
            return Step::Event(Event::Repaint);
        }
        let (server, id, quality, next) =
            (keep.server.clone(), keep.entry.id, keep.quality, keep.next);
        match fetch(context, &server, id, quality, next, 0) {
            Some(task) => {
                keep.stage = Stage::Fetch {
                    task: Some(task),
                    bytes: Vec::new(),
                };
                Step::Event(Event::Repaint)
            }
            None => self.abort(context, "The download could not start. Try again."),
        }
    }

    fn part_written(&mut self, context: &mut Context) -> Step {
        let Some(keep) = &mut self.keep else {
            return Step::Elsewhere;
        };
        let Stage::Write(_, part) = std::mem::replace(&mut keep.stage, Stage::Manifest(None))
        else {
            return Step::Elsewhere;
        };
        keep.done.push(part);
        keep.next += 1;
        let manifest = keep.manifest.unwrap_or(Manifest {
            pages: 1,
            per_part: 1,
            rtl: false,
        });
        if keep.next < manifest.parts() {
            return self.keep_fetch(context);
        }
        let Some(keep) = self.keep.take() else {
            return Step::Elsewhere;
        };
        let copy = ComicCopy {
            pages: manifest.pages,
            per_part: manifest.per_part,
            rtl: manifest.rtl,
            quality: keep.quality,
            page: 0,
            rest: Vec::new(),
        };
        match Book::for_comic(
            keep.entry.id,
            keep.entry.file_id,
            &keep.entry.title,
            &keep.entry.authors,
            copy,
            keep.done.clone(),
        ) {
            Ok(book) => Step::Kept(book),
            Err(_) => Step::Abort(
                keep.done.iter().map(Part::file).collect(),
                Event::Said(
                    BannerLevel::Error,
                    "The downloaded comic has invalid details.".into(),
                ),
            ),
        }
    }

    /// Stops a download and says why. The parts already written come off.
    fn abort(&mut self, context: &mut Context, why: &str) -> Step {
        let files = self.discard(context);
        Step::Abort(files, Event::Said(BannerLevel::Error, why.into()))
    }

    fn discard(&mut self, context: &mut Context) -> Vec<String> {
        let Some(keep) = self.keep.take() else {
            return Vec::new();
        };
        if let Stage::Manifest(Some(task))
        | Stage::Fetch {
            task: Some(task), ..
        } = keep.stage
        {
            context.cancel(task);
        }
        let mut files: Vec<String> = keep.done.iter().map(Part::file).collect();
        if let Stage::Write(_, part) = keep.stage {
            files.push(part.file());
        }
        files
    }

    // --- Reading ---------------------------------------------------------------------

    /// Offers an action to the comic on screen.
    pub fn act(&mut self, context: &mut Context, action: ActionId) -> Acted {
        let Some(run) = &mut self.run else {
            return Acted::Elsewhere;
        };
        if run.view.is_none() {
            return Acted::Elsewhere;
        }
        if run.load.is_some() {
            // Between parts the only thing to do is give up waiting.
            if action == ActionId::BACK {
                let _ = self.cancel(context);
            }
            return Acted::Handled;
        }
        let Some(view) = &mut run.view else {
            return Acted::Elsewhere;
        };
        let before = view.reader().memory().page;
        let started = std::time::Instant::now();
        let outcome = view.act(context, action);
        if let Some(profiles) = view.take_profiles() {
            self.profiles = profiles;
            context.store().save(PROFILES_KEY, profiles.encode());
        }
        if view.turn_style() != self.turns {
            self.turns = view.turn_style();
            context.store().save(TURNS_KEY, vec![self.turns.bits()]);
        }
        let moved = view.reader().memory().page != before;
        if moved {
            view.note_timing(format!(
                "tap handled in {}ms",
                started.elapsed().as_millis()
            ));
        }
        let forward = action == action_id("comic-next");
        let backward = action == action_id("comic-previous");
        if outcome == Outcome::Changed && (moved || !(forward || backward)) {
            self.nap(context);
        }
        match outcome {
            Outcome::Exit => Acted::Exit,
            Outcome::Jump(page) => self.jump_to(context, page),
            Outcome::Elsewhere | Outcome::RetrySave => Acted::Elsewhere,
            Outcome::Changed if (forward || backward) && !moved => self.cross(context, forward),
            Outcome::Changed if moved => Acted::Moved,
            Outcome::Changed => Acted::Handled,
        }
    }

    /// The owner chose a page in another part: open that part, at that page.
    fn jump_to(&mut self, context: &mut Context, page: usize) -> Acted {
        let Some(run) = &mut self.run else {
            return Acted::Handled;
        };
        let Some(manifest) = run.manifest else {
            return Acted::Handled;
        };
        let per_part = manifest.per_part as usize;
        let part = page / per_part;
        if part >= manifest.parts() {
            return Acted::Handled;
        }
        let was = run.part;
        run.part = part;
        run.land = Land::Page(page % per_part);
        let opened = matches!(self.begin_part(context), Step::Event(Event::Opened));
        if let Some(run) = &mut self.run {
            if run.load.is_none() && !opened {
                // The fetch could not start: stay on the part that is open.
                run.part = was;
            }
        }
        if opened {
            Acted::Moved
        } else {
            Acted::Handled
        }
    }

    /// The owner turned past the end of a part: fetch the one beyond.
    fn cross(&mut self, context: &mut Context, forward: bool) -> Acted {
        let Some(run) = &mut self.run else {
            return Acted::Handled;
        };
        let Some(manifest) = run.manifest else {
            return Acted::Handled;
        };
        let parts = manifest.parts();
        if forward && run.part + 1 < parts {
            run.part += 1;
            run.land = Land::Page(0);
        } else if !forward && run.part > 0 {
            run.part -= 1;
            run.land = Land::Last;
        } else {
            return Acted::Handled;
        }
        // A part already in hand opens at once, with nothing left loading.
        let opened = matches!(self.begin_part(context), Step::Event(Event::Opened));
        if let Some(run) = &mut self.run {
            if run.load.is_none() && !opened {
                // The fetch could not start: stay on the part that is open.
                run.part = if forward { run.part - 1 } else { run.part + 1 };
            }
        }
        if opened {
            Acted::Moved
        } else {
            Acted::Handled
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_servers_cut_is_taken_only_when_it_adds_up() {
        let good = br#"{"quality":"small","pageCount":100,"pagesPerPart":30,"partCount":4,"rightToLeft":true}"#;
        let manifest = Manifest::parse(good).unwrap();
        assert_eq!(manifest.parts(), 4);
        assert!(manifest.rtl);
        for bad in [
            &br#"{"pageCount":100,"pagesPerPart":30,"partCount":3}"#[..],
            br#"{"pageCount":0,"pagesPerPart":30,"partCount":0}"#,
            br#"{"pageCount":100,"pagesPerPart":0,"partCount":1}"#,
            br#"{"pageCount":100000,"pagesPerPart":1,"partCount":100000}"#,
            br#"{"pageCount":10}"#,
            b"not json",
        ] {
            assert!(Manifest::parse(bad).is_none());
        }
        let plain = br#"{"pageCount":5,"pagesPerPart":5,"partCount":1}"#;
        assert!(!Manifest::parse(plain).unwrap().rtl);
    }

    #[test]
    fn a_comic_opens_where_the_owner_was_and_a_finished_one_starts_again() {
        assert_eq!(start_page(None, 200), 0);
        assert_eq!(start_page(Some(0), 200), 0);
        assert_eq!(start_page(Some(500), 200), 100);
        assert_eq!(start_page(Some(989), 200), 197);
        assert_eq!(start_page(Some(1000), 200), 0);
        assert_eq!(start_page(Some(500), 1), 0);
    }

    #[test]
    fn a_chunk_ends_the_part_only_when_it_is_short() {
        let full = vec![0u8; api::CHUNK as usize];
        assert_eq!(last_chunk(&full, 0), Some(false));
        assert_eq!(last_chunk(&full[..10], 0), Some(true));
        assert_eq!(last_chunk(&[], 5), Some(true));
        let too_big = vec![0u8; api::CHUNK as usize + 1];
        assert_eq!(last_chunk(&too_big, 0), None);
        assert_eq!(last_chunk(&full, books::MAX_BYTES), None);
    }
}

#[cfg(test)]
mod pace_tests {
    use super::*;

    #[test]
    fn a_time_left_is_said_in_minutes_and_waits_for_a_pace() {
        assert_eq!(left_words(20), "less than a minute");
        assert_eq!(left_words(12 * 60), "about 12 min");
        assert_eq!(left_words(3600 + 65 * 60 % 3600), "about 1 h 5 min");
        // Not enough running time yet to judge by.
        assert_eq!(Pace::started().left(10, 100), None);
        // A pace of 10 in 30 s leaves 270 s for the other 90.
        let pace = Pace {
            since: None,
            before: Duration::from_secs(30),
        };
        assert_eq!(pace.left(10, 100), Some(270));
        assert_eq!(pace.left(0, 100), None);
        assert_eq!(pace.left(100, 100), None);
    }
}
