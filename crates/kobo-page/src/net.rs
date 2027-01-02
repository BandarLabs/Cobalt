//! How a page gets at the network: through whoever runs it.
//!
//! The process that runs scripts has no network of its own. It asks for a
//! request to be made and is told, bit by bit, what comes back.

mod passed;
#[cfg(feature = "offline")]
mod served;
pub use passed::{Hop, Passed, Road};
#[cfg(feature = "offline")]
pub use served::{leads_on, mismatch, By, Caught, Made, Next, Way};

use crate::asker::Signed;
pub use crate::cookies::Step;
use crate::cookies::{Owner, Why};
use crate::embedding::{Embeds, Withheld};
use crate::fetch::data;
use crate::fetch::load::is_trustworthy;
use crate::url::Url;
use std::collections::{HashMap, HashSet, VecDeque};
use std::fmt;
use std::sync::atomic::{AtomicBool, Ordering};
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
    /// The address that is told as the one that asks, as far as the policy lets
    /// it. A sheet names files too, and then it is that one's.
    pub told: String,
    /// What it is going to be, in the words that servers are told it in. Empty
    /// for what a script fetches.
    pub dest: &'static str,
    pub mode: Mode,
    /// Another site is asked with the cookies that it knows the reader by.
    pub includes: bool,
    /// Somebody has made the page go there, by a finger or a key.
    pub by_reader: bool,
    /// How near those who have a hand in it are to where it goes.
    pub site: Site,
    /// Whoever asks says by itself who that is, and looks at the answer itself:
    /// `fetch` and all that is built on it.
    pub is_own_affair: bool,
    /// One of several files that an element may choose from.
    pub is_choice: bool,
    /// Which of several pages asks is not known.
    pub is_for_somebody: bool,
    /// Nothing that comes over an open line is of any use to the page.
    pub is_safe: bool,
    /// It goes to the safe address of the same name where one leads to an open
    /// line.
    pub is_made_safe: bool,
    /// It has to fail, because it goes over an open line.
    pub is_refused: bool,
    /// What the page takes in from other sites.
    pub embeds: crate::embedding::Embeds,
    /// What it would take in by rules that only tell.
    pub tells: crate::embedding::Embeds,
    /// The address that the page has asked for, where this is a later one on
    /// the way from there. Empty for the first.
    pub first: String,
    /// Under which name whoever asks keeps things, for the address of a blob.
    /// `None` when that is nothing to go by.
    pub place: Option<String>,
    /// Where servers may send it on to, by the page's own rules.
    pub ways: crate::csp::Ways,
    /// Whether the last server that sent it on named an open line, which gave
    /// way to a safe one. What is on its way and what waits for it share it.
    pub led_open: Option<Arc<AtomicBool>>,
    /// Whether it has ever been with another site, for whoever wants to know
    /// that of a file that came from its own in the end.
    pub strayed: Option<Arc<AtomicBool>>,
}
/// Whose rules something is fetched by.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum Mode {
    /// Another page in a window.
    Navigate,
    /// Of the page's own site or not at all.
    SameOrigin,
    /// From anywhere, but the page is not told what is in it.
    #[default]
    NoCors,
    /// From another site if that one allows it.
    Cors,
}
impl Mode {
    fn word(self) -> &'static str {
        match self {
            Mode::Navigate => "navigate",
            Mode::SameOrigin => "same-origin",
            Mode::NoCors => "no-cors",
            Mode::Cors => "cors",
        }
    }
}
/// How near whoever asks is to whom it asks. On a way over several addresses the
/// farthest counts.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug, Default)]
pub enum Site {
    /// No page has asked for it.
    Nobody,
    #[default]
    Own,
    Near,
    Foreign,
}
impl Site {
    /// Between an origin, which is empty for one like no other, and an address.
    pub fn between(from: &str, to: &Url) -> Site {
        let owner = Owner::of(to);
        if !from.is_empty() && from == to.origin() {
            Site::Own
        } else if owner.is_some() && Owner::at(from) == owner {
            Site::Near
        } else {
            Site::Foreign
        }
    }
    fn word(self) -> &'static str {
        match self {
            Site::Nobody => "none",
            Site::Own => "same-origin",
            Site::Near => "same-site",
            Site::Foreign => "cross-site",
        }
    }
}
/// What begins the names of the headers that say for what a request is.
const SAID: &str = "Sec-Fetch-";
/// An address without what is only for the page itself.
fn bare(url: &str) -> &str {
    url.split('#').next().unwrap_or(url)
}
/// How a request went, for `performance`.
#[derive(Clone, Debug)]
pub struct Trip {
    pub id: u64,
    /// It is for a page of its own, in a frame or a window.
    pub is_page: bool,
    pub realm: u16,
    pub url: String,
    pub initiator: &'static str,
    pub start: Instant,
    /// When the last of several addresses was asked, if one led to another.
    pub turned: Option<Instant>,
    pub head: Option<Instant>,
    pub status: u16,
    /// Bytes of the body as they came to the page.
    pub size: usize,
    pub kind: Option<String>,
    /// How it was packed, and what the server said of its work.
    pub packing: Option<String>,
    pub server: Option<String>,
    pub road: Road,
    /// Where it was led to so far.
    there: Option<String>,
    /// The page may know all of this: it asked its own site, or that other one
    /// has nothing against it.
    pub open: bool,
    /// The page may read the answer, and so what the server said of it.
    pub readable: bool,
    /// It came over a line that nobody else can read.
    pub is_safe: bool,
    /// Nothing is painted before it is there.
    pub blocks: bool,
    from: String,
    follow: bool,
}
impl Trip {
    /// That of a page that the program has fetched by itself.
    pub fn of_page(realm: u16, url: &str, start: Instant) -> Trip {
        let from = crate::url::origin(url);
        Trip {
            id: 0,
            is_page: true,
            realm,
            url: url.into(),
            initiator: "navigation",
            start,
            turned: None,
            head: None,
            status: 0,
            size: 0,
            kind: None,
            packing: None,
            server: None,
            road: Road::default(),
            there: None,
            open: true,
            readable: true,
            is_safe: url.starts_with("https:"),
            blocks: false,
            from,
            follow: true,
        }
    }
    /// Who asked for it.
    pub fn from(&self) -> &str {
        &self.from
    }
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
        let mut request = Request {
            from: crate::url::origin(url),
            step: Step::Page,
            rank: Rank::First,
            dest: "document",
            mode: Mode::Navigate,
            by_reader: true,
            site: Site::Nobody,
            ..Request::get(url)
        };
        request.introduce();
        request
    }
    pub fn picture(url: &str) -> Request {
        Request {
            picture: true,
            rank: Rank::Picture,
            initiator: "img",
            dest: "image",
            ..Request::get(url)
        }
    }
    /// Where a server's answer leads it, given the address that it names. What
    /// is made safe on its first way is so on the next ones, and the place in a
    /// page that was meant is still meant if the server names no other.
    pub fn led_to(&self, mut next: Url) -> Url {
        if let (None, Some((_, hash))) = (&next.fragment, self.url.split_once('#')) {
            next.fragment = Some(hash.into());
        }
        if !self.is_made_safe {
            return next;
        }
        let safe = crate::safe::made_safe(next.clone());
        if let Some(led_open) = &self.led_open {
            led_open.store(safe.scheme != next.scheme, Ordering::Relaxed);
        }
        safe
    }
    /// Has it remember whether a server names an open line on the way.
    pub fn watch_the_way(&mut self) {
        self.led_open = Some(Arc::default());
    }
    /// What the page is given in place of an answer when a server leads it to
    /// where the page's own rules do not let it go. Whoever is there is not
    /// asked, for the asking alone could tell them something. `None` when it
    /// may go on.
    pub fn is_stopped_at(&self, next: &Url) -> Option<Head> {
        // What has to come from the page's own site does not go anywhere else,
        // also when it would come back from there.
        let leaves = self.mode == Mode::SameOrigin
            && !self.is_own_affair
            && !self.from.is_empty()
            && matches!(&*next.scheme, "http" | "https")
            && next.origin() != self.from;
        (leaves || !self.ways.lead_to(next)).then(|| Head {
            status: 200,
            url: next.href(),
            ..Head::default()
        })
    }
    /// Makes it the one that goes to where a server has sent it on with this
    /// answer. The address itself is left as the page wrote it.
    pub fn is_sent_on(&mut self, answer: &Head, last: &Url, next: &Url) {
        let status = answer.status;
        // The one that sends it on may say how much the next is told of where
        // it comes from.
        if let Some(policy) = crate::fetch::policy::of_answer(&answer.headers) {
            self.policy = policy;
        }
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
        if let Some(strayed) = &self.strayed {
            if last.origin() != self.from || next.origin() != self.from {
                strayed.store(true, Ordering::Relaxed);
            }
        }
        if is_other {
            // It was meant for the site before.
            { &mut self.headers }.retain(|h| !h.0.eq_ignore_ascii_case("authorization"));
        }
        for (name, value) in &mut self.headers {
            // One that another site has sent on does not count as asked for by
            // the first.
            if name.eq_ignore_ascii_case("origin") && is_other && *value != last.origin() {
                *value = "null".into();
            }
        }
        if let Some(from) = self.referrer().map(str::to_string) {
            self.told = from;
            self.say_from(next);
        }
        if is_other && self.mode == Mode::Cors {
            // One that its own site sends elsewhere is still known to be from
            // there. Whom another site has sent on, nobody can tell.
            let is_known = last.origin() == self.from;
            let from = if is_known { self.from_text() } else { "null" }.to_string();
            self.say_origin(next, &from);
        }
        self.say_what_for(next);
    }
    /// Says which page it is for, as far as its policy lets it.
    pub fn say_from(&mut self, to: &Url) {
        self.headers
            .retain(|h| !h.0.eq_ignore_ascii_case("referer"));
        if let Some(from) = crate::fetch::policy::referrer(self.policy, &self.told, to) {
            // Whoever comes later on the way hears no more than those before.
            self.told.clone_from(&from);
            self.headers.push(("Referer".into(), from));
        } else if !self.told.is_empty() {
            self.policy = "no-referrer";
        }
    }
    pub fn referrer(&self) -> Option<&str> {
        let said = self
            .headers
            .iter()
            .find(|h| h.0.eq_ignore_ascii_case("referer"));
        said.map(|h| &*h.1)
    }
    /// Says who asks and what for, before it goes out.
    pub fn introduce(&mut self) {
        let Some(url) = Url::parse(&self.url, None) else {
            return;
        };
        if self.mode == Mode::Cors {
            let from = self.from_text().to_string();
            self.say_origin(&url, &from);
        } else if !self.is_own_affair && !matches!(&*self.method, "GET" | "HEAD") {
            // Servers know by it a form that another site has made up.
            let own = (&*self.from, self.from.starts_with("https:"));
            let hides = crate::fetch::policy::hides_origin(self.policy, own, &url);
            let from = if hides { "null" } else { self.from_text() }.to_string();
            self.name_origin(from);
        }
        self.say_what_for(&url);
    }
    /// Another site is told who wants to read what it has.
    fn say_origin(&mut self, to: &Url, from: &str) {
        if self.is_own_affair || to.origin() == self.from {
            return;
        }
        self.credentials &= self.includes;
        self.name_origin(from.into());
    }
    fn name_origin(&mut self, from: String) {
        let is_said = |h: &(String, String)| h.0.eq_ignore_ascii_case("origin");
        if !self.headers.iter().any(is_said) {
            self.headers.push(("Origin".into(), from));
        }
    }
    /// Tells a server for what in a page the request is, so that it can turn
    /// down what no page of its own would want that way. Nobody on an open line
    /// needs to know.
    fn say_what_for(&mut self, to: &Url) {
        self.headers.retain(|h| !h.0.starts_with(SAID));
        if self.site != Site::Nobody {
            self.site = self.site.max(Site::between(&self.from, to));
        }
        if !matches!(&*to.scheme, "http" | "https") || !is_trustworthy(to) {
            return;
        }
        let mut say = |name: &str, what: &str| {
            let name = format!("{SAID}{name}");
            self.headers.push((name, what.into()));
        };
        say(
            "Dest",
            if self.dest.is_empty() {
                "empty"
            } else {
                self.dest
            },
        );
        say("Mode", self.mode.word());
        say("Site", self.site.word());
        if self.by_reader && self.mode == Mode::Navigate {
            say("User", "?1");
        }
    }
    /// Why the page must not have an answer, if there is a reason. A host that
    /// keeps an answer to itself may ask this too.
    pub fn refuses(&self, head: &Head) -> Option<&'static str> {
        // Somebody may have tried to say two things with one line. The marks of
        // what a worker has made are not a server's: those are gone by now.
        let is_broken = |h: &(String, String)| !h.0.starts_with('\0') && h.1.contains('\0');
        if head.headers.iter().any(is_broken) {
            return Some("the answer's headers are broken");
        }
        let came = if head.url.is_empty() {
            &self.url
        } else {
            &head.url
        };
        let came = Url::parse(came, None).filter(|u| matches!(&*u.scheme, "http" | "https"))?;
        if self.is_safe && !is_trustworthy(&came) {
            return Some("a safe page takes nothing that comes over an open line");
        }
        // It was looked at when the worker gave it whether it may be the answer.
        #[cfg(feature = "offline")]
        if matches!(head.made(), Some(Made::Open | Made::Declined)) {
            return None;
        }
        match self.mode {
            Mode::NoCors
                if !self.is_for_somebody
                    && !head.lends_to(&self.from, &came, self.wants_leave()) =>
            {
                Some("the other site does not lend it to other pages")
            }
            Mode::Cors if !self.is_own_affair && !self.may_read(head, &came) => {
                Some("the other site does not let this page read it")
            }
            _ => None,
        }
    }
    /// Whether an answer is kept from the page only because the other site does
    /// not say that it lends it, and whether it would be by the rules that only
    /// tell.
    fn withholds(&self, head: &Head) -> (bool, bool) {
        let (holds, tells) = (self.wants_leave(), self.tells == Embeds::Lent);
        if self.mode != Mode::NoCors || self.is_for_somebody || !(holds || tells) {
            return (false, false);
        }
        #[cfg(feature = "offline")]
        if matches!(head.made(), Some(Made::Open | Made::Declined)) {
            return (false, false);
        }
        let url = match head.url.is_empty() {
            true => &self.url,
            false => &head.url,
        };
        let came = Url::parse(url, None).filter(|u| matches!(&*u.scheme, "http" | "https"));
        let is_silent = came.is_some_and(|u| {
            head.lends_to(&self.from, &u, false) && !head.lends_to(&self.from, &u, true)
        });
        (is_silent && holds, is_silent && tells)
    }
    /// Whether another site has to say that it lends what the page takes in, so
    /// that its silence does not do.
    fn wants_leave(&self) -> bool {
        match self.embeds {
            Embeds::Anything => false,
            Embeds::Lent => true,
            Embeds::Nameless => self.credentials,
        }
    }
    /// Whether another site lets this page read what it sent.
    fn may_read(&self, head: &Head, came: &Url) -> bool {
        let origin = came.origin();
        if origin == self.from {
            return true;
        }
        // A name that stands in an address is not one the reader has given.
        if !came.username.is_empty() || !came.password.is_empty() {
            return false;
        }
        let of = |name| head.header(name).map(str::trim);
        let allowed = of("access-control-allow-origin");
        if self.includes {
            let agrees = of("access-control-allow-credentials") == Some("true");
            return agrees && allowed == Some(self.from_text());
        }
        let first = crate::url::origin(&self.url);
        // One that another site has sent on to a third is not known to be from
        // here any more.
        let is_lost = first != self.from && first != origin;
        allowed == Some("*")
            || allowed == Some(self.from_text())
            || is_lost && allowed == Some("null")
    }
    /// The origin that asks as others are told it.
    fn from_text(&self) -> &str {
        match &*self.from {
            "" => "null",
            from => from,
        }
    }
    /// Asks as `crossorigin` says, whose value this is: so that the page may
    /// see what is in it, and so that another site hears no more of the reader
    /// than it is to.
    pub fn across(&mut self, how: &str) {
        self.mode = Mode::Cors;
        self.includes = how.trim().eq_ignore_ascii_case("use-credentials");
    }
    /// What is left of it to go by once it is on its way.
    fn without_load(&self) -> Request {
        Request {
            headers: Vec::new(),
            body: Arc::default(),
            ..self.clone()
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
    /// The same for what is fetched because a page says so. Whatever it says
    /// wrongly is fetched twice, as its rules may be others.
    fn asks_the_very_same(&self, other: &Request) -> bool {
        let how = |r: &Request| (r.dest, r.mode, r.includes);
        how(self) == how(other) && self.asks_the_same(other)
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
    /// Whether it is another site's than this one, so that nobody there is to
    /// look into it.
    pub fn is_foreign_to(&self, own: &str) -> bool {
        #[cfg(feature = "offline")]
        if let Some(made) = self.made() {
            return made == Made::Hidden;
        }
        !self.url.starts_with("data:") && crate::url::origin(&self.url) != own
    }
    /// Whether a site lets a page that must not look into it have it at all. It
    /// can keep what it has to its own pages, or to those of its neighbours.
    /// `wants_leave` when it is not enough that it says nothing.
    pub fn lends_to(&self, from: &str, came: &Url, wants_leave: bool) -> bool {
        let says = self.header("cross-origin-resource-policy");
        match (says.map(str::trim), Site::between(from, came)) {
            (Some("same-origin"), at) => at == Site::Own,
            // A safe site does not count those as neighbours that are not.
            (Some("same-site"), at) => at != Site::Foreign,
            (Some("cross-origin"), _) => true,
            (_, at) => !wants_leave || at == Site::Own,
        }
    }
    /// What the body is said to be. A server that says so more than once means
    /// the last of it.
    pub fn kind(&self) -> Option<String> {
        let of = |h: &&(String, String)| h.0.eq_ignore_ascii_case("content-type");
        let all: Vec<&str> = self.headers.iter().filter(of).map(|h| &*h.1).collect();
        if let [one] = all[..] {
            if !one.contains(',') {
                return Some(one.into());
            }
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
    /// What has happened to requests on their way since this was asked last, for
    /// those who can tell. It is asked after each [`Net::poll`], so that it is
    /// known by the time that the answer is.
    fn passed(&mut self) -> Vec<(u64, Passed)> {
        Vec::new()
    }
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
    /// The page itself has asked to have it early, in this window. Then it is
    /// told when it is there, and nobody else takes it for the page.
    asked_in: Option<u16>,
    /// When it was begun, as whoever comes for it did not wait for it.
    began: Instant,
}
/// What the page has asked to have early is there, or will not come.
pub struct Early {
    pub id: u64,
    /// The window that asked.
    pub realm: u16,
    pub is_good: bool,
    /// How it went, if nobody else is told of that.
    pub trip: Option<Trip>,
}
/// So many requests that nobody has come for yet are under way at once. It is
/// a few more than any program makes at a time, so that what matters less never
/// takes their turn.
const OPEN: usize = 8;
/// No more of them are begun while this much lies here for them, as whoever
/// fetches it may keep it as well.
const KEPT: usize = 1 << 20;
/// So many addresses are known to stand for open ones. They are asked about as
/// soon as something has come from there.
const NAMED: usize = 64;
/// So much of what the page asked to have early is kept until it is used. What
/// has lain here longest goes first, and has to be fetched again.
const KEPT_FOR_PAGE: usize = 8 << 20;
/// The same by number, as each request is compared with all of them.
const MOST_FOR_PAGE: usize = 128;
/// The connection as the page holds it: numbers its requests, and lets one
/// wait for its answer without losing what arrives for others meanwhile.
pub struct Wire {
    net: Box<dyn Net>,
    early: VecDeque<(u64, Arrival)>,
    ahead: Vec<Ahead>,
    /// What is asked for ahead when there is room for it.
    planned: VecDeque<Request>,
    /// The requests that the page wants to hear of by [`Early`], with the
    /// window that asked, and whether they went where the page lets them.
    told: HashMap<u64, (u16, bool)>,
    /// What it is yet to hear.
    news: Vec<Early>,
    last: u64,
    /// The running window's realm, and those of the windows that asked for
    /// what is on its way.
    pub realm: u16,
    whose: HashMap<u64, u16>,
    trips: HashMap<u64, Trip>,
    /// How far the clock of the page is ahead of the real one; see
    /// [`crate::task::Tasks::skip_to`].
    pub skipped: std::rc::Rc<std::cell::Cell<Duration>>,
    /// The way of those that no trip is kept of yet.
    ways: HashMap<u64, Vec<Passed>>,
    /// What was asked, without its body and headers, for as long as nothing has
    /// come of it.
    asked: HashMap<u64, Request>,
    /// Addresses that something came from in place of the open ones that a
    /// server had named, the latest last.
    named_open: VecDeque<String>,
    /// What windows have not been given, until they are told.
    withheld: Vec<Withheld>,
    /// Those whose answers may change what the page says: scripts, sheets and
    /// what scripts fetch.
    wanted: HashSet<u64>,
    /// What this window asks for does not go out yet.
    holding: Option<u16>,
    held: Vec<(u64, Request)>,
    /// What `blob:` addresses stand for. They work for anything the page
    /// fetches, because the answer is given here.
    pub blobs: HashMap<String, crate::blob::Given>,
    /// What service workers are asked for.
    #[cfg(feature = "offline")]
    served: served::Served,
}
impl Wire {
    pub fn new(net: Box<dyn Net>) -> Wire {
        Wire {
            net,
            early: VecDeque::new(),
            ahead: Vec::new(),
            planned: VecDeque::new(),
            told: HashMap::new(),
            news: Vec::new(),
            last: 0,
            realm: 0,
            whose: HashMap::new(),
            trips: HashMap::new(),
            skipped: Default::default(),
            ways: HashMap::new(),
            asked: HashMap::new(),
            named_open: VecDeque::new(),
            withheld: Vec::new(),
            wanted: HashSet::new(),
            holding: None,
            held: Vec::new(),
            blobs: HashMap::new(),
            #[cfg(feature = "offline")]
            served: served::Served::default(),
        }
    }
    fn now(&self) -> Instant {
        kobo_js::clock::now() + self.skipped.get()
    }
    /// Asks for something the page is about to ask for in the same words. What
    /// comes is kept until it does.
    pub fn start_ahead(&mut self, request: Signed) {
        // A worker hears of what the page itself asks for.
        #[cfg(feature = "offline")]
        let request = match request.into_parts() {
            (request, None, _) => request,
            _ => return,
        };
        #[cfg(not(feature = "offline"))]
        let request = request.into_request();
        if request.is_refused {
            return;
        }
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
                asked_in: None,
                began: self.now(),
            });
        }
    }
    /// Asks for something because the page says that it is going to need it.
    /// It lies here until the page asks in the same words. Gives its number,
    /// and whether it was there already and is good.
    pub fn start_early(&mut self, request: Signed) -> (u64, Option<bool>) {
        let request = request.into_request();
        let realm = self.realm;
        let same = |a: &Ahead| {
            a.asked_in.is_none_or(|r| r == realm) && a.request.asks_the_very_same(&request)
        };
        if let Some(at) = self.ahead.iter().position(same) {
            let a = &mut self.ahead[at];
            let id = a.id;
            if a.asked_in.replace(realm).is_none() {
                let began = a.began;
                let request = Request {
                    strayed: a.request.strayed.clone(),
                    ..request
                };
                self.whose.insert(id, realm);
                self.set_out(id, &request, began);
                // What has come of it so far is looked at now.
                let a = self.ahead.remove(at);
                let empty = Ahead {
                    got: Vec::new(),
                    bytes: 0,
                    is_over: false,
                    ..a
                };
                self.ahead.push(empty);
                for x in a.got.into_iter().rev() {
                    self.early.push_front((id, x));
                }
            } else if a.is_over {
                let is_good = !matches!(a.got.last(), Some(Arrival::Failed(_)));
                return (id, Some(is_good));
            }
            self.told.insert(id, (realm, true));
            return (id, None);
        }
        self.planned.retain(|a| !a.asks_the_same(&request));
        let id = self.start_new(request.clone());
        // Nothing of the page hangs on it before it is used.
        self.wanted.remove(&id);
        self.ahead.push(Ahead {
            id,
            request,
            got: Vec::new(),
            bytes: 0,
            is_over: false,
            asked_in: Some(realm),
            began: self.now(),
        });
        self.told.insert(id, (realm, true));
        self.keep_few();
        (id, None)
    }
    /// Lets go of what the page asked for long ago and has not used.
    fn keep_few(&mut self) {
        let of_page = |a: &Ahead| a.asked_in.is_some();
        loop {
            let all = self.ahead.iter().filter(|a| of_page(a));
            let (count, size) = all.fold((0, 0), |(n, size), a| (n + 1, size + a.bytes));
            if count <= MOST_FOR_PAGE && size <= KEPT_FOR_PAGE {
                return;
            }
            let oldest = self.ahead.iter().position(|a| of_page(a) && a.is_over);
            let Some(at) = oldest.or_else(|| self.ahead.iter().position(of_page)) else {
                return;
            };
            let a = self.ahead.remove(at);
            if !a.is_over {
                self.hear_early(a.id, false, None);
                self.cancel(a.id);
            }
        }
    }
    fn hear_early(&mut self, id: u64, is_good: bool, trip: Option<Trip>) {
        let told = self.told.remove(&id);
        if told.is_some() || trip.is_some() {
            let (realm, was_let) = told.unwrap_or((0, true));
            self.news.push(Early {
                id,
                realm,
                is_good: is_good && was_let,
                trip,
            });
        }
    }
    /// What has come of all that the page asked to have early.
    pub fn take_news(&mut self) -> Vec<Early> {
        std::mem::take(&mut self.news)
    }
    /// The file of a request that the page has yet to use, and whether the page
    /// may look into it.
    pub fn lying_here(&self, id: u64) -> Option<(bool, Vec<u8>)> {
        let a = self.ahead.iter().find(|a| a.id == id && a.is_over)?;
        let mut out = Vec::with_capacity(a.bytes);
        let mut is_open = a.request.mode == Mode::Cors;
        for x in &a.got {
            match x {
                Arrival::Data(d) => out.extend_from_slice(d),
                Arrival::Head(h) => is_open |= crate::url::origin(&h.url) == a.request.from,
                _ => {}
            }
        }
        Some((is_open, out))
    }
    /// It is not the file that the page has described, so whoever asks for it
    /// is told that there is none.
    pub fn spoil(&mut self, id: u64) {
        if let Some(a) = self.ahead.iter_mut().find(|a| a.id == id) {
            a.got = vec![Arrival::Failed("it is another file".into())];
            a.bytes = 0;
        }
    }
    /// Nobody will ask for what is left of that, but for what the page has said
    /// that it will.
    pub fn drop_ahead(&mut self) {
        self.planned.clear();
        let is_of_page = |a: &Ahead| a.asked_in.is_some();
        let (kept, gone) = { std::mem::take(&mut self.ahead) }
            .into_iter()
            .partition::<Vec<_>, _>(is_of_page);
        self.ahead = kept;
        for a in gone {
            self.net.cancel(a.id);
            self.early.retain(|x| x.0 != a.id);
        }
    }
    pub fn start(&mut self, request: Signed) -> u64 {
        #[cfg(feature = "offline")]
        let request = match request.into_parts() {
            (request, None, None) => request,
            (request, by, way) => {
                return self.start_with(request, |w, id, r| {
                    let r = way.as_ref().map_or(r, Way::begin);
                    if let Some(way) = way {
                        w.sets_out(id, way);
                    }
                    match by {
                        Some(by) => w.catch(id, r, by),
                        None => Some(r),
                    }
                })
            }
        };
        #[cfg(not(feature = "offline"))]
        let request = request.into_request();
        let same = |a: &Ahead| match a.asked_in {
            Some(realm) => realm == self.realm && a.request.asks_the_very_same(&request),
            None => a.request.asks_the_same(&request),
        };
        if let Some(at) = self.ahead.iter().position(same) {
            let a = self.ahead.remove(at);
            self.whose.insert(a.id, self.realm);
            if a.asked_in.is_some() {
                // Its trip has begun, or is over and told of.
                self.note(a.id, request.rank);
                self.net.hurry(a.id, request.rank);
            } else {
                self.note(a.id, a.request.rank);
                let request = Request {
                    strayed: a.request.strayed.clone(),
                    ..request
                };
                self.set_out(a.id, &request, a.began);
            }
            for x in a.got.into_iter().rev() {
                self.early.push_front((a.id, x));
            }
            self.begin_planned();
            return a.id;
        }
        self.planned.retain(|a| !a.asks_the_same(&request));
        self.start_new(request)
    }
    /// Hands out once more what has come of a request, before anything else
    /// that does. It is for the page's own window from now on.
    pub fn again(&mut self, id: u64, got: Vec<Arrival>) {
        self.whose.insert(id, 0);
        for x in got.into_iter().rev() {
            self.early.push_front((id, x));
        }
    }
    /// See [`Net::hurry`].
    pub fn hurry(&mut self, id: u64, rank: Rank) {
        self.net.hurry(id, rank);
    }
    fn set_out(&mut self, id: u64, request: &Request, start: Instant) {
        if request.url.starts_with("http") {
            let bare = request.without_load();
            self.asked.insert(id, bare);
        }
        if request.initiator.is_empty() || !request.url.starts_with("http") {
            return;
        }
        let mut trip = Trip {
            id,
            is_page: false,
            realm: self.realm,
            initiator: request.initiator,
            is_safe: false,
            from: request.from.clone(),
            follow: request.follow,
            ..Trip::of_page(self.realm, &request.url, start)
        };
        for what in self.ways.remove(&id).unwrap_or_default() {
            trip.passed(what);
        }
        self.trips.insert(id, trip);
    }
    /// What arrives, unless it is something the page must not have.
    fn looked_at(&mut self, id: u64, what: Arrival) -> Arrival {
        #[cfg(feature = "offline")]
        let what = self.with_place(id, what);
        let Arrival::Head(head) = &what else {
            return what;
        };
        let led_open = self.asked.get(&id).and_then(|r| r.led_open.as_ref());
        if led_open.is_some_and(|led| led.load(Ordering::Relaxed)) {
            self.named_open.push_back(head.url.clone());
            if self.named_open.len() > NAMED {
                self.named_open.pop_front();
            }
        }
        // Of what comes from where the page may not go it sees the address and
        // nothing else, for it is told of that.
        let came = Url::parse(&head.url, None);
        #[cfg(feature = "offline")]
        let came = came.filter(|_| head.whole().is_none());
        let stopped = came.and_then(|u| self.asked.get(&id)?.is_stopped_at(&u));
        if let Some(head) = stopped {
            if let Some(told) = self.told.get_mut(&id) {
                told.1 = false;
            }
            self.stop(id);
            self.early.push_front((id, Arrival::Done));
            return Arrival::Head(head);
        }
        if let (Some(r), Some(&realm)) = (self.asked.get(&id), self.whose.get(&id)) {
            let (holds, tells) = r.withholds(head);
            if holds || tells {
                let first = if r.first.is_empty() { &r.url } else { &r.first };
                let it = Withheld {
                    realm,
                    what: "corp",
                    url: first.clone(),
                    dest: Some(r.dest),
                    holds,
                    tells,
                };
                self.withhold(it);
            }
        }
        let why = self.asked.get(&id).and_then(|r| r.refuses(head));
        match why {
            Some(why) => {
                self.stop(id);
                Arrival::Failed(why.into())
            }
            None => what,
        }
    }
    /// Keeps in mind that a window is to be told of something it was not given.
    pub fn withhold(&mut self, it: Withheld) {
        if self.withheld.len() < NAMED {
            self.withheld.push(it);
        }
    }
    pub fn take_withheld(&mut self) -> Vec<Withheld> {
        std::mem::take(&mut self.withheld)
    }
    /// The address that was asked for something, and whether the site there was
    /// told who the reader is.
    pub fn asked_of(&self, id: u64) -> Option<(String, bool)> {
        let r = self.asked.get(&id)?;
        Some((r.url.clone(), r.credentials))
    }
    /// Whether an address that a server has led to stands for an open one that
    /// it named.
    pub fn was_named_open(&self, url: &str) -> bool {
        self.named_open.iter().any(|named| named == url)
    }
    /// Whether a request that is under way has been with another site before it
    /// was answered. Only those are watched that say so.
    pub fn has_strayed(&self, id: u64) -> bool {
        let strayed = self.asked.get(&id).and_then(|r| r.strayed.as_ref());
        strayed.is_some_and(|s| s.load(Ordering::Relaxed))
    }
    /// Notes what has arrived. The trip of a request that is over, if a page
    /// is told of it.
    pub fn went(&mut self, id: u64, what: &Arrival) -> Option<Trip> {
        let now = self.now();
        match what {
            Arrival::Head(h) => {
                let asked = self.asked.get(&id);
                let is_cors = asked.is_some_and(|r| r.mode == Mode::Cors);
                let t = self.trips.get_mut(&id)?;
                let allows = passed::lets(h.header("timing-allow-origin"), t.who());
                let there = if h.url.is_empty() { &t.url } else { &h.url };
                let of_own = |url: &str| crate::url::origin(url) == t.from;
                let is_own = of_own(there) && of_own(&t.url);
                let lets = h.header("access-control-allow-origin");
                let lets = is_cors && lets.is_some_and(|a| a == "*" || a == t.from);
                let led = bare(there) != bare(&t.url);
                // Each server on the way has to have nothing against it.
                t.open &= allows || is_own;
                t.readable &= lets || is_own && t.stayed_at(&t.from);
                t.is_safe = there.starts_with("https:");
                if led && t.turned.is_none() {
                    // The host has followed by itself and does not say when.
                    let hop = Hop::new(&t.url, there, now, None);
                    t.led(hop, now);
                }
                t.head = Some(t.began(now));
                t.status = h.status;
                t.kind = h.kind();
                t.packing = h.header("content-encoding").map(String::from);
                let all = h.headers.iter();
                let all = all.filter(|h| h.0.eq_ignore_ascii_case("server-timing"));
                let all: Vec<&str> = all.map(|h| &*h.1).collect();
                t.server = (!all.is_empty()).then(|| all.join(","));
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
    /// The trip of a request that needed no network, as its answer had been
    /// kept.
    pub fn was_at_hand(&mut self, request: &Request, head: &Head, size: usize) -> Option<Trip> {
        self.last += 1;
        let id = self.last;
        self.set_out(id, request, kobo_js::clock::now());
        self.went(id, &Arrival::Head(head.clone()));
        if let Some(t) = self.trips.get_mut(&id) {
            t.size = size;
        }
        let trip = self.went(id, &Arrival::Done);
        self.over(id);
        trip
    }
    /// A server has led on to another address: what is known of the way so far.
    pub fn leads_on(&mut self, id: u64) -> Option<Trip> {
        self.trips.remove(&id)
    }
    /// The request goes on where another one has been led from. To the page the
    /// two are one, which began with the first.
    pub fn comes_from(&mut self, id: u64, before: Trip) {
        if let Some(t) = self.trips.get_mut(&id) {
            let turned = t.start;
            let last = before.there.as_ref().unwrap_or(&before.url);
            let mut hop = Hop::new(last, &t.url, before.head.unwrap_or(turned), None);
            hop.is_said(before.open);
            t.there = Some(std::mem::replace(&mut t.url, before.url));
            t.start = before.start;
            t.open = before.open;
            t.readable = before.readable;
            t.road.hops = before.road.hops;
            t.led(hop, turned);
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
        for a in std::mem::take(&mut self.ahead) {
            self.cancel(a.id);
        }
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
    /// Lets go of what is still to come for a request.
    fn stop(&mut self, id: u64) {
        self.early.retain(|x| x.0 != id);
        #[cfg(feature = "offline")]
        if self.forget_served(id) {
            return;
        }
        self.net.cancel(id);
    }
    fn start_new(&mut self, request: Request) -> u64 {
        self.start_with(request, |_, _, request| Some(request))
    }
    /// The same when somebody else may take it instead of the network.
    fn start_with(
        &mut self,
        request: Request,
        take: impl FnOnce(&mut Wire, u64, Request) -> Option<Request>,
    ) -> u64 {
        self.last += 1;
        let id = self.last;
        self.note(id, request.rank);
        self.whose.insert(id, self.realm);
        self.set_out(id, &request, self.now());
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
        let Some(request) = take(self, id, request) else {
            return id;
        };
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
        #[cfg(feature = "offline")]
        self.let_go_caught();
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
        if let Some(t) = self.trips.get_mut(&id) {
            // It is a worker that waits for it, and that is told how it went.
            t.realm = old;
        }
        id
    }
    /// Whether something is under way for a window.
    pub fn has(&self, realm: u16) -> bool {
        self.whose.values().any(|&r| r == realm)
    }
    /// The answer to what needs no network.
    fn at_hand(&self, request: &Request) -> Option<Result<(Head, Vec<u8>), String>> {
        if request.is_refused {
            let why = "a safe page asks nobody over an open line";
            return Some(Err(why.into()));
        }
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
        let given = self.blobs.get(url).ok_or("nothing is at this address")?;
        let owner = Url::parse(url, None).map(|u| u.origin());
        // Another site may show the page that one has made, and no more.
        if request.mode != Mode::Navigate && owner.as_deref() != Some(request.from_text()) {
            return Err("it belongs to another site".into());
        }
        if request.place.as_ref().is_some_and(|p| *p != given.place) {
            return Err("it was given out below another site".into());
        }
        if request.method != "GET" {
            return Err("only GET works here".into());
        }
        let all = given.data.get();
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
        headers.push(("Content-Type".into(), given.kind.clone()));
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
        if let Some(t) = self.trips.get_mut(&id) {
            t.is_page = true;
        }
    }
    /// Nothing is painted before this is there.
    pub fn holds_paint(&mut self, id: u64) {
        if let Some(t) = self.trips.get_mut(&id) {
            t.blocks = true;
        }
    }
    /// How a request went that nothing came of for the page, though there may
    /// have been an answer.
    pub fn broke(&mut self, id: u64) -> Option<Trip> {
        let mut t = self.trips.remove(&id)?;
        (t.open, t.readable) = (false, false);
        Some(t)
    }
    /// How a request went so far.
    pub fn trip(&self, id: u64) -> Option<&Trip> {
        self.trips.get(&id)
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
            // What was sent to tell somebody something is for after the window.
            match self.asked.get(&id).is_some_and(|r| r.report) {
                true => self.over(id),
                false => self.cancel(id),
            }
        }
    }
    pub fn cancel(&mut self, id: u64) {
        #[cfg(feature = "offline")]
        if self.forget_served(id) {
            self.over(id);
            self.early.retain(|x| x.0 != id);
            return;
        }
        self.over(id);
        // Whoever uses it has seen enough of it, so it is there.
        self.hear_early(id, true, None);
        self.ahead.retain(|a| a.id != id);
        let before = self.held.len();
        self.held.retain(|h| h.0 != id);
        if self.held.len() == before {
            self.stop(id);
        }
    }
    pub fn poll(&mut self, wait: Duration) -> Option<(u64, Arrival)> {
        let mut wait = wait;
        loop {
            let next = self.early.pop_front().or_else(|| self.hear(wait));
            let (id, mut what) = next?;
            let of = self.ahead.iter().find(|a| a.id == id);
            if of.is_none_or(|a| a.asked_in.is_some()) {
                let is_waited_for = of.is_none();
                what = self.looked_at(id, what);
                let ended = match &what {
                    Arrival::Done => Some(true),
                    Arrival::Failed(_) => Some(false),
                    _ => None,
                };
                if is_waited_for {
                    if let Some(is_good) = ended {
                        self.hear_early(id, is_good, None);
                    }
                    return Some((id, what));
                }
                let trip = self.went(id, &what);
                if let Some(is_good) = ended {
                    self.over(id);
                    self.hear_early(id, is_good, trip);
                }
            }
            let Some(a) = self.ahead.iter_mut().find(|a| a.id == id) else {
                continue;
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
            self.keep_few();
            wait = Duration::ZERO;
        }
    }
    /// The next thing that comes from the network.
    fn hear(&mut self, wait: Duration) -> Option<(u64, Arrival)> {
        #[cfg_attr(not(feature = "offline"), allow(unused_mut))]
        let mut next = self.net.poll(wait);
        let by = self.skipped.get();
        for (id, what) in self.net.passed() {
            let what = what.later(by);
            match self.trips.get_mut(&id) {
                Some(t) => t.passed(what),
                // It is for something that the page has not come to yet.
                None if self.ahead.iter().any(|a| a.id == id) => {
                    self.ways.entry(id).or_default().push(what);
                }
                None => {}
            }
        }
        #[cfg(feature = "offline")]
        if let Some((_, what)) = &mut next {
            served::clean(what);
        }
        next
    }
    /// Nothing more comes for a request.
    pub fn over(&mut self, id: u64) {
        self.wanted.remove(&id);
        self.whose.remove(&id);
        self.trips.remove(&id);
        self.ways.remove(&id);
        self.asked.remove(&id);
        #[cfg(feature = "offline")]
        self.forget_served(id);
    }
    pub fn busy(&self) -> bool {
        #[cfg(feature = "offline")]
        if self.is_served() {
            return true;
        }
        !self.early.is_empty() || !self.news.is_empty() || self.net.busy()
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
        led: Option<Trip>,
    ) -> Result<(Head, Vec<u8>, Option<Trip>), String> {
        let request = request.into_request();
        if let Some(answer) = self.at_hand(&request) {
            return answer.map(|(head, body)| (head, body, None));
        }
        let end = Instant::now() + limit;
        let bare = request.without_load();
        let id = self.start_new(request);
        // Nobody else hears when this one is over.
        let trip = self.trips.remove(&id);
        self.over(id);
        self.trips.extend(trip.map(|t| (id, t)));
        self.asked.insert(id, bare.clone());
        if let Some(led) = led {
            self.comes_from(id, led);
        }
        let mut head = Head::default();
        let mut body = Vec::new();
        loop {
            let now = Instant::now();
            if now >= end {
                self.cancel(id);
                return Err("timed out".into());
            }
            let came = self.hear(end - now);
            let mut trip = None;
            if let Some((_, a)) = came.as_ref().filter(|(n, _)| *n == id) {
                trip = self.went(id, a);
                if matches!(a, Arrival::Done | Arrival::Failed(_)) {
                    self.over(id);
                }
            }
            match came {
                Some((n, a)) if n == id => match a {
                    Arrival::Sent(_) | Arrival::Picture(..) => {}
                    Arrival::Head(h) => match bare.refuses(&h) {
                        Some(why) => {
                            self.cancel(id);
                            return Err(why.into());
                        }
                        None => head = h,
                    },
                    Arrival::Data(d) => body.extend_from_slice(&d),
                    Arrival::Done => return Ok((head, body, trip)),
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
    fn an_answer_with_broken_headers_is_kept_from_whoever_asks() {
        for step in [Step::No, Step::Page] {
            let ask = Request {
                url: "https://a.example/".into(),
                step,
                ..Request::default()
            };
            let is_refused = |text: &str| {
                let headers = vec![("X-Note".into(), text.into())];
                ask.refuses(&Head {
                    headers,
                    status: 200,
                    ..Head::default()
                })
                .is_some()
            };
            assert!(is_refused("a\0b"));
            assert!(!is_refused("a b"));
        }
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
        r.is_sent_on(&sent_on(302, None), &last, &next);
        let told = "Origin=null Referer=https://a.example/";
        let said = "Sec-Fetch-Dest=empty Sec-Fetch-Mode=no-cors Sec-Fetch-Site=cross-site";
        assert_eq!(read(&r), format!("GET 0 {told} {said}"));
        let mut r = asks(Step::Page);
        r.is_sent_on(&sent_on(303, None), &last, &next);
        assert_eq!(read(&r), format!("GET 0 Referer=https://a.example/ {said}"));
        // The same thing asked again, on the same site: all of it goes along.
        let mut r = asks(Step::No);
        r.is_sent_on(&sent_on(307, None), &last, &url("https://a.example/else"));
        let kept = "Content-Type=text/plain Authorization=Bearer x Origin=https://c.example";
        let told = "Referer=https://a.example/form?secret";
        assert_eq!(read(&r), format!("POST 1 {kept} {told} {said}"));
    }

    /// The answer of a server that sends one on, with its `Referrer-Policy`.
    fn sent_on(status: u16, policy: Option<&str>) -> Head {
        let policy = policy.map(|p| ("Referrer-Policy".into(), p.into()));
        Head {
            status,
            headers: policy.into_iter().collect(),
            ..Head::default()
        }
    }
    #[test]
    fn a_server_that_sends_one_on_says_how_much_the_next_is_told() {
        let url = |s: &str| Url::parse(s, None).unwrap();
        let (from, own) = ("https://a.example/page?q", url("https://a.example/one"));
        let (other, third) = (url("https://b.example/two"), url("https://c.example/"));
        let told = |steps: &[Option<&str>]| {
            let mut r = Request {
                policy: "unsafe-url",
                told: from.into(),
                ..Request::get("https://a.example/one")
            };
            r.say_from(&own);
            for (policy, next) in steps.iter().zip([&other, &third]) {
                r.is_sent_on(&sent_on(302, *policy), &own, next);
            }
            r.referrer().map(str::to_string)
        };
        assert_eq!(told(&[None]).as_deref(), Some(from));
        assert_eq!(
            told(&[Some("origin")]).as_deref(),
            Some("https://a.example/")
        );
        assert_eq!(told(&[Some("no-referrer")]), None);
        // What is not known says nothing, and what was once left out does not
        // come back.
        assert_eq!(told(&[Some("whatever")]).as_deref(), Some(from));
        assert_eq!(told(&[Some("no-referrer"), Some("unsafe-url")]), None);
    }

    fn asks(mode: Mode, url: &str) -> Request {
        let mut r = Request {
            mode,
            from: "https://a.example".into(),
            credentials: true,
            ..Request::get(url)
        };
        r.introduce();
        r
    }
    fn answer(url: &str, headers: &[(&str, &str)]) -> Head {
        Head {
            status: 200,
            url: url.into(),
            headers: { headers.iter() }
                .map(|h| (h.0.into(), h.1.into()))
                .collect(),
            ..Head::default()
        }
    }
    #[test]
    fn a_server_is_told_what_a_request_is_for_and_only_over_a_safe_line() {
        let said = |r: &Request| {
            let all = r.headers.iter().filter(|h| h.0.starts_with(SAID));
            all.map(|h| h.1.clone()).collect::<Vec<_>>().join(" ")
        };
        let mut r = asks(Mode::Cors, "https://a.example/x");
        assert_eq!(said(&r), "empty cors same-origin");
        // Once it was with another site it stays one that came from there.
        let url = |s: &str| Url::parse(s, None).unwrap();
        let (own, other) = (url("https://a.example/x"), url("https://b.example/x"));
        r.is_sent_on(&sent_on(302, None), &own, &other);
        assert_eq!(said(&r), "empty cors cross-site");
        r.is_sent_on(&sent_on(302, None), &other, &own);
        assert_eq!(said(&r), "empty cors cross-site");
        assert_eq!(said(&asks(Mode::NoCors, "http://b.example/x")), "");
    }
    #[test]
    fn a_site_that_is_asked_after_another_hears_who_asks_only_from_that_one_itself() {
        let url = |s: &str| Url::parse(s, None).unwrap();
        let own = url("https://a.example/x");
        let (other, third) = (url("https://b.example/x"), url("https://c.example/x"));
        let origin = |r: &Request| {
            let said = r.headers.iter().find(|h| h.0 == "Origin");
            said.map(|h| h.1.clone())
        };
        let mut r = asks(Mode::Cors, "https://a.example/x");
        assert_eq!(origin(&r), None);
        r.is_sent_on(&sent_on(302, None), &own, &other);
        assert_eq!(origin(&r).as_deref(), Some("https://a.example"));
        r.is_sent_on(&sent_on(302, None), &other, &third);
        assert_eq!(origin(&r).as_deref(), Some("null"));
    }
    #[test]
    fn another_site_decides_what_of_it_a_page_may_use() {
        let to = "https://b.example/x";
        let refused = |mode, headers: &[(&str, &str)]| {
            let r = asks(mode, to);
            r.refuses(&answer(to, headers)).is_some()
        };
        let lends = "Cross-Origin-Resource-Policy";
        assert!(!refused(Mode::NoCors, &[]));
        assert!(refused(Mode::NoCors, &[(lends, "same-origin")]));
        assert!(!refused(Mode::NoCors, &[(lends, "cross-origin")]));
        // A page that takes care wants to be told, unless nobody hears who asks.
        for (embeds, credentials, is_refused) in [
            (Embeds::Lent, false, true),
            (Embeds::Nameless, true, true),
            (Embeds::Nameless, false, false),
        ] {
            let r = Request {
                embeds,
                credentials,
                ..asks(Mode::NoCors, to)
            };
            assert_eq!(r.refuses(&answer(to, &[])).is_some(), is_refused);
            assert!(r.refuses(&answer(to, &[(lends, "cross-origin")])).is_none());
        }
        let lets = "Access-Control-Allow-Origin";
        assert!(refused(Mode::Cors, &[]));
        assert!(refused(Mode::Cors, &[(lets, "https://c.example")]));
        assert!(!refused(Mode::Cors, &[(lets, "https://a.example")]));
        let named = answer("https://me@b.example/x", &[(lets, "*")]);
        assert!(asks(Mode::Cors, to).refuses(&named).is_some());
    }
    #[test]
    fn the_place_in_a_page_is_kept_on_the_way_unless_a_server_names_another() {
        let r = Request::get("https://a.example/x#here");
        let next = |s: &str| r.led_to(Url::parse(s, None).unwrap()).href();
        assert_eq!(next("https://a.example/y"), "https://a.example/y#here");
        assert_eq!(next("https://a.example/y#z"), "https://a.example/y#z");
    }
    #[test]
    fn a_form_says_where_it_comes_from_unless_the_page_wants_it_kept() {
        let said = |policy, to: &str| {
            let mut r = Request {
                mode: Mode::Navigate,
                method: "POST".into(),
                from: "https://a.example".into(),
                policy,
                ..Request::get(to)
            };
            r.introduce();
            let mut all = r.headers.into_iter();
            all.find(|h| h.0 == "Origin").map(|h| h.1)
        };
        let own = Some("https://a.example".to_string());
        assert_eq!(said("", "https://b.example/"), own);
        assert_eq!(said("", "http://b.example/"), Some("null".into()));
        assert_eq!(
            said("no-referrer", "https://a.example/"),
            Some("null".into())
        );
        assert_eq!(said("same-origin", "https://a.example/"), own);
    }
}
