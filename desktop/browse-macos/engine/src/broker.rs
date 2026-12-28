//! Stands between the window, the pages and the network.
//!
//! It never reads what comes from the web, only the messages of the other
//! processes. A page may be somebody else's by the time it writes to us, so
//! what it says of itself is checked against what was put into it.

use crate::fresh::{Fresh, Key};
use crate::jar::Answer;
use crate::kept::{Folder, Store};
use crate::wire::Msg;
use crate::{left_out, AGENT};
use kobo_page::cookies::{Jar, Owner, Step, Why};
use kobo_page::net::{Rank, Request};
use kobo_page::url::Url;
use std::collections::{HashMap, HashSet, VecDeque};
use std::io::{stdin, stdout, BufReader, Write};
use std::process::{Child, Command, Stdio};
use std::sync::mpsc::{channel, sync_channel, Sender, SyncSender};
use std::time::{Duration, Instant};

/// What other browsers keep to with one server, and servers expect.
const WITH_ONE_HOST: usize = 6;
/// The same for a server that takes all of them over one connection. Servers
/// commonly allow a hundred.
const OVER_ONE_CONNECTION: usize = 64;
/// All that are under way for one tab. A server that never answers keeps its
/// places for half a minute, and a page may name a dozen of those, so there
/// have to be some left for the others.
const OF_ONE_TAB: usize = 96;
/// All that are under way at once. Each may need a connection of its own.
const AT_ONCE: usize = 256;
/// So many of what can wait are under way while something is on its way that
/// nothing can be shown without. They would take the connection from it.
const BESIDE_THE_FIRST: usize = 10;
/// But not for longer than this if nobody has heard of its server yet, as that
/// one may never come.
const FIRST_FOR: Duration = Duration::from_secs(3);
const HOPS: u32 = 20;
/// The number under which a page itself is fetched.
/// Stands among the headers of a page that is only the article of another.
const READER: &str = ":reader";
/// Set to 1 by the window where films of that kind can be decoded.
pub const AV1: &str = "SMALT_AV1";
/// No server can send a header of this name. It tells a page that films with
/// sound have been played on its site before.
pub const LOUD: &str = ":loud";
/// Nor of this, which says that what shows advertisements is left out.
pub const WITHOUT_ADS: &str = ":without-ads";
/// Whoever sits here has asked for less movement.
pub const STILL: &str = ":still";
const DOCUMENT: u64 = u64::MAX;
/// A page that takes more memory than this is ended, in megabytes.
const MOST_MEMORY: u64 = 1536;
/// What the scripts of one site may have kept, in bytes.
const MOST_KEPT: usize = 5 << 20;
/// Bytes for cookies beyond what a reader has for them.
const MORE_COOKIES: usize = 4 << 20;
/// Connections that one page may keep open. Those of its frames are among them.
const LINES: usize = 48;
/// So many of them may come to nothing one after another within [`WHILE`]
/// before the next is not tried. A page whose server has gone tries again at
/// once if nobody stops it.
const TRIES: usize = 20;
const WHILE: Duration = Duration::from_secs(60);
/// Pages that wait for a tab of their own to be opened.
const OPENING: usize = 20;

/// Files that pages may use again without asking for them, in bytes, and the
/// largest picture among them.
const MOST_FRESH: usize = 256 << 20;
const FRESH_PICTURE: usize = 8 << 20;

/// What the system lets a page do: compute, and use the pipes it was given.
pub const PAGE_RULES: &str = r#"(version 1)
(deny default)
(allow process-exec* (literal (param "EXE")))
(allow file-read* (literal (param "EXE")) (literal "/") (literal "/dev/urandom")
  (subpath "/usr/lib") (subpath "/System/Library") (subpath "/System/Volumes/Preboot/Cryptexes")
  (subpath "/usr/share/zoneinfo") (subpath "/private/var/db/timezone")
  (literal "/private/etc/localtime"))
(allow file-read-metadata (literal "/usr") (literal "/usr/share") (literal "/private")
  (literal "/private/var") (literal "/private/var/db") (literal "/var") (literal "/etc") (literal "/private/etc"))
(allow sysctl-read)
"#;
/// The same for the one that talks to servers, with connections to the port
/// for protected ones and nothing on this computer but its name service.
pub const NET_RULES: &str = r#"(version 1)
(deny default)
(allow process-exec* (literal (param "EXE")))
(allow file-read* (literal (param "EXE")) (literal "/") (literal "/dev/urandom")
  (subpath "/usr/lib") (subpath "/System/Library") (subpath "/System/Volumes/Preboot/Cryptexes")
  (literal "/private/etc/hosts") (literal "/private/etc/resolv.conf") (literal "/private/etc/services")
  (literal "/private/var/run/resolv.conf"))
(allow file-read-metadata (literal "/usr") (literal "/private") (literal "/private/var")
  (literal "/private/var/run") (literal "/var") (literal "/etc") (literal "/private/etc"))
(allow sysctl-read)
(allow system-socket)
(allow network-outbound (literal "/private/var/run/mDNSResponder"))
(allow network-outbound (remote tcp "*:443"))
(deny network-outbound (remote ip "localhost:*"))
"#;

enum News {
    Window(Msg),
    WindowGone,
    /// From the page that is the so-manieth of all.
    Page(u64, Msg),
    PageGone(u64),
    Net(Msg),
    NetGone,
    Look,
}

struct Page {
    child: Child,
    logins: bool,
    to: Sender<Msg>,
    origin: String,
    owner: Option<Owner>,
    url: kobo_web_document::Url,
}
#[derive(Default)]
struct Tab {
    size: [String; 3],
    /// Its window puts tiles together and scrolls them by itself.
    has_tiles: bool,
    /// Which page is in it, and which will be once it has come.
    page: Option<u64>,
    next: u64,
    /// `sessionStorage` by origin.
    session: Kept,
    wanted: VecDeque<Wanted>,
    left_out: u32,
    asked: u32,
    /// Those of them that were here already.
    fresh: u32,
    bytes: usize,
}
type Kept = HashMap<String, Store>;

/// A connection that a page keeps open.
struct Line {
    url: String,
    why: Why,
    is_open: bool,
}

/// What a page has asked for and nobody has sent for yet.
struct Wanted {
    page: u64,
    id: u64,
    request: Request,
    url: Url,
    host: String,
}

struct Flight {
    tab: u32,
    page: u64,
    id: u64,
    request: Request,
    url: Url,
    why: Why,
    hops: u32,
    /// The farthest it has been from the one that asks, see [`distance`].
    far: u8,
    since: Instant,
    /// Under which its answer is kept for the next page of the site.
    key: Option<Key>,
    /// It asks whether the answer that is kept is still the same.
    whether: bool,
}

struct Broker {
    news: SyncSender<News>,
    net: Sender<Msg>,
    tabs: HashMap<u32, Tab>,
    pages: HashMap<u64, (u32, Page)>,
    flights: HashMap<u64, Flight>,
    /// Hosts that have answered, and whether they take all requests over one
    /// connection, as the network process has found out.
    heard: HashMap<String, bool>,
    counter: u64,
    jar: Jar,
    kept: Kept,
    fresh: Fresh,
    blocks: bool,
    /// Pages are to move as little as they can.
    still: bool,
    /// Sites whose pages may start a film by themselves.
    loud: HashSet<String>,
    /// Where all this outlives the window, if it does.
    folder: Option<Folder>,
    /// The origins whose store is not written yet as it is now.
    unwritten: HashSet<String>,
    /// By page and what the page calls it.
    lines: HashMap<(u64, u32), Line>,
    /// When some of a page's came to nothing.
    lost: HashMap<u64, Vec<Instant>>,
    /// Pages whose text is shown as it came.
    as_text: HashSet<u64>,
    /// What was asked for in a new tab, until the window has made that.
    opening: VecDeque<(u64, Request)>,
}

pub fn run() {
    let (news, heard) = sync_channel(256);
    let net = start("net", NET_RULES).expect("the network process starts");
    let (mut net_child, net_in, net_out) = net;
    let to_net = writes(net_in);
    reads(net_out, news.clone(), News::Net, News::NetGone);
    let window = news.clone();
    std::thread::spawn(move || {
        let mut from = BufReader::new(stdin());
        while let Ok(m) = Msg::read(&mut from) {
            if window.send(News::Window(m)).is_err() {
                return;
            }
        }
        let _ = window.send(News::WindowGone);
    });
    let clock = news.clone();
    std::thread::spawn(move || loop {
        std::thread::sleep(Duration::from_secs(2));
        if clock.send(News::Look).is_err() {
            return;
        }
    });
    // The only thing that it is told by whoever starts it.
    let folder = std::env::args_os().nth(2).map(std::path::PathBuf::from);
    let folder = folder.and_then(|path| match Folder::at(path) {
        Ok(folder) => Some(folder),
        Err(why) => {
            eprintln!("nothing will be kept: {why}");
            None
        }
    });
    let cookies = folder.as_ref().map_or(String::new(), Folder::cookies);
    let mut b = Broker {
        news,
        net: to_net,
        tabs: HashMap::new(),
        pages: HashMap::new(),
        flights: HashMap::new(),
        heard: HashMap::new(),
        counter: 0,
        jar: Jar::read_with(&cookies, MORE_COOKIES),
        kept: HashMap::new(),
        fresh: Fresh::with_room(MOST_FRESH, FRESH_PICTURE),
        blocks: true,
        still: false,
        loud: HashSet::new(),
        folder,
        unwritten: HashSet::new(),
        lines: HashMap::new(),
        lost: HashMap::new(),
        as_text: HashSet::new(),
        opening: VecDeque::new(),
    };
    for n in heard {
        match n {
            News::Window(m) => b.window(m),
            News::Page(page, m) => b.page(page, m),
            News::PageGone(page) => b.gone(page),
            News::Net(m) => b.answer(m),
            News::Look => {
                b.look();
                b.keep();
            }
            News::WindowGone | News::NetGone => break,
        }
    }
    b.keep();
    for (_, (_, mut p)) in b.pages.drain() {
        let _ = p.child.kill();
        let _ = p.child.wait();
    }
    let _ = net_child.kill();
    let _ = net_child.wait();
}

type Started = (Child, std::process::ChildStdin, std::process::ChildStdout);
fn start(what: &str, rules: &str) -> std::io::Result<Started> {
    let own = std::env::current_exe()?.canonicalize()?;
    // The clock of this place is all that a page learns of where it runs.
    // It also learns whether this computer has a decoder for AV1.
    let has_av1 = std::env::var(AV1).unwrap_or_default();
    let mut child = Command::new("/usr/bin/sandbox-exec")
        .arg("-D")
        .arg(format!("EXE={}", own.display()))
        .args(["-p", rules])
        .arg(&own)
        .arg(what)
        .env_clear()
        .env(AV1, has_av1)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()?;
    let pipes = child.stdin.take().zip(child.stdout.take());
    let (i, o) = pipes.ok_or(std::io::ErrorKind::BrokenPipe)?;
    Ok((child, i, o))
}
/// A thread that writes, so that nobody else waits for a process that does not
/// read.
fn writes(mut to: impl Write + Send + 'static) -> Sender<Msg> {
    let (say, hear) = channel::<Msg>();
    std::thread::spawn(move || {
        for m in hear {
            if m.send(&mut to).is_err() {
                return;
            }
        }
    });
    say
}
fn reads(
    from: impl std::io::Read + Send + 'static,
    to: SyncSender<News>,
    is: impl Fn(Msg) -> News + Send + 'static,
    end: News,
) {
    std::thread::spawn(move || {
        let mut from = BufReader::with_capacity(1 << 20, from);
        while let Ok(m) = Msg::read(&mut from) {
            if to.send(is(m)).is_err() {
                return;
            }
        }
        let _ = to.send(end);
    });
}
fn tell(m: &Msg) {
    // The window is gone when this fails, and the end of its pipe says so too.
    let _ = m.send(&mut stdout().lock());
}

pub fn write_request(m: Msg, r: &Request) -> Msg {
    let step = match r.step {
        Step::No => 0,
        Step::Frame => 1,
        Step::Page => 2,
    };
    let rank = r.rank as u8;
    let flags: String = [r.follow, r.credentials, r.sent_on, r.report]
        .map(|on| if on { '1' } else { '0' })
        .iter()
        .collect::<String>()
        + r.initiator;
    let mut m = m
        .with(&*r.method)
        .with(&*r.url)
        .with(&r.body[..])
        .num(step)
        .num(rank)
        .with(flags)
        .with(&*r.front)
        .with(&*r.from);
    for (name, value) in &r.headers {
        m = m.with(&**name).with(&**value);
    }
    m
}
/// The kinds of pictures that can be shown.
const PICTURES: &str = "image/avif,image/webp,image/apng,image/svg+xml,image/*,*/*;q=0.8";
/// What in a page something may be for, see [`Request::initiator`].
const STARTS: [&str; 10] = [
    "img",
    "css",
    "script",
    "link",
    "track",
    "iframe",
    "fetch",
    "xmlhttprequest",
    "beacon",
    "other",
];
/// Headers that ask whether a file has changed.
fn asks_whether(name: &str) -> bool {
    ["if-none-match", "if-modified-since"].contains(&&*name.to_ascii_lowercase())
}
/// How far away the one that asks is from the server: 0 for the same origin, 1
/// for the same site, 2 for another one.
fn distance(from: &str, to: &Url) -> u8 {
    let here = to.origin();
    match () {
        () if from == here => 0,
        () if Owner::at(from).is_some() && Owner::at(from) == Owner::at(&here) => 1,
        () => 2,
    }
}
/// Tells a server what its answer is for, as all browsers do. Many refuse what
/// is wanted for something else, or by somebody else, than it should be.
fn purpose(r: &Request, far: u8) -> [(&'static str, &'static str); 3] {
    let has = |name: &str| r.headers.iter().any(|h| h.0.eq_ignore_ascii_case(name));
    let (into, mode) = match (r.step, r.initiator) {
        (Step::Page, _) => ("document", "navigate"),
        (Step::Frame, _) => ("iframe", "navigate"),
        (_, "img") => ("image", "no-cors"),
        (_, "css") if r.rank == Rank::Font => ("font", "cors"),
        (_, "css") => ("image", "no-cors"),
        (_, "script") => ("script", "no-cors"),
        (_, "link") => ("style", "no-cors"),
        (_, "track") => ("track", "no-cors"),
        (_, "beacon") => ("empty", "no-cors"),
        _ => ("empty", "cors"),
    };
    let mode = if has("origin") && mode == "no-cors" {
        "cors"
    } else {
        mode
    };
    let site = match far {
        // An address that was typed, which no page has led to.
        0 if r.step == Step::Page && !has("referer") => "none",
        0 => "same-origin",
        1 => "same-site",
        _ => "cross-site",
    };
    [
        ("Sec-Fetch-Dest", into),
        ("Sec-Fetch-Mode", mode),
        ("Sec-Fetch-Site", site),
    ]
}
fn read_request(m: &Msg, at: usize) -> Request {
    let flags = m.text(at + 5);
    let on = |n: usize| flags.as_bytes().get(n) == Some(&b'1');
    let ranks = [
        Rank::First,
        Rank::Seen,
        Rank::Font,
        Rank::Usual,
        Rank::Later,
        Rank::Picture,
    ];
    Request {
        method: m.text(at),
        url: m.text(at + 1),
        body: m.bytes(at + 2).to_vec().into(),
        step: match m.get::<u8>(at + 3) {
            1 => Step::Frame,
            2 => Step::Page,
            _ => Step::No,
        },
        rank: ranks
            .get(m.get::<usize>(at + 4))
            .copied()
            .unwrap_or_default(),
        follow: on(0),
        credentials: on(1),
        sent_on: on(2),
        report: on(3),
        initiator: STARTS
            .into_iter()
            .find(|s| flags.get(4..) == Some(*s))
            .unwrap_or(""),
        front: m.text(at + 6),
        from: m.text(at + 7),
        headers: m.pairs(at + 8),
        ..Request::default()
    }
}

/// What is under way for one tab.
#[derive(Clone, Copy, Default)]
struct Load {
    all: usize,
    later: usize,
    has_first: bool,
}
/// Nothing looks wrong for as long as it is not there.
fn can_wait(r: &Request) -> bool {
    matches!(r.rank, Rank::Later | Rank::Picture)
}

/// Goes over a protected way, as this browser knows no other.
fn protected(url: &str) -> Option<Url> {
    let url = Url::parse(url, None)?;
    match &*url.scheme {
        "https" => Some(url),
        "http" => Url::parse(&url.href().replacen("http:", "https:", 1), None),
        _ => None,
    }
}

impl Broker {
    fn window(&mut self, m: Msg) {
        let tab = m.tab;
        match m.kind {
            b'@' => {
                if let Some(p) = self.login_page(tab, m.get(0)) {
                    if m.fields.len() == 6 && m.bytes(1) == p.origin.as_bytes() {
                        let _ = p.to.send(m);
                    }
                }
            }
            b'o' => {
                let ticket: u64 = m.get(1);
                let waits = self.opening.iter().position(|o| o.0 == ticket);
                let r = match waits.and_then(|at| self.opening.remove(at)) {
                    Some((_, r)) => r,
                    None => Request {
                        headers: accepts(),
                        ..Request::by_hand(&m.text(0))
                    },
                };
                self.go(tab, r, false);
            }
            b'r' => {
                let size = [m.text(0), m.text(1), m.text(2)];
                self.tabs.entry(tab).or_default().size = size;
                self.pass(m);
            }
            b'h' => {
                self.tabs.entry(tab).or_default().has_tiles = m.get::<u8>(0) == 1;
                self.pass(m);
            }
            b'x' => {
                self.close(tab);
                self.tabs.remove(&tab);
                self.call_off(|f| f.tab == tab && !f.request.report);
                self.more();
            }
            // Whoever waits has had enough of it.
            b'X' => {
                let t = self.tabs.entry(tab).or_default();
                t.next = 0;
                t.wanted.clear();
                let page = t.page;
                let asked = self.flights.values().filter(|f| f.tab == tab);
                let asked: Vec<u64> = { asked.map(|f| f.id) }.filter(|i| *i != DOCUMENT).collect();
                self.call_off(|f| f.tab == tab && !f.request.report);
                if let Some((_, p)) = page.and_then(|p| self.pages.get(&p)) {
                    for id in asked {
                        let _ = p.to.send(Msg::new(b'X', tab).num(id).with("stopped"));
                    }
                }
                tell(&Msg::new(b'L', tab).num(0));
                self.more();
            }
            // Something in the page that is to be saved or copied.
            b'S' => self.save(tab, &m.text(0), &m.text(1), &m.text(2)),
            b'l' => {
                self.loud = m
                    .fields
                    .iter()
                    .map(|f| String::from_utf8_lossy(f).into_owned())
                    .collect()
            }
            b'b' => self.blocks = m.get::<u8>(0) == 1,
            b'B' => self.still = m.get::<u8>(0) == 1,
            b'c' => {
                self.jar.clear();
                self.kept.clear();
                self.unwritten.clear();
                self.jar.take_changed();
                if let Some(Err(why)) = self.folder.as_ref().map(Folder::clear) {
                    eprintln!("not all of what sites left could be removed: {why}");
                }
                // Files may have a mark in them that tells one reader from
                // another.
                self.fresh.clear();
                for t in self.tabs.values_mut() {
                    t.session.clear();
                }
            }
            _ => self.pass(m),
        }
    }
    /// Bind both directions to the same committed document. A navigation in
    /// flight, including a reload at the same origin, invalidates the offer.
    fn login_page(&self, tab: u32, document: u64) -> Option<&Page> {
        let t = self.tabs.get(&tab)?;
        let (owner, p) = self.pages.get(&document)?;
        (p.logins && *owner == tab && t.page == Some(document) && t.next == document).then_some(p)
    }

    /// On to the page of its tab.
    fn pass(&mut self, m: Msg) {
        let page = self.tabs.get(&m.tab).and_then(|t| t.page);
        if let Some((_, p)) = page.and_then(|p| self.pages.get(&p)) {
            let _ = p.to.send(m);
        }
    }
    /// Asks for another page. The one that is there stays until it has come.
    fn go(&mut self, tab: u32, mut request: Request, replaces: bool) {
        self.counter += 1;
        let page = self.counter;
        if let Some(url) = request.url.strip_prefix("view-source:") {
            request.url = url.into();
            self.as_text.insert(page);
        }
        let t = self.tabs.entry(tab).or_default();
        t.next = page;
        (t.asked, t.fresh, t.left_out, t.bytes) = (0, 0, 0, 0);
        let m = Msg::new(b'N', tab).with(&*request.url);
        tell(&m.num(u8::from(replaces)));
        self.call_off(|f| f.tab == tab && f.id == DOCUMENT);
        let Some(url) = protected(&request.url) else {
            let why = "Smalt opens addresses that begin with https.";
            return self.fail(tab, page, &request.url.clone(), why);
        };
        let why = request.why();
        self.send(Flight {
            tab,
            page,
            id: DOCUMENT,
            request,
            url,
            why,
            hops: 0,
            far: 0,
            since: Instant::now(),
            key: None,
            whether: false,
        });
    }

    /// Forgets requests whose answers nobody wants any more, and has the
    /// network process end them. Left alone they went on to the end, in the
    /// places and over the connections of those for the next page.
    fn call_off(&mut self, unwanted: impl Fn(&Flight) -> bool) {
        let net = &self.net;
        self.flights.retain(|number, f| {
            let goes = unwanted(f);
            if goes {
                let _ = net.send(Msg::new(b'K', 0).num(number));
            }
            !goes
        });
    }

    fn send(&mut self, mut f: Flight) {
        let mut headers: Vec<(String, String)> = Vec::new();
        for (name, value) in &f.request.headers {
            // Whatever a page says, its cookies come from the jar.
            let own = [
                "cookie",
                "user-agent",
                "host",
                "connection",
                "content-length",
                "range",
                "accept-encoding",
                "transfer-encoding",
                "te",
                "expect",
                "sec-fetch-dest",
                "sec-fetch-mode",
                "sec-fetch-site",
                "upgrade",
            ];
            if own.iter().any(|o| name.eq_ignore_ascii_case(o)) {
                continue;
            }
            match headers.iter_mut().find(|h| h.0.eq_ignore_ascii_case(name)) {
                Some(h) => h.1 = format!("{}, {value}", h.1),
                None => headers.push((name.clone(), value.clone())),
            }
        }
        let mut add = |name: &str, value: &str| {
            if !headers.iter().any(|h| h.0.eq_ignore_ascii_case(name)) {
                headers.push((name.into(), value.into()));
            }
        };
        add("User-Agent", AGENT);
        f.far = f.far.max(distance(&f.request.from, &f.url));
        for (name, value) in purpose(&f.request, f.far) {
            add(name, value);
        }
        let is_picture =
            matches!(f.request.initiator, "img" | "css") && f.request.rank != Rank::Font;
        add("Accept", if is_picture { PICTURES } else { "*/*" });
        add("Accept-Language", "en-US,en;q=0.5");
        let to = f.url.without_fragment();
        let cookies = self.jar.for_request(&to, &f.why);
        if !cookies.is_empty() {
            add("Cookie", &cookies);
        }
        self.counter += 1;
        let mut m = Msg::new(b'R', 0)
            .num(self.counter)
            .with(&*f.request.method)
            .with(&*to)
            .with(&f.request.body[..]);
        for (name, value) in headers {
            m = m.with(name).with(value);
        }
        self.flights.insert(self.counter, f);
        let _ = self.net.send(m);
    }

    /// Writes down what is new of that which outlives the window.
    fn keep(&mut self) {
        let Some(folder) = &self.folder else {
            self.unwritten.clear();
            return;
        };
        if self.jar.take_changed() {
            if let Err(why) = folder.keep_cookies(&self.jar) {
                eprintln!("cookies could not be written: {why}");
            }
        }
        for origin in self.unwritten.drain() {
            let done = match self.kept.get(&origin) {
                Some(all) => folder.keep_store(&origin, all),
                None => Ok(()),
            };
            if let Err(why) = done {
                eprintln!("what a site keeps could not be written: {why}");
            }
        }
    }

    // ---- Connections that stay open ----

    /// A page wants one. Its own site decides which cookies go along.
    fn connects(&mut self, tab: u32, page: u64, m: &Msg) {
        let (id, url): (u32, String) = (m.get(0), m.text(1));
        let Some((_, p)) = self.pages.get(&page) else {
            return;
        };
        let to = url
            .split_once("://")
            .map(|(_, rest)| format!("https://{rest}"));
        let to = to.and_then(|to| protected(&to)).filter(|to| {
            let to = kobo_web_document::Url::parse(&to.href());
            to.is_ok_and(|to| !(self.blocks && left_out::is_left_out(&p.url, &to)))
        });
        let count = self.lines.keys().filter(|k| k.0 == page).count();
        let lost = self.lost.entry(page).or_default();
        lost.retain(|since| since.elapsed() < WHILE);
        let may = count < LINES && lost.len() < TRIES && !self.lines.contains_key(&(page, id));
        let Some(to) = to.filter(|_| may) else {
            let m = Msg::new(b'<', tab).num(id).with("c").num(0).num(1006);
            let _ = p.to.send(m.with(""));
            return;
        };
        let front = match m.text(4) {
            f if p.owner.is_some() && Owner::at(&f) == p.owner => f,
            _ => String::new(),
        };
        let origin = m.text(3);
        let why = Why::asked(&front, &origin, Step::No, "GET");
        let href = to.without_fragment();
        let mut out = Msg::new(b'(', 0).num(page).num(id).with(&*href);
        let cookies = self.jar.for_request(&href, &why);
        for (name, value) in [
            ("Origin", &*origin),
            ("User-Agent", AGENT),
            ("Cookie", &cookies),
            ("Sec-WebSocket-Protocol", &m.text(2)),
        ] {
            if !value.is_empty() {
                out = out.with(name).with(value);
            }
        }
        let line = Line {
            url: href,
            why,
            is_open: false,
        };
        self.lines.insert((page, id), line);
        let _ = self.net.send(out);
    }
    /// The network process says something about one.
    fn line_news(&mut self, m: Msg) {
        let (page, id): (u64, u32) = (m.get(0), m.get(1));
        let Some(line) = self.lines.get_mut(&(page, id)) else {
            return;
        };
        let Some((tab, p)) = self.pages.get(&page) else {
            return;
        };
        let out = Msg::new(b'<', *tab).num(id);
        if m.kind == b'(' {
            let headers = m.pairs(3);
            self.jar.answered(&line.url, &headers, &line.why);
            if m.get::<u16>(2) != 101 {
                return;
            }
            line.is_open = true;
            let of = |name: &str| {
                let found = headers.iter().find(|h| h.0.eq_ignore_ascii_case(name));
                found.map_or("", |h| h.1.trim()).to_string()
            };
            let out = out.with("o").with(of("sec-websocket-protocol"));
            let _ = p.to.send(out.with(of("sec-websocket-extensions")));
            return;
        }
        if m.bytes(2) == b"c" {
            if !line.is_open {
                self.lost.entry(page).or_default().push(Instant::now());
            }
            self.lines.remove(&(page, id));
        }
        let mut out = out;
        out.fields.extend(m.fields.into_iter().skip(2));
        let _ = p.to.send(out);
    }

    // ---- What the window does for a page ----

    /// A page wants a film or a sound. The window fetches it, so all that a
    /// request goes through here is done to it as well.
    fn film(&mut self, tab: u32, page: u64, mut m: Msg) {
        let Some((_, p)) = self.pages.get(&page) else {
            return;
        };
        if matches!(m.bytes(1), b"load" | b"play") {
            let to = protected(&m.text(2)).filter(|to| {
                let there = kobo_web_document::Url::parse(&to.href());
                !is_at_home(to)
                    && there.is_ok_and(|t| !(self.blocks && left_out::is_left_out(&p.url, &t)))
            });
            let Some(to) = to else {
                let lost = Msg::new(b'a', tab).with(m.bytes(0)).with("unplayable");
                let _ = p.to.send(lost);
                return;
            };
            let why = Why::asked(&p.origin, &p.origin, Step::No, "GET");
            let cookies = self.jar.for_request(&to.without_fragment(), &why);
            m.fields.truncate(5);
            m.fields.resize(5, Vec::new());
            m.fields[2] = to.without_fragment().into_bytes();
            m = m.with(cookies).with(AGENT);
        }
        tell(&Msg { tab, ..m });
    }
    /// Has the window save something that is not here yet.
    ///
    /// `what` goes back to the window as it came: what it is to do with it.
    fn save(&mut self, tab: u32, url: &str, name: &str, what: &str) {
        let Some(to) = protected(url).filter(|to| !is_at_home(to)) else {
            return;
        };
        let href = to.without_fragment();
        let cookies = self.jar.for_request(&href, &Why::by_hand(&href));
        let m = Msg::new(b'W', tab).with(&*href).with(name);
        tell(&m.with(cookies).with(AGENT).with(what));
    }

    fn answer(&mut self, m: Msg) {
        if matches!(m.kind, b'(' | b'<') {
            return self.line_news(m);
        }
        let Some(mut f) = self.flights.remove(&m.get(0)) else {
            return self.more();
        };
        let is_shared = m.text(1) == "1";
        if m.kind == b'H' || is_shared {
            self.heard.insert(f.url.hostname(), is_shared);
        } else {
            self.heard.remove(&f.url.hostname());
        }
        if m.kind != b'H' {
            let why = m.text(2);
            if f.id == DOCUMENT && why == "TooLarge" && f.request.method == "GET" {
                // Too much for a page, so it is something to keep.
                self.stays(f.tab, f.page);
                self.save(f.tab, &f.url.href(), "", "");
            } else if f.id == DOCUMENT {
                let said = match &*why {
                    "NotFound" => "There is no such site.".into(),
                    "TimedOut" => "The site took too long to answer.".into(),
                    "Unreachable" => "The site could not be reached.".into(),
                    "Denied" => {
                        "Smalt does not open addresses on this computer or its network.".into()
                    }
                    "TooLarge" => "This file is too large.".into(),
                    other => format!("The site could not be opened ({other})."),
                };
                self.fail(f.tab, f.page, &f.url.href(), &said);
            } else if let Some((_, p)) = self.pages.get(&f.page) {
                let _ = p.to.send(Msg::new(b'X', f.tab).num(f.id).with(why));
            }
            return self.more();
        }
        let (mut status, mut headers) = (m.get::<u16>(2), m.pairs(4));
        self.jar.answered(&f.url.href(), &headers, &f.why);
        let mut body = m.bytes(3).to_vec();
        if std::mem::take(&mut f.whether) {
            // Only this server was asked, and only once.
            f.request.headers.retain(|h| !asks_whether(&h.0));
            if status == 304 {
                let said = Answer {
                    status,
                    url: f.url.href(),
                    headers,
                    body: Vec::new(),
                };
                let same = f.key.as_ref();
                let Some(same) = same.and_then(|k| self.fresh.is_the_same(k, &said)) else {
                    // It has been thrown out since, so it has to come after all.
                    return self.send(f);
                };
                f.key = None;
                (status, headers, body) = (same.status, same.headers, same.body);
            }
        }
        let to = headers
            .iter()
            .find(|h| h.0.eq_ignore_ascii_case("location"));
        let moved = matches!(status, 301 | 302 | 303 | 307 | 308);
        if let (true, true, Some((_, to))) = (moved, f.request.follow, to) {
            let next = Url::parse(to, Some(&f.url)).and_then(|u| protected(&u.href()));
            f.hops += 1;
            let Some(next) = next.filter(|_| f.hops < HOPS) else {
                if f.id == DOCUMENT {
                    self.fail(
                        f.tab,
                        f.page,
                        &f.url.href(),
                        "The site sends its readers in circles.",
                    );
                } else if let Some((_, p)) = self.pages.get(&f.page) {
                    let _ =
                        p.to.send(Msg::new(b'X', f.tab).num(f.id).with("too many redirects"));
                }
                return self.more();
            };
            let r = &mut f.request;
            if status == 303 || (r.method == "POST" && status < 303) {
                r.method = "GET".into();
                r.body = Default::default();
                r.headers
                    .retain(|h| !h.0.to_ascii_lowercase().starts_with("content-"));
            }
            let is_new = next.origin() != f.url.origin();
            if is_new {
                // It was meant for the site before.
                r.headers
                    .retain(|h| !h.0.eq_ignore_ascii_case("authorization"));
            }
            for (name, value) in &mut r.headers {
                // Whoever is asked now hears of the page before only which site
                // it is from, and what another site has sent on does not count
                // as asked for by the first.
                if name.eq_ignore_ascii_case("referer") {
                    let from = kobo_page::url::origin(value);
                    if from != next.origin() {
                        *value = format!("{from}/");
                    }
                } else if name.eq_ignore_ascii_case("origin") && is_new && *value != f.url.origin()
                {
                    *value = "null".into();
                }
            }
            f.why = f.why.through(&f.url.href(), &r.method);
            f.url = next;
            return self.send(f);
        }
        if let Some(t) = self.tabs.get_mut(&f.tab) {
            t.bytes += m.bytes(3).len();
        }
        if f.id == DOCUMENT {
            self.show(f.tab, f.page, &f.url.href(), status, m.bytes(3), headers);
        } else {
            // Where a server leads on may be somewhere else the next time.
            if let Some(key) = f.key.take().filter(|_| f.hops == 0) {
                let answer = Answer {
                    status,
                    url: f.url.href(),
                    headers: headers.clone(),
                    body: body.clone(),
                };
                let is_picture = f.request.rank == Rank::Picture;
                self.fresh.keep(key, &answer, is_picture, f.request.rank);
            }
            let own = self.cookies_for(f.page);
            if let Some((_, p)) = self.pages.get(&f.page) {
                if headers
                    .iter()
                    .any(|h| h.0.eq_ignore_ascii_case("set-cookie"))
                {
                    let _ = p.to.send(Msg::new(b'j', f.tab).with(own));
                }
                let mut out = Msg::new(b'H', f.tab)
                    .num(f.id)
                    .num(status)
                    .with(f.url.href())
                    .with(body);
                for (name, value) in headers.iter().filter(|h| is_for_pages(&h.0)) {
                    out = out.with(&**name).with(&**value);
                }
                let _ = p.to.send(out);
            }
        }
        self.more();
    }

    /// What was asked for is no page, so the tab keeps the one it has.
    fn stays(&mut self, tab: u32, page: u64) {
        if let Some(t) = self.tabs.get_mut(&tab).filter(|t| t.next == page) {
            t.next = t.page.unwrap_or(0);
            tell(&Msg::new(b'L', tab).num(0));
        }
    }

    fn fail(&mut self, tab: u32, page: u64, url: &str, why: &str) {
        let body = format!(
            "<!doctype html><meta charset=utf-8><title>Not opened</title><style>body{{font:17px/1.5 \
             system-ui;max-width:34em;margin:18vh auto;padding:0 2em}}p{{color:#555;overflow-wrap:anywhere}}\
             </style><h1>{why}</h1><p>{}",
            escaped(url)
        );
        let head = vec![("content-type".into(), "text/html".into())];
        self.show(tab, page, url, 0, body.as_bytes(), head);
    }

    /// A page has come. It gets a process of its own, and the one before it is
    /// over.
    fn show(
        &mut self,
        tab: u32,
        page: u64,
        url: &str,
        status: u16,
        body: &[u8],
        mut headers: Vec<(String, String)>,
    ) {
        if self.tabs.get(&tab).is_none_or(|t| t.next != page) {
            return;
        }
        let kind = headers
            .iter()
            .find(|h| h.0.eq_ignore_ascii_case("content-type"));
        let kind = kind.map_or(String::new(), |k| k.1.to_ascii_lowercase());
        let kind = kind.split(';').next().unwrap_or("").trim().to_string();
        let is_text = self.as_text.remove(&page);
        let kind = if is_text { "text/plain".into() } else { kind };
        let html = is_page(&kind, body);
        let of = |name: &str| headers.iter().find(|h| h.0.eq_ignore_ascii_case(name));
        let how = of("content-disposition").map_or("", |h| &*h.1).trim();
        let is_kept = how.to_ascii_lowercase().starts_with("attachment");
        if status < 400 && !is_text && (is_kept || !(html || is_shown(&kind))) {
            let name = file_name(how);
            tell(
                &Msg::new(b'w', tab)
                    .with(url)
                    .with(name)
                    .with(kind)
                    .with(body),
            );
            return self.stays(tab, page);
        }
        let made;
        let body = if html {
            body
        } else {
            headers.retain(|h| !h.0.eq_ignore_ascii_case("content-type"));
            headers.push(("content-type".into(), "text/html; charset=utf-8".into()));
            made = stand_in(&kind, url, body);
            made.as_bytes()
        };
        self.close(tab);
        let Ok(document) = kobo_web_document::Url::parse(url) else {
            return;
        };
        let (child, i, o) = match start("page", PAGE_RULES) {
            Ok(all) => all,
            Err(why) => {
                return tell(&Msg::new(b'Z', tab).with(format!("No page could be started: {why}")))
            }
        };
        let to = writes(i);
        reads(
            o,
            self.news.clone(),
            move |m| News::Page(page, m),
            News::PageGone(page),
        );
        let is_article = headers.iter().any(|h| h.0 == READER);
        let logins = !is_article
            && self.folder.is_some()
            && html
            && !is_text
            && (200..300).contains(&status)
            && Url::parse(url, None)
                .as_ref()
                .is_some_and(crate::logins::secure);
        let p = Page {
            logins,
            child,
            to,
            origin: Url::parse(url, None).map_or(String::new(), |u| u.origin()),
            owner: Owner::at(url),
            url: document,
        };
        self.pages.insert(page, (tab, p));
        let cookies = self.cookies_for(page);
        let t = self.tabs.entry(tab).or_default();
        t.page = Some(page);
        let [w, h, scale] = t.size.clone();
        let has_tiles = t.has_tiles;
        let mut m = Msg::new(b'I', tab)
            .with(w)
            .with(h)
            .with(scale)
            .with(url)
            .num(status);
        m = m.with(body).with(cookies);
        for (name, value) in headers.iter().filter(|h| is_for_pages(&h.0)) {
            m = m.with(&**name).with(&**value);
        }
        if Url::parse(url, None).is_some_and(|u| self.loud.contains(&u.hostname())) {
            m = m.with(LOUD).with("1");
        }
        if self.blocks {
            m = m.with(WITHOUT_ADS).with("1");
        }
        if self.still {
            m = m.with(STILL).with("1");
        }
        if let Some((_, p)) = self.pages.get(&page) {
            let mut arrival = Msg::new(b'D', tab)
                .with(url)
                .num(status)
                .num(u8::from(is_article));
            if logins {
                arrival = arrival.num(page).with(&*p.origin);
                m = m.with(":logins").with("1");
            }
            tell(&arrival);
            let _ = p.to.send(m);
            if has_tiles {
                let _ = p.to.send(Msg::new(b'h', tab).num(1));
            }
        }
    }

    /// The cookies that scripts of a page may see, and none of other sites.
    fn cookies_for(&self, page: u64) -> String {
        let Some(owner) = self.pages.get(&page).and_then(|p| p.1.owner.clone()) else {
            return String::new();
        };
        let all = self.jar.write();
        let is_its = |line: &&str| {
            let mut parts = line.split('\u{1F}');
            let (flags, domain) = (parts.next().unwrap_or(""), parts.nth(2));
            let Some(domain) = domain else { return true };
            flags.as_bytes().get(2) != Some(&b'o')
                && Owner::at(&format!("https://{domain}/")).as_ref() == Some(&owner)
        };
        all.split_inclusive('\n').filter(is_its).collect()
    }

    fn page(&mut self, page: u64, m: Msg) {
        let Some((tab, p)) = self.pages.get(&page) else {
            return;
        };
        let tab = *tab;
        let is_own = |url: &str| p.owner.is_some() && Owner::at(url) == p.owner;
        match m.kind {
            b'@' => {
                if let Some(p) = self.login_page(tab, page) {
                    if m.fields.len() == 3
                        && m.bytes(0).len() <= 5
                        && m.bytes(1).len() <= 512
                        && m.bytes(2).len() <= 16384
                    {
                        let mut out = Msg::new(b'@', tab).num(page).with(&*p.origin);
                        out.fields.extend(m.fields);
                        tell(&out);
                    }
                }
            }
            b'(' => self.connects(tab, page, &m),
            b'>' | b')' if self.lines.contains_key(&(page, m.get(0))) => {
                let mut out = Msg::new(m.kind, 0).num(page);
                out.fields.extend(m.fields);
                let _ = self.net.send(out);
            }
            b'a' => self.film(tab, page, m),
            b'R' => {
                let id: u64 = m.get(0);
                let mut r = read_request(&m, 1);
                if !is_own(&r.front) {
                    r.front.clear();
                }
                if r.step == Step::Page {
                    r.step = Step::No;
                }
                let to = kobo_web_document::Url::parse(&r.url)
                    .ok()
                    .map(|u| u.upgraded());
                let goes = to.is_some_and(|to| {
                    !(self.blocks && left_out::is_left_out(&p.url, &to))
                        && (!r.report || left_out::is_same_owner(&p.url, &to))
                });
                let t = self.tabs.entry(tab).or_default();
                let url = protected(&r.url).filter(|_| goes && id != DOCUMENT);
                if let Some(url) = url {
                    t.asked += 1;
                    let key = Key::of(&p.origin, &r);
                    if let Some(a) = key.and_then(|key| self.fresh.find(&key)) {
                        t.fresh += 1;
                        let mut out = Msg::new(b'H', tab)
                            .num(id)
                            .num(a.status)
                            .with(a.url)
                            .with(a.body);
                        for (name, value) in a.headers.iter().filter(|h| is_for_pages(&h.0)) {
                            out = out.with(&**name).with(&**value);
                        }
                        let _ = p.to.send(out);
                        return;
                    }
                    let host = url.hostname();
                    t.wanted.push_back(Wanted {
                        page,
                        id,
                        request: r,
                        url,
                        host,
                    });
                    self.more();
                } else {
                    t.left_out += 1;
                    let _ = p.to.send(Msg::new(b'X', tab).num(id).with("left out"));
                }
            }
            b'K' => {
                let id: u64 = m.get(0);
                if let Some(t) = self.tabs.get_mut(&tab) {
                    t.wanted.retain(|w| w.page != page || w.id != id);
                }
                self.call_off(|f| f.page == page && f.id == id);
                self.more();
            }
            b'P' => {
                let (id, rank): (u64, usize) = (m.get(0), m.get(1));
                if let Some(t) = self.tabs.get_mut(&tab) {
                    for w in t.wanted.iter_mut().filter(|w| w.page == page && w.id == id) {
                        w.request.rank = if rank <= 1 {
                            Rank::Seen
                        } else {
                            w.request.rank
                        };
                    }
                }
                self.more();
            }
            b'G' => {
                let (how, name) = (m.text(0), m.text(1));
                let mut r = read_request(&m, 2);
                if !is_own(&r.from) {
                    r.from.clear();
                }
                r.step = Step::Page;
                r.follow = true;
                r.credentials = true;
                let given = std::mem::replace(&mut r.headers, accepts());
                let more = given.into_iter().filter(|h| {
                    ["referer", "origin", "content-type"].contains(&&*h.0.to_ascii_lowercase())
                });
                r.headers.extend(more);
                // An address for another program, a letter to be written say. The
                // window asks whether that one is to be opened.
                let scheme = Url::parse(&r.url, None).map(|u| u.scheme);
                if let Some(s) = scheme.filter(|s| !matches!(&**s, "http" | "https")) {
                    if !["javascript", "data", "blob", "file", "about"].contains(&&*s) {
                        tell(&Msg::new(b'^', tab).with(&*r.url));
                    }
                    return;
                }
                match &*how {
                    "save" => self.save(tab, &r.url, &name, ""),
                    // The window decides whether there may be one.
                    "tab" | "behind" => {
                        self.counter += 1;
                        if self.opening.len() >= OPENING {
                            self.opening.pop_front();
                        }
                        let m = Msg::new(b'P', tab).num(self.counter);
                        tell(&m.with(&*r.url).with(how));
                        self.opening.push_back((self.counter, r));
                    }
                    _ => self.go(tab, r, how == "replace"),
                }
            }
            b'J' => {
                let url = m.text(0);
                if is_own(&url) {
                    self.jar.set(&url, &m.text(1), true);
                }
            }
            b'Q' | b'Y' => {
                let (session, origin) = (m.get::<u8>(0) == 1, m.text(1));
                // A frame of another site has the page's behind its own.
                let first = origin.split('^').next().unwrap_or("");
                let allowed = is_own(first) || origin.contains('^');
                let kept = match session {
                    true => &mut self.tabs.entry(tab).or_default().session,
                    false => {
                        if let (true, Some(folder)) = (allowed, &self.folder) {
                            let from = || folder.store(&origin);
                            self.kept.entry(origin.clone()).or_insert_with(from);
                        }
                        &mut self.kept
                    }
                };
                if m.kind == b'Q' {
                    let mut out = Msg::new(b'l', tab);
                    for (k, v) in kept.get(&origin).into_iter().flatten().filter(|_| allowed) {
                        out = out.with(&k[..]).with(&v[..]);
                    }
                    let _ = p.to.send(out);
                } else if allowed {
                    if !session {
                        self.unwritten.insert(origin.clone());
                    }
                    let of = kept.entry(origin).or_default();
                    match m.fields.len() {
                        2 => of.clear(),
                        3 => _ = of.remove(m.bytes(2)),
                        _ => {
                            let old = of.get(m.bytes(2)).map_or(0, Vec::len);
                            let has: usize = of.iter().map(|(k, v)| k.len() + v.len()).sum();
                            let has = has - old;
                            if has + m.bytes(2).len() + m.bytes(3).len() <= MOST_KEPT {
                                of.insert(m.bytes(2).into(), m.bytes(3).into());
                            }
                        }
                    }
                }
            }
            // What the window shows of it. The number of the tab is ours.
            b'F' | b'f' | b'i' | b'g' | b'T' | b'L' | b'O' | b'A' | b'C' | b'V' | b'E' | b'B'
            | b'M' | b'n' | b'I' | b'z' | b'=' | b'!' | b'w' => {
                let is_front = self.tabs.get(&tab).is_some_and(|t| t.page == Some(page));
                if is_front {
                    tell(&Msg { tab, ..m });
                }
            }
            // Only its article. That is shown as a page in its place.
            b'~' => {
                let url = m.text(2);
                let is_own = Url::parse(&url, None).is_some_and(|u| u.origin() == p.origin);
                if m.get::<u8>(0) == 0 {
                    tell(&Msg { tab, ..m });
                } else if is_own {
                    self.counter += 1;
                    let next = self.counter;
                    self.tabs.entry(tab).or_default().next = next;
                    self.call_off(|f| f.tab == tab);
                    tell(&Msg::new(b'N', tab).with(&*url).num(1));
                    let head = vec![
                        ("content-type".into(), "text/html; charset=utf-8".into()),
                        (READER.into(), "1".into()),
                    ];
                    self.show(tab, next, &url, 200, m.bytes(1), head);
                }
            }
            // It has another address, which has to be one of its own.
            b'U' => {
                let url = m.text(0);
                if Url::parse(&url, None).is_some_and(|u| u.origin() == p.origin) {
                    tell(&Msg { tab, ..m });
                }
            }
            b'S' => {
                let open = self.flights.values().filter(|f| f.page == page);
                let open: Vec<String> = open
                    .map(|f| format!("{:.1} s {}", f.since.elapsed().as_secs_f64(), f.url.href()))
                    .collect();
                let t = self.tabs.entry(tab).or_default();
                tell(
                    &Msg { tab, ..m }
                        .with("waits")
                        .with(open.join("\n"))
                        .with("asked")
                        .num(t.asked)
                        .with("kept")
                        .num(t.fresh)
                        .with("left out")
                        .num(t.left_out)
                        .with("bytes")
                        .num(t.bytes),
                );
            }
            _ => {}
        }
    }

    /// Sends what there is room for.
    fn more(&mut self) {
        while let Some((tab, at)) = self.next() {
            let wanted = self.tabs.get_mut(&tab).and_then(|t| t.wanted.remove(at));
            let Some(w) = wanted else { return };
            let why = w.request.why();
            let front = self.pages.get(&w.page).map(|p| &*p.1.origin);
            let key = front.and_then(|front| Key::of(front, &w.request));
            let questions = key.as_ref().map(|key| self.fresh.questions(key));
            let questions = questions.unwrap_or_default();
            let mut request = w.request;
            let whether = !questions.is_empty();
            let asked = questions
                .into_iter()
                .map(|(name, mark)| (name.into(), mark));
            request.headers.extend(asked);
            self.send(Flight {
                tab,
                page: w.page,
                id: w.id,
                request,
                url: w.url,
                why,
                hops: 0,
                far: 0,
                since: Instant::now(),
                key,
                whether,
            });
        }
    }

    /// The tab and the place in its queue of what is to be sent next.
    fn next(&self) -> Option<(u32, usize)> {
        if self.flights.len() >= AT_ONCE {
            return None;
        }
        let mut hosts: HashMap<String, usize> = HashMap::new();
        let mut tabs: HashMap<u32, Load> = HashMap::new();
        for f in self.flights.values() {
            let host = f.url.hostname();
            let load = tabs.entry(f.tab).or_default();
            load.all += 1;
            load.later += usize::from(can_wait(&f.request));
            load.has_first |= f.request.rank == Rank::First
                && (self.heard.contains_key(&host) || f.since.elapsed() < FIRST_FOR);
            *hosts.entry(host).or_default() += 1;
        }
        let has_room = |tab: u32, w: &Wanted| {
            let most = match self.heard.get(&w.host) {
                Some(true) => OVER_ONE_CONNECTION,
                _ => WITH_ONE_HOST,
            };
            let load = tabs.get(&tab).copied().unwrap_or_default();
            hosts.get(&w.host).is_none_or(|n| *n < most)
                && load.all < OF_ONE_TAB
                && !(load.has_first && load.later >= BESIDE_THE_FIRST && can_wait(&w.request))
        };
        let all = self.tabs.iter().flat_map(|(tab, t)| {
            let all = t.wanted.iter().enumerate();
            all.map(move |(at, w)| (w.request.rank, at, *tab, w))
        });
        let next = all
            .filter(|w| has_room(w.2, w.3))
            .min_by_key(|w| (w.0, w.1));
        next.map(|(_, at, tab, _)| (tab, at))
    }

    fn close(&mut self, tab: u32) {
        let Some(t) = self.tabs.get_mut(&tab) else {
            return;
        };
        t.wanted.clear();
        let Some(page) = t.page.take() else { return };
        if let Some((_, mut p)) = self.pages.remove(&page) {
            let _ = p.child.kill();
            let _ = p.child.wait();
        }
        self.left(page);
    }
    /// A page is over. What it sent to tell somebody something still goes out.
    fn left(&mut self, page: u64) {
        self.call_off(|f| f.page == page && !f.request.report);
        let count = self.lines.len();
        self.lines.retain(|k, _| k.0 != page);
        if self.lines.len() < count {
            let _ = self.net.send(Msg::new(b'-', 0).num(page));
        }
        self.lost.remove(&page);
    }
    /// A page ended by itself, which none does that is well.
    fn gone(&mut self, page: u64) {
        let Some((tab, mut p)) = self.pages.remove(&page) else {
            return;
        };
        let how = p.child.wait().map_or("?".into(), |s| s.to_string());
        if let Some(t) = self.tabs.get_mut(&tab).filter(|t| t.page == Some(page)) {
            t.page = None;
            t.wanted.clear();
            eprintln!("page {page} ended: {how}");
            tell(
                &Msg::new(b'Z', tab)
                    .with("It ended without being asked to.")
                    .with("1"),
            );
        }
        self.left(page);
        self.more();
    }
    /// Ends pages that take more memory than one page should.
    fn look(&mut self) {
        if self.pages.is_empty() {
            return;
        }
        let ids: Vec<String> = self
            .pages
            .values()
            .map(|p| p.1.child.id().to_string())
            .collect();
        let start = Instant::now();
        let said = Command::new("/bin/ps")
            .args(["-o", "pid=,rss=", "-p", &ids.join(",")])
            .output();
        let Ok(said) = said else { return };
        for line in String::from_utf8_lossy(&said.stdout).lines() {
            let mut parts = line
                .split_whitespace()
                .map(|n| n.parse::<u64>().unwrap_or(0));
            let (id, rss) = (parts.next().unwrap_or(0), parts.next().unwrap_or(0));
            if rss / 1024 < MOST_MEMORY {
                continue;
            }
            for (tab, p) in self
                .pages
                .values_mut()
                .filter(|p| u64::from(p.1.child.id()) == id)
            {
                eprintln!(
                    "a page of tab {tab} took {} MB after {:?}",
                    rss / 1024,
                    start.elapsed()
                );
                let _ = p.child.kill();
            }
        }
    }
}

fn accepts() -> Vec<(String, String)> {
    vec![(
        "Accept".into(),
        "text/html,application/xhtml+xml,application/xml;q=0.9,image/webp,image/avif,*/*;q=0.8"
            .into(),
    )]
}
/// A page is told what its server said, but not what signs its reader in.
fn is_for_pages(name: &str) -> bool {
    !name.eq_ignore_ascii_case("set-cookie") && !name.eq_ignore_ascii_case("set-cookie2")
}
pub fn escaped(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('"', "&quot;")
}
fn is_page(kind: &str, body: &[u8]) -> bool {
    match kind {
        "text/html" | "application/xhtml+xml" => true,
        "" => {
            let start: Vec<u8> = body.iter().take(256).map(u8::to_ascii_lowercase).collect();
            let start = String::from_utf8_lossy(&start).into_owned();
            start.contains("<!doctype") || start.contains("<html")
        }
        _ => false,
    }
}
/// Whether a file that is no page is shown in place of one.
fn is_shown(kind: &str) -> bool {
    kind.is_empty()
        || ["text/", "image/", "video/", "audio/"]
            .iter()
            .any(|k| kind.starts_with(k))
        || ["json", "xml", "javascript"]
            .iter()
            .any(|k| kind.ends_with(k))
        || kind == "application/vnd.apple.mpegurl"
}
/// The name that a server gives to a file, as it stands. The window makes one
/// of it that is safe to have.
fn file_name(how: &str) -> String {
    let parts = || how.split(';').skip(1).filter_map(|p| p.split_once('='));
    let of = |name: &str| parts().find(|p| p.0.trim().eq_ignore_ascii_case(name));
    if let Some((_, value)) = of("filename*") {
        // The way of writing and the language stand before the name.
        let name = value.trim().trim_matches('"').splitn(3, '\'').nth(2);
        return unescaped(name.unwrap_or(value.trim()));
    }
    let name = of("filename").map_or("", |p| p.1.trim()).trim_matches('"');
    // Each character stands for a byte.
    let bytes: Option<Vec<u8>> = name.chars().map(|c| u8::try_from(c).ok()).collect();
    let text = bytes.and_then(|b| String::from_utf8(b).ok());
    text.unwrap_or_else(|| name.into())
}
fn unescaped(text: &str) -> String {
    let (b, mut out, mut i) = (text.as_bytes(), Vec::new(), 0);
    while i < b.len() {
        let two = text.get(i + 1..i + 3).filter(|_| b[i] == b'%');
        match two.and_then(|t| u8::from_str_radix(t, 16).ok()) {
            Some(v) => {
                out.push(v);
                i += 3;
            }
            None => {
                out.push(b[i]);
                i += 1;
            }
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}
/// Whether an address is one of a machine in the house by the look of it.
/// Those trust whoever can reach them. The network process looks closer; this
/// is for what the window fetches.
fn is_at_home(url: &Url) -> bool {
    use kobo_page::url::Host;
    match &url.host {
        Some(Host::V4(n)) => {
            let ip = std::net::Ipv4Addr::from(*n);
            let [a, b, ..] = ip.octets();
            ip.is_private()
                || ip.is_loopback()
                || ip.is_link_local()
                || ip.is_broadcast()
                || ip.is_multicast()
                || a == 0
                || (a == 100 && (64..128).contains(&b))
        }
        Some(Host::Domain(name)) => {
            let name = name.trim_end_matches('.').to_ascii_lowercase();
            let ends = [
                ".local",
                ".localhost",
                ".lan",
                ".home",
                ".internal",
                ".arpa",
            ];
            !name.contains('.') || ends.iter().any(|e| name.ends_with(e))
        }
        // No site that anybody reads has only a number of this kind.
        _ => true,
    }
}
/// What is shown of a file that is no page.
fn stand_in(kind: &str, url: &str, body: &[u8]) -> String {
    let start = "<!doctype html><meta charset=utf-8>";
    let is_text = kind.starts_with("text/")
        || kind.ends_with("json")
        || kind.ends_with("xml")
        || kind.ends_with("javascript");
    if kind.starts_with("image/") {
        return format!(
            "{start}<body style=\"margin:0\"><img src=\"{}\" style=\"max-width:100%\">",
            escaped(url)
        );
    }
    let is_film = kind.starts_with("video/") || kind == "application/vnd.apple.mpegurl";
    if is_film || kind.starts_with("audio/") {
        let of = if is_film { "video" } else { "audio" };
        return format!(
            "{start}<body style=\"margin:0;background:#111;display:grid;place-items:center;height:100vh\">\
             <{of} controls autoplay src=\"{}\" style=\"max-width:100%;max-height:100vh\"></{of}>",
            escaped(url)
        );
    }
    if is_text || kind.is_empty() {
        let text = String::from_utf8_lossy(body);
        return format!(
            "{start}<pre style=\"white-space:pre-wrap;overflow-wrap:anywhere\">{}</pre>",
            escaped(&text)
        );
    }
    String::from(start)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn login_fill_is_bound_to_a_normal_committed_tab_and_its_origin() {
        let (mut b, _) = broker();
        let (tx, rx) = channel();
        let p = &mut b.pages.get_mut(&1).unwrap().1;
        p.to = tx;
        b.tabs.get_mut(&1).unwrap().next = 1;
        let fill = |tab, doc: u64, origin: &str| {
            Msg::new(b'@', tab)
                .num(doc)
                .with(origin)
                .num(4)
                .num(5)
                .with("test")
                .with("dummy")
        };
        let origin = "https://front.example";
        b.window(fill(1, 1, origin)); // private / ineligible
        b.pages.get_mut(&1).unwrap().1.logins = true;
        b.window(fill(1, 1, "https://front.example:8443"));
        b.window(fill(2, 1, origin));
        b.window(fill(1, 2, origin));
        b.tabs.get_mut(&1).unwrap().next = 3;
        b.window(fill(1, 1, origin));
        assert!(rx.try_recv().is_err());
        b.tabs.get_mut(&1).unwrap().next = 1;
        b.window(fill(1, 1, origin));
        assert!(rx.try_recv().is_ok());
    }

    #[test]
    fn a_request_reads_back_as_it_was_written() {
        let mut r = Request::by_hand("https://example.com/a");
        r.method = "POST".into();
        r.body = b"x=1".to_vec().into();
        r.headers = vec![("A".into(), "b".into())];
        let back = read_request(&write_request(Msg::new(b'R', 1), &r), 0);
        assert_eq!((&back.method, &back.url), (&r.method, &r.url));
        assert_eq!((back.step, back.rank), (r.step, r.rank));
        assert_eq!(
            (back.follow, back.credentials, back.report),
            (true, true, false)
        );
        assert_eq!((back.body, back.headers), (r.body, r.headers));
    }

    /// A broker with one page in each of two tabs, and what it says to the
    /// network process.
    fn broker() -> (Broker, std::sync::mpsc::Receiver<Msg>) {
        let (net, said) = channel();
        let mut b = Broker {
            news: sync_channel(1).0,
            net,
            tabs: HashMap::new(),
            pages: HashMap::new(),
            flights: HashMap::new(),
            heard: HashMap::new(),
            counter: 100,
            jar: Jar::new(),
            kept: HashMap::new(),
            fresh: Fresh::with_room(MOST_FRESH, FRESH_PICTURE),
            blocks: false,
            still: false,
            loud: HashSet::new(),
            folder: None,
            unwritten: HashSet::new(),
            lines: HashMap::new(),
            lost: HashMap::new(),
            as_text: HashSet::new(),
            opening: VecDeque::new(),
        };
        for tab in [1, 2] {
            let page = u64::from(tab);
            let url = "https://front.example/";
            let p = Page {
                logins: false,
                // Any program will do that ends with its input.
                child: Command::new("/bin/cat")
                    .stdin(Stdio::piped())
                    .spawn()
                    .unwrap(),
                to: channel().0,
                origin: "https://front.example".into(),
                owner: Owner::at(url),
                url: kobo_web_document::Url::parse(url).unwrap(),
            };
            b.pages.insert(page, (tab, p));
            b.tabs.entry(tab).or_default().page = Some(page);
        }
        (b, said)
    }
    fn ask(b: &mut Broker, tab: u32, id: u64, url: &str, rank: Rank) {
        let mut r = Request::by_hand(url);
        (r.step, r.rank) = (Step::No, rank);
        b.page(u64::from(tab), write_request(Msg::new(b'R', 0).num(id), &r));
    }
    /// The numbers and addresses of what was sent for, and the numbers of what
    /// was called off, since this was asked last.
    fn sent(said: &std::sync::mpsc::Receiver<Msg>) -> (Vec<(u64, String)>, Vec<u64>) {
        let (asked, off): (Vec<Msg>, Vec<Msg>) = said.try_iter().partition(|m| m.kind == b'R');
        let asked = asked.iter().map(|m| (m.get(0), m.text(2))).collect();
        (asked, off.iter().map(|m| m.get(0)).collect())
    }
    fn answered(b: &mut Broker, number: u64, is_shared: bool) {
        b.answer(
            Msg::new(b'H', 0)
                .num(number)
                .num(u8::from(is_shared))
                .num(200)
                .with(""),
        );
    }

    #[test]
    fn a_host_with_one_connection_for_all_gets_more_at_once_than_six() {
        let (mut b, said) = broker();
        for id in 0..90 {
            ask(
                &mut b,
                1,
                id,
                &format!("https://files.example/{id}"),
                Rank::Usual,
            );
        }
        let (first, _) = sent(&said);
        assert_eq!(first.len(), WITH_ONE_HOST);
        answered(&mut b, first[0].0, true);
        assert_eq!(sent(&said).0.len(), 1 + OVER_ONE_CONNECTION - WITH_ONE_HOST);
        // It has gone back to the older way, and what is there runs out first.
        answered(&mut b, first[1].0, false);
        assert_eq!(sent(&said).0.len(), 0);
        assert_eq!(b.flights.len(), OVER_ONE_CONNECTION - 1);
    }

    #[test]
    fn a_file_is_asked_for_once_by_the_pages_of_a_site() {
        let (mut b, said) = broker();
        let (to, gets) = channel();
        b.pages.get_mut(&2).unwrap().1.to = to;
        let file = "https://files.example/a.js";
        ask(&mut b, 1, 7, file, Rank::First);
        let number = sent(&said).0[0].0;
        let m = Msg::new(b'H', 0).num(number).num(1).num(200).with("body");
        let m = m.with("cache-control").with("max-age=60");
        b.answer(m.with("set-cookie").with("a=1"));
        ask(&mut b, 2, 8, file, Rank::First);
        assert_eq!(sent(&said).0.len(), 0);
        let m = gets.try_iter().find(|m| m.kind == b'H').unwrap();
        assert_eq!((m.get::<u64>(0), m.text(3)), (8, "body".into()));
        assert_eq!(m.pairs(4).len(), 1);
        b.pages.get_mut(&2).unwrap().1.origin = "https://other.example".into();
        ask(&mut b, 2, 9, file, Rank::First);
        assert_eq!(sent(&said).0.len(), 1);
        // The owner wants everything gone.
        b.pages.get_mut(&2).unwrap().1.origin = "https://front.example".into();
        b.window(Msg::new(b'c', 2));
        ask(&mut b, 2, 10, file, Rank::First);
        assert_eq!(sent(&said).0.len(), 1);
    }

    #[test]
    fn a_server_is_asked_whether_a_kept_file_has_changed() {
        let (mut b, said) = broker();
        let (to, gets) = channel();
        b.pages.get_mut(&1).unwrap().1.to = to;
        let file = "https://files.example/a.js";
        let mark = |b: &Broker, number: u64| {
            let mut all = b.flights[&number].request.headers.iter();
            all.find(|h| asks_whether(&h.0)).map(|h| h.1.clone())
        };
        let kept = |b: &mut Broker, number: u64| {
            let m = Msg::new(b'H', 0).num(number).num(1).num(200).with("body");
            let m = m.with("cache-control").with("no-cache");
            b.answer(m.with("etag").with("one"));
        };
        let same = |number: u64| Msg::new(b'H', 0).num(number).num(1).num(304).with("");
        ask(&mut b, 1, 7, file, Rank::First);
        let first = sent(&said).0[0].0;
        assert_eq!(mark(&b, first), None);
        kept(&mut b, first);
        ask(&mut b, 1, 8, file, Rank::First);
        let second = sent(&said).0[0].0;
        assert_eq!(mark(&b, second).as_deref(), Some("one"));
        b.answer(same(second));
        let got = |m: Msg| (m.get::<u64>(0), m.get::<u16>(1), m.text(3));
        let all: Vec<_> = gets
            .try_iter()
            .filter(|m| m.kind == b'H')
            .map(got)
            .collect();
        assert_eq!(all, [(7, 200, "body".into()), (8, 200, "body".into())]);
        // It is thrown out while the question is on its way, so it is sent for
        // once more, without one.
        ask(&mut b, 1, 9, file, Rank::First);
        let third = sent(&said).0[0].0;
        b.fresh.clear();
        b.answer(same(third));
        let again = sent(&said).0[0].0;
        assert_eq!(mark(&b, again), None);
        assert!(gets.try_iter().all(|m| m.kind != b'H'));
        kept(&mut b, again);
        assert_eq!(got(gets.try_iter().find(|m| m.kind == b'H').unwrap()).0, 9);
    }

    #[test]
    fn servers_that_never_answer_leave_room_for_others_and_for_other_tabs() {
        let (mut b, said) = broker();
        for id in 0..200 {
            ask(
                &mut b,
                1,
                id,
                &format!("https://gone{}.example/{id}", id / 6),
                Rank::Usual,
            );
        }
        assert_eq!(sent(&said).0.len(), OF_ONE_TAB);
        ask(&mut b, 2, 1, "https://good.example/", Rank::Picture);
        assert_eq!(sent(&said).0.len(), 1);
    }

    #[test]
    fn what_can_wait_leaves_the_connection_to_what_cannot_but_not_for_ever() {
        let (mut b, said) = broker();
        ask(&mut b, 1, 0, "https://front.example/sheet", Rank::First);
        for id in 1..40 {
            ask(
                &mut b,
                1,
                id,
                &format!("https://p{id}.example/"),
                Rank::Picture,
            );
        }
        ask(&mut b, 1, 50, "https://data.example/", Rank::Usual);
        let (first, _) = sent(&said);
        assert_eq!(first.len(), 1 + BESIDE_THE_FIRST + 1);
        let sheet = b.flights.get_mut(&first[0].0).unwrap();
        sheet.since = sheet.since.checked_sub(FIRST_FOR).unwrap();
        // One whose server is known to be there is waited for.
        b.heard.insert("front.example".into(), true);
        b.more();
        assert_eq!(sent(&said).0.len(), 0);
        b.heard.clear();
        b.more();
        assert_eq!(sent(&said).0.len(), 39 - BESIDE_THE_FIRST);
    }

    #[test]
    fn what_a_page_no_longer_wants_is_ended_and_its_place_is_free_at_once() {
        let (mut b, said) = broker();
        for id in 0..8 {
            ask(
                &mut b,
                1,
                id,
                &format!("https://files.example/{id}"),
                Rank::Usual,
            );
        }
        let (first, _) = sent(&said);
        b.page(1, Msg::new(b'K', 0).num(0));
        let (next, off) = sent(&said);
        assert_eq!(off, [first[0].0]);
        assert_eq!(next.len(), 1);
        assert_eq!(next[0].1, "https://files.example/6");
        // The answer may have been on its way already.
        answered(&mut b, first[0].0, false);
        assert_eq!(b.flights.len(), WITH_ONE_HOST);
    }

    #[test]
    fn a_page_that_is_left_takes_its_requests_along_except_for_reports() {
        let (mut b, said) = broker();
        let mut report = Request::by_hand("https://front.example/seen");
        (report.step, report.report) = (Step::No, true);
        b.page(1, write_request(Msg::new(b'R', 0).num(9), &report));
        for id in 0..5 {
            ask(
                &mut b,
                1,
                id,
                &format!("https://files.example/{id}"),
                Rank::Usual,
            );
        }
        ask(&mut b, 2, 1, "https://files.example/other", Rank::Usual);
        ask(&mut b, 2, 2, "https://files.example/waits", Rank::Usual);
        let (first, _) = sent(&said);
        assert_eq!(first.len(), 7);
        b.window(Msg::new(b'x', 1));
        let (next, mut off) = sent(&said);
        off.sort_unstable();
        assert_eq!(off, first[1..6].iter().map(|f| f.0).collect::<Vec<_>>());
        assert_eq!(next.len(), 1);
        assert_eq!(next[0].1, "https://files.example/waits");
        let left = b.flights.values().filter(|f| f.tab == 1);
        assert!(left.map(|f| f.request.report).eq([true]));
    }

    #[test]
    fn only_protected_addresses_are_asked_for() {
        let to = |u: &str| protected(u).map(|u| u.href());
        assert_eq!(
            to("http://example.com/a").as_deref(),
            Some("https://example.com/a")
        );
        assert_eq!(to("file:///etc/passwd"), None);
        assert_eq!(to("javascript:alert(1)"), None);
    }

    #[test]
    fn a_file_in_place_of_a_page_cannot_write_into_what_is_shown_of_it() {
        let shown = stand_in(
            "text/plain",
            "https://e.com/",
            b"</pre><script>alert(1)</script>",
        );
        assert!(!shown.contains("<script>"));
        let shown = stand_in("image/png", "https://e.com/\"onerror=\"x", b"");
        assert!(!shown.contains("\"onerror"));
    }
}
