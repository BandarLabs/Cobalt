//! Old Newspapers: an American newspaper page printed on this day of the year,
//! about a hundred years ago.
//!
//! The whole page comes first, because a front page says most of what it has
//! to say by its layout. A tap draws the part under the finger at the size it
//! was printed. The words a computer read from that part are there for anyone
//! the old type defeats, always under a line saying they are often wrong.
//!
//! Pages come from the Library of Congress as they are opened, one picture for
//! the whole page and one for each part. The list of what was printed when is
//! carried with the application (see `issues`), so choosing a paper costs the
//! network nothing.

mod calendar;
mod contents;
mod issues;
mod region;
mod saved;
mod scan;
mod screens;
#[cfg(test)]
mod tests;
mod words;

use calendar::{Day, MonthDay};
use issues::Issue;
use kobo_sdk::clock::{Clock as _, SystemClock};
use kobo_sdk::failure::Problem;
use kobo_sdk::prelude::*;
use kobo_sdk::{Task, TaskError, TaskId, TaskOutcome, TilePicture};
use region::{Region, Sheet, Size, Step};
use saved::{Kept, Place, Saved, View};
use scan::{Drawn, Scan};
use std::collections::VecDeque;
use std::process::ExitCode;

/// The store key the owner's place is kept under.
const PLACE: &str = "place";
const PICTURE: kobo_sdk::PictureHandle = kobo_sdk::PictureHandle(1);
/// Wide enough to fill the widest panel with a whole page, and to look like
/// print when a third of it is enlarged while the sharp part is on its way.
const PAGE_WIDTH: u32 = 1300;
/// The most any one file may be. The largest word list seen is 2.2 MB and the
/// largest picture under 1 MB.
const LARGEST: u32 = 4 * 1024 * 1024;
/// How many parts are held ready to be drawn again.
const PARTS_HELD: usize = 6;

/// What the screen is for.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
enum Show {
    /// The newspaper itself, whole or in part.
    #[default]
    Page,
    /// The papers printed on one day, and which page of that list.
    Papers(usize),
    /// The pages of this issue, and which page of that list.
    Pages(usize),
    Months,
    Days(u8),
}

/// What a fetch is for.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Want {
    Contents,
    Page,
    Part,
    Words,
    /// Something likely to be asked for next. Its failure is nobody's concern.
    Ahead,
}

#[derive(Clone, Debug)]
struct Fetch {
    want: Want,
    key: String,
    address: String,
    /// Nothing until there is a free lane to send it down.
    task: Option<TaskId>,
}

/// The picture on the panel.
#[derive(Clone, Debug)]
struct Shown {
    key: String,
    picture: TilePicture,
    /// Where the page lies in it: left, top, width, height.
    page: (u32, u32, u32, u32),
    /// Whether this is the sharp picture or the enlarged stand-in.
    sharp: bool,
}

struct OldNews {
    today: fn() -> Day,
    saved: Saved,
    /// The record as it was last written, so that nothing is written twice.
    written: String,
    show: Show,
    listed: MonthDay,
    issues: Vec<Issue>,
    size: Size,
    scan: Option<(String, Scan)>,
    shown: Option<Shown>,
    /// A page's picture waiting to be decoded, in a callback of its own.
    undecoded: Option<(String, Vec<u8>)>,
    nap: Option<TaskId>,
    fetches: Vec<Fetch>,
    parts: VecDeque<(String, Vec<u8>)>,
    ahead: Option<(String, Vec<u8>)>,
    words: Option<(String, String)>,
    /// The words of one part, set in pages for this panel.
    text: Option<(String, Vec<Vec<String>>)>,
    loading: Option<(Kept, String, ShelfDownload)>,
    keeping: VecDeque<(Kept, String, ShelfUpload)>,
    failure: Option<(Want, Problem)>,
}

fn reader_day() -> Day {
    // A reader with no clock set still opens a page: the first of January.
    SystemClock::reader()
        .now()
        .ok()
        .and_then(kobo_sdk::clock::Snapshot::date)
        .and_then(|date| Day::new(i32::from(date.year), date.month, date.day))
        .unwrap_or_default()
}

impl OldNews {
    fn new(today: fn() -> Day) -> Self {
        Self {
            today,
            saved: Saved::default(),
            written: String::new(),
            show: Show::Page,
            listed: MonthDay { month: 1, day: 1 },
            issues: Vec::new(),
            size: Size::Columns,
            scan: None,
            shown: None,
            undecoded: None,
            nap: None,
            fetches: Vec::new(),
            parts: VecDeque::new(),
            ahead: None,
            words: None,
            text: None,
            loading: None,
            keeping: VecDeque::new(),
            failure: None,
        }
    }

    fn todays(&self) -> MonthDay {
        let (_, month, day) = (self.today)().date();
        MonthDay { month, day }
    }

    /// The room a picture has: the panel above the bar of controls.
    fn panel(context: &Context) -> (u32, u32) {
        let metrics = context.metrics();
        let side = |length: i32| u32::try_from(length).unwrap_or(1).max(1);
        (
            side(metrics.width),
            side(metrics.height - metrics.nav_bar_height()),
        )
    }

    fn sheet(&self, context: &Context) -> Option<Sheet> {
        let (_, scan) = self.scan.as_ref()?;
        Some(Sheet {
            scan: scan.size(),
            page: scan.page,
            panel: Self::panel(context),
        })
    }

    fn save(&mut self, context: &mut Context) {
        let words = self.saved.words();
        if words != self.written {
            context.store().save(PLACE, words.clone().into_bytes());
            self.written = words;
        }
    }

    // Choosing a paper.

    fn list(&mut self, day: MonthDay) {
        self.listed = day;
        self.issues = issues::printed_on(day);
    }

    /// Opens today's page.
    fn open_today(&mut self, context: &mut Context) {
        self.list(self.todays());
        if let Some(issue) = issues::for_today(&self.issues, (self.today)()).cloned() {
            self.open(context, Place::at_the_front(issue));
        }
    }

    fn open(&mut self, context: &mut Context, place: Place) {
        let before = self.saved.place.replace(place);
        // Only a page that was really seen is worth going back to.
        if let Some(before) = before.filter(|before| !before.pages.is_empty()) {
            self.saved.earlier = Some(before);
        }
        self.saved.used = Some((self.today)());
        self.ahead = None;
        self.leave_page(context);
        self.show = Show::Page;
        self.save(context);
        self.proceed(context);
    }

    /// Lets go of everything that belongs to the page being left.
    fn leave_page(&mut self, context: &mut Context) {
        for fetch in self.fetches.drain(..) {
            if let Some(task) = fetch.task {
                context.cancel(task);
            }
        }
        self.scan = None;
        self.undecoded = None;
        self.parts.clear();
        self.words = None;
        self.text = None;
        self.loading = None;
        self.failure = None;
    }

    fn turn_to(&mut self, context: &mut Context, page: usize) {
        let Some(place) = &mut self.saved.place else {
            return;
        };
        if page >= place.pages.len() {
            return;
        }
        self.show = Show::Page;
        if page != place.page {
            place.page = page;
            place.view = View::Whole;
            self.leave_page(context);
        }
        self.save(context);
        self.proceed(context);
    }

    // Getting what the page needs.

    /// Does the next thing the current place needs, and draws where that
    /// leaves the screen. Everything that changes the place ends here.
    fn proceed(&mut self, context: &mut Context) {
        self.step(context);
        self.draw(context);
    }

    fn step(&mut self, context: &mut Context) {
        let Some(place) = &self.saved.place else {
            return;
        };
        let Some(key) = place.key() else {
            let address = place.issue.contents_address();
            self.fetch(context, Want::Contents, address.clone(), address);
            return;
        };
        if self.scan.as_ref().is_none_or(|(held, _)| *held != key) {
            self.get_page(context, key);
            return;
        }
        let view = place.view;
        match view {
            View::Whole => self.paint_whole(context, key),
            View::Part(part, _) => self.paint_part(context, &key, part),
            View::Words(part, _, _) => self.set_words(context, &key, part),
        }
    }

    fn get_page(&mut self, context: &mut Context, key: String) {
        if self.undecoded.is_some() || self.is_loading(Kept::Page) {
            return;
        }
        if let Some((_, bytes)) = self.ahead.take_if(|(held, _)| *held == key) {
            self.keep(context, Kept::Page, &key, bytes.clone());
            self.undecoded = Some((key, bytes));
            self.pause(context);
        } else if self.saved.kept(Kept::Page) == Some(key.as_str()) {
            self.load(context, Kept::Page, key);
        } else if let Some(address) = self.page_address(0) {
            self.fetch(context, Want::Page, key, address);
        }
    }

    /// The address of the whole of a page this many after the current one.
    fn page_address(&self, after: usize) -> Option<String> {
        let place = self.saved.place.as_ref()?;
        let page = place.pages.get(place.page + after)?;
        Some(place.issue.picture_address(&page.name, None, PAGE_WIDTH))
    }

    /// Comes back in a callback of its own, so that decoding a picture and
    /// drawing it are never one long wait for the panel.
    fn pause(&mut self, context: &mut Context) {
        if self.nap.is_none() {
            self.nap = context.spawn(Task::Sleep { seconds: 0 });
        }
        if self.nap.is_none() {
            // Every lane is busy. Late is better than never.
            self.after_pause(context);
        }
    }

    fn after_pause(&mut self, context: &mut Context) {
        if let Some((key, bytes)) = self.undecoded.take() {
            if let Ok(scan) = Scan::read(&bytes) {
                self.scan = Some((key, scan));
                self.pause(context);
            } else {
                self.saved.set_kept(Kept::Page, None);
                self.failure = Some((Want::Page, screens::unreadable()));
                self.draw(context);
            }
            return;
        }
        self.proceed(context);
    }

    fn paint_whole(&mut self, context: &mut Context, key: String) {
        if self.shown.as_ref().is_none_or(|shown| shown.key != key) {
            let panel = Self::panel(context);
            let drawn = self.scan.as_ref().map(|(_, scan)| scan.whole(panel));
            self.put(context, key, drawn, true);
        }
        // The page after this one is the likeliest thing to be asked for.
        let next = self.saved.place.as_ref().and_then(|place| {
            let page = place.page + 1;
            Place {
                page,
                ..place.clone()
            }
            .key()
        });
        if let (Some(next), Some(address)) = (next, self.page_address(1)) {
            if self.ahead.as_ref().is_none_or(|(held, _)| *held != next) {
                self.fetch(context, Want::Ahead, next, address);
            }
        }
    }

    fn paint_part(&mut self, context: &mut Context, page: &str, part: Region) {
        let key = part_key(page, part);
        let shown = self.shown.as_ref().filter(|shown| shown.key == key);
        if shown.is_some_and(|shown| shown.sharp) {
            return;
        }
        let soft_is_shown = shown.is_some();
        let panel = Self::panel(context);
        let Some((_, scan)) = &self.scan else {
            return;
        };
        if let Some(at) = self.parts.iter().position(|(held, _)| *held == key) {
            let drawn = scan.sharp(&self.parts[at].1, panel);
            if drawn.is_ok() {
                self.put(context, key, Some(drawn), true);
                self.get_next_part(context, page, part);
                return;
            }
            self.parts.remove(at);
            self.failure = Some((Want::Part, screens::unreadable()));
        }
        if !soft_is_shown {
            let drawn = scan.enlarged(part, panel);
            self.put(context, key.clone(), Some(drawn), false);
        }
        if self.failure.is_some() || self.is_loading(Kept::Part) {
            return;
        }
        if self.saved.kept(Kept::Part) == Some(key.as_str()) {
            self.load(context, Kept::Part, key);
        } else if let Some(address) = self.part_address(context, part) {
            self.fetch(context, Want::Part, key, address);
        }
    }

    fn part_address(&self, context: &Context, part: Region) -> Option<String> {
        let place = self.saved.place.as_ref()?;
        let page = place.pages.get(place.page)?;
        let (width, _) = Self::panel(context);
        Some(place.issue.picture_address(&page.name, Some(part), width))
    }

    fn get_next_part(&mut self, context: &mut Context, page: &str, part: Region) {
        let Some(next) = self
            .sheet(context)
            .and_then(|sheet| sheet.following(part, Step::Overlapping))
        else {
            return;
        };
        let key = part_key(page, next);
        if self.parts.iter().any(|(held, _)| *held == key) {
            return;
        }
        if let Some(address) = self.part_address(context, next) {
            self.fetch(context, Want::Ahead, key, address);
        }
    }

    fn put(
        &mut self,
        context: &mut Context,
        key: String,
        drawn: Option<Result<Drawn, kobo_image::ImageError>>,
        sharp: bool,
    ) {
        let (width, height) = Self::panel(context);
        let Some(Ok(drawn)) = drawn else {
            self.shown = None;
            self.failure = Some((Want::Page, screens::unreadable()));
            return;
        };
        self.shown = context
            .put_picture(PICTURE, width, height, drawn.grey)
            .map(|picture| Shown {
                key,
                picture,
                page: drawn.page,
                sharp,
            });
        if self.shown.is_none() {
            self.failure = Some((Want::Page, screens::unreadable()));
        }
    }

    fn set_words(&mut self, context: &mut Context, page: &str, part: Region) {
        let key = part_key(page, part);
        if self.text.as_ref().is_some_and(|(held, _)| *held == key) {
            return;
        }
        let Some((_, file)) = self.words.as_ref().filter(|(held, _)| held == page) else {
            if self.failure.is_some() || self.is_loading(Kept::Words) {
                return;
            }
            if self.saved.kept(Kept::Words) == Some(page) {
                self.load(context, Kept::Words, page.to_owned());
            } else if let Some(address) = self.words_address() {
                self.fetch(context, Want::Words, page.to_owned(), address);
            }
            return;
        };
        let Some(paragraphs) = words::paragraphs(file, part) else {
            self.words = None;
            self.saved.set_kept(Kept::Words, None);
            self.failure = Some((Want::Words, screens::unreadable()));
            return;
        };
        let text = if paragraphs.is_empty() {
            screens::NO_WORDS.to_owned()
        } else {
            format!("{}\n\n{}", screens::WARNING, paragraphs.join("\n\n"))
        };
        let pages = context.paginate_reading(&text, false);
        if let Some(place) = &mut self.saved.place {
            if let View::Words(_, _, at) = &mut place.view {
                *at = (*at).min(pages.len().saturating_sub(1));
            }
        }
        self.text = Some((key, pages));
        self.save(context);
    }

    fn words_address(&self) -> Option<String> {
        let place = self.saved.place.as_ref()?;
        let page = place.pages.get(place.page)?;
        Some(place.issue.words_address(&page.name))
    }

    // The network.

    fn fetch(&mut self, context: &mut Context, want: Want, key: String, address: String) {
        if let Some(fetch) = self.fetches.iter_mut().find(|fetch| fetch.key == key) {
            // It was on its way already; now somebody is waiting for it.
            if want != Want::Ahead {
                fetch.want = want;
            }
            return;
        }
        if self.failure.is_some() && want != Want::Ahead {
            return;
        }
        let fetch = Fetch {
            want,
            key,
            address,
            task: None,
        };
        if want == Want::Ahead {
            self.fetches.push(fetch);
        } else {
            self.fetches.insert(0, fetch);
        }
        self.send(context);
    }

    fn send(&mut self, context: &mut Context) {
        for fetch in &mut self.fetches {
            if fetch.task.is_none() {
                fetch.task = context.spawn_retrying(Task::Fetch {
                    url: fetch.address.clone(),
                    offset: 0,
                    max_bytes: LARGEST,
                    credential: None,
                    headers: Vec::new(),
                });
                if fetch.task.is_none() {
                    break;
                }
            }
        }
    }

    fn arrived(&mut self, context: &mut Context, fetch: Fetch, bytes: Vec<u8>) {
        match fetch.want {
            Want::Contents => {
                let pages = contents::pages(&String::from_utf8_lossy(&bytes));
                if pages.is_empty() {
                    self.failure = Some((Want::Contents, screens::unreadable()));
                    self.draw(context);
                    return;
                }
                if let Some(place) = &mut self.saved.place {
                    place.pages = pages;
                }
                self.save(context);
                self.proceed(context);
            }
            Want::Page => {
                self.keep(context, Kept::Page, &fetch.key, bytes.clone());
                self.undecoded = Some((fetch.key, bytes));
                self.pause(context);
            }
            Want::Part => {
                self.keep(context, Kept::Part, &fetch.key, bytes.clone());
                self.hold_part(fetch.key, bytes);
                self.proceed(context);
            }
            Want::Words => {
                self.keep(context, Kept::Words, &fetch.key, bytes.clone());
                self.words = Some((fetch.key, String::from_utf8_lossy(&bytes).into_owned()));
                self.proceed(context);
            }
            // Nothing on the panel is waiting for this, so nothing is drawn.
            Want::Ahead => {
                if fetch.key.contains("pct:") {
                    self.hold_part(fetch.key, bytes);
                } else {
                    self.ahead = Some((fetch.key, bytes));
                }
            }
        }
    }

    fn hold_part(&mut self, key: String, bytes: Vec<u8>) {
        if self.parts.len() >= PARTS_HELD {
            self.parts.pop_front();
        }
        self.parts.push_back((key, bytes));
    }

    fn failed(&mut self, context: &mut Context, want: Want, error: TaskError) {
        if want == Want::Ahead {
            return;
        }
        self.failure = Some((want, screens::explained(error)));
        self.draw(context);
    }

    // The files kept on the reader.

    fn is_loading(&self, kind: Kept) -> bool {
        self.loading
            .as_ref()
            .is_some_and(|(held, _, _)| *held == kind)
    }

    fn load(&mut self, context: &mut Context, kind: Kept, key: String) {
        let mut file = ShelfDownload::new(kind.name()).at_most(LARGEST as usize);
        file.start(context);
        self.loading = Some((kind, key, file));
    }

    /// Puts a file on the shelf. The record stops naming the old one before
    /// the first byte of the new one is written, so a reader switched off half
    /// way finds nothing kept rather than the wrong page.
    fn keep(&mut self, context: &mut Context, kind: Kept, key: &str, bytes: Vec<u8>) {
        self.saved.set_kept(kind, None);
        self.save(context);
        self.keeping
            .push_back((kind, key.to_owned(), ShelfUpload::new(kind.name(), bytes)));
        if self.keeping.len() == 1 {
            self.keep_next(context);
        }
    }

    fn keep_next(&mut self, context: &mut Context) {
        if let Some((_, _, file)) = self.keeping.front_mut() {
            file.start(context);
        }
    }

    /// Hands a loaded file on. A file that will not load is fetched instead.
    fn loaded(&mut self, context: &mut Context, result: &StoreResult) {
        let Some((_, _, file)) = &mut self.loading else {
            return;
        };
        match file.advance(context, result) {
            ShelfProgress::Done => {
                let Some((kind, key, file)) = self.loading.take() else {
                    return;
                };
                let bytes = file.take();
                match kind {
                    Kept::Page => {
                        self.undecoded = Some((key, bytes));
                        self.pause(context);
                    }
                    Kept::Part => {
                        self.hold_part(key, bytes);
                        self.proceed(context);
                    }
                    Kept::Words => {
                        self.words = Some((key, String::from_utf8_lossy(&bytes).into_owned()));
                        self.proceed(context);
                    }
                }
            }
            ShelfProgress::Failed(_) => {
                if let Some((kind, _, _)) = self.loading.take() {
                    self.saved.set_kept(kind, None);
                    self.save(context);
                }
                self.proceed(context);
            }
            ShelfProgress::Moving { .. } | ShelfProgress::Elsewhere => {}
        }
    }

    fn kept(&mut self, context: &mut Context, result: &StoreResult) {
        let Some((_, _, file)) = self.keeping.front_mut() else {
            return;
        };
        match file.advance(context, result) {
            ShelfProgress::Done => {
                if let Some((kind, key, _)) = self.keeping.pop_front() {
                    self.saved.set_kept(kind, Some(key));
                    self.save(context);
                }
                self.keep_next(context);
            }
            // Nothing is lost but the copy: the page is on the panel, and it
            // will be fetched again if it is asked for again.
            ShelfProgress::Failed(_) => {
                self.keeping.pop_front();
                self.keep_next(context);
            }
            ShelfProgress::Moving { .. } | ShelfProgress::Elsewhere => {}
        }
    }

    // Moving about.

    /// Looks at the current page in another way.
    fn look(&mut self, context: &mut Context, view: View) {
        if let Some(place) = &mut self.saved.place {
            place.view = view;
        }
        self.failure = None;
        self.show = Show::Page;
        // What was wanted for the last part is not wanted for this one. Those
        // on their way are left to arrive, for they may be asked for again.
        for fetch in &mut self.fetches {
            fetch.want = Want::Ahead;
        }
        self.save(context);
        self.proceed(context);
    }

    fn view(&self) -> View {
        self.saved
            .place
            .as_ref()
            .map(|place| place.view)
            .unwrap_or_default()
    }

    fn tapped(&mut self, context: &mut Context, point: (u32, u32)) {
        let Some(sheet) = self.sheet(context) else {
            return;
        };
        match self.view() {
            View::Whole => self.enlarge(context, &sheet, point, self.size),
            View::Part(part, size) => match region::way_of_tap(point, sheet.panel) {
                Some(way) => {
                    if let Some(next) = sheet.beside(part, way, Step::Overlapping) {
                        self.look(context, View::Part(next, size));
                    }
                }
                None => self.resize(context, &sheet, part, point, size.other()),
            },
            View::Words(..) => {}
        }
    }

    fn pinched(&mut self, context: &mut Context, point: (u32, u32), closer: bool) {
        let Some(sheet) = self.sheet(context) else {
            return;
        };
        match (self.view(), closer) {
            (View::Whole, true) => self.enlarge(context, &sheet, point, Size::Columns),
            (View::Part(part, Size::Columns), true) => {
                self.resize(context, &sheet, part, point, Size::Large);
            }
            (View::Part(part, Size::Large), false) => {
                self.resize(context, &sheet, part, point, Size::Columns);
            }
            (View::Part(_, Size::Columns), false) => self.look(context, View::Whole),
            _ => {}
        }
    }

    /// From the whole page to the part of it under a finger.
    fn enlarge(&mut self, context: &mut Context, sheet: &Sheet, point: (u32, u32), size: Size) {
        let Some(shown) = &self.shown else {
            return;
        };
        let (left, top, width, height) = shown.page;
        let along = |at: u32, start: u32, length: u32, from: u32, side: u32| {
            from + at.saturating_sub(start).min(length) * side / length.max(1)
        };
        let page = sheet.page;
        let point = (
            along(point.0, left, width, page.left, page.width),
            along(point.1, top, height, page.top, page.height),
        );
        self.size = size;
        self.look(context, View::Part(sheet.part_at(point, size), size));
    }

    fn resize(
        &mut self,
        context: &mut Context,
        sheet: &Sheet,
        part: Region,
        point: (u32, u32),
        size: Size,
    ) {
        self.size = size;
        let point = sheet.point_in(part, point);
        self.look(context, View::Part(sheet.part_at(point, size), size));
    }

    /// The part of this size with the same middle as another.
    fn same_middle(&self, context: &Context, part: Region, size: Size) -> Region {
        self.sheet(context).map_or(part, |sheet| {
            let middle = (sheet.panel.0 / 2, sheet.panel.1 / 2);
            sheet.part_at(sheet.point_in(part, middle), size)
        })
    }

    /// The side buttons, and the turning taps of the lists.
    fn turn(&mut self, context: &mut Context, forward: bool) {
        let along = |at: usize| {
            if forward {
                at + 1
            } else {
                at.saturating_sub(1)
            }
        };
        match self.show {
            Show::Papers(at) => self.show = Show::Papers(along(at)),
            Show::Pages(at) => self.show = Show::Pages(along(at)),
            Show::Months | Show::Days(_) => return,
            Show::Page => {
                self.turn_in_page(context, forward);
                return;
            }
        }
        self.draw(context);
    }

    fn turn_in_page(&mut self, context: &mut Context, forward: bool) {
        let sheet = self.sheet(context);
        let page = self.saved.place.as_ref().map_or(0, |place| place.page);
        let beside = |part: Region, step: Step| {
            let sheet = sheet.as_ref()?;
            if forward {
                sheet.following(part, step)
            } else {
                sheet.preceding(part, step)
            }
        };
        match self.view() {
            View::Whole => {
                if forward {
                    self.turn_to(context, page + 1);
                } else if page > 0 {
                    self.turn_to(context, page - 1);
                }
            }
            View::Part(part, size) => {
                if let Some(next) = beside(part, Step::Overlapping) {
                    self.look(context, View::Part(next, size));
                }
            }
            View::Words(part, size, at) => {
                let last = self
                    .text
                    .as_ref()
                    .map_or(0, |(_, pages)| pages.len().saturating_sub(1));
                let view = if forward && at < last {
                    Some(View::Words(part, size, at + 1))
                } else if !forward && at > 0 {
                    Some(View::Words(part, size, at - 1))
                } else {
                    // Past the end of these words come the words beside them.
                    // Going back lands on the last page, wherever that is.
                    beside(part, Step::Whole)
                        .map(|next| View::Words(next, size, if forward { 0 } else { usize::MAX }))
                };
                if let Some(view) = view {
                    self.look(context, view);
                }
            }
        }
    }

    fn retry(&mut self, context: &mut Context) {
        self.failure = None;
        self.proceed(context);
    }

    fn back(&mut self, context: &mut Context) {
        match self.show {
            Show::Papers(_) | Show::Pages(_) => self.show = Show::Page,
            Show::Months => self.show = Show::Papers(0),
            Show::Days(_) => self.show = Show::Months,
            Show::Page => {
                match self.view() {
                    View::Words(part, size, _) => {
                        let part = match size {
                            Size::Columns => part,
                            Size::Large => self.same_middle(context, part, size),
                        };
                        self.look(context, View::Part(part, size));
                    }
                    View::Part(..) => self.look(context, View::Whole),
                    View::Whole => {}
                }
                return;
            }
        }
        self.proceed(context);
    }

    fn list_day(&mut self, context: &mut Context, day: MonthDay) {
        self.list(day);
        self.show = Show::Papers(0);
        self.draw(context);
    }

    /// The controls whose names carry a number.
    fn numbered(&mut self, context: &mut Context, action: ActionId) {
        let find = |name: &str, count: usize| {
            (0..count).find(|index| action == action_id(&format!("{name}-{index}")))
        };
        match self.show {
            Show::Papers(_) => {
                if let Some(issue) =
                    find("issue", self.issues.len()).and_then(|at| self.issues.get(at).cloned())
                {
                    self.open(context, Place::at_the_front(issue));
                }
            }
            Show::Pages(_) => {
                let count = self
                    .saved
                    .place
                    .as_ref()
                    .map_or(0, |place| place.pages.len());
                if let Some(page) = find("page", count) {
                    self.turn_to(context, page);
                }
            }
            Show::Months => {
                if let Some(month) = find("month", 13).and_then(|at| u8::try_from(at).ok()) {
                    self.show = Show::Days(month);
                    self.draw(context);
                }
            }
            Show::Days(month) => {
                if let Some(day) = find("day", 32)
                    .and_then(|at| u8::try_from(at).ok())
                    .and_then(|day| MonthDay::new(month, day))
                {
                    self.list_day(context, day);
                }
            }
            Show::Page => {}
        }
    }
}

fn part_key(page: &str, part: Region) -> String {
    format!("{page} {}", part.percent())
}

impl KoboApp for OldNews {
    fn on_start(&mut self, context: &mut Context) {
        self.list(self.todays());
        context.store().load(PLACE);
    }

    fn on_load(&mut self, context: &mut Context, _key: &str, result: StoreResult) {
        if let StoreResult::Loaded {
            value: Some(value), ..
        } = result
        {
            self.saved = Saved::read(&String::from_utf8_lossy(&value));
        }
        let today = (self.today)();
        if self.saved.used == Some(today) && self.saved.place.is_some() {
            self.proceed(context);
        } else {
            self.open_today(context);
        }
    }

    fn on_action(&mut self, context: &mut Context, action: ActionId) {
        let margin = screens::margin(context);
        if let Some((x, y)) = action.picture_point() {
            self.tapped(context, (x, y + margin));
            return;
        }
        if let Some((x, y, closer)) = action.picture_pinch() {
            self.pinched(context, (x, y + margin), closer);
            return;
        }
        let named = |name: &str| action == action_id(name);
        if action == ActionId::BACK {
            self.back(context);
        } else if named("previous") || named("next") {
            self.turn(context, named("next"));
        } else if named("papers") {
            self.show = Show::Papers(0);
            self.draw(context);
        } else if named("pages") {
            let page = self.saved.place.as_ref().map_or(0, |place| place.page);
            self.show = Show::Pages(page / screens::PAGES_SHOWN);
            self.draw(context);
        } else if named("next-page") {
            let page = self.saved.place.as_ref().map_or(0, |place| place.page);
            self.turn_to(context, page + 1);
        } else if named("whole") {
            self.look(context, View::Whole);
        } else if named("size") {
            if let (Some(sheet), View::Part(part, size)) = (self.sheet(context), self.view()) {
                let middle = (sheet.panel.0 / 2, sheet.panel.1 / 2);
                self.resize(context, &sheet, part, middle, size.other());
            }
        } else if named("words") {
            if let View::Part(part, size) = self.view() {
                // A larger part cuts most lines short at its sides, and half a
                // line is no use as text. The usual size holds whole columns.
                let part = self.same_middle(context, part, Size::Columns);
                self.look(context, View::Words(part, size, 0));
            }
        } else if named("retry") {
            self.retry(context);
        } else if named("close") {
            self.failure = None;
            // The soft picture stays, and nothing asks for the sharp one
            // again until the owner moves.
            self.draw(context);
        } else if named("day-before") {
            self.list_day(context, self.listed.stepped(false));
        } else if named("day-after") {
            self.list_day(context, self.listed.stepped(true));
        } else if named("another-day") {
            self.show = Show::Months;
            self.draw(context);
        } else if named("today") {
            self.list_day(context, self.todays());
        } else if named("earlier") {
            if let Some(place) = self.saved.earlier.take() {
                self.open(context, place);
            }
        } else {
            self.numbered(context, action);
        }
    }

    fn on_page_turn(&mut self, context: &mut Context, forward: bool) {
        self.turn(context, forward);
    }

    fn on_task(&mut self, context: &mut Context, task: TaskId, outcome: TaskOutcome) {
        if self.nap == Some(task) {
            self.nap = None;
            if !matches!(outcome, TaskOutcome::Cancelled) || self.undecoded.is_some() {
                self.after_pause(context);
            }
            return;
        }
        if let Some(at) = self
            .fetches
            .iter()
            .position(|fetch| fetch.task == Some(task))
        {
            let fetch = self.fetches.remove(at);
            match outcome {
                TaskOutcome::Completed(bytes) => self.arrived(context, fetch, bytes),
                TaskOutcome::Failed(error) => self.failed(context, fetch.want, error),
                TaskOutcome::Cancelled => {}
            }
        }
        // A lane is free, whoever was using it.
        self.send(context);
    }

    fn on_shelf(&mut self, context: &mut Context, name: &str, result: StoreResult) {
        let loading = matches!(
            result,
            StoreResult::ShelfRead { .. } | StoreResult::Denied(_)
        ) && self
            .loading
            .as_ref()
            .is_some_and(|(kind, _, _)| kind.name() == name);
        if loading {
            self.loaded(context, &result);
        } else {
            self.kept(context, &result);
        }
    }

    fn on_foreground(&mut self, context: &mut Context) {
        // Another application may have taken the room the picture was held in.
        self.shown = None;
        self.proceed(context);
    }

    fn on_resume(&mut self, context: &mut Context) {
        self.proceed(context);
    }
}

fn main() -> ExitCode {
    match kobo_sdk::run("oldnews", OldNews::new(reader_day)) {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("kobo-oldnews: {error}");
            ExitCode::FAILURE
        }
    }
}
