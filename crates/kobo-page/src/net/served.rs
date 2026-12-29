//! Requests that a service worker is asked for before the network is.
//!
//! They stay here until the worker has said something. Then its answer goes to
//! the page like any other, under the number that the request has, or the
//! request goes out after all. What a worker has made carries a mark that no
//! server can set, as other rules go for it: nobody asks whether another site
//! lets the page read it, for the worker could only have it if so.

use super::{Arrival, Head, Request, Wire};
use crate::cloning::bytes::{In, Out};
use crate::cookies::Owner;
use crate::fetch::load::{Answer, Behind, Kind};
use crate::fetch::request::Cause;
use crate::offline::shelf::{read_answer, write_answer, Asked};
use crate::url::Url;
use kobo_js::RealmId;
use std::collections::{HashMap, HashSet, VecDeque};

/// Who is asked, and for whom.
#[derive(Clone, Debug)]
pub struct By {
    /// The number of the worker.
    pub version: u32,
    /// The window or worker that wants it.
    pub realm: RealmId,
    /// It is the page of a window or the script of a worker, which will be
    /// somebody else than whoever asks.
    pub is_other: bool,
    /// More than the request itself tells, when a script has made it.
    pub about: Option<Box<Asked>>,
    /// The place in a page that is meant, which is not sent anywhere else.
    pub hash: String,
    pub cause: Cause,
    /// How many answers have sent it on already.
    pub hops: u8,
}
pub struct Caught {
    pub request: Request,
    pub by: By,
}
/// The page of a frame on its way. Each address that it is sent on to may have
/// a worker of its own, so this one is not left to follow by itself.
pub struct Way {
    request: Request,
    /// The window that the frame stands in, if it does in one.
    pub around: Option<RealmId>,
    /// The window that sends it there.
    pub from: RealmId,
    pub hash: String,
    pub cause: Cause,
    hops: u8,
    /// The answer that sends it on, until its end has come.
    said: Option<Head>,
}
impl Way {
    pub fn new(request: &Request, ends: (Option<RealmId>, RealmId), cause: Cause) -> Way {
        Way {
            request: Request {
                follow: false,
                ..request.clone()
            },
            around: ends.0,
            from: ends.1,
            hash: String::new(),
            cause,
            hops: 0,
            said: None,
        }
    }
    pub fn referrer(&self) -> Option<&str> {
        self.request.referrer().filter(|_| self.hops > 0)
    }
    pub fn url(&self) -> &str {
        &self.request.url
    }
    pub fn begin(&self) -> Request {
        self.request.clone()
    }
}
/// What goes on elsewhere that may have another worker there.
pub enum Next<'a> {
    Page(&'a Way),
    /// The script of a worker, who was asked for it, and where it is now.
    Worker(By, &'a str),
}
/// Nobody goes on for ever.
const MOST_HOPS: u8 = 20;
/// Whether an answer sends whoever gets it elsewhere.
pub fn leads_on(status: u16, headers: &[(String, String)]) -> bool {
    let is_to = |h: &(String, String)| h.0.eq_ignore_ascii_case("location");
    matches!(status, 301 | 302 | 303 | 307 | 308) && headers.iter().any(is_to)
}
#[derive(Default)]
pub(super) struct Served {
    caught: HashMap<u64, Caught>,
    ways: HashMap<u64, Way>,
    /// Those that no worker has been told of yet.
    new: VecDeque<u64>,
    /// The same for a window whose requests do not go out yet.
    held: Vec<u64>,
    /// What workers answer, until the last of it is there.
    fed: HashSet<u64>,
    /// Those of them whose rest nobody wants.
    gone: Vec<u64>,
    /// No worker runs any more.
    is_over: bool,
}

/// What the name of a header begins with that no server can send.
const OURS: char = '\0';
const MADE: &str = "\0made";
const WHOLE: &str = "\0whole";
/// What a worker has said to a request.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Made {
    /// Nothing: whoever asks has to see to it by itself.
    Declined,
    /// The page may look into the answer.
    Open,
    /// It may not.
    Hidden,
}
const WORDS: &[(&str, Made)] = &[
    ("declined", Made::Declined),
    ("open", Made::Open),
    ("hidden", Made::Hidden),
];
impl Head {
    pub fn made(&self) -> Option<Made> {
        let word = self.headers.iter().find(|h| h.0 == MADE)?;
        WORDS.iter().find(|w| w.0 == word.1).map(|w| w.1)
    }
    fn of_worker(made: Made, url: &str) -> Head {
        let word = WORDS.iter().find(|w| w.1 == made).map_or("", |w| w.0);
        Head {
            url: url.into(),
            headers: vec![(MADE.into(), word.into())],
            ..Head::default()
        }
    }
    /// The whole answer of a worker, for whoever goes by the rules itself.
    pub fn whole(&self) -> Option<Answer> {
        let text = &self.headers.iter().find(|h| h.0 == WHOLE)?.1;
        let bytes: Vec<u8> = text.chars().map(|c| c as u8).collect();
        read_answer(&mut In(&bytes))
    }
}
/// Takes from an answer what only a worker's can have.
pub(super) fn clean(what: &mut Arrival) {
    if let Arrival::Head(h) = what {
        h.headers.retain(|h| !h.0.starts_with(OURS));
    }
}

impl Wire {
    /// Keeps a request for its worker. Gives it back if there is none any more.
    pub(super) fn catch(&mut self, id: u64, request: Request, by: By) -> Option<Request> {
        let s = &mut self.served;
        if s.is_over {
            if !request.is_own_affair {
                return Some(request);
            }
            self.decline(id, &request.url);
            return None;
        }
        s.caught.insert(id, Caught { request, by });
        match self.holding == Some(self.realm) {
            true => s.held.push(id),
            false => s.new.push_back(id),
        }
        None
    }
    pub(super) fn let_go_caught(&mut self) {
        let held = std::mem::take(&mut self.served.held);
        self.served.new.extend(held);
    }
    /// Forgets a request that is not the network's. False if it is.
    pub(super) fn forget_served(&mut self, id: u64) -> bool {
        let s = &mut self.served;
        s.new.retain(|&n| n != id);
        s.held.retain(|&n| n != id);
        s.ways.remove(&id);
        let was_fed = s.fed.remove(&id);
        if was_fed {
            s.gone.push(id);
        }
        s.caught.remove(&id).is_some() | was_fed
    }
    /// Whether there is anything that [`Wire::newly_caught`] would give.
    pub fn has_caught(&self) -> bool {
        !self.served.new.is_empty() || !self.served.gone.is_empty()
    }
    /// Whether anything is to come from a worker.
    pub fn is_served(&self) -> bool {
        !self.served.fed.is_empty() || !self.served.caught.is_empty()
    }
    /// The requests that workers are to be told of now, and those answers of
    /// theirs that are not wanted any more.
    pub fn newly_caught(&mut self) -> (Vec<u64>, Vec<u64>) {
        let s = &mut self.served;
        (s.new.drain(..).collect(), std::mem::take(&mut s.gone))
    }
    /// Whether anybody still waits for a request at all.
    pub fn is_known(&self, id: u64) -> bool {
        self.whose.contains_key(&id)
    }
    pub fn caught(&self, id: u64) -> Option<&Caught> {
        self.served.caught.get(&id)
    }
    /// Whether somebody still waits for more of a worker's answer.
    pub fn is_fed(&self, id: u64) -> bool {
        self.served.fed.contains(&id)
    }
    fn decline(&mut self, id: u64, url: &str) {
        self.served.fed.insert(id);
        let head = Head::of_worker(Made::Declined, url);
        self.early.push_back((id, Arrival::Head(head)));
    }
    /// The worker has nothing to say to a request.
    pub fn pass_on(&mut self, id: u64) {
        let Some(c) = self.served.caught.remove(&id) else {
            return;
        };
        if c.request.is_own_affair {
            self.decline(id, &c.request.url);
        } else {
            self.net.start(id, c.request);
        }
    }
    /// Asks no worker for anything any more.
    pub fn pass_all(&mut self) {
        let mut all: Vec<u64> = self.served.caught.keys().copied().collect();
        all.sort_unstable();
        self.served.new.clear();
        self.served.held.clear();
        self.served.is_over = true;
        for id in all {
            self.pass_on(id);
        }
        for id in std::mem::take(&mut self.served.fed) {
            let is_declined = |x: &(u64, Arrival)| {
                x.0 == id && matches!(&x.1, Arrival::Head(h) if h.made() == Some(Made::Declined))
            };
            if self.early.iter().any(is_declined) {
                self.served.fed.insert(id);
            } else {
                self.early.push_back((id, Arrival::Failed(LOST.into())));
            }
        }
    }
    pub fn refuse(&mut self, id: u64, why: &str) {
        if self.served.caught.remove(&id).is_some() | self.served.fed.remove(&id) {
            self.early.push_back((id, Arrival::Failed(why.into())));
        }
    }
    /// The beginning of what a worker answers, whose body follows by
    /// [`Wire::feed`]. It was looked at already whether it may be this one.
    pub fn answer(&mut self, id: u64, answer: &Answer) {
        let Some(c) = self.served.caught.remove(&id) else {
            return;
        };
        self.served.fed.insert(id);
        let made = match answer.is_hidden() {
            true => Made::Hidden,
            false => Made::Open,
        };
        let shown = Behind {
            urls: answer.urls.clone(),
            status: answer.status,
            reason: answer.reason.clone(),
            headers: answer.headers.clone(),
            some: true,
        };
        let real = answer.behind.as_deref().unwrap_or(&shown);
        // A page is at the address that it was asked for, whatever a worker
        // has looked up for that. Otherwise it could pass for another site's.
        let came = real
            .urls
            .last()
            .filter(|_| c.request.step == super::Step::No);
        let mut head = Head::of_worker(made, came.unwrap_or(&c.request.url));
        head.status = real.status;
        head.reason.clone_from(&real.reason);
        head.headers.extend(real.headers.iter().cloned());
        if c.request.is_own_affair {
            let mut o = Out::default();
            write_answer(&mut o, answer);
            let text = o.0.iter().map(|&b| char::from(b)).collect();
            head.headers.push((WHOLE.into(), text));
        }
        self.early.push_back((id, Arrival::Head(head)));
    }
    /// The next part of an answer, or its end.
    pub fn feed(&mut self, id: u64, what: Arrival) {
        if self.is_fed(id) {
            self.early.push_back((id, what));
        }
    }
    /// Goes on where an answer sends a request to. A page may find another
    /// worker there, which `next` tells.
    pub fn lead_on(&mut self, id: u64, head: &Head, next: impl FnOnce(Next) -> Option<By>) {
        let s = &mut self.served;
        let (mut request, by) = match (s.caught.remove(&id), s.ways.get(&id)) {
            (_, Some(way)) => (way.begin(), None),
            (Some(c), None) => (c.request, Some(c.by)),
            (None, None) => return,
        };
        let hops = s.ways.get(&id).map(|w| w.hops);
        let hops = hops.or(by.as_ref().map(|by| by.hops)).unwrap_or(0) + 1;
        let last = Url::parse(&head.url, None);
        let to = crate::fetch::headers::get(&head.headers, "location");
        let to = last.as_ref().zip(to).and_then(|(last, to)| {
            Url::parse(&to, Some(last)).filter(|u| u.scheme.starts_with("http"))
        });
        let (Some(last), Some(to), true) = (last, to, hops <= MOST_HOPS) else {
            let why = "the address leads nowhere";
            self.early.push_back((id, Arrival::Failed(why.into())));
            return;
        };
        let to = request.led_to(to);
        if let Some(head) = request.is_stopped_at(&to) {
            self.early.push_back((id, Arrival::Head(head)));
            self.early.push_back((id, Arrival::Done));
            return;
        }
        request.is_sent_on(head, &last, &to);
        request.sent_on |= Owner::of(&last) != Owner::of(&to);
        request.url = to.without_fragment();
        self.asked.insert(id, request.without_load());
        let by = match self.served.ways.get_mut(&id) {
            Some(way) => {
                if let Some(hash) = &to.fragment {
                    way.hash = format!("#{hash}");
                }
                way.request = request.clone();
                way.hops = hops;
                next(Next::Page(way))
            }
            None => by.and_then(|by| {
                let by = match by.is_other {
                    true => next(Next::Worker(by, &request.url))?,
                    false => by,
                };
                Some(By { hops, ..by })
            }),
        };
        let request = match by {
            Some(by) => self.catch(id, request, by),
            None => Some(request),
        };
        if let Some(request) = request {
            self.net.start(id, request);
        }
    }
    pub fn way(&self, id: u64) -> Option<&Way> {
        self.served.ways.get(&id)
    }
    /// Remembers how the page of a frame goes on.
    pub(super) fn sets_out(&mut self, id: u64, way: Way) {
        self.served.ways.insert(id, way);
    }
    /// The address in an answer, with the place in the page that one on the way
    /// has named.
    pub(super) fn with_place(&self, id: u64, mut what: Arrival) -> Arrival {
        if let (Arrival::Head(h), Some(way)) = (&mut what, self.way(id)) {
            if way.hops > 0 && !h.url.contains('#') {
                h.url.push_str(&way.hash);
            }
        }
        what
    }
    /// Takes an answer of a server that only sends a page of a frame on. True
    /// when nobody else has to see it, and an address when the page is to go
    /// there now.
    pub fn turns(&mut self, id: u64, what: &Arrival) -> (bool, Option<Head>) {
        let Some(way) = self.served.ways.get_mut(&id) else {
            return (false, None);
        };
        match what {
            Arrival::Head(h) if h.made().is_none() && leads_on(h.status, &h.headers) => {
                way.said = Some(h.clone());
                (true, None)
            }
            Arrival::Done | Arrival::Failed(_) => {
                let said = way.said.take();
                (said.is_some(), said)
            }
            _ => (way.said.is_some(), None),
        }
    }
}
const LOST: &str = "the site's worker was ended";

/// Why a worker's answer cannot be the one to a request, if there is a reason.
/// Each of these would let a page have what it could not get by itself.
pub fn mismatch(asked: &Asked, answer: &Answer) -> Option<&'static str> {
    use crate::fetch::load::Redirect;
    use crate::net::Mode;
    let real = answer.behind.as_deref();
    let count = real.map_or(answer.urls.len(), |b| b.urls.len());
    let has_range = crate::fetch::headers::has(&asked.headers, "range");
    match answer.kind {
        Kind::Error => Some("the worker answered with an error"),
        Kind::Cors if asked.mode == Mode::SameOrigin => {
            Some("another site's answer cannot stand for one of its own")
        }
        Kind::Opaque if asked.mode != Mode::NoCors => {
            Some("whoever asks has to see the answer, which is hidden")
        }
        Kind::OpaqueRedirect if asked.redirect != Redirect::Manual => {
            Some("whoever asks does not go on by itself")
        }
        // A part in the place of the whole would tell how long it is, and
        // parts of several things could be put together.
        Kind::Opaque if real.is_some_and(|b| b.status == 206) && !has_range => {
            Some("a hidden part cannot stand for the whole")
        }
        _ if asked.redirect != Redirect::Follow && count > 1 => {
            Some("whoever asks wants to know that it was sent on")
        }
        _ => None,
    }
}
