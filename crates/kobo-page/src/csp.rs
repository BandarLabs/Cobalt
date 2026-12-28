//! `Content-Security-Policy`: what a site has said that its own pages do.
//!
//! A page that somebody has signed in to is worth breaking into. Where a site
//! forgets to clean a text that others wrote, that text becomes a script, and
//! this is the site's second line: it names the scripts that are its own, where
//! they may send things, and who may put the page into a frame.
//!
//! What is asked here before it is done: scripts of every kind, texts that are
//! made into scripts, connections, forms, `<base>`, frames, workers, pictures
//! of the page and sheets from outside. Styles that stand in the page itself
//! are not held back, nobody is sent a report, and a `sandbox` that a header
//! asks for is not made.

use crate::page::{page, Page, Part};
use crate::url::Url;
use kobo_dom::{local_name, NodeId, Text};
use kobo_js::{Res, Vm};
use std::any::Any;
use std::collections::HashMap;

/// What the header is called.
pub const HEADER: &str = "content-security-policy";

/// What somebody wants to do, by the word that a policy has for it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum What {
    Script,
    Handler,
    Connect,
    Form,
    Base,
    Frame,
    Worker,
    Picture,
    Sheet,
}
impl What {
    /// The directives that speak of it. The first that is there counts.
    fn names(self) -> &'static [&'static str] {
        match self {
            What::Script => &["script-src-elem", "script-src", "default-src"],
            What::Handler => &["script-src-attr", "script-src", "default-src"],
            What::Connect => &["connect-src", "default-src"],
            What::Form => &["form-action"],
            What::Base => &["base-uri"],
            What::Frame => &["frame-src", "child-src", "default-src"],
            What::Worker => &["worker-src", "child-src", "script-src", "default-src"],
            What::Picture => &["img-src", "default-src"],
            What::Sheet => &["style-src-elem", "style-src", "default-src"],
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum Source {
    /// `*`: anything that comes over the network.
    Any,
    Own,
    Scheme(String),
    Place(Place),
    Nonce(String),
    /// As `integrity` writes it, such as `sha256-...`.
    Hash(String),
    Inline,
    Eval,
    /// Only for WebAssembly.
    WasmEval,
    /// Hashes count for what stands in attributes too.
    Hashes,
    /// Scripts that are trusted may bring others.
    Dynamic,
}
#[derive(Clone, Debug, PartialEq, Eq)]
struct Place {
    scheme: Option<String>,
    host: String,
    /// `*.` stood before the host.
    below: bool,
    port: Option<String>,
    path: String,
}

/// One policy. Where a page has several, all of them have to agree.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Policy {
    /// The address of the page that it came with, which `'self'` means.
    own: Option<Url>,
    says: Vec<(String, Vec<Source>)>,
}

impl Policy {
    fn read(text: &str, own: Option<&Url>) -> Option<Policy> {
        let mut says: Vec<(String, Vec<Source>)> = Vec::new();
        for part in text.split(';') {
            let mut words = part.split_ascii_whitespace();
            let Some(name) = words.next().map(str::to_ascii_lowercase) else {
                continue;
            };
            // Of two with one name the first counts.
            if says.iter().all(|s| s.0 != name) {
                says.push((name, words.filter_map(source).collect()));
            }
        }
        let own = own.cloned();
        (!says.is_empty()).then_some(Policy { own, says })
    }
    fn list(&self, names: &[&str]) -> Option<&[Source]> {
        let mut found = names.iter().filter_map(|n| {
            let said = self.says.iter().find(|s| s.0 == *n);
            said.map(|s| s.1.as_slice())
        });
        found.next()
    }
    /// Whether a list names an address. After a redirect the path is left out
    /// of it, as that would tell the page where it was sent.
    fn names(&self, list: &[Source], url: &Url, redirected: bool) -> bool {
        list.iter().any(|s| match s {
            Source::Any => {
                matches!(&*url.scheme, "http" | "https" | "ws" | "wss")
                    || self.own.as_ref().is_some_and(|o| o.scheme == url.scheme)
            }
            Source::Own => self.own.as_ref().is_some_and(|o| is_own(o, url)),
            Source::Scheme(s) => goes_for(s, &url.scheme),
            Source::Place(p) => self.is_place(p, url, redirected),
            _ => false,
        })
    }
    fn is_place(&self, p: &Place, url: &Url, redirected: bool) -> bool {
        let scheme = match (&p.scheme, &self.own) {
            (Some(s), _) => goes_for(s, &url.scheme),
            (None, Some(own)) => goes_for(&own.scheme, &url.scheme),
            (None, None) => false,
        };
        let host = url.hostname().to_ascii_lowercase();
        let host = if p.below {
            host.strip_suffix(p.host.as_str())
                .is_some_and(|h| h.len() > 1 && h.ends_with('.'))
        } else {
            host == p.host
        };
        let port = url.port.or_else(|| usual_port(&url.scheme));
        let port = match p.port.as_deref() {
            Some("*") => true,
            None => url.port.is_none(),
            Some(n) => {
                let n = n.parse().ok();
                n == port || n == Some(80) && port == Some(443)
            }
        };
        let path = redirected || p.path.is_empty() || {
            let here = crate::url::percent_decode(url.pathname().as_bytes());
            let there = crate::url::percent_decode(p.path.as_bytes());
            if there.ends_with(b"/") {
                here.starts_with(&there)
            } else {
                here == there
            }
        };
        scheme && host && port && path
    }
}
fn usual_port(scheme: &str) -> Option<u16> {
    match scheme {
        "http" | "ws" => Some(80),
        "https" | "wss" => Some(443),
        _ => None,
    }
}
/// Whether a scheme that is named stands for another: the same, or one that
/// is safer.
fn goes_for(named: &str, is: &str) -> bool {
    named == is
        || matches!(
            (named, is),
            ("http", "https") | ("ws", "wss" | "http" | "https") | ("wss", "https")
        )
        || matches!((named, is), ("http", "ws" | "wss") | ("https", "wss"))
}
fn is_own(own: &Url, url: &Url) -> bool {
    // What a page has made itself has no server, though its address names one.
    if matches!(&*url.scheme, "blob" | "filesystem") {
        return false;
    }
    own.origin() == url.origin()
        || own.hostname() == url.hostname()
            && own.port.is_none()
            && url.port.is_none()
            && goes_for(&own.scheme, &url.scheme)
}
fn source(word: &str) -> Option<Source> {
    let small = word.to_ascii_lowercase();
    if let Some(quoted) = word.strip_prefix('\'').and_then(|w| w.strip_suffix('\'')) {
        let small = small.trim_matches('\'');
        return Some(match small {
            "self" => Source::Own,
            "unsafe-inline" => Source::Inline,
            "unsafe-eval" => Source::Eval,
            "wasm-unsafe-eval" => Source::WasmEval,
            "unsafe-hashes" => Source::Hashes,
            "strict-dynamic" => Source::Dynamic,
            _ if small.starts_with("nonce-") => Source::Nonce(quoted[6..].into()),
            _ if small.starts_with("sha256-")
                || small.starts_with("sha384-")
                || small.starts_with("sha512-") =>
            {
                Source::Hash(quoted.into())
            }
            // 'none' names nothing, and neither does what is not known.
            _ => return None,
        });
    }
    if small == "*" {
        return Some(Source::Any);
    }
    if let Some(s) = small.strip_suffix(':') {
        return Some(Source::Scheme(s.into()));
    }
    let (scheme, rest) = match word.split_once("://") {
        Some((s, rest)) => (Some(s.to_ascii_lowercase()), rest),
        None => (None, word),
    };
    let cut = rest.find('/').unwrap_or(rest.len());
    let (host, path) = rest.split_at(cut);
    let path = path.split(['?', '#']).next().unwrap_or("");
    let (host, port) = match host.rsplit_once(':') {
        Some((h, p)) => (h, Some(p.to_string())),
        None => (host, None),
    };
    let host = host.to_ascii_lowercase();
    let (host, below) = match host.strip_prefix("*.") {
        Some(h) => (h.to_string(), true),
        None => (host, false),
    };
    // `https://*` stands for every host.
    if host == "*" {
        return Some(match scheme {
            Some(s) => Source::Scheme(s),
            None => Source::Any,
        });
    }
    if host.is_empty() {
        return None;
    }
    Some(Source::Place(Place {
        scheme,
        host,
        below,
        port,
        path: path.into(),
    }))
}
/// All policies in some headers.
fn of_headers<'h>(all: impl Iterator<Item = &'h str>, own: Option<&Url>) -> Vec<Policy> {
    all.flat_map(|h| h.split(','))
        .filter_map(|p| Policy::read(p, own))
        .collect()
}

// ---- What the documents of the page have ----

#[derive(Default)]
struct Policies {
    of: HashMap<NodeId, Vec<Policy>>,
    /// The headers of the page itself have been read.
    read: bool,
    /// A text is being made into a script that has been asked about before.
    asked: bool,
}
impl Part for Policies {
    fn as_any(&self) -> &dyn Any {
        self
    }
    fn as_any_mut(&mut self) -> &mut dyn Any {
        self
    }
    fn freed(&mut self, gone: &dyn Fn(NodeId) -> bool) {
        self.of.retain(|&n, _| !gone(n));
    }
}
fn policies(p: &mut Page) -> &mut Policies {
    if !p.part::<Policies>().read {
        p.part::<Policies>().read = true;
        let doc = p.main_doc();
        let own = p.dom.document(doc).and_then(|d| Url::parse(&d.url, None));
        let says = p.options.headers.iter();
        let says = says.filter(|h| h.0.eq_ignore_ascii_case(HEADER));
        let all = of_headers(says.map(|h| h.1.as_str()), own.as_ref());
        if !all.is_empty() {
            p.part::<Policies>().of.insert(doc, all);
        }
    }
    p.part::<Policies>()
}
/// What the server has said of the document in a frame.
pub fn given(p: &mut Page, doc: NodeId, url: &str, head: &crate::net::Head) {
    let own = Url::parse(url, None);
    let says = head.headers.iter();
    let says = says.filter(|h| h.0.eq_ignore_ascii_case(HEADER));
    let all = of_headers(says.map(|h| h.1.as_str()), own.as_ref());
    if !all.is_empty() {
        policies(p).of.entry(doc).or_default().extend(all);
    }
}
/// A document that was made here has the policies of the one that made it.
/// Otherwise an empty frame would be a way around them.
pub fn inherit(p: &mut Page, doc: NodeId, from: NodeId) {
    let all = &mut policies(p).of;
    if let Some(list) = all.get(&from).cloned() {
        all.insert(doc, list);
    }
}
/// A `<meta>` came into the page. It can only make things stricter.
pub fn meta(vm: &mut Vm, n: NodeId) {
    let p = page(vm);
    let doc = p.dom.node(n).doc;
    let says = p.dom.attr(n, &local_name!("http-equiv")).map(Text::to_str);
    let ours = says.is_some_and(|v| v.trim().eq_ignore_ascii_case(HEADER));
    let head = p.dom.root_child(doc, &local_name!("head"));
    if !ours || p.dom.root(n) != doc || !head.is_some_and(|h| p.dom.contains(h, n)) {
        return;
    }
    let Some(content) = p.dom.attr(n, &local_name!("content")).map(Text::to_str) else {
        return;
    };
    let own = p.dom.document(doc).and_then(|d| Url::parse(&d.url, None));
    let mut all = of_headers(std::iter::once(content.as_str()), own.as_ref());
    for policy in &mut all {
        let not_here = ["frame-ancestors", "report-uri", "sandbox"];
        policy.says.retain(|s| !not_here.contains(&&*s.0));
    }
    policies(p).of.entry(doc).or_default().extend(all);
}
/// The policies of the document whose scripts run now.
fn here(vm: &mut Vm) -> Option<(NodeId, Vec<Policy>)> {
    let doc = page(vm).document?;
    Some((doc, of(vm, doc)?))
}
fn of(vm: &mut Vm, doc: NodeId) -> Option<Vec<Policy>> {
    let all = policies(page(vm)).of.get(&doc)?;
    (!all.is_empty()).then(|| all.clone())
}

// ---- Questions ----

/// Whether every policy that speaks of something agrees.
fn agree(all: &[Policy], what: What, ok: impl Fn(&Policy, &[Source]) -> bool) -> bool {
    all.iter()
        .all(|p| p.list(what.names()).is_none_or(|list| ok(p, list)))
}
fn refused(vm: &mut Vm, what: What, whom: &str) {
    let name = what.names()[0];
    let line = format!("The page's own rules ({name}) do not allow {whom}.");
    page(vm).console.push(line);
}
/// Whether a document may use an address.
pub fn may_use(vm: &mut Vm, doc: NodeId, what: What, url: &str, redirected: bool) -> bool {
    let Some(all) = of(vm, doc) else { return true };
    let Some(to) = Url::parse(url, None) else {
        return true;
    };
    // Nothing leaves the page for these.
    if what == What::Frame && matches!(&*to.scheme, "about" | "javascript") {
        return true;
    }
    let ok = agree(&all, what, |p, list| p.names(list, &to, redirected));
    if !ok {
        refused(vm, what, &short(url));
    }
    ok
}
/// The same for the document whose scripts run now.
pub fn may_use_here(vm: &mut Vm, what: What, url: &str, redirected: bool) -> bool {
    match page(vm).document {
        Some(doc) => may_use(vm, doc, what, url, redirected),
        None => true,
    }
}
/// An address without what may be nobody's business.
fn short(url: &str) -> String {
    let url = url.split(['?', '#']).next().unwrap_or("");
    url.chars().take(200).collect()
}
fn has(list: &[Source], s: &Source) -> bool {
    list.contains(s)
}
fn nonce_counts(list: &[Source], nonce: &str) -> bool {
    !nonce.is_empty()
        && list
            .iter()
            .any(|s| matches!(s, Source::Nonce(n) if n == nonce))
}
/// Whether a script element may bring the file at an address. `parsed` says
/// that it stood in the HTML.
pub fn may_bring(vm: &mut Vm, n: NodeId, url: &str, parsed: bool, redirected: bool) -> bool {
    let doc = page(vm).dom.node(n).doc;
    let Some(all) = of(vm, doc) else { return true };
    let Some(to) = Url::parse(url, None) else {
        return true;
    };
    let nonce = crate::global::nonce_of(page(vm), n);
    let sums = page(vm).dom.attr(n, &local_name!("integrity"));
    let sums = sums.map(Text::to_str).unwrap_or_default();
    let ok = agree(&all, What::Script, |p, list| {
        let known = |sum: &str| {
            list.iter()
                .any(|s| matches!(s, Source::Hash(h) if h == sum))
        };
        let mut named = sums.split_ascii_whitespace().peekable();
        nonce_counts(list, &nonce)
            || named.peek().is_some() && named.all(known)
            || match has(list, &Source::Dynamic) {
                true => !parsed,
                false => p.names(list, &to, redirected),
            }
    });
    if !ok {
        refused(vm, What::Script, &short(url));
    }
    ok
}
/// Whether a module may import the one at an address. The nonce of the script
/// that began it goes for all it imports, and which script that was is not
/// known any more, so any nonce in the policy will do.
pub fn may_import(vm: &mut Vm, url: &str) -> bool {
    let Some((_, all)) = here(vm) else {
        return true;
    };
    let Some(to) = Url::parse(url, None) else {
        return true;
    };
    let ok = agree(&all, What::Script, |p, list| {
        has(list, &Source::Dynamic)
            || list.iter().any(|s| matches!(s, Source::Nonce(_)))
            || p.names(list, &to, false)
    });
    if !ok {
        refused(vm, What::Script, &short(url));
    }
    ok
}
/// Whether a text of the page may run: that of a script element, or for
/// [`What::Handler`] one from an attribute or an address.
pub fn may_run(vm: &mut Vm, n: Option<NodeId>, what: What, text: &str) -> bool {
    let doc = n.map(|n| page(vm).dom.node(n).doc).or(page(vm).document);
    let Some(all) = doc.and_then(|d| of(vm, d)) else {
        return true;
    };
    let nonce = match (n, what) {
        (Some(n), What::Script) => crate::global::nonce_of(page(vm), n),
        _ => String::new(),
    };
    let ok = agree(&all, what, |_, list| {
        // Whoever names single scripts does not mean all the others.
        let picks = list
            .iter()
            .any(|s| matches!(s, Source::Nonce(_) | Source::Hash(_) | Source::Dynamic));
        let hashes = what == What::Script || has(list, &Source::Hashes);
        has(list, &Source::Inline) && !picks
            || nonce_counts(list, &nonce)
            || hashes
                && list.iter().any(|s| {
                    matches!(s, Source::Hash(h) if crate::fetch::sha::matches(text.as_bytes(), h))
                })
    });
    if !ok {
        let whom = match what {
            What::Script => "a script that stands in the page",
            _ => "a script in an attribute or an address",
        };
        refused(vm, what, whom);
    }
    ok
}
/// Whether a script may make others of a text, with `eval` and the like. This
/// is what the engine asks.
pub fn may_make(vm: &mut Vm) -> bool {
    if policies(page(vm)).asked {
        return true;
    }
    let Some((_, all)) = here(vm) else {
        return true;
    };
    let names = ["script-src", "default-src"];
    let says = |p: &Policy| p.list(&names).is_none_or(|l| has(l, &Source::Eval));
    let ok = all.iter().all(says);
    if !ok {
        refused(vm, What::Script, "to make a script of a text");
    }
    ok
}
/// Whether a page may have WebAssembly.
#[cfg(feature = "wasm")]
pub fn may_compile(vm: &mut Vm) -> bool {
    let Some((_, all)) = here(vm) else {
        return true;
    };
    let names = ["script-src", "default-src"];
    let has = |l| has(l, &Source::Eval) || has(l, &Source::WasmEval);
    let ok = all.iter().all(|p| p.list(&names).is_none_or(has));
    if !ok {
        refused(vm, What::Script, "WebAssembly");
    }
    ok
}
/// Makes a script of a text that has been asked about already.
pub fn as_asked<T>(vm: &mut Vm, run: impl FnOnce(&mut Vm) -> Res<T>) -> Res<T> {
    let before = std::mem::replace(&mut policies(page(vm)).asked, true);
    let r = run(vm);
    policies(page(vm)).asked = before;
    r
}
/// What the page at an address says about who may show it in a frame, if it
/// says anything. `around` are the addresses of the pages around it.
pub fn may_be_framed(url: &str, head: &crate::net::Head, around: &[String]) -> Option<bool> {
    let own = Url::parse(url, None);
    let says = head.headers.iter();
    let says = says.filter(|h| h.0.eq_ignore_ascii_case(HEADER));
    let all = of_headers(says.map(|h| h.1.as_str()), own.as_ref());
    let lists: Vec<_> = all
        .iter()
        .filter_map(|p| Some((p, p.list(&["frame-ancestors"])?)))
        .collect();
    if lists.is_empty() {
        return None;
    }
    Some(lists.iter().all(|(p, list)| {
        around.iter().all(|a| {
            // One that has no address of its own is like no other.
            Url::parse(a, None).is_some_and(|a| p.names(list, &a, true))
        })
    }))
}
/// Whether something may well be allowed that is asked for before its element
/// is there to say more.
pub fn is_worth_asking(vm: &mut Vm, what: What, url: &str) -> bool {
    let Some((_, all)) = here(vm) else {
        return true;
    };
    let Some(to) = Url::parse(url, None) else {
        return true;
    };
    agree(&all, what, |p, list| {
        let by_element = |s: &Source| matches!(s, Source::Nonce(_) | Source::Hash(_));
        list.iter().any(by_element) || p.names(list, &to, false)
    })
}

#[cfg(test)]
mod tests;
