//! Morning Paper: the feeds an owner chooses, made into one paper a day that
//! has a front page and a last one.
//!
//! The first time the app is opened after four in the morning it reads every
//! chosen feed once, fills the number of minutes the owner asked for, and
//! stops. There is no unread count and nothing that fetches more: when the
//! last page has been turned the paper is finished until tomorrow. Yesterday's
//! paper stays on the reader until today's is whole.

mod feed;
mod front;
mod paper;
mod press;
mod screens;
mod sent;
mod shelf;
mod sources;
mod tidy;

use front::{Front, Place, Target, Type};
use kobo_bookview::positions::{self, Progress};
use kobo_bookview::{BookView, Step};
use kobo_read::Outcome;
use kobo_sdk::clock::{Clock, Date, Snapshot, SystemClock};
use kobo_sdk::prelude::*;
use kobo_sdk::{
    BannerLevel, DisplayMetrics, LogLevel, PictureHandle, Task, TaskId, TaskOutcome, TextHit,
    TextSweep, TilePicture,
};
use paper::{Listed, Paper};
use press::{Heard, Made, Press, Trouble};
use sent::Inbox;
use shelf::{Fetched, Fetching, Filing, Moved};
use sources::{paper_day, Choices};
use std::process::ExitCode;

/// What the owner chose, under the store key it is kept in.
pub const CHOICES: &str = "choices";
/// The papers on the shelf, newest first.
const PAPERS: &str = "papers";
/// The marks of stories already printed, oldest first.
const PRINTED: &str = "printed";
/// Which paper was open and where in it.
const PLACE: &str = "place";

/// Marks kept. At sixty a day this is two months, and a story is too old to
/// be printed after one.
const MOST_PRINTED: usize = 3_600;

/// The runtime's name for the picture the front page is. Well under the
/// numbers the reader gives the photographs inside.
const FRONT_PICTURE: PictureHandle = PictureHandle(1);

/// What is on the panel.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum View {
    /// Nothing is known yet: the shelf is being read.
    #[default]
    Opening,
    /// The first choice of feeds.
    Choose,
    /// Today's paper is being made, or could not be.
    Making,
    Front,
    Contents,
    Reading,
    Last,
    Earlier,
    Settings,
    Feeds,
    Own,
}

/// Something to say across the top of the next screen that has room for it.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Note {
    pub level: BannerLevel,
    pub words: String,
}

/// The paper that is open.
struct Open {
    paper: Paper,
    photos: Vec<(String, Vec<u8>)>,
    /// Where each story starts, known once the paper has been set as a book.
    starts: Vec<usize>,
}

/// The front page as it is on the panel.
struct Printed {
    picture: TilePicture,
    places: Vec<Place>,
    metrics: DisplayMetrics,
}

/// Which of the saved things have been read back.
#[derive(Clone, Copy, Debug, Default)]
struct Loaded {
    choices: bool,
    papers: bool,
    printed: bool,
}

impl Loaded {
    const fn all(self) -> bool {
        self.choices && self.papers && self.printed
    }
}

#[derive(Default)]
struct Paperboy {
    view: View,
    /// The screens Back goes through, nearest last.
    behind: Vec<View>,
    page: usize,
    loaded: Loaded,
    choices: Choices,
    papers: Vec<Listed>,
    printed: Vec<String>,
    /// The place saved last time, until the paper it is in has been opened.
    place: Option<(String, Date)>,
    note: Option<Note>,
    open: Option<Open>,
    book: BookView,
    progress: Progress,
    front: Option<Printed>,
    /// The task the front page is waiting behind, and the photograph once it
    /// has been read. Reading a photograph and setting the page are the two
    /// slowest things here, so each has a turn to itself.
    setting: Option<TaskId>,
    photo_read: bool,
    lead_photo: Option<kobo_image::Picture>,
    /// The text on this paper's front page is not in a script the face has.
    unprintable: bool,
    press: Option<Press>,
    trouble: Option<Trouble>,
    filing: Option<Filing>,
    fetching: Option<Fetching>,
    inbox: Inbox,
}

/// The reader's clock, or nothing if it cannot be read.
fn now() -> Option<Snapshot> {
    SystemClock::reader().now().ok()
}

/// The date of the paper that would be made at this moment.
fn today() -> Option<Date> {
    paper_day(now()?).date()
}

const fn ordinal(date: Date) -> (u16, u8, u8) {
    (date.year, date.month, date.day)
}

impl Paperboy {
    /// The screen the paper is opened to: its printed front, or the list.
    fn home(&self) -> View {
        let stories = self
            .open
            .as_ref()
            .is_some_and(|open| !open.paper.stories.is_empty());
        if self.choices.printed && !self.unprintable && stories {
            View::Front
        } else {
            View::Contents
        }
    }

    fn go(&mut self, view: View) {
        if self.view != view {
            self.behind.push(self.view);
            self.view = view;
        }
        self.page = 0;
    }

    /// Goes to the front of the open paper, with nothing behind it.
    fn go_home(&mut self, context: &mut Context) {
        self.view = if self.open.is_some() {
            self.home()
        } else {
            View::Making
        };
        self.behind.clear();
        self.page = 0;
        self.save_place(context);
        self.set_front(context);
    }

    fn back(&mut self, context: &mut Context) {
        self.note = None;
        self.page = 0;
        let from = self.view;
        match self.behind.pop() {
            // Back from the end of the paper is out of the paper. The page
            // before it is a page turn away.
            _ if from == View::Last => self.go_home(context),
            Some(View::Front | View::Reading | View::Opening) | None => self.go_home(context),
            Some(view) => self.view = view,
        }
    }

    /// Whether Back leaves the app rather than going somewhere in it.
    fn is_root(&self) -> bool {
        match self.view {
            View::Opening | View::Choose | View::Making | View::Front => true,
            View::Contents => self.open.is_none() || self.home() == View::Contents,
            _ => false,
        }
    }

    fn save_place(&self, context: &mut Context) {
        let Some(open) = &self.open else {
            return;
        };
        let at = match self.view {
            View::Reading => "reading",
            View::Last => "last",
            _ => "front",
        };
        context
            .store()
            .save(PLACE, format!("{at} {}", open.paper.date).into_bytes());
    }

    /// Everything saved is known, so the newest paper can be opened and
    /// today's made if there is not one.
    fn begin(&mut self, context: &mut Context) {
        if !self.loaded.all() {
            return;
        }
        self.resume_sent(context);
        if !self.choices.settled {
            self.view = View::Choose;
            self.show(context);
            return;
        }
        let wanted = self
            .place
            .as_ref()
            .and_then(|(_, date)| self.papers.iter().find(|paper| paper.date == *date))
            // Somebody who left an older paper open overnight is shown the
            // new one, and everybody else the paper they were in.
            .filter(|paper| !self.is_due() || paper.date == self.papers[0].date)
            .or(self.papers.first())
            .cloned();
        if let Some(listed) = wanted {
            self.fetching = Some(Fetching::start(context, listed));
        }
        self.make_if_due(context);
        if self.view == View::Opening && self.fetching.is_none() {
            // No paper to open and none being made. That screen says why.
            self.view = View::Making;
        }
        self.show(context);
    }

    /// Whether the newest paper is from before today.
    fn is_due(&self) -> bool {
        let Some(today) = today() else {
            return self.papers.is_empty();
        };
        self.papers
            .first()
            .map(|paper| paper.date)
            .into_iter()
            // One the reader had no room to keep is still today's.
            .chain(self.open.as_ref().map(|open| open.paper.date))
            .max_by_key(|date| ordinal(*date))
            // A clock that has gone backwards, which a reader's does when its
            // battery runs flat, does not make a second paper for a day.
            .is_none_or(|newest| ordinal(newest) < ordinal(today))
    }

    /// Starts today's paper if there is not one, and nothing is in the way.
    fn make_if_due(&mut self, context: &mut Context) {
        if !self.choices.settled
            || self.press.is_some()
            || self.filing.is_some()
            || !self.loaded.all()
            || !self.is_due()
            || self.choices.count() == 0
        {
            return;
        }
        let Some((now, date)) = now().and_then(|now| Some((now, paper_day(now).date()?))) else {
            self.note = Some(Note {
                level: BannerLevel::Error,
                words: "The reader does not know the date. Set it in Settings, then open the paper again.".to_owned(),
            });
            return;
        };
        self.trouble = None;
        let mut press = Press::new(
            date,
            now.unix_millis,
            self.choices.sources(),
            self.choices.minutes,
            self.choices.pictures,
            self.printed.iter().cloned().collect(),
        );
        press.pump(context);
        self.press = Some(press);
        // Somebody in the middle of a story is left there. The last page and
        // the contents say when the new paper is ready.
        if !matches!(
            self.view,
            View::Reading | View::Settings | View::Feeds | View::Own
        ) {
            self.view = View::Making;
            self.behind.clear();
        }
    }

    fn heard(&mut self, context: &mut Context, heard: Heard) {
        match heard {
            Heard::Elsewhere | Heard::Working(false) => {}
            Heard::Working(true) => {
                if self.view == View::Making {
                    self.show(context);
                }
            }
            Heard::Stopped(trouble) => {
                self.press = None;
                self.trouble = Some(trouble);
                if self.view == View::Making {
                    self.show(context);
                }
            }
            Heard::Made(made) => {
                self.press = None;
                let mut filing = Filing::new(*made);
                filing.start(context);
                self.filing = Some(filing);
            }
        }
    }

    /// The paper is on the shelf, or as near as it will get.
    fn delivered(&mut self, context: &mut Context, made: Made, kept: bool) {
        self.printed.extend(made.used);
        let extra = self.printed.len().saturating_sub(MOST_PRINTED);
        self.printed.drain(..extra);
        if kept {
            let dropped = paper::file(&mut self.papers, made.paper.listed());
            context
                .store()
                .save(PAPERS, paper::encode_list(&self.papers));
            context
                .store()
                .save(PRINTED, self.printed.join("\n").into_bytes());
            for paper in dropped {
                context.shelf().remove(paper.file());
                for photo in paper.photos {
                    context.shelf().remove(photo);
                }
            }
        } else {
            // The files that did fit are no use without the rest.
            let listed = made.paper.listed();
            context.shelf().remove(listed.file());
            for photo in listed.photos {
                context.shelf().remove(photo);
            }
        }
        let opening = self.view == View::Making || self.open.is_none();
        if !kept {
            self.note = Some(Note {
                level: BannerLevel::Error,
                words: if opening {
                    "There is no room on the reader to keep this paper. It can be read until the app is closed."
                } else {
                    "There is no room on the reader for today\u{2019}s paper. Remove something, then open this app again."
                }
                .to_owned(),
            });
        }
        if opening {
            self.fetching = None;
            self.open_paper(context, made.paper, made.photos);
            if !kept {
                // The printed front has nowhere to say it.
                self.view = View::Contents;
            }
        }
        self.show(context);
    }

    /// Puts a paper on the panel at its front page, or where it was left.
    fn open_paper(&mut self, context: &mut Context, paper: Paper, photos: Vec<(String, Vec<u8>)>) {
        self.close_paper(context);
        let date = paper.date;
        self.open = Some(Open {
            paper,
            photos,
            starts: Vec::new(),
        });
        self.behind.clear();
        self.page = 0;
        let place = self.place.take().filter(|(_, saved)| *saved == date);
        match place.as_ref().map(|(at, _)| at.as_str()) {
            Some("reading") => self.read(context, None),
            Some("last") => {
                self.read(context, None);
                self.view = View::Last;
            }
            _ => self.go_home(context),
        }
        self.save_place(context);
    }

    fn close_paper(&mut self, context: &mut Context) {
        self.keep_position(context);
        self.book.close(context);
        if self.front.take().is_some() {
            context.drop_picture(FRONT_PICTURE);
        }
        if let Some(task) = self.setting.take() {
            context.cancel(task);
        }
        self.photo_read = false;
        self.lead_photo = None;
        self.unprintable = false;
        self.open = None;
    }

    /// Starts setting the front page if it is wanted and not already set for
    /// the panel as it is now.
    fn set_front(&mut self, context: &mut Context) {
        let Some(open) = &self.open else {
            return;
        };
        if self.view != View::Front || self.setting.is_some() {
            return;
        }
        let metrics = context.metrics();
        if self
            .front
            .as_ref()
            .is_some_and(|front| front.metrics == metrics)
        {
            return;
        }
        if open.paper.stories.is_empty() && open.paper.shorts.is_empty() {
            return;
        }
        self.setting = context.spawn(Task::Sleep { seconds: 0 });
        if self.setting.is_none() {
            // Every lane is busy with feeds. The list says the same things
            // and needs none.
            self.view = View::Contents;
        }
    }

    /// One slice of setting the front page: the photograph, then the page.
    fn set_more(&mut self, context: &mut Context) {
        let Some(open) = &self.open else {
            return;
        };
        if !self.photo_read {
            let bytes = open
                .paper
                .stories
                .first()
                .and_then(|story| story.photo.as_ref())
                .and_then(|name| open.photos.iter().find(|(held, _)| held == name))
                .map(|(_, bytes)| bytes.as_slice());
            self.lead_photo = bytes.and_then(|bytes| {
                kobo_bookview::shrunk_photo(bytes, 560, 420)
                    .or_else(|| kobo_image::decode(bytes).ok())
            });
            self.photo_read = true;
            self.setting = context.spawn(Task::Sleep { seconds: 0 });
            return;
        }
        let metrics = context.metrics();
        let set = Type::new().ok().and_then(|mut face| {
            let mut titles = open
                .paper
                .stories
                .iter()
                .take(3)
                .map(|story| story.title.as_str());
            if !titles.all(|title| face.can_set(title)) {
                return None;
            }
            Some(front::compose(
                &mut face,
                &open.paper,
                self.lead_photo.as_ref(),
                &metrics,
            ))
        });
        let put = set.and_then(|page| {
            let Front {
                width,
                height,
                grey,
                places,
            } = page;
            context
                .put_picture(FRONT_PICTURE, width, height, grey)
                .map(|picture| Printed {
                    picture,
                    places,
                    metrics,
                })
        });
        if put.is_none() {
            self.unprintable = true;
            if self.view == View::Front {
                self.view = View::Contents;
            }
        }
        self.front = put;
        // The page is on the panel now, and the photograph is a megabyte.
        self.photo_read = false;
        self.lead_photo = None;
    }

    /// The name the reader's place in a paper is kept under.
    fn identity(date: Date) -> String {
        positions::identity(&format!("morningpaper:{date}"))
    }

    /// Opens the paper to read, at a story or wherever it was left.
    fn read(&mut self, context: &mut Context, story: Option<usize>) {
        let Some(open) = &mut self.open else {
            return;
        };
        if self.book.reader().is_none() {
            let (document, starts) = open.paper.document(&open.photos);
            let mut memory = self.progress.memory(&Self::identity(open.paper.date));
            if let Some(at) = story.and_then(|story| starts.get(story)) {
                memory.at = u32::try_from(*at).unwrap_or(0);
                memory.within = 0;
            }
            open.starts = starts;
            self.book.open_incremental(context, document, memory);
        } else if let Some(at) = story.and_then(|story| open.starts.get(story)) {
            let metrics = context.metrics();
            let at = u32::try_from(*at).unwrap_or(0);
            if let Some(reader) = self.book.reader_mut() {
                reader.go_to(at, &metrics);
            }
        }
        if self.view != View::Reading {
            self.go(View::Reading);
        }
        self.keep_position(context);
        self.save_place(context);
    }

    fn keep_position(&mut self, context: &mut Context) {
        if let (Some(open), Some(memory)) = (&self.open, self.book.memory()) {
            let memory = memory.clone();
            self.progress
                .keep(context, Self::identity(open.paper.date), memory);
        }
    }

    /// Whether the page after this one is the last page of the paper.
    fn at_the_end(&self) -> bool {
        self.book
            .reader()
            .is_some_and(|reader| !reader.can_go_forward() && !reader.layout_pending())
    }

    fn after_reader(&mut self, context: &mut Context, outcome: Outcome) {
        match outcome {
            Outcome::Close => {
                self.keep_position(context);
                self.go_home(context);
            }
            Outcome::Light(level) => {
                context.device().set_frontlight(level);
                self.keep_position(context);
            }
            Outcome::Save => self.keep_position(context),
            Outcome::Repaint | Outcome::Elsewhere => {}
        }
        self.show(context);
    }

    /// Opens a kept paper from the shelf.
    fn open_listed(&mut self, context: &mut Context, index: usize) {
        let Some(listed) = self.papers.get(index).cloned() else {
            return;
        };
        if self
            .open
            .as_ref()
            .is_some_and(|open| open.paper.date == listed.date)
        {
            self.go_home(context);
            return;
        }
        self.close_paper(context);
        self.place = None;
        self.view = View::Opening;
        self.behind.clear();
        self.fetching = Some(Fetching::start(context, listed));
    }

    /// The file of a listed paper is gone or damaged.
    fn lost(&mut self, context: &mut Context, listed: &Listed) {
        context.log(
            LogLevel::Warn,
            format!("the paper for {} could not be read", listed.date),
        );
        self.papers.retain(|paper| paper.date != listed.date);
        context
            .store()
            .save(PAPERS, paper::encode_list(&self.papers));
        self.note = Some(Note {
            level: BannerLevel::Error,
            words: format!(
                "The paper for {} could not be read and has been taken off the list.",
                paper::day_and_month(listed.date)
            ),
        });
        self.make_if_due(context);
        if self.view == View::Opening {
            if self.papers.is_empty() {
                self.view = View::Making;
            } else {
                self.view = View::Earlier;
            }
        }
        self.show(context);
    }

    /// Feeds have just arrived from the computer. The printed front page has
    /// no room to say so, and somebody who sent a list is looking for it.
    fn show_added(&mut self, context: &mut Context) {
        if self.view == View::Front {
            self.go(View::Feeds);
        }
        self.show(context);
    }

    fn save_choices(&self, context: &mut Context) {
        context.store().save(CHOICES, self.choices.encode());
    }

    /// Everything that changes a choice. Returns whether the action was one.
    fn choose(&mut self, context: &mut Context, action: ActionId) -> bool {
        let is = |name: &str| action == action_id(name);
        if let Some(starter) = sources::STARTERS
            .iter()
            .find(|starter| is(&format!("feed-{}", starter.key)))
        {
            self.choices.flip(starter.key);
        } else if let Some(at) = (0..self.choices.own.len()).find(|at| is(&format!("own-{at}"))) {
            self.choices.own[at].on = !self.choices.own[at].on;
        } else if let Some(minutes) = sources::LENGTHS
            .into_iter()
            .find(|minutes| is(&format!("length-{minutes}")))
        {
            self.choices.minutes = minutes;
        } else if is("pictures") {
            self.choices.pictures = !self.choices.pictures;
        } else if is("front-printed") || is("front-list") {
            self.choices.printed = is("front-printed");
        } else if is("forget-own") {
            self.choices.own.retain(|own| own.on);
            self.page = 0;
        } else {
            return false;
        }
        self.note = None;
        self.save_choices(context);
        true
    }

    /// Makes today's paper because the owner asked for it: the first one, or
    /// another try at one that could not be made.
    fn make_now(&mut self, context: &mut Context) {
        if self.choices.count() == 0 {
            self.note = Some(Note {
                level: BannerLevel::Attention,
                words: "Choose at least one feed to make a paper from.".to_owned(),
            });
            return;
        }
        if !self.choices.settled {
            self.choices.settled = true;
            self.save_choices(context);
        }
        self.note = None;
        self.trouble = None;
        self.behind.clear();
        self.view = View::Making;
        self.make_if_due(context);
        if self.press.is_none() && self.filing.is_none() && self.open.is_some() {
            self.go_home(context);
        }
    }

    fn act(&mut self, context: &mut Context, action: ActionId) {
        let is = |name: &str| action == action_id(name);
        if action == ActionId::BACK {
            self.back(context);
        } else if self.choose(context, action) {
            // Said and saved.
        } else if is("make") {
            self.make_now(context);
        } else if is("previous") {
            self.page = self.page.saturating_sub(1);
        } else if is("next") {
            self.page += 1;
        } else if is("contents") {
            self.go(View::Contents);
        } else if is("settings") {
            self.go(View::Settings);
        } else if is("feeds") {
            self.go(View::Feeds);
        } else if is("own") {
            self.go(View::Own);
        } else if is("earlier") {
            self.go(View::Earlier);
        } else if is("front") {
            self.go_home(context);
        } else if is("front-next") {
            self.read(context, Some(0));
        } else if is("last-previous") {
            self.view = View::Reading;
            self.save_place(context);
        } else if is("newest") {
            self.open_listed(context, 0);
        } else if is("read-kept") {
            // The paper being made carries on behind this one.
            if self.open.is_some() {
                self.go_home(context);
            } else {
                self.open_listed(context, 0);
            }
        } else if let Some(at) = (0..self.papers.len()).find(|at| is(&format!("paper-{at}"))) {
            self.open_listed(context, at);
        } else if let Some(story) = self
            .open
            .as_ref()
            .and_then(|open| (0..=open.paper.stories.len()).find(|at| is(&format!("story-{at}"))))
        {
            self.read(context, Some(story));
        }
    }
}

impl KoboApp for Paperboy {
    fn on_start(&mut self, context: &mut Context) {
        // The place comes before the papers, because the paper it is in is
        // opened as soon as the last of these has been read.
        for key in [positions::KEY, PLACE, CHOICES, PAPERS, PRINTED] {
            context.store().load(key);
        }
        self.look_for_sent(context);
        self.show(context);
    }

    fn on_load(&mut self, context: &mut Context, key: &str, result: StoreResult) {
        if key == positions::KEY {
            self.progress.load(result);
            return;
        }
        let bytes = match result {
            StoreResult::Loaded { value, .. } => value,
            _ => None,
        };
        match key {
            CHOICES => {
                self.choices = bytes
                    .as_deref()
                    .and_then(Choices::decode)
                    .unwrap_or_default();
                self.loaded.choices = true;
            }
            PAPERS => {
                self.papers = bytes
                    .as_deref()
                    .and_then(paper::decode_list)
                    .unwrap_or_default();
                self.loaded.papers = true;
            }
            PRINTED => {
                self.printed = bytes
                    .and_then(|bytes| String::from_utf8(bytes).ok())
                    .map(|marks| marks.lines().map(str::to_owned).collect())
                    .unwrap_or_default();
                self.loaded.printed = true;
            }
            PLACE => {
                self.place = bytes.as_deref().and_then(read_place);
                return;
            }
            _ => return,
        }
        if self.view == View::Opening && self.fetching.is_none() {
            self.begin(context);
        }
    }

    fn on_save(&mut self, context: &mut Context, key: &str, result: StoreResult) {
        if key == positions::KEY {
            self.progress.saved(context, result);
            return;
        }
        if key == CHOICES {
            match result {
                StoreResult::Saved { .. } => self.choices_saved(context),
                StoreResult::Denied(_) => {
                    self.note = Some(Note {
                        level: BannerLevel::Error,
                        words: "The reader could not save this choice. Make room on it, then choose again.".to_owned(),
                    });
                    self.show(context);
                }
                _ => {}
            }
        }
    }

    fn on_shelf(&mut self, context: &mut Context, name: &str, result: StoreResult) {
        if self.sent_shelf(context, name, &result) {
            return;
        }
        if let Some(filing) = &mut self.filing {
            match filing.shelf(context, name, &result) {
                Moved::Elsewhere => {}
                Moved::Moving => return,
                Moved::Done => {
                    if let Some(filing) = self.filing.take() {
                        self.delivered(context, filing.made, true);
                    }
                    return;
                }
                Moved::Failed(error) => {
                    context.log(
                        LogLevel::Warn,
                        format!("the paper could not be kept: {error}"),
                    );
                    if let Some(filing) = self.filing.take() {
                        self.delivered(context, filing.made, false);
                    }
                    return;
                }
            }
        }
        if let Some(fetching) = &mut self.fetching {
            match fetching.shelf(context, name, &result) {
                Fetched::Elsewhere | Fetched::Moving => {}
                Fetched::Paper(paper, photos) => {
                    self.fetching = None;
                    let making = self.view == View::Making;
                    self.open_paper(context, *paper, photos);
                    if making {
                        // Held ready behind the paper being made.
                        self.view = View::Making;
                        self.behind.clear();
                    }
                    self.show(context);
                }
                Fetched::Lost => {
                    if let Some(fetching) = self.fetching.take() {
                        self.lost(context, &fetching.listed);
                    }
                }
            }
        }
    }

    fn on_action(&mut self, context: &mut Context, action: ActionId) {
        if self.view == View::Reading && self.book.memory().is_some() {
            if action == action_id(kobo_read::action::FORWARD) && self.at_the_end() {
                self.keep_position(context);
                self.view = View::Last;
                self.save_place(context);
                self.show(context);
                return;
            }
            let outcome = self.book.act(context, action);
            match outcome {
                None | Some(Outcome::Elsewhere) if action == ActionId::BACK => {
                    self.keep_position(context);
                    self.go_home(context);
                    self.show(context);
                }
                Some(outcome) => self.after_reader(context, outcome),
                None => self.show(context),
            }
            return;
        }
        self.act(context, action);
        self.show(context);
    }

    fn on_text_hold(&mut self, context: &mut Context, action: ActionId, hit: TextHit) {
        if self.view == View::Reading {
            if let Some(outcome) = self.book.hold(context, action, hit) {
                self.after_reader(context, outcome);
                return;
            }
        }
        self.on_action(context, action);
    }

    fn on_text_sweep(&mut self, context: &mut Context, action: ActionId, sweep: TextSweep) {
        if self.view == View::Reading {
            if let Some(outcome) = self.book.sweep(context, action, sweep) {
                self.after_reader(context, outcome);
            }
        }
    }

    fn on_device_result(
        &mut self,
        context: &mut Context,
        request: DeviceRequest,
        result: DeviceResult,
    ) {
        let changed = match (&request, &result) {
            (DeviceRequest::LookupWord { .. }, _) => self.book.took_definition(&request, &result),
            (_, DeviceResult::Frontlight { percent }) => self.book.took_light(*percent),
            _ => false,
        };
        if changed && self.view == View::Reading {
            self.show(context);
        }
    }

    fn on_background(&mut self, context: &mut Context) {
        self.keep_position(context);
        self.save_place(context);
    }

    fn on_foreground(&mut self, context: &mut Context) {
        self.look_for_sent(context);
        // A reader left on the paper overnight shows the next one when it is
        // picked up, without being asked.
        if self.view != View::Opening {
            self.make_if_due(context);
        }
        self.set_front(context);
        self.show(context);
    }

    fn on_task(&mut self, context: &mut Context, task: TaskId, outcome: TaskOutcome) {
        if self.setting == Some(task) {
            self.setting = None;
            if matches!(outcome, TaskOutcome::Completed(_)) {
                self.set_more(context);
                if self.setting.is_none() {
                    self.show(context);
                }
            }
            return;
        }
        match self.book.woke(context, task, &outcome) {
            Step::Elsewhere => {}
            Step::Quiet => return,
            Step::Repaint => {
                if self.view == View::Reading {
                    self.show(context);
                }
                return;
            }
        }
        if let Some(press) = &mut self.press {
            let heard = press.task(context, task, &outcome);
            self.heard(context, heard);
        }
        // A lane the press could not have a moment ago may be free now.
        if let Some(press) = &mut self.press {
            press.pump(context);
        }
    }
}

/// Reads a saved place: where in the paper, and which paper.
fn read_place(bytes: &[u8]) -> Option<(String, Date)> {
    let text = std::str::from_utf8(bytes).ok()?;
    let (at, date) = text.split_once(' ')?;
    Some((at.to_owned(), paper::read_date(date.trim())?))
}

/// Where a tap on the front page goes, as the name of an action.
fn place_action(target: Target) -> String {
    match target {
        Target::Story(at) => format!("story-{at}"),
        Target::Contents => "contents".to_owned(),
    }
}

fn main() -> ExitCode {
    let app = Paperboy {
        book: BookView::new().sweeping(),
        ..Paperboy::default()
    };
    match kobo_sdk::run("morningpaper", app) {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("kobo-morningpaper: {error}");
            ExitCode::FAILURE
        }
    }
}

#[cfg(test)]
mod tests;
