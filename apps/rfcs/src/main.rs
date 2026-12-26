//! RFCs: the memos that define the internet, set as books.
//!
//! The editor publishes every memo as plain text cut into pages for a line
//! printer: seventy-two columns, a heading and a footing on each page, and
//! diagrams drawn with punctuation. `layout` takes the pages away and tells
//! the sentences from the drawings, `book` makes the result a document with
//! links, and `figure` draws the drawings. The reading itself is done by the
//! reader the whole device shares.
//!
//! A memo can be half a megabyte and the longest is over one. Everything done
//! to one is done a slice at a time between taps, so the panel answers while
//! a long one is being set.

mod book;
mod figure;
mod index;
mod layout;
mod library;
mod line;
mod picks;
mod screens;
#[cfg(test)]
mod tests;

use book::{Binder, Book};
use figure::Plates;
use index::{Entry, Index, Reading};
use kobo_bookview::positions::{self, Progress};
use kobo_bookview::{BookView, Step};
use kobo_read::{Chrome, Outcome};
use kobo_sdk::failure::{Problem, Service};
use kobo_sdk::keyboard::{TextEntry, Typing};
use kobo_sdk::prelude::*;
use kobo_sdk::{Task, TaskId, TaskOutcome, TextHit, TextScale, TextSweep};
use layout::Setting;
use library::{Library, Place, Trail};
use std::collections::{BTreeSet, VecDeque};
use std::process::ExitCode;

const APP: &str = "rfcs";
const SITE: &str = "https://www.rfc-editor.org";

/// What is kept in the store.
const LIBRARY_KEY: &str = "library-v1";
const TRAIL_KEY: &str = "trail-v1";
/// The list of every memo, on the shelf.
const LIST_FILE: &str = "list.tsv";

/// The most one reply can hold. The list of every memo is half of it.
const MOST_FETCHED: u32 = 4 * 1024 * 1024;
/// Texts held in memory, so that going back to the memo a reference was
/// followed from does not read it from the shelf again.
const TEXTS: usize = 3;
/// The most of a memo that is set. The longest there is has 1.5 MB.
const MOST_TEXT: usize = 3 * 1024 * 1024;

/// Actions.
const SEARCH: &str = "search";
const LIBRARY: &str = "library";
const READ: &str = "read";
const KEEP: &str = "keep";
const REMOVE: &str = "remove";
const RETRY: &str = "retry";
const RENEW: &str = "renew-list";
const RELATED: &str = "related";
const EARLIER: &str = "list-back";
const LATER: &str = "list-next";
const CONTINUE: &str = "continue";
const PUT_AWAY: &str = "put-figure-away";
/// Followed by the number of a memo or a subject.
const OPEN: &str = "open-";
const SUBJECT: &str = "subject-";

/// Something to be fetched.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Want {
    Memo(u32),
    List,
}

/// Work done a slice at a time.
enum Labour {
    Listing(Reading),
    Setting(u32, Box<Setting>),
    Binding(u32, Box<Binder>),
}

impl Labour {
    fn memo(&self) -> Option<u32> {
        match self {
            Self::Listing(_) => None,
            Self::Setting(number, _) | Self::Binding(number, _) => Some(*number),
        }
    }

    /// How far along it is. Finding the shape of a memo is most of the work.
    fn progress(&self) -> u8 {
        match self {
            Self::Listing(reading) => reading.progress(),
            Self::Setting(_, setting) => setting.progress() / 5 * 4,
            Self::Binding(_, binder) => 80 + binder.progress() / 5,
        }
    }
}

/// What the published list is to this session.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
enum List {
    /// Nobody has looked for a copy on this reader yet.
    #[default]
    Unasked,
    Loading,
    /// There is no copy here. It has to be fetched.
    Absent,
    Ready,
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
    progress: Progress,
    /// Records still to arrive before the place left last time can be opened.
    awaited: BTreeSet<&'static str>,
    list: Index,
    list_state: List,
    picks: Index,

    fetching: Option<(TaskId, Want)>,
    /// What is being made, a slice at a time. The first is what is waited for.
    labour: VecDeque<Labour>,
    labour_task: Option<TaskId>,
    /// The last tenth of the work that was shown.
    told: u8,
    carrying: Option<Carry>,
    to_carry: VecDeque<Carry>,

    /// What went wrong, and what trying again would fetch.
    trouble: Option<(Problem, Want)>,
    /// A memo being fetched only to be kept.
    keeping: Option<u32>,
    /// A sentence about something that could not be done.
    notice: Option<String>,

    entry: TextEntry,
    query: String,
    found: Vec<Entry>,
    /// The memo last removed, whose page is still on the panel and which
    /// nothing else may know the title of.
    removed: Option<Entry>,

    texts: VecDeque<(u32, Vec<u8>)>,
    view: BookView,
    /// The memo in the reader, with its figures as lines.
    open: Option<u32>,
    figures: Vec<Vec<String>>,
    plates: Plates,
    /// The size the figures were measured for.
    scale: TextScale,
    /// Figures given a page of their own instead of being shrunk.
    turned: BTreeSet<usize>,
}

fn file_of(number: u32) -> String {
    format!("rfc-{number}.txt")
}

fn number_of(file: &str) -> Option<u32> {
    file.strip_prefix("rfc-")?
        .strip_suffix(".txt")?
        .parse()
        .ok()
}

/// The name a memo's place is remembered under.
fn place_of(number: u32) -> String {
    positions::identity(&book::address(number))
}

/// The memo somebody typed the number of: "9110", "RFC 9110", "rfc9110".
fn typed_number(words: &str) -> Option<u32> {
    let words = words.trim();
    let bare = words
        .get(..3)
        .filter(|start| start.eq_ignore_ascii_case("rfc"))
        .map_or(words, |_| &words[3..]);
    let bare = bare.trim_start_matches([' ', '-', '#']);
    let number: u32 = (bare.len() <= 6).then(|| bare.parse().ok()).flatten()?;
    (number > 0).then_some(number)
}

/// Whether a reply is a memo rather than a page saying something else.
fn is_memo(bytes: &[u8]) -> bool {
    let start = bytes.trim_ascii_start();
    start.len() > 200 && !start.starts_with(b"<") && !start.starts_with(b"%PDF")
}

impl App {
    fn show(&mut self, context: &mut Context) {
        let here = self.trail.here();
        let screen = match here {
            Place::Reading(number) if self.open == Some(number) => self.page_of(context),
            Place::Figure(index) => self.figure(context, index),
            _ => self.screen(context),
        };
        context.set_screen(screen.with_own_back(here != Place::Home));
    }

    fn go(&mut self, context: &mut Context, place: Place) {
        self.leave(context);
        self.trail.go(place);
        self.arrive(context);
    }

    fn back(&mut self, context: &mut Context) {
        self.leave(context);
        self.trail.back();
        self.arrive(context);
    }

    /// Puts away what belongs only to the place being left.
    fn leave(&mut self, context: &mut Context) {
        self.trouble = None;
        self.notice = None;
        if let Place::Figure(_) = self.trail.here() {
            Plates::put_large_away(context);
            context.set_orientation(kobo_sdk::Orientation::Portrait);
        }
    }

    fn arrive(&mut self, context: &mut Context) {
        match self.trail.here() {
            Place::Reading(number) => self.open(context, number),
            // The names of the memos it refers to are in the list, when there
            // is a copy on the reader. It is not fetched just for that.
            Place::Memo(_) | Place::Related(_) => self.look_for_list(context),
            Place::Found => self.want_list(context),
            _ => {}
        }
        context.store().save(TRAIL_KEY, self.trail.encode());
        self.show(context);
    }

    /// What is known about a memo, from whichever list has it.
    fn entry(&self, number: u32) -> Entry {
        self.list
            .entry(number)
            .or_else(|| self.library.get(number).map(|held| held.entry.clone()))
            .filter(|entry| !entry.title.is_empty())
            .or_else(|| self.picks.entry(number))
            .or_else(|| self.removed.clone().filter(|entry| entry.number == number))
            .unwrap_or_else(|| Entry {
                number,
                has_text: true,
                ..Entry::default()
            })
    }

    // The list.

    fn look_for_list(&mut self, context: &mut Context) {
        if self.list_state == List::Unasked {
            self.list_state = List::Loading;
            self.carry(context, Carry::Down(ShelfDownload::new(LIST_FILE)));
        }
    }

    /// Makes sure the list is on its way, from the shelf or the network.
    fn want_list(&mut self, context: &mut Context) {
        self.look_for_list(context);
        if self.list_state == List::Absent {
            self.fetch(context, Want::List);
        }
    }

    fn take_list(&mut self, context: &mut Context, bytes: Vec<u8>) -> bool {
        let Some(list) = Index::from_bytes(bytes).filter(|list| !list.is_empty()) else {
            return false;
        };
        self.list = list;
        self.list_state = List::Ready;
        self.search();
        // Memos opened by number before the list came get their names.
        let nameless: Vec<Entry> = self
            .library
            .iter()
            .filter_map(|held| self.list.entry(held.entry.number))
            .collect();
        let mut learnt = false;
        for entry in &nameless {
            learnt |= self.library.learn(entry);
        }
        if learnt {
            self.save_library(context);
        }
        true
    }

    fn search(&mut self) {
        self.found = self.list.search(&self.query);
    }

    // Fetching.

    fn fetch(&mut self, context: &mut Context, want: Want) {
        if self.fetching.is_some_and(|(_, current)| current == want) {
            return;
        }
        if let Some((task, _)) = self.fetching.take() {
            context.cancel(task);
        }
        self.trouble = None;
        let url = match want {
            Want::Memo(number) => format!("{}.txt", book::address(number)),
            Want::List => format!("{SITE}/rfc-index.txt"),
        };
        let task = context.spawn_retrying(Task::Fetch {
            url,
            offset: 0,
            max_bytes: MOST_FETCHED,
            credential: None,
            headers: Vec::new(),
        });
        match task {
            Some(task) => self.fetching = Some((task, want)),
            None => {
                self.notice =
                    Some("The reader is busy with other work. Try again in a moment.".to_owned());
            }
        }
    }

    fn fetched(&mut self, context: &mut Context, want: Want, outcome: TaskOutcome) {
        let service = Service::new("rfc-editor.org").at(SITE);
        if let Some(problem) = service.problem(&outcome) {
            self.trouble = Some((problem, want));
            return;
        }
        let TaskOutcome::Completed(bytes) = outcome else {
            return;
        };
        match want {
            Want::List => self.work(context, Labour::Listing(Reading::new(&bytes))),
            Want::Memo(number) if is_memo(&bytes) => {
                self.received(context, number, &bytes);
                if self.keeping.take_if(|kept| *kept == number).is_some() {
                    self.keep(context, number);
                }
                self.remember_text(number, bytes);
                self.set(context, number);
            }
            Want::Memo(number) => {
                self.notice = Some(format!(
                    "rfc-editor.org sent something other than the text of RFC {number}. \
                     Try again later."
                ));
            }
        }
    }

    /// Puts a memo that has just come on the shelf and in the library.
    fn received(&mut self, context: &mut Context, number: u32, bytes: &[u8]) {
        let kept = bytes[..bytes.len().min(MOST_TEXT)].to_vec();
        self.carry(context, Carry::Up(ShelfUpload::new(file_of(number), kept)));
        self.note_opened(context, number);
    }

    fn note_opened(&mut self, context: &mut Context, number: u32) {
        let entry = self.entry(number);
        for old in self.library.opened(entry) {
            context.shelf().remove(file_of(old));
        }
        self.save_library(context);
    }

    fn save_library(&self, context: &mut Context) {
        context.store().save(LIBRARY_KEY, self.library.encode());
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
            (Some(Carry::Down(file)), None) => {
                let name = file.name().to_owned();
                self.arrived(context, &name, file.take());
            }
            (Some(Carry::Down(file)), Some(_)) => {
                let name = file.name().to_owned();
                self.arrived(context, &name, Vec::new());
            }
            (Some(Carry::Up(file)), Some(error)) => {
                self.not_saved(context, file.name(), error);
            }
            _ => {}
        }
        self.carry_next(context);
        self.show(context);
    }

    /// A file read from the shelf. An empty one is one that could not be
    /// read, and it is fetched again.
    fn arrived(&mut self, context: &mut Context, name: &str, bytes: Vec<u8>) {
        if name == LIST_FILE {
            if !self.take_list(context, bytes) {
                self.list_state = List::Absent;
                if matches!(self.trail.here(), Place::Found) {
                    self.fetch(context, Want::List);
                }
            }
            return;
        }
        let Some(number) = number_of(name) else {
            return;
        };
        let wanted = self.trail.here() == Place::Reading(number);
        if is_memo(&bytes) {
            self.remember_text(number, bytes);
            if wanted {
                self.note_opened(context, number);
                self.set(context, number);
            }
        } else if wanted {
            self.fetch(context, Want::Memo(number));
        }
    }

    fn not_saved(&mut self, context: &mut Context, name: &str, error: StoreError) {
        let advice = kobo_sdk::Failure::storing(error).advice;
        self.notice = Some(match number_of(name) {
            Some(number) => {
                self.library.remove(number);
                self.save_library(context);
                format!("RFC {number} is not kept on this reader. {advice}")
            }
            None => format!("The list of RFCs is not kept on this reader. {advice}"),
        });
    }

    // Opening a memo.

    fn remember_text(&mut self, number: u32, bytes: Vec<u8>) {
        self.texts.retain(|(known, _)| *known != number);
        while self.texts.len() >= TEXTS {
            self.texts.pop_front();
        }
        self.texts.push_back((number, bytes));
    }

    fn open(&mut self, context: &mut Context, number: u32) {
        if self.open == Some(number)
            || self
                .labour
                .iter()
                .any(|labour| labour.memo() == Some(number))
        {
            return;
        }
        self.close_book(context);
        if self.texts.iter().any(|(known, _)| *known == number) {
            self.note_opened(context, number);
            self.set(context, number);
        } else if self.library.get(number).is_some() {
            let name = file_of(number);
            let mut coming = self.carrying.iter().chain(&self.to_carry);
            if coming.all(|file| file.name() != name) {
                self.carry(context, Carry::Down(ShelfDownload::new(name)));
            }
        } else {
            self.fetch(context, Want::Memo(number));
        }
    }

    /// Starts making pages of a memo whose text is in memory.
    fn set(&mut self, context: &mut Context, number: u32) {
        if self.trail.here() != Place::Reading(number) {
            return;
        }
        let Some((_, bytes)) = self.texts.iter().find(|(known, _)| *known == number) else {
            return;
        };
        let bytes = &bytes[..bytes.len().min(MOST_TEXT)];
        let setting = Box::new(Setting::new(number, bytes));
        self.work(context, Labour::Setting(number, setting));
    }

    fn work(&mut self, context: &mut Context, labour: Labour) {
        self.labour.push_front(labour);
        self.told = 0;
        self.go_on(context);
    }

    fn go_on(&mut self, context: &mut Context) {
        if self.labour_task.is_none() && !self.labour.is_empty() {
            self.labour_task = context.spawn(Task::Sleep { seconds: 0 });
        }
    }

    /// Does one slice, and says whether the panel has something new to show.
    fn labour_on(&mut self, context: &mut Context) -> bool {
        let Some(mut labour) = self.labour.pop_front() else {
            return false;
        };
        // Nobody is waiting for a memo that was backed out of.
        let wanted = labour
            .memo()
            .is_none_or(|number| self.trail.here() == Place::Reading(number));
        if !wanted {
            self.go_on(context);
            return false;
        }
        let done = match &mut labour {
            Labour::Listing(reading) => reading.step(),
            Labour::Setting(_, setting) => setting.step(),
            Labour::Binding(_, binder) => binder.step(),
        };
        if !done {
            let quarter = labour.progress() / 25;
            let changed = quarter > self.told;
            self.told = self.told.max(quarter);
            self.labour.push_front(labour);
            self.go_on(context);
            return changed;
        }
        match labour {
            Labour::Listing(reading) => {
                if let Some(bytes) = reading.finish() {
                    let file = ShelfUpload::new(LIST_FILE, bytes.clone());
                    self.carry(context, Carry::Up(file));
                    self.take_list(context, bytes);
                } else {
                    self.notice = Some(
                        "rfc-editor.org sent something other than the list of RFCs. \
                         Try again later."
                            .to_owned(),
                    );
                }
            }
            Labour::Setting(number, setting) => {
                let title = self.entry(number).title;
                let title = (!title.is_empty()).then_some(title.as_str());
                let binder = Box::new(Binder::new(number, title, setting.finish()));
                self.labour.push_front(Labour::Binding(number, binder));
                self.go_on(context);
                return false;
            }
            Labour::Binding(number, binder) => self.bound(context, number, binder.finish()),
        }
        self.go_on(context);
        true
    }

    /// Gives a finished memo to the reader, at the place it was left.
    fn bound(&mut self, context: &mut Context, number: u32, book: Book) {
        let memory = self.progress.memory(&place_of(number));
        // A memo opened by its number has its own first page to name it.
        if self.entry(number).title.is_empty() {
            if let Some(title) = &book.document.title {
                let entry = Entry {
                    title: title.clone(),
                    ..self.entry(number)
                };
                if self.library.learn(&entry) {
                    self.save_library(context);
                }
            }
        }
        let cut = self
            .texts
            .iter()
            .any(|(known, bytes)| *known == number && bytes.len() > MOST_TEXT);
        self.figures = book.figures;
        self.turned.clear();
        self.open = Some(number);
        self.present(context, book.document, memory);
        self.view.mark_truncated(cut);
    }

    /// Opens a document in the reader and tells it how large the figures are.
    ///
    /// The light a memo was last read by is left out. The lamp is the
    /// reader's and not the memo's, so it stays as it stands and the panel
    /// for it begins there.
    fn present(
        &mut self,
        context: &mut Context,
        document: kobo_doc::Document,
        mut memory: kobo_read::Memory,
    ) {
        memory.light = None;
        self.view.open_incremental(context, document, memory);
        self.measure_figures(context);
    }

    fn measure_figures(&mut self, context: &mut Context) {
        let metrics = context.metrics();
        let Some(reader) = self.view.reader_mut() else {
            return;
        };
        self.scale = reader.memory().scale;
        let sizes = Plates::sizes(&self.figures, &metrics, self.scale);
        reader.set_pictures_incremental(sizes, &metrics);
        self.plates.clear(context);
        // The layout starts again with the new sizes. The shared reader picks
        // it up when it is next woken.
        let _ = context.spawn(Task::Sleep { seconds: 0 });
    }

    fn close_book(&mut self, context: &mut Context) {
        self.keep_place(context);
        self.view.close(context);
        self.plates.clear(context);
        self.figures.clear();
        self.open = None;
    }

    fn keep_place(&mut self, context: &mut Context) {
        if let (Some(number), Some(memory)) = (self.open, self.view.memory()) {
            let memory = memory.clone();
            self.progress.keep(context, place_of(number), memory);
        }
    }

    // Reading.

    /// The page of the open memo, with its figures drawn.
    fn page_of(&mut self, context: &mut Context) -> Screen {
        let title = self.title();
        // One turn of the page can uncover a second figure, never a third.
        for _ in 0..2 {
            if !self.give_figure_a_page(context, &title) {
                break;
            }
        }
        let Some(mut screen) = self.view.screen(&title) else {
            return self.screen(context);
        };
        // These would open in the browser. They are memos, and open here.
        screen
            .web_links
            .retain(|(_, url)| book::number_in(url).is_none());
        self.plates
            .dress(context, &self.figures, &mut screen, self.scale);
        screen
    }

    /// Moves a figure that would be shrunk to stay on the page to the next
    /// one, where it is whole. A photograph can lose a third of its height;
    /// letters under two millimetres cannot.
    fn give_figure_a_page(&mut self, context: &mut Context, title: &str) -> bool {
        let Some(reader) = self.view.reader() else {
            return false;
        };
        if reader.chrome() != Chrome::Hidden {
            return false;
        }
        let Some(screen) = self.view.screen(title) else {
            return false;
        };
        // Opening the document again would lose the way back from a link
        // followed inside it, so there the smaller figure stands.
        if screen.owns_back {
            return false;
        }
        let metrics = context.metrics();
        let shrunk = screen.nodes.iter().find_map(|node| match node {
            Node::Picture {
                handle,
                source,
                max_height_tenths_mm,
                ..
            } => {
                let ceiling = metrics.tenth_mm(i32::from(*max_height_tenths_mm));
                (i32::try_from(source.1).ok()? > ceiling)
                    .then(|| Plates::index_of(*handle))
                    .flatten()
            }
            _ => None,
        });
        let Some(name) = shrunk.map(book::figure_name) else {
            return false;
        };
        let block = reader.document().blocks.iter().position(
            |block| matches!(block, kobo_doc::Block::Picture { name: found, .. } if *found == name),
        );
        let Some(block) = block.filter(|block| !self.turned.contains(block)) else {
            return false;
        };
        let mut document = reader.document().clone();
        let memory = reader.memory().clone();
        self.turned.insert(block);
        document
            .rich
            .entry(block)
            .or_default()
            .style
            .page_break_before = true;
        self.present(context, document, memory);
        true
    }

    fn title(&self) -> String {
        let number = self.open.unwrap_or_default();
        let title = self
            .view
            .reader()
            .and_then(|reader| reader.document().title.clone())
            .unwrap_or_default();
        format!("RFC {number} {title}")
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
        if self
            .view
            .memory()
            .is_some_and(|memory| memory.scale != self.scale)
        {
            self.measure_figures(context);
        }
        self.show(context);
    }

    /// Answers a tap on the page of a memo.
    fn page_action(&mut self, context: &mut Context, action: ActionId) -> bool {
        let Some(reader) = self.view.reader() else {
            return false;
        };
        let memo = reader
            .document()
            .links
            .iter()
            .filter(|link| action_id(&link.target) == action)
            .find_map(|link| book::number_in(&link.target));
        if let Some(number) = memo {
            self.keep_place(context);
            self.go(context, Place::Memo(number));
            return true;
        }
        let figure = (0..self.figures.len()).find(|index| figure::tapped(*index) == action);
        if let Some(index) = figure {
            self.go(context, Place::Figure(index));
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
                if let Some(number) = typed_number(&words) {
                    self.trail.swap(Place::Memo(number));
                } else {
                    words.trim().clone_into(&mut self.query);
                    self.trail.swap(Place::Found);
                    self.search();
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

    fn remove(&mut self, context: &mut Context, number: u32) {
        self.removed = Some(self.entry(number));
        self.library.remove(number);
        self.save_library(context);
        context.shelf().remove(file_of(number));
    }

    /// Keeps a memo, fetching it first when it has never been opened.
    fn keep(&mut self, context: &mut Context, number: u32) {
        if self.library.get(number).is_none() {
            self.fetch(context, Want::Memo(number));
            self.keeping = Some(number);
        } else if self.library.keep(number) {
            self.save_library(context);
        } else {
            self.notice = Some("400 RFCs are kept already. Remove one to keep another.".to_owned());
        }
    }
}

impl KoboApp for App {
    fn on_start(&mut self, context: &mut Context) {
        self.picks = picks::entries();
        self.awaited = [LIBRARY_KEY, TRAIL_KEY, positions::KEY].into();
        for key in &self.awaited {
            context.store().load(*key);
        }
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
        if action == ActionId::BACK || action == action_id(PUT_AWAY) {
            // A memo backed out of before it came is not worth its traffic,
            // but the list is wanted by the next search too.
            if let Some((task, Want::Memo(_))) = self.fetching {
                if matches!(here, Place::Reading(_)) {
                    context.cancel(task);
                    self.fetching = None;
                }
            }
            self.back(context);
        } else if action == action_id(SEARCH) {
            self.entry.open();
            self.go(context, Place::Search);
        } else if action == action_id(LIBRARY) {
            self.go(context, Place::Library);
        } else if action == action_id(EARLIER) || action == action_id(LATER) {
            let forward = action == action_id(LATER);
            if !(forward && self.at_the_end(context)) {
                self.trail.turn(forward);
                self.show(context);
            }
        } else if action == action_id(CONTINUE) {
            if let Some(number) = self.last_read() {
                self.go(context, Place::Reading(number));
            }
        } else if action == action_id(RENEW) {
            self.fetch(context, Want::List);
            self.show(context);
        } else if action == action_id(RETRY) {
            if let Some((_, want)) = self.trouble.take() {
                self.fetch(context, want);
            }
            self.show(context);
        } else if let Place::Memo(number) = here {
            if action == action_id(READ) {
                self.go(context, Place::Reading(number));
            } else if action == action_id(RELATED) {
                self.go(context, Place::Related(number));
            } else if action == action_id(KEEP) {
                self.keep(context, number);
                self.show(context);
            } else if action == action_id(REMOVE) {
                self.remove(context, number);
                self.show(context);
            } else {
                self.row(context, action);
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
            if self.labour_on(context) {
                self.show(context);
            }
            return;
        }
        if let Some((_, want)) = self.fetching.take_if(|(known, _)| *known == task) {
            self.fetched(context, want, outcome);
            self.show(context);
            return;
        }
        let step = self.view.woke(context, task, &outcome);
        if step == Step::Repaint && matches!(self.trail.here(), Place::Reading(_)) {
            self.show(context);
        }
        // A lane that was taken a moment ago may be free now.
        self.go_on(context);
    }

    fn on_load(&mut self, context: &mut Context, key: &str, result: StoreResult) {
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
            } else if self.trail == Trail::default() {
                // Only when nobody has gone anywhere while it was coming.
                self.trail = Trail::decode(&bytes, picks::SHELVES.len());
            }
        }
        if self.awaited.is_empty() {
            match self.trail.here() {
                Place::Reading(number) => self.open(context, number),
                Place::Memo(_) | Place::Related(_) => self.look_for_list(context),
                _ => {}
            }
            self.show(context);
        }
    }

    fn on_save(&mut self, context: &mut Context, key: &str, result: StoreResult) {
        if key == positions::KEY {
            self.progress.saved(context, result);
        } else if let StoreResult::Denied(error) = result {
            let advice = kobo_sdk::Failure::storing(error).advice;
            let what = if key == LIBRARY_KEY {
                "The list of RFCs on this reader"
            } else {
                "Your place"
            };
            self.notice = Some(format!("{what} was not saved. {advice}"));
            self.show(context);
        }
    }

    fn on_shelf(&mut self, context: &mut Context, name: &str, result: StoreResult) {
        if self
            .carrying
            .as_ref()
            .is_some_and(|file| file.name() == name)
        {
            self.carried(context, &result);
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
            eprintln!("kobo-rfcs: {error}");
            ExitCode::FAILURE
        }
    }
}
