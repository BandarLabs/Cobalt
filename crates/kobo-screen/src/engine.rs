//! Keeps the reader showing what is in front of the owner.
//!
//! Everything here happens on one thread: reading a long page takes a tenth
//! of a second or more, and nothing the owner is doing should wait for it.
//! Something new on the screen stops whatever was being read, so going
//! quickly through ten tabs reads the last of them.

use crate::glance::{self, Glance};
use crate::judge::{self, Reading};
use crate::lighten::{self, Greys};
use crate::pdf::Paper;
use crate::piece::{Piece, Rect};
use crate::policy::{self, Awaited, Standing, Target, Verdict, LEAST};
use crate::scene::{self, Scene};
use crate::stirring::Stirring;
use crate::styled;
use crate::writer::{self, Written};
use std::collections::{HashMap, HashSet, VecDeque};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender};
use std::sync::Arc;
use std::time::{Duration, Instant};

/// Seconds between looks at the windows.
const TICK: f64 = 0.4;

/// Pages shown lately that can be put straight back up.
const MOST_RECENT: usize = 12;

/// Pieces of a page read to tell whether it is one, for the desktop.
const GLIMPSE: usize = 2500;

/// How far below the top of a page its first words are looked for. A page's
/// own bar is often pinned there.
const LEDGE: f64 = 30.0;

const UNOPENED: &str = "Your computer could not open this link.";

/// How long a page asked for here is waited for.
const AWAITED: f64 = 20.0;

/// How long programs may go on changing places after a link is opened.
const SETTLING: f64 = 2.3;

/// Seconds that the page before may stay in a window after its name changed.
const LATE: f64 = 6.0;

/// A picture this wide is the width of the common reader's panel.
pub const DESKTOP_WIDTH: usize = 1072;

// MARK: What a computer is asked for

/// Something read out of a window.
#[derive(Clone, Debug)]
pub struct Found<M> {
    pub what: What,
    pub title: String,
    /// The page's address, for one that has one.
    pub address: String,
    /// What of it shows.
    pub view: Rect,
    /// Paragraphs of it, from its first to its last.
    pub marks: Vec<Mark<M>>,
    /// Whether more of it is still on its way.
    pub is_coming: bool,
}

/// Words on the screen, where they were when they were read, and what to ask
/// where they are now.
#[derive(Clone, Debug)]
pub struct Mark<M> {
    pub words: String,
    pub frame: Rect,
    pub place: M,
}

#[derive(Clone, Debug)]
pub enum What {
    /// A page, as a tree.
    Page(Piece),
    /// A document, as a tree.
    Document(Piece),
    /// The text of one.
    Words(Vec<styled::Run>),
    /// Everything in a window of a program that has neither.
    Whole(Piece),
    /// A document that was read from its file.
    Paper(Box<Paper>),
}

/// How a page was gone back to.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Way {
    /// It is open again in this window.
    Tab(Option<u64>),
    /// It had been closed, and is being opened again.
    Again,
    Gone,
}

/// A page that a link was pressed in.
#[derive(Clone, Debug, Default)]
pub struct Left {
    pub key: String,
    pub address: String,
    pub window: Option<Standing>,
    /// Whether it is the page that is open in its window, and not one that the
    /// reader kept after its tab was left.
    pub is_open: bool,
}

/// Told of the start of a page.
pub type Partway<'a, M> = &'a mut dyn FnMut(&Found<M>);

/// How much of a page is wanted, and who is told of its start.
pub struct Ask<'a, M> {
    pub most: usize,
    /// Where the owner clicked, when that was in this window.
    pub pressed: Option<(f64, f64)>,
    /// Whether what is on the screen has changed since.
    pub stop: &'a (dyn Fn() -> bool + Sync),
    /// Called with the start of a long page while the rest is being read.
    pub partway: Option<Partway<'a, M>>,
}

/// What a computer can be asked about what is on its screen.
pub trait Desk {
    /// Stands for some words on the screen, for asking where they are now.
    type Mark: Clone;

    /// The windows as they stand, without any of the programs named.
    fn scene(&mut self, never: &[String]) -> Scene;

    /// Whether anybody can see the screen. Behind a lock there is nothing on
    /// it to follow, and what was being read stays on the reader.
    fn is_locked(&mut self) -> bool;

    /// Seconds since anything was touched, where that can be known.
    fn idle(&mut self) -> Option<f64>;

    /// What the program a window is of is called by the people who use it.
    fn called(&mut self, window: &Standing) -> String;

    fn is_browser(&mut self, window: &Standing) -> bool;

    /// Whether a browser's window is private, or nothing while that cannot be
    /// told.
    fn is_private(&mut self, window: &Standing) -> Option<bool>;

    /// The name and the address of the page in front in a window, which is
    /// known long before what is in it.
    fn front(&mut self, window: &Standing) -> Option<(String, String, Rect)>;

    fn read(&mut self, window: &Standing, ask: Ask<Self::Mark>) -> Option<Found<Self::Mark>>;

    /// Where some words are now, with nothing for any that have gone.
    fn whereabouts(&mut self, marks: &[Self::Mark]) -> Vec<Option<Rect>>;

    /// A picture of a part of the screen in greys, with only the windows of
    /// `scene` on it, or nothing where one cannot be had.
    fn picture(&mut self, scene: &Scene, area: Rect, width: usize) -> Option<Greys>;

    /// Listens to a program for the things it announces.
    fn listen(&mut self, window: &Standing);

    /// Whether anybody is there to see what is read.
    fn attend(&mut self, is_watched: bool);

    /// Opens an address in the program a page is in, without bringing it
    /// forward, and remembers the page for going back. Says whether it could.
    fn visit(&mut self, address: &str, from: &Left) -> bool;

    fn go_back(&mut self, key: &str, windows: &[Standing]) -> Way;
}

// MARK: What it is told, and what it says

/// Something that happened, on the screen or on the reader.
#[derive(Clone, Debug, PartialEq)]
pub enum Event {
    /// Whether Mirror is open on the reader.
    Watching(bool),
    /// A section of the desktop was chosen on the reader.
    Chosen(String),
    /// A link was pressed there, in the page with this key.
    Visit {
        key: String,
        address: String,
    },
    Return {
        key: String,
    },
    Clicked(f64, f64),
    Scrolled,
    /// Another window came forward.
    CameForward,
    /// A window or a page took another name.
    Renamed,
    /// A page has all come.
    Loaded,
    /// Something in a page changed.
    Stirred,
    Hold(bool),
    Never(Vec<String>),
    Stop,
}

/// What the command that makes books is told.
#[derive(Clone, Debug, PartialEq)]
pub enum Say {
    Book {
        key: String,
        title: String,
        source: String,
        address: String,
        html: String,
        seen: Vec<String>,
        place: String,
        /// Where its pictures are, when they were made here.
        folder: Option<PathBuf>,
    },
    Desktop {
        picture: Option<Greys>,
        sections: Vec<Section>,
    },
    Place {
        key: String,
        words: String,
    },
    /// Something to say at the foot of the page on the reader.
    Word(&'static str),
    /// The page was being held, and a link in it was pressed.
    LetGo,
}

/// A window on the desktop there is something to read in.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Section {
    pub id: String,
    pub title: String,
    pub source: String,
    /// Where it is in the picture, in ten-thousandths of it: left, top, width
    /// and height.
    pub area: [u32; 4],
}

/// Counts what has been asked to be looked at, so that a look that is no
/// longer wanted ends wherever it had got to.
#[derive(Debug, Default)]
pub struct Turns {
    turn: AtomicU64,
    /// Looks in a row that were ended before they were done.
    cuts: AtomicUsize,
}

impl Turns {
    fn now(&self) -> u64 {
        self.turn.load(Ordering::SeqCst)
    }

    /// Ends the look in hand, on whatever thread it is heard that the screen
    /// has changed. The engine is busy with that look until it ends, so an
    /// event that asked it to stop would wait for the whole of it.
    pub fn cut_short(&self) {
        // A name that changes several times a second would otherwise never
        // let a look at a long page come to its end.
        if self.cuts.load(Ordering::SeqCst) < 3 {
            self.cuts.fetch_add(1, Ordering::SeqCst);
            self.turn.fetch_add(1, Ordering::SeqCst);
        }
    }
}

/// Has what happens on the screen told to the engine.
#[derive(Clone)]
pub struct Teller {
    pub events: Sender<Event>,
    pub turns: Arc<Turns>,
}

impl Teller {
    /// Something that makes what is being read out of date. Says whether
    /// there is still anybody to tell.
    #[must_use]
    pub fn cut(&self, event: Event) -> bool {
        self.turns.cut_short();
        self.events.send(event).is_ok()
    }
}

// MARK: The engine

/// A page read off the screen.
#[derive(Clone, Debug)]
struct Page<M> {
    /// The window it was in, and the program that has that.
    window: u64,
    program: u32,
    key: String,
    title: String,
    source: String,
    address: String,
    written: Written,
    reading: Reading,
    view: Rect,
    marks: Vec<Mark<M>>,
    /// Where the pictures of a document read from its file are.
    folder: Option<PathBuf>,
    /// The first words of the page of it that is in view.
    opening: Option<String>,
    /// The words that were at the top of the window when it was last shown,
    /// and none when it was at its start.
    place: Option<String>,
}

/// The page the reader has been given.
struct Shown<M> {
    window: u64,
    page: Page<M>,
    place: String,
    read: f64,
}

struct Desktop {
    gist: Vec<u8>,
    sections: Vec<Section>,
    taken: f64,
}

pub struct Engine<D: Desk> {
    desk: D,
    say: Box<dyn FnMut(Say)>,
    turns: Arc<Turns>,
    began: Instant,
    never: Vec<String>,
    is_watched: bool,
    is_held: bool,
    /// The window last clicked or switched to here.
    chosen: Option<u64>,
    /// One picked on the reader.
    picked: Option<u64>,
    pressed: Option<(f64, f64)>,
    /// The screen as it was last looked at, and that without its private
    /// windows.
    seen: Scene,
    scene: Scene,
    shown: Option<Shown<D::Mark>>,
    desktop: Option<Desktop>,
    verdicts: HashMap<(u64, String), Verdict>,
    private: HashMap<u64, bool>,
    recent: VecDeque<Page<D::Mark>>,
    /// Pages that could be taken either way, whose words were clicked. They
    /// stay open for reading: a click on a picture in one is no wish to be
    /// done with it.
    opened: HashSet<String>,
    stirring: Stirring,
    /// A link that was pressed on the reader and has not been seen to open,
    /// and when it was pressed.
    awaited: Option<(Awaited, f64)>,
    /// When programs will have done changing places over it.
    settled: f64,
    /// A page that is about to be another, and until when that may take.
    leaving: Option<(String, f64)>,
    /// When a page that has only just opened is to be read again.
    again: Vec<f64>,
    /// How long the last whole reading of a page took.
    took: f64,
    /// When the window in front was last heard to have another name.
    renamed: Option<f64>,
    ticks: u64,
    /// When to look next, and when to ask where in the page the owner is.
    look_at: Option<f64>,
    place_at: Option<f64>,
}

impl<D: Desk> Engine<D> {
    pub fn new(desk: D, turns: Arc<Turns>, say: impl FnMut(Say) + 'static) -> Self {
        Self {
            desk,
            say: Box::new(say),
            turns,
            began: Instant::now(),
            never: Vec::new(),
            is_watched: false,
            is_held: false,
            chosen: None,
            picked: None,
            pressed: None,
            seen: Scene::default(),
            scene: Scene::default(),
            shown: None,
            desktop: None,
            verdicts: HashMap::new(),
            private: HashMap::new(),
            recent: VecDeque::new(),
            opened: HashSet::new(),
            stirring: Stirring::default(),
            awaited: None,
            settled: 0.0,
            leaving: None,
            again: Vec::new(),
            took: 0.0,
            renamed: None,
            ticks: 0,
            look_at: None,
            place_at: None,
        }
    }

    /// Follows the screen until told to stop or until nobody can tell it
    /// anything any more.
    pub fn run(&mut self, events: &Receiver<Event>) {
        let mut tick = self.now();
        loop {
            // With nobody at the reader there is nothing to do until there is.
            let tick_at = self.is_watched.then_some(tick);
            let due = [tick_at, self.look_at, self.place_at]
                .into_iter()
                .flatten()
                .fold(self.now() + 3600.0, f64::min);
            let wait = Duration::from_secs_f64((due - self.now()).max(0.0));
            match events.recv_timeout(wait) {
                Ok(Event::Stop) | Err(RecvTimeoutError::Disconnected) => return,
                Ok(event) => {
                    self.hear(event);
                    // Everything that has happened is heard before anything
                    // is done about any of it.
                    continue;
                }
                Err(RecvTimeoutError::Timeout) => {}
            }
            let now = self.now();
            if self.look_at.is_some_and(|at| at <= now) {
                self.look_at = None;
                self.look();
            } else if self.place_at.is_some_and(|at| at <= now) {
                self.place_at = None;
                self.settle_place();
            } else if tick <= now {
                self.tick();
                tick = self.now() + TICK;
            }
        }
    }

    /// Seconds since this began.
    fn now(&self) -> f64 {
        self.began.elapsed().as_secs_f64()
    }

    fn is_following(&self) -> bool {
        self.is_watched && !self.is_held
    }

    fn look_after(&mut self, seconds: f64) {
        if self.is_following() {
            self.look_at = Some(self.now() + seconds);
        }
    }

    // MARK: Noticing

    fn hear(&mut self, event: Event) {
        match event {
            Event::Watching(is_watched) => {
                self.is_watched = is_watched;
                self.desk.attend(is_watched);
                if is_watched {
                    self.shown = None;
                    self.desktop = None;
                    self.look_after(0.0);
                }
            }
            Event::Chosen(section) => {
                if let Some(id) = section
                    .strip_prefix("window-")
                    .and_then(|id| id.parse().ok())
                {
                    self.picked = Some(id);
                    self.look_after(0.0);
                }
            }
            Event::Visit { key, address } => self.visit(&key, &address),
            Event::Return { key } => self.go_back(&key),
            Event::Clicked(x, y) => self.clicked(x, y),
            Event::Scrolled => self.place_after(0.35),
            Event::CameForward => self.came_forward(),
            Event::Renamed => {
                self.renamed = Some(self.now());
                self.look_after(0.0);
            }
            Event::Loaded => {
                self.renamed = None;
                self.look_after(0.0);
            }
            Event::Stirred => {
                let now = self.now();
                self.stirring.heard(now);
            }
            Event::Hold(is_held) => {
                self.is_held = is_held;
                self.look_after(0.0);
            }
            Event::Never(programs) => {
                if self.never != programs {
                    self.never = programs;
                    self.recent.clear();
                    self.look_after(0.0);
                }
            }
            Event::Stop => {}
        }
    }

    fn clicked(&mut self, x: f64, y: f64) {
        if !self.is_watched {
            return;
        }
        // Something never shown, or the desktop's own bar, chooses nothing.
        let scene = self.desk.scene(&self.never);
        let Some(window) = scene.window_at(x, y) else {
            return;
        };
        self.awaited = None;
        self.settled = 0.0;
        self.picked = None;
        self.pressed = Some((x, y));
        self.chosen = Some(window);
        // A click on a link shows nothing yet, and one on a window behind
        // brings it forward a moment later.
        self.look_after(0.12);
    }

    /// Another program came forward, by whatever way that was done. That is
    /// choosing it, as much as a click is.
    fn came_forward(&mut self) {
        if !self.is_watched {
            return;
        }
        let scene = self.desk.scene(&self.never);
        if scene.order.first().is_none_or(|front| front.id.is_none()) {
            return;
        }
        // Programs change places by themselves while a link is opened.
        if self.awaited.is_some() || self.now() < self.settled {
            self.look_after(0.05);
            return;
        }
        self.picked = None;
        let front = scene.windows.first().map(|window| window.id);
        if self.chosen != front {
            self.chosen = front;
            self.pressed = None;
        }
        self.look_after(0.05);
    }

    fn tick(&mut self) {
        self.ticks += 1;
        if !self.is_following() || self.desk.is_locked() {
            return;
        }
        if self.desk.scene(&self.never) != self.seen {
            self.look_after(0.0);
            return;
        }
        let now = self.now();
        let is_again = self.again.last().is_some_and(|at| *at <= now);
        if is_again {
            self.again.pop();
        }
        if self.is_late() || is_again {
            self.look_after(0.0);
            return;
        }
        // Where nobody can say when anything was last touched, somebody may
        // always just have.
        let idle = self.desk.idle();
        if let Some(shown) = &self.shown {
            let since = now - shown.read;
            let is_in_use = idle.is_none_or(|idle| idle < 2.0);
            if is_in_use {
                // A page can change without its name changing: a note being
                // written, a message opened beside the list of them. Reading a
                // long one again takes the browser a second or two, so that is
                // done less often the longer it took.
                let is_still = idle.is_none_or(|idle| idle > 0.7);
                let is_due = since > (self.took * 15.0).max(2.5);
                // Keys scroll as well as a wheel does, and nothing says so.
                if self.ticks % 3 == 0 {
                    self.place_after(0.0);
                }
                if idle.is_some() && is_due && is_still && !self.stirring.is_unread() {
                    self.look_after(0.0);
                }
            }
            let read = self.shown.as_ref().map_or(0.0, |shown| shown.read);
            if self.stirring.is_time(now, read, self.took * 15.0) {
                self.look_after(0.0);
            }
        }
        if let Some(desktop) = &self.desktop {
            // Sooner while a window that has only just opened may yet turn out
            // to have something in it.
            let is_asking = self.verdicts.values().any(|verdict| verdict.is_open(now));
            if now - desktop.taken > if is_asking { 0.8 } else { 4.0 } {
                self.look_after(0.0);
            }
        }
    }

    // MARK: Looking

    fn look(&mut self) {
        let mine = self.turns.now();
        if !self.is_following() || self.desk.is_locked() {
            return;
        }
        let front = |scene: &Scene| {
            let window = scene.windows.first();
            window.map(|window| (window.id, window.title.clone()))
        };
        let before = front(&self.seen);
        self.seen = self.desk.scene(&self.never);
        if let (Some(before), Some(now)) = (before, front(&self.seen)) {
            if self.leaving.is_none() && before.0 == now.0 && before.1 != now.1 {
                self.expect_another(LATE);
            }
        }
        let kept = self.kept(mine);
        self.scene = self.seen.without(&kept);
        if self.is_over(mine) {
            return self.look_after(0.0);
        }
        self.find_awaited();
        let windows = self.scene.windows.clone();
        let mut pages: HashMap<u64, Page<D::Mark>> = HashMap::new();
        let target = policy::target(&windows, self.chosen, self.picked, |window| {
            let page = self.read(window, mine);
            let reading = page.as_ref().map_or(Reading::No, |page| page.reading);
            if let Some(page) = page {
                pages.insert(window.id, page);
            }
            reading
        });
        if self.is_over(mine) {
            return self.look_after(0.0);
        }
        self.turns.cuts.store(0, Ordering::SeqCst);
        match target {
            Target::Nothing => {}
            Target::Desktop => self.show_desktop(mine),
            Target::Window(id) => {
                let Some(window) = windows.iter().find(|window| window.id == id) else {
                    return;
                };
                if let Some(page) = pages.remove(&id).or_else(|| self.read(window, mine)) {
                    self.show(page, window, true);
                }
            }
        }
    }

    fn is_over(&self, mine: u64) -> bool {
        self.turns.now() != mine
    }

    /// Goes on with a page asked for on the reader when it has opened.
    fn find_awaited(&mut self) {
        let Some((link, since)) = &self.awaited else {
            return;
        };
        let browsers: HashSet<u64> = self
            .scene
            .windows
            .iter()
            .filter(|window| self.desk.is_browser(window))
            .map(|window| window.id)
            .collect();
        let opened = link.opened(&self.scene.windows, |window| browsers.contains(&window.id));
        if opened.is_some() {
            self.picked = opened;
        }
        if opened.is_some() || self.now() - since > AWAITED {
            self.awaited = None;
        }
    }

    /// The browser windows on the screen that are private, or cannot yet be
    /// said not to be.
    ///
    /// The window in front is waited for. Any other is left out for now and
    /// asked about at the next look.
    fn kept(&mut self, mine: u64) -> HashSet<u64> {
        let front = self
            .seen
            .windows
            .iter()
            .find(|window| window.share >= LEAST)
            .map(|window| window.id);
        let mut kept = HashSet::new();
        for window in self.seen.windows.clone() {
            // A window's own name says it as well, and is there at once.
            if scene::is_private(&window.title) {
                kept.insert(window.id);
                continue;
            }
            if window.share <= 0.0 || !self.desk.is_browser(&window) {
                continue;
            }
            let began = self.now();
            while !self.private.contains_key(&window.id) {
                if let Some(is_private) = self.desk.is_private(&window) {
                    self.private.insert(window.id, is_private);
                } else if Some(window.id) == front
                    && !self.is_over(mine)
                    && self.now() - began < 3.0
                {
                    std::thread::sleep(Duration::from_millis(90));
                } else {
                    break;
                }
            }
            if self.private.get(&window.id) != Some(&false) {
                kept.insert(window.id);
            }
        }
        kept
    }

    // MARK: Reading a window

    /// Reads a window, or nothing when it has nothing to read or something
    /// newer is on the screen.
    fn read(&mut self, window: &Standing, mine: u64) -> Option<Page<D::Mark>> {
        if scene::is_worked_in(&window.app) {
            return None;
        }
        self.wait_for_page(window, mine);
        self.recall(window);
        let began = self.now();
        // A browser asked for its tree for the first time takes a moment to
        // make one, and a page still arriving has nothing in it yet.
        loop {
            let from = self.now();
            let found = self.read_once(window, usize::MAX, mine);
            if let Some(page) = found {
                self.took = self.now() - from;
                return Some(page);
            }
            if self.is_over(mine) || self.now() - began > 4.0 {
                return None;
            }
            std::thread::sleep(Duration::from_millis(90));
        }
    }

    fn read_once(&mut self, window: &Standing, most: usize, mine: u64) -> Option<Page<D::Mark>> {
        let turns = Arc::clone(&self.turns);
        let stop = move || turns.now() != mine;
        let pressed = self.pressed.filter(|_| self.chosen == Some(window.id));
        let began = self.now();
        // The start of a long page goes up while the rest of it is read.
        let up = self.shown.as_ref().map(|shown| shown.page.key.clone());
        let say = &mut self.say;
        let mut early = None;
        let mut partway = |found: &Found<D::Mark>| {
            if let Some(page) = start(found, window, up.as_deref()) {
                let place = page.top().unwrap_or_default();
                say(page.book(&place));
                early = Some(Shown {
                    window: window.id,
                    page,
                    place,
                    read: began,
                });
            }
        };
        let is_whole = most == usize::MAX;
        let found = self.desk.read(
            window,
            Ask {
                most,
                pressed,
                stop: &stop,
                partway: is_whole.then_some(&mut partway),
            },
        );
        if let Some(early) = early {
            // What it is does not change with what is found under it.
            self.opened.insert(early.page.key.clone());
            self.stirring.forget();
            self.desktop = None;
            self.shown = Some(early);
            self.read_again();
        }
        self.page(found?, window)
    }

    /// Makes a page of what was found in a window.
    fn page(&mut self, found: Found<D::Mark>, window: &Standing) -> Option<Page<D::Mark>> {
        let title = if found.title.is_empty() {
            window.title.clone()
        } else {
            found.title
        };
        let is_web = found.address.starts_with("http");
        let mut key = key(&found.address, &format!("{} {title}", window.app));
        let mut title = name(&title).to_owned();
        let (mut folder, mut opening) = (None, None);
        let (written, reading) = match found.what {
            What::Page(tree) | What::Whole(tree) => {
                let tree = tree.cleared();
                let written = writer::write(&tree, found.view);
                let reading = self.judged(&written, &tree, found.view, &key, &found.address);
                // Between one page and the next there is a page with little or
                // nothing in it. Going by that would put the desktop up for a
                // moment on the way from one article to another.
                if reading != Reading::Yes && found.is_coming || written.letters == 0 {
                    return None;
                }
                (written, reading)
            }
            What::Document(tree) => {
                let written = writer::write(&tree, found.view);
                let reading = judge::document(written.letters);
                (written, reading)
            }
            What::Words(runs) => {
                let written = styled::page(&runs);
                let reading = judge::document(written.letters);
                (written, reading)
            }
            What::Paper(paper) => {
                if !is_web {
                    key = format!("file://{}", paper.file.display());
                }
                title = paper.title;
                (folder, opening) = (Some(paper.folder), paper.opening);
                (paper.written, Reading::Yes)
            }
        };
        Some(Page {
            window: window.id,
            program: window.program,
            key,
            title,
            source: site(&found.address).map_or_else(|| self.desk.called(window), str::to_owned),
            address: if is_web { found.address } else { String::new() },
            folder,
            opening,
            written,
            reading,
            view: found.view,
            marks: found.marks,
            place: None,
        })
    }

    fn judged(
        &mut self,
        written: &Written,
        tree: &Piece,
        view: Rect,
        key: &str,
        address: &str,
    ) -> Reading {
        let shows = Glance::of(tree, view);
        let reading = judge::read(written, Some(&shows), judge::is_front(address));
        if reading != Reading::Unsure {
            return reading;
        }
        if let Some((x, y)) = self.pressed {
            if view.holds(x, y) && glance::is_text(x, y, tree) {
                self.opened.insert(key.to_owned());
            }
        }
        if self.opened.contains(key) {
            Reading::Yes
        } else {
            Reading::Unsure
        }
    }

    /// Waits while a browser that has just changed its name still has the
    /// page before in its tree, which it may for a moment after a tab is
    /// changed. A name can change with the page staying, so not for long.
    fn wait_for_page(&mut self, window: &Standing, mine: u64) {
        let (Some(renamed), Some(shown)) = (self.renamed.take(), &self.shown) else {
            return;
        };
        let known = shown.page.key.clone();
        while self.now() - renamed < 0.05 && !self.is_over(mine) {
            match self.desk.front(window) {
                Some((_, address, _)) if key(&address, "") == known => {
                    std::thread::sleep(Duration::from_millis(4));
                }
                _ => return,
            }
        }
    }

    /// Puts a page back up that was up before, while it is being read again.
    ///
    /// Going back to a tab is the most common way to come to a page, and it
    /// nearly always says what it said. Reading it again takes a fifth of a
    /// second, and knowing it by its address and its name takes none. When it
    /// turns out to have changed, what it says now follows.
    fn recall(&mut self, window: &Standing) {
        if self.recent.is_empty() {
            return;
        }
        let Some((title, address, view)) = self.desk.front(window) else {
            return;
        };
        let key = key(&address, "");
        let is_up = self
            .shown
            .as_ref()
            .is_some_and(|shown| shown.page.key == key);
        if key.is_empty() || is_up {
            return;
        }
        let known = self.recent.iter().rev().find(|page| page.key == key);
        let is_here = |page: &&Page<D::Mark>| {
            let mut folder = page.folder.iter();
            (page.title == name(&title) || page.folder.is_some())
                && folder.all(|folder| folder.is_dir())
        };
        if let Some(page) = known.filter(is_here) {
            let mut page = page.clone();
            page.view = view;
            self.show(page, window, true);
        }
    }

    // MARK: Showing

    fn show(&mut self, page: Page<D::Mark>, window: &Standing, is_whole: bool) {
        self.desk.listen(window);
        self.desktop = None;
        let now = self.now();
        let before = self.recent.iter().rposition(|kept| kept.key == page.key);
        let remembered = before.and_then(|at| self.recent[at].place.clone());
        if is_whole && !page.address.is_empty() {
            if let Some(at) = before {
                self.recent.remove(at);
            }
            let mut kept = page.clone();
            kept.place = kept.place.or_else(|| remembered.clone());
            self.recent.push_back(kept);
            if self.recent.len() > MOST_RECENT {
                self.recent.pop_front();
            }
        }
        if let Some(shown) = &mut self.shown {
            if shown.page.key == page.key && page.written.says_what_is_in(&shown.page.written) {
                shown.read = now;
                shown.window = window.id;
                shown.page.view = page.view;
                shown.page.marks = page.marks;
                shown.page.opening = page.opening;
                self.place_after(0.0);
                return;
            }
            if shown.page.key != page.key {
                self.stirring.forget();
            }
        }
        let place = page
            .place
            .clone()
            .or_else(|| page.opening.clone())
            .or_else(|| page.top())
            .unwrap_or_default();
        if let Some(kept) = self.recent.iter_mut().rfind(|kept| kept.key == page.key) {
            kept.place = Some(place.clone());
        }
        (self.say)(page.book(&place));
        let shown = self.shown.as_ref();
        if shown.is_none_or(|shown| shown.page.key != page.key) {
            self.read_again();
        }
        self.shown = Some(Shown {
            window: window.id,
            page,
            place,
            read: now,
        });
    }

    fn place_after(&mut self, seconds: f64) {
        if self.shown.is_some() && self.is_following() {
            self.place_at = Some(self.now() + seconds);
        }
    }

    /// Says where in the page the owner is, once they have stopped moving.
    fn settle_place(&mut self) {
        let Some(shown) = self.shown.take() else {
            return;
        };
        let found = self.ask_top(&shown.page);
        // Some word processors know only the paragraphs that are on the
        // screen, and by now others are.
        let is_part = shown.page.folder.is_some() && !shown.page.marks.is_empty();
        if found.is_none() && is_part && self.now() - shown.read > 0.3 {
            self.look_after(0.0);
        }
        let shown = self.shown.insert(shown);
        let Some(place) = found.filter(|place| *place != shown.place) else {
            return;
        };
        shown.place.clone_from(&place);
        let key = shown.page.key.clone();
        // The top of a page has no words of its own to be found by, so its
        // first paragraph stands for it.
        let words = if place.is_empty() {
            let first = shown.page.written.paragraphs.first();
            first.cloned().unwrap_or_default()
        } else {
            place.clone()
        };
        if let Some(kept) = self.recent.iter_mut().rfind(|kept| kept.key == key) {
            kept.place = Some(place);
        }
        (self.say)(Say::Place { key, words });
    }

    /// Asks where a page's paragraphs are now, and so which of them is at the
    /// top.
    fn ask_top(&mut self, page: &Page<D::Mark>) -> Option<String> {
        const STRIDE: usize = 24;
        // A document says which page it is at, and not where its words are.
        if page.folder.is_some() && page.marks.is_empty() {
            return page.opening.clone();
        }
        let places = |marks: &[Mark<D::Mark>], step: usize| -> Vec<D::Mark> {
            let few = marks.iter().step_by(step);
            few.map(|mark| mark.place.clone()).collect()
        };
        // They come one under another, nearly always, so of a long page only a
        // few have to be asked about to know which others are worth asking.
        let few = self.desk.whereabouts(&places(&page.marks, STRIDE));
        let above = few
            .iter()
            .rposition(|frame| {
                frame.is_some_and(|frame| frame.height > 0.0 && frame.y < page.view.y + LEDGE)
            })
            .unwrap_or(0);
        let from = above.saturating_sub(1) * STRIDE;
        let to = ((above + 2) * STRIDE).min(page.marks.len());
        let near = page.marks.get(from..to)?;
        let frames = self.desk.whereabouts(&places(near, 1));
        let found = near
            .iter()
            .zip(frames)
            .filter_map(|(mark, frame)| Some((mark.words.as_str(), frame?)));
        words_at_top(found, page.view, &page.written.paragraphs)
    }

    // MARK: Links

    /// Opens a link that was pressed on the reader.
    fn visit(&mut self, key: &str, address: &str) {
        let is_openable = address
            .split_once("://")
            .is_some_and(|(scheme, rest)| matches!(scheme, "http" | "https") && !rest.is_empty());
        let shown = self.shown.as_ref();
        let is_open = shown.is_some_and(|shown| shown.page.key == key);
        let page = shown
            .map(|shown| &shown.page)
            .filter(|_| is_open)
            .or_else(|| self.recent.iter().rev().find(|page| page.key == key));
        let Some(page) = page.filter(|_| is_openable) else {
            return (self.say)(Say::Word(UNOPENED));
        };
        let windows = self.desk.scene(&self.never).windows;
        // The reader may be keeping a page that has since been left here, and
        // its window may have been closed. Another of the same program will do.
        let own = windows.iter().find(|window| window.id == page.window);
        let window = own
            .or_else(|| {
                let is_of =
                    |window: &&Standing| window.program == page.program && page.program != 0;
                windows.iter().filter(|_| !is_open).find(is_of)
            })
            .cloned();
        let left = Left {
            key: key.to_owned(),
            address: page.address.clone(),
            window,
            is_open,
        };
        self.await_page(left.window.as_ref().map(|window| window.id), &windows);
        if self.is_held {
            self.is_held = false;
            (self.say)(Say::LetGo);
        }
        if !self.desk.visit(address, &left) {
            self.awaited = None;
            (self.say)(Say::Word(UNOPENED));
        }
        self.look_after(0.3);
    }

    fn go_back(&mut self, key: &str) {
        let windows = self.desk.scene(&self.never).windows;
        let from = self.shown.as_ref().map(|shown| shown.window);
        self.await_page(from, &windows);
        match self.desk.go_back(key, &windows) {
            Way::Tab(window) => {
                self.awaited = None;
                self.picked = window;
                self.look_after(0.1);
            }
            Way::Again => self.look_after(0.3),
            Way::Gone => {
                self.awaited = None;
                (self.say)(Say::Word(
                    "The page before is no longer open on your computer.",
                ));
            }
        }
    }

    /// Goes on with `window` until a page asked for here opens in it or in
    /// another.
    fn await_page(&mut self, window: Option<u64>, windows: &[Standing]) {
        self.picked = window;
        self.pressed = None;
        self.settled = self.now() + SETTLING;
        self.awaited = Some((Awaited::new(windows, window), self.now()));
        self.expect_another(AWAITED);
    }

    /// Goes on looking until the page that is up has made way for another.
    ///
    /// A browser gives its window the name of the page that is opening before
    /// it gives anybody that page. Somebody at the computer moves something a
    /// moment later and it is seen then, but after a link was pressed on the
    /// reader nobody may be there.
    fn expect_another(&mut self, seconds: f64) {
        let until = self.now() + seconds;
        self.leaving = self
            .shown
            .as_ref()
            .map(|shown| (shown.page.key.clone(), until));
    }

    /// Reads a page that has just opened twice more in the next few seconds.
    ///
    /// A browser hands out a page while it is still being put together, says
    /// that all of it is there, and not always that more has come. A long
    /// article would then end after its first part.
    fn read_again(&mut self) {
        let wait = (self.took * 4.0).max(0.8);
        let now = self.now();
        self.again = vec![now + wait * 3.0, now + wait];
    }

    /// Whether the page that is up should have been another by now, and has
    /// been left alone long enough to be read again.
    fn is_late(&mut self) -> bool {
        let now = self.now();
        let shown = self.shown.as_ref();
        let Some((shown, (left, until))) = shown.zip(self.leaving.as_ref()) else {
            return false;
        };
        if shown.page.key != *left || now > *until {
            self.leaving = None;
            return false;
        }
        now - shown.read > (self.took * 4.0).max(0.3)
    }

    // MARK: The desktop

    fn show_desktop(&mut self, mine: u64) {
        let frames: Vec<Rect> = self
            .scene
            .windows
            .iter()
            .map(|window| window.frame)
            .collect();
        let area = policy::framing(&frames, self.scene.screen);
        let mut picture = self.desk.picture(&self.scene, area, DESKTOP_WIDTH);
        let sections = self.readable(area, mine);
        if self.is_over(mine) {
            return self.look_after(0.0);
        }
        let gist = picture.as_ref().map(gist).unwrap_or_default();
        let now = self.now();
        if let Some(desktop) = &mut self.desktop {
            if desktop.sections == sections && difference(&desktop.gist, &gist) < 0.02 {
                desktop.taken = now;
                return;
            }
        }
        if let Some(picture) = &mut picture {
            #[allow(clippy::cast_precision_loss)]
            let scale = picture.width as f64 / area.width;
            let frames: Vec<Rect> = frames
                .iter()
                .map(|frame| {
                    Rect::new(
                        (frame.x - area.x) * scale,
                        (frame.y - area.y) * scale,
                        frame.width * scale,
                        frame.height * scale,
                    )
                })
                .collect();
            lighten::windows(picture, &frames);
        }
        self.shown = None;
        self.desktop = Some(Desktop {
            gist,
            sections: sections.clone(),
            taken: now,
        });
        (self.say)(Say::Desktop { picture, sections });
    }

    /// The windows on the desktop there is something to read in, and where
    /// each is in a picture of `area`.
    fn readable(&mut self, area: Rect, mine: u64) -> Vec<Section> {
        let windows: Vec<Standing> = self
            .scene
            .windows
            .iter()
            .filter(|window| window.share >= LEAST || self.scene.is_told_one)
            .take(8)
            .cloned()
            .collect();
        self.verdicts.retain(|(id, title), _| {
            windows
                .iter()
                .any(|window| window.id == *id && window.title == *title)
        });
        let mut sections = Vec::new();
        for window in &windows {
            let name_ = (window.id, window.title.clone());
            let now = self.now();
            let mut verdict = self.verdicts.get(&name_).cloned().unwrap_or_default();
            if verdict.is_open(now) {
                let page = if scene::is_worked_in(&window.app) {
                    None
                } else {
                    self.read_once(window, GLIMPSE, mine)
                };
                if self.is_over(mine) {
                    return sections;
                }
                let reading = page.as_ref().map_or(Reading::No, |page| page.reading);
                verdict.settle(reading, now);
                verdict.title = page.map(|page| page.title).unwrap_or_default();
                self.verdicts.insert(name_, verdict.clone());
            }
            if verdict.reading == Reading::No {
                continue;
            }
            let title = [&verdict.title, &window.title, &window.app]
                .into_iter()
                .find(|title| !title.is_empty())
                .map_or("", |title| name(title));
            sections.push(Section {
                id: format!("window-{}", window.id),
                title: title.to_owned(),
                source: self.desk.called(window),
                area: part(&window.frame, &area),
            });
        }
        sections
    }
}

impl<M> Page<M> {
    fn book(&self, place: &str) -> Say {
        Say::Book {
            key: self.key.clone(),
            title: self.title.clone(),
            source: self.source.clone(),
            address: self.address.clone(),
            html: self.written.html.clone(),
            seen: self.written.seen.clone(),
            place: place.to_owned(),
            folder: self.folder.clone(),
        }
    }

    /// The words that were at the top of what showed of it when it was read.
    fn top(&self) -> Option<String> {
        let found = self
            .marks
            .iter()
            .map(|mark| (mark.words.as_str(), mark.frame));
        words_at_top(found, self.view, &self.written.paragraphs)
    }
}

/// The words nearest the top of what shows of a page, that are in the page's
/// own paragraphs rather than in a bar pinned over them.
fn words_at_top<'a>(
    mut found: impl Iterator<Item = (&'a str, Rect)>,
    view: Rect,
    paragraphs: &[String],
) -> Option<String> {
    let top = view.y + LEDGE;
    let end = view.y + (view.height * 0.7).min(520.0);
    found.find_map(|(words, frame)| {
        let is_near = frame.height > 0.0
            && frame.bottom() > top
            && frame.y < end
            && frame.right() > view.x
            && frame.x < view.right();
        if !is_near {
            return None;
        }
        let words = words.split_whitespace().collect::<Vec<_>>().join(" ");
        let start: String = words.chars().take(60).collect();
        let at = paragraphs
            .iter()
            .position(|paragraph| paragraph.contains(&start))?;
        Some(if is_opening(at, paragraphs) {
            String::new()
        } else {
            words
        })
    })
}

/// A page made of the start of one, when that is enough to tell that it is one
/// to read, and it is not the one with the key `up`.
fn start<M: Clone>(found: &Found<M>, window: &Standing, up: Option<&str>) -> Option<Page<M>> {
    let What::Page(tree) = &found.what else {
        return None;
    };
    let key = key(&found.address, "");
    if !found.address.starts_with("http") || up == Some(key.as_str()) {
        return None;
    }
    let tree = tree.clone().cleared();
    let written = writer::write(&tree, found.view);
    let shows = Glance::of(&tree, found.view);
    let reading = judge::read(&written, Some(&shows), judge::is_front(&found.address));
    let title = [&found.title, &window.title]
        .into_iter()
        .find(|title| !title.is_empty())?;
    (reading == Reading::Yes).then(|| Page {
        window: window.id,
        program: window.program,
        key,
        title: name(title).to_owned(),
        source: site(&found.address).unwrap_or_default().to_owned(),
        address: found.address.clone(),
        folder: None,
        opening: None,
        written,
        reading,
        view: found.view,
        marks: found.marks.clone(),
        place: None,
    })
}

/// Where a window is in a picture of `area`, in ten-thousandths of it.
#[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
fn part(window: &Rect, area: &Rect) -> [u32; 4] {
    let shows = window.shared(area).unwrap_or_default();
    let of = |length: f64, whole: f64| (length / whole.max(1.0) * 10_000.0).clamp(0.0, 1e4) as u32;
    [
        of(shows.x - area.x, area.width),
        of(shows.y - area.y, area.height),
        of(shows.width, area.width),
        of(shows.height, area.height),
    ]
}

/// Whether a paragraph is so near the beginning that the reader has it on its
/// first page, or nearly. The page is then opened at its title.
fn is_opening(place: usize, paragraphs: &[String]) -> bool {
    let before: usize = paragraphs[..place]
        .iter()
        .map(|paragraph| paragraph.chars().count())
        .sum();
    before < 300
}

/// Names a page by its address. What follows the mark in an address is a
/// place in the page, except where a site keeps its own pages behind it.
fn key(address: &str, other: &str) -> String {
    if address.is_empty() {
        return other.to_owned();
    }
    match address.split_once('#') {
        Some((page, place)) if !place.contains('/') => page.to_owned(),
        _ => address.to_owned(),
    }
}

/// The site an address is on.
fn site(address: &str) -> Option<&str> {
    let (scheme, rest) = address.split_once("://")?;
    let host = rest.split(['/', '?', '#']).next()?;
    let host = host.rsplit('@').next()?;
    let host = host.strip_prefix("www.").unwrap_or(host);
    (matches!(scheme, "http" | "https") && !host.is_empty()).then_some(host)
}

/// A file's name as a title.
fn name(title: &str) -> &str {
    const KNOWN: &[&str] = &[
        ".docx", ".doc", ".rtf", ".txt", ".md", ".odt", ".pages", ".pdf",
    ];
    KNOWN
        .iter()
        .find_map(|ending| {
            let at = title.len().checked_sub(ending.len())?;
            let last = title.get(at..)?;
            last.eq_ignore_ascii_case(ending).then(|| &title[..at])
        })
        .unwrap_or(title)
}

/// A few hundred greys standing for a picture, for telling whether it has
/// changed enough to be worth drawing again.
fn gist(picture: &Greys) -> Vec<u8> {
    const ACROSS: usize = 96;
    if picture.width == 0 || picture.height == 0 {
        return Vec::new();
    }
    let down = (picture.height * ACROSS / picture.width).max(1);
    let mut out = Vec::with_capacity(ACROSS * down);
    for row in 0..down {
        let ys = row * picture.height / down..((row + 1) * picture.height / down).max(1);
        for column in 0..ACROSS {
            let xs =
                column * picture.width / ACROSS..((column + 1) * picture.width / ACROSS).max(1);
            let mut sum = 0;
            let mut count = 0;
            for y in ys.clone() {
                for x in xs.clone() {
                    sum += usize::from(picture.bytes[y * picture.width + x]);
                    count += 1;
                }
            }
            out.push(u8::try_from(sum / count.max(1)).unwrap_or(255));
        }
    }
    out
}

/// How much of two gists differs, from nothing to one.
#[allow(clippy::cast_precision_loss)]
fn difference(one: &[u8], other: &[u8]) -> f64 {
    if one.len() != other.len() {
        return 1.0;
    }
    if one.is_empty() {
        return 0.0;
    }
    let moved = one
        .iter()
        .zip(other)
        .filter(|(one, other)| one.abs_diff(**other) > 24)
        .count();
    moved as f64 / one.len() as f64
}
