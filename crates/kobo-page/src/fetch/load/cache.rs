//! A small in-memory cache of completed, same-origin fetches. No entry is
//! shared between windows. A request we cannot match safely goes on the wire.

use super::{
    bare, headers, page, Credentials, Exchange, Head, Kind, List, Load, Loads, Next, Redirect, Vm,
};
use kobo_js::RealmId;
use std::collections::VecDeque;
use std::rc::Rc;

const BODY: usize = 128 << 10;
const TOTAL: usize = 512 << 10;
const FIELDS: usize = 16 << 10;

#[derive(PartialEq)]
struct Key {
    realm: RealmId,
    url: String,
    credentials: Credentials,
    headers: List,
}

pub(super) struct Entry {
    key: Key,
    head: Head,
    until: f64,
    validate: bool,
    must_revalidate: bool,
    body: Vec<u8>,
}
#[derive(Default)]
pub(super) struct Cache(VecDeque<Rc<Entry>>);

fn fields(list: &List) -> usize {
    list.iter().map(|(n, v)| n.len() + v.len() + 48).sum()
}
impl Entry {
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
        // A varying response might depend on cookies or on headers added by
        // the host, neither of which are visible in the request key.
        if ["vary", "set-cookie", "set-cookie2", "content-range"]
            .iter()
            .any(|n| headers::has(list, n))
        {
            return false;
        }
        let control = headers::get(list, "cache-control")
            .unwrap_or_default()
            .to_ascii_lowercase();
        let mut age = None;
        self.validate = false;
        self.must_revalidate = false;
        for directive in control.split(',').map(str::trim) {
            let (name, value) = directive.split_once('=').unwrap_or((directive, ""));
            match name.trim() {
                "no-store" => return false,
                "no-cache" => self.validate = true,
                "must-revalidate" => self.must_revalidate = true,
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
        self.until = match age {
            Some(seconds) => sent.min(now - already as f64 * 1000.0) + seconds as f64 * 1000.0,
            None => expires.unwrap_or(0.0),
        };
        age.is_some()
            || expires.is_some()
            || headers::has(list, "etag")
            || headers::has(list, "last-modified")
    }
}
impl Cache {
    pub(super) fn size(&self) -> usize {
        self.0.iter().map(|e| e.size()).sum()
    }
    fn put(&mut self, entry: Entry) {
        self.0.retain(|e| e.key != entry.key);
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

impl Load {
    pub(super) fn lookup(
        &mut self,
        vm: &mut Vm,
        request: &mut Exchange,
    ) -> Result<Option<Next>, String> {
        self.cache = State::default();
        if self.kind != Kind::Basic || !self.is_own() || self.origin == "null" {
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
        if ask.initiator != "fetch"
            || ask.method != "GET"
            || ask.cache == "no-store"
            || self.here().has_credentials()
            || self.logged_in
            || ask.body.is_some()
            || request.url.len() + fields(&request.headers) > FIELDS
            || [
                "authorization",
                "range",
                "if-match",
                "if-none-match",
                "if-modified-since",
                "if-unmodified-since",
                "if-range",
                "cookie",
            ]
            .iter()
            .any(|n| headers::has(&request.headers, n))
            || headers::has(&ask.headers, "cache-control")
            || headers::has(&ask.headers, "pragma")
        {
            return Ok(None);
        }
        // Include generated headers (including Referer), except for the
        // cache directives added by reload and no-cache themselves.
        let mut sent = request.headers.clone();
        headers::remove(&mut sent, "cache-control");
        headers::remove(&mut sent, "pragma");
        let key = Key {
            realm: vm.realm(),
            url: request.url.clone(),
            credentials: ask.credentials,
            headers: sent,
        };
        let entry = page(vm)
            .part::<Loads>()
            .cache
            .0
            .iter()
            .find(|e| e.key == key)
            .cloned();
        page(vm).charge(key.url.len() + fields(&key.headers));
        self.cache.key = Some(key);
        let Some(e) = entry.filter(|_| ask.cache != "reload") else {
            return Ok(None);
        };
        let fresh = (vm.clock)() < e.until;
        let stale_ok = matches!(ask.cache, "force-cache" | "only-if-cached") && !e.must_revalidate;
        if !e.validate && ask.cache != "no-cache" && (fresh || stale_ok) {
            if e.head.status != 200 {
                if ask.redirect != Redirect::Follow {
                    return Ok(None);
                }
                if self.follow(&e.head)? {
                    return self.next(vm).map(Some);
                }
                return Ok(None);
            }
            page(vm).charge(e.body.len());
            return Ok(Some(Next::Have(
                self.answer(e.head.clone()),
                e.body.clone(),
            )));
        }
        if e.head.status == 200 {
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
    pub(super) fn revalidated(&mut self, vm: &mut Vm, head: &Head) -> Option<Next> {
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
        for (name, value) in &head.headers {
            if !matches!(
                name.to_ascii_lowercase().as_str(),
                "content-length" | "transfer-encoding" | "connection" | "content-encoding"
            ) {
                headers::put(&mut merged.headers, name, value);
            }
        }
        page(vm).charge(old.body.len() + fields(&merged.headers));
        let result = Next::Have(self.answer(merged.clone()), old.body.clone());
        let mut entry = Entry {
            key,
            head: merged,
            until: 0.0,
            validate: false,
            must_revalidate: false,
            body: old.body.clone(),
        };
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
            || !matches!(head.status, 200 | 301 | 302 | 307 | 308)
        {
            return;
        }
        page(vm).part::<Loads>().cache.0.retain(|e| e.key != key);
        if fields(&head.headers) + head.reason.len() > FIELDS {
            return;
        }
        let mut entry = Entry {
            key,
            head: head.clone(),
            until: 0.0,
            validate: false,
            must_revalidate: false,
            body: Vec::new(),
        };
        if !entry.update(vm) {
            return;
        }
        page(vm).charge(entry.size());
        if head.status == 200 {
            self.cache.receiving = Some(entry);
        } else if headers::has(&head.headers, "location") && self.ask.redirect == Redirect::Follow {
            page(vm).part::<Loads>().cache.put(entry);
        }
    }
}
