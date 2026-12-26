//! Picture Schedule shows a child what is now and what is next in pictures.
//!
//! The child's page is the first page and holds nothing else. Everything an
//! adult does is behind a hold on it, and every way back out of that ends on
//! the child's page again, including putting the reader down.

// Pictures are measured in fractions and drawn in whole pixels, and every
// number here is far inside what either can hold.
#![allow(
    clippy::cast_possible_truncation,
    clippy::cast_precision_loss,
    clippy::cast_sign_loss
)]

mod board;
mod canvas;
mod day;
mod lettering;
mod pages;
mod photos;
mod symbols;

use board::{Board, Card};
use day::{tidy_words, Activity, Art, Book, Pair, MOST_ACTIVITIES, MOST_PHOTOS};
use kobo_image::Picture;
use kobo_sdk::clock::{Clock, SystemClock};
use kobo_sdk::keyboard::{TextEntry, Typing};
use kobo_sdk::{
    action_id, ActionId, Context, KoboApp, PictureHandle, PictureLink, Screen, ScreenBuilder,
    StoreResult, TilePicture, TileShape,
};
use lettering::Lettering;
use pages::Question;
use photos::{Album, Inbox, News};
use std::process::ExitCode;

const SAVED: &str = "schedule.v1";
/// What could not be read is put here, so that a later version, or somebody
/// helping, still has it.
const SET_ASIDE: &str = "schedule.unread";
const BOARD: PictureHandle = PictureHandle(1);
/// The pictures of rows and tiles are numbered from here, by their place on
/// the screen, so that each page takes the last one's room.
const FIRST_SMALL: u32 = 10;
/// A panel answers a tap late, and a child who sees nothing happen taps
/// again. The second tap must not finish the next activity as well.
const SETTLE_MILLIS: u64 = 1_500;
/// The day turns at four in the morning, when nobody is half way through one.
const MORNING_MINUTES: i64 = 4 * 60;
const STORE_FAILED: &str = "The last change was not saved. The reader may be full.";

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Page {
    Child,
    Day,
    Activity(usize),
    Groups,
    Symbols(usize),
    Photos,
    Kept,
    KeptDay(usize),
    Naming,
    Renaming(usize),
    Options,
    Sources,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum State {
    Opening,
    /// The reader refused to hand over what was saved. Nothing is saved over
    /// it until it does.
    Unreadable,
    Ready,
}

struct App {
    clock: Box<dyn Clock>,
    state: State,
    book: Book,
    page: Page,
    /// The page of the list on screen, for whichever screen has one.
    turned: usize,
    /// Where an added picture goes: after this activity, or at the end.
    after: Option<usize>,
    /// Whether a tap on a photo removes it and does not add it.
    removing: bool,
    asking: Option<Question>,
    notice: Option<String>,
    unsaved: bool,
    entry: TextEntry,
    letters: Option<Lettering>,
    album: Album,
    inbox: Inbox,
    /// Saves the store has not answered for yet.
    saving: usize,
    /// A photo is on the shelf and the list naming it is being saved. The
    /// file it came from is let go only after that.
    arriving: bool,
    last_done: Option<u64>,
}

impl App {
    fn new(clock: Box<dyn Clock>) -> Self {
        Self {
            clock,
            state: State::Opening,
            book: Book::default(),
            page: Page::Child,
            turned: 0,
            after: None,
            removing: false,
            asking: None,
            notice: None,
            unsaved: false,
            entry: TextEntry::new(),
            letters: None,
            album: Album::default(),
            inbox: Inbox::default(),
            saving: 0,
            arriving: false,
            last_done: None,
        }
    }

    /// The date, in days, of a day that begins at four in the morning.
    fn today(&self) -> i64 {
        self.clock.now().map_or(0, |now| {
            let minutes = i64::try_from(now.unix_millis / 60_000).unwrap_or(0);
            (minutes + i64::from(now.utc_offset_minutes) - MORNING_MINUTES).div_euclid(24 * 60)
        })
    }

    fn save(&mut self, context: &mut Context) {
        self.saving += 1;
        context.store().save(SAVED, self.book.encode());
    }

    fn go(&mut self, page: Page) {
        self.page = page;
        self.turned = 0;
        self.asking = None;
        self.notice = None;
    }

    /// Back to the child's page, whatever an adult was in the middle of.
    fn lock(&mut self) {
        self.entry.close();
        self.after = None;
        self.removing = false;
        self.go(Page::Child);
    }

    /// Begins the day again on a new date. A reader with no clock to read
    /// answers the same date for ever, which moves nothing.
    fn turn_the_day(&mut self) -> bool {
        let today = self.today();
        self.book.options.each_morning && self.book.day.begin(today)
    }

    fn picture_of(&self, art: &Art) -> Option<Picture> {
        match art {
            Art::Symbol(index) => symbols::picture(*index),
            Art::Photo(id) => self.album.picture(id),
        }
    }

    fn show(&mut self, context: &mut Context) {
        let screen = match self.state {
            State::Opening => pages::opening(),
            State::Unreadable => pages::unreadable(),
            State::Ready => self.screen(context),
        };
        context.set_screen(screen);
    }

    fn screen(&mut self, context: &mut Context) -> Screen {
        match self.page {
            Page::Child if self.book.day.activities.is_empty() => pages::no_day(),
            Page::Child => self.child(context),
            Page::Day => self.day_screen(context),
            Page::Activity(index) => self.activity_screen(context, index),
            Page::Groups => self.groups_screen(context),
            Page::Symbols(group) => self.symbols_screen(context, group),
            Page::Photos => self.photos_screen(context),
            Page::Kept => self.kept_screen(context),
            Page::KeptDay(index) => match self.book.kept.get(index) {
                Some(kept) => pages::kept_day(kept, self.asking.as_ref()),
                None => pages::opening(),
            },
            Page::Naming => pages::naming(&self.entry),
            Page::Renaming(_) => pages::renaming(&self.entry),
            Page::Options => pages::options(self.book.options),
            Page::Sources => pages::sources(),
        }
    }

    /// The child's page, drawn whole.
    fn child(&mut self, context: &mut Context) -> Screen {
        let metrics = context.metrics();
        let size = (
            usize::try_from(metrics.width).unwrap_or(1).max(1),
            usize::try_from(metrics.height).unwrap_or(1).max(1),
        );
        if !self
            .letters
            .as_ref()
            .is_some_and(|letters| letters.is_for(size))
        {
            self.letters = Some(Lettering::new(size));
        }
        let options = self.book.options;
        let day = &self.book.day;
        let end = Activity::symbol(symbols::finished());
        let now = day.now().unwrap_or(&end);
        let next = (options.next && !day.is_finished()).then(|| day.next().unwrap_or(&end));
        let now_picture = self.picture_of(&now.art);
        let next_picture = next.and_then(|next| self.picture_of(&next.art));
        let board = Board {
            // "Finished" stands alone: it is neither first nor now.
            over: if day.is_finished() {
                ("", "")
            } else {
                options.pair.words()
            },
            now: Card {
                words: &now.words,
                picture: now_picture.as_ref(),
                change: now.change,
            },
            next: next.map(|next| Card {
                words: &next.words,
                picture: next_picture.as_ref(),
                change: next.change,
            }),
            done: (!day.is_finished()).then_some("Done"),
            reminder: options
                .reminder
                .then_some("Hold the picture to change the day."),
        };
        let has_control = board.done.is_some();
        let Some(letters) = &self.letters else {
            return pages::opening();
        };
        let page = board::draw(size, &board, letters);
        let (width, height) = (size.0 as u32, size.1 as u32);
        let screen = ScreenBuilder::new("schedule-now").top_bar("Picture Schedule");
        let Some(picture) = context.put_picture(BOARD, width, height, page) else {
            return screen
                .splash(
                    None,
                    "The page does not fit this screen",
                    "Picture Schedule draws one page the size of the panel, and this panel is larger than a page may be.",
                )
                .build();
        };
        let control = board::control(size);
        let links = if has_control {
            vec![PictureLink {
                action: action_id("done"),
                x: control.left as u32,
                y: control.top as u32,
                width: control.width() as u32,
                height: control.height() as u32,
            }]
        } else {
            Vec::new()
        };
        screen
            .full_bleed_picture(picture, 500)
            .picture_links(links)
            .hold("change-day")
            .build()
            .with_reading(true)
            .with_auto_hidden_top_bar(true)
    }

    /// Hands over small pictures for a page of rows or tiles, in order. Each
    /// is `size` across with the drawing in the middle of it.
    fn put_small(
        &self,
        context: &mut Context,
        arts: &[Option<Art>],
        size: i32,
    ) -> Vec<Option<TilePicture>> {
        let edge = usize::try_from(size).unwrap_or(1).max(16);
        let across = edge as u32;
        (FIRST_SMALL..)
            .zip(arts)
            .map(|(handle, art)| {
                let picture = self.picture_of(art.as_ref()?)?;
                let mut page = canvas::Page::new(edge, edge);
                page.place(&picture, page.whole().inside(edge as f32 * 0.06));
                context.put_picture(PictureHandle(handle), across, across, page.grey)
            })
            .collect()
    }

    /// The pictures at the head of rows, which are as tall as a finger.
    fn put_leads(&self, context: &mut Context, arts: &[Option<Art>]) -> Vec<Option<TilePicture>> {
        let size = context.metrics().touch_target_minimum();
        self.put_small(context, arts, size)
    }

    /// Something the owner should be told, before anything else on the page.
    fn news(&self) -> Option<String> {
        if self.unsaved {
            Some(STORE_FAILED.to_owned())
        } else {
            self.notice.clone()
        }
    }

    fn day_screen(&mut self, context: &mut Context) -> Screen {
        let news = self.news();
        let shown = pages::day_shown(context, &self.book, news.as_deref(), self.turned);
        self.turned = shown.page;
        let arts: Vec<Option<Art>> = shown
            .entries
            .iter()
            .map(|index| Some(self.book.day.activities.get(*index)?.art.clone()))
            .collect();
        let pictures = self.put_leads(context, &arts);
        pages::day(context, &self.book, news.as_deref(), &shown, &pictures)
    }

    fn activity_screen(&mut self, context: &mut Context, index: usize) -> Screen {
        let day = &self.book.day;
        let Some(activity) = day.activities.get(index).cloned() else {
            return pages::opening();
        };
        let place = (index, day.activities.len());
        let is_now = index == day.at;
        let size = context.metrics().tenth_mm(260);
        let picture = self
            .put_small(context, &[Some(activity.art.clone())], size)
            .pop()
            .flatten();
        pages::activity(&activity, place, is_now, picture)
    }

    fn groups_screen(&mut self, context: &mut Context) -> Screen {
        let photos = &self.book.photos;
        let shown = pages::groups_shown(context, photos.len(), self.turned);
        self.turned = shown.page;
        let arts: Vec<Option<Art>> = shown
            .entries
            .iter()
            .map(|index| match symbols::in_group(*index).first() {
                Some(first) if *index < symbols::groups().count() => Some(Art::Symbol(*first)),
                _ => photos.first().map(|photo| Art::Photo(photo.id.clone())),
            })
            .collect();
        let pictures = self.put_leads(context, &arts);
        pages::groups(self.book.photos.len(), &shown, &pictures)
    }

    /// The line over the pictures to choose from: what the last tap did, or
    /// what a tap does.
    fn adding_fact(&self) -> String {
        self.news().unwrap_or_else(|| {
            let after = self
                .after
                .and_then(|index| self.book.day.activities.get(index));
            match after {
                Some(activity) => format!("Tap a picture to add it after {}.", activity.words),
                None => "Tap a picture to add it to the end of the day.".to_owned(),
            }
        })
    }

    fn grid(
        &mut self,
        context: &mut Context,
        (title, fact): (&str, &str),
        all: &[(String, String, Art)],
        foot: (&str, &str),
    ) -> Screen {
        let words: Vec<String> = all.iter().map(|(_, words, _)| words.clone()).collect();
        let shown = pages::tiles_shown(context, &words, (title, fact), foot, self.turned);
        self.turned = shown.page;
        let on_page: Vec<&(String, String, Art)> = shown
            .entries
            .iter()
            .filter_map(|index| all.get(*index))
            .collect();
        let arts: Vec<Option<Art>> = on_page
            .iter()
            .map(|(_, _, art)| Some(art.clone()))
            .collect();
        let (size, _) = context.metrics().tile_body(TileShape::Square);
        let pictures = self.put_small(context, &arts, size);
        let tiles = on_page
            .into_iter()
            .zip(pictures)
            .map(|((name, words, _), picture)| (name.clone(), words.clone(), picture))
            .collect();
        pages::tiles((title, fact), tiles, &shown, foot, self.asking.as_ref())
    }

    fn symbols_screen(&mut self, context: &mut Context, group: usize) -> Screen {
        let title = symbols::groups().nth(group).unwrap_or_default();
        let fact = self.adding_fact();
        let all: Vec<(String, String, Art)> = symbols::in_group(group)
            .into_iter()
            .map(|index| {
                let symbol = symbols::get(index);
                (
                    format!("symbol-{}", symbol.key),
                    symbol.word.to_owned(),
                    Art::Symbol(index),
                )
            })
            .collect();
        self.grid(context, (title, &fact), &all, ("to-day", "See the day"))
    }

    fn photos_screen(&mut self, context: &mut Context) -> Screen {
        if self.book.photos.is_empty() {
            return pages::no_photos(self.news().as_deref());
        }
        let fact = if self.removing {
            "Tap a photo to remove it.".to_owned()
        } else {
            self.adding_fact()
        };
        let all: Vec<(String, String, Art)> = self
            .book
            .photos
            .iter()
            .map(|photo| {
                (
                    format!("photo-{}", photo.id),
                    photo.words.clone(),
                    Art::Photo(photo.id.clone()),
                )
            })
            .collect();
        let foot = if self.removing {
            ("stop-removing", "Stop removing")
        } else {
            ("start-removing", "Remove a photo")
        };
        self.grid(context, ("Your photos", &fact), &all, foot)
    }

    fn kept_screen(&mut self, context: &mut Context) -> Screen {
        let news = self.news();
        let shown = pages::kept_shown(context, &self.book.kept, news.as_deref(), self.turned);
        self.turned = shown.page;
        let arts: Vec<Option<Art>> = shown
            .entries
            .iter()
            .map(|index| {
                let kept = self.book.kept.get(*index)?;
                Some(kept.activities.first()?.art.clone())
            })
            .collect();
        let pictures = self.put_leads(context, &arts);
        pages::kept(context, &self.book, news.as_deref(), &shown, &pictures)
    }

    /// Adds a picture to the day and says where it went.
    fn add(&mut self, activity: Activity) -> bool {
        let words = activity.words.clone();
        let Some(place) = self.book.day.add(activity, self.after) else {
            self.notice = Some(format!(
                "The day is full at {MOST_ACTIVITIES} activities. Remove one to add another."
            ));
            return false;
        };
        // The next one follows it, so three added in a row stay in order.
        self.after = self.after.map(|_| place);
        self.notice = Some(format!("{words} is number {} in the day.", place + 1));
        true
    }

    /// The child's own control.
    fn done(&mut self) -> bool {
        let now = self.clock.now().map(|now| now.monotonic_millis).ok();
        if let (Some(last), Some(now)) = (self.last_done, now) {
            if now.saturating_sub(last) < SETTLE_MILLIS {
                return false;
            }
        }
        self.last_done = now;
        self.book.day.date = self.today();
        self.book.day.done()
    }

    /// Applies a tap. Answers whether something saved has changed, or `None`
    /// when the tap was not one of this page's.
    fn apply(&mut self, context: &mut Context, action: ActionId) -> Option<bool> {
        if action == ActionId::BACK {
            self.back();
            return Some(false);
        }
        if self.asking.is_some() {
            return self.answer(context, action);
        }
        if self.turn(action) {
            return Some(false);
        }
        match self.page {
            Page::Child => self.child_action(action),
            Page::Day => self.day_action(action),
            Page::Activity(index) => self.activity_action(action, index),
            Page::Groups | Page::Symbols(_) | Page::Photos => self.adding_action(action),
            Page::Kept => self.kept_action(action),
            Page::KeptDay(index) => self.kept_day_action(action, index),
            Page::Options => self.options_action(action),
            Page::Naming | Page::Renaming(_) | Page::Sources => None,
        }
    }

    /// One step out, which always ends at the child's page.
    fn back(&mut self) {
        if self.asking.take().is_some() {
            return;
        }
        let to = match self.page {
            Page::Child | Page::Day => {
                self.lock();
                return;
            }
            Page::Activity(_) | Page::Kept | Page::Options => Page::Day,
            Page::Groups => {
                self.after = None;
                Page::Day
            }
            Page::Symbols(_) | Page::Photos => {
                self.removing = false;
                Page::Groups
            }
            Page::KeptDay(_) | Page::Naming => Page::Kept,
            Page::Renaming(index) => Page::Activity(index),
            Page::Sources => Page::Options,
        };
        self.go(to);
    }

    fn turn(&mut self, action: ActionId) -> bool {
        if action == action_id("page-back") {
            self.turned = self.turned.saturating_sub(1);
        } else if action == action_id("page-on") {
            // The screen that is drawn next brings this back to its last page.
            self.turned += 1;
        } else {
            return false;
        }
        true
    }

    fn child_action(&mut self, action: ActionId) -> Option<bool> {
        if action == action_id("change-day") {
            // What is to be told stays, because this is where it is told.
            self.page = Page::Day;
            self.turned = 0;
            return Some(false);
        }
        (action == action_id("done") && self.done()).then_some(true)
    }

    fn day_action(&mut self, action: ActionId) -> Option<bool> {
        let is = |name: &str| action == action_id(name);
        for (name, page) in [
            ("add", Page::Groups),
            ("kept", Page::Kept),
            ("options", Page::Options),
        ] {
            if is(name) {
                self.go(page);
                return Some(false);
            }
        }
        if is("start-again") {
            self.book.day.at = 0;
            self.book.day.date = self.today();
            self.notice = None;
            return Some(true);
        }
        let index =
            (0..self.book.day.activities.len()).find(|index| is(&format!("activity-{index}")))?;
        self.go(Page::Activity(index));
        Some(false)
    }

    fn activity_action(&mut self, action: ActionId, index: usize) -> Option<bool> {
        let is = |name: &str| action == action_id(name);
        let day = &mut self.book.day;
        if is("make-now") {
            day.at = index;
            self.go(Page::Day);
        } else if is("earlier") {
            self.page = Page::Activity(day.move_earlier(index));
        } else if is("later") {
            self.page = Page::Activity(day.move_later(index));
        } else if is("is-change") {
            let activity = day.activities.get_mut(index)?;
            activity.change = !activity.change;
        } else if is("remove") {
            day.remove(index);
            self.go(Page::Day);
        } else if is("add-after") {
            self.go(Page::Groups);
            self.after = Some(index);
            return Some(false);
        } else if is("rename") {
            let words = day.activities.get(index)?.words.clone();
            self.go(Page::Renaming(index));
            self.entry.open_with(words);
            return Some(false);
        } else {
            return None;
        }
        Some(true)
    }

    /// The screens a picture is chosen on.
    fn adding_action(&mut self, action: ActionId) -> Option<bool> {
        let is = |name: &str| action == action_id(name);
        if is("to-day") {
            self.after = None;
            self.go(Page::Day);
            return Some(false);
        }
        if let Page::Symbols(group) = self.page {
            let index = symbols::in_group(group)
                .into_iter()
                .find(|index| is(&format!("symbol-{}", symbols::get(*index).key)))?;
            return Some(self.add(Activity::symbol(index)));
        }
        if self.page == Page::Groups {
            if is("photos") {
                self.go(Page::Photos);
            } else {
                let group =
                    (0..symbols::groups().count()).find(|index| is(&format!("group-{index}")))?;
                self.go(Page::Symbols(group));
            }
            return Some(false);
        }
        if is("start-removing") || is("stop-removing") {
            self.removing = !self.removing;
            self.notice = None;
            return Some(false);
        }
        let index = self
            .book
            .photos
            .iter()
            .position(|photo| is(&format!("photo-{}", photo.id)))?;
        let photo = self.book.photos[index].clone();
        if self.removing {
            self.asking = Some(Question::RemovePhoto {
                index,
                uses: self.book.uses(&photo.id),
            });
            return Some(false);
        }
        Some(self.add(Activity {
            art: Art::Photo(photo.id),
            words: photo.words,
            change: false,
        }))
    }

    fn kept_action(&mut self, action: ActionId) -> Option<bool> {
        if action == action_id("keep") && !self.book.day.activities.is_empty() {
            let name = self.book.day.name.clone();
            self.go(Page::Naming);
            self.entry.open_with(name);
            return Some(false);
        }
        let index = (0..self.book.kept.len())
            .find(|index| action == action_id(&format!("kept-{index}")))?;
        self.go(Page::KeptDay(index));
        Some(false)
    }

    fn kept_day_action(&mut self, action: ActionId, index: usize) -> Option<bool> {
        if action == action_id("remove-day") {
            self.asking = Some(Question::RemoveDay);
            return Some(false);
        }
        if action != action_id("use-day") {
            return None;
        }
        if self.book.day_is_unkept() {
            self.asking = Some(Question::UseDay);
            return Some(false);
        }
        self.use_day(index);
        Some(true)
    }

    fn use_day(&mut self, index: usize) {
        let today = self.today();
        self.book.take(index, today);
        self.go(Page::Day);
    }

    fn options_action(&mut self, action: ActionId) -> Option<bool> {
        let is = |name: &str| action == action_id(name);
        let options = &mut self.book.options;
        if is("sources") {
            self.go(Page::Sources);
            return Some(false);
        }
        if is("now-next") {
            options.pair = Pair::NowNext;
        } else if is("first-then") {
            options.pair = Pair::FirstThen;
        } else if is("show-next") {
            options.next = !options.next;
        } else if is("reminder") {
            options.reminder = !options.reminder;
        } else if is("each-morning") {
            options.each_morning = !options.each_morning;
        } else {
            return None;
        }
        Some(true)
    }

    /// The answer to what was asked before something is lost.
    fn answer(&mut self, context: &mut Context, action: ActionId) -> Option<bool> {
        let yes = action == action_id("yes");
        if !yes && action != action_id("no") {
            return None;
        }
        let question = self.asking.take()?;
        if !yes {
            return Some(false);
        }
        match (question, self.page) {
            (Question::UseDay, Page::KeptDay(index)) => self.use_day(index),
            (Question::RemoveDay, Page::KeptDay(index)) => {
                if index < self.book.kept.len() {
                    self.book.kept.remove(index);
                }
                self.go(Page::Kept);
            }
            (Question::RemovePhoto { index, .. }, _) => {
                let id = self.book.photos.get(index)?.id.clone();
                self.book.forget(&id);
                self.album.remove(context, &id);
                self.removing = !self.book.photos.is_empty();
            }
            _ => return Some(false),
        }
        Some(true)
    }

    /// What was typed for a name or for the words under a picture.
    fn typed(&mut self, text: &str) -> bool {
        let words = tidy_words(text);
        match self.page {
            Page::Renaming(index) => {
                let activity = self.book.day.activities.get_mut(index);
                let changed = match activity {
                    Some(activity) if !words.is_empty() => {
                        activity.words = words;
                        true
                    }
                    _ => false,
                };
                self.go(Page::Activity(index));
                changed
            }
            Page::Naming if words.is_empty() => {
                self.go(Page::Kept);
                false
            }
            Page::Naming => {
                let room = self.book.keep(&words);
                self.go(Page::Kept);
                if !room {
                    self.notice =
                        Some("There is no room for another day. Remove one first.".to_owned());
                }
                room
            }
            _ => false,
        }
    }

    fn loaded(&mut self, context: &mut Context, result: StoreResult) {
        match result {
            StoreResult::Loaded { value: None, .. } => self.book = Book::first(),
            StoreResult::Loaded {
                value: Some(bytes), ..
            } => {
                self.book = Book::decode(&bytes).unwrap_or_else(|| {
                    context.store().save(SET_ASIDE, bytes);
                    Book::first()
                });
            }
            StoreResult::Denied(_) => {
                self.state = State::Unreadable;
                return;
            }
            _ => return,
        }
        self.state = State::Ready;
        if self.turn_the_day() {
            self.save(context);
        }
        self.album.read_all(context, &self.book.photos);
        self.inbox.look(context, &self.book.photos);
    }

    /// Takes in what became of a file that was sent. Answers whether there
    /// is something new to look at.
    fn received(&mut self, context: &mut Context, news: News) -> bool {
        match news {
            News::Photo(photo, bytes) => {
                if self.book.photos.len() >= MOST_PHOTOS {
                    self.notice = Some(format!(
                        "{} was not added. There is room for {MOST_PHOTOS} photos.",
                        photo.words
                    ));
                    self.album.remove(context, &photo.id);
                    self.inbox.saved(context);
                } else {
                    self.album.add(photo.id.clone(), bytes);
                    self.book.photos.push(photo);
                    self.arriving = true;
                    self.save(context);
                }
            }
            News::Problem(why) => self.notice = Some(why),
        }
        // The child's page never changes for a photo that arrives.
        matches!(self.page, Page::Day | Page::Groups | Page::Photos)
    }

    /// Whether the page on screen has this photo on it.
    fn is_showing(&self, id: &str) -> bool {
        let day = &self.book.day;
        let shows = |activity: Option<&Activity>| {
            activity
                .is_some_and(|activity| matches!(&activity.art, Art::Photo(photo) if photo == id))
        };
        match self.page {
            Page::Child => shows(day.now()) || (self.book.options.next && shows(day.next())),
            Page::Activity(index) => shows(day.activities.get(index)),
            Page::Day => day.activities.iter().any(|activity| shows(Some(activity))),
            Page::Photos => true,
            _ => false,
        }
    }
}

impl KoboApp for App {
    fn on_start(&mut self, context: &mut Context) {
        context.store().load(SAVED);
        self.show(context);
    }

    fn on_foreground(&mut self, context: &mut Context) {
        if self.state == State::Ready {
            self.lock();
            if self.turn_the_day() {
                self.save(context);
            }
            self.inbox.look(context, &self.book.photos);
        }
        self.show(context);
    }

    fn on_load(&mut self, context: &mut Context, key: &str, result: StoreResult) {
        if key == SAVED && self.state != State::Ready {
            self.loaded(context, result);
            self.show(context);
        }
    }

    fn on_save(&mut self, context: &mut Context, key: &str, result: StoreResult) {
        if key != SAVED {
            return;
        }
        self.saving = self.saving.saturating_sub(1);
        let failed = matches!(result, StoreResult::Denied(_));
        if !failed && self.arriving && self.saving == 0 {
            self.arriving = false;
            self.inbox.saved(context);
        }
        if self.unsaved != failed {
            self.unsaved = failed;
            // Only the adult's pages have anywhere to say so.
            if matches!(self.page, Page::Day | Page::Kept) {
                self.show(context);
            }
        }
    }

    fn on_shelf(&mut self, context: &mut Context, name: &str, result: StoreResult) {
        if let Some(id) = self.album.on_shelf(context, name, &result) {
            if self.is_showing(&id) {
                self.show(context);
            }
            return;
        }
        if let Some(news) = self.inbox.on_shelf(context, name, &result) {
            if self.received(context, news) {
                self.show(context);
            }
        }
    }

    fn on_action(&mut self, context: &mut Context, action: ActionId) {
        match self.state {
            State::Opening => return,
            State::Unreadable => {
                if action == action_id("try-again") {
                    self.state = State::Opening;
                    context.store().load(SAVED);
                    self.show(context);
                }
                return;
            }
            State::Ready => {}
        }
        if let Some(typing) = self.entry.handle(action) {
            match typing {
                Typing::Submitted(text) => {
                    self.entry.close();
                    if self.typed(&text) {
                        self.save(context);
                    }
                }
                Typing::Cancelled => {
                    self.entry.close();
                    self.back();
                }
                _ => {}
            }
            self.show(context);
            return;
        }
        if action == ActionId::BACK {
            self.entry.close();
        }
        if let Some(changed) = self.apply(context, action) {
            if changed {
                self.save(context);
            }
            self.show(context);
        }
    }
}

fn main() -> ExitCode {
    let app = App::new(Box::new(SystemClock::reader()));
    match kobo_sdk::run("pictureschedule", app) {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("kobo-pictureschedule: {error}");
            ExitCode::FAILURE
        }
    }
}

#[cfg(test)]
mod tests;
