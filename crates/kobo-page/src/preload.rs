//! What a page asks to have fetched before it needs it: a `link` that says
//! `preload`, `modulepreload` or `prefetch`, and the same in the `Link` header
//! of its answer.
//!
//! What is preloaded lies on the [wire](crate::net::Wire::start_early) until
//! something of the page asks for it in the same words, and so whoever uses it
//! knows nothing of all this.

use crate::csp::What;
use crate::event::{fire, Target, QUIET};
use crate::modules::Type;
use crate::net::{Arrival, Early, Rank, Request};
use crate::page::{page, Part};
use crate::url::Url;
use crate::windows::realm_around;
use kobo_dom::{LocalName, NodeId, Text};
use kobo_js::{Res, Value, Vm};
use std::any::Any;
use std::collections::{HashMap, HashSet};

#[derive(Clone, Copy, PartialEq, Eq)]
enum How {
    /// For this page and soon.
    Preload,
    /// The same for a module, which goes to where the others are.
    Module,
    /// For the page that comes after this one.
    Prefetch,
}
/// What a link says, wherever that stands.
#[derive(Clone, PartialEq)]
struct Wish {
    how: How,
    /// In full, and the one picture where several are named.
    url: String,
    /// What it is going to be, in small letters.
    kind: String,
    across: Option<String>,
    integrity: String,
    policy: &'static str,
    /// Several files were named.
    is_choice: bool,
    /// Of a header. An element has its own.
    nonce: String,
}
impl Wish {
    /// Whether nothing has to be fetched for this one after the other. For the
    /// page that comes next, only another address is another file: how it is
    /// asked for is up to that page.
    fn is_met_by(&self, old: &Wish) -> bool {
        let is_later = self.how == How::Prefetch && old.how == How::Prefetch;
        self == old || is_later && self.url == old.url
    }
}
struct Waiting {
    n: NodeId,
    integrity: String,
}

#[derive(Default)]
pub struct Preloads {
    /// Who wants to hear of a request.
    waiting: HashMap<u64, Vec<Waiting>>,
    /// The same for the modules that are fetched for all.
    modules: Vec<(String, Type, NodeId)>,
    /// What is fetched for a page that is yet to come.
    later: HashSet<u64>,
    /// What each link has asked for last.
    last: HashMap<NodeId, Wish>,
}
impl Part for Preloads {
    fn per_window() -> bool {
        true
    }
    fn as_any(&self) -> &dyn Any {
        self
    }
    fn as_any_mut(&mut self) -> &mut dyn Any {
        self
    }
    fn nodes(&self) -> Vec<NodeId> {
        let waiting = self.waiting.values().flatten().map(|w| w.n);
        waiting.chain(self.modules.iter().map(|m| m.2)).collect()
    }
    fn freed(&mut self, gone: &dyn Fn(NodeId) -> bool) {
        self.last.retain(|n, _| !gone(*n));
    }
}
fn part(vm: &mut Vm) -> &mut Preloads {
    page(vm).part::<Preloads>()
}
fn attr(vm: &mut Vm, n: NodeId, name: &str) -> Option<String> {
    let t = page(vm).dom.attr(n, &LocalName::from(name));
    t.map(Text::to_str)
}

/// A `link` that is none to a sheet came into the document, or says something
/// else now.
pub fn link(vm: &mut Vm, n: NodeId) {
    let p = page(vm);
    if !p.dom.node(n).connected {
        return;
    }
    // Where every bit is paid for, only what the page waits for is fetched, as
    // many make a link one to a sheet once its file is there. The rest gains
    // nothing.
    if !p.options.preloads {
        let how = attr(vm, n, "rel").and_then(|rel| how_of(&rel));
        let mut is_heard = ["load", "error"].iter().map(|kind| {
            // Handlers in attributes are taken up only after this.
            attr(vm, n, &format!("on{kind}")).is_some() || crate::event::listens(vm, n, kind)
        });
        if how != Some(How::Preload) || !is_heard.any(|x| x) {
            return;
        }
    }
    let realm = realm_around(page(vm), n);
    vm.in_realm(realm, |vm| {
        let wish = wish_of(vm, n);
        let old = match &wish {
            Some(w) => part(vm).last.insert(n, w.clone()),
            None => part(vm).last.remove(&n),
        };
        let is_same = match (&old, &wish) {
            (Some(old), Some(new)) => new.is_met_by(old),
            (None, None) => true,
            _ => false,
        };
        if is_same {
            return;
        }
        give_up(vm, n);
        if let Some(wish) = wish {
            start(vm, wish, Some(n));
        }
    });
}
fn how_of(rel: &str) -> Option<How> {
    let rel = rel.to_ascii_lowercase();
    let has = |w: &str| rel.split_ascii_whitespace().any(|x| x == w);
    if has("preload") {
        Some(How::Preload)
    } else if has("modulepreload") {
        Some(How::Module)
    } else {
        has("prefetch").then_some(How::Prefetch)
    }
}
fn wish_of(vm: &mut Vm, n: NodeId) -> Option<Wish> {
    let how = how_of(&attr(vm, n, "rel")?)?;
    let doc = page(vm).dom.node(n).doc;
    if !crate::legacy::is_seen(page(vm), doc) {
        return None;
    }
    let mut get = |name: &str| attr(vm, n, name);
    let said = Said {
        how,
        href: get("href").unwrap_or_default(),
        kind: get("as").unwrap_or_default(),
        mime: get("type").unwrap_or_default(),
        media: get("media").unwrap_or_default(),
        set: get("imagesrcset").unwrap_or_default(),
        sizes: get("imagesizes").unwrap_or_default(),
    };
    let across = get("crossorigin");
    let integrity = get("integrity").unwrap_or_default();
    let (url, kind) = said.look(vm, doc)?;
    let url = crate::html::address(vm, n, &url.as_str().into())?;
    Some(Wish {
        how,
        url,
        kind,
        across,
        integrity,
        policy: crate::fetch::policy::of_element(page(vm), n),
        is_choice: !said.set.is_empty(),
        nonce: String::new(),
    })
}
/// What decides whether and what is fetched.
struct Said {
    how: How,
    href: String,
    kind: String,
    mime: String,
    media: String,
    set: String,
    sizes: String,
}
impl Said {
    /// The address as it is written and what it is for, if it is of use here.
    fn look(&self, vm: &mut Vm, doc: NodeId) -> Option<(String, String)> {
        let kind = self.kind.trim().to_ascii_lowercase();
        if self.how == How::Preload && !is_known(&kind, &self.mime) {
            return None;
        }
        if !self.media.trim().is_empty() && !crate::css::sheets::is_for_screen(vm, &self.media) {
            return None;
        }
        let names_several = self.how == How::Preload && kind == "image" && !self.set.is_empty();
        let url = match names_several {
            true => {
                let room = crate::css::watch::screen_of(vm, doc);
                crate::srcset::of_link(&self.set, &self.sizes, &self.href, &room)?
            }
            false => self.href.clone(),
        };
        (!url.is_empty()).then_some((url, kind))
    }
}
/// Whether something of this sort is ever used here, going by what a link says
/// that it is.
fn is_known(kind: &str, mime: &str) -> bool {
    let mime = mime.trim();
    let essence = match crate::fetch::mime::Mime::parse(mime) {
        Some(m) => m.essence(),
        None if mime.is_empty() => return KINDS.contains(&kind),
        None => return false,
    };
    match kind {
        "fetch" => true,
        "font" => {
            essence.strip_prefix("font/").is_some_and(|f| {
                matches!(f, "ttf" | "otf" | "woff" | "woff2" | "collection" | "sfnt")
            }) || essence.strip_prefix("application/").is_some_and(|f| {
                f.starts_with("font-")
                    || f.starts_with("x-font-")
                    || matches!(f, "vnd.ms-opentype" | "vnd.ms-fontobject")
            })
        }
        "image" => essence == "image/avif" || crate::srcset::known_type(&essence),
        "script" => crate::script::is_js_mime(&essence),
        "style" => essence == "text/css",
        "track" => essence == "text/vtt",
        _ => false,
    }
}
const KINDS: [&str; 6] = ["fetch", "font", "image", "script", "style", "track"];

/// Fetches what the headers of the answer that a document came in say that it
/// is going to need. To be called in its window.
pub fn of_headers(vm: &mut Vm, doc: NodeId, url: &str, headers: &[(String, String)]) {
    if !page(vm).options.preloads {
        return;
    }
    let of = headers.iter().filter(|h| h.0.eq_ignore_ascii_case("link"));
    for (href, params) in of.flat_map(|h| links(&h.1)).take(MOST) {
        let get = |name: &str| {
            let is_it = |p: &&(String, String)| p.0 == name;
            params.iter().find(is_it).map(|p| p.1.clone())
        };
        let Some(how) = get("rel").and_then(|rel| how_of(&rel)) else {
            continue;
        };
        let said = Said {
            how,
            href,
            kind: get("as").unwrap_or_default(),
            mime: get("type").unwrap_or_default(),
            media: get("media").unwrap_or_default(),
            set: get("imagesrcset").unwrap_or_default(),
            sizes: get("imagesizes").unwrap_or_default(),
        };
        let Some((there, kind)) = said.look(vm, doc) else {
            continue;
        };
        let Some(url) = crate::url::resolve(url, &there) else {
            continue;
        };
        let policy = get("referrerpolicy").and_then(|p| crate::fetch::policy::known(&p));
        let wish = Wish {
            how,
            url,
            kind,
            across: get("crossorigin"),
            integrity: get("integrity").unwrap_or_default(),
            policy: policy.unwrap_or(""),
            is_choice: !said.set.is_empty(),
            nonce: get("nonce").unwrap_or_default(),
        };
        start(vm, wish, None);
    }
}
/// So many links of a header are followed.
const MOST: usize = 64;
type Link = (String, Vec<(String, String)>);
/// The addresses in a `Link` header with what is said of each.
fn links(text: &str) -> Vec<Link> {
    let mut out = Vec::new();
    let mut rest = text;
    while let Some(from) = rest.find('<') {
        rest = &rest[from + 1..];
        let Some(to) = rest.find('>') else { break };
        let url = rest[..to].trim().to_string();
        rest = &rest[to + 1..];
        let mut params: Vec<(String, String)> = Vec::new();
        while let Some(more) = rest.trim_start().strip_prefix(';') {
            let end = more.find(['=', ';', ',']).unwrap_or(more.len());
            let name = more[..end].trim().to_ascii_lowercase();
            rest = &more[end..];
            let mut value = String::new();
            if let Some(said) = rest.strip_prefix('=') {
                (value, rest) = param(said.trim_start());
            }
            // Of two with one name the first counts.
            if !name.is_empty() && params.iter().all(|p| p.0 != name) {
                params.push((name, value));
            }
        }
        out.push((url, params));
        match rest.find(',') {
            Some(at) => rest = &rest[at + 1..],
            None => break,
        }
    }
    out
}
/// A value, which may stand in quotes, and what comes after it.
fn param(text: &str) -> (String, &str) {
    let Some(quoted) = text.strip_prefix('"') else {
        let end = text.find([';', ',']).unwrap_or(text.len());
        return (text[..end].trim_end().into(), &text[end..]);
    };
    let mut out = String::new();
    let mut all = quoted.char_indices();
    while let Some((at, c)) = all.next() {
        match c {
            '"' => {
                let rest = &quoted[at + 1..];
                let end = rest.find([';', ',']).unwrap_or(rest.len());
                return (out, &rest[end..]);
            }
            '\\' => out.extend(all.next().map(|x| x.1)),
            c => out.push(c),
        }
    }
    (out, "")
}

fn start(vm: &mut Vm, wish: Wish, n: Option<NodeId>) {
    if wish.how == How::Module {
        return module(vm, &wish, n);
    }
    let request = request(vm, &wish, n);
    let Some(mut request) = request else {
        return later(vm, n, false);
    };
    request.initiator = "link";
    request.policy = wish.policy;
    let request = page(vm).sign(request);
    if wish.how == How::Prefetch {
        if wish.across.is_none() && crate::speculation::has(vm, &wish.url) {
            // It lies here already, and whoever goes there is given that.
            return later(vm, n, true);
        }
        let id = page(vm).wire.borrow_mut().start(request);
        page(vm).wire.borrow_mut().stands_apart(id);
        part(vm).later.insert(id);
        return wait(vm, id, &wish, n);
    }
    let (id, was) = page(vm).wire.borrow_mut().start_early(request);
    wait(vm, id, &wish, n);
    if let Some(is_good) = was {
        over(vm, id, is_good);
    }
}
fn wait(vm: &mut Vm, id: u64, wish: &Wish, n: Option<NodeId>) {
    // What is no script or sheet has no sum that anybody looks at.
    let is_summed = matches!(&*wish.kind, "script" | "style" | "font");
    let integrity = match is_summed {
        true => wish.integrity.clone(),
        false => String::new(),
    };
    if let Some(n) = n {
        let all = part(vm).waiting.entry(id).or_default();
        all.push(Waiting { n, integrity });
        hold(vm, true);
    }
}
/// Nothing waits for what is fetched early. But where only what the page itself
/// waits for is fetched, that is most often a sheet, and a page that counts as
/// loaded without it is drawn twice.
fn hold(vm: &mut Vm, more: bool) {
    if !page(vm).options.preloads {
        crate::reader::hold_load(vm, more);
    }
}
/// Asks for something that nobody needs so far, be it that a link names it or
/// the rules of [`crate::speculation`]. Its server is told so.
pub fn ahead(url: &str) -> Request {
    let mut request = Request::get(url);
    request.rank = Rank::Later;
    let why = ("Sec-Purpose".into(), "prefetch".into());
    request.headers.push(why);
    request
}
/// The very request that whatever uses the file is going to make. `None` when
/// the page's own rules are against it.
fn request(vm: &mut Vm, wish: &Wish, n: Option<NodeId>) -> Option<Request> {
    let across = wish.across.as_deref();
    let what = match &*wish.kind {
        _ if wish.how == How::Prefetch => What::Connect,
        "image" => What::Picture,
        "script" => What::Script,
        "style" => What::Sheet,
        "font" => What::Font,
        "track" => What::Media,
        _ => What::Connect,
    };
    if !may(vm, wish, n, what) {
        return None;
    }
    if wish.how == How::Prefetch {
        let mut request = ahead(&wish.url);
        if let Some(how) = across {
            request.across(how);
        }
        return Some(request);
    }
    Some(match &*wish.kind {
        "image" => {
            let mut request = Request::picture(&wish.url);
            request.is_choice = wish.is_choice;
            if let Some(how) = across {
                request.across(how);
            }
            request
        }
        "script" => crate::script::request(&wish.url, across),
        "style" => crate::css::sheets::request(&wish.url, across),
        // What stands in the address or in a blob is there without a request.
        _ if !wish.url.starts_with("http") => Request::get(&wish.url),
        kind => {
            let url = Url::parse(&wish.url, None)?;
            crate::fetch::load::early(vm, url, across, kind)?
        }
    })
}
fn may(vm: &mut Vm, wish: &Wish, n: Option<NodeId>, what: What) -> bool {
    let Some(n) = n else {
        let Some(doc) = page(vm).document else {
            return false;
        };
        return crate::csp::may_use_with(vm, doc, &wish.nonce, what, &wish.url);
    };
    if what == What::Script {
        let parsed = crate::css::sheets::is_parsing(vm);
        return crate::csp::may_bring(vm, n, (&wish.url, None), parsed);
    }
    crate::csp::may_show(vm, n, what, &wish.url)
}
fn module(vm: &mut Vm, wish: &Wish, n: Option<NodeId>) {
    let kind = match &*wish.kind {
        "json" => Type::Json,
        "style" => Type::Css,
        "text" => Type::Text,
        // What is no module, whatever it says.
        "audio" | "document" | "embed" | "fetch" | "font" | "frame" | "iframe" | "image"
        | "manifest" | "object" | "report" | "track" | "video" | "webidentity" | "xslt" => {
            return later(vm, n, false);
        }
        _ => Type::JavaScript,
    };
    let what = match kind {
        Type::JavaScript => What::Script,
        Type::Css => What::Sheet,
        Type::Json | Type::Text => What::Connect,
    };
    if !may(vm, wish, n, what) {
        return later(vm, n, false);
    }
    let how = crate::modules::How {
        known: crate::modules::Known::of(wish.across.as_deref()),
        policy: wish.policy,
    };
    match crate::modules::early(vm, &wish.url, kind, &wish.integrity, how) {
        Some(is_good) => later(vm, n, is_good),
        None => {
            if let Some(n) = n {
                part(vm).modules.push((wish.url.clone(), kind, n));
            }
        }
    }
}
/// A module that was fetched for whoever wants it is there, or will not come.
pub fn module_came(vm: &mut Vm, url: &str, kind: Type, is_good: bool) {
    if part(vm).modules.is_empty() {
        return;
    }
    let all = std::mem::take(&mut part(vm).modules);
    let (told, left): (Vec<_>, Vec<_>) = all.into_iter().partition(|m| m.0 == url && m.1 == kind);
    part(vm).modules = left;
    for (_, _, n) in told {
        later(vm, Some(n), is_good);
    }
}
/// Something arrived that is for no page that is there.
pub fn arrived(vm: &mut Vm, id: u64, what: &Arrival) -> bool {
    let later = &mut part(vm).later;
    if !later.contains(&id) {
        return false;
    }
    if matches!(what, Arrival::Done | Arrival::Failed(_)) {
        later.remove(&id);
        over(vm, id, matches!(what, Arrival::Done));
    }
    true
}
/// A document is gone from its frame, and its links with it. What a frame without
/// a window of its own asks for is asked for by the one around it, which would
/// keep all of the frame until there is an answer, or for ever without one.
pub fn forget(vm: &mut Vm, doc: NodeId) {
    let p = page(vm);
    let Some(own) = p.part_ref::<Preloads>() else {
        return;
    };
    let is_gone = |n: NodeId| p.dom.node(n).doc == doc;
    let waiting = own.waiting.values().flatten().map(|w| w.n);
    let all: HashSet<NodeId> = waiting
        .chain(own.modules.iter().map(|m| m.2))
        .filter(|&n| is_gone(n))
        .collect();
    all.into_iter().for_each(|n| give_up(vm, n));
}
/// A link does not wait any more.
fn give_up(vm: &mut Vm, n: NodeId) {
    let part = part(vm);
    let mut gone = 0;
    for all in part.waiting.values_mut() {
        let before = all.len();
        all.retain(|w| w.n != n);
        gone += before - all.len();
    }
    part.modules.retain(|m| m.2 != n);
    for _ in 0..gone {
        hold(vm, false);
    }
}
/// What has come of the files that a window wanted early.
pub fn heard(vm: &mut Vm, news: Vec<Early>) {
    for e in news {
        if let Some(trip) = e.trip {
            crate::performance::went(vm, trip);
        }
        if vm.has_realm(e.realm) {
            vm.in_realm(e.realm, |vm| over(vm, e.id, e.is_good));
        }
    }
}
fn over(vm: &mut Vm, id: u64, is_good: bool) {
    let Some(all) = part(vm).waiting.remove(&id) else {
        return;
    };
    for w in all {
        let mut is_good = is_good;
        if is_good && crate::fetch::sha::names_any(&w.integrity) {
            let file = page(vm).wire.borrow().lying_here(id);
            // Of what another site has not lent to the page it may not find out
            // what is in it, not even by guessing.
            is_good = file
                .is_none_or(|(is_open, f)| is_open && crate::fetch::sha::matches(&f, &w.integrity));
            if !is_good {
                page(vm).wire.borrow_mut().spoil(id);
            }
        }
        later(vm, Some(w.n), is_good);
        // Whoever hears of it may ask for a sheet first.
        let let_go = |vm: &mut Vm, _| {
            hold(vm, false);
            Ok(())
        };
        crate::task::queue(vm, let_go, Value::UNDEFINED);
    }
}
/// Tells a link what has come of it, once the scripts that run now are done.
fn later(vm: &mut Vm, n: Option<NodeId>, is_good: bool) {
    let Some(n) = n else { return };
    let v = crate::page::wrap(vm, n);
    let told = match is_good {
        true => |vm: &mut Vm, v| tell(vm, v, "load"),
        false => |vm: &mut Vm, v| tell(vm, v, "error"),
    };
    crate::task::queue(vm, told, v);
}
fn tell(vm: &mut Vm, v: Value, kind: &str) -> Res<()> {
    match Target::of(vm, v) {
        Some(t) => fire(vm, t, kind, QUIET).map(|_| ()),
        None => Ok(()),
    }
}

#[cfg(test)]
mod tests;
