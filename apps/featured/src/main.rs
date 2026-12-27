//! Featured Article: the one article Wikipedia puts on its front page each
//! day, set as a chapter to be read from beginning to end.
//!
//! Opening the app brings the day's article with its pictures and keeps it on
//! the reader. Any earlier day can be asked for by its date. Links, reference
//! marks and side boxes are left behind, so there is nothing on the page to do
//! but read.

mod article;
mod days;
mod fetch;
mod library;
mod screens;
mod wiki;

use days::{read_date, Month};
use fetch::{Arrived, Fetch, Heard, Trouble};
use kobo_bookview::positions::{self, Progress};
use kobo_bookview::{BookView, Step};
use kobo_read::Outcome;
use kobo_sdk::clock::{Clock, Date, SystemClock};
use kobo_sdk::prelude::*;
use kobo_sdk::{
    BannerLevel, LogLevel, PictureHandle, Task, TaskId, TaskOutcome, TextHit, TextSweep,
    TilePicture,
};
use library::{Filing, Listed, Moved, Opened, Opening};
use std::process::ExitCode;

/// The articles on the shelf.
const KEPT: &str = "kept";
/// Which article was open and where in it.
const PLACE: &str = "place";

/// The runtime's name for the picture on the first page. Well under the
/// numbers the reader gives the pictures inside.
const LEAD: PictureHandle = PictureHandle(1);

/// What is on the panel.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum View {
    /// Nothing is known yet: the shelf is being read.
    #[default]
    Shelf,
    /// An article is being fetched, or could not be.
    Fetching,
    /// The first page: the picture, the title and how it begins.
    Title,
    Reading,
    /// The page after the last one.
    End,
    /// The articles on the reader.
    Kept,
    /// A day to be chosen from a month.
    Day,
}

/// Something to say across the top of the next screen.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Note {
    pub level: BannerLevel,
    pub words: String,
}

#[derive(Default)]
struct App {
    view: View,
    /// The screens Back goes through, nearest last.
    behind: Vec<View>,
    page: usize,
    list_loaded: bool,
    kept: Vec<Listed>,
    /// The place saved last time, until the article it is in is open.
    place: Option<(String, Date)>,
    note: Option<Note>,
    open: Option<Arrived>,
    lead: Option<TilePicture>,
    /// The task the first page's picture is waiting behind.
    drawing: Option<TaskId>,
    book: BookView,
    progress: Progress,
    fetch: Option<Fetch>,
    /// The day the fetching screen is about.
    wanted: Option<Date>,
    trouble: Option<Trouble>,
    filing: Option<Filing>,
    opening: Option<Opening>,
    month: Option<Month>,
    /// The day today's article was last asked for without being told to, so
    /// that it happens once a day and not every time the app is looked at.
    asked_on: Option<Date>,
}

/// The day it is where the reader is.
fn today() -> Option<Date> {
    SystemClock::reader().now().ok()?.date()
}

impl App {
    fn go(&mut self, view: View) {
        if self.view != view {
            self.behind.push(self.view);
            self.view = view;
        }
        self.page = 0;
    }

    /// Goes to the first page of the open article, with nothing behind it.
    fn go_home(&mut self, context: &mut Context) {
        self.view = if self.open.is_some() {
            View::Title
        } else {
            View::Fetching
        };
        self.behind.clear();
        self.page = 0;
        self.save_place(context);
        self.draw_lead(context);
    }

    fn back(&mut self, context: &mut Context) {
        self.note = None;
        self.page = 0;
        let from = self.view;
        match self.behind.pop() {
            // Back from the end of an article is out of it. The page before
            // is a page turn away.
            _ if from == View::End => self.go_home(context),
            Some(View::Title | View::Reading | View::Shelf) | None => self.go_home(context),
            Some(view) => self.view = view,
        }
    }

    /// Whether Back leaves the app rather than going somewhere in it.
    fn is_root(&self) -> bool {
        match self.view {
            View::Shelf | View::Title => true,
            View::Fetching => self.behind.is_empty(),
            _ => false,
        }
    }

    fn save_place(&self, context: &mut Context) {
        let Some(open) = &self.open else {
            return;
        };
        let at = match self.view {
            View::Reading => "reading",
            View::End => "end",
            _ => "title",
        };
        context
            .store()
            .save(PLACE, format!("{at} {}", open.article.date).into_bytes());
    }

    fn listed(&self, date: Date) -> Option<Listed> {
        self.kept.iter().find(|listed| listed.date == date).cloned()
    }

    /// The list has been read, so there is something to show.
    fn begin(&mut self, context: &mut Context) {
        // Somebody who stopped in the middle of an article is put back there,
        // whatever day it is. A long one takes more than an evening.
        let left_open = self
            .place
            .as_ref()
            .filter(|(at, _)| at == "reading")
            .and_then(|(_, date)| self.listed(*date));
        if let Some(listed) = left_open {
            self.opening = Some(Opening::start(context, listed));
        }
        self.look_for_today(context);
        if self.view == View::Shelf && self.opening.is_none() {
            self.view = View::Fetching;
        }
        self.show(context);
    }

    /// Opens or fetches today's article, once a day, unless something else is
    /// being read, in which case it is fetched behind that.
    fn look_for_today(&mut self, context: &mut Context) {
        let Some(today) = today() else {
            self.note = Some(Note {
                level: BannerLevel::Error,
                words: "The reader does not know the date. Set it in Settings, then open this app again.".to_owned(),
            });
            return;
        };
        if self.asked_on == Some(today) {
            return;
        }
        self.asked_on = Some(today);
        let busy = self.opening.is_some() || matches!(self.view, View::Reading | View::Day);
        if busy {
            if self.listed(today).is_none() && self.fetch.is_none() && self.filing.is_none() {
                self.fetch = Some(Fetch::start(context, today));
            }
            return;
        }
        self.read_day(context, today);
    }

    /// Opens a day's article, from the shelf or from Wikipedia.
    fn read_day(&mut self, context: &mut Context, date: Date) {
        self.trouble = None;
        self.note = None;
        if self
            .open
            .as_ref()
            .is_some_and(|open| open.article.date == date)
        {
            self.go_home(context);
            return;
        }
        if let Some(listed) = self.listed(date) {
            self.close_article(context);
            self.view = View::Shelf;
            self.behind.clear();
            self.opening = Some(Opening::start(context, listed));
            return;
        }
        self.wanted = Some(date);
        self.go(View::Fetching);
        if self.open.is_none() {
            self.behind.clear();
        }
        let coming = self.fetch.as_ref().map(Fetch::date) == Some(date)
            || self
                .filing
                .as_ref()
                .is_some_and(|filing| filing.arrived.article.date == date);
        if coming {
            return;
        }
        if let Some(fetch) = self.fetch.take() {
            fetch.stop(context);
        }
        self.fetch = Some(Fetch::start(context, date));
    }

    fn heard(&mut self, context: &mut Context, heard: Heard) {
        match heard {
            Heard::Elsewhere | Heard::Working(false) => {}
            Heard::Working(true) => {
                if self.view == View::Fetching {
                    self.show(context);
                }
            }
            Heard::Stopped(trouble) => {
                let date = self.fetch.take().map(|fetch| fetch.date());
                if self.view == View::Fetching && date == self.wanted {
                    self.trouble = Some(trouble);
                    self.show(context);
                }
            }
            Heard::Here(arrived) => {
                self.fetch = None;
                self.filing = Some(Filing::start(context, *arrived));
            }
        }
    }

    /// The article is on the shelf, or as near as it will get.
    fn delivered(&mut self, context: &mut Context, arrived: Arrived, kept: bool) {
        let listed = Listed::of(&arrived.article);
        // Anybody who has gone to look at something else meanwhile is left
        // there, and finds the article on the list.
        let opening = self.view == View::Fetching && self.wanted == Some(listed.date);
        if kept {
            for gone in library::keep(&mut self.kept, listed) {
                context.shelf().remove(gone.file());
                for picture in gone.pictures {
                    context.shelf().remove(picture);
                }
            }
            context.store().save(KEPT, library::encode(&self.kept));
        } else {
            // The files that did fit are no use without the rest.
            context.shelf().remove(listed.file());
            for picture in listed.pictures {
                context.shelf().remove(picture);
            }
        }
        if opening {
            self.open_article(context, arrived);
        }
        if !kept {
            self.note = Some(Note {
                level: BannerLevel::Error,
                words: if opening {
                    "There is no room on the reader to keep this article. It can be read until the app is closed."
                } else {
                    "There is no room on the reader for today\u{2019}s article."
                }
                .to_owned(),
            });
        }
        self.show(context);
    }

    /// Puts an article on the panel at its first page, or where it was left.
    fn open_article(&mut self, context: &mut Context, arrived: Arrived) {
        self.close_article(context);
        let date = arrived.article.date;
        self.open = Some(arrived);
        self.behind.clear();
        self.page = 0;
        let place = self.place.take().filter(|(_, saved)| *saved == date);
        if place.is_some_and(|(at, _)| at == "reading") {
            self.read(context);
        } else {
            self.go_home(context);
        }
    }

    fn close_article(&mut self, context: &mut Context) {
        self.keep_position(context);
        self.book.close(context);
        if self.lead.take().is_some() {
            context.drop_picture(LEAD);
        }
        if let Some(task) = self.drawing.take() {
            context.cancel(task);
        }
        self.open = None;
    }

    /// Has the first page's picture drawn, in a turn of its own.
    fn draw_lead(&mut self, context: &mut Context) {
        let pictured = self
            .open
            .as_ref()
            .is_some_and(|open| lead_bytes(open).is_some());
        if self.view == View::Title && pictured && self.lead.is_none() && self.drawing.is_none() {
            self.drawing = context.spawn(Task::Sleep { seconds: 0 });
        }
    }

    fn drawn(&mut self, context: &mut Context) {
        let metrics = context.metrics();
        let picture = self.open.as_ref().and_then(lead_bytes).and_then(|bytes| {
            let width = u32::try_from(metrics.width).unwrap_or(1072);
            let height = u32::try_from(metrics.height / 2).unwrap_or(724);
            kobo_bookview::shrunk_photo(bytes, width, height)
                .or_else(|| kobo_image::decode(bytes).ok())?
                .fit(width, height)
                .ok()
        });
        if let Some(picture) = picture {
            self.lead = context.put_picture(
                LEAD,
                picture.width(),
                picture.height(),
                picture.grey().to_vec(),
            );
        }
    }

    /// The name the reader's place in an article is kept under.
    fn identity(date: Date) -> String {
        positions::identity(&format!("featured:en:{date}"))
    }

    /// Opens the article to read, wherever it was left.
    fn read(&mut self, context: &mut Context) {
        let Some(open) = &self.open else {
            return;
        };
        if self.book.reader().is_none() {
            let document = open.article.document(&open.pictures);
            let memory = self.progress.memory(&Self::identity(open.article.date));
            self.book.open_incremental(context, document, memory);
        }
        self.go(View::Reading);
        self.save_place(context);
    }

    /// Whether the open article has been read past its beginning.
    fn is_begun(&self) -> bool {
        self.open
            .as_ref()
            .is_some_and(|open| self.progress.memory(&Self::identity(open.article.date)).at > 0)
    }

    fn keep_position(&mut self, context: &mut Context) {
        if let (Some(open), Some(memory)) = (&self.open, self.book.memory()) {
            let memory = memory.clone();
            self.progress
                .keep(context, Self::identity(open.article.date), memory);
        }
    }

    /// Whether the page after this one is past the end of the article.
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

    /// The file of a listed article is gone or damaged, so it is taken off
    /// the list and can be fetched again.
    fn lost(&mut self, context: &mut Context, listed: &Listed) {
        context.log(
            LogLevel::Warn,
            format!("the article for {} could not be read", listed.date),
        );
        self.kept.retain(|kept| kept.date != listed.date);
        context.store().save(KEPT, library::encode(&self.kept));
        self.read_day(context, listed.date);
        self.show(context);
    }

    fn act(&mut self, context: &mut Context, action: ActionId) {
        let is = |name: &str| action == action_id(name);
        if action == ActionId::BACK {
            self.back(context);
        } else if is("read") {
            self.read(context);
        } else if is("title") {
            self.go_home(context);
        } else if is("kept") {
            self.go(View::Kept);
        } else if is("day") {
            self.month = today().map(Month::of);
            self.go(View::Day);
        } else if is("today") {
            if let Some(today) = today() {
                self.read_day(context, today);
            }
        } else if is("again") {
            if let Some(date) = self.wanted.or_else(today) {
                self.read_day(context, date);
            }
        } else if is("read-kept") {
            // What is being fetched carries on behind this.
            if self.open.is_some() {
                self.go_home(context);
            } else if let Some(listed) = self.kept.first().cloned() {
                self.read_day(context, listed.date);
            }
        } else if is("previous") {
            self.page = self.page.saturating_sub(1);
        } else if is("next") {
            self.page += 1;
        } else if is("end-previous") {
            self.view = View::Reading;
            self.save_place(context);
        } else if let Some((_, by)) = [
            ("year-less", -12),
            ("year-more", 12),
            ("month-less", -1),
            ("month-more", 1),
        ]
        .into_iter()
        .find(|(name, _)| is(name))
        {
            if let (Some(month), Some(today)) = (self.month, today()) {
                self.month = Some(month.moved(by, today));
            }
        } else if let Some(at) = (0..self.kept.len()).find(|at| is(&format!("kept-{at}"))) {
            let date = self.kept[at].date;
            self.read_day(context, date);
        } else if let Some(day) = (1..=31).find(|day| is(&format!("day-{day}"))) {
            if let (Some(month), Some(today)) = (self.month, today()) {
                if day <= month.last_day(today) {
                    self.read_day(
                        context,
                        Date {
                            year: month.year,
                            month: month.month,
                            day,
                        },
                    );
                }
            }
        }
    }
}

/// The bytes of the picture the article is shown with, if it came.
fn lead_bytes(open: &Arrived) -> Option<&[u8]> {
    let name = open.article.lead.as_ref()?.kept.as_ref()?;
    open.pictures
        .iter()
        .find(|(held, _)| held == name)
        .map(|(_, bytes)| bytes.as_slice())
}

impl KoboApp for App {
    fn on_start(&mut self, context: &mut Context) {
        // The place comes before the list, because the article it is in is
        // opened as soon as the list has been read.
        for key in [positions::KEY, PLACE, KEPT] {
            context.store().load(key);
        }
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
            PLACE => self.place = bytes.as_deref().and_then(read_place),
            KEPT => {
                self.kept = bytes
                    .as_deref()
                    .and_then(library::decode)
                    .unwrap_or_default();
                if !self.list_loaded {
                    self.list_loaded = true;
                    self.begin(context);
                }
            }
            _ => {}
        }
    }

    fn on_save(&mut self, context: &mut Context, key: &str, result: StoreResult) {
        if key == positions::KEY {
            self.progress.saved(context, result);
        } else if key == KEPT && matches!(result, StoreResult::Denied(_)) {
            self.note = Some(Note {
                level: BannerLevel::Error,
                words: "The reader has no room left, so this article may not be here next time."
                    .to_owned(),
            });
            self.show(context);
        }
    }

    fn on_shelf(&mut self, context: &mut Context, name: &str, result: StoreResult) {
        if let Some(filing) = &mut self.filing {
            let kept = match filing.shelf(context, name, &result) {
                Moved::Elsewhere => None,
                Moved::Moving => return,
                Moved::Done => Some(true),
                Moved::Failed => Some(false),
            };
            if let Some(kept) = kept {
                if let Some(filing) = self.filing.take() {
                    self.delivered(context, filing.arrived, kept);
                }
                return;
            }
        }
        if let Some(opening) = &mut self.opening {
            match opening.shelf(context, name, &result) {
                Opened::Elsewhere | Opened::Moving => {}
                Opened::Article(arrived) => {
                    self.opening = None;
                    self.open_article(context, *arrived);
                    self.show(context);
                }
                Opened::Lost => {
                    if let Some(opening) = self.opening.take() {
                        self.lost(context, &opening.listed);
                    }
                }
            }
        }
    }

    fn on_action(&mut self, context: &mut Context, action: ActionId) {
        if self.view == View::Reading && self.book.memory().is_some() {
            if action == action_id(kobo_read::action::FORWARD) && self.at_the_end() {
                self.keep_position(context);
                self.view = View::End;
                self.save_place(context);
                self.show(context);
                return;
            }
            match self.book.act(context, action) {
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
        if self.list_loaded {
            self.look_for_today(context);
        }
        self.draw_lead(context);
        self.show(context);
    }

    fn on_task(&mut self, context: &mut Context, task: TaskId, outcome: TaskOutcome) {
        if self.drawing == Some(task) {
            self.drawing = None;
            if matches!(outcome, TaskOutcome::Completed(_)) {
                self.drawn(context);
                if self.view == View::Title {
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
        if let Some(fetch) = &mut self.fetch {
            let heard = fetch.task(context, task, &outcome);
            self.heard(context, heard);
        }
        // A lane the fetch could not have a moment ago may be free now.
        if let Some(fetch) = &mut self.fetch {
            fetch.pump(context);
        }
    }
}

/// Reads a saved place: where in the article, and which article.
fn read_place(bytes: &[u8]) -> Option<(String, Date)> {
    let text = std::str::from_utf8(bytes).ok()?;
    let (at, date) = text.split_once(' ')?;
    Some((at.to_owned(), read_date(date.trim())?))
}

fn main() -> ExitCode {
    let app = App {
        book: BookView::new().sweeping(),
        ..App::default()
    };
    match kobo_sdk::run("featured", app) {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("kobo-featured: {error}");
            ExitCode::FAILURE
        }
    }
}

#[cfg(test)]
mod tests;
