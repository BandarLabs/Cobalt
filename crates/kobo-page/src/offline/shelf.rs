//! What is in the caches of an origin, without any script: requests and the
//! answers they had, in the order in which they were put there.
//!
//! The program around the page keeps each cache as it keeps a database, so it
//! needs to know nothing new. The names of those begin with [`PREFIX`], which
//! no database of a page may. Where it keeps them the bodies are left to it.

use crate::cloning::bytes::{In, Out};
use crate::error::quota_error;
use crate::fetch::headers::{self, List};
use crate::fetch::load::{Answer, Behind, Kind, Referrer};
use crate::fetch::request::{Cause, CACHES, CREDENTIAL_MODES, MODES, REDIRECTS};
use crate::idb::quota;
use crate::net::Mode;
use crate::page::{page, Part};
use crate::shell::{shell, Change, Kept};
use kobo_dom::Text;
use kobo_js::{Res, Vm};
use std::any::Any;
use std::cell::RefCell;
use std::collections::HashMap;
use std::hash::{BuildHasher, RandomState};
use std::rc::Rc;
use std::sync::Arc;

/// What the names begin with under which the program keeps what is here.
pub const PREFIX: &str = "\0offline ";
/// What an entry takes beside its texts and its body.
const ENTRY: usize = 200;

/// A request as it is kept. Its method is always `GET`.
#[derive(Clone, Debug)]
pub struct Asked {
    pub url: String,
    pub headers: List,
    pub mode: Mode,
    pub credentials: crate::fetch::load::Credentials,
    pub cache: &'static str,
    pub redirect: crate::fetch::load::Redirect,
    pub referrer: Referrer,
    pub policy: &'static str,
    pub integrity: String,
    pub keepalive: bool,
    pub cause: Cause,
}
pub type Bytes = Arc<Vec<u8>>;

struct Entry {
    id: u32,
    asked: Asked,
    answer: Answer,
    /// Whether the answer has a body, and that unless the program has it.
    some: bool,
    body: Option<Bytes>,
    size: usize,
}
pub struct Cache {
    origin: String,
    name: Text,
    /// What the program knows it as.
    kept_as: Text,
    loaded: bool,
    /// It was deleted. Whoever has it still can go on with it.
    gone: bool,
    entries: Vec<Entry>,
    next: u32,
    used: usize,
}
/// A cache, which a script may have in its hands after it was deleted.
pub type Shared = Rc<RefCell<Cache>>;

/// How entries are to be compared with a request.
#[derive(Clone, Copy, Default)]
pub struct Loosely {
    pub method: bool,
    pub search: bool,
    pub vary: bool,
}
/// What a request is looked up by.
pub struct Wanted {
    pub url: String,
    pub headers: List,
}

#[derive(Default)]
struct Shelves {
    all: Vec<Shared>,
    /// The origins whose caches the program has named, with what else it keeps
    /// for them here.
    known: Vec<Site>,
    /// Numbers for the names under which caches are kept.
    next: u32,
    /// What makes the count of hidden answers one that nobody can foretell.
    salt: RandomState,
}
struct Site {
    origin: String,
    others: Vec<(Text, Vec<u8>)>,
}
impl Part for Shelves {
    fn as_any(&self) -> &dyn Any {
        self
    }
    fn as_any_mut(&mut self) -> &mut dyn Any {
        self
    }
    fn weigh(&self) -> usize {
        let of = |c: &Shared| {
            let c = c.borrow();
            let here = |e: &Entry| {
                e.size
                    .min(ENTRY * 4 + e.body.as_ref().map_or(0, |b| b.len()))
            };
            300 + c.entries.iter().map(here).sum::<usize>()
        };
        self.all.iter().map(of).sum()
    }
}
fn shelves(vm: &mut Vm) -> &mut Shelves {
    page(vm).part::<Shelves>()
}

// ---- Which caches there are ----

/// Takes what the program keeps for an origin beside its databases. Asked for
/// once.
pub fn learn(vm: &mut Vm, origin: &str, kept: Vec<(Text, Vec<u8>)>) {
    if shelves(vm).known.iter().any(|s| s.origin == origin) {
        return;
    }
    let mut others = Vec::new();
    let mut found = Vec::new();
    for (name, plan) in kept {
        let words = name.to_str();
        let id = words
            .strip_prefix(PREFIX)
            .and_then(|w| w.strip_prefix("cache "));
        let Some(id) = id.and_then(|n| n.parse::<u32>().ok()) else {
            others.push((name, plan));
            continue;
        };
        let mut i = In(&plan);
        let read = (|| Some((i.text()?, i.count()?, u32::try_from(i.count()?).ok()?)))();
        let Some((title, used, next)) = read else {
            continue;
        };
        found.push((id, title, used, next, name));
    }
    // The program may name them in any order, and a script sees that of when
    // they were made.
    found.sort_by_key(|f| f.0);
    let s = shelves(vm);
    for (id, name, used, next, kept_as) in found {
        s.next = s.next.max(id.saturating_add(1));
        s.all.push(Rc::new(RefCell::new(Cache {
            origin: origin.into(),
            name,
            kept_as,
            loaded: false,
            gone: false,
            entries: Vec::new(),
            next,
            used,
        })));
    }
    s.known.push(Site {
        origin: origin.into(),
        others,
    });
}
/// Asks the program for what it keeps for an origin, unless that is known.
pub fn know(vm: &mut Vm, origin: &str) {
    if !shelves(vm).known.iter().any(|s| s.origin == origin) {
        crate::idb::know(vm, origin);
    }
}
/// Something else that is kept for an origin here, given once.
pub fn take_other(vm: &mut Vm, origin: &str, name: &str) -> Option<Vec<u8>> {
    know(vm, origin);
    let site = shelves(vm).known.iter_mut().find(|s| s.origin == origin)?;
    let i = site.others.iter().position(|o| o.0.eq_str(name))?;
    Some(site.others.swap_remove(i).1)
}
/// The caches of an origin, the oldest first.
pub fn all(vm: &mut Vm, origin: &str) -> Vec<Shared> {
    know(vm, origin);
    let of = |c: &&Shared| c.borrow().origin == origin;
    shelves(vm).all.iter().filter(of).cloned().collect()
}
pub fn name(c: &Shared) -> Text {
    c.borrow().name.clone()
}
pub fn find(vm: &mut Vm, origin: &str, name: &Text) -> Option<Shared> {
    let all = all(vm, origin);
    all.into_iter().find(|c| c.borrow().name == *name)
}
/// How much of what an origin may keep its caches take, with its workers.
pub fn used(vm: &mut Vm, origin: &str) -> usize {
    let all = all(vm, origin);
    let caches: usize = all.iter().map(|c| c.borrow().used).sum();
    caches + super::registry::used(page(vm), origin)
}
fn room(vm: &mut Vm, origin: &str) -> usize {
    let taken = used(vm, origin) + crate::idb::used(vm, origin);
    quota(vm).saturating_sub(taken)
}
fn full(vm: &mut Vm, wanted: usize) -> kobo_js::Throw {
    let message = "There is no room for this in what the site may keep.";
    let quota = quota(vm) as f64;
    quota_error(vm, message, quota, wanted as f64)
}

impl Cache {
    fn plan(&self, used: usize) -> Vec<u8> {
        let mut o = Out::default();
        o.text(&self.name);
        o.count(used);
        o.count(self.next as usize);
        o.0
    }
}
/// The cache with a name, made now if there is none.
pub fn open(vm: &mut Vm, origin: &str, name: Text) -> Res<Shared> {
    if let Some(c) = find(vm, origin, &name) {
        return Ok(c);
    }
    let size = ENTRY + name.bytes();
    if room(vm, origin) < size {
        return Err(full(vm, size));
    }
    let s = shelves(vm);
    let id = s.next;
    s.next = s.next.saturating_add(1);
    let c = Cache {
        origin: origin.into(),
        name,
        kept_as: Text::from(format!("{PREFIX}cache {id}").as_str()),
        loaded: true,
        gone: false,
        entries: Vec::new(),
        next: 0,
        used: size,
    };
    let plan = c.plan(size);
    if shell(vm).keep(origin, &c.kept_as, &[Change::Plan(&plan)]) == Kept::Full {
        return Err(full(vm, size));
    }
    let c = Rc::new(RefCell::new(c));
    shelves(vm).all.push(c.clone());
    page(vm).charge(300);
    Ok(c)
}
/// Takes a cache away. False when there is none with this name.
pub fn delete(vm: &mut Vm, origin: &str, name: &Text) -> bool {
    let Some(c) = find(vm, origin, name) else {
        return false;
    };
    shelves(vm).all.retain(|x| !Rc::ptr_eq(x, &c));
    if Rc::strong_count(&c) > 1 {
        // Some script has it, and what is in it must not vanish from its hands.
        load(vm, &c);
        let count = c.borrow().entries.len();
        for at in 0..count {
            let body = body(vm, &c, at);
            c.borrow_mut().entries[at].body = body;
        }
    }
    let kept_as = c.borrow().kept_as.clone();
    c.borrow_mut().gone = true;
    shell(vm).keep(origin, &kept_as, &[Change::Gone]);
    true
}

// ---- What is in one ----

fn load(vm: &mut Vm, c: &Shared) {
    if std::mem::replace(&mut c.borrow_mut().loaded, true) {
        return;
    }
    let (origin, name) = {
        let c = c.borrow();
        (c.origin.clone(), c.kept_as.clone())
    };
    let heads = shell(vm).records(&origin, &name);
    let mut entries: Vec<Entry> = heads.iter().filter_map(|h| Entry::read(&h.1)).collect();
    entries.sort_by_key(|e| e.id);
    let size = entries.len() * ENTRY * 4;
    c.borrow_mut().entries = entries;
    page(vm).charge(size);
}
/// The entries that fit a request, by their places. Without a request that is
/// all of them.
pub fn matching(vm: &mut Vm, c: &Shared, want: Option<&Wanted>, how: Loosely) -> Vec<usize> {
    load(vm, c);
    let c = c.borrow();
    let all = c.entries.iter().enumerate();
    all.filter(|(_, e)| want.is_none_or(|w| fits(&e.asked, &e.answer, w, how)))
        .map(|(i, _)| i)
        .collect()
}
/// The first of them.
pub fn first(vm: &mut Vm, c: &Shared, want: &Wanted, how: Loosely) -> Option<usize> {
    load(vm, c);
    let c = c.borrow();
    let mut all = c.entries.iter();
    all.position(|e| fits(&e.asked, &e.answer, want, how))
}
pub fn asked(c: &Shared, at: usize) -> Option<Asked> {
    c.borrow().entries.get(at).map(|e| e.asked.clone())
}
/// An answer with its body, or `None` when the program has lost that.
pub fn answer(vm: &mut Vm, c: &Shared, at: usize) -> Option<(Answer, Option<Bytes>)> {
    let some = c.borrow().entries.get(at)?.some;
    let body = match some {
        true => Some(body(vm, c, at)?),
        false => None,
    };
    let answer = c.borrow().entries.get(at)?.answer.clone();
    Some((answer, body))
}
fn body(vm: &mut Vm, c: &Shared, at: usize) -> Option<Bytes> {
    let (origin, name, id) = {
        let c = c.borrow();
        let e = c.entries.get(at)?;
        if e.body.is_some() || !e.some {
            return e.body.clone();
        }
        (c.origin.clone(), c.kept_as.clone(), e.id)
    };
    let body = shell(vm).record(&origin, &name, 0, &id.to_be_bytes())?;
    Some(Arc::new(body))
}

/// The address without its fragment, and without what follows `?` if that is
/// not to count.
fn part(url: &str, no_search: bool) -> &str {
    let end = url.find('#').unwrap_or(url.len());
    let url = &url[..end];
    match no_search {
        true => url.find('?').map_or(url, |i| &url[..i]),
        false => url,
    }
}
fn fits(asked: &Asked, answer: &Answer, want: &Wanted, how: Loosely) -> bool {
    part(&asked.url, how.search) == part(&want.url, how.search)
        && (how.vary || varies_as(&answer.headers, &asked.headers, &want.headers))
}
/// The names in `Vary`.
pub fn vary(list: &List) -> Vec<String> {
    let all = headers::get(list, "vary").unwrap_or_default();
    let all = all.split(',').map(|n| headers::trim(n).to_string());
    all.filter(|n| !n.is_empty()).collect()
}
/// Whether an answer is one for two requests, going by the headers that it says
/// it depends on.
fn varies_as(answer: &List, a: &List, b: &List) -> bool {
    let same = |n: &String| n != "*" && headers::get(a, n) == headers::get(b, n);
    vary(answer).iter().all(same)
}

/// What is put into a cache: a request, its answer and that one's body.
pub type New = (Asked, Answer, Option<Bytes>);
/// Whether two of these would take the same place in a cache.
pub fn has_doubles(all: &[New]) -> bool {
    let mut by_url: HashMap<&str, Vec<&New>> = HashMap::new();
    for new in all {
        let same = by_url.entry(part(&new.0.url, false)).or_default();
        // The later one is looked up among the earlier, by what those say.
        let is_double = |old: &&New| varies_as(&old.1.headers, &old.0.headers, &new.0.headers);
        if same.iter().any(is_double) {
            return true;
        }
        same.push(new);
    }
    false
}
/// Puts answers into a cache, each in the place of what fits its request.
/// Either all of them are there afterwards or none.
pub fn put(vm: &mut Vm, c: &Shared, new: Vec<New>) -> Res<()> {
    load(vm, c);
    let mut entries = Vec::with_capacity(new.len());
    let mut replaced: Vec<usize> = Vec::new();
    let next = c.borrow().next;
    for (at, (asked, answer, body)) in new.into_iter().enumerate() {
        let want = Wanted {
            url: asked.url.clone(),
            headers: asked.headers.clone(),
        };
        replaced.extend(matching(vm, c, Some(&want), Loosely::default()));
        let mut e = Entry {
            id: next.saturating_add(at as u32),
            some: body.is_some(),
            size: 0,
            asked,
            answer,
            body,
        };
        e.size = e.weigh(vm);
        entries.push(e);
    }
    replaced.sort_unstable();
    replaced.dedup();
    let (origin, name, gone) = {
        let c = c.borrow();
        (c.origin.clone(), c.kept_as.clone(), c.gone)
    };
    let sum = |all: &[Entry]| all.iter().map(|e| e.size).sum::<usize>();
    let more = sum(&entries);
    let less: usize = {
        let c = c.borrow();
        replaced.iter().map(|&i| c.entries[i].size).sum()
    };
    let room = room(vm, &origin);
    if more > room.saturating_add(less) {
        return Err(full(vm, more));
    }
    let used = (c.borrow().used.saturating_sub(less)).saturating_add(more);
    c.borrow_mut().next = next.saturating_add(entries.len() as u32);
    if !gone {
        let plan = c.borrow().plan(used);
        let old: Vec<_> = {
            let c = c.borrow();
            let id = |&i: &usize| c.entries[i].id.to_be_bytes();
            replaced.iter().map(id).collect()
        };
        let heads: Vec<_> = entries
            .iter()
            .map(|e| (e.id.to_be_bytes(), e.write()))
            .collect();
        let mut changes = vec![Change::Plan(&plan)];
        changes.extend(old.iter().map(|k| Change::RecordGone { store: 0, key: k }));
        for (e, (key, head)) in entries.iter().zip(&heads) {
            changes.push(Change::Record {
                store: 0,
                key,
                head,
                value: Some(e.body.as_ref().map_or(&[], |b| b.as_slice())),
            });
        }
        match shell(vm).keep(&origin, &name, &changes) {
            Kept::Full => return Err(full(vm, more)),
            Kept::Yes => entries.iter_mut().for_each(|e| e.body = None),
            Kept::No => {}
        }
    }
    let here = entries.iter().filter_map(|e| e.body.as_ref());
    let here: usize = here.map(|b| b.len()).sum();
    let count = entries.len();
    let mut c = c.borrow_mut();
    let mut at = 0;
    c.entries.retain(|_| {
        at += 1;
        replaced.binary_search(&(at - 1)).is_err()
    });
    c.entries.extend(entries);
    c.used = used;
    page(vm).charge(here + count * ENTRY * 4);
    Ok(())
}
/// Takes out what fits a request. False when nothing does.
pub fn remove(vm: &mut Vm, c: &Shared, want: &Wanted, how: Loosely) -> bool {
    let found = matching(vm, c, Some(want), how);
    if found.is_empty() {
        return false;
    }
    let (origin, name, gone, ids, less) = {
        let c = c.borrow();
        let of = |&i: &usize| c.entries[i].id.to_be_bytes();
        let ids: Vec<_> = found.iter().map(of).collect();
        let less: usize = found.iter().map(|&i| c.entries[i].size).sum();
        (c.origin.clone(), c.kept_as.clone(), c.gone, ids, less)
    };
    let used = c.borrow().used.saturating_sub(less);
    if !gone {
        let plan = c.borrow().plan(used);
        let mut changes = vec![Change::Plan(&plan)];
        changes.extend(ids.iter().map(|k| Change::RecordGone { store: 0, key: k }));
        shell(vm).keep(&origin, &name, &changes);
    }
    let mut c = c.borrow_mut();
    c.used = used;
    let mut at = 0;
    c.entries.retain(|_| {
        at += 1;
        found.binary_search(&(at - 1)).is_err()
    });
    true
}

// ---- As bytes ----

fn write_list(o: &mut Out, list: &List) {
    o.count(list.len());
    for (n, v) in list {
        o.bytes(n.as_bytes());
        o.bytes(v.as_bytes());
    }
}
fn read_string(i: &mut In) -> Option<String> {
    String::from_utf8(i.bytes()?.to_vec()).ok()
}
fn read_list(i: &mut In) -> Option<List> {
    i.list(|i| Some((read_string(i)?, read_string(i)?)))
}
fn write_strings(o: &mut Out, all: &[String]) {
    o.count(all.len());
    all.iter().for_each(|s| o.bytes(s.as_bytes()));
}
/// One of a few words, by its place among them.
fn place<T: PartialEq>(all: &[(&'static str, T)], v: &T) -> u8 {
    all.iter().position(|x| x.1 == *v).unwrap_or(0) as u8
}
fn at<T: Copy>(all: &[(&'static str, T)], i: Option<u8>) -> Option<T> {
    all.get(usize::from(i?)).map(|x| x.1)
}
const KINDS: &[(&str, Kind)] = &[
    ("basic", Kind::Basic),
    ("cors", Kind::Cors),
    ("default", Kind::Default),
    ("error", Kind::Error),
    ("opaque", Kind::Opaque),
    ("opaqueredirect", Kind::OpaqueRedirect),
];
/// What a request can be for.
pub const DESTS: &[&str] = &[
    "",
    "audio",
    "audioworklet",
    "document",
    "embed",
    "font",
    "frame",
    "iframe",
    "image",
    "json",
    "manifest",
    "object",
    "paintworklet",
    "report",
    "script",
    "serviceworker",
    "sharedworker",
    "style",
    "track",
    "video",
    "worker",
    "xslt",
];
fn word(all: &[&'static str], i: Option<u8>) -> Option<&'static str> {
    all.get(usize::from(i?)).copied()
}
fn index(all: &[&str], v: &str) -> u8 {
    all.iter().position(|x| *x == v).unwrap_or(0) as u8
}
impl Asked {
    pub fn write(&self, o: &mut Out) {
        o.bytes(self.url.as_bytes());
        write_list(o, &self.headers);
        o.byte(place(MODES, &self.mode));
        o.byte(place(CREDENTIAL_MODES, &self.credentials));
        o.byte(place(CACHES, &self.cache));
        o.byte(place(REDIRECTS, &self.redirect));
        match &self.referrer {
            Referrer::None => o.byte(0),
            Referrer::Client => o.byte(1),
            Referrer::Url(u) => {
                o.byte(2);
                o.bytes(u.as_bytes());
            }
        }
        o.byte(index(crate::fetch::policy::NAMES, self.policy));
        o.bytes(self.integrity.as_bytes());
        o.byte(u8::from(self.keepalive));
        o.byte(index(DESTS, self.cause.dest));
        o.byte(u8::from(self.cause.reload));
        o.byte(u8::from(self.cause.history));
    }
    pub fn read(i: &mut In) -> Option<Asked> {
        Some(Asked {
            url: read_string(i)?,
            headers: read_list(i)?,
            mode: at(MODES, i.byte())?,
            credentials: at(CREDENTIAL_MODES, i.byte())?,
            cache: at(CACHES, i.byte())?,
            redirect: at(REDIRECTS, i.byte())?,
            referrer: match i.byte()? {
                0 => Referrer::None,
                1 => Referrer::Client,
                _ => Referrer::Url(read_string(i)?),
            },
            policy: word(crate::fetch::policy::NAMES, i.byte())?,
            integrity: read_string(i)?,
            keepalive: i.byte()? != 0,
            cause: Cause {
                dest: word(DESTS, i.byte())?,
                reload: i.byte()? != 0,
                history: i.byte()? != 0,
                ..Cause::default()
            },
        })
    }
}
pub fn write_answer(o: &mut Out, a: &Answer) {
    o.byte(place(KINDS, &a.kind));
    write_strings(o, &a.urls);
    o.count(usize::from(a.status));
    o.bytes(a.reason.as_bytes());
    write_list(o, &a.headers);
    o.byte(u8::from(a.behind.is_some()));
    if let Some(b) = &a.behind {
        write_strings(o, &b.urls);
        o.count(usize::from(b.status));
        o.bytes(b.reason.as_bytes());
        write_list(o, &b.headers);
        o.byte(u8::from(b.some));
    }
}
pub fn read_answer(i: &mut In) -> Option<Answer> {
    let kind = at(KINDS, i.byte())?;
    let urls = i.list(read_string)?;
    let status = u16::try_from(i.count()?).ok()?;
    let reason = read_string(i)?;
    let headers = read_list(i)?;
    let mut a = Answer::new(kind, urls, status, &reason, headers);
    if i.byte()? != 0 {
        a.behind = Some(Box::new(Behind {
            urls: i.list(read_string)?,
            status: u16::try_from(i.count()?).ok()?,
            reason: read_string(i)?,
            headers: read_list(i)?,
            some: i.byte()? != 0,
        }));
    }
    // Whatever has happened to it on the way, one that is hidden stays so.
    if a.is_hidden() != a.behind.is_some() {
        return None;
    }
    Some(a)
}
impl Entry {
    fn write(&self) -> Vec<u8> {
        let mut o = Out::default();
        o.count(self.id as usize);
        o.count(self.size);
        o.byte(u8::from(self.some));
        self.asked.write(&mut o);
        write_answer(&mut o, &self.answer);
        o.0
    }
    fn read(bytes: &[u8]) -> Option<Entry> {
        let mut i = In(bytes);
        Some(Entry {
            id: u32::try_from(i.count()?).ok()?,
            size: i.count()?,
            some: i.byte()? != 0,
            asked: Asked::read(&mut i)?,
            answer: read_answer(&mut i)?,
            body: None,
        })
    }
    /// What it counts for. An answer of another site counts for more than it
    /// takes, by an amount that nobody can foretell, as a page could learn from
    /// what is left how long it is.
    fn weigh(&self, vm: &mut Vm) -> usize {
        let list = |l: &List| l.iter().map(|h| h.0.len() + h.1.len() + 8).sum::<usize>();
        let body = self.body.as_ref().map_or(0, |b| b.len());
        let own = ENTRY + self.asked.url.len() + list(&self.asked.headers);
        let own = own + list(&self.answer.headers) + body;
        let Some(b) = &self.answer.behind else {
            return own;
        };
        let url = b.urls.last().map_or("", String::as_str);
        let noise = shelves(vm).salt.hash_one(url);
        (own + list(&b.headers)).next_multiple_of(4096) + (noise % (256 << 10)) as usize
    }
}
