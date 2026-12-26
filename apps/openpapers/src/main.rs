//! Open Papers: research papers in medicine and biology, set as pages.
//!
//! Europe PMC is asked what there is, and the open part of the archive it
//! shares is asked for the text and the figures. Only papers whose licence
//! allows their form to be changed are opened, because setting one as pages
//! changes it. `licence` holds that rule, `paper` turns the journals' markup
//! into a page, and the reading itself is done by the reader the whole device
//! shares.

mod files;
mod inline;
mod library;
mod licence;
mod paper;
mod reference;
mod screens;
mod search;
#[cfg(test)]
mod tests;
mod tree;

use files::Folder;
use kobo_bookview::offline::{Heard, Keeper, FILE_PREFIX, INDEX_KEY, NO_ROOM};
use kobo_bookview::positions::{self, Progress};
use kobo_bookview::{BookView, Step};
use kobo_read::{Memory, Outcome};
use kobo_sdk::failure::{Problem, Service};
use kobo_sdk::keyboard::{TextEntry, Typing};
use kobo_sdk::prelude::*;
use kobo_sdk::{Task, TaskId, TaskOutcome, TextHit, TextSweep};
use library::{Library, Place, Searches, Text, Trail};
use search::{Order, Paper, Query};
use std::collections::{BTreeSet, VecDeque};
use std::process::ExitCode;

const APP: &str = "openpapers";

/// What is kept in the store, besides the shared records of places and of
/// papers kept with their pictures.
const LIBRARY_KEY: &str = "library-v1";
const TRAIL_KEY: &str = "trail-v1";
const SEARCHES_KEY: &str = "searches-v1";

const MOST_FETCHED: u32 = 4 * 1024 * 1024;
/// The most markup the reader is given. A page with more marks in it than
/// this takes longer to lay out than anybody waits.
const MOST_MARKS: usize = 100_000;
/// Papers looked up one at a time, which are in no list.
const SEEN: usize = 20;

/// The most results gone through. Past this, other words serve better, and
/// every page turned measures all the rows again.
const MOST_FOUND: usize = 200;

/// Actions.
const SEARCH: &str = "search";
const LIBRARY: &str = "library";
const READ: &str = "read";
const KEEP: &str = "keep";
const REMOVE: &str = "remove";
const RETRY: &str = "retry";
const ORDER: &str = "order";
const FORGET: &str = "forget-search";
const EARLIER: &str = "list-back";
const LATER: &str = "list-next";
const CONTINUE: &str = "continue";
/// Followed by the number of a paper, a subject or a search.
const OPEN: &str = "open-";
const SUBJECT: &str = "subject-";
const ASKED: &str = "asked-";

/// Something to be fetched.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Want {
    /// The first papers of a search, and the ones after those.
    Found,
    More,
    /// What a paper is, where its files are, and its text.
    About(u32),
    Files(u32),
    Text(u32),
}

impl Want {
    const fn paper(self) -> Option<u32> {
        match self {
            Self::Found | Self::More => None,
            Self::About(number) | Self::Files(number) | Self::Text(number) => Some(number),
        }
    }
}

/// Work given a callback of its own, so that the panel can say what is
/// happening before it starts.
enum Labour {
    /// Making a page of a paper's markup.
    Setting(u32, String),
    /// Laying the page out.
    Opening(u32),
}

/// One file on its way to or from the shelf. They go one at a time, because
/// a refusal does not say which file it is about.
enum Carry {
    Down(ShelfDownload),
    Up(ShelfUpload),
}

impl Carry {
    fn name(&self) -> &str {
        match self {
            Self::Down(file) => file.name(),
            Self::Up(file) => file.name(),
        }
    }
}

#[derive(Default)]
struct App {
    trail: Trail,
    library: Library,
    searches: Searches,
    progress: Progress,
    /// Papers kept with their pictures.
    keeper: Keeper,
    /// Records still to arrive before the place left last time can be opened.
    awaited: BTreeSet<&'static str>,
    started: bool,

    query: Query,
    order: Order,
    /// The papers found so far. Nothing means that nobody has answered.
    found: Option<Vec<Paper>>,
    count: u64,
    cursor: Option<String>,
    seen: VecDeque<Paper>,

    fetching: Vec<(TaskId, Want)>,
    folders: VecDeque<(u32, Folder)>,
    labour: VecDeque<Labour>,
    labour_task: Option<TaskId>,
    carrying: Option<Carry>,
    to_carry: VecDeque<Carry>,

    /// What went wrong, and what trying again would fetch.
    trouble: Option<(Problem, Want)>,
    /// A sentence about something that could not be done.
    notice: Option<String>,
    /// A paper being fetched so that it can be kept.
    keeping: Option<u32>,
    /// Papers whose pictures are on their way to the shelf.
    landing: BTreeSet<u32>,
    /// A paper being read back from the shelf with its pictures.
    opening: Option<u32>,

    entry: TextEntry,
    /// The last paper made into a page, so that keeping it or going back to
    /// it does not make it again.
    page: Option<(u32, Text)>,
    view: BookView,
    open: Option<u32>,
}

/// The name a paper is known by, here and in the archive.
fn name_of(number: u32) -> String {
    format!("PMC{number}")
}

fn file_of(number: u32) -> String {
    format!("text-{number}")
}

fn number_of(file: &str) -> Option<u32> {
    file.strip_prefix("text-")?.parse().ok()
}

/// The name a paper's place is remembered under.
fn place_of(number: u32) -> String {
    positions::identity(&reference::address(number))
}

impl App {
    fn show(&mut self, context: &mut Context) {
        let here = self.trail.here();
        let screen = match here {
            Place::Reading(number) if self.open == Some(number) => self.page_of(context, number),
            _ => self.screen(context),
        };
        context.set_screen(screen.with_own_back(here != Place::Home));
    }

    fn go(&mut self, context: &mut Context, place: Place) {
        self.leave();
        self.trail.go(place);
        self.arrive(context);
    }

    fn back(&mut self, context: &mut Context) {
        self.leave();
        // A paper backed out of before it came is not worth its traffic,
        // unless it is wanted for later.
        let keeping = self.keeping;
        self.stop_fetching(context, |want| want.paper() == keeping && keeping.is_some());
        self.trail.back();
        self.arrive(context);
    }

    fn leave(&mut self) {
        self.trouble = None;
        self.notice = None;
    }

    fn arrive(&mut self, context: &mut Context) {
        match self.trail.here() {
            Place::Reading(number) => self.open(context, number),
            Place::Paper(number) if self.entry(number).is_none() => {
                self.fetch(context, Want::About(number));
            }
            Place::Found if self.found.is_none() => self.fetch(context, Want::Found),
            _ => {}
        }
        context.store().save(TRAIL_KEY, self.trail.encode());
        self.show(context);
    }

    /// What is known about a paper.
    fn entry(&self, number: u32) -> Option<&Paper> {
        let listed = self.found.iter().flatten().chain(&self.seen);
        listed
            .chain(self.library.iter().map(|held| &held.paper))
            .find(|paper| paper.number == number)
    }

    // Searching.

    fn look_for(&mut self, context: &mut Context, query: Query) {
        if self.searches.note(&query) {
            self.save_searches(context);
        }
        self.order = query.first_order();
        self.query = query;
        self.ask_again();
    }

    fn ask_again(&mut self) {
        self.found = None;
        self.count = 0;
        self.cursor = None;
    }

    fn took_results(&mut self, want: Want, bytes: &[u8]) {
        let Some(found) = search::read(bytes) else {
            // The service answers with a page of its own when it is down, and
            // says that all is well.
            self.notice =
                Some("Europe PMC did not send a list of papers. Try again later.".to_owned());
            if want == Want::More {
                self.trail.turn(false);
            }
            return;
        };
        self.cursor = found.cursor;
        if want == Want::Found {
            self.count = found.count;
            self.found = Some(found.papers);
            return;
        }
        let papers = self.found.get_or_insert_with(Vec::new);
        for paper in found.papers {
            if papers.iter().all(|known| known.number != paper.number) {
                papers.push(paper);
            }
        }
        if papers.len() >= MOST_FOUND {
            self.cursor = None;
        }
    }

    // Fetching.

    fn is_fetching(&self, wanted: impl Fn(Want) -> bool) -> bool {
        self.fetching.iter().any(|(_, want)| wanted(*want))
    }

    /// Stops every fetch but the ones `stays` says yes to.
    fn stop_fetching(&mut self, context: &mut Context, stays: impl Fn(Want) -> bool) {
        self.fetching.retain(|(task, want)| {
            let stays = stays(*want);
            if !stays {
                context.cancel(*task);
            }
            stays
        });
    }

    fn fetch(&mut self, context: &mut Context, want: Want) {
        if self.is_fetching(|current| current == want) {
            return;
        }
        // Whatever was on the way was for the screen before this one, except
        // a paper that is to be kept.
        let keeping = self.keeping;
        self.stop_fetching(context, |current| {
            current.paper() == keeping && keeping.is_some()
        });
        self.trouble = None;
        let url = match want {
            Want::Found => self.query.address(self.order, None),
            Want::More => self.query.address(self.order, self.cursor.as_deref()),
            Want::About(number) => search::about(number),
            Want::Files(number) => files::list_of(number),
            Want::Text(number) => match self.folder(number) {
                Some(folder) => folder.text.clone(),
                None => return self.fetch(context, Want::Files(number)),
            },
        };
        let task = context.spawn_retrying(Task::Fetch {
            url,
            offset: 0,
            max_bytes: MOST_FETCHED,
            credential: None,
            headers: Vec::new(),
        });
        if let Some(task) = task {
            self.fetching.push((task, want));
        } else {
            self.keeping.take_if(|kept| want.paper() == Some(*kept));
            self.notice =
                Some("The reader is busy with other work. Try again in a moment.".to_owned());
        }
    }

    fn folder(&self, number: u32) -> Option<&Folder> {
        self.folders
            .iter()
            .find(|(known, _)| *known == number)
            .map(|(_, folder)| folder)
    }

    /// Starts on the text of a paper, or says why it cannot be had.
    fn fetch_text(&mut self, context: &mut Context, number: u32) {
        let Some(paper) = self.entry(number).cloned() else {
            self.fetch(context, Want::About(number));
            return;
        };
        if paper.licence.allows() {
            // The list it was in may be gone by the time its text comes.
            self.remember(paper);
            self.fetch(context, Want::Files(number));
        } else {
            self.not_allowed(number, &paper.licence.name);
        }
    }

    fn remember(&mut self, paper: Paper) {
        self.seen.retain(|known| known.number != paper.number);
        if self.seen.len() >= SEEN {
            self.seen.pop_front();
        }
        self.seen.push_back(paper);
    }

    fn not_allowed(&mut self, number: u32, licence: &str) {
        self.keeping.take_if(|kept| *kept == number);
        self.notice = Some(if licence.is_empty() {
            "This paper has no licence that allows it to be set as pages.".to_owned()
        } else {
            format!("This paper's licence, {licence}, does not allow it to be set as pages.")
        });
    }

    fn fetched(&mut self, context: &mut Context, want: Want, outcome: TaskOutcome) {
        let service = match want {
            Want::Files(_) => Service::new(files::STORE_NAME),
            Want::Text(number) if self.folder(number).is_some_and(|f| !f.files.is_empty()) => {
                Service::new(files::STORE_NAME)
            }
            _ => Service::new("Europe PMC"),
        };
        if let Some(problem) = service.problem(&outcome) {
            self.trouble = Some((problem, want));
            self.keeping.take_if(|kept| want.paper() == Some(*kept));
            if want == Want::More && self.trail.here() == Place::Found {
                self.trail.turn(false);
            }
            return;
        }
        let TaskOutcome::Completed(bytes) = outcome else {
            return;
        };
        match want {
            Want::Found => self.took_results(want, &bytes),
            Want::More => {
                self.took_results(want, &bytes);
                // They may all have fitted under the ones already shown.
                if self.past_the_end(context) {
                    self.trail.turn(false);
                }
            }
            Want::About(number) => self.learnt(context, number, &bytes),
            Want::Files(number) => {
                let folder =
                    files::read(number, &bytes).unwrap_or_else(|| files::without_pictures(number));
                self.folders.retain(|(known, _)| *known != number);
                self.folders.push_back((number, folder));
                if self.folders.len() > 3 {
                    self.folders.pop_front();
                }
                self.fetch(context, Want::Text(number));
            }
            Want::Text(number) => {
                let markup = String::from_utf8_lossy(&bytes).into_owned();
                self.work(context, Labour::Setting(number, markup));
            }
        }
    }

    fn learnt(&mut self, context: &mut Context, number: u32, bytes: &[u8]) {
        let paper = search::read(bytes)
            .into_iter()
            .flat_map(|found| found.papers)
            .find(|paper| paper.number == number);
        let Some(paper) = paper else {
            self.notice = Some(format!("Europe PMC has nothing under {}.", name_of(number)));
            return;
        };
        self.remember(paper);
        if self.trail.here() == Place::Reading(number) || self.keeping == Some(number) {
            self.fetch_text(context, number);
        }
    }

    // Making a page.

    fn work(&mut self, context: &mut Context, labour: Labour) {
        self.labour.push_back(labour);
        self.go_on(context);
    }

    fn go_on(&mut self, context: &mut Context) {
        if self.labour_task.is_none() && !self.labour.is_empty() {
            self.labour_task = context.spawn(Task::Sleep { seconds: 0 });
        }
    }

    fn labour_on(&mut self, context: &mut Context) {
        match self.labour.pop_front() {
            Some(Labour::Setting(number, markup)) => self.set(context, number, &markup),
            Some(Labour::Opening(number)) => self.open_page(context, number),
            None => {}
        }
        self.go_on(context);
    }

    /// Makes a page of a paper that has just come.
    fn set(&mut self, context: &mut Context, number: u32, markup: &str) {
        let Some(mut paper) = self.entry(number).cloned() else {
            return;
        };
        let folder = self
            .folder(number)
            .cloned()
            .unwrap_or_else(|| files::without_pictures(number));
        let Some(page) = paper::set(markup, &folder.files, &paper.licence) else {
            self.keeping.take_if(|kept| *kept == number);
            self.notice = Some(format!(
                "What came for {} is not a paper. Try again later.",
                name_of(number)
            ));
            return;
        };
        // What the paper says about itself is believed over what the search
        // says about it.
        if let Some(licence) = page.licence {
            if !licence.allows() {
                self.not_allowed(number, &licence.name);
                return;
            }
            paper.licence = licence;
        }
        if let Some(title) = page.title {
            paper.title = title;
        }
        if page.html.bytes().filter(|byte| *byte == b'<').count() > MOST_MARKS {
            self.keeping.take_if(|kept| *kept == number);
            self.notice = Some("This paper is too long to be set as pages here.".to_owned());
            return;
        }
        let text = Text {
            origin: folder.origin,
            html: page.html,
        };
        self.carry(
            context,
            Carry::Up(ShelfUpload::new(file_of(number), text.encode())),
        );
        self.page = Some((number, text));
        self.note_opened(context, paper);
        self.has_page(context, number);
    }

    /// Goes on with whatever a page was wanted for.
    fn has_page(&mut self, context: &mut Context, number: u32) {
        if self.keeping.take_if(|kept| *kept == number).is_some() {
            self.keep_page(context, number);
        }
        if self.trail.here() == Place::Reading(number) {
            self.work(context, Labour::Opening(number));
        }
    }

    fn note_opened(&mut self, context: &mut Context, paper: Paper) {
        let first = self.library.iter().next();
        if first.is_some_and(|held| held.paper == paper) {
            return;
        }
        for old in self.library.opened(paper) {
            context.shelf().remove(file_of(old));
        }
        self.save_library(context);
    }

    fn save_library(&self, context: &mut Context) {
        context.store().save(LIBRARY_KEY, self.library.encode());
    }

    fn save_searches(&self, context: &mut Context) {
        context.store().save(SEARCHES_KEY, self.searches.encode());
    }

    // Files.

    fn carry(&mut self, context: &mut Context, file: Carry) {
        self.to_carry.push_back(file);
        self.carry_next(context);
    }

    fn carry_next(&mut self, context: &mut Context) {
        if self.carrying.is_some() {
            return;
        }
        self.carrying = self.to_carry.pop_front();
        match &mut self.carrying {
            Some(Carry::Down(file)) => file.start(context),
            Some(Carry::Up(file)) => file.start(context),
            None => {}
        }
    }

    fn carried(&mut self, context: &mut Context, result: &StoreResult) {
        let progress = match &mut self.carrying {
            Some(Carry::Down(file)) => file.advance(context, result),
            Some(Carry::Up(file)) => file.advance(context, result),
            None => return,
        };
        let failed = match progress {
            ShelfProgress::Done => None,
            ShelfProgress::Failed(error) => Some(error),
            ShelfProgress::Moving { .. } | ShelfProgress::Elsewhere => return,
        };
        match (self.carrying.take(), failed) {
            (Some(Carry::Down(file)), failed) => {
                if let Some(number) = number_of(file.name()) {
                    let bytes = if failed.is_none() {
                        file.take()
                    } else {
                        Vec::new()
                    };
                    self.arrived(context, number, bytes);
                }
            }
            (Some(Carry::Up(file)), Some(error)) => {
                if let Some(number) = number_of(file.name()) {
                    let advice = kobo_sdk::Failure::storing(error).advice;
                    if !self.keeper.is_kept(&name_of(number)) {
                        self.library.remove(number);
                        self.save_library(context);
                    }
                    self.notice = Some(format!("This paper is not kept on this reader. {advice}"));
                }
            }
            _ => {}
        }
        self.carry_next(context);
        self.show(context);
    }

    /// A page read from the shelf. One that could not be read, or that is
    /// not whole, is fetched again.
    fn arrived(&mut self, context: &mut Context, number: u32, bytes: Vec<u8>) {
        if let Some(text) = Text::decode(bytes) {
            self.page = Some((number, text));
            self.has_page(context, number);
        } else if self.trail.here() == Place::Reading(number) || self.keeping == Some(number) {
            self.fetch_text(context, number);
        }
    }

    // Keeping.

    fn keep(&mut self, context: &mut Context, number: u32) {
        if self
            .page
            .as_ref()
            .is_some_and(|(known, _)| *known == number)
        {
            self.keep_page(context, number);
            return;
        }
        self.keeping = Some(number);
        if self.library.get(number).is_some() {
            let file = Carry::Down(ShelfDownload::new(file_of(number)));
            self.carry(context, file);
        } else {
            self.fetch_text(context, number);
        }
    }

    /// Marks a paper to stay, and sends for its pictures to stay with it.
    fn keep_page(&mut self, context: &mut Context, number: u32) {
        if !self.library.keep(number, true) {
            self.notice = Some(format!(
                "{} papers are kept already. Remove one to keep another.",
                library::MOST
            ));
            return;
        }
        self.save_library(context);
        let Some((_, text)) = self.page.as_ref().filter(|(known, _)| *known == number) else {
            return;
        };
        let name = name_of(number);
        if self
            .keeper
            .keep_markup(context, &name, &text.origin, &text.html)
        {
            self.landing.insert(number);
        } else if !self.keeper.is_kept(&name) && !self.keeper.is_keeping(&name) {
            self.notice = Some(format!(
                "The text of this paper is kept, but not its pictures. {NO_ROOM}"
            ));
        }
    }

    fn remove(&mut self, context: &mut Context, number: u32) {
        // Its page is still on the panel, and nothing else may know it.
        if let Some(paper) = self.entry(number).cloned() {
            self.remember(paper);
        }
        self.library.remove(number);
        self.save_library(context);
        self.landing.remove(&number);
        self.page.take_if(|(known, _)| *known == number);
        self.keeper.remove(context, &name_of(number));
        context.shelf().remove(file_of(number));
    }

    /// Acts on what the keeper made of an answer.
    fn heard(&mut self, context: &mut Context, heard: Heard) {
        match heard {
            Heard::Elsewhere | Heard::Quiet => return,
            Heard::Changed => {
                let landed: Vec<u32> = self
                    .landing
                    .iter()
                    .copied()
                    .filter(|number| self.keeper.is_kept(&name_of(*number)))
                    .collect();
                for number in landed {
                    self.landing.remove(&number);
                    // The paper is on the shelf with its pictures now, so the
                    // copy without them can go.
                    context.shelf().remove(file_of(number));
                }
            }
            Heard::Opened(id, kept) => {
                let Some(number) = self.opening.take_if(|number| name_of(*number) == id) else {
                    return;
                };
                if self.trail.here() != Place::Reading(number) {
                    return;
                }
                let memory = self.memory(number);
                if self.view.open_kept(context, kept, memory) {
                    self.opened(context, number);
                } else {
                    self.fetch_text(context, number);
                }
            }
            Heard::Unreadable(id) => {
                let known = self.opening.take_if(|number| name_of(*number) == id);
                if let Some(number) = known {
                    self.open(context, number);
                }
            }
            Heard::Failed(id, why) => {
                self.landing.retain(|number| name_of(*number) != id);
                self.notice = Some(format!(
                    "The text of this paper is kept, but not its pictures. {why}"
                ));
            }
        }
        self.show(context);
    }

    // Opening a paper.

    fn open(&mut self, context: &mut Context, number: u32) {
        let coming = self.opening == Some(number)
            || self.is_fetching(|want| want.paper() == Some(number))
            || self.labour.iter().any(|labour| match labour {
                Labour::Setting(known, _) | Labour::Opening(known) => *known == number,
            });
        if self.open == Some(number) {
            return;
        }
        self.close_book(context);
        if coming {
            return;
        }
        if self.opening.take().is_some() {
            self.keeper.stop_opening();
        }
        if self
            .page
            .as_ref()
            .is_some_and(|(known, _)| *known == number)
        {
            self.work(context, Labour::Opening(number));
        } else if self.keeper.open(context, &name_of(number)) {
            self.opening = Some(number);
        } else if self.library.get(number).is_some() {
            let name = file_of(number);
            let mut files = self.carrying.iter().chain(&self.to_carry);
            if files.all(|file| file.name() != name) {
                self.carry(context, Carry::Down(ShelfDownload::new(name)));
            }
        } else {
            self.fetch_text(context, number);
        }
    }

    fn open_page(&mut self, context: &mut Context, number: u32) {
        if self.trail.here() != Place::Reading(number) || self.open == Some(number) {
            return;
        }
        let memory = self.memory(number);
        let Some((_, text)) = self.page.as_ref().filter(|(known, _)| *known == number) else {
            return;
        };
        if !self
            .view
            .open_html(context, &text.html, &text.origin, memory)
        {
            self.notice = Some("There is nothing in this paper that can be read.".to_owned());
            return;
        }
        self.opened(context, number);
        // One that was to be kept with its pictures and lost the network on
        // the way is sent for again, now that it is here.
        let kept = self.library.get(number).is_some_and(|held| held.kept);
        if kept && !self.keeper.is_kept(&name_of(number)) {
            self.keep_page(context, number);
        }
    }

    fn opened(&mut self, context: &mut Context, number: u32) {
        self.view.set_web_source(&reference::address(number));
        self.open = Some(number);
        // Only one that is here. A full reader has let it go again already.
        if let Some(paper) = self.library.get(number).map(|held| held.paper.clone()) {
            self.note_opened(context, paper);
        }
    }

    fn close_book(&mut self, context: &mut Context) {
        self.keep_place(context);
        self.view.close(context);
        self.open = None;
    }

    /// Where a paper was left, without the light it was read by.
    ///
    /// The lamp is the reader's and not the paper's, so it stays as it stands
    /// and the panel for it begins there.
    fn memory(&self, number: u32) -> Memory {
        Memory {
            light: None,
            ..self.progress.memory(&place_of(number))
        }
    }

    fn keep_place(&mut self, context: &mut Context) {
        if let (Some(number), Some(memory)) = (self.open, self.view.memory()) {
            let memory = memory.clone();
            self.progress.keep(context, place_of(number), memory);
        }
    }

    // Reading.

    fn page_of(&mut self, context: &mut Context, number: u32) -> Screen {
        let title = self
            .entry(number)
            .map_or_else(|| name_of(number), |paper| paper.title.clone());
        let Some(mut screen) = self.view.screen(&title) else {
            return self.screen(context);
        };
        // These would open in the browser. They are papers, and open here.
        screen
            .web_links
            .retain(|(_, url)| reference::paper_in(url).is_none());
        screen
    }

    fn after_reader(&mut self, context: &mut Context, outcome: Outcome) {
        match outcome {
            Outcome::Close => {
                self.keep_place(context);
                self.back(context);
                return;
            }
            Outcome::Light(level) => context.device().set_frontlight(level),
            Outcome::Save => self.keep_place(context),
            Outcome::Elsewhere | Outcome::Repaint => {}
        }
        self.show(context);
    }

    /// Answers a tap on the page of a paper.
    fn page_action(&mut self, context: &mut Context, action: ActionId) -> bool {
        let Some(reader) = self.view.reader() else {
            return false;
        };
        let cited = reader
            .document()
            .links
            .iter()
            .filter(|link| action_id(&link.target) == action)
            .find_map(|link| reference::paper_in(&link.target));
        if let Some(number) = cited {
            self.keep_place(context);
            self.go(context, Place::Paper(number));
            return true;
        }
        let Some(outcome) = self.view.act(context, action) else {
            return false;
        };
        self.after_reader(context, outcome);
        true
    }

    fn typed(&mut self, context: &mut Context, typing: Typing) {
        match typing {
            Typing::Submitted(words) => {
                let query = Query::Words(words.split_whitespace().collect::<Vec<_>>().join(" "));
                if let Some(number) = search::typed_paper(&words) {
                    self.trail.swap(Place::Paper(number));
                } else if query.is_empty() {
                    self.back(context);
                    return;
                } else {
                    self.look_for(context, query);
                    self.trail.swap(Place::Found);
                }
                self.arrive(context);
            }
            Typing::Cancelled | Typing::Saved | Typing::Refused(_)
                if self.trail.here() == Place::Search =>
            {
                self.back(context);
            }
            _ => self.show(context),
        }
    }

    /// Turns the page of a list, sending for more papers at the end of the
    /// ones that are here.
    fn turn(&mut self, context: &mut Context, forward: bool) {
        if matches!(self.trail.here(), Place::Paper(_)) {
            if !(forward && self.at_the_end(context)) {
                self.trail.turn(forward);
                self.show(context);
            }
            return;
        }
        self.trail.turn(forward);
        if forward && self.past_the_end(context) {
            if self.cursor.is_some() {
                self.fetch(context, Want::More);
            } else {
                self.trail.turn(false);
            }
        }
        self.show(context);
    }

    fn try_again(&mut self, context: &mut Context) {
        self.notice = None;
        if let Some((_, want)) = self.trouble.take() {
            if want == Want::More {
                self.trail.turn(true);
            }
            self.fetch(context, want);
        } else {
            match self.trail.here() {
                Place::Found if self.found.is_none() => self.fetch(context, Want::Found),
                Place::Reading(number) => self.open(context, number),
                Place::Paper(number) if self.entry(number).is_none() => {
                    self.fetch(context, Want::About(number));
                }
                _ => {}
            }
        }
        self.show(context);
    }

    /// Opens the place left last time, once everything about it is here.
    fn begin(&mut self, context: &mut Context) {
        let ready = self.awaited.is_empty() && (self.keeper.is_loaded() || self.keeper.failed);
        if self.started || !ready {
            return;
        }
        self.started = true;
        match self.trail.here() {
            Place::Reading(number) => self.open(context, number),
            Place::Paper(number) if self.entry(number).is_none() => {
                self.fetch(context, Want::About(number));
            }
            _ => {}
        }
        self.show(context);
    }
}

impl KoboApp for App {
    fn on_start(&mut self, context: &mut Context) {
        self.awaited = [LIBRARY_KEY, TRAIL_KEY, SEARCHES_KEY, positions::KEY].into();
        for key in &self.awaited {
            context.store().load(*key);
        }
        self.keeper.start(context);
        self.show(context);
    }

    fn on_action(&mut self, context: &mut Context, action: ActionId) {
        if let Some(typing) = self.entry.handle(action) {
            self.typed(context, typing);
            return;
        }
        let here = self.trail.here();
        if let Place::Reading(number) = here {
            if self.open == Some(number) && self.page_action(context, action) {
                return;
            }
        }
        if action == ActionId::BACK {
            if here == Place::Found && self.past_the_end(context) {
                // Back from waiting for more papers is the page before.
                self.stop_fetching(context, |want| want != Want::More);
                self.trail.turn(false);
                self.show(context);
            } else {
                self.back(context);
            }
        } else if action == action_id(SEARCH) {
            self.entry.open();
            self.go(context, Place::Search);
        } else if action == action_id(LIBRARY) {
            self.go(context, Place::Library);
        } else if action == action_id(EARLIER) || action == action_id(LATER) {
            self.turn(context, action == action_id(LATER));
        } else if action == action_id(CONTINUE) {
            if let Some(number) = self.last_read() {
                self.go(context, Place::Reading(number));
            }
        } else if action == action_id(RETRY) {
            self.try_again(context);
        } else if action == action_id(ORDER) {
            self.order = match self.order {
                Order::Match => Order::Newest,
                Order::Newest => Order::Match,
            };
            self.ask_again();
            self.trail.rewind();
            self.fetch(context, Want::Found);
            self.show(context);
        } else if action == action_id(FORGET) {
            self.searches.forget(&self.query.title());
            self.save_searches(context);
            self.back(context);
        } else if let Place::Paper(number) = here {
            if action == action_id(READ) {
                self.go(context, Place::Reading(number));
            } else if action == action_id(KEEP) {
                self.keep(context, number);
                self.show(context);
            } else if action == action_id(REMOVE) {
                self.remove(context, number);
                self.show(context);
            } else {
                self.show(context);
            }
        } else {
            self.row(context, action);
        }
    }

    fn on_text_hold(&mut self, context: &mut Context, action: ActionId, hit: TextHit) {
        if matches!(self.trail.here(), Place::Reading(_)) {
            if let Some(outcome) = self.view.hold(context, action, hit) {
                self.after_reader(context, outcome);
                return;
            }
        }
        self.on_action(context, action);
    }

    fn on_text_sweep(&mut self, context: &mut Context, action: ActionId, sweep: TextSweep) {
        if matches!(self.trail.here(), Place::Reading(_)) {
            if let Some(outcome) = self.view.sweep(context, action, sweep) {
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
        let changed = if let DeviceRequest::LookupWord { .. } = request {
            self.view.took_definition(&request, &result)
        } else if let DeviceResult::Frontlight { percent } = result {
            self.view.took_light(percent)
        } else {
            false
        };
        if changed && matches!(self.trail.here(), Place::Reading(_)) {
            self.show(context);
        }
    }

    fn on_task(&mut self, context: &mut Context, task: TaskId, outcome: TaskOutcome) {
        if self.labour_task == Some(task) {
            self.labour_task = None;
            self.labour_on(context);
            self.show(context);
            return;
        }
        let known = self.fetching.iter().position(|(known, _)| *known == task);
        if let Some(at) = known {
            let (_, want) = self.fetching.remove(at);
            self.fetched(context, want, outcome);
            self.show(context);
        } else {
            let heard = self.keeper.task(context, task, &outcome);
            if matches!(heard, Heard::Elsewhere) {
                let step = self.view.woke(context, task, &outcome);
                if step == Step::Repaint && matches!(self.trail.here(), Place::Reading(_)) {
                    self.show(context);
                }
            } else {
                self.heard(context, heard);
            }
        }
        // A lane that was taken a moment ago may be free now.
        self.go_on(context);
        self.keeper.pump(context);
    }

    fn on_load(&mut self, context: &mut Context, key: &str, result: StoreResult) {
        if key == INDEX_KEY {
            let heard = self.keeper.loaded(context, key, &result);
            self.heard(context, heard);
            self.begin(context);
            return;
        }
        let Some(known) = self.awaited.take(key) else {
            return;
        };
        if known == positions::KEY {
            self.progress.load(result);
        } else if let StoreResult::Loaded {
            value: Some(bytes), ..
        } = result
        {
            if known == LIBRARY_KEY {
                self.library = Library::decode(&bytes);
            } else if known == SEARCHES_KEY {
                self.searches = Searches::decode(&bytes);
            } else if self.trail == Trail::default() {
                // Only when nobody has gone anywhere while it was coming.
                self.trail = Trail::decode(&bytes);
            }
        }
        self.begin(context);
    }

    fn on_save(&mut self, context: &mut Context, key: &str, result: StoreResult) {
        if key == INDEX_KEY {
            let heard = self.keeper.saved(context, key, &result);
            self.heard(context, heard);
        } else if key == positions::KEY {
            self.progress.saved(context, result);
        } else if let StoreResult::Denied(error) = result {
            let advice = kobo_sdk::Failure::storing(error).advice;
            let what = match key {
                LIBRARY_KEY => "The list of papers on this reader",
                SEARCHES_KEY => "Your search",
                _ => "Your place",
            };
            self.notice = Some(format!("{what} was not saved. {advice}"));
            self.show(context);
        }
    }

    fn on_shelf(&mut self, context: &mut Context, name: &str, result: StoreResult) {
        let ours = self
            .carrying
            .as_ref()
            .is_some_and(|file| file.name() == name);
        if ours {
            self.carried(context, &result);
        } else if name.starts_with(FILE_PREFIX) {
            let heard = self.keeper.shelf(context, name, &result);
            self.heard(context, heard);
        }
    }

    fn on_exit(&mut self, context: &mut Context) {
        self.keep_place(context);
    }
}

fn main() -> ExitCode {
    match kobo_sdk::run(APP, App::default()) {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("kobo-openpapers: {error}");
            ExitCode::FAILURE
        }
    }
}
