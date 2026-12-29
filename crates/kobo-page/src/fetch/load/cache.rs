//! A small in-memory cache of completed fetches. Windows share an entry only
//! below pages of one site. A request we cannot match safely goes on the wire.

use super::{
    bare, headers, page, Answer, Credentials, Exchange, Head, Kind, List, Load, Loads, News, Next,
    Redirect, Vm,
};
use crate::cookies::Owner;
use kobo_js::{Res, Value};
use std::cell::Cell;
use std::collections::VecDeque;
use std::rc::Rc;

const BODY: usize = 128 << 10;
const TOTAL: usize = 512 << 10;
const FIELDS: usize = 16 << 10;

struct Key {
    /// The site in front, and whether a frame of another one is in between.
    around: String,
    url: String,
    credentials: Credentials,
    /// What was asked with, as an answer may name headers that it goes by.
    headers: List,
}
impl Key {
    fn is_for_same(&self, other: &Key) -> bool {
        self.url == other.url
            && self.credentials == other.credentials
            && self.around == other.around
    }
}
/// The piece of a file that an answer holds: its first byte, and the size of the
/// whole.
#[derive(Clone, Copy, PartialEq, Eq)]
struct Piece {
    from: usize,
    of: usize,
}

pub(super) struct Entry {
    key: Key,
    head: Head,
    until: f64,
    validate: bool,
    must_revalidate: bool,
    /// For so long after `until` it may still be shown once, while somebody asks
    /// whether there is a new one.
    grace: f64,
    /// Somebody asks for a new one already.
    renewing: Cell<bool>,
    piece: Option<Piece>,
    body: Vec<u8>,
}
#[derive(Default)]
pub(super) struct Cache(VecDeque<Rc<Entry>>);

fn fields(list: &List) -> usize {
    list.iter().map(|(n, v)| n.len() + v.len() + 48).sum()
}
/// What a range of bytes covers of so many: the first and the one after the last.
fn wanted(range: &str, of: usize) -> Option<(usize, usize)> {
    let (from, last) = super::range(range, of)?;
    Some((from, last + 1))
}
/// Reads `bytes 4-9/10`.
fn piece(head: &Head) -> Option<Piece> {
    let says = headers::get(&head.headers, "content-range")?;
    let (range, of) = says.trim().strip_prefix("bytes")?.trim().split_once('/')?;
    let (from, _) = range.split_once('-')?;
    Some(Piece {
        from: from.trim().parse().ok()?,
        of: of.trim().parse().ok()?,
    })
}
/// Statuses that a server need not say anything about for them to be kept.
fn is_kept_unasked(status: u16) -> bool {
    matches!(
        status,
        200 | 203 | 204 | 206 | 300 | 301 | 308 | 404 | 405 | 410 | 414 | 501
    )
}
/// The names of the headers that an answer goes by. `None` when nobody can tell
/// from the request, as with cookies, which the host adds.
fn varies(list: &List) -> Option<Vec<String>> {
    let all = headers::get(list, "vary").unwrap_or_default();
    let all: Vec<String> = all
        .split(',')
        .map(|n| n.trim().to_ascii_lowercase())
        .filter(|n| !n.is_empty())
        .collect();
    let is_unknown = |n: &String| matches!(&**n, "*" | "cookie" | "authorization");
    (!all.iter().any(is_unknown)).then_some(all)
}
fn is_redirect(head: &Head) -> bool {
    matches!(head.status, 301 | 302 | 303 | 307 | 308) && headers::has(&head.headers, "location")
}
impl Entry {
    fn new(key: Key, head: Head, piece: Option<Piece>, body: Vec<u8>) -> Entry {
        Entry {
            key,
            head,
            until: 0.0,
            validate: false,
            must_revalidate: false,
            grace: 0.0,
            renewing: Cell::new(false),
            piece,
            body,
        }
    }
    /// Whether it answers this request, as far as the server has said by what it
    /// goes.
    fn answers(&self, key: &Key) -> bool {
        let same = |n: &String| headers::get(&self.key.headers, n) == headers::get(&key.headers, n);
        self.key.is_for_same(key)
            && varies(&self.head.headers).is_some_and(|all| all.iter().all(same))
    }
    /// The part of it that somebody asks for, if all of that is here.
    fn cut(&self, range: Option<&str>) -> Option<(Head, Vec<u8>)> {
        let Some(range) = range else {
            return self
                .piece
                .is_none()
                .then(|| (self.head.clone(), self.body.clone()));
        };
        let piece = match self.piece {
            Some(piece) => piece,
            None if self.head.status == 200 => Piece {
                from: 0,
                of: self.body.len(),
            },
            None => return None,
        };
        let mut head = self.head.clone();
        // What was asked for in the same words is given as it came.
        let before = headers::get(&self.key.headers, "range");
        if before.as_deref() == Some(range) {
            return Some((head, self.body.clone()));
        }
        let (from, to) = wanted(range, piece.of)?;
        let at = from.checked_sub(piece.from)?;
        let end = to.checked_sub(piece.from)?.min(self.body.len());
        // A server may be wrong about where its piece ends.
        if to < piece.of && end < to - piece.from {
            return None;
        }
        let body = self.body.get(at..end)?.to_vec();
        head.status = 206;
        head.reason = "Partial Content".into();
        let says = format!("bytes {from}-{}/{}", to - 1, piece.of);
        headers::put(&mut head.headers, "Content-Range", &says);
        headers::put(&mut head.headers, "Content-Length", &body.len().to_string());
        Some((head, body))
    }
    pub(super) fn size(&self) -> usize {
        256 + self.key.url.len()
            + fields(&self.key.headers)
            + fields(&self.head.headers)
            + self.head.reason.len()
            + self.head.url.len()
            + self.body.capacity()
    }
    fn update(&mut self, vm: &Vm) -> bool {
        let list = &self.head.headers;
        let is_for_one = |n| headers::has(list, n);
        if varies(list).is_none() || ["set-cookie", "set-cookie2"].into_iter().any(is_for_one) {
            return false;
        }
        // A piece needs to say which one it is, and nothing else may.
        if (self.head.status == 206) != self.piece.is_some() {
            return false;
        }
        let control = headers::get(list, "cache-control")
            .unwrap_or_default()
            .to_ascii_lowercase();
        let (mut age, mut is_public) = (None, false);
        self.grace = 0.0;
        self.validate = false;
        self.must_revalidate = false;
        for directive in control.split(',').map(str::trim) {
            let (name, value) = directive.split_once('=').unwrap_or((directive, ""));
            match name.trim() {
                "no-store" => return false,
                "no-cache" => self.validate = true,
                "must-revalidate" => self.must_revalidate = true,
                "public" => is_public = true,
                "stale-while-revalidate" => {
                    let seconds = value.trim().trim_matches('"').parse::<u32>();
                    self.grace = f64::from(seconds.unwrap_or(0)) * 1000.0;
                }
                "max-age" => {
                    if age.is_some() {
                        return false;
                    }
                    age = Some(value.trim().trim_matches('"').parse::<u32>().unwrap_or(0));
                }
                _ => {}
            }
        }
        let date = |name| {
            headers::get(list, name)
                .map(|v| kobo_js::date::parse(kobo_js::atom::View::Latin1(v.as_bytes()), &vm.zone))
                .filter(|t| t.is_finite())
        };
        let now = (vm.clock)();
        let sent = date("date").unwrap_or(now);
        let already = headers::get(list, "age")
            .and_then(|s| s.parse::<u32>().ok())
            .unwrap_or(0);
        let expires = date("expires");
        let is_said = age.is_some() || headers::has(list, "expires");
        // Where nobody says how long, what has been the same for a long time is
        // taken to stay so for a tenth of that.
        let guess = || {
            let changed = date("last-modified")?;
            let is_usual = is_kept_unasked(self.head.status) || is_public;
            (!is_said && is_usual).then(|| (sent - changed).max(0.0) / 10.0)
        };
        let start = sent.min(now - already as f64 * 1000.0);
        self.until = match age {
            Some(seconds) => start + seconds as f64 * 1000.0,
            None => expires
                .or_else(|| guess().map(|g| start + g))
                .unwrap_or(0.0),
        };
        is_said
            || is_kept_unasked(self.head.status)
                && (headers::has(list, "etag") || headers::has(list, "last-modified"))
            || self.until > now
    }
}
impl Cache {
    pub(super) fn size(&self) -> usize {
        self.0.iter().map(|e| e.size()).sum()
    }
    fn put(&mut self, entry: Entry) {
        // Of what is for the same request the latest counts. A piece does not
        // take the place of a whole.
        let is_old =
            |e: &Entry| e.answers(&entry.key) && (e.piece.is_some() || entry.piece.is_none());
        self.0.retain(|e| !is_old(e));
        self.0.push_back(Rc::new(entry));
        while self.0.len() > 32 || self.size() > TOTAL {
            self.0.pop_front();
        }
    }
}

#[derive(Default)]
pub(super) struct State {
    key: Option<Key>,
    checking: Option<Rc<Entry>>,
    receiving: Option<Entry>,
}

impl State {
    pub(super) fn size(&self) -> usize {
        self.checking.as_ref().map_or(0, |e| e.size())
            + self.receiving.as_ref().map_or(0, Entry::size)
            + self
                .key
                .as_ref()
                .map_or(0, |k| k.url.len() + fields(&k.headers))
    }
    pub(super) fn append(&mut self, bytes: &[u8]) -> bool {
        let Some(e) = &mut self.receiving else {
            return false;
        };
        if e.body.len() + bytes.len() > BODY {
            self.receiving = None;
            return false;
        }
        e.body.extend_from_slice(bytes);
        true
    }
    pub(super) fn finish(self, cache: &mut Cache) {
        if let Some(e) = self.receiving {
            cache.put(e);
        }
    }
}

/// The site of the page in front of the running window, by which what it fetches
/// is kept.
fn around(vm: &mut Vm) -> String {
    let r = vm.realm();
    let p = page(vm);
    let all = crate::asker::realms_around(p, r);
    let top = all.last().map(|&r| crate::asker::origin(p, r));
    let site = top.and_then(|o| Owner::at(&o)).map(|o| o.site());
    let mark = if crate::asker::is_stranger(p, r) {
        "^"
    } else {
        ""
    };
    site.unwrap_or_default() + mark
}
/// Nobody waits for a new one that is asked for in place of an old one.
fn nobody(_: &mut Vm, _: Value, _: News) -> Res<()> {
    Ok(())
}
/// Headers by which a script asks about what it keeps itself.
const OWN: &[&str] = &[
    "authorization",
    "if-match",
    "if-none-match",
    "if-modified-since",
    "if-unmodified-since",
    "if-range",
    "cookie",
];

impl Load {
    pub(super) fn lookup(
        &mut self,
        vm: &mut Vm,
        request: &mut Exchange,
    ) -> Result<Option<Next>, String> {
        self.cache = State::default();
        if !matches!(self.kind, Kind::Basic | Kind::Cors) || self.origin == "null" {
            return Ok(None);
        }
        let ask = &self.ask;
        if !matches!(ask.method.as_str(), "GET" | "HEAD" | "OPTIONS") {
            page(vm)
                .part::<Loads>()
                .cache
                .0
                .retain(|e| e.key.url != request.url);
            return Ok(None);
        }
        let list = &request.headers;
        if !matches!(ask.initiator, "fetch" | "xmlhttprequest")
            || ask.method != "GET"
            || ask.cache == "no-store"
            || self.here().has_credentials()
            || self.logged_in
            || ask.body.is_some()
            || request.url.len() + fields(list) > FIELDS
            || OWN.iter().any(|n| headers::has(list, n))
            || headers::has(&ask.headers, "cache-control")
            || headers::has(&ask.headers, "pragma")
        {
            return Ok(None);
        }
        // Without the cache directives added by reload and no-cache themselves.
        let mut sent = list.clone();
        headers::remove(&mut sent, "cache-control");
        headers::remove(&mut sent, "pragma");
        let key = Key {
            around: around(vm),
            url: request.url.clone(),
            credentials: ask.credentials,
            headers: sent,
        };
        let range = headers::get(&key.headers, "range");
        let all = &page(vm).part::<Loads>().cache.0;
        let found = all.iter().filter(|e| e.answers(&key));
        // The whole may have been kept beside a piece.
        let has_it = |e: &Entry| range.is_some() && e.cut(range.as_deref()).is_some();
        let found = found.max_by_key(|e| (has_it(e), e.piece.is_none()));
        let entry = found.cloned();
        page(vm).charge(key.url.len() + fields(&key.headers));
        self.cache.key = Some(key);
        let Some(e) = entry.filter(|_| ask.cache != "reload") else {
            return Ok(None);
        };
        let now = (vm.clock)();
        let fresh = now < e.until;
        let is_late = !fresh && now < e.until + e.grace && ask.cache == "default";
        let stale_ok = matches!(ask.cache, "force-cache" | "only-if-cached") || is_late;
        let stale_ok = stale_ok && !e.must_revalidate;
        if !e.validate && ask.cache != "no-cache" && (fresh || stale_ok) {
            // It may have been given to another page of the site only.
            if self.kind == Kind::Cors && self.check(&e.head.headers).is_err() {
                return Ok(None);
            }
            if is_redirect(&e.head) {
                if ask.redirect != Redirect::Follow {
                    return Ok(None);
                }
                if self.follow(&e.head)? {
                    return self.next(vm).map(Some);
                }
                return Ok(None);
            }
            let Some((head, body)) = e.cut(range.as_deref()) else {
                return Ok(None);
            };
            if !fresh && is_late && !e.renewing.replace(true) {
                let mut again = self.ask.clone();
                (again.cache, again.keepalive) = ("no-cache", false);
                again.url = self.here().clone();
                super::start(vm, again, nobody, Value::UNDEFINED);
            }
            page(vm).charge(body.len());
            let as_sent = Exchange {
                from: self.origin.clone(),
                ..request.clone()
            };
            let mut wire = page(vm).wire.borrow_mut();
            let trip = wire.was_at_hand(&as_sent, &head, body.len());
            drop(wire);
            if let Some(trip) = trip {
                crate::performance::went(vm, trip);
            }
            return Ok(Some(Next::Have(self.answer(head), body)));
        }
        if !is_redirect(&e.head) && range.is_none() && e.piece.is_none() {
            for (header, condition) in [
                ("etag", "If-None-Match"),
                ("last-modified", "If-Modified-Since"),
            ] {
                if let Some(value) = headers::get(&e.head.headers, header) {
                    request.headers.push((condition.into(), value));
                    self.cache.checking = Some(e);
                    break;
                }
            }
        }
        Ok(None)
    }

    /// Only validators we added ourselves turn a 304 into a stored response.
    /// Another site may have changed its mind meanwhile about who may read it.
    pub(super) fn revalidated(
        &mut self,
        vm: &mut Vm,
        head: &Head,
    ) -> Option<Result<(Answer, Vec<u8>), String>> {
        if head.status != 304 || head.headers.iter().any(|h| !headers::is_value(&h.1)) {
            return None;
        }
        let old = self.cache.checking.take()?;
        let key = self.cache.key.take()?;
        if head.url != key.url {
            return None;
        }
        if let (Some(a), Some(b)) = (
            headers::get(&old.head.headers, "etag"),
            headers::get(&head.headers, "etag"),
        ) {
            if a.trim_start_matches("W/") != b.trim_start_matches("W/") {
                return None;
            }
        }
        let mut merged = old.head.clone();
        let is_of_old = |name: &str| {
            matches!(
                name.to_ascii_lowercase().as_str(),
                "content-length" | "transfer-encoding" | "connection" | "content-encoding"
            )
        };
        let new = head.headers.iter().filter(|h| !is_of_old(&h.0));
        let new: List = new.cloned().collect();
        for (name, _) in &new {
            headers::remove(&mut merged.headers, name);
        }
        merged.headers.extend(new);
        page(vm).charge(old.body.len() + fields(&merged.headers));
        let allowed = match self.kind {
            Kind::Cors => self.check(&merged.headers),
            _ => Ok(()),
        };
        let result = allowed.map(|()| (self.answer(merged.clone()), old.body.clone()));
        let mut entry = Entry::new(key, merged, None, old.body.clone());
        let keep = entry.update(vm);
        let cache = &mut page(vm).part::<Loads>().cache;
        // A simultaneous replacement takes precedence over the old validator.
        if cache.0.iter().any(|e| Rc::ptr_eq(e, &old)) {
            cache.0.retain(|e| !Rc::ptr_eq(e, &old));
            if keep {
                cache.put(entry);
            }
        }
        Some(result)
    }

    pub(super) fn remember(&mut self, vm: &mut Vm, head: &Head) {
        self.cache.checking = None;
        let Some(key) = self.cache.key.take() else {
            return;
        };
        if head.url != key.url
            || bare(self.here()) != key.url
            || matches!(head.status, 0..=199 | 304 | 401 | 407)
        {
            return;
        }
        let is_piece = head.status == 206;
        let old = &mut page(vm).part::<Loads>().cache.0;
        old.retain(|e| !e.answers(&key) || is_piece && e.piece.is_none());
        if fields(&head.headers) + head.reason.len() > FIELDS {
            return;
        }
        let mut entry = Entry::new(
            key,
            head.clone(),
            piece(head).filter(|_| is_piece),
            Vec::new(),
        );
        if !entry.update(vm) {
            return;
        }
        page(vm).charge(entry.size());
        if !is_redirect(head) {
            self.cache.receiving = Some(entry);
        } else if self.ask.redirect == Redirect::Follow {
            page(vm).part::<Loads>().cache.put(entry);
        }
    }
    /// Keeps the body of an answer that came as a whole.
    pub(super) fn keep_whole(&mut self, vm: &mut Vm, body: &[u8]) {
        if self.cache.append(body) {
            page(vm).charge(body.len());
        }
        let state = std::mem::take(&mut self.cache);
        state.finish(&mut page(vm).part::<Loads>().cache);
    }
}
