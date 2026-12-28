//! How a page gets at the network: through whoever runs it.
//!
//! The process that runs scripts has no network of its own. It asks for a
//! request to be made and is told, bit by bit, what comes back.

use crate::asker::Signed;
use crate::cookies::{Step, Why};
use crate::fetch::data;
use crate::url::Url;
use std::collections::{HashMap, HashSet, VecDeque};
use std::fmt;
use std::sync::Arc;
use std::time::{Duration, Instant};

/// How soon something is wanted. Whoever fetches only a few things at a time
/// takes them in this order.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug, Default)]
pub enum Rank {
    /// Nothing can be shown without it: sheets, and scripts the parser stops
    /// for.
    First,
    /// A picture on the part of the page that somebody looks at. Without it
    /// there is a hole, which no script mends.
    Seen,
    Font,
    #[default]
    Usual,
    /// Scripts and frames that can come once the page is shown.
    Later,
    Picture,
}

#[derive(Clone, Default)]
pub struct Request {
    pub method: String,
    pub url: String,
    pub headers: Vec<(String, String)>,
    /// Shared, so that a file is not in memory once more while it is sent.
    pub body: Arc<Vec<u8>>,
    /// Whether redirects are followed here or told of. A host that can only
    /// follow them says in [`Head::url`] where it ended up.
    pub follow: bool,
    pub credentials: bool,
    /// It is for an `img`. Whoever fetches it may answer with
    /// [`Arrival::Picture`] and keep the file, as the page only wants to know
    /// how large it is.
    pub picture: bool,
    pub rank: Rank,
    /// The origin of the page in front, when all around whoever asks belongs to
    /// its site. Empty otherwise.
    pub front: String,
    /// The origin that asks. Empty when it is like no other.
    pub from: String,
    pub step: Step,
    /// Another site has sent it on already.
    pub sent_on: bool,
    /// Sent to tell somebody something, also when the page is left before there
    /// is an answer. Hardly a page needs that one to be read.
    pub report: bool,
    /// What in the page it is for, in the words that `performance` has for it.
    /// Empty when no page is told of it.
    pub initiator: &'static str,
    /// What the element says of the address of its page being told, by its
    /// `referrerpolicy`. Empty when that goes by the page.
    pub policy: &'static str,
}
/// How a request went, for `performance`.
#[derive(Clone, Debug)]
pub struct Trip {
    pub realm: u16,
    pub url: String,
    pub initiator: &'static str,
    pub start: Instant,
    pub head: Option<Instant>,
    pub status: u16,
    /// Bytes of the body as they came to the page.
    pub size: usize,
    pub kind: Option<String>,
    pub server: Option<String>,
    /// The page may know all of this: it asked its own site, or that other one
    /// has nothing against it.
    pub open: bool,
    from: String,
    follow: bool,
}
impl Request {
    /// Which cookies go with it, and whether those of the answer are kept.
    pub fn why(&self) -> Why {
        let why = Why::asked(&self.front, &self.from, self.step, &self.method);
        let why = if self.sent_on { why.sent_on() } else { why };
        if self.credentials {
            why
        } else {
            why.without()
        }
    }
    pub fn get(url: &str) -> Request {
        Request {
            method: "GET".into(),
            url: url.into(),
            follow: true,
            credentials: true,
            ..Request::default()
        }
    }
    /// For a page that no other page has asked for: an address that was typed, a
    /// bookmark, a step back, a page loaded again. Not for one that a page
    /// leads to: see [`crate::ask::Navigation::request`].
    pub fn by_hand(url: &str) -> Request {
        Request {
            from: crate::url::origin(url),
            step: Step::Page,
            rank: Rank::First,
            ..Request::get(url)
        }
    }
    pub fn picture(url: &str) -> Request {
        Request {
            picture: true,
            rank: Rank::Picture,
            initiator: "img",
            ..Request::get(url)
        }
    }
    /// Makes it the one that goes to where a server has sent it on, with this
    /// status. The address itself is left as the page wrote it.
    pub fn is_sent_on(&mut self, status: u16, last: &Url, next: &Url) {
        // A form that was taken is followed by a page to look at.
        if (matches!(status, 301 | 302) && self.method == "POST")
            || (status == 303 && self.method != "HEAD")
        {
            self.method = "GET".into();
            self.body = Arc::default();
            let is_page = self.step != Step::No;
            self.headers.retain(|h| {
                let name = h.0.to_ascii_lowercase();
                !(name.starts_with("content-") || is_page && name == "origin")
            });
        }
        let is_other = next.origin() != last.origin();
        if is_other {
            // It was meant for the site before.
            { &mut self.headers }.retain(|h| !h.0.eq_ignore_ascii_case("authorization"));
        }
        for (name, value) in &mut self.headers {
            // Whoever is asked now hears no more of the page before than that
            // it is from there, and one that another site has sent on does not
            // count as asked for by the first.
            if name.eq_ignore_ascii_case("referer") {
                let from = crate::url::origin(value);
                if from != next.origin() {
                    *value = format!("{from}/");
                }
            } else if name.eq_ignore_ascii_case("origin") && is_other && *value != last.origin() {
                *value = "null".into();
            }
        }
    }
    fn asks_the_same(&self, other: &Request) -> bool {
        let all = |r: &Request| (r.follow, r.credentials, r.picture);
        // Whoever looks ahead may not have come to what the page says of its
        // address, for which nothing is fetched twice.
        let headers = |r: &Request| -> Vec<(String, String)> {
            let all = r.headers.iter().filter(|h| h.0 != "Referer");
            all.cloned().collect()
        };
        self.url == other.url
            && self.method == other.method
            && headers(self) == headers(other)
            && self.body == other.body
            && all(self) == all(other)
            && (&self.front, &self.from) == (&other.front, &other.from)
    }
}

/// Headers by their names only: what is in some of them signs somebody in.
struct Names<'a>(&'a [(String, String)]);
impl fmt::Debug for Names<'_> {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        f.debug_list().entries(self.0.iter().map(|h| &h.0)).finish()
    }
}
impl fmt::Debug for Request {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        f.debug_struct("Request")
            .field("method", &self.method)
            .field("url", &self.url)
            .field("headers", &Names(&self.headers))
            .field("body", &self.body.len())
            .field("rank", &self.rank)
            .field("step", &self.step)
            .finish_non_exhaustive()
    }
}

#[derive(Clone, Default)]
pub struct Head {
    pub status: u16,
    pub reason: String,
    /// Where it came from in the end.
    pub url: String,
    pub headers: Vec<(String, String)>,
}
impl fmt::Debug for Head {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        f.debug_struct("Head")
            .field("status", &self.status)
            .field("url", &self.url)
            .field("headers", &Names(&self.headers))
            .finish_non_exhaustive()
    }
}
impl Head {
    pub fn header(&self, name: &str) -> Option<&str> {
        self.headers
            .iter()
            .find(|h| h.0.eq_ignore_ascii_case(name))
            .map(|h| h.1.as_str())
    }
    /// What the body is said to be. A server that says so more than once means
    /// the last of it.
    pub fn kind(&self) -> Option<String> {
        let of = |h: &&(String, String)| h.0.eq_ignore_ascii_case("content-type");
        let all: Vec<&str> = self.headers.iter().filter(of).map(|h| &*h.1).collect();
        if let [one] = all[..] {
            return Some(one.into());
        }
        let read = crate::fetch::mime::of_header(Some(&all.join(",")));
        read.map(|m| m.write())
            .or_else(|| all.last().map(|&s| s.into()))
    }
}

#[derive(Clone)]
pub enum Arrival {
    /// So many bytes of the request's body have gone out in all. Telling this
    /// is optional.
    Sent(usize),
    Head(Head),
    Data(Vec<u8>),
    /// All there is to say of a picture: its width and height in pixels.
    Picture(u32, u32),
    Done,
    Failed(String),
}

impl fmt::Debug for Arrival {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        match self {
            Arrival::Sent(n) => write!(f, "Sent({n})"),
            Arrival::Head(h) => h.fmt(f),
            Arrival::Data(d) => write!(f, "Data({} bytes)", d.len()),
            Arrival::Picture(w, h) => write!(f, "Picture({w}, {h})"),
            Arrival::Done => f.write_str("Done"),
            Arrival::Failed(why) => write!(f, "Failed({why})"),
        }
    }
}

pub trait Net {
    /// Begins a request. What arrives for it carries this number.
    fn start(&mut self, id: u64, request: Request);
    fn cancel(&mut self, id: u64);
    /// One that was begun matters more by now than it did then. Whoever still
    /// has it in a queue moves it up.
    fn hurry(&mut self, _id: u64, _rank: Rank) {}
    /// The next thing to arrive, waiting this long for it at most.
    fn poll(&mut self, wait: Duration) -> Option<(u64, Arrival)>;
    /// Whether anything asked for has yet to arrive.
    fn busy(&self) -> bool;
    /// Whether [`Net::poll`] may be called until an answer is there, while
    /// everything else stands still.
    fn can_wait(&self) -> bool {
        false
    }
}

/// No network at all.
pub struct Offline(Vec<u64>);
impl Offline {
    pub fn new() -> Offline {
        Offline(Vec::new())
    }
}
impl Default for Offline {
    fn default() -> Self {
        Offline::new()
    }
}
impl Net for Offline {
    fn start(&mut self, id: u64, _: Request) {
        self.0.push(id);
    }
    fn cancel(&mut self, id: u64) {
        self.0.retain(|&x| x != id);
    }
    fn poll(&mut self, _: Duration) -> Option<(u64, Arrival)> {
        self.0
            .pop()
            .map(|id| (id, Arrival::Failed("offline".into())))
    }
    fn busy(&self) -> bool {
        !self.0.is_empty()
    }
}

/// What was asked for before the page came to it.
struct Ahead {
    id: u64,
    request: Request,
    got: Vec<Arrival>,
    /// How large that is.
    bytes: usize,
    is_over: bool,
}
/// So many requests that nobody has come for yet are under way at once. It is
/// a few more than any program makes at a time, so that what matters less never
/// takes their turn.
const OPEN: usize = 8;
/// No more of them are begun while this much lies here for them, as whoever
/// fetches it may keep it as well.
const KEPT: usize = 1 << 20;
/// The connection as the page holds it: numbers its requests, and lets one
/// wait for its answer without losing what arrives for others meanwhile.
pub struct Wire {
    net: Box<dyn Net>,
    early: VecDeque<(u64, Arrival)>,
    ahead: Vec<Ahead>,
    /// What is asked for ahead when there is room for it.
    planned: VecDeque<Request>,
    last: u64,
    /// The running window's realm, and those of the windows that asked for
    /// what is on its way.
    pub realm: u16,
    whose: HashMap<u64, u16>,
    trips: HashMap<u64, Trip>,
    /// Those whose answers may change what the page says: scripts, sheets and
    /// what scripts fetch.
    wanted: HashSet<u64>,
    /// What this window asks for does not go out yet.
    holding: Option<u16>,
    held: Vec<(u64, Request)>,
    /// What `blob:` addresses stand for. They work for anything the page
    /// fetches, because the answer is given here.
    pub blobs: HashMap<String, (crate::blob::Bytes, String)>,
}
impl Wire {
    pub fn new(net: Box<dyn Net>) -> Wire {
        Wire {
            net,
            early: VecDeque::new(),
            ahead: Vec::new(),
            planned: VecDeque::new(),
            last: 0,
            realm: 0,
            whose: HashMap::new(),
            trips: HashMap::new(),
            wanted: HashSet::new(),
            holding: None,
            held: Vec::new(),
            blobs: HashMap::new(),
        }
    }
    /// Asks for something the page is about to ask for in the same words. What
    /// comes is kept until it does.
    pub fn start_ahead(&mut self, request: Signed) {
        let request = request.into_request();
        let mut all = self.ahead.iter().map(|a| &a.request).chain(&self.planned);
        if !all.any(|a| a.asks_the_same(&request)) {
            self.planned.push_back(request);
            self.begin_planned();
        }
    }
    fn begin_planned(&mut self) {
        while !self.planned.is_empty()
            && self.ahead.iter().filter(|a| !a.is_over).count() < OPEN
            && self.ahead.iter().map(|a| a.bytes).sum::<usize>() < KEPT
        {
            let Some(request) = self.planned.pop_front() else {
                return;
            };
            self.last += 1;
            self.net.start(self.last, request.clone());
            self.ahead.push(Ahead {
                id: self.last,
                request,
                got: Vec::new(),
                bytes: 0,
                is_over: false,
            });
        }
    }
    /// Nobody will ask for what is left of that.
    pub fn drop_ahead(&mut self) {
        self.planned.clear();
        for a in std::mem::take(&mut self.ahead) {
            self.net.cancel(a.id);
            self.early.retain(|x| x.0 != a.id);
        }
    }
    pub fn start(&mut self, request: Signed) -> u64 {
        let request = request.into_request();
        let same = |a: &Ahead| a.request.asks_the_same(&request);
        if let Some(at) = self.ahead.iter().position(same) {
            let a = self.ahead.remove(at);
            self.whose.insert(a.id, self.realm);
            self.note(a.id, a.request.rank);
            self.set_out(a.id, &request);
            for x in a.got.into_iter().rev() {
                self.early.push_front((a.id, x));
            }
            self.begin_planned();
            return a.id;
        }
        self.planned.retain(|a| !a.asks_the_same(&request));
        self.start_new(request)
    }
    /// See [`Net::hurry`].
    pub fn hurry(&mut self, id: u64, rank: Rank) {
        self.net.hurry(id, rank);
    }
    fn set_out(&mut self, id: u64, request: &Request) {
        if request.initiator.is_empty() || !request.url.starts_with("http") {
            return;
        }
        let trip = Trip {
            realm: self.realm,
            url: request.url.clone(),
            initiator: request.initiator,
            start: kobo_js::clock::now(),
            head: None,
            status: 0,
            size: 0,
            kind: None,
            server: None,
            open: false,
            from: request.from.clone(),
            follow: request.follow,
        };
        self.trips.insert(id, trip);
    }
    /// Notes what has arrived. The trip of a request that is over, if a page
    /// is told of it.
    pub fn went(&mut self, id: u64, what: &Arrival) -> Option<Trip> {
        match what {
            Arrival::Head(h) => {
                let t = self.trips.get_mut(&id)?;
                let allows = h.header("timing-allow-origin").is_some_and(|a| {
                    let mut all = a.split(',').map(str::trim);
                    all.any(|o| o == "*" || o == t.from)
                });
                let there = if h.url.is_empty() { &t.url } else { &h.url };
                t.open = allows || crate::url::origin(there) == t.from;
                t.head = Some(kobo_js::clock::now());
                t.status = h.status;
                if t.open {
                    t.kind = h.kind();
                    t.server = h.header("server-timing").map(String::from);
                }
                None
            }
            Arrival::Data(d) => {
                if let Some(t) = self.trips.get_mut(&id) {
                    t.size += d.len();
                }
                None
            }
            Arrival::Done | Arrival::Failed(_) => {
                let t = self.trips.remove(&id)?;
                // Whoever goes on elsewhere by itself is not there yet.
                let goes_on = !t.follow && matches!(t.status, 301..=303 | 307 | 308);
                (!goes_on).then_some(t)
            }
            _ => None,
        }
    }
    fn note(&mut self, id: u64, rank: Rank) {
        if !matches!(rank, Rank::Font | Rank::Seen | Rank::Picture) {
            self.wanted.insert(id);
        }
    }
    /// Lets go of all that only scripts could make use of: of what may change
    /// the page, nothing but `these` is still wanted.
    pub fn keep_only(&mut self, these: &HashSet<u64>) {
        self.drop_ahead();
        let all: Vec<u64> = self.wanted.difference(these).copied().collect();
        for id in all {
            self.cancel(id);
        }
    }
    /// Whether an answer is on its way that may change what the page says.
    pub fn is_wanted(&self) -> bool {
        !self.wanted.is_empty()
    }
    /// What this one brings stands by itself, as a frame does.
    pub fn stands_apart(&mut self, id: u64) {
        self.wanted.remove(&id);
    }
    fn start_new(&mut self, request: Request) -> u64 {
        self.last += 1;
        let id = self.last;
        self.note(id, request.rank);
        self.whose.insert(id, self.realm);
        self.set_out(id, &request);
        if let Some(answer) = self.at_hand(&request) {
            match answer {
                Ok((head, body)) => {
                    self.early.push_back((id, Arrival::Head(head)));
                    if !body.is_empty() {
                        self.early.push_back((id, Arrival::Data(body)));
                    }
                    self.early.push_back((id, Arrival::Done));
                }
                Err(why) => self.early.push_back((id, Arrival::Failed(why))),
            }
            return id;
        }
        if request.url.starts_with("data:") {
            let url = crate::url::Url::parse(&request.url, None);
            match url.as_ref().and_then(crate::fetch::data::read) {
                Some((kind, body)) => {
                    let head = Head {
                        status: 200,
                        reason: "OK".into(),
                        headers: vec![("Content-Type".into(), kind.write())],
                        url: request.url,
                    };
                    self.early.push_back((id, Arrival::Head(head)));
                    self.early.push_back((id, Arrival::Data(body)));
                    self.early.push_back((id, Arrival::Done));
                }
                None => {
                    let why = "the address does not hold what it says".into();
                    self.early.push_back((id, Arrival::Failed(why)));
                }
            }
            return id;
        }
        if self.holding == Some(self.realm) {
            self.held.push((id, request));
        } else {
            self.net.start(id, request);
        }
        id
    }
    /// Keeps back what a window asks for from now on.
    pub fn hold(&mut self, realm: u16) {
        self.holding = Some(realm);
    }
    /// Sends what was kept back.
    pub fn let_go(&mut self) {
        self.holding = None;
        for (id, request) in std::mem::take(&mut self.held) {
            self.net.start(id, request);
        }
    }
    /// The same as [`Wire::start`] for something that the page itself wants,
    /// whichever window is running.
    pub fn start_for_page(&mut self, request: Signed) -> u64 {
        let old = std::mem::replace(&mut self.realm, 0);
        let id = self.start(request);
        self.realm = old;
        id
    }
    /// Whether something is under way for a window.
    pub fn has(&self, realm: u16) -> bool {
        self.whose.values().any(|&r| r == realm)
    }
    /// The answer to what needs no network.
    fn at_hand(&self, request: &Request) -> Option<Result<(Head, Vec<u8>), String>> {
        if !cfg!(feature = "streams") && crate::film::is_part(&request.url) {
            return Some(Err("films are not played".into()));
        }
        match request.url.split_once(':')?.0 {
            "blob" => Some(self.blob(request)),
            "data" => {
                let read = Url::parse(&request.url, None).and_then(|u| data::read(&u));
                Some(
                    read.ok_or_else(|| "nothing can be made of it".into())
                        .map(|(mime, body)| {
                            let head = Head {
                                status: 200,
                                reason: "OK".into(),
                                url: request.url.clone(),
                                headers: vec![("Content-Type".into(), mime.write())],
                            };
                            (head, body)
                        }),
                )
            }
            _ => None,
        }
    }
    fn blob(&self, request: &Request) -> Result<(Head, Vec<u8>), String> {
        let url = request.url.split('#').next().unwrap_or("");
        let (data, kind) = self.blobs.get(url).ok_or("nothing is at this address")?;
        if request.method != "GET" {
            return Err("only GET works here".into());
        }
        let all = data.get();
        let (mut status, mut body, mut headers) = (200, all, Vec::new());
        let range = |h: &(String, String)| h.0.eq_ignore_ascii_case("range");
        if let Some((_, r)) = request.headers.iter().find(|h| range(h)) {
            let (from, to) = crate::blob::range(r, all.len()).ok_or("the range is wrong")?;
            body = &all[from..to];
            status = 206;
            let last = to.max(1) - 1;
            headers.push((
                "Content-Range".into(),
                format!("bytes {from}-{last}/{}", all.len()),
            ));
        }
        headers.push(("Content-Length".into(), body.len().to_string()));
        headers.push(("Content-Type".into(), kind.clone()));
        let head = Head {
            reason: if status == 200 {
                "OK"
            } else {
                "Partial Content"
            }
            .into(),
            url: request.url.clone(),
            status,
            headers,
        };
        Ok((head, body.to_vec()))
    }
    /// The answer to a request is for the page's own window, whoever asked.
    pub fn of_page(&mut self, id: u64) {
        self.whose.insert(id, 0);
    }
    /// The realm of the window that waits for an answer.
    pub fn whose(&self, id: u64) -> u16 {
        self.whose.get(&id).copied().unwrap_or(0)
    }
    /// Lets go of all that a window has asked for.
    pub fn cancel_all(&mut self, realm: u16) {
        let of = |x: &(&u64, &u16)| *x.1 == realm;
        let all: Vec<u64> = self.whose.iter().filter(of).map(|x| *x.0).collect();
        for id in all {
            self.cancel(id);
        }
    }
    pub fn cancel(&mut self, id: u64) {
        self.over(id);
        let before = self.held.len();
        self.held.retain(|h| h.0 != id);
        if self.held.len() == before {
            self.net.cancel(id);
        }
        self.early.retain(|x| x.0 != id);
    }
    pub fn poll(&mut self, wait: Duration) -> Option<(u64, Arrival)> {
        let mut wait = wait;
        loop {
            let next = self.early.pop_front().or_else(|| self.net.poll(wait));
            let (id, what) = next?;
            let Some(a) = self.ahead.iter_mut().find(|a| a.id == id) else {
                return Some((id, what));
            };
            match &what {
                Arrival::Data(d) => a.bytes += d.len(),
                Arrival::Done | Arrival::Failed(_) => a.is_over = true,
                _ => {}
            }
            let is_over = a.is_over;
            a.got.push(what);
            if is_over {
                self.begin_planned();
            }
            wait = Duration::ZERO;
        }
    }
    /// Nothing more comes for a request.
    pub fn over(&mut self, id: u64) {
        self.wanted.remove(&id);
        self.whose.remove(&id);
        self.trips.remove(&id);
    }
    pub fn busy(&self) -> bool {
        !self.early.is_empty() || self.net.busy()
    }
    pub fn can_wait(&self) -> bool {
        self.net.can_wait()
    }
    /// Makes a request and waits for all of the answer. Only for a synchronous
    /// `XMLHttpRequest`, and only where [`Wire::can_wait`] says so: a page in
    /// the reader gets its answers after the script is done.
    pub fn fetch_now(
        &mut self,
        request: Signed,
        limit: Duration,
    ) -> Result<(Head, Vec<u8>), String> {
        let request = request.into_request();
        if let Some(answer) = self.at_hand(&request) {
            return answer;
        }
        let end = Instant::now() + limit;
        let id = self.start_new(request);
        // Nobody else hears when this one is over.
        self.over(id);
        let mut head = Head::default();
        let mut body = Vec::new();
        loop {
            let now = Instant::now();
            if now >= end {
                self.cancel(id);
                return Err("timed out".into());
            }
            match self.net.poll(end - now) {
                Some((n, a)) if n == id => match a {
                    Arrival::Sent(_) | Arrival::Picture(..) => {}
                    Arrival::Head(h) => head = h,
                    Arrival::Data(d) => body.extend_from_slice(&d),
                    Arrival::Done => return Ok((head, body)),
                    Arrival::Failed(why) => return Err(why),
                },
                Some(other) => self.early.push_back(other),
                None => {}
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn of_many_kinds_the_last_one_counts() {
        let of = |all: &[&str]| {
            let line = |k: &&str| ("Content-Type".to_string(), k.to_string());
            let headers = all.iter().map(line).collect();
            Head {
                headers,
                ..Head::default()
            }
            .kind()
        };
        let read = of(&["application/json", "text/html; charset=utf-8"]);
        assert_eq!(read.as_deref(), Some("text/html;charset=utf-8"));
        assert_eq!(of(&["text/plain", ""]).as_deref(), Some("text/plain"));
        assert_eq!(of(&["a word"]).as_deref(), Some("a word"));
        assert_eq!(of(&[]), None);
    }

    #[test]
    fn a_request_that_is_sent_on_takes_along_only_what_the_next_site_may_have() {
        let url = |s: &str| Url::parse(s, None).unwrap();
        let (last, next) = (url("https://a.example/form"), url("https://b.example/done"));
        let all = [
            ("Content-Type", "text/plain"),
            ("Authorization", "Bearer x"),
            ("Referer", "https://a.example/form?secret"),
            ("Origin", "https://c.example"),
        ];
        let asks = |step| Request {
            method: "POST".into(),
            body: Arc::new(b"x".to_vec()),
            headers: all.map(|h| (h.0.into(), h.1.into())).to_vec(),
            step,
            ..Request::default()
        };
        let read = |r: &Request| {
            let all: Vec<_> = r
                .headers
                .iter()
                .map(|h| format!("{}={}", h.0, h.1))
                .collect();
            format!("{} {} {}", r.method, r.body.len(), all.join(" "))
        };
        let mut r = asks(Step::No);
        r.is_sent_on(302, &last, &next);
        assert_eq!(read(&r), "GET 0 Referer=https://a.example/ Origin=null");
        let mut r = asks(Step::Page);
        r.is_sent_on(303, &last, &next);
        assert_eq!(read(&r), "GET 0 Referer=https://a.example/");
        // The same thing asked again, on the same site: all of it goes along.
        let (mut r, was) = (asks(Step::No), asks(Step::No));
        r.is_sent_on(307, &last, &url("https://a.example/else"));
        assert_eq!(read(&r), read(&was));
    }
}
