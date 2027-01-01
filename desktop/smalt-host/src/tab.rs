//! A tab: what is said to its page, and what becomes of what the page says.
//! What is left for the window to do comes out as a list.

use crate::address::host;
use crate::frame::{Frame, Picture};
use crate::glide::Glide;
use crate::library::Library;
use crate::plan::{places, Plan, Tile};
use crate::trail::{Trail, Way};
use crate::wire::Msg;
use std::collections::{HashMap, VecDeque};
use std::rc::Rc;
use std::time::{Duration, Instant};

/// Whoever passes on what a tab says.
pub trait Out {
    fn send(&self, m: Msg);
    /// How often the engine was started. One that is new knows of no tabs.
    fn starts(&self) -> u32;
}
impl Out for crate::engine::Engine {
    fn send(&self, m: Msg) {
        crate::engine::Engine::send(self, m);
    }
    fn starts(&self) -> u32 {
        crate::engine::Engine::starts(self)
    }
}

/// A file that somebody wants to keep. The broker knows the cookies for it, and
/// nobody else does.
#[derive(Clone, Default, PartialEq, Eq)]
pub struct Wish {
    pub url: String,
    pub name: String,
    pub cookies: String,
    pub agent: String,
}
/// The cookies are nobody's business.
impl std::fmt::Debug for Wish {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Wish").field("url", &self.url).finish()
    }
}
/// One of a list that somebody chooses from.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Choice {
    pub node: String,
    pub is_chosen: bool,
    pub label: String,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Pointer {
    Arrow,
    Hand,
    Text,
}
/// What the window has to do now.
#[derive(Clone, Debug, PartialEq)]
pub enum Deed {
    /// The page looks different.
    Draw,
    /// The name, the address, or what the buttons can do.
    Show,
    /// Something for the line at the bottom. Nothing takes it away.
    Say(String),
    Point(Pointer),
    /// Which one of how many, if somebody looks for something.
    Found(usize, usize),
    Icon {
        size: (i32, i32),
        pixels: Vec<u8>,
    },
    Choose(Vec<Choice>),
    Pick {
        node: String,
        what: String,
        value: String,
        is_several: bool,
        label: String,
    },
    /// The page waits for the answer, unless it is an "alert".
    Ask {
        kind: String,
        text: String,
        value: String,
    },
    Menu(crate::menu::Under),
    /// A window of the page lies over it, or none any more.
    Over(Option<String>),
    Close,
    Fill(bool),
    Open {
        url: String,
        ticket: String,
        is_behind: bool,
    },
    Fetch {
        wish: Wish,
        how: String,
    },
    Keep {
        name: String,
        kind: String,
        body: Vec<u8>,
    },
    Elsewhere(String),
    Copy(String),
    /// To something that was asked of the page.
    Answer(u32, bool),
}

/// A page may open windows or fill the clipboard only so soon after somebody
/// has done something in it.
const MEANT: Duration = Duration::from_secs(6);
/// The page may take so long to say what it did with the wheel.
const WHEEL: Duration = Duration::from_millis(150);
const RESTS: Duration = Duration::from_millis(120);
/// A page that stops again sooner is not opened again by itself.
const AGAIN: Duration = Duration::from_secs(60);
/// So often the page is told when the display shows something new, as clocks
/// go apart.
const APART: Duration = Duration::from_secs(10);
/// How much a page may have painted beyond what is seen, in bytes.
const ROOM: [usize; 2] = [160 << 20, 40 << 20];
pub const ZOOMS: (f64, f64) = (0.4, 4.0);

pub struct Tab<P> {
    pub id: u32,
    to: Rc<dyn Out>,
    /// Which engine knows of this tab.
    told: u32,
    pub trail: Trail,
    pub frame: Frame<P>,
    pub glide: Glide,
    pub is_loading: bool,
    /// Only the article of the page is seen, as the reader has asked.
    pub is_article: bool,
    /// Nothing of it is loaded. It is as soon as somebody looks at it.
    pub is_asleep: bool,
    /// Why there is no page in it any more, until another one is asked for.
    pub gone: Option<String>,
    pub is_in_front: bool,
    pub zoom: f64,
    /// Counts the pages, so that an answer goes only to the one that asked.
    pub arrivals: u32,
    /// How far down the page was before its article took its place.
    page_top: f64,
    is_cut: bool,
    is_wanted: bool,
    went: Option<Instant>,
    /// What was asked for last.
    going_to: String,
    touched: Option<Instant>,
    stopped: Option<Instant>,
    /// Of the window in its own pixels, and how many dots each has.
    size: (f64, f64, f64),
    /// What was asked for last: dots to a pixel of the page, and the zoom.
    asked: VecDeque<(f64, f64)>,
    top_told: Option<f64>,
    moved: Option<Instant>,
    beat_told: Option<Instant>,
    owed: (f64, f64),
    wheel: (f64, f64),
    wheel_asked: Option<Instant>,
    questions: u32,
    open: HashMap<u32, ()>,
}
impl<P: Picture> Tab<P> {
    pub fn new(id: u32, to: Rc<dyn Out>) -> Tab<P> {
        Tab {
            id,
            to,
            told: 0,
            trail: Trail::default(),
            frame: Frame::default(),
            glide: Glide::default(),
            is_loading: false,
            is_article: false,
            is_asleep: false,
            gone: None,
            is_in_front: true,
            zoom: 1.0,
            arrivals: 0,
            page_top: 0.0,
            is_cut: false,
            is_wanted: false,
            went: None,
            going_to: String::new(),
            touched: None,
            stopped: None,
            size: (0.0, 0.0, 1.0),
            asked: VecDeque::new(),
            top_told: None,
            moved: None,
            beat_told: None,
            owed: (0.0, 0.0),
            wheel: (0.0, 0.0),
            wheel_asked: None,
            questions: 0,
            open: HashMap::new(),
        }
    }
    /// One of an earlier window, which is loaded when somebody looks at it.
    pub fn from_before(id: u32, to: Rc<dyn Out>, url: &str, title: &str) -> Tab<P> {
        Tab {
            trail: Trail::from(url, title),
            is_asleep: true,
            is_in_front: false,
            ..Tab::new(id, to)
        }
    }
    pub fn title(&self) -> &str {
        let here = self.trail.here();
        let title = here.map_or("", |s| &s.title);
        match (title.is_empty(), host(self.trail.url())) {
            (false, _) => title,
            (true, "") if self.trail.url().is_empty() => "New Tab",
            (true, "") => self.trail.url(),
            (true, host) => host,
        }
    }

    // ---- To the page ----

    fn say(&self, m: Msg) {
        self.to.send(m);
    }
    fn msg(&self, kind: u8) -> Msg {
        Msg::new(kind, self.id)
    }
    /// What the engine has to know of this tab before it opens anything.
    fn introduces(&mut self) {
        let starts = self.to.starts();
        if self.told != starts {
            self.told = starts;
            self.say(self.msg(b'h').num(1));
            self.tells_size();
            self.say(self.msg(b'Q').num(u8::from(!self.is_in_front)));
        }
    }
    /// The engine has ended, and with it the page.
    pub fn is_lost(&mut self, why: &str) -> Vec<Deed> {
        self.is_left();
        self.gone = Some(why.into());
        vec![Deed::Say(String::new()), Deed::Show]
    }
    pub fn goes(&mut self, url: &str, ticket: &str) {
        self.introduces();
        self.went = Some(Instant::now());
        self.going_to = url.into();
        (self.is_asleep, self.is_loading) = (false, true);
        self.gone = None;
        self.say(self.msg(b'o').with(url).with(ticket));
    }
    fn takes(&mut self, way: Option<Way>) {
        match way {
            Some(Way::Within(by)) => {
                // Its own steps are made by the page itself, not by its article.
                if self.is_article {
                    self.say(self.msg(b'|'));
                }
                self.say(self.msg(b'V').num(by));
            }
            Some(Way::Load(url)) => self.goes(&url, ""),
            None => {}
        }
    }
    pub fn steps(&mut self, by: isize) {
        let way = self.trail.step(by);
        self.takes(way);
    }
    /// The address of the page, or the one that is to be its first.
    pub fn url(&self) -> &str {
        match self.trail.url() {
            "" => &self.going_to,
            url => url,
        }
    }
    pub fn reloads(&mut self) {
        let url = self.trail.reload().unwrap_or_else(|| self.going_to.clone());
        if !url.is_empty() {
            self.goes(&url, "");
        }
    }
    pub fn stops(&self) {
        self.say(self.msg(b'X'));
    }
    pub fn closes(&self) {
        self.say(self.msg(b'x'));
    }
    /// Only the article of the page, or the whole page again.
    pub fn reads(&self) {
        match self.trail.url() {
            _ if self.is_article => self.say(self.msg(b'|')),
            "" => {}
            url => self.say(self.msg(b'~').with(url)),
        }
    }
    pub fn finds(&self, words: &str, by: i32) {
        self.say(self.msg(b'n').with(words).num(by));
    }
    pub fn answers(&self, is_yes: bool, text: &str) {
        self.say(self.msg(b'z').num(u8::from(is_yes)).with(text));
    }
    pub fn chooses(&self, node: &str) {
        self.say(self.msg(b'p').with(node));
    }
    pub fn picks(&self, node: &str, value: &str) {
        self.say(self.msg(b'J').with(node).with(value));
    }
    /// Each file with its name, its kind, when it was changed, and what is in
    /// it.
    pub fn hands(&self, node: &str, files: Vec<[Vec<u8>; 4]>) {
        let mut m = self.msg(b'j').with(node);
        m.fields.extend(files.into_iter().flatten());
        self.say(m);
    }
    /// Somebody has chosen it in a menu, which may have been open for long.
    pub fn saves(&mut self, url: &str, how: &str) {
        self.is_touched();
        self.say(self.msg(b'S').with(url).with("").with(how));
    }
    pub fn closes_over(&self) {
        self.say(self.msg(b'='));
    }
    /// The page has to do without the whole screen.
    pub fn leaves_whole_screen(&self) {
        self.say(self.msg(b'F'));
    }
    /// Shares a place with the page that is there, or takes it back.
    pub fn shares_place(&mut self, site: &str, place: &str) -> u32 {
        self.questions += 1;
        self.open.insert(self.questions, ());
        self.say(self.msg(b'?').num(self.questions).with(site).with(place));
        self.questions
    }

    // ---- How it is seen ----

    /// The window is so large, in its own pixels of so many dots.
    pub fn is_sized(&mut self, wide: f64, high: f64, dots: f64) {
        if (wide, high, dots) != self.size && wide >= 1.0 && high >= 1.0 {
            self.size = (wide, high, dots);
            self.tells_size();
        }
    }
    fn tells_size(&mut self) {
        let (wide, high, dots) = self.size;
        if self.told == 0 || wide < 1.0 {
            return;
        }
        let scale = dots * self.zoom;
        self.asked.retain(|a| a.0 != scale);
        self.asked.push_back((scale, self.zoom));
        if self.asked.len() > 9 {
            self.asked.pop_front();
        }
        let [w, h] = [wide, high].map(|v| (v / self.zoom) as u32);
        self.say(self.msg(b'r').num(w).num(h).num(scale));
    }
    /// How large a pixel of the page is that is seen now. Another zoom holds
    /// only once there is something painted for it.
    pub fn unit(&self) -> f64 {
        let scale = self.frame.plan.as_ref().map(|p| p.scale);
        let of = |scale: f64| self.asked.iter().rev().find(|a| (a.0 - scale).abs() < 1e-3);
        scale.and_then(of).map_or(self.zoom, |a| a.1)
    }
    pub fn zooms(&mut self, to: f64, library: &mut Library) {
        let to = to.clamp(ZOOMS.0, ZOOMS.1);
        self.zoom = if (to - 1.0).abs() < 0.03 { 1.0 } else { to };
        library.zooms_to(self.trail.url(), self.zoom);
        self.tells_size();
    }
    /// Somebody looks at it, or at something else.
    pub fn is_seen(&mut self, is_in_front: bool) {
        if self.is_in_front != is_in_front {
            self.is_in_front = is_in_front;
            if self.told > 0 {
                self.say(self.msg(b'Q').num(u8::from(!is_in_front)));
            }
            self.beat_told = None;
        }
        if is_in_front && self.is_asleep {
            self.reloads();
        }
    }
    /// The display shows something new every so many nanoseconds, and did at
    /// that time. A page that moves keeps step with it.
    pub fn beats(&mut self, every: i64, at: i64, now: Instant) {
        let is_due = self.beat_told.is_none_or(|t| now.duration_since(t) > APART);
        if is_due && every > 0 && self.told > 0 {
            self.beat_told = Some(now);
            self.say(self.msg(b';').num(every).num(at));
        }
    }

    // ---- Hands ----

    fn is_touched(&mut self) {
        self.touched = Some(Instant::now());
    }
    /// Whether somebody has just done something here.
    fn is_meant(&self) -> bool {
        self.touched.is_some_and(|t| t.elapsed() < MEANT)
    }
    /// A place in the window, as the page has it.
    fn place(&self, at: (f64, f64)) -> (f64, f64) {
        let unit = self.unit();
        (at.0 / unit, at.1 / unit)
    }
    /// The page has to know where it stands before it hears of a place in it.
    fn mouse(&mut self, kind: u8, at: (f64, f64)) -> Msg {
        if self.frame.plan.is_some() && self.top_told != Some(self.frame.top) {
            self.tells_place();
        }
        let (x, y) = self.place(at);
        self.msg(kind).num(x).num(y)
    }
    pub fn mouse_moves(&mut self, at: (f64, f64)) {
        let m = self.mouse(b'm', at);
        self.say(m);
    }
    pub fn presses(&mut self, is_down: bool, at: (f64, f64), times: u32, button: u32, held: &str) {
        self.is_touched();
        let m = self.mouse(if is_down { b'd' } else { b'u' }, at);
        self.say(m.num(times).num(button).with(held));
    }
    pub fn wants_menu(&mut self, at: (f64, f64)) {
        self.is_touched();
        let m = self.mouse(b'M', at);
        self.say(m);
    }
    pub fn key(&mut self, name: &str, held: &str) {
        self.is_touched();
        if self.top_told != Some(self.frame.top) {
            self.tells_place();
        }
        self.say(self.msg(b'k').with(name).with(held));
    }
    /// Words from an input method or from the clipboard.
    pub fn types(&mut self, text: &str) {
        self.is_touched();
        let is_letter = text.chars().count() == 1;
        self.say(self.msg(if is_letter { b'k' } else { b't' }).with(text));
    }
    /// The wheel was turned or two fingers moved, by so much in pixels of the
    /// window. `is_wheel` if it came in one go and is to be seen as a movement.
    pub fn wheel(&mut self, at: (f64, f64), by: (f64, f64), is_wheel: bool, now: Instant) {
        let unit = self.unit();
        let (place, by) = (self.place(at), (by.0 / unit, by.1 / unit));
        if self.frame.is_for_page(place, by) {
            self.glide.ends();
            self.owed = (self.owed.0 + by.0, self.owed.1 + by.1);
            self.wheel = place;
            return self.asks_page(now);
        }
        if self.frame.is_locked() || by.1 == 0.0 {
            return;
        }
        if is_wheel {
            self.glide
                .turns(self.frame.top, by.1, self.frame.end(), now);
        } else {
            self.glide.ends();
            self.scrolls_to(self.frame.top + by.1, now);
        }
    }
    /// Something in the page is scrolled, or the page decides.
    fn asks_page(&mut self, now: Instant) {
        let waits = self
            .wheel_asked
            .is_some_and(|t| now.duration_since(t) < WHEEL);
        if self.owed == (0.0, 0.0) || waits {
            return;
        }
        self.wheel_asked = Some(now);
        let (at, by) = (self.wheel, std::mem::take(&mut self.owed));
        self.say(self.msg(b'w').num(at.0).num(at.1).num(by.0).num(by.1));
    }
    /// Fingers that moved it have left it with that speed, in pixels of the
    /// window in a second.
    pub fn is_pushed(&mut self, speed: f64, now: Instant) {
        let is_free = self
            .wheel_asked
            .is_none_or(|t| now.duration_since(t) > RESTS);
        if is_free && !self.frame.is_locked() {
            self.glide.is_pushed(speed / self.unit(), now);
        }
    }
    pub fn scrolls_to(&mut self, y: f64, now: Instant) {
        if self.frame.goes_to(y, now) {
            self.moved = Some(now);
        }
    }
    fn tells_place(&mut self) {
        let Some(p) = &self.frame.plan else { return };
        let (top, moves) = (self.frame.top, p.moves);
        let room = ROOM[usize::from(!self.is_in_front)];
        self.top_told = Some(top);
        let m = self.msg(b'y').num(top).num(moves);
        self.say(m.num(self.frame.speed).num(room));
    }
    /// To be called with each picture of the display for as long as it says so.
    pub fn goes_on(&mut self, now: Instant) -> bool {
        if let Some(to) = self.glide.at(self.frame.top, self.frame.end(), now) {
            self.scrolls_to(to, now);
        }
        let rests =
            !self.glide.is_on() && self.moved.is_some_and(|t| now.duration_since(t) > RESTS);
        if rests {
            self.moved = None;
            self.frame.rests();
        }
        if rests || self.top_told != Some(self.frame.top) {
            self.tells_place();
        }
        self.asks_page(now);
        self.glide.is_on() || self.moved.is_some() || self.owed != (0.0, 0.0)
    }

    // ---- What the page says ----

    pub fn takes_tile(&mut self, t: Tile) -> Deed {
        self.frame.takes(t);
        Deed::Draw
    }
    pub fn hears(&mut self, m: Msg, library: &mut Library) -> Vec<Deed> {
        let line = |what: &str| Deed::Say(what.chars().take(300).collect());
        match m.kind {
            b'f' => {
                let Some(p) = Plan::of(&m) else { return vec![] };
                self.frame.takes_plan(p);
                self.wheel_asked = None;
                self.asks_page(Instant::now());
                vec![Deed::Draw]
            }
            b'g' => {
                self.frame.forgets(&places(&m.text(0)));
                vec![]
            }
            b'C' => {
                let pointer = match m.get::<u8>(0) {
                    0 => Pointer::Arrow,
                    1 => Pointer::Hand,
                    _ => Pointer::Text,
                };
                let mut all = vec![Deed::Point(pointer)];
                if !self.is_loading || !m.bytes(1).is_empty() {
                    all.push(line(&m.text(1)));
                }
                all
            }
            b'N' => {
                let has_asked = self.went.is_some_and(|t| t.elapsed() < MEANT);
                self.is_wanted = self.is_meant() || has_asked;
                (self.is_cut, self.is_loading) = (false, true);
                self.trail.begins(&m.text(0), m.bytes(1) == b"1");
                vec![line(&format!("Opening {}", host(&m.text(0)))), Deed::Show]
            }
            b'D' => self.arrives(&m, library),
            b'~' => vec![line(&m.text(1))],
            b'U' => {
                let passed: Vec<String> = (3..m.fields.len()).map(|n| m.text(n)).collect();
                let (now, all) = (m.get(1), m.get(2));
                self.trail
                    .moved(&m.text(0), now, all, self.frame.top, &passed);
                if let Some(s) = self.trail.here() {
                    library.visited(&s.url);
                }
                vec![Deed::Show]
            }
            b'T' if !self.is_article => {
                let title: String = m.text(0).chars().take(1000).collect();
                self.trail.named(&title);
                library.named(self.trail.url(), &title);
                vec![Deed::Show]
            }
            b'L' => {
                self.is_loading = m.bytes(0) == b"1";
                let cut = "The connection was lost before the whole page had come";
                match self.is_loading {
                    true => vec![Deed::Show],
                    false => vec![line(if self.is_cut { cut } else { "" }), Deed::Show],
                }
            }
            b'%' => {
                self.is_cut = true;
                vec![]
            }
            b'I' => {
                let size: (i32, i32) = (m.get(0), m.get(1));
                let (w, h) = (i64::from(size.0), i64::from(size.1));
                let is_right = (1..=512).contains(&w) && (1..=512).contains(&h);
                let pixels = m.bytes(2).to_vec();
                match is_right && w * h * 4 == pixels.len() as i64 {
                    true => vec![Deed::Icon { size, pixels }],
                    false => vec![],
                }
            }
            b'O' => {
                let all = m.fields.chunks_exact(3).map(|c| {
                    let text = |b: &[u8]| String::from_utf8_lossy(b).into_owned();
                    Choice {
                        node: text(&c[0]),
                        is_chosen: c[1] == b"1",
                        label: text(&c[2]),
                    }
                });
                vec![Deed::Choose(all.collect())]
            }
            b'z' => vec![Deed::Pick {
                node: m.text(0),
                what: m.text(1),
                value: m.text(2),
                is_several: m.bytes(3) == b"1",
                label: m.text(5),
            }],
            b'A' => vec![Deed::Ask {
                kind: m.text(0),
                text: m.text(1).chars().take(2000).collect(),
                value: m.text(2).chars().take(2000).collect(),
            }],
            b'M' => {
                let under = crate::menu::Under::of(&m);
                under.map(Deed::Menu).into_iter().collect()
            }
            b'n' => vec![Deed::Found(m.get(0), m.get(1))],
            b'=' => {
                let (site, title) = (m.text(0), m.text(1));
                let name = match title.is_empty() {
                    true => site.clone(),
                    false => format!("{}  {title}", host(&site)),
                };
                vec![Deed::Over((!site.is_empty()).then_some(name))]
            }
            b'!' if m.bytes(0) == b"close" && self.is_meant() => {
                // Only one that was opened for it goes with its page.
                let is_own = self.trail.stops.len() <= 1;
                is_own.then_some(Deed::Close).into_iter().collect()
            }
            b'F' if m.fields.len() == 1 => vec![Deed::Fill(m.bytes(0) == b"1")],
            b'P' if self.is_meant() => vec![Deed::Open {
                ticket: m.text(0),
                url: m.text(1),
                is_behind: m.bytes(2) == b"behind",
            }],
            b'P' => vec![line("A window that this page wanted to open was held back")],
            b'W' => {
                let how = m.text(4);
                // One that is too large for a page was asked for as a page.
                let is_page = how == "whole" && self.is_wanted;
                if !(self.is_meant() || is_page || how == "copy") {
                    return vec![line("A file that this page wanted to save was held back")];
                }
                let wish = Wish {
                    url: m.text(0),
                    name: m.text(1),
                    cookies: m.text(2),
                    agent: m.text(3),
                };
                vec![Deed::Fetch { wish, how }]
            }
            b'w' => {
                // A file that the page was made of leaves the page as it is.
                let is_page = m.bytes(4).is_empty();
                if is_page {
                    self.is_loading = false;
                }
                if !self.is_meant() && !self.is_wanted {
                    return vec![line("A file that this page wanted to save was held back")];
                }
                let keep = Deed::Keep {
                    name: m.text(1),
                    kind: m.text(2),
                    body: m.bytes(3).to_vec(),
                };
                let quiet = is_page.then(|| line(""));
                quiet.into_iter().chain([keep, Deed::Show]).collect()
            }
            b'^' if self.is_meant() => vec![Deed::Elsewhere(m.text(0))],
            b'B' if self.is_meant() => vec![Deed::Copy(m.text(0))],
            b'V' => {
                match m.bytes(0) == b"reload" {
                    true => self.reloads(),
                    false => {
                        let way = self.trail.leave(m.get(1));
                        self.takes(way);
                    }
                }
                vec![]
            }
            b'E' | b'S' => {
                let question = m.get(0);
                match self.open.remove(&question) {
                    Some(()) => vec![Deed::Answer(question, m.bytes(1) == b"1")],
                    None => vec![],
                }
            }
            b'Z' => {
                self.is_left();
                // Opened again without a question, but not over and over.
                let is_first = self.stopped.is_none_or(|t| t.elapsed() > AGAIN);
                if m.bytes(1) == b"1" && is_first && !self.trail.url().is_empty() {
                    self.stopped = Some(Instant::now());
                    self.reloads();
                    return vec![
                        line("This page stopped working and was reloaded"),
                        Deed::Show,
                    ];
                }
                self.gone = Some(m.text(0).chars().take(600).collect());
                vec![line(""), Deed::Show]
            }
            b'&' => {
                self.is_left();
                self.is_asleep = true;
                self.frame.keeps_what_is_seen();
                // Somebody has come back to it in this very moment.
                self.is_seen(self.is_in_front);
                vec![Deed::Show]
            }
            _ => vec![],
        }
    }
    /// There is no page in this tab any more.
    fn is_left(&mut self) {
        self.is_loading = false;
        self.arrivals += 1;
        self.open.clear();
        self.glide.ends();
    }
    fn arrives(&mut self, m: &Msg, library: &mut Library) -> Vec<Deed> {
        self.arrivals += 1;
        self.is_cut = false;
        self.open.clear();
        self.glide.ends();
        (self.top_told, self.moved) = (None, None);
        let mut all = vec![Deed::Over(None), Deed::Fill(false), Deed::Draw, Deed::Show];
        // The article of the page takes its place, or the page is back as it
        // was. Either way it is the same stop.
        if !m.bytes(2).is_empty() && m.bytes(2) != b"0" {
            let is_article = m.bytes(2) == b"1";
            if is_article {
                self.page_top = self.frame.top;
            }
            self.is_article = is_article;
            self.is_loading &= is_article;
            self.frame.is_other((!is_article).then_some(self.page_top));
            self.tells_size();
            if !self.is_loading {
                all.push(Deed::Say(String::new()));
            }
            return all;
        }
        let url = m.text(0);
        let leaving = match self.is_article {
            true => self.page_top,
            false => self.frame.top,
        };
        let top = self.trail.arrived(&url, leaving);
        self.is_article = false;
        self.zoom = library.zoom(&url);
        self.frame.is_other(top);
        self.tells_size();
        if m.get::<u32>(1) < 400 {
            library.visited(&url);
        }
        all.push(Deed::Icon {
            size: (0, 0),
            pixels: Vec::new(),
        });
        all
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::{Cell, RefCell};

    struct Bytes(Vec<u8>);
    impl Picture for Bytes {
        fn new(_: i32, _: i32, _: bool, pixels: Vec<u8>) -> Self {
            Bytes(pixels)
        }
        fn pixels(&self) -> &[u8] {
            &self.0
        }
    }
    /// Writes down what is said to the page.
    #[derive(Default)]
    struct Ear(RefCell<Vec<Msg>>, Cell<u32>);
    impl Out for Ear {
        fn send(&self, m: Msg) {
            self.0.borrow_mut().push(m);
        }
        fn starts(&self) -> u32 {
            self.1.get()
        }
    }
    struct Case {
        tab: Tab<Bytes>,
        ear: Rc<Ear>,
        library: Library,
    }
    impl Case {
        fn new() -> Case {
            let ear = Rc::new(Ear::default());
            ear.1.set(1);
            let mut tab = Tab::new(1, ear.clone() as Rc<dyn Out>);
            tab.is_sized(800.0, 600.0, 2.0);
            let library = Library::default();
            Case { tab, ear, library }
        }
        /// What was said since this was asked last.
        fn said(&self) -> Vec<String> {
            let all = self.ear.0.take();
            let text = |m: &Msg| {
                let fields: Vec<String> = (0..m.fields.len()).map(|n| m.text(n)).collect();
                format!("{} {}", char::from(m.kind), fields.join(" "))
            };
            all.iter().map(|m| text(m).trim().to_string()).collect()
        }
        fn hears(&mut self, kind: u8, fields: &[&str]) -> Vec<Deed> {
            let m = fields.iter().fold(Msg::new(kind, 1), |m, f| m.with(*f));
            self.tab.hears(m, &mut self.library)
        }
        fn plan(&mut self, high: u32, scale: f64, zones: &str) {
            let m = Msg::new(b'f', 1)
                .num(1)
                .num(400)
                .num(300)
                .num(high)
                .num(scale);
            let m = m.with("").num(7).with("").num(0).with("1 page").with(zones);
            let m = m.with("").with("").with("");
            assert_eq!(self.tab.hears(m, &mut self.library), [Deed::Draw]);
        }
        fn opens(&mut self, url: &str) {
            self.tab.goes(url, "");
            self.hears(b'N', &[url]);
            self.hears(b'D', &[url, "200"]);
            self.plan(3000, 2.0, "");
            self.hears(b'L', &["0"]);
            self.ear.0.take();
        }
    }

    #[test]
    fn an_engine_is_told_of_a_tab_before_it_opens_anything_and_again_if_it_is_new() {
        let mut c = Case::new();
        c.tab.goes("https://a.example/", "");
        assert_eq!(
            c.said(),
            ["h 1", "r 800 600 2", "Q 0", "o https://a.example/"]
        );
        c.tab.goes("https://b.example/", "4");
        assert_eq!(c.said(), ["o https://b.example/ 4"]);
        c.ear.1.set(2);
        c.tab.goes("https://a.example/", "");
        assert_eq!(c.said().len(), 4);
    }
    #[test]
    fn a_page_comes_is_named_and_left_again() {
        let mut c = Case::new();
        assert_eq!(c.tab.title(), "New Tab");
        c.opens("https://a.example/");
        assert_eq!(c.tab.title(), "a.example");
        c.hears(b'T', &["A"]);
        assert_eq!((c.tab.title(), &*c.library.history[0].title), ("A", "A"));
        c.opens("https://b.example/");
        c.hears(b'U', &["https://b.example/#2", "1", "1"]);
        c.tab.steps(-1);
        assert_eq!(c.said(), ["V -1"]);
        c.tab.steps(-2);
        assert_eq!(c.said(), ["o https://a.example/"]);
        assert_eq!(c.library.history.len(), 3);
    }
    #[test]
    fn a_page_does_only_so_soon_after_a_hand_what_it_may_not_do_by_itself() {
        let mut c = Case::new();
        c.opens("https://a.example/");
        let held_back =
            |d: Vec<Deed>| matches!(&d[..], [Deed::Say(why)] if why.ends_with("held back"));
        let open = ["5", "https://b.example/", "behind"];
        assert!(held_back(c.hears(b'P', &open)));
        assert!(c.hears(b'B', &["text"]).is_empty());
        assert!(c.hears(b'^', &["mailto:a@b.example"]).is_empty());
        assert!(held_back(
            c.hears(b'W', &["https://a.example/x", "", "", "", "save"])
        ));
        // Who chooses it in a menu has just done something, however long the
        // menu was open.
        c.tab.saves("https://a.example/x", "save");
        let deeds = c.hears(b'W', &["https://a.example/x", "", "", "", "save"]);
        assert!(matches!(&deeds[..], [Deed::Fetch { .. }]));
        c.tab.presses(true, (1.0, 1.0), 1, 0, "");
        let deed = Deed::Open {
            url: "https://b.example/".into(),
            ticket: "5".into(),
            is_behind: true,
        };
        assert_eq!(c.hears(b'P', &open), [deed]);
        assert_eq!(c.hears(b'B', &["text"]), [Deed::Copy("text".into())]);
        assert_eq!(c.hears(b'!', &["close"]), [Deed::Close]);
        c.opens("https://b.example/");
        assert!(c.hears(b'!', &["close"]).is_empty());
    }
    #[test]
    fn a_page_that_stops_is_opened_again_once_and_then_only_if_asked() {
        let mut c = Case::new();
        c.opens("https://a.example/");
        c.hears(b'Z', &["why", "1"]);
        assert_eq!(c.said(), ["o https://a.example/"]);
        assert_eq!(c.tab.gone, None);
        assert!(c.hears(b'Z', &["why", "1"]).contains(&Deed::Show));
        assert_eq!(c.tab.gone.as_deref(), Some("why"));
        assert!(c.said().is_empty() && !c.tab.is_loading);
        c.tab.reloads();
        assert_eq!(c.tab.gone, None);
        assert_eq!(c.said().len(), 1);
    }
    #[test]
    fn a_first_page_that_never_came_can_be_asked_for_again() {
        let mut c = Case::new();
        c.tab.reloads();
        assert!(c.said().is_empty());
        c.tab.goes("https://a.example/", "");
        c.tab.is_lost("why");
        c.said();
        assert_eq!((c.tab.url(), c.tab.trail.url()), ("https://a.example/", ""));
        c.tab.reloads();
        assert!(c.said().contains(&"o https://a.example/".into()));
    }
    #[test]
    fn a_tab_that_sleeps_is_loaded_again_where_it_was_when_somebody_looks() {
        let mut c = Case::new();
        c.opens("https://a.example/");
        c.tab.scrolls_to(900.0, Instant::now());
        c.tab.is_seen(false);
        c.hears(b'&', &[]);
        assert_eq!((c.tab.is_asleep, c.said()), (true, vec!["Q 1".to_string()]));
        c.tab.is_seen(true);
        assert_eq!(c.said(), ["Q 0", "o https://a.example/"]);
        c.hears(b'N', &["https://a.example/"]);
        c.hears(b'D', &["https://a.example/", "200"]);
        c.plan(3000, 2.0, "");
        assert_eq!((c.tab.frame.top, c.tab.trail.stops.len()), (900.0, 1));
        c.said();
        // One from before is loaded only when it is looked at.
        let out = c.ear.clone() as Rc<dyn Out>;
        let mut t: Tab<Bytes> = Tab::from_before(2, out, "https://b.example/", "B");
        t.is_sized(800.0, 600.0, 1.0);
        assert_eq!((t.title(), c.said().len()), ("B", 0));
        t.is_seen(true);
        assert_eq!(c.said().last().unwrap(), "o https://b.example/");
    }
    #[test]
    fn whoever_scrolls_tells_the_page_once_with_each_picture_and_then_that_it_rests() {
        let mut c = Case::new();
        c.opens("https://a.example/");
        let now = Instant::now();
        c.tab.goes_on(now);
        assert_eq!(c.said(), ["y 0 7 0 167772160"]);
        for _ in 0..3 {
            c.tab.wheel((5.0, 5.0), (0.0, 20.0), false, now);
        }
        assert!(c.tab.goes_on(now));
        let said = c.said();
        assert!(
            said.len() == 1 && said[0].starts_with("y 60 7 "),
            "{said:?}"
        );
        assert!(!c.tab.goes_on(now + RESTS * 2));
        assert_eq!(c.said(), ["y 60 7 0 167772160"]);
        // One turn of a wheel is spread over some pictures.
        c.tab.wheel((5.0, 5.0), (0.0, 100.0), true, now);
        assert_eq!(c.tab.frame.top, 60.0);
        let mut n = 0;
        while c.tab.goes_on(now + Duration::from_millis(16) * n) {
            n += 1;
        }
        assert_eq!(c.tab.frame.top, 160.0);
        assert!((6..40).contains(&n), "{n}");
    }
    #[test]
    fn the_wheel_over_something_in_the_page_waits_for_what_the_page_says() {
        let mut c = Case::new();
        c.opens("https://a.example/");
        c.plan(3000, 2.0, "p ud 0 0 400 300");
        let now = Instant::now();
        for _ in 0..3 {
            c.tab.wheel((10.0, 10.0), (0.0, 8.0), false, now);
        }
        assert_eq!(c.said(), ["w 10 10 0 8"]);
        c.plan(3000, 2.0, "p ud 0 0 400 300");
        assert_eq!(c.said(), ["w 10 10 0 16"]);
        assert_eq!(c.tab.frame.top, 0.0);
    }
    #[test]
    fn another_zoom_holds_once_the_page_is_painted_for_it() {
        let mut c = Case::new();
        c.opens("https://a.example/");
        c.tab.zooms(2.0, &mut c.library);
        assert_eq!(c.said(), ["r 400 300 4"]);
        assert_eq!(c.tab.unit(), 1.0);
        c.tab.mouse_moves((10.0, 20.0));
        assert_eq!(c.said().last().unwrap(), "m 10 20");
        c.plan(3000, 4.0, "");
        assert_eq!(c.tab.unit(), 2.0);
        c.tab.mouse_moves((10.0, 20.0));
        assert_eq!(c.said().last().unwrap(), "m 5 10");
        // It is the site's from now on, and no other's.
        c.opens("https://b.example/");
        assert_eq!(c.tab.zoom, 1.0);
        c.opens("https://a.example/x");
        assert_eq!(c.tab.zoom, 2.0);
        c.tab.zooms(1.01, &mut c.library);
        assert!(c.library.zooms.is_empty());
    }
    #[test]
    fn the_article_of_a_page_is_no_step_and_leaves_the_page_where_it_was() {
        let mut c = Case::new();
        c.opens("https://a.example/");
        c.tab.scrolls_to(500.0, Instant::now());
        c.tab.reads();
        assert_eq!(c.said(), ["~ https://a.example/"]);
        c.hears(b'D', &["https://a.example/", "200", "1"]);
        c.plan(2000, 2.0, "");
        assert_eq!((c.tab.is_article, c.tab.frame.top), (true, 0.0));
        c.hears(b'T', &["Another name"]);
        assert_eq!(c.tab.title(), "a.example");
        c.tab.reads();
        assert_eq!(c.said().last().unwrap(), "|");
        c.hears(b'D', &["https://a.example/", "200", "2"]);
        c.plan(3000, 2.0, "");
        assert_eq!((c.tab.is_article, c.tab.frame.top), (false, 500.0));
        assert_eq!(c.tab.trail.stops.len(), 1);
    }
    #[test]
    fn an_answer_goes_only_to_the_page_that_was_asked() {
        let mut c = Case::new();
        c.opens("https://a.example/");
        let n = c
            .tab
            .shares_place("https://a.example", "51.5, 0")
            .to_string();
        assert_eq!(c.hears(b'E', &["99", "1"]), []);
        assert_eq!(c.hears(b'E', &[&n, "1"]), [Deed::Answer(1, true)]);
        let n = c.tab.shares_place("https://a.example", "").to_string();
        c.opens("https://b.example/");
        assert_eq!(c.hears(b'E', &[&n, "1"]), []);
    }
    #[test]
    fn the_page_hears_of_the_display_now_and_then() {
        let mut c = Case::new();
        c.opens("https://a.example/");
        let now = Instant::now();
        c.tab.beats(16_666_667, 5, now);
        c.tab.beats(16_666_667, 6, now);
        assert_eq!(c.said(), ["; 16666667 5"]);
        c.tab.beats(16_666_667, 7, now + APART * 2);
        assert_eq!(c.said().len(), 1);
    }
    #[test]
    fn nonsense_from_a_page_changes_nothing() {
        let mut c = Case::new();
        c.opens("https://a.example/");
        for kind in 0..=255 {
            for fields in [&[][..], &["x"], &["-1", "99999999999", "x", "", "y", "z"]] {
                let m = fields.iter().fold(Msg::new(kind, 1), |m, f| m.with(*f));
                c.tab.hears(m, &mut c.library);
            }
        }
        assert!(c.tab.frame.end() > 0.0);
    }
}
