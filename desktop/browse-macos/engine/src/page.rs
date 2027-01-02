//! One page in a process that can do nothing but compute and use its pipes.

use crate::broker::write_request;
use crate::fetch::{END, MORE};
use crate::wire::Msg;
use kobo_js::date::Zone;
use kobo_page::ask::Ask;
use kobo_page::cookies::Jar;
use kobo_page::fill::Entry;
use kobo_page::live::{Cut, Frames, LivePage, Options, Status};
use kobo_page::net::{Arrival, Head, Net, Rank, Request};
use kobo_page::rect::Rect;
use kobo_page::scene::pictures::Means;
use kobo_page::selection;
use kobo_page::shell::{set_shell, Shell};
use kobo_page::ui::{self, Key, PointerKind};
use kobo_page::Text;
use kobo_paint::raster::{Bands, Painter, Window};
use kobo_paint::scene::TargetKind;
use kobo_paint::{FontBook, Scene};
use mouth::say;
use std::cell::{Cell, RefCell};
use std::collections::{HashSet, VecDeque};
use std::io::{stdin, BufReader};
use std::os::unix::net::UnixStream;
use std::rc::Rc;
use std::sync::mpsc::{channel, Receiver, Sender};
use std::sync::Arc;
use std::time::{Duration, Instant};

#[path = "beat.rs"]
mod beat;
#[path = "behind.rs"]
mod behind;
#[path = "desk.rs"]
mod desk;
#[path = "marks.rs"]
mod marks;
#[path = "mouth.rs"]
mod mouth;
#[path = "photos.rs"]
mod photos;
#[path = "plates.rs"]
mod plates;
#[path = "tiles.rs"]
mod tiles;

/// Bytes for the scripts of a page, and for all else they make.
const HEAP: usize = 512 << 20;
/// Bytes of files of pictures, of decoded ones that are not in sight, of all
/// decoded ones, and of those that were made to fit. A screen with four dots
/// for each of its pixels has 25 MB on it when it is full of photos.
const FILES: usize = 64 << 20;
const KEPT: usize = 64 << 20;
const DECODED: usize = 128 << 20;
const SCALED: usize = 32 << 20;
/// A picture may have no part in what is painted for so many tiles or parts of
/// one, and is still kept in its size for the next that has.
const PARTS: u32 = 240;
/// How much more a Mac paints than a reader, in the same time, before anything
/// that others are seen through is left out.
const PATIENCE: u64 = 6;
/// Threads that decode pictures, if there are as many processors to spare.
const HELPERS: usize = 4;
const BESIDE: usize = 512 << 20;
/// A script that runs for so long is ended.
const LONGEST: Duration = Duration::from_secs(10);
/// A script is put aside after so long, for whoever scrolls or clicks.
const SLICE: Duration = Duration::from_millis(30);
/// Time between two frames that nobody asked for while a page loads.
const LOADING: Duration = Duration::from_millis(100);
/// Scripts that are due go before the painter for no longer than this, which is
/// half a frame. The layout of a large change takes some of it.
const HOLDS: Duration = Duration::from_millis(8);
/// Memory in which nothing is seen of a page that is said nothing about.
const LOOKS: Duration = Duration::from_millis(500);

/// Nobody will send anything any more, and a helper has something ready.
const OVER: u8 = 0;
const READY: u8 = 1;

fn response_head(m: &Msg) -> Head {
    Head {
        status: m.get(1),
        // Complete header pairs may be followed by the HTTP/1
        // reason phrase. Older transports and HTTP/2 omit it.
        reason: if m.fields.len() % 2 == 1 {
            m.text(m.fields.len() - 1)
        } else {
            String::new()
        },
        url: m.text(2),
        headers: m.pairs(4),
    }
}

#[test]
fn status_text_is_optional_and_not_a_header() {
    let m = Msg::new(b'H', 0)
        .num(1)
        .num(201)
        .with("https://example.com/")
        .with("")
        .with("X-Test")
        .with("yes");
    let old = response_head(&m);
    assert!(old.reason.is_empty());
    let head = response_head(&m.with("Unusual"));
    assert_eq!(head.status, 201);
    assert_eq!(head.reason, "Unusual");
    assert_eq!(head.header("x-test"), Some("yes"));
    assert_eq!(head.headers, old.headers);
}

#[test]
fn a_redirect_is_followed_for_the_page_and_for_the_picture_of_its_tab() {
    let mut desk = Desk {
        from: channel().1,
        came: VecDeque::new(),
        text: VecDeque::new(),
        is_whole: true,
        ui: VecDeque::new(),
        open: HashSet::from([7]),
        jar: Jar::read(""),
        reply: None,
        parts: VecDeque::new(),
        asked: 0,
        failed: Vec::new(),
    };
    assert!(desk.waits_for(7) && desk.waits_for(desk::ICON));
    assert!(!desk.waits_for(8));
    // One that leads nowhere is told to the page only if the page asked.
    for id in [desk::ICON, 8, 7] {
        desk.take(Msg::new(crate::broker::REDIRECT, 0).num(id).num(200).num(1));
    }
    assert_eq!(desk.came.len(), 1);
    assert!(matches!(desk.came[0], (7, Arrival::Failed(_))));
    assert!(desk.open.is_empty());
}

struct Desk {
    from: Receiver<Msg>,
    came: VecDeque<(u64, Arrival)>,
    /// More of the page itself, and whether there will be none after that.
    text: VecDeque<Vec<u8>>,
    is_whole: bool,
    ui: VecDeque<Msg>,
    open: HashSet<u64>,
    jar: Jar,
    /// The answer to what was asked of the reader last.
    reply: Option<Msg>,
    /// What the site keeps, as it comes from the broker.
    parts: VecDeque<Msg>,
    asked: usize,
    failed: Vec<String>,
}
impl Desk {
    /// The picture for the tab is asked for beside what the page opens, so it
    /// is never among that.
    fn waits_for(&self, id: u64) -> bool {
        id == desk::ICON || self.open.contains(&id)
    }
    /// No more of the page comes, and none of it is left here.
    fn is_all_read(&self) -> bool {
        self.is_whole && self.text.is_empty()
    }
    fn take(&mut self, m: Msg) {
        match m.kind {
            // A transport asking the page to apply its redirect policy.
            crate::broker::REDIRECT => {
                let id = m.get(0);
                if self.waits_for(id) {
                    match crate::broker::redirect(m) {
                        Ok(head) if head.kind == b'H' => self.take(head),
                        Ok(next) => say(&next),
                        // A tab without its picture is nothing to tell the page.
                        Err(why) => {
                            if self.open.remove(&id) {
                                self.came.push_back((id, Arrival::Failed(why.into())));
                            }
                        }
                    }
                }
            }
            b'H' => {
                let id = m.get(0);
                if id == desk::ICON {
                    if m.get::<u16>(1) < 400 {
                        desk::show_icon(m.bytes(3));
                    }
                    return;
                }
                if !self.open.remove(&id) {
                    return;
                }
                let head = response_head(&m);
                if head.status >= 400 {
                    self.failed.push(format!("{} {}", head.status, head.url));
                }
                self.came.push_back((id, Arrival::Head(head)));
                let mut m = m;
                let body = std::mem::take(&mut m.fields[3]);
                self.came.push_back((id, Arrival::Data(body)));
                self.came.push_back((id, Arrival::Done));
            }
            b'X' => {
                let id = m.get(0);
                if self.open.remove(&id) {
                    self.came.push_back((id, Arrival::Failed(m.text(1))));
                }
            }
            MORE if !self.is_whole => {
                let mut m = m;
                self.text.extend(m.fields.drain(..).next());
            }
            MORE => {}
            END => self.is_whole = true,
            OVER => std::process::exit(0),
            // It has done what it is for: nobody waits any more.
            READY => {}
            b'@' => self.jar = Jar::read(&m.text(0)),
            b'z' => self.reply = Some(m),
            b'l' => self.parts.push_back(m),
            _ => self.ui.push_back(m),
        }
    }
    fn look(&mut self) {
        while let Ok(m) = self.from.try_recv() {
            self.take(m);
        }
    }
    /// Waits for something, but not for longer than this.
    fn wait(&mut self, most: Duration) {
        use std::sync::mpsc::RecvTimeoutError::Disconnected;
        match self.from.recv_timeout(most) {
            Ok(m) => self.take(m),
            // Nobody is there any more who could want this page.
            Err(Disconnected) => std::process::exit(0),
            Err(_) => {}
        }
    }
}

struct Pipe(Rc<RefCell<Desk>>);
impl Net for Pipe {
    fn start(&mut self, id: u64, r: Request) {
        let mut desk = self.0.borrow_mut();
        desk.open.insert(id);
        desk.asked += 1;
        say(&write_request(Msg::new(b'R', 0).num(id), &r));
    }
    fn cancel(&mut self, id: u64) {
        let mut desk = self.0.borrow_mut();
        desk.open.remove(&id);
        desk.came.retain(|c| c.0 != id);
        say(&Msg::new(b'K', 0).num(id));
    }
    fn hurry(&mut self, id: u64, rank: Rank) {
        if self.0.borrow().open.contains(&id) {
            say(&Msg::new(b'P', 0).num(id).num(rank as u8));
        }
    }
    fn poll(&mut self, wait: Duration) -> Option<(u64, Arrival)> {
        let mut desk = self.0.borrow_mut();
        desk.look();
        if desk.came.is_empty() && desk.ui.is_empty() && !wait.is_zero() {
            desk.wait(wait);
        }
        desk.came.pop_front()
    }
    fn busy(&self) -> bool {
        let desk = self.0.borrow();
        !desk.came.is_empty() || !desk.open.is_empty()
    }
    fn can_wait(&self) -> bool {
        true
    }
}
struct Outside {
    desk: Rc<RefCell<Desk>>,
    /// Where commands to draw go, and whether somebody was asked to hear them.
    mouth: Option<UnixStream>,
    is_heard: bool,
}
impl Shell for Outside {
    fn alert(&mut self, message: &str) {
        say(&Msg::new(b'A', 0).with("alert").with(message));
    }
    fn confirm(&mut self, message: &str) -> bool {
        let m = self.asks_reader(Msg::new(b'A', 0).with("confirm").with(message));
        m.get::<u8>(0) == 1
    }
    fn prompt(&mut self, message: &str, preset: &str) -> Option<String> {
        let m = Msg::new(b'A', 0).with("prompt").with(message);
        let m = self.asks_reader(m.with(preset));
        (m.get::<u8>(0) == 1).then(|| m.text(1))
    }
    fn sockets(&mut self) -> bool {
        true
    }
    fn sound(&mut self) -> bool {
        true
    }
    fn films(&mut self) -> bool {
        true
    }
    fn may_fill(&mut self) -> bool {
        true
    }
    fn fill(&mut self, on: bool) {
        say(&Msg::new(b'F', 0).num(u8::from(on)));
    }
    fn draws_for_pages(&mut self) -> bool {
        self.mouth.is_some()
    }
    fn shows_drawings(&mut self) -> bool {
        // Only the Mac can display an IOSurface. Other windows receive the
        // WebGL pixels in the page tiles through the usual picture path.
        cfg!(target_os = "macos")
    }
    fn shows_drawing(&mut self, node: u32, surface: u32, [w, h]: [u32; 2], is_whole: bool) {
        let m = Msg::new(b'a', 0).num(node).with("surface").num(surface);
        say(&m.num(w).num(h).num(u8::from(is_whole)));
    }
    fn draws(&mut self, commands: &[u8], asks: bool) -> Option<Vec<u8>> {
        if !std::mem::replace(&mut self.is_heard, true) {
            say(&Msg::new(b'3', 0));
        }
        let mouth = self.mouth.as_mut()?;
        let said = crate::hand::asks(mouth, commands, asks);
        if said.is_none() {
            self.mouth = None;
        }
        said
    }
    fn cookies(&mut self, url: &str) -> String {
        let mut desk = self.desk.borrow_mut();
        desk.look();
        desk.jar.get(url, true)
    }
    fn set_cookie(&mut self, url: &str, line: &str) {
        self.desk.borrow_mut().jar.set(url, line, true);
        say(&Msg::new(b'J', 0).with(url).with(line));
    }
    fn stored(&mut self, session: bool, origin: &str) -> Vec<(Text, Text)> {
        let mut desk = self.desk.borrow_mut();
        desk.look();
        desk.parts.clear();
        say(&Msg::new(b'Q', 0).num(u8::from(session)).with(origin));
        let (start, mut all) = (Instant::now(), Vec::new());
        while start.elapsed() < Duration::from_secs(5) {
            let Some(m) = desk.parts.pop_front() else {
                desk.wait(Duration::from_millis(100));
                continue;
            };
            let pairs = m.fields.get(1..).unwrap_or(&[]).chunks_exact(2);
            all.extend(pairs.map(|p| (units(&p[0]), units(&p[1]))));
            if m.get::<u8>(0) == 0 {
                break;
            }
        }
        all
    }
    fn store(&mut self, session: bool, origin: &str, key: Option<&Text>, value: Option<&Text>) {
        let mut m = Msg::new(b'Y', 0).num(u8::from(session)).with(origin);
        for t in [key, value].into_iter().flatten() {
            m = m.with(t.units().flat_map(u16::to_be_bytes).collect::<Vec<u8>>());
        }
        say(&m);
    }
}
impl Outside {
    /// The page stands still until the reader has answered, however long that
    /// takes. When the tab is closed, this process ends with it.
    fn asks_reader(&mut self, m: Msg) -> Msg {
        let mut desk = self.desk.borrow_mut();
        desk.reply = None;
        say(&m);
        loop {
            match desk.reply.take() {
                Some(m) if m.kind == b'z' => return m,
                _ => desk.wait(Duration::from_secs(1)),
            }
        }
    }
}
fn units(bytes: &[u8]) -> Text {
    let pairs = bytes.chunks_exact(2);
    Text::from_units(pairs.map(|b| u16::from_be_bytes([b[0], b[1]])).collect())
}

/// What the thread of the page has used of a processor. Helpers work at the
/// same time, and theirs would count as whatever the page does meanwhile.
fn used() -> f64 {
    clock(nix::time::ClockId::CLOCK_THREAD_CPUTIME_ID)
}
fn clock(id: nix::time::ClockId) -> f64 {
    nix::time::clock_gettime(id).map_or(0.0, |t| Duration::from(t).as_secs_f64())
}

struct View {
    p: LivePage,
    desk: Rc<RefCell<Desk>>,
    painter: Painter,
    scene: Option<Rc<Scene>>,
    bands: Bands,
    size: [u32; 2],
    scale: f32,
    top: f32,
    /// What it was made from, and when it was looked at.
    version: u64,
    looked: Instant,
    /// When what has changed is to be looked at.
    due: Option<Instant>,
    painted: Instant,
    took: Duration,
    /// And how long the last picture of it took to paint.
    laid: Duration,
    /// Since when scripts go before the painter.
    held: Option<Instant>,
    /// Something somebody did wants a new picture.
    touched: bool,
    /// The same picture from another place is enough.
    moved: bool,
    shown: bool,
    title: String,
    address: String,
    /// Its own steps: which of them it is at, and how many there are.
    steps: (usize, usize),
    cursor: (u8, String),
    /// The first button is held, so what the page shows may follow the mouse.
    drags: bool,
    /// Marked text in the window.
    marks: Vec<Rect>,
    /// What was marked when it was looked at last. Scripts mark text as well.
    /// In the page, and in the field with the focus.
    chosen: [Option<[(u32, u32); 2]>; 2],
    tiles: tiles::Tiles,
    photos: photos::Photos,
    behind: behind::Behind,
    beat: beat::Beat,
    finding: desk::Finding,
    /// Where the click that was made last wants the next page.
    place: Option<(desk::Place, Instant)>,
    /// Address and title of a window that the page has opened over itself.
    over: Option<(String, String)>,
    has_icon: bool,
    logins: bool,
    login: Login,
    /// Pictures have come since the window was told of any.
    news: bool,
    numbers: Numbers,
}
/// Where the time goes, in seconds of the processor and of the clock.
#[derive(Default)]
struct Numbers {
    begun: Option<Instant>,
    first: f64,
    loaded: f64,
    rest: f64,
    scripts: f64,
    layout: f64,
    paint: f64,
    /// The longest that scripts had to wait for the painter, by the clock.
    stood: f64,
    frames: u32,
    longest: f64,
    heap: usize,
    cuts: Vec<String>,
    /// How often there was more to do, only the network to wait for, a time to
    /// wait for, and nothing.
    turns: [u32; 4],
}

pub fn run() {
    let has_av1 = std::env::var(crate::broker::AV1).is_ok_and(|v| v == "1");
    kobo_page::sound::has_av1(has_av1);
    let (to, from) = channel();
    let ready = to.clone();
    crate::board::comes_from(crate::hand::taken(std::env::args().nth(3)));
    // Both have names, as those are the threads without which there is no page.
    let ear = std::thread::Builder::new().name("ear".into());
    let ear = ear.spawn(move || {
        let mut pipe = BufReader::with_capacity(1 << 20, stdin());
        while let Ok(m) = Msg::read(&mut pipe) {
            // While the page is at work its tiles go on.
            if m.kind == crate::board::KIND {
                crate::board::hears(&m);
                continue;
            }
            if to.send(m).is_err() {
                return;
            }
        }
        // The helpers can still send, so it has to be said.
        let _ = to.send(Msg::new(OVER, 0));
    });
    if ear.is_err() {
        std::process::exit(1);
    }
    // Deep pages need a deep stack, and that of a thread can be chosen.
    let page = std::thread::Builder::new().name("page".into());
    let page = page.stack_size(64 << 20);
    let page = page.spawn(move || live(from, ready));
    let done = page.map(std::thread::JoinHandle::join);
    mouth::is_heard();
    std::process::exit(i32::from(!matches!(done, Ok(Ok(())))));
}

/// One with the room that a computer has.
fn painter() -> Painter {
    let mut painter = Painter::with_drawings(Box::new(crate::pictures::Pens::new()));
    painter.set_room(SCALED);
    painter.set_stay(PARTS);
    painter.set_patience(PATIENCE);
    painter
}

fn live(from: Receiver<Msg>, ready: Sender<Msg>) {
    let Ok(first) = from.recv() else { return };
    let begun = Instant::now();
    let has = |name: &str| first.pairs(7).iter().any(|h| h.0 == name);
    let is_hidden = has(crate::broker::HIDDEN);
    let goes_on = has(crate::broker::GOES_ON);
    crate::haste::is_looked_at(!is_hidden);
    let (w, h, scale): (u32, u32, f64) = (first.get(0), first.get(1), first.get(2));
    let (w, h) = (w.clamp(200, 6000), h.clamp(200, 6000));
    let scale = if scale > 0.2 { scale.min(4.0) } else { 2.0 };
    let desk = Rc::new(RefCell::new(Desk {
        from,
        came: VecDeque::new(),
        text: VecDeque::new(),
        is_whole: !goes_on,
        ui: VecDeque::new(),
        open: HashSet::new(),
        jar: Jar::read(&first.text(6)),
        reply: None,
        parts: VecDeque::new(),
        asked: 0,
        failed: Vec::new(),
    }));
    let url = first.text(3);
    let headers = first.pairs(7);
    let options = Options {
        width: w,
        height: h,
        scale,
        grey: 0,
        heap: HEAP,
        beside: BESIDE,
        patience: LONGEST,
        slice: Some(SLICE),
        frame: beat::Beat::default().every,
        user_agent: crate::agent::of(
            &kobo_page::url::Url::parse(&url, None).map_or(String::new(), |u| u.hostname()),
        )
        .into(),
        desk: true,
        platform: "MacIntel".into(),
        zone: Rc::new(Zone::system()),
        zone_data: |name| std::fs::read(format!("/usr/share/zoneinfo/{name}")).ok(),
        hyphens: Some(Rc::new(crate::words::of_language)),
        book: Some(Rc::new(
            FontBook::new().with_pictures(Rc::new(crate::emoji::Emoji::default())),
        )),
        frames: Frames::Seen,
        early: true,
        draws_often: true,
        ahead: 1,
        // So that one can sign in with another site.
        popups: true,
        closes_ads: headers.iter().any(|h| h.0 == crate::broker::WITHOUT_ADS),
        shows_windows: true,
        moves: headers.iter().all(|h| h.0 != crate::broker::STILL),
        glides: headers.iter().all(|h| h.0 != crate::broker::STILL),
        preloads: true,
        // Neither desktop host pulls samples from the page process yet.
        offline_audio_only: true,
        keeps_scripts: true,
        headers: headers.clone(),
        ..Options::default()
    };
    let mut p = LivePage::new(&url, options, Box::new(Pipe(desk.clone())));
    set_shell(
        &mut p.vm,
        Box::new(Outside {
            desk: desk.clone(),
            mouth: crate::hand::taken(std::env::args().nth(2)),
            is_heard: false,
        }),
    );
    p.set_decoder(Box::new(crate::pictures::Files));
    // One processor is for the page.
    let more = std::thread::available_parallelism().map_or(0, |n| n.get() - 1);
    p.set_picture_means(Means {
        helpers: more.min(HELPERS),
        decode: |file, need, greys| {
            crate::haste::is_as_the_page();
            kobo_paint::files::decode_loose(file, need, greys)
        },
        moves: kobo_paint::files::frames,
        wake: Arc::new(move || _ = ready.send(Msg::new(READY, 0))),
        files: FILES,
        kept: KEPT,
        most: DECODED,
    });
    if headers.iter().any(|h| h.0 == crate::broker::LOUD) {
        kobo_page::sound::trust(&mut p.vm);
    }
    if is_hidden {
        // Before its scripts begin, which may not play or move then.
        let _ = kobo_page::ui::set_hidden(&mut p.vm, true);
    }
    if let Some((_, kind)) = headers
        .iter()
        .find(|h| h.0.eq_ignore_ascii_case("content-type"))
    {
        p.set_type(kind);
    }
    let mut v = View {
        p,
        desk,
        painter: painter(),
        scene: None,
        bands: Bands::default(),
        size: [w, h],
        scale: scale as f32,
        top: 0.0,
        version: 0,
        looked: begun,
        due: None,
        painted: begun,
        held: None,
        took: Duration::ZERO,
        laid: Duration::ZERO,
        touched: false,
        moved: false,
        shown: false,
        title: String::new(),
        address: url,
        steps: (0, 0),
        cursor: (0, String::new()),
        drags: false,
        marks: Vec::new(),
        chosen: [None; 2],
        tiles: tiles::Tiles::default(),
        photos: photos::Photos::default(),
        behind: behind::Behind::from_the_start(is_hidden),
        beat: beat::Beat::default(),
        finding: desk::Finding::default(),
        place: None,
        over: None,
        has_icon: false,
        logins: headers.iter().any(|h| h.0 == ":logins"),
        login: Login::default(),
        news: false,
        numbers: Numbers {
            begun: Some(begun),
            ..Numbers::default()
        },
    };
    let before = used();
    v.p.read_bytes(first.bytes(5));
    if !goes_on {
        v.p.end();
    }
    v.numbers.scripts += used() - before;
    v.tell_loading(true);
    let mut loading = true;
    let mut is_read = !goes_on;
    loop {
        v.hears();
        let before = used();
        let more = std::mem::take(&mut v.desk.borrow_mut().text);
        for bytes in more {
            v.p.read_bytes(&bytes);
        }
        // A script in what was just read may have waited for something, and the
        // rest of the page has come meanwhile. That is read before it ends.
        if !is_read && v.desk.borrow().is_all_read() {
            is_read = true;
            v.p.end();
        }
        // What moves has a clock of its own, so this waits for the next of it.
        let status = v.p.step(Duration::from_millis(10));
        v.keeps_step();
        let took = used() - before;
        v.numbers.scripts += took;
        v.numbers.turns[match status {
            Status::Busy => 0,
            Status::Waiting => 1,
            Status::Until(_) => 2,
            Status::Idle | Status::Stopped => 3,
        }] += 1;
        v.numbers.longest = v.numbers.longest.max(took);
        v.numbers.heap = v.numbers.heap.max(v.p.vm.heap_bytes());
        v.asks();
        // What a page does right after a frame is mostly part of the same
        // change, so it has its turn before the pixels are made.
        let now = Instant::now();
        let first = v.shown && !v.touched && !v.moved && v.p.has_due();
        let held = first.then(|| *v.held.get_or_insert(now));
        let laid = v.numbers.layout;
        v.plays_pictures();
        if held.is_none_or(|h| now - h > HOLDS) {
            v.shows(status);
            v.held = None;
        }
        v.looks_for_logins();
        v.paints_ahead();
        v.looks_whether_it_rests();
        let stood = now.elapsed().as_secs_f64() - (v.numbers.layout - laid);
        v.numbers.stood = v.numbers.stood.max(stood);
        let all = v.p.loading();
        let rests = all.loaded && !v.desk.borrow().open.iter().any(|_| true);
        if all.loaded && v.numbers.loaded == 0.0 {
            v.numbers.loaded = begun.elapsed().as_secs_f64();
        }
        let quiet = is_read && (rests || matches!(status, Status::Idle | Status::Stopped));
        if loading && quiet && v.shown {
            loading = false;
            v.numbers.rest = begun.elapsed().as_secs_f64();
            v.tell_loading(false);
            v.wants_icon();
        }
        let mut desk = v.desk.borrow_mut();
        if !desk.ui.is_empty()
            || !desk.came.is_empty()
            || !desk.text.is_empty()
            || desk.is_whole != is_read
            || (!v.behind.rests()
                && (v.touched || (v.moved && !v.photos.holds()) || v.tiles.has_more()))
        {
            continue;
        }
        let due = v.due.into_iter().chain(v.photos.next).min();
        let due = due.map(|at| at.saturating_duration_since(Instant::now()));
        let most = due.map_or(LOOKS, |left| left.min(LOOKS));
        match status {
            Status::Busy | Status::Waiting => {}
            Status::Until(at) => {
                let left = at.saturating_duration_since(Instant::now());
                desk.wait(left.min(most));
            }
            Status::Idle | Status::Stopped => desk.wait(most),
        }
    }
}

impl View {
    /// Has the next frame begin with the display.
    fn keeps_step(&mut self) {
        let p = self.p.page();
        if let Some(right) = p.tasks.last_frame.and_then(|t| self.beat.puts_right(t)) {
            p.tasks.last_frame = Some(right);
        }
    }
    fn tell_loading(&self, on: bool) {
        say(&Msg::new(b'L', 0).num(u8::from(on)));
    }
    /// Does what the window has sent.
    fn hears(&mut self) {
        loop {
            self.desk.borrow_mut().look();
            tiles::only_the_last(&mut self.desk.borrow_mut().ui);
            let Some(m) = self.desk.borrow_mut().ui.pop_front() else {
                return;
            };
            let at = (m.get::<f64>(0), m.get::<f64>(1));
            match m.kind {
                b'r' => {
                    let size = [
                        m.get::<u32>(0).clamp(200, 6000),
                        m.get::<u32>(1).clamp(200, 6000),
                    ];
                    let scale: f64 = m.get(2);
                    self.size = size;
                    self.scale = scale.clamp(0.25, 6.0) as f32;
                    self.p.resize(size[0], size[1], f64::from(self.scale));
                    self.touched = true;
                }
                b's' => {
                    let by: f32 = m.get(1);
                    let to = if m.get::<u8>(0) == 1 {
                        self.top + by
                    } else {
                        by
                    };
                    self.go_to(to);
                }
                b'w' => {
                    let by = (m.get::<f64>(2), m.get::<f64>(3));
                    self.on_page(move |vm| {
                        let Some(n) = under(vm, at) else {
                            return Ok(());
                        };
                        if ui::wheel(vm, n, at, by)? {
                            kobo_page::boxes::scroll::by_wheel(vm, n, by);
                        }
                        Ok(())
                    });
                    self.moved = true;
                    self.tiles.is_asked();
                    // Something in the page may have moved instead of it.
                    self.touched |= self.tiles.on;
                }
                b'm' => {
                    self.on_page(move |vm| {
                        let id = ui::new_pointer(vm, PointerKind::Mouse);
                        let n = under(vm, at);
                        ui::pointer_move(vm, id, n, at)
                    });
                    self.moved |= self.drags;
                    self.points(at);
                }
                crate::logins::KIND if self.logins && self.over.is_none() => {
                    self.on_page(move |vm| crate::logins::fill(vm, &m).map(|_| ()));
                    self.touched = true;
                }
                b'd' | b'u' => {
                    let down = m.kind == b'd';
                    let button = m.get::<i32>(3).clamp(0, 4);
                    let held = m.text(4);
                    let is_first = button == 0;
                    self.drags = down && is_first;
                    let keys = desk::held_keys(&held);
                    let login = self.logins
                        && m.bytes(5) == b"1"
                        && self.over.is_none()
                        && !down
                        && is_first
                        && held.is_empty();
                    let since = self.login.tried.clone();
                    self.on_page(move |vm| {
                        for k in &keys {
                            ui::key_down(vm, k, false)?;
                        }
                        let id = ui::new_pointer(vm, PointerKind::Mouse);
                        let n = under(vm, at);
                        ui::pointer_move(vm, id, n, at)?;
                        if down {
                            ui::pointer_down(vm, id, button)?;
                        } else {
                            if let Some(n) = n.filter(|_| login) {
                                tried(&since, crate::logins::attempt(vm, Some(n)));
                            }
                            ui::pointer_up(vm, id, button)?;
                            if login {
                                if let Some(m) = crate::logins::offer(vm) {
                                    say(&m);
                                }
                            }
                        }
                        for k in keys.iter().rev() {
                            ui::key_up(vm, k)?;
                        }
                        Ok(())
                    });
                    self.button(down, at, button, &held);
                    self.touched = true;
                }
                b'k' => {
                    let name = m.text(0);
                    let mut letters = name.chars();
                    let key = match (letters.next(), letters.next()) {
                        (Some(c), None) => Key::letter(c),
                        _ => Key::named(&name),
                    };
                    let held = m.text(1);
                    let with = desk::held_keys(&held);
                    let login = self.logins && m.bytes(2) == b"1" && self.over.is_none();
                    let enter = login && name == "Enter" && held.is_empty();
                    let since = self.login.tried.clone();
                    let is_left = Rc::new(Cell::new(false));
                    let told = is_left.clone();
                    let (page, all) = (f64::from(self.size[1]) * 0.875, 1e9);
                    let by = match (&*name, held.contains('m'), held.contains('s')) {
                        ("ArrowUp", false, _) => -40.0,
                        ("ArrowDown", false, _) => 40.0,
                        ("PageUp", ..) | (" ", false, true) => -page,
                        ("PageDown", ..) | (" ", false, false) => page,
                        ("Home", ..) | ("ArrowUp", true, _) => -all,
                        ("End", ..) | ("ArrowDown", true, _) => all,
                        _ => 0.0,
                    };
                    self.on_page(move |vm| {
                        for w in &with {
                            ui::key_down(vm, w, false)?;
                        }
                        if enter {
                            tried(&since, crate::logins::attempt(vm, None));
                        }
                        told.set(kobo_page::typing::press(vm, &key, false)?);
                        ui::key_up(vm, &key)?;
                        for w in with.iter().rev() {
                            ui::key_up(vm, w)?;
                        }
                        if told.get() && by != 0.0 {
                            let doc = kobo_page::page::page(vm).doc();
                            let from = kobo_page::focus::focused(kobo_page::page::page(vm))
                                .or_else(|| kobo_page::page::page(vm).dom.document_element(doc));
                            if let Some(n) = from {
                                kobo_page::boxes::scroll::by_wheel(vm, n, (0.0, by));
                            }
                        }
                        Ok(())
                    });
                    self.moved = true;
                    self.touched = true;
                }
                b't' => {
                    let text = m.text(0);
                    self.on_page(move |vm| ui::type_text(vm, &text));
                    self.touched = true;
                }
                b'p' => {
                    self.p.fill(m.get(0), &Entry::Checked(true));
                    self.touched = true;
                }
                b'?' => {
                    let shared = self.p.share_location(&m.text(1), &m.text(2));
                    say(&Msg::new(b'E', 0).with(m.bytes(0)).num(u8::from(shared)));
                }
                b'e' => {
                    let (Ok(said) | Err(said)) = self.p.eval(&m.text(1));
                    say(&Msg::new(b'E', 0).with(m.bytes(0)).with(said));
                }
                b'v' => self.picture_of(m.bytes(0), m.get(1), m.get(2)),
                b'q' => self.tell_numbers(m.bytes(0)),
                _ => {
                    if !self.hears_of_desk(&m) {
                        self.hears_of_tiles(&m);
                    }
                }
            }
        }
    }
    fn on_page(&mut self, what: impl FnOnce(&mut kobo_js::Vm) -> kobo_js::Res<()> + 'static) {
        self.p.later(move |p| {
            p.act(what);
        });
    }
    /// Whether the page asks for a password, now that somebody has sent one or
    /// that it has just come, and whether another field has the focus.
    fn looks_for_logins(&mut self) {
        if !self.logins || self.over.is_some() || !self.shown {
            return;
        }
        if self.login.looked.is_some_and(|l| l.elapsed() < LOGINS) {
            return;
        }
        self.login.looked = Some(Instant::now());
        let begun = self.numbers.begun.map_or(LOGIN_STAYS, |b| b.elapsed());
        let tried = self.login.tried.get().map(|t| t.elapsed());
        if tried.is_some_and(|t| t > LOGIN_STAYS) {
            self.login.tried.set(None);
        }
        // Many hide the form while they ask their server, and show it again if
        // that said no.
        let since = self.login.gone.map_or(begun, |g| g.elapsed());
        let is_new = !self.login.is_known && since < LOGIN_STAYS / 4;
        if tried.is_some() || is_new {
            let asks = self.p.act(|vm| Ok(crate::logins::asks(vm)));
            match (asks.unwrap_or(true), tried) {
                (false, Some(_)) => {
                    self.login.tried.set(None);
                    self.login.gone = Some(Instant::now());
                    self.login.is_known = false;
                    say(&Msg::new(crate::logins::KIND, 0)
                        .with("gone")
                        .with("")
                        .with(""));
                }
                (true, None) => say(&Msg::new(crate::logins::KIND, 0)
                    .with("again")
                    .with("")
                    .with("")),
                _ => {}
            }
            self.login.is_known |= asks == Some(true);
        }
        let focused = self.p.act(|vm| Ok(crate::logins::focused(vm)));
        let focused = focused.unwrap_or(0);
        if std::mem::replace(&mut self.login.focused, focused) != focused && focused != 0 {
            if let Some(m) = self.p.act(|vm| Ok(crate::logins::offer(vm))).flatten() {
                say(&m);
            }
        }
    }
    fn go_to(&mut self, to: f32) {
        let high = self.scene.as_ref().map_or(0.0, |s| s.size[1]);
        let to = to.min(high - self.size[1] as f32).max(0.0);
        if to != self.top {
            self.top = to;
            self.moved = true;
            self.tiles.goes_to(to);
            self.p.scrolled_to(0.0, to.into());
        }
    }
    /// What the mouse is over, for its shape and the line that says where a
    /// link leads.
    fn points(&mut self, at: (f64, f64)) {
        let Some(scene) = self.scene.clone() else {
            return;
        };
        let (x, y) = (at.0 as f32, at.1 as f32);
        let hit = scene.targets.iter().rev().find(|t| {
            let stuck = t
                .stick
                .map_or(0.0, |s| s.moved(self.top, self.top + self.size[1] as f32));
            let top = if t.fixed { y } else { y + self.top - stuck };
            let [l, u] = t.rect.at;
            x >= l && x < l + t.rect.size[0] && top >= u && top < u + t.rect.size[1]
        });
        let cursor = match hit {
            None => (0, String::new()),
            Some(t) => {
                let kind = if t.kind == TargetKind::Entry { 2 } else { 1 };
                (kind, self.p.link(t.node).map_or(String::new(), |l| l.0))
            }
        };
        if cursor != self.cursor {
            say(&Msg::new(b'C', 0).num(cursor.0).with(&*cursor.1));
            self.cursor = cursor;
        }
    }

    /// What the page wants of the window.
    fn asks(&mut self) {
        let mut address = None;
        for ask in self.p.asks() {
            match ask {
                Ask::Go(to) => self.goes(to),
                Ask::Reload => say(&Msg::new(b'V', 0).with("reload")),
                Ask::Travel(by) => say(&Msg::new(b'V', 0).with("travel").num(by)),
                Ask::Copy(text) => say(&Msg::new(b'B', 0).with(text)),
                Ask::Address(url) => address = Some(url),
                Ask::Scroll(_, y) => {
                    // The page knows already, so it is not told again.
                    self.top = y as f32;
                    self.moved = true;
                    self.tiles.goes_to(self.top);
                }
                Ask::Picker(node) => self.offers(node.raw()),
                other => self.wants(other),
            }
        }
        if let Some(to) = self.p.moved_to() {
            self.tiles.goes_by(to as f32 - self.top);
            self.top = to as f32;
            self.moved = true;
        }
        for cut in self.p.news() {
            let said = match cut {
                Cut::TooLong(t) => format!("a script was ended after {:.0} s", t.as_secs_f64()),
                Cut::OffForTime => "scripts are off: they took too long".into(),
                Cut::OffForMemory => "scripts are off: they need too much memory".into(),
                Cut::OffForError(e) => format!("scripts are off: {e}"),
            };
            self.numbers.cuts.push(said);
        }
        self.is_at(address);
        self.tells_window();
        let title = self.p.title().unwrap_or_default();
        if title != self.title {
            say(&Msg::new(b'T', 0).with(&*title));
            self.title = title;
        }
    }
    /// The page may have made steps of its own. The window goes back through
    /// those as through pages.
    fn is_at(&mut self, url: Option<String>) {
        let (at, all) = match self.p.is_aside() {
            true => self.steps,
            false => { self.p.act(|vm| Ok(kobo_page::location::inside(vm))) }.unwrap_or(self.steps),
        };
        let url = url.unwrap_or_else(|| self.address.clone());
        if url != self.address || (at, all) != self.steps {
            let mut m = Msg::new(b'U', 0).with(&*url).num(at).num(all);
            // Several steps may have been made since the last look.
            let from = self.steps.0 + 1;
            if at > from {
                let act = |vm: &mut kobo_js::Vm| Ok(kobo_page::location::passed(vm, from, at));
                let passed = self.p.act(act).unwrap_or_default();
                m = passed.into_iter().fold(m, Msg::with);
            }
            say(&m);
            (self.address, self.steps) = (url, (at, all));
        }
    }
    /// Paints when there is something new to see.
    fn shows(&mut self, status: Status) {
        if !self.shown {
            // Only the page knows. Until it has said so its scripts are held
            // back, so drawing it before would leave them waiting for ever.
            if self.p.is_aside() || !self.p.first_screen() {
                return;
            }
        } else if self.behind.rests() {
            self.due = None;
            return;
        } else if self.p.is_aside() && !self.moved {
            return;
        }
        let asked = self.touched || !self.shown;
        // One that takes long to lay out is not laid out all the time.
        // Scripts move things too, a step with each frame they ask for.
        let moves = self.p.is_moving() || self.p.page().tasks.wants_frame();
        let pause = if moves {
            // The frames of the page keep the time. A second clock as fast as
            // theirs would miss some of them.
            self.beat.every / 3
        } else if self.p.loading().loaded {
            self.beat.every
        } else {
            LOADING
        };
        // What moves is worth more of the time, as each frame left out is seen,
        // but no more than half of it.
        let pause = pause.max(match moves {
            true => self.took + self.laid,
            false => self.took * 3,
        });
        // From when it was last looked at: one that then looks as it did is not
        // painted, and is not laid out again at once for that either.
        let last = self.painted.max(self.looked);
        let is_due = asked || last.elapsed() > pause;
        let version = self.p.page().dom.version;
        // One that only has a timer ticking looks as it did nearly always, and
        // a long page takes long to be put together.
        let looks = LOOKS.max(self.took * 25);
        let is_new = version != self.version
            || self.p.pictures().0
            || (self.looked.elapsed() > looks && !matches!(status, Status::Idle | Status::Stopped));
        self.due = (is_new && !self.p.is_aside()).then(|| last + pause);
        if is_due && (asked || is_new) && !self.p.is_aside() {
            self.update_scene(version, asked);
        }
        if let Some(at) = self.zones_due() {
            self.moved |= at <= Instant::now();
            self.due = Some(self.due.map_or(at, |d| d.min(at)));
        }
        let chosen = self.p.act(|vm| {
            let text = selection::ordered(vm).map(|(a, b)| [a, b].map(|p| (p.0.raw(), p.1)));
            Ok([text, marks::typed(vm)].map(|c| c.filter(|c| c[0] != c[1])))
        });
        let chosen = chosen.unwrap_or_default();
        self.moved |= std::mem::replace(&mut self.chosen, chosen) != chosen;
        if (self.moved || !self.shown) && self.tiles.on {
            if !self.waits_for_pictures() {
                let news = std::mem::take(&mut self.news);
                let start = Instant::now();
                self.lays(news);
                self.laid = start.elapsed();
            }
        } else if self.moved || !self.shown {
            self.paint();
        }
    }
    fn update_scene(&mut self, version: u64, asked: bool) {
        self.due = None;
        let (start, before) = (Instant::now(), used());
        self.looked = start;
        self.version = version;
        let news = self.p.pictures().0;
        // Nothing but what moves is made anew while that is all there is.
        let moved = self.scene.clone().filter(|_| !asked && !news);
        let moved = moved.and_then(|last| self.p.scene_after(&last));
        let scene = moved.or_else(|| self.p.scene());
        self.numbers.layout += used() - before;
        self.took = start.elapsed();
        if let Some(scene) = scene {
            let same = self.scene.as_ref().is_some_and(|s| *s == scene) && !self.p.pictures().0;
            self.news |= news;
            if !same || (news && self.tiles.on) {
                self.bands = Bands::of(&scene);
                self.scene = Some(scene);
                self.moved = true;
            } else {
                self.refresh_lock();
                self.moved |= self.touched;
            }
        }
        self.touched = false;
    }
    fn paint(&mut self) {
        let before = used();
        let Some(mut scene) = self.scene.clone() else {
            return;
        };
        let high = self.size[1] as f32;
        self.top = self.top.min(scene.size[1] - high).max(0.0);
        self.p.develop_all(&mut scene, self.top, self.top + high);
        self.scene = Some(scene.clone());
        self.marks = match self.p.is_aside() {
            true => Vec::new(),
            false => self.p.act(|vm| Ok(marks::marked(vm))).unwrap_or_default(),
        };
        let pixels = self.pixels(&scene, self.top, self.size[1], true);
        self.numbers.paint += used() - before;
        self.numbers.frames += 1;
        if !self.shown {
            self.numbers.first = self
                .numbers
                .begun
                .map_or(0.0, |b| b.elapsed().as_secs_f64());
        }
        (self.moved, self.shown) = (false, true);
        self.painted = Instant::now();
        let m = Msg::new(b'F', 0)
            .num(self.top)
            .num(scene.size[1])
            .num(pixels.0)
            .num(pixels.1)
            .num(self.scale);
        mouth::frame(&m, pixels.2);
    }
    fn pixels(&mut self, scene: &Scene, top: f32, high: u32, fixed: bool) -> (u32, u32, Vec<u8>) {
        let dots = |css: u32| (css as f32 * self.scale).round() as u32;
        let window = Window {
            top,
            width: dots(self.size[0]),
            height: dots(high),
            scale: self.scale,
            fixed,
            stuck: fixed,
            color: true,
        };
        let fonts = self.p.fonts();
        let mut p = self.painter.paint(scene, &self.bands, &fonts, window);
        // Marked text has a blue ground, as everywhere on this computer.
        // Two parts of a line may share a dot, which is not made darker twice.
        let mut before = [0; 3];
        for r in &self.marks {
            let at =
                |v: f64, most: u32| (v * f64::from(self.scale)).clamp(0.0, most.into()) as usize;
            let (l, u) = (at(r.x, p.width), at(r.y, p.height));
            let (e, d) = (at(r.x + r.width, p.width), at(r.y + r.height, p.height));
            let l = if before[..2] == [u, d] && l < before[2] && e > before[2] {
                before[2]
            } else {
                l
            };
            before = [u, d, e];
            let row = p.width as usize * 3;
            for line in p.data.chunks_exact_mut(row).take(d).skip(u) {
                for dot in line[l * 3..e.max(l) * 3].chunks_exact_mut(3) {
                    for (c, blue) in dot.iter_mut().zip([0u16, 122, 255]) {
                        *c = ((u16::from(*c) * 178 + blue * 77) / 255) as u8;
                    }
                }
            }
        }
        (p.width, p.height, p.data)
    }
    /// A picture of any part of the page, for whoever compares. What the window
    /// asks for has a number, which goes back with the answer: it may have gone
    /// on to another page.
    fn picture_of(&mut self, number: &[u8], top: f32, high: u32) {
        // Editing a stylesheet can change the picture without changing the
        // DOM version. An explicit capture cannot wait for the next frame.
        if self.scene.is_some() && !self.p.is_aside() {
            let version = self.p.page().dom.version;
            self.update_scene(version, true);
        }
        // A page with only a root background may never trigger first_screen.
        // For an explicit capture, lay out the loaded page without telling
        // the window that it has shown a first frame.
        let mut scene = match self.scene.clone() {
            Some(scene) => scene,
            None if !self.p.is_aside() && self.p.loading().loaded => {
                let Some(scene) = self.p.scene() else {
                    return say(&Msg::new(b'E', 0).with(number));
                };
                self.bands = Bands::of(&scene);
                scene
            }
            None => return say(&Msg::new(b'E', 0).with(number)),
        };
        let high = high.clamp(1, 6000);
        self.p.develop_all(&mut scene, top, top + high as f32);
        self.photos.forget();
        self.marks.clear();
        let (w, h, data) = self.pixels(&scene, top, high, true);
        mouth::frame(&Msg::new(b'E', 0).with(number).num(w).num(h), data);
    }
    fn tell_numbers(&mut self, number: &[u8]) {
        let usage = nix::sys::resource::getrusage(nix::sys::resource::UsageWho::RUSAGE_SELF);
        let peak = usage.map_or(0, |u| u.max_rss());
        #[cfg(target_os = "linux")]
        let peak = peak.saturating_mul(1024);
        let n = &self.numbers;
        let high = self.scene.as_ref().map_or(0.0, |s| s.size[1]);
        let mut m = Msg::new(b'S', 0).with(number);
        for (name, value) in [
            ("first", n.first),
            ("loaded", n.loaded),
            ("rest", n.rest),
            ("scripts", n.scripts),
            ("layout", n.layout),
            ("paint", n.paint),
            ("stood", n.stood),
            ("frames", n.frames.into()),
            ("longest", n.longest),
            ("heap", n.heap as f64),
            ("peak", peak as f64),
            (
                "processor",
                clock(nix::time::ClockId::CLOCK_PROCESS_CPUTIME_ID),
            ),
            ("high", high.into()),
        ] {
            m = m.with(name).num(value);
        }
        m = m.with("turns").with(format!("{:?}", n.turns));
        m = m.with("cuts").with(n.cuts.join("; "));
        m = m.with("title").with(&*self.title);
        let desk = self.desk.borrow();
        m = m.with("failed").with(
            desk.failed
                .iter()
                .take(60)
                .cloned()
                .collect::<Vec<_>>()
                .join("\n"),
        );
        m = m.with("open").num(desk.open.len());
        drop(desk);
        let console: Vec<String> = { self.p.page().console.iter().take(200) }
            .map(|l| l.chars().take(400).collect())
            .collect();
        say(&m.with("console").with(console.join("\n")));
    }
}

/// How often it is looked whether a page asks for a password, and for how long
/// after one was sent.
const LOGINS: Duration = Duration::from_millis(300);
const LOGIN_STAYS: Duration = Duration::from_secs(60);
/// What is known of signing in on this page.
#[derive(Default)]
struct Login {
    /// When somebody has last sent a password.
    tried: Rc<Cell<Option<Instant>>>,
    /// The window knows that this page asks for one.
    is_known: bool,
    /// When it has last stopped asking.
    gone: Option<Instant>,
    focused: u32,
    looked: Option<Instant>,
}
fn tried(since: &Cell<Option<Instant>>, said: Option<Msg>) {
    let Some(m) = said else { return };
    if m.bytes(0) == b"save" {
        since.set(Some(Instant::now()));
    }
    say(&m);
}
fn under(vm: &mut kobo_js::Vm, at: (f64, f64)) -> Option<kobo_dom::NodeId> {
    let doc = kobo_page::page::page(vm).doc();
    kobo_page::geometry::under(vm, doc, at).first().copied()
}

#[cfg(test)]
#[test]
fn what_the_window_hands_a_form_reaches_it_and_not_the_cookies() {
    let mut desk = Desk {
        from: std::sync::mpsc::channel().1,
        came: VecDeque::new(),
        text: VecDeque::new(),
        is_whole: true,
        ui: VecDeque::new(),
        open: HashSet::new(),
        jar: Jar::new(),
        reply: None,
        parts: VecDeque::new(),
        asked: 0,
        failed: Vec::new(),
    };
    let file = Msg::new(b'j', 1).num(3).with("a.txt").with("text/plain");
    desk.take(file.num(0).with("hello"));
    assert_eq!(desk.ui.len(), 1);
    let login = Msg::new(crate::logins::KIND, 1)
        .num(9)
        .with("https://a.example");
    desk.take(login.num(4).num(5).with("reader").with("dummy"));
    assert_eq!(desk.ui.len(), 2);
    desk.take(Msg::new(b'@', 1).with(""));
    assert_eq!(desk.ui.len(), 2);
}
#[cfg(test)]
#[test]
fn a_page_does_not_end_before_the_pieces_that_came_while_a_script_waited_are_read() {
    let (to, from) = std::sync::mpsc::channel();
    let mut desk = Desk {
        from,
        came: VecDeque::new(),
        text: VecDeque::new(),
        is_whole: false,
        ui: VecDeque::new(),
        open: HashSet::new(),
        jar: Jar::new(),
        reply: None,
        parts: VecDeque::new(),
        asked: 0,
        failed: Vec::new(),
    };
    to.send(Msg::new(crate::fetch::MORE, 0).with("the rest"))
        .unwrap();
    to.send(Msg::new(crate::fetch::END, 0)).unwrap();
    // This is what a script that waits for an answer does.
    desk.wait(Duration::ZERO);
    desk.look();
    assert!(desk.is_whole && !desk.is_all_read());
    assert_eq!(desk.text.pop_front().as_deref(), Some(&b"the rest"[..]));
    assert!(desk.is_all_read());
}
