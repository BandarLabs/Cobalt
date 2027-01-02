//! Stands between the window, the pages and the network.
//!
//! It never reads what comes from the web, only the messages of the other
//! processes. A page may be somebody else's by the time it writes to us, so
//! what it says of itself is checked against what was put into it.

#[path = "lend.rs"]
mod lend;
#[path = "sleep.rs"]
mod sleep;

use crate::fetch::{END, MORE};
use crate::fresh::{Fresh, Key};
use crate::jar::Answer;
use crate::kept::{Folder, Store};
use crate::wire::Msg;
use crate::{agent, left_out};
use kobo_page::cookies::{Jar, Owner, Step, Why};
use kobo_page::net::{Head, Mode, Rank, Request, Site};
use kobo_page::url::Url;
use std::collections::{HashMap, HashSet, VecDeque};
use std::io::{stdin, stdout, BufReader, Write};
use std::os::fd::OwnedFd;
use std::os::unix::net::UnixStream;
#[cfg(any(test, not(target_os = "linux")))]
use std::process::Command;
use std::process::{Child, Stdio};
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
/// Redirect between a page and a direct transport, in both directions.
pub(crate) const REDIRECT: u8 = 29;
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
/// And that nobody sees it yet.
pub const HIDDEN: &str = ":hidden";
/// Nor of this: what stands here of the page is its beginning. The rest comes in
/// letters [`MORE`], and [`END`] says that there is no more.
pub const GOES_ON: &str = ":goes-on";
/// Pairs of what a site keeps in one message, of which each is two fields.
const PAIRS: usize = 1000;
const DOCUMENT: u64 = u64::MAX;
/// Stands for what was typed and is no address. No site can have this name.
const NOWHERE: &str = "https://nowhere.invalid/";
/// A page that takes more memory than this is ended, in megabytes.
const MOST_MEMORY: u64 = 1536;
/// What the scripts of one site may have kept, in bytes.
const MOST_KEPT: usize = 2 * kobo_page::storage::QUOTA;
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
/// Before the address of a page whose source is to be read.
const SOURCE: &str = "view-source:";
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
/// The same for the one that draws for a page. It gets at the graphics
/// processor and the memory that pictures are kept in, and at what compiles
/// shaders. The system asks for the folders that this program is in, which gives
/// it their names and nothing in them.
pub const GPU_RULES: &str = r#"(version 1)
(deny default)
(allow process-exec* (literal (param "EXE")))
(allow file-read* (literal (param "EXE")) (literal "/") (literal "/dev/urandom")
  (subpath "/usr/lib") (subpath "/System/Library") (subpath "/System/Volumes/Preboot/Cryptexes"))
(allow file-read-metadata (literal "/usr") (literal "/private") (literal "/private/var"))
(allow sysctl-read)
(allow iokit-open (iokit-user-client-class "IOSurfaceRootUserClient" "AGXDeviceUserClient"))
(allow file-read-metadata (path-ancestors (param "EXE")))
(allow mach-lookup (global-name "com.apple.MTLCompilerService"))
"#;
/// The same for the one that reads a PDF. The system's own reader has to find
/// the program it is part of, so it sees the names in that one folder.
#[cfg(not(target_os = "linux"))]
pub const PAPER_RULES: &str = r#"(version 1)
(deny default)
(allow process-exec* (literal (param "EXE")))
(allow file-read* (literal (param "EXE")) (literal (param "DIR")) (literal "/") (literal "/dev/urandom")
  (subpath "/usr/lib") (subpath "/System/Library") (subpath "/System/Volumes/Preboot/Cryptexes"))
(allow file-read-metadata (literal "/usr") (literal "/private") (literal "/private/var"))
(allow file-read-metadata (path-ancestors (param "EXE")))
(allow sysctl-read)
"#;
/// Where the page that shows a PDF asks for what is in it. No page can get
/// there over the network, and only that one is answered.
const PAPER: &str = "https://paper.invalid/";
/// The number of a picture for the window, which is none that a page has.
const ON_PAPER: u64 = u64::MAX;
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
    /// From the one that reads the PDF of a page.
    Paper(u64, Msg),
    PaperGone(u64),
    Net(Msg),
    NetGone,
    Look,
}

/// The PDF that a page shows, and who reads it.
struct Paper {
    reader: Drawer,
    to: Sender<Msg>,
    body: Vec<u8>,
    name: String,
    /// What the page still waits for.
    asked: HashSet<u64>,
}
/// Works for a page and ends with it.
struct Drawer(Child);
impl Drop for Drawer {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}
struct Page {
    child: Child,
    /// The other end of what it speaks into when it wants something drawn,
    /// until there is somebody who hears it.
    ear: Option<UnixStream>,
    drawer: Option<Drawer>,
    paper: Option<Paper>,
    logins: bool,
    to: Sender<Msg>,
    origin: String,
    owner: Option<Owner>,
    url: kobo_web_document::Url,
    /// The origins of whose `localStorage` it has been told.
    reads: HashSet<String>,
    /// It has something that loading it again would not bring back.
    stays: bool,
    /// Somebody has clicked in it or pressed a key, which may have changed
    /// something of it.
    is_clicked: bool,
    lent: lend::Lent,
}
#[derive(Default)]
struct Tab {
    size: [String; 3],
    /// What its window has said of the display.
    beat: Option<Msg>,
    /// Its window puts tiles together and scrolls them by itself.
    has_tiles: bool,
    /// Which page is in it, and which will be once it has come.
    page: Option<u64>,
    next: u64,
    /// The page whose article is shown in its place. It goes on as it was when
    /// the reader comes back to it.
    behind: Option<u64>,
    /// Nobody sees the window of this tab.
    is_hidden: bool,
    rest: sleep::Rest,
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
    since: Instant,
    /// Under which its answer is kept for the next page of the site.
    key: Option<Key>,
    /// It asks whether the answer that is kept is still the same.
    whether: bool,
    /// It is a page that is being shown while the rest of it comes.
    is_shown: bool,
    /// It went out before everything that sites had left was cleared, so
    /// nothing that comes with its answer is kept.
    is_past: bool,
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
    /// The cookies are not written yet as they are now.
    owes_cookies: bool,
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
    sleep: sleep::Sleep,
    /// The window can read what its pages write in memory, and how many pieces
    /// of that there have been.
    lends: bool,
    boards: u64,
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
        owes_cookies: false,
        unwritten: HashSet::new(),
        lines: HashMap::new(),
        lost: HashMap::new(),
        as_text: HashSet::new(),
        opening: VecDeque::new(),
        sleep: sleep::Sleep::default(),
        lends: false,
        boards: 0,
    };
    for n in heard {
        match n {
            News::Window(m) => b.window(m),
            News::Page(page, m) => b.page(page, m),
            News::PageGone(page) => b.gone(page),
            News::Paper(page, m) => b.paper_says(page, m),
            News::PaperGone(page) => b.paper_gone(page),
            News::Net(m) => b.answer(m),
            News::Look => {
                b.look();
                b.looks_for_tired_ones();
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
    let mut child = program(what, rules)?
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()?;
    let pipes = child.stdin.take().zip(child.stdout.take());
    let (i, o) = pipes.ok_or(std::io::ErrorKind::BrokenPipe)?;
    Ok((child, i, o))
}
/// A page, with something to speak into for whoever draws for it, and something
/// that it is given memory over.
fn start_page() -> std::io::Result<(Started, [UnixStream; 2])> {
    let (mouth, ear) = crate::hand::pair()?;
    let (takes, gives) = UnixStream::pair()?;
    let mut c = program("page", PAGE_RULES)?;
    let c = c.stdin(Stdio::piped()).stdout(Stdio::piped());
    // Nobody else is started meanwhile, as one thread does all of that.
    let mut child = crate::hand::over(&mouth, |mouth| {
        crate::hand::over(&takes, |takes| {
            c.arg(mouth.to_string()).arg(takes.to_string()).spawn()
        })
    })?;
    let pipes = child.stdin.take().zip(child.stdout.take());
    let (i, o) = pipes.ok_or(std::io::ErrorKind::BrokenPipe)?;
    Ok(((child, i, o), [ear, gives]))
}
fn start_drawer(ear: UnixStream) -> std::io::Result<Drawer> {
    let other = OwnedFd::from(ear.try_clone()?);
    let mut c = program("gpu", GPU_RULES)?;
    let c = c.stdin(OwnedFd::from(ear)).stdout(other);
    Ok(Drawer(c.spawn()?))
}
#[cfg(target_os = "linux")]
fn start_reader() -> std::io::Result<Started> {
    Err(std::io::ErrorKind::Unsupported.into())
}
/// Whoever reads PDFs for pages is a program of its own beside this one, as the
/// system's reader comes with all that windows need.
#[cfg(not(target_os = "linux"))]
fn start_reader() -> std::io::Result<Started> {
    let own = std::env::current_exe()?.canonicalize()?;
    let reader = own.with_file_name("smalt-paper");
    let folder = reader.parent().unwrap_or(&reader);
    let mut child = Command::new("/usr/bin/sandbox-exec")
        .arg("-D")
        .arg(format!("EXE={}", reader.display()))
        .arg("-D")
        .arg(format!("DIR={}", folder.display()))
        .args(["-p", PAPER_RULES])
        .arg(&reader)
        .env_clear()
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()?;
    let pipes = child.stdin.take().zip(child.stdout.take());
    let (i, o) = pipes.ok_or(std::io::ErrorKind::BrokenPipe)?;
    Ok((child, i, o))
}
#[cfg(target_os = "linux")]
use crate::linux::program;
#[cfg(not(target_os = "linux"))]
fn program(what: &str, rules: &str) -> std::io::Result<Command> {
    let own = std::env::current_exe()?.canonicalize()?;
    // The clock of this place is all that a page learns of where it runs.
    // It also learns whether this computer has a decoder for AV1.
    let has_av1 = std::env::var(AV1).unwrap_or_default();
    let mut c = Command::new("/usr/bin/sandbox-exec");
    c.arg("-D")
        .arg(format!("EXE={}", own.display()))
        .args(["-p", rules])
        .arg(&own)
        .arg(what)
        .env_clear()
        .env(AV1, has_av1);
    Ok(c)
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
#[cfg(test)]
thread_local! {
    /// What a test has the window told.
    static TOLD: std::cell::RefCell<Vec<Msg>> = const { std::cell::RefCell::new(Vec::new()) };
}
fn tell(m: &Msg) {
    #[cfg(test)]
    TOLD.with(|t| t.borrow_mut().push(m.clone()));
    // The window is gone when this fails, and the end of its pipe says so too.
    let _ = m.send(&mut stdout().lock());
}

fn allows(p: &Page, url: &str, report: bool, blocks: bool) -> bool {
    kobo_web_document::Url::parse(url).is_ok_and(|url| {
        let to = url.upgraded();
        !(blocks && left_out::is_left_out(&p.url, &to))
            && (!report || left_out::is_same_owner(&p.url, &to))
    })
}

pub fn write_request(m: Msg, r: &Request) -> Msg {
    let step = match r.step {
        Step::No => 0,
        Step::Frame => 1,
        Step::Page => 2,
    };
    let rank = r.rank as u8;
    let flags = [
        r.follow,
        r.credentials,
        r.sent_on,
        r.report,
        r.includes,
        r.by_reader,
        r.is_own_affair,
        r.is_for_somebody,
        r.is_safe,
        r.is_made_safe,
    ];
    let flags: String = flags.map(|on| if on { '1' } else { '0' }).iter().collect();
    let ways = r.ways.written();
    let mut m = m
        .with(&*r.method)
        .with(&*r.url)
        .with(&r.body[..])
        .num(step)
        .num(rank)
        .with(flags)
        .with(r.initiator)
        .with(&*r.front)
        .with(&*r.from)
        .with(r.policy)
        .with(&*r.told)
        .with(r.dest)
        .num(r.mode as u8)
        .num(r.site as u8)
        .num(ways.len());
    for (name, value) in ways.iter().chain(&r.headers) {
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
/// What something may become, see [`Request::dest`].
const BECOMES: [&str; 15] = [
    "document",
    "embed",
    "font",
    "frame",
    "iframe",
    "image",
    "json",
    "object",
    "script",
    "sharedworker",
    "style",
    "text",
    "track",
    "worker",
    "",
];
/// Headers that ask whether a file has changed.
fn asks_whether(name: &str) -> bool {
    ["if-none-match", "if-modified-since"].contains(&&*name.to_ascii_lowercase())
}
fn read_request(m: &Msg, at: usize) -> Request {
    let flags = m.text(at + 5);
    let on = |n: usize| flags.as_bytes().get(n) == Some(&b'1');
    // One of the words that are known here.
    let word = |all: &[&'static str], n: usize| {
        let said = m.text(at + n);
        all.iter().copied().find(|w| *w == said).unwrap_or("")
    };
    let mut ways = m.pairs(at + 15);
    let headers = ways.split_off(m.get::<usize>(at + 14).min(ways.len()));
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
        includes: on(4),
        by_reader: on(5),
        is_own_affair: on(6),
        is_for_somebody: on(7),
        is_safe: on(8),
        is_made_safe: on(9),
        initiator: word(&STARTS, 6),
        front: m.text(at + 7),
        from: m.text(at + 8),
        policy: kobo_page::fetch::policy::known(&m.text(at + 9)).unwrap_or(""),
        told: m.text(at + 10),
        dest: word(&BECOMES, 11),
        mode: match m.get::<u8>(at + 12) {
            0 => Mode::Navigate,
            1 => Mode::SameOrigin,
            2 => Mode::NoCors,
            _ => Mode::Cors,
        },
        // A page has always asked for it, whatever it says.
        site: match m.get::<u8>(at + 13) {
            0 | 1 => Site::Own,
            2 => Site::Near,
            _ => Site::Foreign,
        },
        ways: kobo_page::csp::Ways::read(ways),
        headers,
        ..Request::default()
    }
}

fn redirect_target(r: &Request, last: &Url, to: &str) -> Option<Url> {
    let mut u = Url::parse(to, Some(last))?;
    if u.fragment.is_none() {
        u.fragment.clone_from(&last.fragment);
    }
    Some(r.led_to(u))
}

/// A host using the page pipe directly can return a redirect with the
/// original request. Reuse the browser's request policy at every hop.
pub(crate) fn redirect(mut m: Msg) -> Result<Msg, &'static str> {
    // id, status, hop, number of header pairs, headers, original request
    let id = m.get::<u64>(0);
    let status = m.get::<u16>(1);
    let hop = m.get::<u32>(2);
    if !matches!(status, 301..=303 | 307 | 308) || !(1..HOPS).contains(&hop) {
        return Err("invalid redirect or too many redirects");
    }
    let start = m.get::<usize>(3).saturating_mul(2).saturating_add(4);
    if m.fields.len().saturating_sub(start) < 15 {
        return Err("missing request");
    }
    let mut r = read_request(&m, start);
    if !r.follow {
        return Err("redirect not requested");
    }
    m.fields.truncate(start);
    let head = Head {
        url: r.url.clone(),
        status,
        headers: m.pairs(4),
        ..Head::default()
    };
    if let Some(why) = r.refuses(&head) {
        return Err(why);
    }
    let last = Url::parse(&r.url, None).ok_or("invalid request URL")?;
    let next = head
        .header("location")
        .and_then(|s| redirect_target(&r, &last, s))
        .ok_or("invalid redirect URL")?;
    if !matches!(&*next.scheme, "http" | "https")
        || !next.username.is_empty()
        || !next.password.is_empty()
    {
        return Err("redirect refused");
    }
    if let Some(stop) = r.is_stopped_at(&next) {
        // Match the native broker. The page needs the refused destination
        // to dispatch its policy violation event. No further request is sent.
        return Ok(stopped(id, 0, stop));
    }
    r.is_sent_on(&head, &last, &next);
    r.url = next.href();
    Ok(write_request(Msg::new(REDIRECT, 0).num(hop).num(id), &r))
}

fn stopped(id: u64, tab: u32, stop: Head) -> Msg {
    Msg::new(b'H', tab)
        .num(id)
        .num(stop.status)
        .with(stop.url)
        .with("")
}

#[test]
fn a_stopped_redirect_reports_its_destination_to_the_page() {
    let mut r = Request::get("https://first.example/");
    r.mode = Mode::SameOrigin;
    r.from = "https://first.example".into();
    let other = "https://other.example/next";
    let reply = Msg::new(REDIRECT, 0)
        .num(17)
        .num(302)
        .num(1)
        .num(1)
        .with("Location")
        .with(other);
    let message = redirect(write_request(reply, &r)).unwrap();
    assert_eq!(message.kind, b'H');
    assert_eq!(message.get::<u64>(0), 17);
    assert_eq!(message.text(2), other);
    assert!(message.bytes(3).is_empty());
}

#[test]
fn page_pipe_redirect_uses_the_remaining_referrer_and_request_policy() {
    let mut r = Request::get("https://one.example/first");
    r.mode = Mode::NoCors;
    r.from = "https://one.example".into();
    r.told = "https://one.example/page?private".into();
    r.policy = "strict-origin-when-cross-origin";
    r.say_from(&Url::parse(&r.url, None).unwrap());
    let hop = |r: &Request, url: &str| {
        let reply = Msg::new(REDIRECT, 0)
            .num(42)
            .num(302)
            .num(1)
            .num(1)
            .with("Location")
            .with(url);
        redirect(write_request(reply, r)).map(|m| {
            assert_eq!(m.kind, REDIRECT);
            assert_eq!(m.get::<u32>(0), 1);
            assert_eq!(m.get::<u64>(1), 42);
            read_request(&m, 2)
        })
    };
    let away = hop(&r, "https://two.example/away").unwrap();
    assert_eq!(away.referrer(), Some("https://one.example/"));
    let back = hop(&away, "https://one.example/again").unwrap();
    assert_eq!(back.referrer(), Some("https://one.example/"));
    assert!(hop(&r, "file:///tmp/file").is_err());
    r.follow = false;
    assert!(hop(&r, "/other").is_err());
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

/// What kind of answer a request takes if it says nothing of that itself.
fn accepted(r: &Request) -> &str {
    let own = r
        .headers
        .iter()
        .find(|h| h.0.eq_ignore_ascii_case("accept"));
    let is_picture = matches!(r.initiator, "img" | "css") && r.rank != Rank::Font;
    own.map_or(if is_picture { PICTURES } else { "*/*" }, |h| &h.1)
}
/// A server that has the same thing in several kinds gives each request the one
/// it takes, so what it gave is kept for requests that take the same.
fn of_kind(mut key: Key, r: &Request) -> Key {
    key.headers.push((":accept".into(), accepted(r).into()));
    key
}
fn varies_by_kind(headers: &[(String, String)]) -> bool {
    let vary = headers.iter().filter(|h| h.0.eq_ignore_ascii_case("vary"));
    { vary.flat_map(|h| h.1.split(',')) }.any(|v| v.trim().eq_ignore_ascii_case("accept"))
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
        let (stays, is_click) = (sleep::leaves_something(&m), matches!(m.kind, b'd' | b'k'));
        if stays || is_click {
            let page = self.tabs.get(&tab).and_then(|t| t.page);
            if let Some((_, p)) = page.and_then(|p| self.pages.get_mut(&p)) {
                p.stays |= stays;
                p.is_clicked |= is_click;
            }
        }
        match m.kind {
            crate::logins::KIND => {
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
                    None => {
                        let mut r = Request::by_hand(&m.text(0));
                        r.headers.extend(accepts());
                        r
                    }
                };
                self.go(tab, r, false);
            }
            b'r' => {
                let size = [m.text(0), m.text(1), m.text(2)];
                self.tabs.entry(tab).or_default().size = size;
                self.pass(m);
            }
            b';' => {
                self.tabs.entry(tab).or_default().beat = Some(m.clone());
                self.pass(m);
            }
            b'h' => {
                self.tabs.entry(tab).or_default().has_tiles = m.get::<u8>(0) == 1;
                self.pass(m);
            }
            b'Q' => {
                let t = self.tabs.entry(tab).or_default();
                t.is_hidden = m.get::<u8>(0) == 1;
                t.rest.is_seen(!t.is_hidden);
                self.pass(m);
            }
            sleep::KIND => self.sleep.hears(&m),
            crate::board::KIND => self.window_says_of_board(&m),
            // Back from its article to the page itself.
            b'|' => self.leaves_article(tab),
            b'x' => {
                self.close(tab);
                self.tabs.remove(&tab);
                self.call_off(|f| f.tab == tab && !f.request.report);
                self.more();
            }
            // Whoever waits has had enough of it.
            b'X' => {
                let t = self.tabs.entry(tab).or_default();
                // The page that is there stays the one of this tab.
                t.next = t.page.unwrap_or(0);
                // Those that nobody has sent for yet are waited for as well.
                let mut asked: Vec<_> = { t.wanted.drain(..) }.map(|w| (w.page, w.id)).collect();
                let out = self.flights.values();
                let out = out.filter(|f| f.tab == tab && f.id != DOCUMENT && !f.request.report);
                asked.extend(out.map(|f| (f.page, f.id)));
                // What has come of a page is all that there will be of it.
                for f in self.flights.values().filter(|f| f.tab == tab && f.is_shown) {
                    if let Some((_, p)) = self.pages.get(&f.page) {
                        let _ = p.to.send(Msg::new(END, tab).with("stopped"));
                    }
                }
                self.call_off(|f| f.tab == tab && !f.request.report);
                for (page, id) in asked {
                    if let Some((_, p)) = self.pages.get(&page) {
                        let _ = p.to.send(Msg::new(b'X', tab).num(id).with("stopped"));
                    }
                }
                tell(&Msg::new(b'L', tab).num(0));
                self.more();
            }
            b'j' if m.fields.len() == 3 => self.paper_wanted(tab, &m),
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
                // What is on its way was asked for with all that.
                for f in self.flights.values_mut() {
                    (f.is_past, f.key) = (true, None);
                }
                for (page, (tab, p)) in &self.pages {
                    let _ =
                        p.to.send(Msg::new(b'@', *tab).with(self.cookies_for(*page)));
                    let _ = p.to.send(Msg::new(b'Y', *tab));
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
        if let Some(url) = request.url.strip_prefix(SOURCE) {
            request.url = url.into();
            self.as_text.insert(page);
        }
        let t = self.tabs.entry(tab).or_default();
        t.next = page;
        (t.asked, t.fresh, t.left_out, t.bytes) = (0, 0, 0, 0);
        let m = Msg::new(b'N', tab).with(&*request.url);
        tell(&m.num(u8::from(replaces)));
        self.changes_its_mind(tab);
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
            since: Instant::now(),
            key: None,
            whether: false,
            is_shown: false,
            is_past: false,
        });
    }

    /// Another page is wanted than the one that was asked for. What is shown goes
    /// on until that one has come, as it may turn out to be a file.
    fn changes_its_mind(&mut self, tab: u32) {
        self.call_off(|f| f.tab == tab && f.id == DOCUMENT && !f.is_shown);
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
                "accept-encoding",
                "transfer-encoding",
                "te",
                "expect",
                "upgrade",
            ];
            // A part is asked for where all of a file would be read.
            let is_part = name.eq_ignore_ascii_case("range") && f.request.method != "GET";
            if is_part || own.iter().any(|o| name.eq_ignore_ascii_case(o)) {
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
        let page = self.pages.get(&f.page);
        let host = match page.filter(|_| f.request.step != Step::Page) {
            Some((_, p)) => p.url.host().to_string(),
            None => f.url.hostname(),
        };
        add("User-Agent", agent::of(&host));
        add("Accept", accepted(&f.request));
        add("Accept-Language", "en-US,en;q=0.5");
        let to = f.url.without_fragment();
        let cookies = self.jar.for_request(&to, &f.why);
        if !cookies.is_empty() {
            add("Cookie", &cookies);
        }
        self.counter += 1;
        let is_opened = f.id == DOCUMENT && f.request.method == "GET";
        let whose = match is_opened {
            true if self.as_text.contains(&f.page) => crate::fetch::OPENED_WHOLE,
            true => crate::fetch::OPENED,
            false => 0,
        };
        let mut m = Msg::new(b'R', whose)
            .num(self.counter)
            .with(&*f.request.method)
            .with(&*to)
            .with(&f.request.body[..]);
        for (name, value) in headers {
            m = m.with(name).with(value);
        }
        // It goes with the cookies of now.
        f.is_past = false;
        self.flights.insert(self.counter, f);
        let _ = self.net.send(m);
    }

    /// Writes down what is new of that which outlives the window.
    fn keep(&mut self) {
        let Some(folder) = &self.folder else {
            self.unwritten.clear();
            return;
        };
        // What cannot be written now, on a full disk say, is tried again.
        self.owes_cookies |= self.jar.take_changed();
        if self.owes_cookies {
            let done = folder.keep_cookies(&self.jar);
            self.owes_cookies = done.is_err();
            if let Err(why) = done {
                eprintln!("cookies could not be written: {why}");
            }
        }
        let kept = &self.kept;
        self.unwritten.retain(|origin| {
            let done = match kept.get(origin) {
                Some(all) => folder.keep_store(origin, all),
                None => Ok(()),
            };
            if let Err(why) = &done {
                eprintln!("what a site keeps could not be written: {why}");
            }
            done.is_err()
        });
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
            ("User-Agent", agent::of(p.url.host())),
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
            m = m.with(cookies).with(agent::of(p.url.host()));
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
        tell(&m.with(cookies).with(agent::of(&to.hostname())).with(what));
    }

    fn answer(&mut self, m: Msg) {
        if matches!(m.kind, b'(' | b'<') {
            return self.line_news(m);
        }
        if matches!(m.kind, MORE | END) {
            return self.page_goes_on(&m);
        }
        let Some(mut f) = self.flights.remove(&m.get(0)) else {
            return self.more();
        };
        let is_shared = m.text(1) == "1";
        let is_answer = matches!(m.kind, b'H' | b'h');
        if is_answer || is_shared {
            self.heard.insert(f.url.hostname(), is_shared);
        } else {
            self.heard.remove(&f.url.hostname());
        }
        if !is_answer {
            let why = m.text(2);
            if f.id == DOCUMENT && why == "TooLarge" && f.request.method == "GET" {
                // Too much for a page, so it is something to keep.
                self.stays(f.tab, f.page);
                self.save(f.tab, &f.url.href(), "", "whole");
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
        if !f.is_past {
            self.jar.answered(&f.url.href(), &headers, &f.why);
        }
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
        let head = Head {
            status,
            url: f.url.href(),
            headers: headers.clone(),
            ..Head::default()
        };
        // Neither an answer nor the way to another one is for a page that the
        // server does not lend it to.
        if let Some(why) = f.request.refuses(&head) {
            if let Some((_, p)) = self.pages.get(&f.page) {
                let _ = p.to.send(Msg::new(b'X', f.tab).num(f.id).with(why));
            }
            return self.more();
        }
        if let (true, true, Some((_, to))) = (moved, f.request.follow, to) {
            let next = redirect_target(&f.request, &f.url, to);
            let next = next.and_then(|u| protected(&u.href()));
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
            if let Some(stop) = f.request.is_stopped_at(&next) {
                if let Some((_, p)) = self.pages.get(&f.page) {
                    let _ = p.to.send(stopped(f.id, f.tab, stop));
                }
                return self.more();
            }
            // The network process follows no redirects itself. Apply the same
            // page rules here as for an initial request, before the next hop.
            if f.id != DOCUMENT {
                if let Some((_, p)) = self.pages.get(&f.page) {
                    if !allows(p, &next.href(), f.request.report, self.blocks) {
                        self.tabs.entry(f.tab).or_default().left_out += 1;
                        let _ = p.to.send(Msg::new(b'X', f.tab).num(f.id).with("left out"));
                        return self.more();
                    }
                }
            }
            f.request.is_sent_on(&head, &f.url, &next);
            f.why = f.why.through(&f.url.href(), &f.request.method);
            f.url = next;
            return self.send(f);
        }
        if let Some(t) = self.tabs.get_mut(&f.tab) {
            t.bytes += m.bytes(3).len();
        }
        if f.id == DOCUMENT {
            if m.kind == b'h' {
                headers.push((GOES_ON.into(), "1".into()));
            }
            self.show(f.tab, f.page, &f.url.href(), status, m.bytes(3), headers);
            // What a form was answered with comes only once.
            if let Some((_, p)) = self.pages.get_mut(&f.page) {
                p.stays |= f.request.method != "GET";
            }
            // It keeps its place among what is under way, and is called off with
            // the page.
            if m.kind == b'h' && self.pages.contains_key(&f.page) {
                f.is_shown = true;
                self.flights.insert(m.get(0), f);
            } else if m.kind == b'h' {
                let _ = self.net.send(Msg::new(b'K', 0).num(m.text(0)));
            }
        } else {
            // Where a server leads on may be somewhere else the next time.
            if let Some(mut key) = f.key.take().filter(|_| f.hops == 0) {
                if varies_by_kind(&headers) {
                    key = of_kind(key, &f.request);
                }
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
                    let _ = p.to.send(Msg::new(b'@', f.tab).with(own));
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

    /// More of a page that is shown already, or its end.
    fn page_goes_on(&mut self, m: &Msg) {
        let number = m.get(0);
        let Some(f) = self.flights.get(&number) else {
            return;
        };
        let (tab, page) = (f.tab, f.page);
        if let Some(t) = self.tabs.get_mut(&tab) {
            t.bytes += m.bytes(1).len();
        }
        if let Some((_, p)) = self.pages.get(&page) {
            let _ = p.to.send(Msg::new(m.kind, tab).with(m.bytes(1)));
        }
        if m.kind == END {
            let is_front = self.tabs.get(&tab).is_some_and(|t| t.page == Some(page));
            if is_front && !m.bytes(1).is_empty() {
                // Half of a page looks like a whole one, so the window says it.
                tell(&Msg::new(b'%', tab));
            }
            self.flights.remove(&number);
            self.more();
        }
    }

    /// What was asked for is no page, so the tab keeps the one it has.
    fn stays(&mut self, tab: u32, page: u64) {
        if let Some(t) = self.tabs.get_mut(&tab).filter(|t| t.next == page) {
            t.next = t.page.unwrap_or(0);
            let goes_on = t.page.is_some_and(|page| {
                let mut all = self.flights.values();
                all.any(|f| f.page == page && f.is_shown)
            });
            tell(&Msg::new(b'L', tab).num(u8::from(goes_on)));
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
        let is_text = self.as_text.remove(&page);
        // There is nothing to show instead of what somebody may have written
        // into the page that is there.
        if matches!(status, 204 | 205) {
            return self.stays(tab, page);
        }
        let kind = headers
            .iter()
            .find(|h| h.0.eq_ignore_ascii_case("content-type"));
        let kind = kind.map_or(String::new(), |k| k.1.to_ascii_lowercase());
        let kind = kind.split(';').next().unwrap_or("").trim().to_string();
        let kind = if is_text { "text/plain".into() } else { kind };
        let html = is_page(&kind, body);
        let of = |name: &str| headers.iter().find(|h| h.0.eq_ignore_ascii_case(name));
        let how = of("content-disposition").map_or("", |h| &*h.1).trim();
        let is_kept = how.to_ascii_lowercase().starts_with("attachment");
        let name = file_name(how);
        let is_paper = status < 400 && !is_text && !is_kept && is_pdf(&kind, body);
        let reader = is_paper.then(start_reader).and_then(Result::ok);
        if status < 400 && !is_text && reader.is_none() && (is_kept || !(html || is_shown(&kind))) {
            tell(
                &Msg::new(b'w', tab)
                    .with(url)
                    .with(name_of(name, url))
                    .with(kind)
                    .with(body),
            );
            return self.stays(tab, page);
        }
        let made;
        let file = body;
        let body = if reader.is_some() {
            // It is ours, so nothing that the site says about its pages holds.
            headers = vec![("content-type".into(), "text/html; charset=utf-8".into())];
            include_bytes!("paper.html")
        } else if html {
            body
        } else {
            headers.retain(|h| !h.0.eq_ignore_ascii_case("content-type"));
            headers.push(("content-type".into(), "text/html; charset=utf-8".into()));
            made = stand_in(&kind, url, body);
            made.as_bytes()
        };
        // The way back to a source is by its own address.
        let shown = match is_text {
            true => format!("{SOURCE}{url}"),
            false => url.to_string(),
        };
        // What is no address at all is shown as one that leads nowhere.
        let url = match kobo_web_document::Url::parse(url) {
            Ok(_) => url,
            Err(_) => NOWHERE,
        };
        let Ok(document) = kobo_web_document::Url::parse(url) else {
            return;
        };
        let is_article = headers.iter().any(|h| h.0 == READER);
        match is_article {
            true => self.sets_aside(tab),
            false => self.close(tab),
        }
        let ((child, i, o), [ear, hand]) = match start_page() {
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
        let paper = reader.map(|(child, i, o)| {
            let to = writes(i);
            let _ = to.send(Msg::new(b'o', 0).with(file));
            reads(
                o,
                self.news.clone(),
                move |m| News::Paper(page, m),
                News::PaperGone(page),
            );
            Paper {
                reader: Drawer(child),
                to,
                body: file.to_vec(),
                name: name_of_paper(name, url),
                asked: HashSet::new(),
            }
        });
        let name = paper.as_ref().map(|p| p.name.clone());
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
            ear: Some(ear),
            drawer: None,
            paper,
            to,
            origin: Url::parse(url, None).map_or(String::new(), |u| u.origin()),
            owner: Owner::at(url),
            url: document,
            reads: HashSet::new(),
            stays: is_article || is_text || !(200..300).contains(&status),
            is_clicked: false,
            lent: lend::Lent::over(hand),
        };
        self.pages.insert(page, (tab, p));
        let cookies = self.cookies_for(page);
        let t = self.tabs.entry(tab).or_default();
        t.page = Some(page);
        let [w, h, scale] = t.size.clone();
        let (has_tiles, is_hidden, beat) = (t.has_tiles, t.is_hidden, t.beat.clone());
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
        if is_hidden {
            m = m.with(HIDDEN).with("1");
        }
        let mut arrival = Msg::new(b'D', tab)
            .with(shown)
            .num(status)
            .num(u8::from(is_article));
        if logins {
            let origin = Url::parse(url, None).map_or(String::new(), |u| u.origin());
            arrival = arrival.num(page).with(origin);
            m = m.with(":logins").with("1");
        }
        tell(&arrival);
        if let Some(name) = name {
            tell(&Msg::new(b'j', tab).with(&*name));
            tell(&Msg::new(b'T', tab).with(name));
        }
        if let Some((_, p)) = self.pages.get(&page) {
            let _ = p.to.send(m);
            if has_tiles {
                let _ = p.to.send(Msg::new(b'h', tab).num(1));
            }
            if let Some(beat) = beat {
                let _ = p.to.send(beat);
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

    // ---- PDFs ----

    /// The page asks its reader. That one answers what it can in its turn.
    fn paper_asked(&mut self, page: u64, id: u64, what: &str, body: &[u8]) {
        let Some((tab, p)) = self.pages.get_mut(&page) else {
            return;
        };
        let paper = p.paper.as_mut();
        let sent = paper.is_some_and(|paper| {
            paper.asked.insert(id);
            let m = Msg::new(b'R', 0).num(id).with(what).with(body);
            paper.to.send(m).is_ok()
        });
        if !sent {
            let _ =
                p.to.send(Msg::new(b'X', *tab).num(id).with("nobody reads it"));
        }
    }
    fn paper_says(&mut self, page: u64, m: Msg) {
        let Some((tab, p)) = self.pages.get_mut(&page) else {
            return;
        };
        let (id, tab) = (m.get::<u64>(0), *tab);
        if id == ON_PAPER {
            return tell(&Msg::new(b'j', tab).with(m.bytes(2)).with(m.bytes(3)));
        }
        let paper = p.paper.as_mut();
        if m.kind != b'H' || !paper.is_some_and(|paper| paper.asked.remove(&id)) {
            return;
        }
        let m = Msg::new(b'H', tab)
            .num(id)
            .num(m.get::<u16>(1))
            .with(PAPER)
            .with(m.bytes(3))
            .with("content-type")
            .with(m.bytes(2))
            .with("access-control-allow-origin")
            .with("*");
        let _ = p.to.send(m);
    }
    /// It ended, over a file that is not what it says it is perhaps.
    fn paper_gone(&mut self, page: u64) {
        let Some((tab, p)) = self.pages.get_mut(&page) else {
            return;
        };
        let Some(paper) = p.paper.as_mut() else {
            return;
        };
        // Whoever asks from now on hears at once that nobody listens.
        paper.to = channel().0;
        for id in paper.asked.drain() {
            let _ =
                p.to.send(Msg::new(b'X', *tab).num(id).with("nobody reads it"));
        }
        tell(&Msg::new(b'j', *tab).with("").with(""));
    }
    /// The window wants to save the file, or a picture of one of its pages to
    /// print.
    fn paper_wanted(&mut self, tab: u32, m: &Msg) {
        let page = self.tabs.get(&tab).and_then(|t| t.page);
        let page = page.and_then(|p| self.pages.get(&p));
        let Some(paper) = page.and_then(|p| p.1.paper.as_ref()) else {
            return;
        };
        if m.bytes(0) == b"dots" {
            let (n, wide) = (m.get::<u32>(1), m.get::<u32>(2));
            let what = format!("dots/{n}/{wide}");
            let _ = paper
                .to
                .send(Msg::new(b'R', 0).num(ON_PAPER).with(what).with(""));
            return;
        }
        tell(
            &Msg::new(b'w', tab)
                .with(page.map_or(String::new(), |p| p.1.url.to_string()))
                .with(&*paper.name)
                .with("application/pdf")
                .with(&*paper.body)
                .with(m.bytes(0)),
        );
    }

    fn page(&mut self, page: u64, m: Msg) {
        if sleep::waits_for_answer(&m) {
            if let Some((_, p)) = self.pages.get_mut(&page) {
                p.stays = true;
            }
        }
        let Some((tab, p)) = self.pages.get(&page) else {
            return;
        };
        let tab = *tab;
        let is_own = |url: &str| p.owner.is_some() && Owner::at(url) == p.owner;
        // One whose article is read instead does nothing that is seen.
        let is_behind = self.tabs.get(&tab).is_some_and(|t| t.behind == Some(page));
        if is_behind
            && matches!(
                m.kind,
                b'U' | b'~' | b'G' | b'a' | b'S' | crate::logins::KIND
            )
        {
            return;
        }
        match m.kind {
            crate::logins::KIND => {
                if let Some(p) = self.login_page(tab, page) {
                    if (3..=4).contains(&m.fields.len())
                        && m.bytes(0).len() <= 5
                        && m.bytes(1).len() <= 512
                        && m.bytes(2).len() <= 16384
                        && m.bytes(3).len() <= 512
                    {
                        let mut out = Msg::new(crate::logins::KIND, tab)
                            .num(page)
                            .with(&*p.origin);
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
            b'a' => {
                // Where it was played to is not written down anywhere.
                if let Some((_, p)) = self.pages.get_mut(&page) {
                    p.stays = true;
                }
                self.film(tab, page, m);
            }
            sleep::KIND => self.is_tired(tab, page, &m),
            crate::board::KIND => self.page_asks_for_board(tab, page, &m),
            b'R' => {
                let id: u64 = m.get(0);
                let mut r = read_request(&m, 1);
                if let (Some(what), Some(_)) = (r.url.strip_prefix(PAPER), &p.paper) {
                    let (what, body) = (what.to_string(), r.body.clone());
                    return self.paper_asked(page, id, &what, &body);
                }
                if !is_own(&r.front) {
                    r.front.clear();
                }
                if r.step == Step::Page {
                    r.step = Step::No;
                }
                // A page may say anything of itself, so this is said here.
                r.introduce();
                let goes = allows(p, &r.url, r.report, self.blocks);
                let t = self.tabs.entry(tab).or_default();
                let url = protected(&r.url).filter(|_| goes && id != DOCUMENT);
                if let Some(url) = url {
                    t.asked += 1;
                    let key = Key::of(&p.origin, &r);
                    let kept = key.and_then(|key| {
                        let kind = of_kind(key.clone(), &r);
                        self.fresh.find(&kind).or_else(|| self.fresh.find(&key))
                    });
                    if let Some(a) = kept {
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
                r.introduce();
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
                    // A message has room for so many fields, and a site may
                    // keep more. The first says whether another one follows.
                    let all = kept.get(&origin).filter(|_| allowed);
                    let all: Vec<_> = all.into_iter().flatten().collect();
                    let mut left = all.len();
                    loop {
                        let from = all.len() - left;
                        left = left.saturating_sub(PAIRS);
                        let mut out = Msg::new(b'l', tab).num(u8::from(left > 0));
                        for (k, v) in &all[from..all.len() - left] {
                            out = out.with(&k[..]).with(&v[..]);
                        }
                        let _ = p.to.send(out);
                        if left == 0 {
                            break;
                        }
                    }
                    if let (true, false, Some((_, p))) =
                        (allowed, session, self.pages.get_mut(&page))
                    {
                        p.reads.insert(origin);
                    }
                } else if allowed {
                    if !session {
                        self.unwritten.insert(origin.clone());
                    }
                    let of = kept.entry(origin.clone()).or_default();
                    let mut is_done = true;
                    match m.fields.len() {
                        2 => of.clear(),
                        3 => _ = of.remove(m.bytes(2)),
                        _ => {
                            let old = of.get(m.bytes(2)).map(|v| v.len() + m.bytes(2).len());
                            let old = old.unwrap_or(0);
                            let has: usize = of.iter().map(|(k, v)| k.len() + v.len()).sum();
                            let has = has - old;
                            is_done = has + m.bytes(2).len() + m.bytes(3).len() <= MOST_KEPT;
                            if is_done {
                                of.insert(m.bytes(2).into(), m.bytes(3).into());
                            }
                        }
                    }
                    if is_done && !session {
                        let mut news = Msg::new(b'Y', 0).with(&*origin).with(p.url.to_string());
                        news.fields.extend(m.fields.into_iter().skip(2).take(2));
                        // To nobody but those who may read it themselves.
                        let others = self.pages.iter().filter(|(n, (_, p))| {
                            **n != page && (p.origin == origin || p.reads.contains(&origin))
                        });
                        for (_, (tab, p)) in others {
                            let news = Msg {
                                tab: *tab,
                                ..news.clone()
                            };
                            let _ = p.to.send(news);
                        }
                    }
                }
            }
            // What the window shows of it. The number of the tab is ours.
            b'F' | b'f' | b'i' | b'g' | b'T' | b'L' | b'O' | b'A' | b'C' | b'V' | b'E' | b'B'
            | b'M' | b'n' | b'I' | b'z' | b'=' | b'!' | b'w' => {
                let t = self.tabs.get(&tab).filter(|t| t.page == Some(page));
                // While another page is on its way the window waits for that.
                let waits = |t: &Tab| m.kind == b'L' && t.next != page;
                if t.is_some_and(|t| !waits(t)) {
                    tell(&Msg { tab, ..m });
                } else {
                    self.is_not_shown(page, &m);
                }
            }
            // It has something to be drawn, for the first time.
            b'3' => {
                let ear = self.pages.get_mut(&page).and_then(|p| p.1.ear.take());
                // If this fails its ear is gone, which it hears.
                let drawer = ear.and_then(|e| start_drawer(e).ok());
                if let Some(p) = self.pages.get_mut(&page) {
                    p.1.drawer = drawer;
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
                    self.changes_its_mind(tab);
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
            let mut key = front.and_then(|front| Key::of(front, &w.request));
            let kind = key.clone().map(|key| of_kind(key, &w.request));
            let mut questions = Vec::new();
            for one in [kind, key.clone()].into_iter().flatten() {
                questions = self.fresh.questions(&one);
                if !questions.is_empty() {
                    key = Some(one);
                    break;
                }
            }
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
                since: Instant::now(),
                key,
                whether,
                is_shown: false,
                is_past: false,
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
        for page in [t.page.take(), t.behind.take()].into_iter().flatten() {
            self.end(page);
        }
    }
    fn end(&mut self, page: u64) {
        self.ends_lending(page);
        if let Some((_, mut p)) = self.pages.remove(&page) {
            let _ = p.child.kill();
            let _ = p.child.wait();
        }
        self.left(page);
    }
    /// The page makes room for its article. It has to be there as it was, with
    /// all that was written into it, when somebody has read that.
    fn sets_aside(&mut self, tab: u32) {
        let Some(t) = self.tabs.get_mut(&tab) else {
            return;
        };
        let Some(page) = t.page.take() else { return };
        if t.behind.is_some() {
            return self.end(page);
        }
        t.behind = Some(page);
        if let Some((_, p)) = self.pages.get(&page) {
            let _ = p.to.send(Msg::new(b'Q', tab).num(1));
        }
    }
    fn leaves_article(&mut self, tab: u32) {
        let t = self.tabs.entry(tab).or_default();
        let Some((page, article)) = t.behind.take().map(|p| (p, t.page.replace(p))) else {
            return tell(&Msg::new(b'V', tab).with("reload"));
        };
        t.next = page;
        let (size, is_hidden) = (t.size.clone(), t.is_hidden);
        if let Some(article) = article {
            self.end(article);
        }
        self.changes_its_mind(tab);
        let Some((_, p)) = self.pages.get(&page) else {
            return;
        };
        tell(&Msg::new(b'D', tab).with("").num(200).num(2));
        let mut m = Msg::new(b'r', tab);
        m.fields.extend(size.map(String::into_bytes));
        for m in [
            m,
            // The window has none of its tiles any more.
            Msg::new(b'h', tab).num(1),
            Msg::new(b'Q', tab).num(u8::from(is_hidden)),
        ] {
            let _ = p.to.send(m);
        }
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
        self.ends_lending(page);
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
        if let Some(t) = self.tabs.get_mut(&tab).filter(|t| t.behind == Some(page)) {
            t.behind = None;
        }
        self.left(page);
        self.more();
    }
    /// Ends pages that take more memory than one page should. Of one whose
    /// drawings do, only those are ended, and it hears of that.
    fn look(&mut self) {
        let is_too_much = |c: &Child| crate::memory::of(c.id()).is_some_and(|mb| mb > MOST_MEMORY);
        for (tab, p) in self.pages.values_mut() {
            if p.drawer.as_ref().is_some_and(|d| is_too_much(&d.0)) {
                p.drawer = None;
            }
            if let Some(reader) = p.paper.as_mut().map(|r| &mut r.reader.0) {
                if is_too_much(reader) {
                    let _ = reader.kill();
                }
            }
            if is_too_much(&p.child) {
                eprintln!("a page of tab {tab} took more than {MOST_MEMORY} MB");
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
/// Whether it is a PDF. Some servers know of one only that it is a file.
fn is_pdf(kind: &str, body: &[u8]) -> bool {
    let start = &body[..body.len().min(1024)];
    matches!(
        kind,
        "application/pdf"
            | "application/x-pdf"
            | "application/octet-stream"
            | "binary/octet-stream"
    ) && start.windows(5).any(|w| w == b"%PDF-")
}
/// What a file is called by its server, or else by the end of its address.
fn name_of(name: String, url: &str) -> String {
    if !name.is_empty() {
        return name;
    }
    Url::parse(url, None).map_or(name, |u| {
        let path = u.href();
        let path = path.split(['?', '#']).next().unwrap_or("");
        unescaped(path.rsplit('/').next().unwrap_or(""))
    })
}
/// The same for a PDF, whose name always says that it is one.
fn name_of_paper(name: String, url: &str) -> String {
    match name_of(name, url) {
        n if n.is_empty() => "Document.pdf".into(),
        n if n.to_ascii_lowercase().ends_with(".pdf") => n,
        n => format!("{n}.pdf"),
    }
}
/// Whether something of this kind may be shown in a tab, before anything of it
/// is here.
pub fn may_be_shown(kind: &str) -> bool {
    is_page(kind, b"") || is_shown(kind) || matches!(kind, "application/pdf" | "application/x-pdf")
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
    url.host
        .as_ref()
        .is_none_or(kobo_page::url::Host::is_nearby)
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
pub(crate) mod tests {
    use super::*;

    #[test]
    fn login_fill_is_bound_to_a_normal_committed_tab_and_its_origin() {
        let (mut b, _) = broker();
        let (tx, rx) = channel();
        let p = &mut b.pages.get_mut(&1).unwrap().1;
        p.to = tx;
        b.tabs.get_mut(&1).unwrap().next = 1;
        let fill = |tab, doc: u64, origin: &str| {
            Msg::new(crate::logins::KIND, tab)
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
    /// What a page asks for with a rule of its own about where that may lead.
    fn ruled(rule: &str) -> Request {
        let rule = ("https://front.example/".to_string(), rule.to_string());
        Request {
            from: "https://front.example".into(),
            step: Step::No,
            mode: Mode::NoCors,
            dest: "image",
            initiator: "img",
            policy: "same-origin",
            told: "https://front.example/page".into(),
            is_made_safe: true,
            headers: vec![("A".into(), "b".into())],
            ways: kobo_page::csp::Ways::read([rule]),
            ..Request::get("https://files.example/a.png")
        }
    }
    #[test]
    fn the_rules_of_a_page_go_with_what_it_asks_for() {
        let r = ruled("'self' https://files.example");
        let m = write_request(Msg::new(b'R', 1).num(7), &r);
        let back = read_request(&m, 1);
        assert_eq!((back.dest, back.initiator), ("image", "img"));
        assert_eq!((back.policy, &back.told), ("same-origin", &r.told));
        assert_eq!((back.mode, back.site), (Mode::NoCors, Site::Own));
        assert!(back.is_made_safe && !back.is_safe && !back.by_reader);
        assert_eq!(
            (back.headers.clone(), back.ways.written()),
            (r.headers, r.ways.written())
        );
        let to = |url: &str| Url::parse(url, None).unwrap();
        assert!(back
            .is_stopped_at(&to("https://files.example/b.png"))
            .is_none());
        assert!(back
            .is_stopped_at(&to("https://other.example/b.png"))
            .is_some());
    }
    #[test]
    fn nobody_is_asked_where_the_rules_of_a_page_do_not_let_it_go() {
        let (mut b, net) = broker();
        let hears = told(&mut b);
        b.page(
            1,
            write_request(Msg::new(b'R', 0).num(5), &ruled("https://files.example")),
        );
        let to = ["", "location", "https://other.example/b.png"];
        answers(&mut b, &net, 302, &to);
        assert_eq!(sent(&net).0, []);
        let m = hears.try_iter().find(|m| m.kind == b'H').unwrap();
        assert_eq!((m.text(2), m.text(3)), (to[2].to_string(), String::new()));
    }
    #[test]
    fn a_page_is_not_handed_what_another_site_does_not_lend() {
        let (mut b, net) = broker();
        let hears = told(&mut b);
        b.page(1, write_request(Msg::new(b'R', 0).num(5), &ruled("*")));
        answers(
            &mut b,
            &net,
            200,
            &["body", "cross-origin-resource-policy", "same-origin"],
        );
        let kinds: Vec<u8> = hears.try_iter().map(|m| m.kind).collect();
        assert!(kinds.contains(&b'X') && !kinds.contains(&b'H'));
    }
    #[test]
    fn a_server_is_told_what_for_and_by_whom_whatever_the_page_says() {
        let (mut b, _net) = broker();
        let mut r = ruled("*");
        r.site = Site::Nobody;
        r.headers.push(("Sec-Fetch-Site".into(), "none".into()));
        b.page(1, write_request(Msg::new(b'R', 0).num(5), &r));
        let f = b.flights.values().next().unwrap();
        let of = |name: &str| {
            let mut all = f.request.headers.iter().filter(|h| h.0 == name);
            (all.next().map(|h| h.1.clone()), all.count())
        };
        assert_eq!(of("Sec-Fetch-Site"), (Some("cross-site".into()), 0));
        assert_eq!(of("Sec-Fetch-Dest"), (Some("image".into()), 0));
        assert_eq!(of("Sec-Fetch-Mode"), (Some("no-cors".into()), 0));
    }

    /// A broker with one page in each of two tabs, and what it says to the
    /// network process.
    pub(super) fn broker() -> (Broker, std::sync::mpsc::Receiver<Msg>) {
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
            owes_cookies: false,
            unwritten: HashSet::new(),
            lines: HashMap::new(),
            lost: HashMap::new(),
            as_text: HashSet::new(),
            opening: VecDeque::new(),
            sleep: sleep::Sleep::default(),
            lends: false,
            boards: 0,
        };
        for tab in [1, 2] {
            let page = u64::from(tab);
            let url = "https://front.example/";
            let p = Page {
                drawer: None,
                ear: None,
                paper: None,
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
                reads: HashSet::new(),
                stays: false,
                is_clicked: false,
                lent: lend::Lent::default(),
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

    /// What the page of the first tab is told from now on.
    fn told(b: &mut Broker) -> std::sync::mpsc::Receiver<Msg> {
        let (to, hears) = channel();
        b.pages.get_mut(&1).unwrap().1.to = to;
        hears
    }

    #[test]
    fn what_is_no_address_is_shown_as_such_and_leaves_a_tab_that_works() {
        let (mut b, _net) = broker();
        b.window(Msg::new(b'o', 1).with("https://"));
        let page = b.tabs[&1].page.expect("there is one");
        assert!(page != 1 && b.pages.contains_key(&page));
        b.close(1);
    }

    #[test]
    fn who_stops_a_page_ends_what_was_not_sent_for_yet_too() {
        let (mut b, _net) = broker();
        let hears = told(&mut b);
        for id in 0..WITH_ONE_HOST as u64 + 1 {
            let url = format!("https://files.example/{id}");
            ask(&mut b, 1, id, &url, Rank::Usual);
        }
        assert_eq!(b.tabs[&1].wanted.len(), 1);
        b.window(Msg::new(b'X', 1));
        let ended = hears.try_iter().filter(|m| m.kind == b'X').count();
        assert_eq!(ended, WITH_ONE_HOST + 1);
    }

    /// A page of the first tab that is shown, and of which more is to come.
    fn comes(b: &mut Broker) -> std::sync::mpsc::Receiver<Msg> {
        let request = Request::by_hand("https://front.example/");
        let f = Flight {
            tab: 1,
            page: 1,
            id: DOCUMENT,
            url: Url::parse(&request.url, None).unwrap(),
            why: request.why(),
            request,
            hops: 0,
            since: Instant::now(),
            key: None,
            whether: false,
            is_shown: true,
            is_past: false,
        };
        b.flights.insert(7, f);
        told(b)
    }
    #[test]
    fn a_page_gets_the_rest_of_itself_as_it_comes_and_hears_of_its_end() {
        let (mut b, _net) = broker();
        let hears = comes(&mut b);
        b.answer(Msg::new(MORE, 0).num(7).with("<p>one"));
        b.answer(Msg::new(MORE, 0).num(7).with("<p>two"));
        b.answer(Msg::new(END, 0).num(7));
        // Nobody is waiting for this one any more.
        b.answer(Msg::new(MORE, 0).num(7).with("<p>late"));
        let all: Vec<_> = hears.try_iter().map(|m| (m.kind, m.text(0))).collect();
        let is = [(MORE, "<p>one"), (MORE, "<p>two"), (END, "")];
        assert_eq!(all, is.map(|m| (m.0, m.1.to_string())));
        assert!(b.flights.is_empty());
        assert_eq!(b.tabs[&1].bytes, 12);
    }
    #[test]
    fn who_stops_or_leaves_a_page_that_still_comes_gets_no_more_of_it() {
        let (mut b, said) = broker();
        let hears = comes(&mut b);
        b.window(Msg::new(b'X', 1));
        assert_eq!(hears.try_iter().map(|m| m.kind).collect::<Vec<_>>(), [END]);
        assert_eq!(sent(&said).1, [7]);
        let _hears = comes(&mut b);
        b.window(Msg::new(b'x', 1));
        assert_eq!(sent(&said).1, [7]);
        assert!(b.flights.is_empty());
    }

    #[test]
    fn a_site_gets_back_all_that_it_kept_however_much_that_is() {
        for count in [0, 1, 1000, 2048, 2049, 5000_u32] {
            let (mut b, _net) = broker();
            let hears = told(&mut b);
            let of = |kind| Msg::new(kind, 1).num(0).with("https://front.example");
            for i in 0..count {
                b.page(1, of(b'Y').with(i.to_be_bytes().to_vec()).with("ok"));
            }
            b.page(1, of(b'Q'));
            let mut found = 0;
            loop {
                let m = hears.try_recv().expect("the last one says so");
                let mut bytes = Vec::new();
                m.send(&mut bytes).unwrap();
                let m = Msg::read(&mut bytes.as_slice()).unwrap();
                found += (m.fields.len() - 1) / 2;
                if m.get::<u8>(0) == 0 {
                    break;
                }
            }
            assert_eq!(found, count as usize);
        }
    }

    #[test]
    fn an_answer_to_something_from_before_all_was_cleared_is_not_kept() {
        let (mut b, net) = broker();
        let hears = told(&mut b);
        let url = "https://front.example/a.png";
        ask(&mut b, 1, 7, url, Rank::Picture);
        let number = sent(&net).0[0].0;
        b.window(Msg::new(b'c', 0));
        let m = Msg::new(b'H', 0).num(number).num(1).num(200).with("old");
        let m = m.with("cache-control").with("max-age=600");
        b.answer(m.with("set-cookie").with("a=1; Path=/"));
        assert_eq!(hears.try_iter().filter(|m| m.kind == b'H').count(), 1);
        ask(&mut b, 1, 8, url, Rank::Picture);
        let again = net
            .try_iter()
            .find(|m| m.kind == b'R')
            .expect("it is asked for");
        assert!(!again.pairs(4).iter().any(|h| h.0 == "Cookie"));
        // And from then on as ever.
        let m = Msg::new(b'H', 0).num(again.get::<u64>(0)).num(1).num(200);
        b.answer(m.with("new").with("cache-control").with("max-age=600"));
        ask(&mut b, 1, 9, url, Rank::Picture);
        assert_eq!(sent(&net).0.len(), 0);
    }

    #[test]
    fn a_pdf_is_known_by_its_kind_and_its_first_bytes_and_has_a_name() {
        let pdf = b"\n%PDF-1.7 and so on";
        assert!(is_pdf("application/pdf", pdf) && is_pdf("application/octet-stream", pdf));
        assert!(!is_pdf("text/plain", pdf) && !is_pdf("application/pdf", b"<html>"));
        for (name, url, want) in [
            ("a report.PDF", "https://x.example/get?id=4", "a report.PDF"),
            (
                "",
                "https://x.example/papers/The%20one.pdf?v=2#page=3",
                "The one.pdf",
            ),
            ("", "https://x.example/pdf/1706.03762", "1706.03762.pdf"),
            ("", "https://x.example/", "Document.pdf"),
        ] {
            assert_eq!(name_of_paper(name.to_string(), url), want);
        }
        let by_its_address = name_of(String::new(), "https://x.example/files/1Mb.dat?a=b/c");
        assert_eq!(by_its_address, "1Mb.dat");
    }
    #[test]
    fn only_the_page_of_a_pdf_is_answered_by_whoever_reads_it() {
        let (mut b, net) = broker();
        let hears = told(&mut b);
        let (to, asked) = channel();
        let reader = Command::new("/bin/cat").stdin(Stdio::piped()).spawn();
        b.pages.get_mut(&1).unwrap().1.paper = Some(Paper {
            reader: Drawer(reader.unwrap()),
            to,
            body: b"%PDF-".to_vec(),
            name: "a.pdf".into(),
            asked: HashSet::new(),
        });
        let url = format!("{PAPER}words/3");
        ask(&mut b, 1, 7, &url, Rank::Usual);
        let m = asked.try_recv().expect("it is asked");
        assert_eq!((m.get::<u64>(0), m.text(1)), (7, "words/3".into()));
        // Nobody else gets there, and none of it goes to a server.
        ask(&mut b, 2, 8, &url, Rank::Usual);
        assert!(asked.try_recv().is_err());
        assert!(sent(&net).0.iter().all(|s| s.0 != 7));
        let says = |id: u64| {
            Msg::new(b'H', 0)
                .num(id)
                .num(200)
                .with("text/plain")
                .with("x")
        };
        // What was not asked for is not passed on.
        b.paper_says(1, says(9));
        b.paper_says(1, says(7));
        let all: Vec<Msg> = hears.try_iter().filter(|m| m.kind == b'H').collect();
        assert_eq!((all.len(), all[0].get::<u64>(0)), (1, 7));
        // One that ends owes no answers, and gives none later.
        ask(&mut b, 1, 10, &url, Rank::Usual);
        b.paper_gone(1);
        ask(&mut b, 1, 11, &url, Rank::Usual);
        let lost = hears
            .try_iter()
            .filter(|m| m.kind == b'X')
            .map(|m| m.get::<u64>(0));
        assert_eq!(lost.collect::<Vec<_>>(), [10, 11]);
    }
    #[test]
    fn a_picture_is_no_answer_to_a_script_where_a_server_has_both() {
        let (mut b, net) = broker();
        let _hears = told(&mut b);
        let mut r = Request::by_hand("https://files.example/current");
        r.step = Step::No;
        let mut asks = |b: &mut Broker, id: u64, by| {
            r.initiator = by;
            b.page(1, write_request(Msg::new(b'R', 0).num(id), &r));
            sent(&net).0.first().map(|s| s.0)
        };
        let answers = |b: &mut Broker, number: u64| {
            let m = Msg::new(b'H', 0).num(number).num(1).num(200).with("x");
            let m = m.with("cache-control").with("max-age=600");
            b.answer(m.with("vary").with("Accept-Encoding, accept"));
        };
        let first = asks(&mut b, 1, "img").expect("it is not here yet");
        answers(&mut b, first);
        let other = asks(&mut b, 2, "fetch").expect("it is another one");
        answers(&mut b, other);
        assert_eq!(asks(&mut b, 3, "img"), None);
        assert_eq!(asks(&mut b, 4, "fetch"), None);
    }

    #[test]
    fn a_page_is_still_there_when_somebody_has_read_its_article() {
        let (mut b, _net) = broker();
        let hears = told(&mut b);
        let url = "https://front.example/";
        b.page(1, Msg::new(b'~', 1).num(1).with("<p>text").with(url));
        let article = b.tabs[&1].page.unwrap();
        assert_eq!((b.tabs[&1].behind, b.pages.len()), (Some(1), 3));
        assert!(article != 1);
        // Meanwhile it leads nobody away.
        b.page(1, Msg::new(b'G', 1).with("").with(""));
        assert_eq!(b.tabs[&1].page, Some(article));
        b.window(Msg::new(b'|', 1));
        assert_eq!((b.tabs[&1].page, b.tabs[&1].behind), (Some(1), None));
        assert!(!b.pages.contains_key(&article));
        let kinds: Vec<u8> = hears.try_iter().map(|m| m.kind).collect();
        assert_eq!(kinds, b"QrhQ");
        // Another page ends both.
        b.page(1, Msg::new(b'~', 1).num(1).with("<p>text").with(url));
        b.close(1);
        assert_eq!(b.pages.len(), 1);
    }

    /// An answer to what was asked for first since the last look.
    fn answers(b: &mut Broker, net: &std::sync::mpsc::Receiver<Msg>, status: u16, more: &[&str]) {
        let number = sent(net).0[0].0;
        let m = Msg::new(b'H', 0).num(number).num(0).num(status);
        b.answer(more.iter().fold(m, |m, &f| m.with(f)));
    }
    /// What the window was told since this was asked last.
    fn window_heard() -> Vec<Msg> {
        super::TOLD.with(|t| std::mem::take(&mut *t.borrow_mut()))
    }

    #[test]
    fn the_ad_switch_also_applies_after_a_redirect() {
        for blocks in [true, false] {
            let (mut b, net) = broker();
            b.blocks = blocks;
            ask(&mut b, 1, 42, "https://front.example/banner", Rank::Usual);
            answers(
                &mut b,
                &net,
                302,
                &["", "location", "https://ads.youtube.com/show"],
            );
            assert_eq!(sent(&net).0.len(), usize::from(!blocks));
            assert_eq!(b.tabs[&1].left_out, u32::from(blocks));
        }
    }

    #[test]
    fn an_answer_without_content_leaves_the_page_as_it_is() {
        for status in [204, 205] {
            for head in [&[""][..], &["", "content-type", "text/html"]] {
                let (mut b, net) = broker();
                b.window(Msg::new(b'o', 1).with("https://front.example/kept"));
                window_heard();
                answers(&mut b, &net, status, head);
                assert_eq!((b.tabs[&1].page, b.tabs[&1].next), (Some(1), 1));
                let heard: Vec<_> = window_heard().iter().map(|m| (m.kind, m.text(0))).collect();
                assert_eq!(heard, [(b'L', "0".to_string())]);
            }
        }
    }
    #[test]
    fn a_page_goes_on_coming_while_a_link_in_it_turns_out_to_be_a_file() {
        let (mut b, net) = broker();
        let hears = comes(&mut b);
        b.window(Msg::new(b'o', 1).with("https://front.example/file"));
        let file = ["hello", "content-disposition", "attachment; filename=f.txt"];
        let (requests, off) = sent(&net);
        assert_eq!(off, []);
        window_heard();
        let m = Msg::new(b'H', 0).num(requests[0].0).num(0).num(200);
        b.answer(file.iter().fold(m, |m, &f| m.with(f)));
        // The window goes on waiting for the rest of the page.
        let last = window_heard().pop().map(|m| (m.kind, m.text(0)));
        assert_eq!(last, Some((b'L', "1".to_string())));
        b.answer(Msg::new(MORE, 0).num(7).with("<p>rest"));
        b.answer(Msg::new(END, 0).num(7));
        let kinds: Vec<u8> = hears.try_iter().map(|m| m.kind).collect();
        assert_eq!(kinds, [MORE, END]);
    }
    #[test]
    fn a_page_that_comes_ends_what_was_still_coming_of_the_one_before() {
        let (mut b, net) = broker();
        let _hears = comes(&mut b);
        b.window(Msg::new(b'o', 1).with("https://front.example/next"));
        let number = sent(&net).0[0].0;
        let m = Msg::new(b'H', 0).num(number).num(0).num(200);
        b.answer(m.with("<p>next").with("content-type").with("text/html"));
        assert_eq!(sent(&net).1, [7]);
        assert_ne!(b.tabs[&1].page, Some(1));
        b.close(1);
    }
    #[test]
    fn the_window_is_told_when_a_page_breaks_off_but_not_when_it_ends() {
        for (why, is_told) in [("connection reset", true), ("", false)] {
            let (mut b, _net) = broker();
            let _hears = comes(&mut b);
            window_heard();
            let end = Msg::new(END, 0).num(7);
            b.answer(if is_told { end.with(why) } else { end });
            assert_eq!(window_heard().iter().any(|m| m.kind == b'%'), is_told);
        }
    }
    #[test]
    fn a_page_may_still_be_offered_a_password_after_loading_was_stopped() {
        let (mut b, _net) = broker();
        b.tabs.get_mut(&1).unwrap().next = 1;
        b.pages.get_mut(&1).unwrap().1.logins = true;
        b.window(Msg::new(b'o', 1).with("https://front.example/next"));
        assert!(b.login_page(1, 1).is_none(), "another page is on its way");
        b.window(Msg::new(b'X', 1));
        assert!(b.login_page(1, 1).is_some());
    }
    #[test]
    fn what_a_site_keeps_is_told_to_its_other_pages_and_to_no_one_else() {
        let (mut b, _net) = broker();
        let hears = told(&mut b);
        let origin = "https://front.example";
        let put = Msg::new(b'Y', 0).num(0).with(origin);
        b.page(2, put.clone().with([0, 65]).with([0, 66]));
        b.page(2, put.clone().with([0, 65]));
        b.page(2, put.clone());
        // A session is that of its tab alone.
        b.page(2, Msg::new(b'Y', 0).num(1).with(origin).with([0, 65]));
        // What it changed itself it knows.
        b.page(1, put.clone().with([0, 67]).with([0, 68]));
        let all: Vec<_> = hears.try_iter().map(|m| (m.kind, m.fields.len())).collect();
        assert_eq!(all, [(b'Y', 4), (b'Y', 3), (b'Y', 2)]);

        b.pages.get_mut(&1).unwrap().1.origin = "https://else.example".into();
        b.page(2, put.with([0, 65]).with([0, 66]));
        assert_eq!(hears.try_iter().count(), 0);

        b.window(Msg::new(b'c', 0));
        let all: Vec<_> = hears.try_iter().map(|m| (m.kind, m.fields.len())).collect();
        assert_eq!(all, [(b'@', 1), (b'Y', 0)]);
    }
    #[test]
    fn the_source_of_a_page_keeps_its_own_address() {
        let (mut b, net) = broker();
        let url = "view-source:https://front.example/page";
        b.window(Msg::new(b'o', 1).with(url));
        window_heard();
        answers(&mut b, &net, 200, &["<p>text", "content-type", "text/html"]);
        b.close(1);
        let shown = window_heard().into_iter().find(|m| m.kind == b'D');
        assert_eq!(shown.map(|m| m.text(0)).as_deref(), Some(url));
    }
}
