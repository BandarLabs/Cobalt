//! Loads a live address the way Browse does and tells how the page fared.
//!
//! The host here can do no more than the one on the reader: it reads and posts
//! text, three at a time, two megabytes each. It knows where an answer came
//! from in the end but neither its headers nor, beyond the usual refusals, its
//! status. It never says who is asking and keeps to the public network.

use crate::Settings;
use kobo_js::clock;
use kobo_js::date::Zone;
use kobo_page::live::{LivePage, Options, Status};
use kobo_page::net::{Arrival, Head, Net, Rank, Request};
use kobo_page::url::Url;
use kobo_paint::raster::{Bands, Painter, Pixels, Window};
use std::cell::RefCell;
use std::collections::{HashMap, HashSet, VecDeque};
use std::hash::{DefaultHasher, Hash, Hasher};
use std::io::{Read, Write};
use std::net::{IpAddr, ToSocketAddrs};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{channel, Receiver, Sender};
use std::time::{Duration, Instant};

const AT_ONCE: usize = 3;
/// Nothing larger is taken in at all, whatever a page may have.
const LARGEST: usize = 16 << 20;
/// Bytes of heap for scripts, as on the reader.
pub const HEAP: usize = 128 << 20;
/// Page time after which a page is taken as it is.
const PATIENCE: Duration = Duration::from_secs(25);
/// Where a page is that comes from a file.
const NOWHERE: &str = "example.org";
static FROM_FILE: AtomicBool = AtomicBool::new(false);
/// The page was made at random: it gets less time than that, and what it asks
/// for is made up.
pub static HURRY: AtomicBool = AtomicBool::new(false);
/// How far waits are skipped while a page loads.
const SKIPPED: Duration = Duration::from_secs(12);
/// The seconds may be given, to see what a page does with them.
fn skipped() -> Duration {
    let given = std::env::var("SKIPPED").ok().and_then(|t| t.parse().ok());
    given.map_or(SKIPPED, Duration::from_secs)
}
/// The page is to have the time it has on the reader.
pub static PACED: AtomicBool = AtomicBool::new(false);
const HOPS: usize = 8;
const NOT_SAVED: &str = "not saved";
/// Says what kind of device asks and nothing about whose it is.
const AGENT: &str = "Mozilla/5.0 (Linux; E-Reader)";

/// What came back: the status, where from, and the body.
struct Answer {
    status: u16,
    url: String,
    body: Vec<u8>,
    /// Said by the site, for pages that were saved with it.
    kind: Option<String>,
}

/// A page saved with all it loads: a line in `index.tsv` for each answer, with
/// its status, method, address, kind or where it leads on to, and file.
struct Saved {
    dir: PathBuf,
    page: String,
    all: HashMap<String, (u16, String, String)>,
}
impl Saved {
    fn open(dir: &Path) -> Result<Saved, String> {
        let index = std::fs::read_to_string(dir.join("index.tsv")).map_err(|e| e.to_string())?;
        let (mut page, mut all) = (String::new(), HashMap::new());
        for l in index.lines() {
            let parts: Vec<&str> = l.split('\t').collect();
            let [status, method, url, kind, file] = parts[..] else {
                continue;
            };
            match status.parse() {
                Ok(status) => {
                    let answer = (status, kind.to_string(), file.to_string());
                    all.entry(Saved::key(method, url)).or_insert(answer);
                }
                Err(_) if status == "page" => page = url.into(),
                Err(_) => {}
            }
        }
        let dir = dir.into();
        Ok(Saved { dir, page, all })
    }
    /// Whoever saved it may write a letter by its number that the standard
    /// leaves as it is.
    fn key(method: &str, url: &str) -> String {
        format!("{method} {}", url.replace('|', "%7C"))
    }
    fn answer(&self, r: &Request) -> Result<Answer, String> {
        if is_left_out(&self.page, &r.url) {
            return Err("left out".into());
        }
        let mut url = r.url.split('#').next().unwrap_or("").to_string();
        let mut method = &*r.method;
        for _ in 0..HOPS {
            let Some((status, kind, file)) = self.all.get(&Saved::key(method, &url)) else {
                return Err(NOT_SAVED.into());
            };
            if file.is_empty() {
                (url, method) = (kind.split('#').next().unwrap_or("").into(), "GET");
                continue;
            }
            return Ok(Answer {
                status: *status,
                url,
                body: std::fs::read(self.dir.join(file)).map_err(|e| e.to_string())?,
                kind: Some(kind.clone()),
            });
        }
        Err("too many redirects".into())
    }
}

// ---- Asking ----

/// Whether Browse would leave this out: LEFT_OUT names its list of hosts.
fn is_left_out(page: &str, url: &str) -> bool {
    static LIST: std::sync::OnceLock<String> = std::sync::OnceLock::new();
    let list = LIST.get_or_init(|| {
        let file = std::env::var_os("LEFT_OUT");
        file.and_then(|f| std::fs::read_to_string(f).ok())
            .unwrap_or_default()
    });
    let host = |url: &str| Url::parse(url, None).map_or(String::new(), |u| u.hostname());
    let (page, host) = (host(page), host(url));
    let is_in = |host: &str, d: &str| host == d || host.ends_with(&format!(".{d}"));
    let mut hosts = list.lines().map(str::trim);
    let found = hosts.find(|d| !d.is_empty() && !d.starts_with('#') && is_in(&host, d));
    found.is_some_and(|d| !is_in(&page, d))
}

/// Machines on a network of one's own trust whoever can reach them, which a
/// page from elsewhere now could.
fn is_nearby(url: &Url) -> bool {
    let inside = |ip: IpAddr| match ip {
        IpAddr::V4(ip) => {
            let [a, b, ..] = ip.octets();
            ip.is_private()
                || ip.is_loopback()
                || ip.is_link_local()
                || ip.is_unspecified()
                || (a == 100 && (64..128).contains(&b))
        }
        IpAddr::V6(ip) => {
            ip.is_loopback() || ip.is_unspecified() || matches!(ip.segments()[0] >> 8, 0xfc..=0xfe)
        }
    };
    let host = url.hostname();
    if !host.contains('.') || host.ends_with(".local") {
        return true;
    }
    let port = url.port.unwrap_or(443);
    match (host.as_str(), port).to_socket_addrs() {
        Ok(mut all) => all.any(|a| inside(a.ip())),
        Err(_) => false,
    }
}
fn ask(r: &Request) -> Result<Answer, String> {
    let mut url = Url::parse(&r.url, None).ok_or("not an address")?;
    if HURRY.load(Ordering::Relaxed) {
        // Pages made at random have no business with anybody's server.
        let (status, kind, body) = crate::random::answer(&r.url);
        return Ok(Answer {
            status,
            url: url.href(),
            body,
            kind: Some(kind.into()),
        });
    }
    if FROM_FILE.load(Ordering::Relaxed) && url.hostname() == NOWHERE {
        return Err("a file has nothing beside it".into());
    }
    let (mut method, mut body) = (r.method.clone(), r.body.clone());
    for _ in 0..HOPS {
        if url.scheme == "http" {
            url = Url::parse(&url.href().replacen("http:", "https:", 1), None).ok_or("bad")?;
        }
        if url.scheme != "https" || is_nearby(&url) {
            return Err("not on the public network".into());
        }
        let (status, to, kind, got) = curl(&url, &method, &r.headers, &body)?;
        if to.is_empty() {
            return Ok(Answer {
                status,
                url: url.href(),
                body: got,
                kind,
            });
        }
        if status < 307 {
            method = "GET".into();
            body = Default::default();
        }
        url = Url::parse(&to, None).ok_or("a redirect to nowhere")?;
    }
    Err("too many redirects".into())
}
/// One exchange: the status, where it leads on to, the kind if the site gave
/// one, and the body.
fn curl(
    url: &Url,
    method: &str,
    headers: &[(String, String)],
    body: &[u8],
) -> Result<(u16, String, Option<String>, Vec<u8>), String> {
    let mut c = Command::new("curl");
    // The first keeps whatever the user has set up for themselves out of this.
    c.args(["-q", "-sS", "--globoff", "--compressed", "--max-time", "25"]);
    c.args(["--proto", "=https", "-A", AGENT]);
    c.args([
        "-w",
        "%{stderr}\n%{http_code}\t%{redirect_url}\t%{content_type}",
    ]);
    for (k, v) in headers {
        let own = ["host", "content-length", "user-agent", "range"];
        if own.iter().any(|o| k.eq_ignore_ascii_case(o)) || k.starts_with(['@', '-']) {
            continue;
        }
        if v.is_empty() {
            c.args(["-H", &format!("{k};")]);
        } else {
            c.args(["-H", &format!("{k}: {v}")]);
        }
    }
    if method == "POST" {
        c.args(["-X", "POST", "--data-binary", "@-"]);
    }
    c.args(["--url", &url.without_fragment()]);
    let text = |e: std::io::Error| e.to_string();
    let mut child = c
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(text)?;
    if let Some(mut i) = child.stdin.take() {
        let _ = i.write_all(body);
    }
    let mut got = Vec::new();
    if let Some(o) = child.stdout.take() {
        let most = LARGEST as u64 + 1;
        o.take(most).read_to_end(&mut got).map_err(text)?;
    }
    if got.len() > LARGEST {
        let _ = child.kill();
        let _ = child.wait();
        return Err("larger than 16 MB".into());
    }
    let mut said = String::new();
    if let Some(mut e) = child.stderr.take() {
        let _ = e.read_to_string(&mut said);
    }
    child.wait().map_err(text)?;
    let last = said.lines().last().unwrap_or("");
    let mut parts = last.splitn(3, '\t');
    let status = parts.next().unwrap_or("");
    let to = parts.next().unwrap_or("").into();
    let kind = parts.next().map(str::trim).filter(|k| !k.is_empty());
    match status.parse() {
        Ok(0) | Err(_) => Err(said.lines().find(|l| !l.is_empty()).unwrap_or("?").into()),
        Ok(status) => Ok((status, to, kind.map(str::to_string), got)),
    }
}

/// The same from what was kept of an earlier visit, so that trying a page
/// again does not trouble its site again.
fn ask_or_recall(r: &Request, kept: Option<&Path>) -> Result<Answer, String> {
    let Some(dir) = kept else { return ask(r) };
    let mut h = DefaultHasher::new();
    (&r.method, &r.url, &r.body).hash(&mut h);
    let at = dir.join(format!("{:016x}", h.finish()));
    if let Ok(all) = std::fs::read(&at) {
        let end = all.iter().position(|&b| b == b'\n').unwrap_or(0);
        let line = String::from_utf8_lossy(&all[..end]).into_owned();
        let (status, rest) = line.split_once(' ').ok_or("a broken file")?;
        return match status.parse() {
            Ok(0) | Err(_) => Err(rest.into()),
            Ok(status) => {
                let (url, kind) = rest.split_once('\t').unwrap_or((rest, ""));
                Ok(Answer {
                    status,
                    url: url.into(),
                    body: all[end + 1..].to_vec(),
                    kind: (!kind.is_empty()).then(|| kind.into()),
                })
            }
        };
    }
    let got = ask(r);
    let all = match &got {
        Ok(a) => {
            let kind = a.kind.as_deref().unwrap_or("");
            [
                format!("{} {}\t{kind}\n", a.status, a.url).as_bytes(),
                &a.body,
            ]
            .concat()
        }
        Err(why) => format!("0 {}\n", why.replace('\n', " ")).into_bytes(),
    };
    let _ = std::fs::create_dir_all(dir).and_then(|()| std::fs::write(&at, all));
    got
}

// ---- The host ----

#[derive(Default)]
pub struct Seen {
    pub asked: usize,
    pictures: usize,
    preflights: usize,
    bytes: usize,
    pub failed: Vec<String>,
    /// Only requests absent from a replay, grouped by initiator by the driver.
    pub missing_initiators: Vec<String>,
    /// What was sent for, in that order.
    order: Vec<(u64, Rank)>,
    /// The addresses by number, and which answer was handed over last.
    names: HashMap<u64, String>,
    pub heard: Option<u64>,
}
impl Seen {
    /// What the answer was to that was handed over since this was last asked.
    pub fn take_heard(&mut self) -> Option<String> {
        self.heard
            .take()
            .map(|id| self.names.get(&id).cloned().unwrap_or_default())
    }
    /// How many requests have gone out.
    pub fn sent(&self) -> usize {
        self.order.len()
    }
    /// Those that went out after that many, by what they were for.
    pub fn sent_after(&self, before: usize) -> String {
        let mut all: Vec<(Rank, usize)> = Vec::new();
        for (_, rank) in self.order.iter().skip(before) {
            match all.iter_mut().find(|a| a.0 == *rank) {
                Some(a) => a.1 += 1,
                None => all.push((*rank, 1)),
            }
        }
        all.sort();
        format!("{all:?}")
    }
    /// Which requests brought the pictures that are on the first screen.
    fn tell_pictures(&self) {
        let all = self.order.iter().enumerate();
        let theirs = all.filter(|(_, (_, rank))| *rank == Rank::Seen);
        let theirs: Vec<String> = theirs.map(|(at, _)| (at + 1).to_string()).collect();
        let (theirs, all) = (theirs.join(", "), self.order.len());
        println!("pictures of the first screen: request {theirs} of {all}");
        if std::env::var_os("ORDER").is_some() {
            for (at, (id, rank)) in self.order.iter().enumerate() {
                println!("{} {rank:?} {}", at + 1, self.names[id]);
            }
        }
    }
}
struct Web {
    origin: String,
    /// The largest answer in bytes.
    most: usize,
    kept: Option<PathBuf>,
    saved: Option<Rc<Saved>>,
    /// Somebody looks at the pictures.
    pictures: bool,
    /// All pictures are fetched last, to be compared with.
    last: bool,
    /// How long a saved page's answers take, as they do from a real host. What
    /// comes first and what last can be told only so. By the clock of the page:
    /// that of a slow computer goes on faster while something is worked out.
    delay: Option<Duration>,
    /// Those that are on their way for so long, and when each is there.
    late: Vec<(Instant, u64, Result<Answer, String>)>,
    wanted: VecDeque<(u64, Request)>,
    /// What was asked, whether a style sheet was wanted, and what requested it.
    open: HashMap<u64, (String, bool, &'static str)>,
    came: VecDeque<(u64, Arrival)>,
    into: Sender<(u64, Result<Answer, String>)>,
    from: Receiver<(u64, Result<Answer, String>)>,
    /// What nobody waits for any more still takes up a place.
    dropped: HashSet<u64>,
    seen: Rc<RefCell<Seen>>,
}
impl Web {
    fn new(origin: String, most: usize, seen: Rc<RefCell<Seen>>) -> Web {
        let (into, from) = channel();
        Web {
            origin,
            most,
            kept: None,
            saved: None,
            pictures: false,
            last: std::env::var_os("LAST").is_some(),
            delay: std::env::var("DELAY")
                .ok()
                .and_then(|ms| ms.parse().ok())
                .map(Duration::from_millis),
            late: Vec::new(),
            wanted: VecDeque::new(),
            open: HashMap::new(),
            came: VecDeque::new(),
            into,
            from,
            dropped: HashSet::new(),
            seen,
        }
    }
    /// `from` is when there was room.
    fn send(&mut self, from: Instant) {
        while self.open.len() < AT_ONCE {
            let rank = |r: &Request| match r.rank {
                Rank::Seen if self.last => Rank::Picture,
                rank => rank,
            };
            let all = self.wanted.iter().enumerate();
            let next = all.min_by_key(|(at, (_, r))| (rank(r), *at));
            let next = next.map(|(at, _)| at);
            let Some((id, r)) = next.and_then(|at| self.wanted.remove(at)) else {
                return;
            };
            self.seen.borrow_mut().order.push((id, r.rank));
            let wants = |h: &(String, String)| {
                h.0.eq_ignore_ascii_case("accept") && h.1.starts_with("text/css")
            };
            let styles = r.headers.iter().any(wants);
            self.open
                .insert(id, (format!("{} {}", r.method, r.url), styles, r.initiator));
            let (into, kept) = (self.into.clone(), self.kept.clone());
            if let Some(s) = &self.saved {
                let answer = s.answer(&r);
                match self.delay {
                    Some(delay) => self.late.push((from + delay, id, answer)),
                    None => drop(into.send((id, answer))),
                }
                continue;
            }
            std::thread::spawn(move || {
                let _ = into.send((id, ask_or_recall(&r, kept.as_deref())));
            });
        }
    }
    fn head(&self, status: u16, url: &str, kind: &str, more: Vec<(String, String)>) -> Arrival {
        let mut headers = vec![
            ("Content-Type".into(), kind.into()),
            // What a site shows to somebody it does not know is no secret.
            ("Access-Control-Allow-Origin".into(), self.origin.clone()),
            ("Access-Control-Allow-Credentials".into(), "true".into()),
        ];
        headers.extend(more);
        Arrival::Head(Head {
            status,
            reason: String::new(),
            url: url.into(),
            headers,
        })
    }
    /// Those that are there by now, in turn, each of which makes room for one
    /// more. `None` when all that are left come later.
    fn late(&mut self) -> Option<Instant> {
        loop {
            let first = self.late.iter().enumerate().min_by_key(|(_, l)| l.0);
            let (at, due) = first.map(|(at, l)| (at, l.0))?;
            if due > clock::now() {
                return Some(due);
            }
            let (due, id, got) = self.late.swap_remove(at);
            self.took(id, got, due);
        }
    }
    fn took(&mut self, id: u64, got: Result<Answer, String>, at: Instant) {
        let (what, styles, initiator) = self.open.remove(&id).unwrap_or_default();
        self.send(at);
        if self.dropped.remove(&id) {
            return;
        }
        let mut seen = self.seen.borrow_mut();
        let got = got.and_then(|a| match a.body.len() {
            n if n > self.most => Err(format!("{} KB, which is too much", n / 1024)),
            _ => Ok(a),
        });
        let a = match got {
            Ok(a) => a,
            Err(why) => {
                if self.saved.is_some() && why == NOT_SAVED {
                    seen.missing_initiators.push(initiator.to_owned());
                }
                seen.failed.push(format!("{what}: {why}"));
                self.came.push_back((id, Arrival::Failed(why)));
                return;
            }
        };
        seen.bytes += a.body.len();
        let status = match a.status {
            200..=299 => 200,
            404 | 410 => 404,
            401 | 403 => 403,
            429 => 429,
            n => {
                seen.failed.push(format!("{what}: status {n}"));
                let why = Arrival::Failed(format!("status {n}"));
                self.came.push_back((id, why));
                return;
            }
        };
        if status != 200 {
            seen.failed.push(format!("{what}: status {status}"));
            let kind = a.kind.as_deref().unwrap_or("text/plain");
            let head = self.head(status, &a.url, kind, Vec::new());
            self.came.push_back((id, head));
            // A picture is shown even if its server calls it missing.
            self.came.push_back((id, Arrival::Data(a.body)));
        } else {
            let guess = match kind_of(&a.url, &a.body) {
                "text/javascript" if styles => "text/css",
                k => k,
            };
            let kind = a.kind.as_deref().unwrap_or(guess);
            let head = self.head(200, &a.url, kind, Vec::new());
            self.came.push_back((id, head));
            self.came.push_back((id, Arrival::Data(a.body)));
        }
        self.came.push_back((id, Arrival::Done));
    }
}
impl Net for Web {
    fn start(&mut self, id: u64, r: Request) {
        let mut seen = self.seen.borrow_mut();
        seen.names.insert(id, r.url.clone());
        if r.picture && !self.pictures {
            // Nobody looks at it here, so it is not fetched.
            seen.pictures += 1;
            self.came.push_back((id, Arrival::Picture(640, 480)));
            return;
        }
        seen.asked += 1;
        let refused = match &*r.method {
            "GET" => false,
            "POST" => std::str::from_utf8(&r.body).is_err(),
            "OPTIONS" => {
                seen.preflights += 1;
                let of = |name: &str| {
                    let h = r.headers.iter().find(|h| h.0.eq_ignore_ascii_case(name));
                    h.map_or(String::new(), |h| h.1.clone())
                };
                let leave = vec![
                    (
                        "Access-Control-Allow-Methods".into(),
                        of("access-control-request-method"),
                    ),
                    (
                        "Access-Control-Allow-Headers".into(),
                        of("access-control-request-headers"),
                    ),
                ];
                let head = self.head(204, &r.url, "text/plain", leave);
                self.came.push_back((id, head));
                self.came.push_back((id, Arrival::Done));
                return;
            }
            _ => true,
        };
        if refused {
            let why = "not something Browse can send";
            seen.failed.push(format!("{} {}: {why}", r.method, r.url));
            self.came.push_back((id, Arrival::Failed(why.into())));
            return;
        }
        drop(seen);
        self.wanted.push_back((id, r));
        self.send(clock::now());
    }
    fn hurry(&mut self, id: u64, rank: Rank) {
        for w in self.wanted.iter_mut().filter(|w| w.0 == id) {
            w.1.rank = rank;
        }
        let mut seen = self.seen.borrow_mut();
        for o in seen.order.iter_mut().filter(|o| o.0 == id) {
            o.1 = rank;
        }
    }
    fn cancel(&mut self, id: u64) {
        self.wanted.retain(|w| w.0 != id);
        self.came.retain(|c| c.0 != id);
        if self.open.contains_key(&id) {
            self.dropped.insert(id);
        }
    }
    fn poll(&mut self, wait: Duration) -> Option<(u64, Arrival)> {
        while let Ok((id, got)) = self.from.try_recv() {
            self.took(id, got, clock::now());
        }
        let due = self.late();
        if self.came.is_empty() && !wait.is_zero() {
            if let Some(due) = due {
                let left = due.saturating_duration_since(clock::now());
                std::thread::sleep(wait.min(left));
                self.late();
            } else if let Ok((id, got)) = self.from.recv_timeout(wait) {
                self.took(id, got, clock::now());
            }
        }
        let next = self.came.pop_front();
        if let Some((id, _)) = &next {
            self.seen.borrow_mut().heard = Some(*id);
        }
        next
    }
    fn busy(&self) -> bool {
        !self.came.is_empty() || !self.wanted.is_empty() || self.open.len() > self.dropped.len()
    }
}
/// What a file most likely is, from its name and then from how it begins.
fn kind_of(url: &str, bytes: &[u8]) -> &'static str {
    let path = url.split(['?', '#']).next().unwrap_or(url);
    let name = path.rsplit('/').next().unwrap_or(path);
    match name.rsplit_once('.').map_or("", |n| n.1) {
        "js" | "mjs" | "cjs" => return "text/javascript",
        "css" => return "text/css",
        "json" | "map" => return "application/json",
        "svg" => return "image/svg+xml",
        "wasm" => return "application/wasm",
        _ => {}
    }
    let start = &bytes[..bytes.len().min(512)];
    match start.trim_ascii_start() {
        [b'{' | b'[', ..] => "application/json",
        [b'<', b'?', b'x', ..] => "application/xml",
        [b'<', ..] => "text/html",
        t if String::from_utf8_lossy(t).matches('\u{FFFD}').count() < 2 => "text/javascript",
        _ => "application/octet-stream",
    }
}

// ---- The visit ----

/// Processor time this process has used, as the system counts it.
pub fn used() -> f64 {
    let id = nix::time::ClockId::CLOCK_PROCESS_CPUTIME_ID;
    nix::time::clock_gettime(id).map_or(0.0, |t| Duration::from(t).as_secs_f64())
}
/// The words of an HTML text, roughly.
fn words(html: &str) -> String {
    let mut out = String::new();
    let mut rest = html;
    while let Some(i) = rest.find('<') {
        out.push_str(&rest[..i]);
        out.push(' ');
        rest = &rest[i..];
        let raw = ["<script", "<style", "<svg", "<head"]
            .iter()
            .find(|t| rest.starts_with(**t));
        let end = match raw {
            Some(t) => rest.find(&t.replace('<', "</")).unwrap_or(0),
            None => 0,
        };
        rest = &rest[end..];
        rest = rest.find('>').map_or("", |i| &rest[i + 1..]);
    }
    out.push_str(rest);
    out.split_whitespace().collect::<Vec<_>>().join(" ")
}

pub fn visit(s: &Settings) {
    for address in &s.paths {
        one(s, address);
    }
}
/// A page that has come to rest, and what it took.
pub struct Loaded {
    pub p: LivePage,
    pub seen: Rc<RefCell<Seen>>,
    /// Its words as they came.
    pub text: String,
    pub status: Status,
    pub processor: f64,
    pub page_time: f64,
    pub longest: Duration,
    pub peak: usize,
}
pub fn load(s: &Settings, address: &str, high: u32, pictures: bool) -> Result<Loaded, String> {
    let saved = s
        .saved
        .as_deref()
        .map(Saved::open)
        .transpose()?
        .map(Rc::new);
    let address = saved.as_ref().map_or(address, |s| &s.page);
    let file = std::fs::canonicalize(address).ok();
    let url = match &file {
        Some(f) => Url::parse(&format!("file://{}", f.display()), None),
        None => Url::parse(address, None),
    };
    let url = url.ok_or("not an address")?;
    let kept = s.kept.as_ref().map(|k| k.join(url.hostname()));
    FROM_FILE.store(file.is_some(), Ordering::Relaxed);
    let first = Request {
        headers: vec![
            ("Accept".into(), "text/html,*/*;q=0.8".into()),
            ("Accept-Language".into(), "en-US,en;q=0.5".into()),
        ],
        ..Request::get(&url.href())
    };
    let doc = match &saved {
        Some(s) => s.answer(&first)?,
        None if Path::new(address).exists() => Answer {
            status: 200,
            url: format!("https://{NOWHERE}/"),
            body: std::fs::read(address).map_err(|e| e.to_string())?,
            kind: None,
        },
        None => ask_or_recall(&first, kept.as_deref())?,
    };
    let text = String::from_utf8_lossy(&doc.body).into_owned();
    if doc.status != 200 && saved.is_none() {
        let start: String = words(&text).chars().take(200).collect();
        return Err(format!("status {}\n{start}", doc.status));
    }
    let origin = Url::parse(&doc.url, None).map_or(String::new(), |u| u.origin());
    let seen = Rc::new(RefCell::new(Seen::default()));
    let options = Options {
        width: 536,
        height: high,
        scale: 2.0,
        heap: s.heap,
        // GREY=4 is the panel of a reader, which pages are told and for which
        // pictures are kept in greys.
        grey: std::env::var("GREY").map_or(0, |n| n.parse().unwrap_or(4)),
        // A script is not to be cut off because this machine has other work.
        // Long, as a busy machine is no fault of the page's. Pages that never
        // end by themselves are to be tried with what Browse gives them.
        patience: Duration::from_secs(
            std::env::var("PATIENCE")
                .ok()
                .and_then(|seconds| seconds.parse().ok())
                .unwrap_or(match PACED.load(Ordering::Relaxed) {
                    true => 30,
                    false => 150,
                }),
        ),
        user_agent: AGENT.into(),
        zone: Rc::new(Zone::system()),
        zone_data: crate::zones::data,
        book: Some(Rc::new(kobo_paint::FontBook::new())),
        hyphens: Some(Rc::new(crate::words::of_language)),
        // The other side of a comparison is a narrow window, not a small screen.
        small_screen: s.phone,
        ahead: if s.phone { 2 } else { 0 },
        pulse: match s.breaks.filter(|&b| b != 0) {
            Some(b) => Some(crate::random::pulse(b)),
            None => crate::pace::pulse(),
        },
        slice: s.slice.or_else(crate::pace::slice),
        early: true,
        ..Options::default()
    };
    let mut web = Web::new(origin, s.most, seen.clone());
    (web.kept, web.saved, web.pictures) = (kept, saved, pictures);
    let before = used();
    let mut p = LivePage::new(&doc.url, options, Box::new(web));
    p.vm.set_pulse_always(s.breaks.is_some());
    if let Some(seed) = s.breaks.filter(|b| b % 4 == 3) {
        p.vm.collect_at_random = Some((seed, 500));
        p.vm.heap.poll = 0;
    }
    if pictures {
        p.set_decoder(Box::new(crate::pictures::Files));
    }
    // What a comparison puts before every page, such as dice that always fall
    // the same way.
    if let Some(code) = std::env::var_os("BEFORE").and_then(|f| std::fs::read_to_string(f).ok()) {
        if let Err(why) = p.eval(&code) {
            eprintln!("before the page: {why}");
        }
    }
    if PACED.load(Ordering::Relaxed) {
        crate::pace::run(&mut p, &text, &seen);
        std::process::exit(0);
    }
    // As it came, so that the page's own encoding is found out as it is in
    // Browse. A saved one counts as HTML whatever its host called it.
    let label = doc.kind.as_deref().and_then(kobo_page::charset::of_type);
    if let Some(label) = label {
        p.set_type(&format!("text/html; charset={label}"));
    }
    p.read_bytes(&doc.body);
    p.end();
    let start = p.now();
    let mut first = First {
        begun: before,
        could: None,
        does: None,
    };
    let (status, longest, peak) = settle(&mut p, skipped(), Some(&mut first));
    if s.first {
        first.tell();
        seen.borrow().tell_pictures();
    }
    Ok(Loaded {
        processor: used() - before,
        page_time: (p.now() - start).as_secs_f64(),
        p,
        seen,
        text,
        status,
        longest,
        peak,
    })
}
/// When the text of a page can first be read, in seconds of processor time.
pub struct First {
    begun: f64,
    /// The first screen was there but for its fonts.
    could: Option<f64>,
    does: Option<f64>,
}
impl First {
    fn look(&mut self, p: &mut LivePage) {
        if self.does.is_some() {
            return;
        }
        // Asking is part of what it takes to show a page, so its cost counts.
        let does = p.first_screen();
        if self.could.is_none() && (does || kobo_page::first::waits_for_fonts(p.page())) {
            self.could = Some(used() - self.begun);
        }
        if does {
            self.does = Some(used() - self.begun);
            // To be compared with what the page looks like in the end.
            if let Some(name) = std::env::var_os("FIRST") {
                let written = first_picture(p).map(|x| std::fs::write(&name, x));
                if !matches!(written, Some(Ok(()))) {
                    eprintln!("no picture of the first screen");
                }
            }
        }
    }
    fn tell(&self) {
        let or = |x: Option<f64>| x.map_or("never".into(), |x| format!("{x:.2} s"));
        println!(
            "text could be read after {}, is shown after {}",
            or(self.could),
            or(self.does)
        );
    }
}

fn first_picture(p: &mut LivePage) -> Option<Vec<u8>> {
    let mut scene = p.scene()?;
    let fonts = p.fonts();
    let window = Window {
        top: 0.0,
        width: 1072,
        height: SCREEN * 2,
        scale: 2.0,
        fixed: true,
        stuck: true,
        color: false,
    };
    p.develop(&mut scene, 0.0, SCREEN as f32);
    let mut painter = Painter::with_drawings(Box::new(crate::pictures::Pens::new()));
    // The greys are those of a reader.
    painter.set_paper(true);
    Some(png(&painter.paint(
        &scene,
        &Bands::of(&scene),
        &fonts,
        window,
    )))
}

/// Lets a page work until it rests. Tells how it is then, the longest step and
/// the most memory its scripts had.
pub fn settle(
    p: &mut LivePage,
    skipped: Duration,
    mut first: Option<&mut First>,
) -> (Status, Duration, usize) {
    let start = p.now();
    let most = p.page().tasks.ahead() + skipped;
    let (mut peak, mut longest) = (0, Duration::ZERO);
    // Many of the random pages are never done, and that is no fault of theirs.
    let patience = match HURRY.load(Ordering::Relaxed) {
        true => Duration::from_secs(2),
        false => PATIENCE,
    };
    let (begun, used_before) = (Instant::now(), used());
    let mut looked = begun;
    let status = loop {
        let at = Instant::now();
        let status = p.step(Duration::from_millis(20));
        longest = longest.max(at.elapsed());
        if let Some(f) = &mut first {
            f.look(p);
        }
        peak = peak.max(p.vm.heap_bytes());
        let busy = p.page().wire.borrow().busy();
        match status {
            Status::Idle | Status::Stopped => break status,
            Status::Until(t) if !busy => {
                let tasks = &mut p.page().tasks;
                if tasks.ahead() + t.saturating_duration_since(tasks.now()) > most {
                    break status;
                }
                tasks.skip_to(t);
            }
            _ => {}
        }
        if p.now() - start > patience && looked.elapsed() > Duration::from_secs(1) {
            looked = Instant::now();
            // On a machine that has other work, a page that is still busy did
            // not have its time yet.
            let (work, wall) = (used() - used_before, begun.elapsed().as_secs_f64());
            let most = patience.as_secs_f64();
            if work > most || work < wall / 10.0 || wall > most * 6.0 {
                break status;
            }
        }
    };
    (status, longest, peak)
}

/// The reader has gone to another place of the page.
fn go_to(l: &mut Loaded, top: f32) {
    kobo_page::ui::scrolled_to(&mut l.p.vm, 0.0, top.into());
    rest(l, MOMENT);
}
fn rest(l: &mut Loaded, skipped: Duration) {
    l.longest = l.longest.max(settle(&mut l.p, skipped, None).1);
}
/// Does something for which a reader has to wait, and keeps how long it took.
fn waited<T>(longest: &mut f64, f: impl FnOnce() -> T) -> T {
    let before = used();
    let out = f();
    *longest = longest.max(used() - before);
    out
}
/// A page that keeps the reader waiting for so many seconds here would do so
/// for minutes there.
const TOO_LONG: f64 = 4.0;
/// Time a page has to follow when it is scrolled. Bars that go away wait for the
/// end of the movement, and then a while more.
const MOMENT: Duration = Duration::from_secs(1);

/// Pictures of screens of a page: `OUT-0.png` and so on for each place given,
/// from the page saved in `--saved`, or `OUT` for an address or a file.
pub fn paint(s: &Settings) {
    let (address, out, tops) = match (&s.saved, &s.paths[..]) {
        (Some(_), [out, tops @ ..]) => ("", out, tops),
        (None, [address, out, tops @ ..]) => (address.as_str(), out, tops),
        _ => {
            eprintln!("page-check paint [--saved DIR | URL | FILE] OUT [TOP...]");
            std::process::exit(2);
        }
    };
    HURRY.store(s.breaks.is_some(), Ordering::Relaxed);
    let mut l = load(s, address, SCREEN, true).unwrap_or_else(|why| {
        eprintln!("refused: {why}");
        std::process::exit(1);
    });
    for (i, l) in l.p.page().console.iter().enumerate() {
        if i < 60 || l.starts_with("The page's scripts were stopped") {
            println!("console: {}", l.chars().take(600).collect::<String>());
        }
    }
    for f in &l.seen.borrow().failed {
        println!("failed: {f}");
    }
    if let Some(seed) = s.breaks {
        crate::random::use_it(&mut l.p, seed);
        l.p.vm.set_pulse(None);
        if let Some(other) = crate::random::differs(&mut l.p) {
            eprintln!("laid out otherwise from the start: {other}");
            // Whoever asks something as well looks for the cause.
            if s.eval.is_none() {
                std::process::exit(3);
            }
        }
    }
    let scripts = l.processor;
    let tops: Vec<f32> = tops.iter().filter_map(|t| t.parse().ok()).collect();
    let tops = if tops.is_empty() { vec![0.0] } else { tops };
    // Down the page and back, as somebody would who looks around: what a page
    // fetches or does only when it is scrolled to is there in every picture.
    let before = used();
    let mut longest = 0.0;
    let mut painter = Painter::with_drawings(Box::new(crate::pictures::Pens::new()));
    // The greys are those of a reader.
    painter.set_paper(true);
    for &top in tops[1..].iter().chain(&tops[..1]) {
        go_to(&mut l, top);
        // Some pictures are asked for only once it is known where they go.
        waited(&mut longest, || l.p.scene());
        rest(&mut l, MOMENT);
    }
    // What begins to wait only when it is near the screen has its time too.
    rest(&mut l, skipped());
    let scrolled = used() - before;
    // Fonts and pictures have come by now, so what it measures is what is seen.
    if let Some(code) = &s.eval {
        let (Ok(v) | Err(v)) = l.p.eval(code);
        println!("eval: {v}");
    }
    let (mut laid, mut painted) = (0.0, 0.0);
    let (mut high, mut items) = (0.0f32, 0);
    for (i, &top) in tops.iter().enumerate() {
        let before = used();
        go_to(&mut l, top);
        let mut scene = waited(&mut longest, || l.p.scene());
        // Pictures are asked for only once it is known where they go, and
        // fonts once it is known that there is text in them.
        for _ in 0..4 {
            let awaits = l.p.page().wire.borrow().busy();
            rest(&mut l, MOMENT);
            if !l.p.pictures().0 && !awaits {
                break;
            }
            scene = waited(&mut longest, || l.p.scene());
        }
        let Some(mut scene) = scene else {
            println!("nothing to paint");
            std::process::exit(1);
        };
        if i == 0 {
            (high, items) = (scene.size[1], scene.items.len());
        }
        let fonts = l.p.fonts();
        laid += used() - before;
        let before = used();
        let window = Window {
            top,
            width: 1072,
            height: SCREEN * 2,
            scale: 2.0,
            // Beside a picture of the same place these have to be there too.
            fixed: true,
            stuck: true,
            color: false,
        };
        l.p.develop(&mut scene, top, top + SCREEN as f32);
        if l.p.pictures().0 {
            // One of them is broken, and there are words for it.
            scene = l.p.scene().unwrap_or(scene);
            l.p.develop(&mut scene, top, top + SCREEN as f32);
        }
        let developed = used() - before;
        if std::env::var_os("WHOLE").is_some() {
            println!("whole {:?}", scene.whole);
        }
        if std::env::var_os("LAYERS").is_some() {
            for i in &scene.items {
                if let kobo_paint::scene::Item::Push(l) = i {
                    let l = kobo_paint::scene::Layer {
                        mask: l.mask.as_ref().map(|_| Vec::new().into()),
                        ..(**l).clone()
                    };
                    println!("{}", format!("{l:?}").replace(": None", ""));
                }
            }
        }
        let bands = Bands::of(&scene);
        let sorted = used() - before - developed;
        let from = used();
        let pixels = painter.paint(&scene, &bands, &fonts, window);
        let first = used() - from;
        // Letters are kept, so the same screen again takes less. The clock is a
        // coarse one, and somebody may want to look at what takes the time.
        let times = std::env::var("AGAIN").ok().and_then(|n| n.parse().ok());
        let times: u32 = times.unwrap_or(1);
        for _ in 0..times {
            painter.paint(&scene, &bands, &fonts, window);
        }
        let again = (used() - from - first) / f64::from(times.max(1));
        println!(
            "screen {i}: pictures {:.1} ms, sorted {:.1} ms, painted {:.1} ms, again {:.1} ms",
            developed * 1e3,
            sorted * 1e3,
            first * 1e3,
            again * 1e3
        );
        let name = match s.saved {
            Some(_) => format!("{out}-{i}.png"),
            None if i == 0 => out.clone(),
            None => out.replace(".png", &format!("-{i}.png")),
        };
        if let Err(e) = std::fs::write(&name, png(&pixels)) {
            eprintln!("{name}: {e}");
        }
        painted += used() - before;
        longest = f64::max(longest, developed + sorted + first);
    }
    let sum = scripts + scrolled + laid + painted;
    println!("high {:.0}", high);
    println!(
        "items {items}, scripts {scripts:.2} s, scrolling {scrolled:.2} s, \
         layout {laid:.2} s, paint {painted:.2} s"
    );
    l.p.vm.collect_garbage();
    let pictures = l.p.picture_bytes() as f64 / f64::from(1 << 20);
    println!(
        "processor {sum:.2} s, longest step {:.2} s, longest screen {longest:.2} s, heap {:.1} MB, beside it {:.1} MB, pictures {pictures:.1} MB",
        l.longest.as_secs_f64(),
        l.peak as f64 / 1048576.0,
        l.p.vm.heap.beside as f64 / 1048576.0
    );
    if s.breaks.is_some() && longest > TOO_LONG {
        eprintln!("too long: {longest:.1} s for one screen");
        std::process::exit(4);
    }
}
/// The page area of the reader's screen in CSS pixels.
pub const SCREEN: u32 = 635;

pub fn png(p: &Pixels) -> Vec<u8> {
    let row = p.width as usize;
    let mut raw = Vec::with_capacity(p.data.len() + p.height as usize);
    for line in p.data.chunks(row) {
        raw.push(0);
        raw.extend_from_slice(line);
    }
    let mut out = vec![137, 80, 78, 71, 13, 10, 26, 10];
    let mut part = |kind: &[u8; 4], data: &[u8]| {
        out.extend((data.len() as u32).to_be_bytes());
        let from = out.len();
        out.extend_from_slice(kind);
        out.extend_from_slice(data);
        let mut sum = !0u32;
        for &b in &out[from..] {
            sum ^= u32::from(b);
            for _ in 0..8 {
                sum = (sum >> 1) ^ (0xedb8_8320 & (sum & 1).wrapping_neg());
            }
        }
        out.extend((!sum).to_be_bytes());
    };
    let mut head = [p.width.to_be_bytes(), p.height.to_be_bytes()].concat();
    head.extend([8, 0, 0, 0, 0]);
    part(b"IHDR", &head);
    part(
        b"IDAT",
        &miniz_oxide::deflate::compress_to_vec_zlib(&raw, 2),
    );
    part(b"IEND", &[]);
    out
}

fn one(s: &Settings, address: &str) {
    println!("== {address}");
    let l = match load(s, address, 724, false) {
        Ok(l) => l,
        Err(why) => return println!("refused: {why}"),
    };
    let (mut p, seen, text, status) = (l.p, l.seen, l.text, l.status);
    let (took, page_time, longest, peak) = (l.processor, l.page_time, l.longest, l.peak);
    for a in p.asks() {
        println!(
            "asks: {}",
            format!("{a:?}").chars().take(200).collect::<String>()
        );
    }
    for l in std::mem::take(&mut p.page().console).into_iter().take(40) {
        println!("console: {}", l.chars().take(1200).collect::<String>());
    }
    if let Some(code) = &s.eval {
        match p.eval(code) {
            Ok(v) | Err(v) => println!("eval: {v}"),
        }
    }
    let snapshot = p.snapshot();
    let seen = seen.borrow();
    for f in &seen.failed {
        println!("failed: {f}");
    }
    let (now, first) = (words(&snapshot), words(&text));
    println!(
        "{status:?} after {page_time:.1} s, processor {took:.2} s, longest step {:.2} s, heap {:.1} MB",
        longest.as_secs_f64(),
        peak as f64 / 1048576.0,
    );
    println!(
        "{} requests, {} KB, {} preflights, {} pictures, {} failed",
        seen.asked,
        seen.bytes / 1024,
        seen.preflights,
        seen.pictures,
        seen.failed.len()
    );
    let start: String = now.chars().take(300).collect();
    println!(
        "{} characters to read, {} as it came: {start}",
        now.chars().count(),
        first.chars().count()
    );
    if s.html {
        println!("{snapshot}");
    }
}

#[test]
fn replay_reports_missing_scripts_by_initiator_and_ignores_cancellations() {
    let seen = Rc::new(RefCell::new(Seen::default()));
    let mut web = Web::new("https://example.test".into(), LARGEST, seen.clone());
    web.delay = None;
    web.saved = Some(Rc::new(Saved {
        dir: PathBuf::new(),
        page: "https://example.test/".into(),
        all: HashMap::new(),
    }));
    let mut script = Request::get("https://example.test/modules?part=1");
    script.initiator = "script";
    web.start(1, script);
    web.start(2, Request::get("https://example.test/cancelled"));
    web.cancel(2);
    assert!(matches!(
        web.poll(Duration::ZERO),
        Some((1, Arrival::Failed(_)))
    ));
    assert!(web.poll(Duration::ZERO).is_none());
    assert_eq!(seen.borrow().missing_initiators, ["script"]);
}
