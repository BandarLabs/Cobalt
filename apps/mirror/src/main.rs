//! What is on the computer's screen, set for reading.
//!
//! The owner has something open on a computer: an article, a document, a
//! paper. This shows it on the reader as pages, in the reader's own type,
//! and changes when they change what they are looking at. With several things
//! on the screen at once it shows the desktop instead, and the thing to read
//! is chosen there or here.
//!
//! The computer decides what is worth showing and makes the pages. This app
//! asks for the newest one, holds the request open until there is one, and
//! otherwise behaves as a book does. What it adds is manners. A page is
//! turned here without the computer moving. A page that arrives while a menu
//! is open waits for the menu to close, or for it to have been left open. A
//! page can be held, so somebody can read this while they do something else
//! over there.

mod follow;
mod pairing;
#[cfg(test)]
mod tests;

use follow::{Follow, Place, Places, Trail};
use kobo_bookview::{BookView, Step};
use kobo_mirror_format::{Answer, Header, Kind, Section, Wish};
use kobo_read::{Memory, Outcome};
use kobo_sdk::{
    action_id, ActionId, BannerLevel, Context, DeviceRequest, DeviceResult, Glyph, KoboApp,
    PictureHandle, Screen, ScreenBuilder, StoreResult, Task, TaskError, TaskId, TaskOutcome,
    TextHit, TilePicture,
};
use kobo_ui::{BarAction, PictureLink};
use pairing::{Pairing, Said};
use std::process::ExitCode;
use std::time::{Duration, Instant};

const PAIRED: &str = kobo_mirror_format::PAIRED_KEY;
const HOSTS: &str = kobo_dial::HOSTS_KEY;
/// The type size and whether the bar stays, kept because they are the
/// reader's choice and not the page's: a different tab is not a reason for
/// the words to change size.
const READING: &str = "reading";
/// How lines end, kept for the same reason, and only once it was chosen: a
/// page has a way of its own until then.
const LINES: &str = "lines";

/// The picture of the desktop, numbered away from the plates a book hands
/// over.
const DESKTOP: PictureHandle = PictureHandle(9_001);

const HOLD: &str = "hold";
const RETRY: &str = "retry";
const PAIR: &str = "pair";

/// What opens a link, and what is said while it is opened.
const OPEN: &str = "Open on computer";
const OPENING: &str = "Opening on your computer.";
const SAVING: &str = "Saving to My Books.";
const NO_ANSWER: &str = "Your computer did not answer.";

/// How long one request is held open for the next page.
const WAIT_SECONDS: u32 = 25;

/// How long the panel stays on after the last thing that happened.
///
/// The person reading may not touch the reader for minutes at a time while
/// they work through a long page, and a reader that slept under them would
/// be one they had to keep waking. It is let go once they have plainly gone.
const AWAKE: Duration = Duration::from_secs(20 * 60);

/// The longest a new page waits for the pictures on it to be drawn. Most
/// take a tenth of a second or two. A page of large ones is better read
/// while they come.
const PICTURES: Duration = Duration::from_millis(500);

/// How long a menu nobody touches is taken to be in use. Somebody who opened
/// the contents here and then changed what is on the computer is at the
/// computer, and a reader that stayed on its list would seem to have stopped.
const MENU: Duration = Duration::from_secs(6);

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
enum View {
    #[default]
    Opening,
    Pairing,
    /// Paired, with nothing from the computer yet.
    Waiting,
    Book,
    /// The desktop, or something with no words to be found in it.
    Picture,
}

/// Why the computer is not answering, in terms of what to do about it.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Trouble {
    Offline,
    Away,
    Refused,
    Old,
}

impl Trouble {
    const fn of(error: TaskError) -> Self {
        match error {
            TaskError::Offline => Self::Offline,
            TaskError::Unauthorized => Self::Refused,
            // A helper from before Mirror answers, and has no such page.
            TaskError::NotFound => Self::Old,
            _ => Self::Away,
        }
    }

    const fn advice(self) -> &'static str {
        match self {
            Self::Offline => "This reader is not on Wi-Fi. Join a network in Cobalt Settings.",
            Self::Away => {
                "Your computer is not answering. Wake it, and check that Cobalt is running on it."
            }
            Self::Refused => "Your computer did not accept this reader. Pair again.",
            Self::Old => "Update Cobalt on your computer to use Mirror.",
        }
    }
}

#[derive(Default)]
struct App {
    view: View,
    code: String,
    hosts: kobo_dial::Hosts,
    hosts_record: Option<Vec<u8>>,
    book: BookView,
    pairing: Pairing,
    follow: Follow,
    places: Places,
    trail: Trail,
    /// How pages are read, with no place in one.
    reading: Memory,
    picture: Option<TilePicture>,
    /// Waking the reader resumes every app, including the ones behind it.
    background: bool,
    suspended: bool,
    /// The request held open for the next page.
    asking: Option<TaskId>,
    /// The pause before trying a computer that did not answer.
    pausing: Option<TaskId>,
    /// What was asked of the computer, on its way there.
    telling: Option<(TaskId, Wish)>,
    trouble: Option<Trouble>,
    /// Rounds in a row that found no computer.
    missed: u32,
    /// Since when a page has been waiting for its pictures to be drawn.
    drawing: Option<Instant>,
    /// When the reader was last touched.
    touched: Option<Instant>,
    /// The pause before a menu gives way to a page that is waiting.
    giving_way: Option<TaskId>,
}

impl App {
    fn show(&mut self, context: &mut Context) {
        self.drawing = None;
        let screen = self.screen();
        context.set_screen(screen);
    }

    fn screen(&self) -> Screen {
        let screen = match self.view {
            View::Opening => ScreenBuilder::new("mirror-opening")
                .top_bar("Mirror")
                .activity("Opening", None)
                .build(),
            View::Pairing => self.pairing.screen(),
            View::Waiting => self.waiting(),
            View::Book => self
                .book
                .screen(&self.follow.title())
                .map_or_else(|| self.waiting(), |screen| self.with_hold(screen)),
            View::Picture => self.desktop(),
        };
        let owns_back = screen.owns_back || !self.trail.is_empty();
        screen.with_own_back(owns_back)
    }

    fn waiting(&self) -> Screen {
        let screen = ScreenBuilder::new("mirror-waiting")
            .top_bar("Mirror")
            .top_bar_glyph(PAIR, "Pairing", Glyph::Settings);
        match self.trouble {
            Some(trouble @ Trouble::Refused) => screen
                .banner(BannerLevel::Attention, trouble.advice())
                .banner_action(PAIR, "Pair again")
                .build(),
            Some(trouble) => screen
                .banner(BannerLevel::Attention, trouble.advice())
                .banner_action(RETRY, "Try again")
                .build(),
            // With Mirror on over there, something is nearly always showing,
            // if only the desktop. This is mostly read by somebody who has
            // not turned it on yet.
            None => screen
                .splash(
                    Some(Glyph::Screens),
                    "Nothing to show yet",
                    "Turn on Mirror in Cobalt on your computer, then open something to read.",
                )
                .build(),
        }
    }

    /// The desktop with what can be read on it listed underneath, or one
    /// picture on the whole panel when there is nothing to choose. Some
    /// desktops let nobody have a picture of them, and are the list alone.
    fn desktop(&self) -> Screen {
        let sections = self.follow.sections();
        let Some(picture) = self.picture else {
            if sections.is_empty() {
                return self.waiting();
            }
            let screen = ScreenBuilder::new("mirror-desktop")
                .top_bar(self.follow.title())
                .top_bar_glyph(HOLD, self.hold_label(), self.hold_glyph());
            return screen.rows(rows(sections)).build();
        };
        if sections.is_empty() && self.follow.kind() == Some(Kind::Picture) {
            let screen = ScreenBuilder::new("mirror-picture")
                .full_bleed_picture(picture, 500)
                .top_bar(self.follow.title())
                .build()
                .with_reading(true)
                .with_auto_hidden_top_bar(true);
            return self.with_hold(screen);
        }
        let mut screen = ScreenBuilder::new("mirror-desktop")
            .top_bar(self.follow.title())
            .top_bar_glyph(HOLD, self.hold_label(), self.hold_glyph())
            .picture(picture, 90);
        if !sections.is_empty() {
            screen = screen
                .picture_links(links(sections, picture.source))
                .rows(rows(sections));
        }
        screen.build()
    }

    /// The page with a control that keeps it here, where the front light
    /// was. The light is one tap further away, in the panel the middle of
    /// the page opens.
    fn with_hold(&self, mut screen: Screen) -> Screen {
        let hold = BarAction {
            action: action_id(HOLD),
            label: self.hold_label().to_owned(),
            glyph: Some(self.hold_glyph()),
        };
        if let Some(bar) = &mut screen.top_bar {
            let light = action_id(kobo_read::action::LIGHT);
            match bar.actions.iter_mut().find(|held| held.action == light) {
                Some(place) => *place = hold,
                None => bar.actions.insert(0, hold),
            }
            bar.actions.truncate(kobo_ui::MAX_BAR_ACTIONS);
        }
        screen
    }

    const fn hold_label(&self) -> &'static str {
        if self.follow.holding() {
            "Follow the computer"
        } else {
            "Keep this page"
        }
    }

    const fn hold_glyph(&self) -> Glyph {
        if self.follow.holding() {
            Glyph::Play
        } else {
            Glyph::Pause
        }
    }

    fn ask(&mut self, context: &mut Context) {
        // Nor while another computer is being named: a page from this one
        // would take the place of what is being typed.
        if self.background
            || self.suspended
            || self.asking.is_some()
            || self.code.is_empty()
            || self.view == View::Pairing
        {
            return;
        }
        let (sequence, held) = (self.follow.sequence(), self.follow.held());
        self.asking = context.spawn(Task::Fetch {
            url: format!(
                "https://{}/mirror?token={}&seq={sequence}&page={held}&wait={WAIT_SECONDS}",
                self.hosts.current(),
                self.code
            ),
            offset: 0,
            max_bytes: u32::try_from(kobo_mirror_format::MOST_BYTES).unwrap_or(u32::MAX),
            credential: None,
            headers: Vec::new(),
        });
        if self.asking.is_none() {
            // No lane free. Asked again shortly rather than never.
            self.pause(context, 2);
        }
    }

    /// Asks, if nothing else is going to.
    ///
    /// Pages changed in a hurry leave work behind them, the laying out of one
    /// that has gone and of the one that took its place, and together they
    /// can take every place there is for work. The request finds none free
    /// then, and neither does the pause before trying again, so whichever
    /// piece of work ends next is what tries again.
    fn keep_asking(&mut self, context: &mut Context) {
        if self.asking.is_none() && self.pausing.is_none() {
            self.ask(context);
        }
    }

    fn pause(&mut self, context: &mut Context, seconds: u32) {
        if self.pausing.is_none() {
            self.pausing = context.spawn(Task::Sleep { seconds });
        }
    }

    /// Asks again from the start, dropping whatever was being waited on. For
    /// a reader that has just woken, whose connection was cut under it.
    fn ask_afresh(&mut self, context: &mut Context) {
        self.stop_asking(context);
        self.missed = 0;
        self.hosts.end_round();
        self.ask(context);
    }

    fn stop_asking(&mut self, context: &mut Context) {
        for task in [self.asking.take(), self.pausing.take()]
            .into_iter()
            .flatten()
        {
            context.cancel(task);
        }
    }

    fn answered(&mut self, context: &mut Context, bytes: &[u8]) {
        if let Some(record) = self.hosts.answered() {
            context.store().save(HOSTS, record);
        }
        self.missed = 0;
        let recovered = self.trouble.take().is_some();
        let Some((sequence, answer)) = kobo_mirror_format::answer(bytes) else {
            self.pause(context, 5);
            return;
        };
        self.follow.reached(sequence);
        // Nothing is offered that nobody is there to do.
        let heard = kobo_mirror_format::is_heard(bytes);
        self.book.offer_visits(heard.then_some(OPEN));
        self.book.offer_keep(heard);
        if let Some(word) = kobo_mirror_format::word(bytes) {
            self.say(context, &word);
        }
        let key = match &answer {
            Answer::Whole(header, _) | Answer::Moved(header) => header.key.as_str(),
            Answer::Same | Answer::Nothing => "",
        };
        if !key.is_empty() && self.trail.is_left(key) {
            self.ask(context);
            return;
        }
        match answer {
            Answer::Same => {
                if recovered && self.view == View::Waiting {
                    self.show(context);
                }
            }
            Answer::Nothing => self.nothing(context),
            Answer::Whole(header, body) => {
                self.follow.offer(header, body);
                self.settle(context);
            }
            Answer::Moved(header) => {
                self.follow.moved(header);
                self.settle(context);
            }
        }
        self.ask(context);
    }

    /// The computer has nothing to show. The page here is left alone: it may
    /// be half read, and the owner closing a window over there has not
    /// finished with it here.
    fn nothing(&mut self, context: &mut Context) {
        self.follow.emptied();
        if self.view != View::Book {
            self.view = View::Waiting;
            self.show(context);
        }
    }

    /// Shows whatever is waiting, if now is a good time to.
    ///
    /// Not while a menu, a definition or a search is in use over the page: the
    /// page under a word being typed must not be swapped for another.
    fn settle(&mut self, context: &mut Context) {
        if self.view == View::Book && self.busy() && !self.give_way(context) {
            return;
        }
        if let Some((header, body)) = self.follow.take() {
            self.trail.arrived(&header);
            self.put_up(context, header, &body);
        } else if let Some(words) = self.follow.take_place() {
            let metrics = context.metrics();
            let turned = self.book.reader_mut().and_then(|reader| {
                let here = reader.memory().at;
                reader.turn_to_words(&words, here, &metrics)
            });
            if turned == Some(true) {
                Self::stay_awake(context);
                self.show(context);
            }
        }
    }

    /// Puts a menu away for another page, once it has been left alone. Says
    /// whether it did.
    fn give_way(&mut self, context: &mut Context) -> bool {
        if !self.follow.is_elsewhere() {
            return false;
        }
        let alone = self.touched.map_or(MENU, |touched| touched.elapsed());
        if alone < MENU {
            if self.giving_way.is_none() {
                let left = (MENU - alone).as_secs() + 1;
                self.giving_way = context.spawn(Task::Sleep {
                    seconds: u32::try_from(left).unwrap_or(1),
                });
            }
            return false;
        }
        self.close_menu(context);
        true
    }

    fn busy(&self) -> bool {
        self.book
            .reader()
            .is_some_and(|reader| reader.chrome() != kobo_read::Chrome::Hidden)
    }

    fn put_up(&mut self, context: &mut Context, header: Header, body: &[u8]) {
        self.keep_place();
        let shown = match header.kind {
            Kind::Book => self.open_book(context, &header, body),
            Kind::Desktop | Kind::Picture => self.open_picture(context, body),
        };
        if shown {
            self.follow.showing(header);
            Self::stay_awake(context);
        }
        // The page being replaced stays up for the moment its pictures take.
        // Drawing the words first would flash the panel twice for one page.
        if self.view == View::Book && self.book.is_drawing() {
            self.drawing = Some(Instant::now());
        } else {
            self.show(context);
        }
    }

    /// Shows the page again after some of it has been made.
    fn made(&mut self, context: &mut Context, step: Step) {
        let show = match self.drawing {
            Some(since) => !self.book.is_drawing() || since.elapsed() > PICTURES,
            None => step == Step::Repaint,
        };
        if show {
            self.show(context);
        }
    }

    fn open_book(&mut self, context: &mut Context, header: &Header, body: &[u8]) -> bool {
        let kept = self.places.of(&header.key).cloned();
        let mut memory = self.reading.clone();
        // The numbers are right for the same page and close for one that has
        // been changed a little, so they stand unless the words are found.
        if let Some(kept) = &kept {
            memory.at = kept.block;
            memory.within = kept.within;
        }
        let found = kept.as_ref().is_some_and(|kept| kept.id == header.id);
        let Ok(document) = kobo_doc::read("page.epub", body) else {
            return false;
        };
        // The page in front first and the rest of it between taps. A long
        // one laid out whole keeps its reader waiting longer than an
        // application is given to answer in.
        self.book.open_incremental(context, document, memory);
        // A page read here before opens where it was left here. One that was
        // not opens where the owner is in it on the computer.
        let place = kept.unwrap_or_else(|| Place {
            words: header.place.clone(),
            ..Place::default()
        });
        if !found && !place.words.is_empty() {
            let metrics = context.metrics();
            if let Some(reader) = self.book.reader_mut() {
                let _ = reader.turn_to_words(&place.words, place.block, &metrics);
            }
        }
        self.drop_picture(context);
        self.view = View::Book;
        true
    }

    fn open_picture(&mut self, context: &mut Context, body: &[u8]) -> bool {
        let metrics = context.metrics();
        let colour = context.panel_shows_colour();
        let decoded = kobo_image::decode_for_panel(body, colour);
        // A single dot stands for a picture that was not to be had.
        if matches!(&decoded, Ok(picture) if (picture.width(), picture.height()) == (1, 1)) {
            self.drop_picture(context);
            self.view = View::Picture;
            return true;
        }
        let Ok(picture) = decoded.and_then(|picture| {
            picture.fit(metrics.width.unsigned_abs(), metrics.height.unsigned_abs())
        }) else {
            return false;
        };
        let (width, height) = (picture.width(), picture.height());
        let (grey, rgb) = picture.into_planes();
        let Some(tile) = context.put_picture_shown(DESKTOP, width, height, grey, rgb) else {
            return false;
        };
        self.picture = Some(tile);
        self.view = View::Picture;
        true
    }

    fn drop_picture(&mut self, context: &mut Context) {
        if self.picture.take().is_some() {
            context.drop_picture(DESKTOP);
        }
    }

    /// Notes where the reader is in the page about to be replaced.
    fn keep_place(&mut self) {
        if self.view != View::Book {
            return;
        }
        let place = self
            .book
            .reader()
            .filter(|reader| {
                // One opened in the middle has no pages before it at first.
                let is_in = reader.layout_pending() && reader.memory().at > 0;
                is_in || reader.page_number() > 1
            })
            .map(|reader| Place {
                id: self.follow.id().to_owned(),
                block: reader.memory().at,
                within: reader.memory().within,
                words: reader
                    .page()
                    .iter()
                    .map(|piece| piece.text.trim())
                    .find(|text| text.split_whitespace().count() >= 4)
                    .unwrap_or_default()
                    .to_owned(),
            });
        self.places.keep(self.follow.key(), place);
    }

    fn stay_awake(context: &mut Context) {
        context.device().keep_awake(AWAKE);
    }

    /// Stays on this page while the computer moves on, or goes back to
    /// following it.
    ///
    /// The control is in the menu, so the menu is always open here. Waiting
    /// for it to be left alone is right when a page comes unasked, but
    /// whoever presses this has asked for that page, and a reader that sat on
    /// the old one for another six seconds seemed not to have heard.
    fn toggle_hold(&mut self, context: &mut Context) {
        self.follow.toggle_hold();
        if self.follow.is_elsewhere() {
            self.close_menu(context);
        }
        self.settle(context);
        self.show(context);
    }

    fn choose(&mut self, context: &mut Context, index: usize) {
        let Some(section) = self.follow.sections().get(index) else {
            return;
        };
        let wish = Wish::Read {
            page: self.follow.newest().to_owned(),
            section: section.id.clone(),
        };
        self.tell(context, wish);
    }

    /// Has the computer open a link, and follows it there.
    fn visit(&mut self, context: &mut Context, address: String) {
        // Whoever goes somewhere from a page they were keeping has done with
        // keeping it.
        if self.follow.holding() {
            self.follow.toggle_hold();
        }
        let key = self.follow.key().to_owned();
        self.trail.follow();
        self.close_menu(context);
        self.say(context, OPENING);
        self.tell(context, Wish::Visit { key, address });
    }

    /// Puts the page among the owner's books. The computer sends it the way it
    /// sends anything, so it is there for Books and the stock reader alike.
    fn keep(&mut self, context: &mut Context) {
        let key = self.follow.key().to_owned();
        self.close_menu(context);
        self.say(context, SAVING);
        self.tell(context, Wish::Keep { key });
    }

    /// Goes back to the page a link was pressed in, here and on the computer.
    /// Says whether there was one.
    fn go_back(&mut self, context: &mut Context) -> bool {
        let Some(key) = self.trail.back() else {
            return false;
        };
        // Here at once, and not when the computer has got there.
        if let Some((header, body)) = self.follow.recall(&key) {
            self.follow.emptied();
            self.put_up(context, header, &body);
        }
        self.tell(context, Wish::Return { key });
        true
    }

    fn leave(&mut self, context: &mut Context) {
        if !self.go_back(context) {
            context.exit();
        }
    }

    fn close_menu(&mut self, context: &Context) {
        let metrics = context.metrics();
        if let Some(reader) = self.book.reader_mut() {
            reader.set_chrome(kobo_read::Chrome::Hidden, &metrics);
        }
    }

    /// Says something at the foot of the page.
    fn say(&mut self, context: &mut Context, word: &str) {
        if self.view != View::Book {
            return;
        }
        if let Some(reader) = self.book.reader_mut() {
            reader.say(word);
            Self::stay_awake(context);
            self.show(context);
        }
    }

    fn tell(&mut self, context: &mut Context, wish: Wish) {
        let task = context.spawn(Task::Post {
            url: format!(
                "https://{}/mirror/tap?token={}",
                self.hosts.current(),
                self.code
            ),
            body: wish.to_value().to_json(),
            content_type: "application/json".into(),
            credential: None,
            headers: Vec::new(),
            max_bytes: 4 * 1024,
        });
        match task {
            Some(task) => self.telling = Some((task, wish)),
            None => self.unheard(context, &wish),
        }
    }

    /// The computer did not take what it was asked.
    fn unheard(&mut self, context: &mut Context, wish: &Wish) {
        match wish {
            Wish::Visit { .. } => self.trail.stay(),
            Wish::Keep { .. } => {}
            // The desktop is still there to be pressed again, and the page
            // gone back to is up.
            Wish::Read { .. } | Wish::Return { .. } => return,
        }
        self.say(context, NO_ANSWER);
    }

    fn act_on_page(&mut self, context: &mut Context, outcome: Outcome) {
        match outcome {
            Outcome::Elsewhere => return,
            Outcome::Save => {
                let reading = self.book.memory().map(|memory| Memory {
                    scale: memory.scale,
                    full_page: memory.full_page,
                    ..Memory::default()
                });
                if let Some(reading) = reading.filter(|reading| *reading != self.reading) {
                    context.store().save(READING, reading.encode());
                    self.reading = reading;
                }
            }
            Outcome::Light(percent) => context.device().set_frontlight(percent),
            Outcome::Close => {
                self.leave(context);
                return;
            }
            Outcome::Repaint => {}
        }
        // The menu may have just closed over a page that was waiting for it.
        self.settle(context);
        Self::stay_awake(context);
        self.show(context);
    }

    fn paired(&mut self, context: &mut Context, record: Option<Vec<u8>>) {
        let read = record
            .and_then(|bytes| String::from_utf8(bytes).ok())
            .and_then(|text| {
                let (address, code) = text.trim().split_once('|')?;
                let (address, code) = (address.trim(), code.trim());
                (!address.is_empty() && !code.is_empty())
                    .then(|| (address.to_owned(), code.to_owned()))
            });
        let Some((address, code)) = read else {
            self.view = View::Pairing;
            self.show(context);
            return;
        };
        self.use_pairing(context, &address, code);
    }

    fn use_pairing(&mut self, context: &mut Context, address: &str, code: String) {
        self.hosts = kobo_dial::Hosts::paired(address, self.hosts_record.as_deref(), |host| {
            Some(host.trim().to_owned()).filter(|host| !host.is_empty())
        });
        self.code = code;
        self.view = View::Waiting;
        self.ask_afresh(context);
        self.show(context);
    }

    fn act_on_pairing(&mut self, context: &mut Context, action: ActionId) -> bool {
        match self.pairing.act(action) {
            Said::Nothing => return false,
            Said::Changed => {}
            Said::Left if self.code.is_empty() => context.exit(),
            Said::Left => {
                self.view = View::Waiting;
                self.ask(context);
            }
            Said::Paired { address, code } => {
                context.store().save(PAIRED, format!("{address}|{code}"));
                // What the last computer said is nothing about this one.
                self.trouble = None;
                self.use_pairing(context, &address, code);
                return true;
            }
        }
        self.show(context);
        true
    }

    fn failed(&mut self, context: &mut Context, error: TaskError) {
        if self.hosts.failed(error) {
            self.ask(context);
            return;
        }
        self.hosts.end_round();
        self.missed += 1;
        // One missed round is a radio waking up. Saying so at once would
        // flash a warning at everybody who opened the cover.
        let trouble = Trouble::of(error);
        if self.missed > 1 || trouble != Trouble::Away {
            let changed = self.trouble != Some(trouble);
            self.trouble = Some(trouble);
            if changed && self.view == View::Waiting {
                self.show(context);
            }
        }
        let seconds = [2, 5, 10, 20, 30];
        let place = usize::try_from(self.missed - 1)
            .unwrap_or(usize::MAX)
            .min(seconds.len() - 1);
        self.pause(context, seconds[place]);
    }
}

fn section_action(index: usize) -> String {
    format!("section-{index}")
}

/// The sections as a list to choose from.
fn rows(sections: &[Section]) -> impl Iterator<Item = (String, String, String, Glyph)> + '_ {
    sections.iter().enumerate().map(|(index, section)| {
        (
            section_action(index),
            section.title.clone(),
            section.source.clone(),
            Glyph::Reader,
        )
    })
}

/// The sections as places on the picture that can be touched.
fn links(sections: &[Section], source: (u32, u32)) -> Vec<PictureLink> {
    let scaled = |part: u32, whole: u32| part * whole / 10_000;
    sections
        .iter()
        .enumerate()
        .map(|(index, section)| {
            let [left, top, width, height] = section.area;
            PictureLink {
                action: action_id(&section_action(index)),
                x: scaled(left, source.0),
                y: scaled(top, source.1),
                width: scaled(width, source.0),
                height: scaled(height, source.1),
            }
        })
        .filter(|link| link.fits(source))
        .collect()
}

impl KoboApp for App {
    fn on_start(&mut self, context: &mut Context) {
        self.book = BookView::new().passing();
        // The hosts and the type size first, so both are in hand when the
        // pairing arrives and the first page is asked for.
        context.store().load(READING);
        context.store().load(LINES);
        context.store().load(HOSTS);
        context.store().load(PAIRED);
        self.show(context);
    }

    fn on_store(&mut self, context: &mut Context, result: StoreResult) {
        if let StoreResult::Loaded { key, value } = result {
            match key.as_str() {
                HOSTS => self.hosts_record = value,
                READING => {
                    self.reading = value.map_or_else(Memory::default, |kept| Memory::decode(&kept));
                }
                LINES => {
                    let kept = value
                        .and_then(|bytes| String::from_utf8(bytes).ok())
                        .and_then(|text| text.trim().parse().ok());
                    if let Some(kept) = kept {
                        self.book
                            .set_line_ends(kobo_read::LineEnds::from_wire(kept));
                    }
                }
                PAIRED => self.paired(context, value),
                _ => {}
            }
        }
    }

    fn on_action(&mut self, context: &mut Context, action: ActionId) {
        self.touched = Some(Instant::now());
        if action == action_id(HOLD) {
            self.toggle_hold(context);
            return;
        }
        if action == action_id(RETRY) {
            self.trouble = None;
            self.ask_afresh(context);
            self.show(context);
            return;
        }
        if self.view == View::Pairing && self.act_on_pairing(context, action) {
            return;
        }
        if action == action_id(PAIR) {
            self.stop_asking(context);
            self.pairing = Pairing::again(self.hosts.current());
            self.view = View::Pairing;
            self.show(context);
            return;
        }
        if self.view == View::Book {
            let reader = self.book.reader();
            let address = reader.and_then(|reader| reader.visit(action));
            if let Some(address) = address.map(str::to_owned) {
                self.visit(context, address);
                return;
            }
            if action == action_id(kobo_read::action::KEEP) {
                self.keep(context);
                return;
            }
            let before = self.book.line_ends();
            if let Some(outcome) = self.book.act(context, action) {
                let ends = self.book.line_ends();
                if ends != before {
                    self.book.set_line_ends(ends);
                    let mut store = context.store();
                    store.save(LINES, ends.wire_value().to_string());
                }
                self.act_on_page(context, outcome);
                return;
            }
        }
        let chosen = (0..self.follow.sections().len())
            .find(|index| action_id(&section_action(*index)) == action);
        if let Some(index) = chosen {
            self.choose(context, index);
            return;
        }
        if action == ActionId::BACK {
            self.leave(context);
        }
    }

    fn on_text_hold(&mut self, context: &mut Context, action: ActionId, hit: TextHit) {
        self.touched = Some(Instant::now());
        if let Some(outcome) = self.book.hold(context, action, hit) {
            self.act_on_page(context, outcome);
        }
    }

    fn on_page_turn(&mut self, context: &mut Context, forward: bool) {
        let name = if forward {
            kobo_read::action::FORWARD
        } else {
            kobo_read::action::BACK
        };
        self.on_action(context, action_id(name));
    }

    /// What the light was set to, and what a dictionary says about a word.
    fn on_device_result(
        &mut self,
        context: &mut Context,
        request: DeviceRequest,
        result: DeviceResult,
    ) {
        let lit = match result {
            DeviceResult::Frontlight { percent } => self.book.took_light(percent),
            _ => false,
        };
        if self.book.took_definition(&request, &result) || lit {
            self.show(context);
        }
    }

    fn on_task(&mut self, context: &mut Context, task: TaskId, outcome: TaskOutcome) {
        if self.asking == Some(task) {
            self.asking = None;
            match outcome {
                TaskOutcome::Completed(bytes) => self.answered(context, &bytes),
                TaskOutcome::Failed(error) => self.failed(context, error),
                TaskOutcome::Cancelled => {}
            }
            return;
        }
        if self.pausing == Some(task) {
            self.pausing = None;
            self.ask(context);
            return;
        }
        if let Some((_, wish)) = self.telling.take_if(|(telling, _)| *telling == task) {
            if matches!(outcome, TaskOutcome::Failed(_)) {
                self.unheard(context, &wish);
            }
        } else if self.giving_way == Some(task) {
            self.giving_way = None;
            self.settle(context);
        } else {
            let step = self.book.woke(context, task, &outcome);
            self.made(context, step);
            // The menu's own pause may have found no lane free for it.
            if self.follow.is_elsewhere() {
                self.settle(context);
            }
        }
        self.keep_asking(context);
    }

    fn on_background(&mut self, context: &mut Context) {
        self.background = true;
        self.stop_asking(context);
    }

    fn on_suspend(&mut self, context: &mut Context) {
        self.suspended = true;
        self.stop_asking(context);
    }

    fn on_resume(&mut self, context: &mut Context) {
        self.suspended = false;
        self.ask_afresh(context);
    }

    fn on_foreground(&mut self, context: &mut Context) {
        self.background = false;
        if self.code.is_empty() {
            // The computer may have paired this reader while the app sat on
            // the page that says to.
            context.store().load(HOSTS);
            context.store().load(PAIRED);
        } else if self.asking.is_none() {
            self.ask_afresh(context);
        }
    }

    fn on_exit(&mut self, context: &mut Context) {
        context.device().allow_sleep();
    }
}

fn main() -> ExitCode {
    match kobo_sdk::run("mirror", App::default()) {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("mirror: {error}");
            ExitCode::FAILURE
        }
    }
}
