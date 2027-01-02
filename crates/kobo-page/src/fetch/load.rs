//! Getting something from the network by the rules of the Fetch standard:
//! which site may ask which other for what, and what of the answer a script
//! may see.
//!
//! [`Load`] knows the rules and asks for one exchange after the other. The
//! functions at the end put exchanges on the wire and pass on what arrives, so
//! that nothing here ever waits, except [`now`] for the requests a page wants
//! to wait for.

mod cache;

use super::headers::{self, List};
use super::{data, policy};
use crate::cookies::Owner;
pub use crate::net::Mode;
use crate::net::{Arrival, Head, Rank, Request as Exchange, Site, Trip};
use crate::page::{page, Page, Part};
use crate::url::Url;
use kobo_dom::Text;
use kobo_js::{Marker, RealmId, Res, Value, Vm};
use std::any::Any;
use std::collections::HashMap;

use std::sync::Arc;
use std::time::{Duration, Instant};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Credentials {
    Omit,
    SameOrigin,
    Include,
}
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Redirect {
    Follow,
    Error,
    Manual,
}
#[derive(Clone, PartialEq, Eq, Debug)]
pub enum Referrer {
    None,
    /// The page itself.
    Client,
    Url(String),
}

/// What is wanted.
#[derive(Clone, Debug)]
pub struct Ask {
    pub method: String,
    pub url: Url,
    pub headers: List,
    pub body: Option<Arc<Vec<u8>>>,
    pub mode: Mode,
    pub credentials: Credentials,
    pub cache: &'static str,
    pub redirect: Redirect,
    pub referrer: Referrer,
    pub policy: &'static str,
    pub keepalive: bool,
    /// Somebody follows the upload, which another site has to agree to first.
    pub watched: bool,
    pub rank: Rank,
    /// See [`Exchange::initiator`].
    pub initiator: &'static str,
    /// The digest that whoever asks wants the answer to have, which a service
    /// worker is told of.
    #[cfg(feature = "offline")]
    pub integrity: String,
    #[cfg(feature = "offline")]
    pub cause: super::request::Cause,
}
impl Ask {
    pub fn get(url: Url) -> Ask {
        Ask {
            method: "GET".into(),
            url,
            headers: List::new(),
            body: None,
            mode: Mode::Cors,
            credentials: Credentials::SameOrigin,
            cache: "default",
            redirect: Redirect::Follow,
            referrer: Referrer::Client,
            policy: "",
            keepalive: false,
            watched: false,
            rank: Rank::Usual,
            initiator: "fetch",
            #[cfg(feature = "offline")]
            integrity: String::new(),
            #[cfg(feature = "offline")]
            cause: super::request::Cause::default(),
        }
    }
    /// What an element asks for, going by its `crossorigin`. Without that it
    /// is asked for in the way of `usual`.
    pub fn of_element(url: Url, crossorigin: Option<&Text>, usual: Mode) -> Ask {
        let mut ask = Ask::get(url);
        match crate::reflect::CROSS_ORIGIN.say(crossorigin) {
            None => {
                ask.mode = usual;
                ask.credentials = Credentials::Include;
            }
            Some("use-credentials") => ask.credentials = Credentials::Include,
            Some(_) => {}
        }
        ask
    }
}

/// How much of an answer a script may see.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Kind {
    Basic,
    Cors,
    Default,
    Error,
    Opaque,
    OpaqueRedirect,
}
/// What was to be sent later goes out as this. It has had room kept for it.
pub const LATER: &str = "fetchlater";
/// What a line for events is asked for as.
pub const EVENTS: &str = "other";
/// The beginning of an answer, without what must not be seen.
#[derive(Clone, Debug)]
pub struct Answer {
    pub kind: Kind,
    /// Every address on the way, the last one being where it came from.
    pub urls: Vec<String>,
    pub status: u16,
    pub reason: String,
    pub headers: List,
    #[cfg(feature = "offline")]
    pub behind: Option<Box<Behind>>,
}
/// What a hidden answer really is. It may be kept and handed back, and no
/// script ever sees anything of it.
#[cfg(feature = "offline")]
#[derive(Clone, Debug)]
pub struct Behind {
    pub urls: Vec<String>,
    pub status: u16,
    pub reason: String,
    pub headers: List,
    /// Whether a body belongs to it.
    pub some: bool,
}
impl Answer {
    pub fn new(kind: Kind, urls: Vec<String>, status: u16, reason: &str, headers: List) -> Answer {
        Answer {
            kind,
            urls,
            status,
            reason: reason.into(),
            headers,
            #[cfg(feature = "offline")]
            behind: None,
        }
    }
    pub fn hidden(kind: Kind, urls: Vec<String>) -> Answer {
        Answer::new(kind, urls, 0, "", List::new())
    }
    pub fn is_hidden(&self) -> bool {
        matches!(self.kind, Kind::Opaque | Kind::OpaqueRedirect)
    }
    pub fn header(&self, name: &str) -> Option<String> {
        headers::get(&self.headers, name)
    }
    pub fn url(&self) -> &str {
        self.urls.last().map_or("", String::as_str)
    }
}

/// Another site's leave for a method or a header.
struct Leave {
    origin: String,
    url: String,
    credentials: bool,
    until: Instant,
    what: What,
}
#[derive(PartialEq, Eq)]
enum What {
    Method(String),
    /// In small letters.
    Header(String),
}

enum Next {
    Send(Exchange),
    Have(Answer, Vec<u8>),
}
enum Verdict {
    /// There is another exchange to be made first.
    Again,
    Take(Answer),
}

/// One request on its way through redirects and questions for leave.
struct Load {
    cache: cache::State,
    ask: Ask,
    /// The page's origin.
    origin: String,
    /// The site in front where the page stands in a frame of another one.
    around: String,
    page: String,
    secure: bool,
    urls: Vec<Url>,
    kind: Kind,
    /// Asking for leave now, and having got it.
    asking: bool,
    allowed: bool,
    /// The site has been given a name and password after it asked for them.
    logged_in: bool,
    /// The window that asked has gone, and it goes on without one.
    outlives: bool,
    #[cfg(feature = "offline")]
    worker: Turn,
}
/// How it stands with the service worker, which is asked once and before any
/// other site is.
#[cfg(feature = "offline")]
#[derive(Default)]
enum Turn {
    #[default]
    Before,
    /// This one is to be asked with the next exchange.
    Next(crate::net::By),
    /// What comes next is its answer.
    Now,
    /// The network is asked from here on.
    Over,
}

/// Why nothing is asked for that the rules of the page are against.
const REFUSED: &str = "the page's own rules do not allow the address";
const UNSAFE: &str = "a secure page cannot load from an address that is not";

/// Ports of services that a page must not be able to talk to.
pub const BAD_PORTS: &[u16] = &[
    0, 1, 7, 9, 11, 13, 15, 17, 19, 20, 21, 22, 23, 25, 37, 42, 43, 53, 69, 77, 79, 87, 95, 101,
    102, 103, 104, 109, 110, 111, 113, 115, 117, 119, 123, 135, 137, 139, 143, 161, 179, 389, 427,
    465, 512, 513, 514, 515, 526, 530, 531, 532, 540, 548, 554, 556, 563, 587, 601, 636, 989, 990,
    993, 995, 1719, 1720, 1723, 2049, 3659, 4045, 4190, 5060, 5061, 6000, 6566, 6665, 6666, 6667,
    6668, 6669, 6679, 6697, 10080,
];

/// An address nobody on the way can read along or change.
pub fn is_trustworthy(u: &Url) -> bool {
    let host = u.hostname();
    matches!(
        &*u.scheme,
        "https" | "wss" | "data" | "file" | "blob" | "about"
    ) || host == "localhost"
        || host.ends_with(".localhost")
        || host == "[::1]"
        || (host.starts_with("127.") && host.bytes().all(|b| b == b'.' || b.is_ascii_digit()))
}
fn is_simple_method(m: &str) -> bool {
    matches!(m, "GET" | "HEAD" | "POST")
}
/// The names in a header such as `Access-Control-Allow-Headers`: `Ok(None)`
/// when it is missing and an error when it cannot be read.
fn names(list: &List, header: &str) -> Result<Option<Vec<String>>, ()> {
    let Some(v) = headers::get(list, header) else {
        return Ok(None);
    };
    let all: Vec<String> = v
        .split(',')
        .map(|s| s.trim_matches([' ', '\t']).to_string())
        .filter(|s| !s.is_empty())
        .collect();
    if all.iter().all(|s| super::mime::is_token(s)) {
        Ok(Some(all))
    } else {
        Err(())
    }
}
pub fn base64(s: &[u8]) -> String {
    const ABC: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(s.len().div_ceil(3) * 4);
    for c in s.chunks(3) {
        let n = c.iter().fold(0u32, |n, &b| n << 8 | u32::from(b)) << (8 * (3 - c.len()));
        for i in 0..4 {
            let digit = ABC[(n >> (18 - 6 * i) & 63) as usize];
            out.push(if i > c.len() { '=' } else { char::from(digit) });
        }
    }
    out
}

impl Load {
    fn new(vm: &mut Vm, mut ask: Ask) -> Load {
        let secure = crate::windows::address(vm).starts_with("https:");
        let p = page(vm);
        let page = p.document.map(|doc| crate::windows::spoken_of(p, doc));
        let around = crate::asker::kept_for(p, p.realm, String::new());
        if ask.policy.is_empty() {
            ask.policy = policy::of_page(vm);
        }
        Load {
            cache: cache::State::default(),
            origin: crate::handler::page_origin(vm),
            around,
            page: page.unwrap_or_default(),
            secure,
            urls: vec![ask.url.clone()],
            ask,
            kind: Kind::Basic,
            asking: false,
            allowed: false,
            logged_in: false,
            outlives: false,
            #[cfg(feature = "offline")]
            worker: Turn::Before,
        }
    }
    /// The exchange that goes to the page's service worker, if it has one.
    #[cfg(feature = "offline")]
    fn for_worker(&mut self, vm: &mut Vm) -> Option<Exchange> {
        if !matches!(
            std::mem::replace(&mut self.worker, Turn::Over),
            Turn::Before
        ) {
            return None;
        }
        let r = vm.realm();
        let x = self.exchange(None);
        let mut by = crate::offline::registry::asked_first(page(vm), r, &x)?;
        let mut told = self.ask.headers.clone();
        if !headers::has(&told, "accept") {
            told.push(("Accept".into(), "*/*".into()));
        }
        by.about = Some(Box::new(crate::offline::shelf::Asked {
            url: self.here().href(),
            headers: told,
            mode: self.ask.mode,
            credentials: self.ask.credentials,
            cache: self.ask.cache,
            redirect: self.ask.redirect,
            referrer: self.ask.referrer.clone(),
            policy: match self.ask.policy {
                "" => "strict-origin-when-cross-origin",
                policy => policy,
            },
            integrity: self.ask.integrity.clone(),
            keepalive: self.ask.keepalive,
            cause: super::request::Cause {
                dest: x.dest,
                ..Default::default()
            },
        }));
        self.worker = Turn::Next(by);
        Some(x)
    }
    /// Takes what the service worker has said.
    #[cfg(feature = "offline")]
    fn heard_worker(&mut self, vm: &mut Vm, head: &Head) -> Result<Verdict, String> {
        self.worker = Turn::Over;
        if head.made() == Some(crate::net::Made::Declined) {
            return Ok(Verdict::Again);
        }
        let mut answer = head.whole().ok_or("the worker's answer cannot be read")?;
        if answer.kind != Kind::OpaqueRedirect {
            let real = answer.behind.as_deref();
            let (status, list) =
                real.map_or((answer.status, &answer.headers), |b| (b.status, &b.headers));
            if crate::net::leads_on(status, list) {
                let head = Head {
                    status,
                    headers: list.clone(),
                    ..Head::default()
                };
                return match self.ask.redirect {
                    Redirect::Error => Err("the address leads to another".into()),
                    Redirect::Manual => Ok(Verdict::Take(self.conceal(Kind::OpaqueRedirect, head))),
                    Redirect::Follow => {
                        // One that is made up has no address that another could
                        // start from.
                        let to = headers::get(&head.headers, "location").unwrap_or_default();
                        if answer.urls.is_empty() && Url::parse(&to, None).is_none() {
                            return Err("the redirect leads nowhere".into());
                        }
                        self.follow(&head)?;
                        // One that a worker sends on is still for a worker,
                        // while the way that a server leads is its own.
                        self.worker = Turn::Before;
                        Ok(Verdict::Again)
                    }
                };
            }
        }
        let real = answer.behind.as_ref().map_or(&answer.urls, |b| &b.urls);
        // The page's rules go for where it came from as well.
        if let (Some(first), Some(last)) = (self.urls.first(), real.last()) {
            let first = first.href();
            let what = self.what();
            if crate::csp::went_on(&first, last)
                && !crate::csp::may_go_on(vm, None, what, (last, &first))
            {
                return Err(REFUSED.into());
            }
        }
        if answer.urls.is_empty() && !answer.is_hidden() {
            answer.urls = self.addresses();
        }
        Ok(Verdict::Take(answer))
    }
    fn what(&self) -> crate::csp::What {
        match self.ask.initiator {
            "css" => crate::csp::What::Font,
            "track" => crate::csp::What::Media,
            _ => crate::csp::What::Connect,
        }
    }
    /// Says who asks, for the exchange that is next.
    fn signed(&mut self, vm: &mut Vm, x: Exchange) -> crate::asker::Signed {
        #[cfg_attr(not(feature = "offline"), allow(unused_mut))]
        let mut signed = page(vm).sign(x);
        if self.outlives {
            signed.acts_for(&self.origin);
        }
        #[cfg(feature = "offline")]
        let signed = match std::mem::replace(&mut self.worker, Turn::Over) {
            Turn::Next(by) => {
                self.worker = Turn::Now;
                signed.asks(Some(by))
            }
            _ => signed.asks(None),
        };
        signed
    }
    /// Whether it tells a site of what went wrong on its page.
    fn is_report(&self) -> bool {
        self.ask.initiator == crate::reporting::SENDER
    }
    fn here(&self) -> &Url {
        self.urls.last().expect("there is always one")
    }
    fn is_own(&self) -> bool {
        self.here().origin() == self.origin
    }
    /// Whom a site gives leave. What it has said to one page is not for the same
    /// one in a frame elsewhere, which could tell from it who was where.
    fn asker(&self) -> String {
        self.origin_text() + &self.around
    }
    /// The origin as other sites are told it. It is lost when a site other
    /// than the page's own sent the request on to a third.
    fn origin_text(&self) -> String {
        let lost = self.urls.windows(2).any(|w| {
            let from = w[0].origin();
            from != w[1].origin() && from != self.origin
        });
        if lost {
            "null".into()
        } else {
            self.origin.clone()
        }
    }
    /// Whether another site has sent it to where it is going.
    fn was_elsewhere(&self) -> bool {
        let owner = Owner::of(self.here());
        self.urls.iter().any(|u| Owner::of(u) != owner)
    }
    /// How far the farthest of the addresses on the way is.
    fn farthest(&self) -> Site {
        let all = self.urls.iter().map(|u| Site::between(&self.origin, u));
        all.max().unwrap_or_default()
    }
    fn sends_credentials(&self) -> bool {
        match self.ask.credentials {
            Credentials::Omit => false,
            Credentials::SameOrigin => self.kind == Kind::Basic,
            Credentials::Include => true,
        }
    }
    fn addresses(&self) -> Vec<String> {
        self.urls.iter().map(Url::without_fragment).collect()
    }

    /// The next exchange, or the answer when none is needed.
    fn next(&mut self, vm: &mut Vm) -> Result<Next, String> {
        let url = self.here().clone();
        match &*url.scheme {
            "data" => {
                let (mime, body) = data::read(&url).ok_or("the data address cannot be read")?;
                let list = vec![("Content-Type".into(), mime.write())];
                let answer = Answer::new(Kind::Basic, self.addresses(), 200, "OK", list);
                return Ok(Next::Have(answer, body));
            }
            "blob" => return self.blob(&url),
            "http" | "https" => {}
            s => return Err(format!("'{s}:' addresses cannot be loaded")),
        }
        if url.port.is_some_and(|p| BAD_PORTS.contains(&p)) {
            return Err("the port is not allowed".into());
        }
        let r = vm.realm();
        if let Some(safe) = crate::safe::instead(page(vm), r, &url, false) {
            self.urls.pop();
            self.urls.push(safe);
            return self.next(vm);
        }
        let sent_on = self.urls.len() > 1;
        let what = self.what();
        // A site hears of what its rules refused, whatever they say of that.
        let is_report = self.is_report();
        let allowed = match self.urls.first().filter(|_| sent_on) {
            _ if is_report => true,
            Some(first) => {
                let first = first.href();
                crate::csp::may_go_on(vm, None, what, (&url.href(), &first))
            }
            None => crate::csp::may_use_here(vm, what, &url.href()),
        };
        if !allowed {
            return Err(REFUSED.into());
        }
        if crate::safe::refuses(page(vm), r, &url) {
            return Err(UNSAFE.into());
        }
        if self.is_limited() && self.ask.body.is_some() {
            let size = |l: &Load| match &l.ask.body {
                Some(b) if l.is_limited() => b.len(),
                _ => 0,
            };
            let others = &page(vm).part::<Loads>().running;
            let sum = size(self) + others.values().map(|r| size(&r.load)).sum::<usize>();
            if sum > 65536 {
                return Err("the bodies are too long to outlive the page".into());
            }
        }
        if !(self.is_own() && self.kind == Kind::Basic) {
            self.kind = self.kind_across()?;
        }
        // Once decided, a redirect can only make it say less.
        let from = match &self.ask.referrer {
            Referrer::None => None,
            Referrer::Client => Some(self.page.as_str()),
            Referrer::Url(u) => Some(u.as_str()),
        };
        let from = from.and_then(|f| policy::referrer(self.ask.policy, f, &url));
        self.ask.referrer = from.map_or(Referrer::None, Referrer::Url);
        #[cfg(feature = "offline")]
        if let Some(x) = (!is_report).then(|| self.for_worker(vm)).flatten() {
            return Ok(Next::Send(x));
        }
        if self.kind == Kind::Cors && !self.allowed && self.needs_leave(vm) {
            self.asking = true;
            return Ok(Next::Send(self.question()));
        }
        self.asking = false;
        // Those in the address go before what is remembered, once it is known
        // that the site wants any.
        let logins = &page(vm).part::<Loads>().logins;
        let login = if self.logged_in || !url.has_credentials() {
            logins.get(&url.origin()).cloned()
        } else {
            None
        };
        let mut exchange = self.exchange(login);
        if let Some(hit) = self.lookup(vm, &mut exchange)? {
            return Ok(hit);
        }
        if self.ask.cache == "only-if-cached" {
            return Err("nothing is stored for the address".into());
        }
        Ok(Next::Send(exchange))
    }
    /// Whether its body takes some of the little that may be sent when a page is
    /// left.
    fn is_limited(&self) -> bool {
        self.ask.keepalive && self.ask.initiator != LATER
    }
    fn kind_across(&self) -> Result<Kind, String> {
        match self.ask.mode {
            Mode::SameOrigin => Err("the address belongs to another site".into()),
            Mode::NoCors if self.ask.redirect != Redirect::Follow => {
                Err("the address belongs to another site".into())
            }
            Mode::NoCors | Mode::Navigate => Ok(Kind::Opaque),
            Mode::Cors => Ok(Kind::Cors),
        }
    }
    fn blob(&self, url: &Url) -> Result<Next, String> {
        if self.ask.method != "GET" {
            return Err("a blob can only be got".into());
        }
        let (data, kind) = url.blob.clone().ok_or("the blob is gone")?;
        let body = data.get().to_vec();
        let size = body.len();
        let mut list = vec![("Content-Type".to_string(), kind)];
        let (status, reason, body) = match headers::get(&self.ask.headers, "range") {
            None => (200, "OK", body),
            Some(r) => {
                let (from, to) = range(&r, size).ok_or("the range is not in the blob")?;
                let value = format!("bytes {from}-{to}/{size}");
                list.push(("Content-Range".into(), value));
                (206, "Partial Content", body[from..=to].to_vec())
            }
        };
        list.push(("Content-Length".into(), body.len().to_string()));
        let answer = Answer::new(Kind::Basic, self.addresses(), status, reason, list);
        Ok(Next::Have(answer, body))
    }
    fn exchange(&self, login: Option<String>) -> Exchange {
        let mut list = List::new();
        for (n, _) in &self.ask.headers {
            if !headers::has(&list, n) {
                let all = headers::get(&self.ask.headers, n).unwrap_or_default();
                list.push((n.clone(), all));
            }
        }
        if !headers::has(&list, "accept") {
            list.push(("Accept".into(), "*/*".into()));
        }
        let credentials = self.sends_credentials();
        self.introduce(&mut list, &self.ask.method);
        match self.ask.cache {
            "no-store" | "reload" => {
                for (n, v) in [("Pragma", "no-cache"), ("Cache-Control", "no-cache")] {
                    if !headers::has(&list, n) {
                        list.push((n.into(), v.into()));
                    }
                }
            }
            "no-cache" if !headers::has(&list, "cache-control") => {
                list.push(("Cache-Control".into(), "max-age=0".into()));
            }
            _ => {}
        }
        if let (true, Some(l)) = (self.may_log_in(), login) {
            list.push(("Authorization".into(), l));
        }
        Exchange {
            method: self.ask.method.clone(),
            url: bare(self.here()),
            headers: list,
            body: self.ask.body.clone().unwrap_or_default(),
            follow: false,
            credentials,
            rank: self.ask.rank,
            #[cfg(feature = "offline")]
            step: self.ask.cause.step,
            #[cfg(feature = "offline")]
            sent_on: self.was_elsewhere() || self.ask.cause.crossed,
            #[cfg(not(feature = "offline"))]
            sent_on: self.was_elsewhere(),
            report: self.ask.keepalive,
            initiator: match self.is_report() {
                true => "",
                false => self.ask.initiator,
            },
            mode: self.ask.mode,
            includes: self.ask.credentials == Credentials::Include,
            dest: match self.ask.initiator {
                "css" => "font",
                "track" => "track",
                crate::reporting::SENDER => "report",
                #[cfg(feature = "offline")]
                _ if self.ask.cause.is_ahead => self.ask.cause.dest,
                _ => "",
            },
            #[cfg(feature = "offline")]
            site: self.farthest().max(self.ask.cause.site),
            #[cfg(not(feature = "offline"))]
            site: self.farthest(),
            is_own_affair: true,
            first: match self.urls.len() {
                0 | 1 => String::new(),
                _ => self.urls.first().map_or(String::new(), bare),
            },
            ..Exchange::default()
        }
    }
    fn may_log_in(&self) -> bool {
        self.sends_credentials()
            && self.kind == Kind::Basic
            && !headers::has(&self.ask.headers, "authorization")
    }
    /// Answers a site that asks for a name and a password with those in the
    /// address, once. False when there are none.
    fn log_in(&mut self, vm: &mut Vm, head: &Head) -> bool {
        let url = self.here().clone();
        let asked = headers::get(&head.headers, "www-authenticate")
            .is_some_and(|v| v.trim_start().to_ascii_lowercase().starts_with("basic"));
        if self.logged_in || !asked || !url.has_credentials() || !self.may_log_in() {
            return false;
        }
        self.logged_in = true;
        let mut pair = crate::url::percent_decode(url.username.as_bytes());
        pair.push(b':');
        pair.extend(crate::url::percent_decode(url.password.as_bytes()));
        let login = format!("Basic {}", base64(&pair));
        // Later requests to the site send it at once.
        page(vm).part::<Loads>().logins.insert(url.origin(), login);
        true
    }
    /// Adds who asks: `Referer` and `Origin`.
    fn introduce(&self, list: &mut List, method: &str) {
        if let Referrer::Url(r) = &self.ask.referrer {
            list.push(("Referer".into(), r.clone()));
        }
        // A part of something packed could not be unpacked.
        if headers::get(&self.ask.headers, "range").is_some() {
            list.push(("Accept-Encoding".into(), "identity".into()));
        }
        if self.kind == Kind::Cors {
            list.push(("Origin".into(), self.origin_text()));
            return;
        }
        #[cfg(feature = "offline")]
        if let Some(o) = &self.ask.cause.origin {
            list.push(("Origin".into(), o.to_string()));
            return;
        }
        if !matches!(method, "GET" | "HEAD") {
            let hide = self.ask.mode != Mode::Cors
                && policy::hides_origin(self.ask.policy, (&self.origin, self.secure), self.here());
            let origin = if hide {
                "null".into()
            } else {
                self.origin_text()
            };
            list.push(("Origin".into(), origin));
        }
    }

    // ---- Asking another site for leave ----

    fn needs_leave(&self, vm: &mut Vm) -> bool {
        if self.ask.initiator == EVENTS {
            // It has nothing in it that a script could have chosen.
            return false;
        }
        let unsafe_names = headers::unsafe_names(&self.ask.headers);
        if self.ask.watched {
            return true;
        }
        if is_simple_method(&self.ask.method) && unsafe_names.is_empty() {
            return false;
        }
        let now = page(vm).tasks.now();
        let leaves = &mut page(vm).part::<Loads>().leaves;
        leaves.retain(|l| l.until > now);
        let has = |what: What| {
            leaves.iter().any(|l| {
                l.what == what
                    && l.origin == self.asker()
                    && l.url == bare(self.here())
                    && l.credentials == (self.ask.credentials == Credentials::Include)
            })
        };
        !((is_simple_method(&self.ask.method) || has(What::Method(self.ask.method.clone())))
            && unsafe_names.into_iter().all(|n| has(What::Header(n))))
    }
    fn question(&self) -> Exchange {
        let mut list = vec![
            ("Accept".into(), "*/*".into()),
            (
                "Access-Control-Request-Method".into(),
                self.ask.method.clone(),
            ),
        ];
        let names = headers::unsafe_names(&self.ask.headers);
        if !names.is_empty() {
            list.push(("Access-Control-Request-Headers".into(), names.join(",")));
        }
        self.introduce(&mut list, "OPTIONS");
        Exchange {
            method: "OPTIONS".into(),
            url: bare(self.here()),
            headers: list,
            rank: self.ask.rank,
            mode: Mode::Cors,
            dest: if self.is_report() { "report" } else { "" },
            site: self.farthest(),
            is_own_affair: true,
            ..Exchange::default()
        }
    }
    /// The other site's answer to the question.
    fn hear(&self, vm: &mut Vm, head: &Head) -> Result<(), String> {
        self.check(&head.headers)?;
        if !(200..300).contains(&head.status) {
            return Err("the site did not answer whether it allows the request".into());
        }
        let bad = |()| "the site's answer cannot be read".to_string();
        let methods = names(&head.headers, "access-control-allow-methods").map_err(bad)?;
        let allowed = names(&head.headers, "access-control-allow-headers").map_err(bad)?;
        let include = self.ask.credentials == Credentials::Include;
        let mut methods = methods.unwrap_or_default();
        if methods.is_empty() && self.ask.watched {
            methods.push(self.ask.method.clone());
        }
        let allowed: Vec<String> = allowed
            .unwrap_or_default()
            .iter()
            .map(|n| n.to_ascii_lowercase())
            .collect();
        let m = &self.ask.method;
        let any = |list: &[String]| !include && list.iter().any(|x| x == "*");
        if !is_simple_method(m) && !methods.contains(m) && !any(&methods) {
            return Err(format!("the site does not allow the method {m}"));
        }
        let wanted = headers::unsafe_names(&self.ask.headers);
        for n in &wanted {
            let wild = n != "authorization" && any(&allowed);
            if !allowed.contains(n) && !wild {
                return Err(format!("the site does not allow the header {n}"));
            }
        }
        let age = headers::get(&head.headers, "access-control-max-age");
        let age = age.and_then(|a| a.trim().parse::<i64>().ok()).unwrap_or(5);
        let age = u64::try_from(age.min(7200)).unwrap_or(0);
        let until = page(vm).tasks.now() + Duration::from_secs(age);
        let new = |what| Leave {
            origin: self.asker(),
            url: bare(self.here()),
            credentials: include,
            until,
            what,
        };
        // What a star allowed is remembered by its name.
        let leaves = &mut page(vm).part::<Loads>().leaves;
        for m in methods {
            leaves.push(new(What::Method(m)));
        }
        for n in allowed {
            leaves.push(new(What::Header(n)));
        }
        leaves.push(new(What::Method(m.clone())));
        for n in wanted {
            leaves.push(new(What::Header(n)));
        }
        Ok(())
    }
    /// Whether the other site lets this page read the answer.
    fn check(&self, list: &List) -> Result<(), String> {
        let include = self.ask.credentials == Credentials::Include;
        let allowed = headers::get(list, "access-control-allow-origin");
        let Some(allowed) = allowed else {
            return Err("the other site does not let this page read its answer".into());
        };
        if !include && allowed == "*" {
            return Ok(());
        }
        if allowed != self.origin_text() {
            return Err("the other site lets only other pages read its answer".into());
        }
        let leave = headers::get(list, "access-control-allow-credentials");
        if include && leave.as_deref() != Some("true") {
            return Err("the other site does not allow credentials".into());
        }
        Ok(())
    }

    // ---- What comes back ----

    fn heard(&mut self, vm: &mut Vm, head: Head) -> Result<Verdict, String> {
        crate::cookie_store::look(vm);
        #[cfg(feature = "offline")]
        if matches!(self.worker, Turn::Now) {
            return self.heard_worker(vm, &head);
        }
        if head.headers.iter().any(|h| !headers::is_value(&h.1)) {
            return Err("the answer's headers are broken".into());
        }
        if self.asking {
            self.hear(vm, &head)?;
            self.asking = false;
            self.allowed = true;
            return Ok(Verdict::Again);
        }
        if let Some(there) = Url::parse(&head.url, None) {
            // A host that cannot tell of redirects has followed them itself.
            // What it got counts as the last address's answer.
            if bare(&there) != bare(self.here()) {
                match self.ask.redirect {
                    Redirect::Error => return Err("the address leads to another".into()),
                    Redirect::Manual => {
                        return Ok(Verdict::Take(self.conceal(Kind::OpaqueRedirect, head)));
                    }
                    Redirect::Follow => {}
                }
                self.urls.push(there);
                if !(self.is_own() && self.kind == Kind::Basic) {
                    self.kind = self.kind_across()?;
                }
            }
        }
        if self.kind == Kind::Cors {
            self.check(&head.headers)?;
        }
        if head.status == 401 && self.log_in(vm, &head) {
            return Ok(Verdict::Again);
        }
        self.remember(vm, &head);
        if matches!(head.status, 301 | 302 | 303 | 307 | 308) {
            match self.ask.redirect {
                Redirect::Error => return Err("the address leads to another".into()),
                Redirect::Manual => {
                    return Ok(Verdict::Take(self.conceal(Kind::OpaqueRedirect, head)));
                }
                Redirect::Follow => {
                    if self.follow(&head)? {
                        return Ok(Verdict::Again);
                    }
                }
            }
        }
        Ok(Verdict::Take(self.answer(head)))
    }
    /// Goes where a redirect leads. False when it leads nowhere and is the
    /// answer itself.
    fn follow(&mut self, head: &Head) -> Result<bool, String> {
        let Some(to) = headers::get(&head.headers, "location") else {
            return Ok(false);
        };
        // The bytes of the header are read as UTF-8, as servers mean them.
        let bytes: Vec<u8> = to.chars().map(|c| c as u8).collect();
        let to = String::from_utf8(bytes).unwrap_or(to);
        let here = self.here().clone();
        let mut next = Url::parse(&to, Some(&here)).ok_or("the redirect leads nowhere")?;
        if next.fragment.is_none() {
            next.fragment.clone_from(&here.fragment);
        }
        if !matches!(&*next.scheme, "http" | "https") {
            return Err("the redirect leads out of the web".into());
        }
        if self.urls.len() > 20 {
            return Err("there are too many redirects".into());
        }
        let foreign = next.origin() != self.origin;
        if next.has_credentials()
            && (self.kind == Kind::Cors || (self.ask.mode == Mode::Cors && foreign))
        {
            return Err("the redirect holds a name and a password".into());
        }
        let post = self.ask.method == "POST";
        let read_only = matches!(&*self.ask.method, "GET" | "HEAD");
        if (matches!(head.status, 301 | 302) && post) || (head.status == 303 && !read_only) {
            self.ask.method = "GET".into();
            self.ask.body = None;
            for n in [
                "content-encoding",
                "content-language",
                "content-location",
                "content-type",
            ] {
                headers::remove(&mut self.ask.headers, n);
            }
        }
        if next.origin() != here.origin() {
            headers::remove(&mut self.ask.headers, "authorization");
        }
        if let Some(p) = policy::of_answer(&head.headers) {
            self.ask.policy = p;
        }
        self.urls.push(next);
        self.allowed = false;
        Ok(true)
    }
    /// An answer that a script may know nothing of but that it is there.
    fn conceal(&self, kind: Kind, _head: Head) -> Answer {
        let shown = match kind {
            Kind::Opaque => Vec::new(),
            _ => self.addresses(),
        };
        #[cfg_attr(not(feature = "offline"), allow(unused_mut))]
        let mut answer = Answer::hidden(kind, shown);
        #[cfg(feature = "offline")]
        {
            let none = self.ask.method == "HEAD" || matches!(_head.status, 204 | 205 | 304);
            // One that leads nowhere is a page like others.
            let is_page =
                kind == Kind::Opaque || !crate::net::leads_on(_head.status, &_head.headers);
            answer.behind = Some(Box::new(Behind {
                urls: self.addresses(),
                status: _head.status,
                reason: _head.reason,
                headers: _head.headers,
                some: is_page && !none,
            }));
        }
        answer
    }
    fn answer(&self, head: Head) -> Answer {
        if self.kind == Kind::Opaque {
            return self.conceal(Kind::Opaque, head);
        }
        let mut list = head.headers;
        for n in ["set-cookie", "set-cookie2"] {
            headers::remove(&mut list, n);
        }
        if self.kind == Kind::Cors {
            let shown = names(&list, "access-control-expose-headers")
                .ok()
                .flatten()
                .unwrap_or_default();
            let all =
                self.ask.credentials != Credentials::Include && shown.iter().any(|n| n == "*");
            list.retain(|h| {
                all || matches!(
                    &*h.0.to_ascii_lowercase(),
                    "cache-control"
                        | "content-language"
                        | "content-length"
                        | "content-type"
                        | "expires"
                        | "last-modified"
                        | "pragma"
                ) || shown.iter().any(|n| n.eq_ignore_ascii_case(&h.0))
            });
        }
        Answer::new(self.kind, self.addresses(), head.status, &head.reason, list)
    }
    fn body_expected(&self, a: &Answer) -> bool {
        !(self.ask.method == "HEAD" || a.is_hidden() || matches!(a.status, 204 | 205 | 304))
    }
}
/// The address as it goes over the wire.
fn bare(url: &Url) -> String {
    let mut u = url.clone();
    u.username.clear();
    u.password.clear();
    u.fragment = None;
    u.href()
}
/// The first and last byte of a single range, both of them counted.
fn range(value: &str, size: usize) -> Option<(usize, usize)> {
    let value = value.strip_prefix("bytes")?.trim_start_matches([' ', '\t']);
    let value = value.strip_prefix('=')?.trim_start_matches([' ', '\t']);
    let (from, to) = value.split_once('-')?;
    let from = from.trim_end_matches([' ', '\t']);
    let to = to.trim_start_matches([' ', '\t']);
    let number = |s: &str| -> Option<Option<usize>> {
        if s.is_empty() {
            return Some(None);
        }
        let digits = s.bytes().all(|b| b.is_ascii_digit());
        digits.then(|| Some(s.parse().unwrap_or(usize::MAX)))
    };
    let last = size.checked_sub(1)?;
    match (number(from)?, number(to)?) {
        (None, None) | (None, Some(0)) => None,
        (None, Some(n)) => Some((size.saturating_sub(n), last)),
        (Some(a), None) => (a <= last).then_some((a, last)),
        (Some(a), Some(b)) => (a <= b && a <= last).then_some((a, b.min(last))),
    }
}

// ---- On the wire ----

/// What whoever started a load is told.
pub enum News<'a> {
    /// So many bytes of the body have gone out.
    Sent(usize),
    /// The beginning of the answer, and whether a body belongs to it.
    Head(Answer, bool),
    Data(&'a [u8]),
    Done,
    Failed(String),
    /// The page was told to load nothing more.
    Stopped,
}
/// Is told what happens, with the value given at the start.
pub type Tell = fn(&mut Vm, Value, News) -> Res<()>;

/// Tells nobody. Whoever starts a load with this gives `undefined` as the
/// value: that is how one is known that nobody waits for.
pub fn nobody(_: &mut Vm, _: Value, _: News) -> Res<()> {
    Ok(())
}
struct Running {
    /// The window or worker that wants it.
    realm: RealmId,
    load: Load,
    tell: Tell,
    owner: Value,
    /// Its number on the wire while an exchange is going on.
    wire: Option<u64>,
    /// How it went up to the address that it was sent on from.
    led: Option<Box<Trip>>,
    /// What came of it without the network, until it can be told.
    known: Option<Result<Next, String>>,
    answered: bool,
    stopped: bool,
}
/// Roughly how many bytes one takes with its addresses and headers.
const LOAD: usize = 1500;
#[derive(Default)]
pub struct Loads {
    cache: cache::Cache,
    last: u64,
    running: HashMap<u64, Running>,
    on_wire: HashMap<u64, u64>,
    leaves: Vec<Leave>,
    /// `Authorization` headers that sites asked for, by their origin.
    logins: HashMap<String, String>,
    /// The load that is told now that it has failed has done so by the rules,
    /// which are the same the next time.
    refused: bool,
}
impl Loads {
    /// A site is asked for leave again after a request to it has failed.
    fn forget_leave(&mut self, url: &Url) {
        let url = bare(url);
        self.leaves.retain(|l| l.url != url);
    }
}
impl Part for Loads {
    fn weigh(&self) -> usize {
        self.cache.size()
            + self
                .running
                .values()
                .map(|r| {
                    let ready = match &r.known {
                        Some(Ok(Next::Have(_, body))) => body.capacity(),
                        _ => 0,
                    };
                    LOAD + r.load.cache.size() + ready
                })
                .sum::<usize>()
    }
    fn as_any(&self) -> &dyn Any {
        self
    }
    fn as_any_mut(&mut self) -> &mut dyn Any {
        self
    }
    fn trace(&self, m: &mut Marker) {
        for r in self.running.values() {
            m.value(r.owner);
        }
    }
}

/// Starts to load something. `tell` hears of it later, never from in here. The
/// request itself goes out at once, so that the network is not idle while the
/// script goes on.
/// The first exchange for something that a page wants to have early, in the
/// words in which it is asked for later. `kind` is what it is going to be.
pub fn early(vm: &mut Vm, url: Url, across: Option<&str>, kind: &str) -> Option<Exchange> {
    let is_own = url.origin() == crate::handler::page_origin(vm);
    // A film's text is only for its own site, unless another one lends it.
    let usual = match kind == "track" && is_own {
        true => Mode::SameOrigin,
        false => Mode::NoCors,
    };
    let across: Option<Text> = across.map(Text::from);
    let mut ask = Ask::of_element(url, across.as_ref(), usual);
    match kind {
        "font" => (ask.initiator, ask.rank) = ("css", Rank::Font),
        "track" => ask.initiator = "track",
        _ => {}
    }
    match Load::new(vm, ask).next(vm) {
        Ok(Next::Send(mut x)) => {
            // Nobody is there yet to look at the answer.
            x.is_own_affair = false;
            Some(x)
        }
        _ => None,
    }
}
pub fn start(vm: &mut Vm, ask: Ask, tell: Tell, owner: Value) -> u64 {
    let mut load = Load::new(vm, ask);
    let mut wire = None;
    let known = match load.next(vm) {
        Ok(Next::Send(x)) => {
            let x = load.signed(vm, x);
            wire = Some(page(vm).wire.borrow_mut().start(x));
            None
        }
        other => Some(other),
    };
    page(vm).charge(LOAD);
    let realm = vm.realm();
    let loads = page(vm).part::<Loads>();
    loads.last += 1;
    let id = loads.last;
    loads.running.insert(
        id,
        Running {
            realm,
            load,
            tell,
            owner,
            wire,
            led: None,
            known,
            answered: false,
            stopped: false,
        },
    );
    match wire {
        Some(w) => {
            loads.on_wire.insert(w, id);
        }
        None => {
            crate::task::queue(vm, begin, Value::num(id as f64));
        }
    }
    id
}
pub fn cancel(vm: &mut Vm, id: u64) {
    let loads = page(vm).part::<Loads>();
    let Some(r) = loads.running.remove(&id) else {
        return;
    };
    if let Some(w) = r.wire {
        loads.on_wire.remove(&w);
        page(vm).wire.borrow_mut().cancel(w);
    }
}
/// How many more bytes may be sent that are to outlive the page.
pub fn room_to_outlive(vm: &mut Vm) -> usize {
    let all = page(vm).part::<Loads>().running.values();
    let all = all.filter(|r| r.load.is_limited());
    let sum: usize = all
        .map(|r| r.load.ask.body.as_ref().map_or(0, |b| b.len()))
        .sum();
    65536usize.saturating_sub(sum)
}
/// A window or worker goes. What it wanted is let go, but for what is to be sent
/// all the same: that is seen through by the page, as another site may have to
/// be asked for leave first or may send it on.
pub fn window_gone(p: &mut Page, realm: RealmId) {
    if realm == crate::windows::MAIN || p.part_ref::<Loads>().is_none() {
        return;
    }
    hand_over(p, realm, |_| true);
    let loads = p.part::<Loads>();
    loads.running.retain(|_, r| r.realm != realm);
    let running = &loads.running;
    loads.on_wire.retain(|_, id| running.contains_key(id));
}
/// A window may be put aside with all that it has, to be shown again. What it
/// has sent without waiting for an answer does not hold it back from that, and
/// is seen through by the page too.
pub fn window_rests(p: &mut Page, realm: RealmId) {
    if realm != crate::windows::MAIN && p.part_ref::<Loads>().is_some() {
        hand_over(p, realm, |r| r.owner.is_undefined());
    }
}
/// Has the page see to what a window has sent and what is to arrive in any
/// case.
fn hand_over(p: &mut Page, realm: RealmId, is_meant: impl Fn(&Running) -> bool) {
    let mut kept = Vec::new();
    for r in p.part::<Loads>().running.values_mut() {
        if r.realm != realm || !r.load.ask.keepalive || !is_meant(r) {
            continue;
        }
        if let Some(wire) = r.wire {
            (r.tell, r.owner) = (nobody, Value::UNDEFINED);
            (r.realm, r.load.outlives) = (crate::windows::MAIN, true);
            kept.push(wire);
        }
    }
    for wire in kept {
        p.wire.borrow_mut().of_page(wire);
    }
}
/// Whether the load that is being told of its failure could never have been made,
/// or its answer never read, as opposed to one that a line has come to nothing
/// for.
pub fn was_refused(vm: &mut Vm) -> bool {
    page(vm).part::<Loads>().refused
}
fn refuse(vm: &mut Vm, tell: Tell, owner: Value, why: String) -> Res<()> {
    page(vm).part::<Loads>().refused = true;
    let done = tell(vm, owner, News::Failed(why));
    page(vm).part::<Loads>().refused = false;
    done
}
pub fn is_running(vm: &mut Vm, id: u64) -> bool {
    page(vm).part::<Loads>().running.contains_key(&id)
}
fn begin(vm: &mut Vm, id: Value) -> Res<()> {
    let id = vm.to_number(id)? as u64;
    let Some(r) = page(vm).part::<Loads>().running.remove(&id) else {
        return Ok(());
    };
    if r.stopped {
        let (tell, owner) = (r.tell, r.owner);
        vm.root(owner);
        return tell(vm, owner, News::Stopped);
    }
    go_on(vm, id, r)
}
/// Ends every load of the page. Whoever waits for one is told a little later.
pub fn stop_all(vm: &mut Vm) {
    let loads = page(vm).part::<Loads>();
    let wires: Vec<u64> = loads.on_wire.drain().map(|w| w.0).collect();
    let mut ids = Vec::new();
    for (id, r) in &mut loads.running {
        r.wire = None;
        if !std::mem::replace(&mut r.stopped, true) {
            ids.push(*id);
        }
    }
    ids.sort_unstable();
    for w in wires {
        page(vm).wire.borrow_mut().cancel(w);
    }
    for id in ids {
        crate::task::queue(vm, begin, Value::num(id as f64));
    }
}
/// Makes the next exchange of a load that was taken out of the list.
fn go_on(vm: &mut Vm, id: u64, mut r: Running) -> Res<()> {
    let (tell, owner) = (r.tell, r.owner);
    vm.root(owner);
    let next = match r.known.take() {
        Some(next) => next,
        None => r.load.next(vm),
    };
    match next {
        Ok(Next::Send(x)) => {
            let x = r.load.signed(vm, x);
            let wire = page(vm).wire.borrow_mut().start(x);
            if !r.load.asking {
                if let Some(led) = r.led.take() {
                    page(vm).wire.borrow_mut().comes_from(wire, *led);
                }
            }
            r.wire = Some(wire);
            let loads = page(vm).part::<Loads>();
            loads.on_wire.insert(wire, id);
            loads.running.insert(id, r);
            Ok(())
        }
        Ok(Next::Have(answer, body)) => {
            let has_body = r.load.body_expected(&answer);
            // It stays in the list so that it can be canceled in between.
            page(vm).part::<Loads>().running.insert(id, r);
            tell(vm, owner, News::Head(answer, has_body))?;
            if has_body && !body.is_empty() && is_running(vm, id) {
                tell(vm, owner, News::Data(&body))?;
            }
            if page(vm).part::<Loads>().running.remove(&id).is_some() {
                tell(vm, owner, News::Done)?;
            }
            Ok(())
        }
        Err(why) => refuse(vm, tell, owner, why),
    }
}
/// Something arrived. True when it was for a load.
pub fn arrived(vm: &mut Vm, wire: u64, what: &Arrival) -> Res<bool> {
    let loads = page(vm).part::<Loads>();
    let Some(&id) = loads.on_wire.get(&wire) else {
        return Ok(false);
    };
    let Some(r) = loads.running.get_mut(&id) else {
        return Ok(false);
    };
    let (tell, owner) = (r.tell, r.owner);
    let (asking, answered) = (r.load.asking, r.answered);
    vm.root(owner);
    let loads = page(vm).part::<Loads>();
    match what {
        Arrival::Picture(..) => {}
        Arrival::Sent(n) => {
            if !asking {
                tell(vm, owner, News::Sent(*n))?;
            }
        }
        Arrival::Head(head) => {
            let mut r = loads.running.remove(&id).expect("just seen");
            let steps = r.load.urls.len();
            let verdict = if let Some(known) = r.load.revalidated(vm, head) {
                r.known = Some(known.map(|(answer, body)| Next::Have(answer, body)));
                Ok(Verdict::Again)
            } else {
                r.load.heard(vm, head.clone())
            };
            match verdict {
                Ok(Verdict::Again) => {
                    page(vm).part::<Loads>().on_wire.remove(&wire);
                    if r.load.urls.len() > steps {
                        let led = page(vm).wire.borrow_mut().leads_on(wire);
                        r.led = led.map(Box::new);
                    }
                    page(vm).wire.borrow_mut().cancel(wire);
                    r.wire = None;
                    go_on(vm, id, r)?;
                }
                Ok(Verdict::Take(answer)) => {
                    let body = r.load.body_expected(&answer);
                    r.answered = true;
                    page(vm).part::<Loads>().running.insert(id, r);
                    tell(vm, owner, News::Head(answer, body))?;
                }
                Err(why) => {
                    let loads = page(vm).part::<Loads>();
                    loads.on_wire.remove(&wire);
                    loads.forget_leave(r.load.here());
                    let trip = page(vm).wire.borrow_mut().broke(wire).filter(|_| !asking);
                    page(vm).wire.borrow_mut().cancel(wire);
                    if let Some(t) = trip {
                        crate::performance::went(vm, t);
                    }
                    refuse(vm, tell, owner, why)?;
                }
            }
        }
        Arrival::Data(d) => {
            if loads
                .running
                .get_mut(&id)
                .is_some_and(|r| r.load.cache.append(d))
            {
                page(vm).charge(d.len());
            }
            tell(vm, owner, News::Data(d))?;
        }
        Arrival::Done => {
            if let Some(r) = loads.running.remove(&id) {
                r.load.cache.finish(&mut loads.cache);
            }
            loads.on_wire.remove(&wire);
            let news = if answered {
                News::Done
            } else {
                News::Failed("the answer had no beginning".into())
            };
            tell(vm, owner, news)?;
        }
        Arrival::Failed(why) => {
            loads.on_wire.remove(&wire);
            if let Some(r) = loads.running.remove(&id) {
                loads.forget_leave(r.load.here());
            }
            tell(vm, owner, News::Failed(why.clone()))?;
        }
    }
    Ok(true)
}

/// A load that somebody waits for who does not hear of it as it goes on.
pub struct Awaited(Load);
/// What there is of it.
pub enum Stage {
    /// An exchange with this number is under way. What comes of it goes to
    /// [`Awaited::go_on`].
    Under(u64),
    Over(Result<(Answer, Vec<u8>), String>),
}
impl Awaited {
    pub fn start(vm: &mut Vm, ask: Ask) -> (Awaited, Stage) {
        let mut load = Awaited(Load::new(vm, ask));
        let stage = load.next(vm);
        (load, stage)
    }
    fn next(&mut self, vm: &mut Vm) -> Stage {
        match self.0.next(vm) {
            Ok(Next::Have(answer, body)) => Stage::Over(Ok((answer, body))),
            Ok(Next::Send(x)) => {
                let x = self.0.signed(vm, x);
                Stage::Under(page(vm).wire.borrow_mut().start_for_page(x))
            }
            Err(why) => Stage::Over(Err(why)),
        }
    }
    pub fn go_on(&mut self, vm: &mut Vm, got: Result<(Head, Vec<u8>), String>) -> Stage {
        if let Ok((head, _)) = &got {
            if let Some(known) = self.0.revalidated(vm, head) {
                return Stage::Over(known);
            }
        }
        let heard = got.and_then(|(head, body)| Ok((self.0.heard(vm, head)?, body)));
        match heard {
            Err(why) => Stage::Over(Err(why)),
            Ok((Verdict::Again, _)) => self.next(vm),
            Ok((Verdict::Take(answer), body)) => {
                let expected = self.0.body_expected(&answer);
                self.0.keep_whole(vm, &body);
                Stage::Over(Ok((answer, if expected { body } else { Vec::new() })))
            }
        }
    }
}

/// Loads something while everything else stands still, for synchronous
/// requests.
pub fn now(vm: &mut Vm, ask: Ask, limit: Option<Duration>) -> Result<(Answer, Vec<u8>), String> {
    if !page(vm).wire.borrow().can_wait() {
        return Err("the page cannot wait for an answer here".into());
    }
    let end = Instant::now() + limit.unwrap_or(Duration::from_secs(60));
    let mut load = Load::new(vm, ask);
    let mut led = None;
    // No worker has a turn while everything stands still.
    #[cfg(feature = "offline")]
    {
        load.worker = Turn::Over;
    }
    loop {
        match load.next(vm)? {
            Next::Have(answer, body) => return Ok((answer, body)),
            Next::Send(x) => {
                let left = end.saturating_duration_since(Instant::now());
                let wire = page(vm).wire.clone();
                let x = load.signed(vm, x);
                let before = if load.asking { None } else { led.take() };
                let (head, body, trip) = wire.borrow_mut().fetch_now(x, left, before)?;
                let steps = load.urls.len();
                if let Some(known) = load.revalidated(vm, &head) {
                    if let Some(trip) = trip {
                        crate::performance::went(vm, trip);
                    }
                    return known;
                }
                let verdict = load.heard(vm, head)?;
                if load.urls.len() > steps {
                    led = trip;
                } else if let Some(trip) = trip {
                    crate::performance::went(vm, trip);
                }
                if let Verdict::Take(answer) = verdict {
                    let expected = load.body_expected(&answer);
                    load.keep_whole(vm, &body);
                    return Ok((answer, if expected { body } else { Vec::new() }));
                }
            }
        }
    }
}
