//! `Content-Security-Policy`: what a site has said that its own pages do.
//!
//! A page that somebody has signed in to is worth breaking into. Where a site
//! forgets to clean a text that others wrote, that text becomes a script, and
//! this is the site's second line: it names the scripts that are its own, where
//! they may send things, and who may put the page into a frame.
//!
//! What is asked here before it is done: scripts of every kind, texts that are
//! made into scripts, connections, forms, `<base>`, frames, workers, pictures,
//! fonts, sound and film, styles wherever they stand, and markup that no policy
//! of the page has looked at. The page is told of
//! what it was refused, by the event that sites listen for. No server is sent a
//! report.

use crate::event::{How, Target};
use crate::page::{page, Page, Part};
use crate::url::Url;
use kobo_dom::{local_name, NodeId, Text};
use kobo_js::{Res, Value, Vm};
use std::any::Any;
use std::collections::{HashMap, VecDeque};

/// What the header is called.
pub const HEADER: &str = "content-security-policy";
/// The header whose policies hold nothing back and only tell.
const TELLS_ONLY: &str = "content-security-policy-report-only";
/// How many refusals wait to be told of at once. A page can cause them without
/// end, and nobody reads the thousandth.
const WAITING: usize = 200;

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
    /// A `style` element.
    Style,
    /// A `style` attribute.
    StyleHere,
    Font,
    Media,
    /// What an `object` or `embed` shows.
    Object,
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
            What::Sheet | What::Style => &["style-src-elem", "style-src", "default-src"],
            What::StyleHere => &["style-src-attr", "style-src", "default-src"],
            What::Font => &["font-src", "default-src"],
            What::Media => &["media-src", "default-src"],
            What::Object => &["object-src", "default-src"],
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
    /// Hashes count for what stands in attributes too.
    Hashes,
    /// Scripts that are trusted may bring others.
    Dynamic,
    /// Whoever is told of a refusal may see how the refused text begins.
    Sample,
    /// `'script'`, for which texts have to be looked at before they are used.
    Looked,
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
    /// As it was written, for whoever is told of what it refused.
    text: String,
    /// It holds nothing back and only tells.
    tells_only: bool,
    /// The words of a `sandbox` that the page is put in.
    sandbox: Option<Vec<Text>>,
}

impl Policy {
    fn read(text: &str, own: Option<&Url>) -> Option<Policy> {
        let mut says: Vec<(String, Vec<Source>)> = Vec::new();
        let mut sandbox = None;
        for part in text.split(';') {
            let mut words = part.split_ascii_whitespace();
            let Some(name) = words.next().map(str::to_ascii_lowercase) else {
                continue;
            };
            // Of two with one name the first counts.
            if says.iter().all(|s| s.0 != name) {
                if name == "sandbox" {
                    sandbox = Some(words.clone().map(Text::from).collect());
                }
                says.push((name, words.filter_map(source).collect()));
            }
        }
        let own = own.cloned();
        (!says.is_empty()).then(|| Policy {
            own,
            says,
            text: text.trim().into(),
            tells_only: false,
            sandbox,
        })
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
            "unsafe-hashes" => Source::Hashes,
            "strict-dynamic" => Source::Dynamic,
            "report-sample" => Source::Sample,
            "script" => Source::Looked,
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
/// What a server says of its own page: what holds, and what only tells.
fn of_answer(headers: &[(String, String)], own: Option<&Url>) -> Vec<Policy> {
    let named = |name: &'static str| {
        let all = headers.iter().filter(|h| h.0.eq_ignore_ascii_case(name));
        of_headers(all.map(|h| h.1.as_str()), own)
    };
    let mut tell = named(TELLS_ONLY);
    tell.iter_mut().for_each(|p| p.tells_only = true);
    let mut all = named(HEADER);
    all.append(&mut tell);
    all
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
    /// What each document tells others of its address; see
    /// [`crate::fetch::policy`].
    told: HashMap<NodeId, &'static str>,
    /// The headers of the page itself have been read.
    read: bool,
    /// A text is being made into a script that has been asked about before.
    asked: bool,
    /// What was refused and has not been told yet.
    untold: VecDeque<Refusal>,
}
/// What the event says of something that was refused.
struct Refusal {
    doc: NodeId,
    /// The element that it was refused to.
    whose: Option<NodeId>,
    blocked: String,
    directive: &'static str,
    policy: String,
    sample: String,
    tells_only: bool,
    /// Where the script stood that asked for it.
    place: Option<kobo_js::data::Place>,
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
        self.told.retain(|&n, _| !gone(n));
        self.untold.retain(|r| !gone(r.doc));
        for r in &mut self.untold {
            r.whose = r.whose.filter(|&n| !gone(n));
        }
    }
}
fn policies(p: &mut Page) -> &mut Policies {
    if !p.part::<Policies>().read {
        p.part::<Policies>().read = true;
        let doc = p.main_doc();
        let own = p.dom.document(doc).and_then(|d| Url::parse(&d.url, None));
        let all = of_answer(&p.options.headers, own.as_ref());
        if !all.is_empty() {
            p.part::<Policies>().of.insert(doc, all);
        }
        if let Some(told) = crate::fetch::policy::of_answer(&p.options.headers) {
            // A page that has said something since means that.
            p.part::<Policies>().told.entry(doc).or_insert(told);
        }
    }
    p.part::<Policies>()
}
/// What the server has said of the document in a frame.
pub fn given(p: &mut Page, doc: NodeId, url: &str, head: &crate::net::Head) {
    let own = Url::parse(url, None);
    let all = of_answer(&head.headers, own.as_ref());
    if !all.is_empty() {
        policies(p).of.entry(doc).or_default().extend(all);
    }
    if let Some(told) = crate::fetch::policy::of_answer(&head.headers) {
        policies(p).told.insert(doc, told);
    }
}
/// The sandboxes that a document is put in by what came with it, each with the
/// words for what it leaves the page.
pub fn sandboxes(p: &mut Page, doc: NodeId) -> Vec<Vec<Text>> {
    let all = policies(p).of.get(&doc).into_iter().flatten();
    let all = all.filter(|p| !p.tells_only);
    all.filter_map(|p| p.sandbox.clone()).collect()
}
/// Forgets the rules for what a document may bring in.
pub fn lift(p: &mut Page, doc: NodeId) {
    policies(p).of.remove(&doc);
}
/// A worker goes by what came with its script. One that the page has made of
/// its own text has no server, and goes by the rules of whoever made it.
pub fn worker(p: &mut Page, doc: NodeId, url: &str, head: &crate::net::Head, maker: NodeId) {
    if url.starts_with("http:") || url.starts_with("https:") {
        given(p, doc, url, head);
    } else {
        inherit(p, doc, maker);
    }
}
/// A document that was made here has the policies of the one that made it.
/// Otherwise an empty frame would be a way around them.
pub fn inherit(p: &mut Page, doc: NodeId, from: NodeId) {
    let all = policies(p);
    if let Some(list) = all.of.get(&from).cloned() {
        all.of.insert(doc, list);
    }
    if let Some(told) = all.told.get(&from).copied() {
        all.told.insert(doc, told);
    }
}
/// What a document tells of its address, as [`crate::fetch::policy`] has it.
/// Empty when it does not say.
pub fn told_policy(p: &Page, doc: NodeId) -> &'static str {
    let all = p.part_ref::<Policies>();
    let own = all.and_then(|all| all.told.get(&doc)).copied();
    // Nobody has looked at the page's own headers yet.
    let first = || {
        let is_new = !all.is_some_and(|all| all.read) && doc == p.main_doc();
        let headers = is_new.then_some(&p.options.headers)?;
        crate::fetch::policy::of_answer(headers)
    };
    own.or_else(first).unwrap_or("")
}
pub fn set_told_policy(p: &mut Page, doc: NodeId, told: &'static str) {
    policies(p).told.insert(doc, told);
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
        policy.sandbox = None;
    }
    crate::css::style::read_all_inline(vm, doc);
    policies(page(vm)).of.entry(doc).or_default().extend(all);
}
/// The policies of the document whose scripts run now.
fn here(vm: &mut Vm) -> Option<(NodeId, Vec<Policy>)> {
    let doc = page(vm).document?;
    Some((doc, of(vm, doc)?))
}
/// Whether the document of an element has any. Most have none, and then what
/// would be asked about need not be made ready.
pub fn has_rules(vm: &mut Vm, n: NodeId) -> bool {
    let p = page(vm);
    let doc = p.dom.node(n).doc;
    policies(p).of.contains_key(&doc)
}
fn of(vm: &mut Vm, doc: NodeId) -> Option<Vec<Policy>> {
    let all = policies(page(vm)).of.get(&doc)?;
    (!all.is_empty()).then(|| all.clone())
}

// ---- Questions ----

/// What somebody asked for, as whoever is told of a refusal sees it.
struct Asked<'a> {
    /// The document whose rules hold.
    doc: NodeId,
    /// The element that asked, if it was one.
    whose: Option<NodeId>,
    what: What,
    /// The address, or the word for what has none.
    blocked: &'a str,
    /// The text, when it was one.
    text: &'a str,
}
impl Asked<'_> {
    fn directive(&self) -> &'static str {
        // An address that is a script is no attribute, though it is asked
        // about like one.
        match (self.what, self.blocked, self.whose) {
            (What::Script, "eval", _) => "script-src",
            (What::Handler, _, None) => "script-src-elem",
            _ => self.what.names()[0],
        }
    }
}
/// Whether every policy that speaks of something agrees.
fn agree(all: &[Policy], what: What, ok: impl Fn(&Policy, &[Source]) -> bool) -> bool {
    let mut all = all.iter().filter(|p| !p.tells_only);
    all.all(|p| p.list(what.names()).is_none_or(|list| ok(p, list)))
}
/// The same for something that is about to be done. The page is told of every
/// policy that does not agree, also of those that hold nothing back.
fn judge(
    vm: &mut Vm,
    all: &[Policy],
    asked: &Asked,
    ok: impl Fn(&Policy, &[Source]) -> bool,
) -> bool {
    let names: &[&str] = match asked.directive() {
        "script-src" => &["script-src", "default-src"],
        _ => asked.what.names(),
    };
    let mut good = true;
    for p in all {
        let Some(list) = p.list(names).filter(|list| !ok(p, list)) else {
            continue;
        };
        good &= p.tells_only;
        let sample = has(list, &Source::Sample);
        let sample = asked.text.chars().take(if sample { 40 } else { 0 });
        let refusal = Refusal {
            doc: asked.doc,
            whose: asked.whose,
            blocked: told_of(asked.blocked),
            directive: asked.directive(),
            policy: p.text.clone(),
            sample: sample.collect(),
            tells_only: p.tells_only,
            place: vm.place_now(),
        };
        tell_later(vm, refusal);
    }
    if !good {
        let whom = match (asked.blocked, asked.what) {
            ("eval", _) => "to make a script of a text",
            ("inline", What::Script) => "a script that stands in the page",
            ("inline", What::Style) => "a style that stands in the page",
            ("inline", What::StyleHere) => "a style in an attribute",
            ("inline", _) => "a script in an attribute or an address",
            _ => &short(asked.blocked),
        };
        let name = asked.directive();
        let line = format!("The page's own rules ({name}) do not allow {whom}.");
        page(vm).console.push(line);
    }
    good
}
/// An address as it is told: of what no server has, only the kind.
fn told_of(address: &str) -> String {
    let Some(mut url) = Url::parse(address, None) else {
        return address.into();
    };
    match &*url.scheme {
        "http" | "https" => {}
        "ws" => url.scheme = "http".into(),
        "wss" => url.scheme = "https".into(),
        other => return other.to_string(),
    }
    url.fragment = None;
    (url.username, url.password) = Default::default();
    url.href()
}
fn tell_later(vm: &mut Vm, r: Refusal) {
    let doc = r.doc;
    let untold = &mut policies(page(vm)).untold;
    if untold.len() >= WAITING {
        return;
    }
    untold.push_back(r);
    let realm = page(vm).realm_of_doc(doc);
    crate::task::queue_in(vm, realm, |vm, _| tell(vm), Value::UNDEFINED);
}
/// Tells of the refusal that waits longest: the element it was refused to, if
/// that is still in its document, or else the document or the worker.
fn tell(vm: &mut Vm) -> Res<()> {
    const KIND: &str = "securitypolicyviolation";
    let doc = page(vm).document;
    let untold = &mut policies(page(vm)).untold;
    let Some(at) = untold.iter().position(|r| Some(r.doc) == doc) else {
        return Ok(());
    };
    let Some(r) = untold.remove(at) else {
        return Ok(());
    };
    if !crate::event::is_awaited(vm, KIND) {
        return Ok(());
    }
    let p = page(vm);
    let is_there = |n: &NodeId| p.dom.node(*n).connected && p.dom.node(*n).doc == r.doc;
    let target = match r.whose.filter(is_there) {
        Some(n) => Target::Node(n),
        None if crate::workers::is_worker(vm) => Target::Obj(vm.global),
        None => Target::Node(r.doc),
    };
    let p = page(vm);
    let url = p
        .dom
        .document(r.doc)
        .map_or(String::new(), |d| d.url.clone());
    let of_web = url.starts_with("http");
    let referrer = crate::frame::referrer_of(p, r.doc);
    let place = r.place.unwrap_or(kobo_js::data::Place {
        name: String::new(),
        line: 0,
        column: 0,
    });
    let mut text = |t: &str| vm.new_str(t);
    let fields = [
        ("documentURI", text(&told_of(&url))),
        ("referrer", text(&referrer)),
        ("blockedURI", text(&r.blocked)),
        ("violatedDirective", text(r.directive)),
        ("effectiveDirective", text(r.directive)),
        ("originalPolicy", text(&r.policy)),
        ("sourceFile", text(&told_of(&place.name))),
        ("sample", text(&r.sample)),
        (
            "disposition",
            text(if r.tells_only { "report" } else { "enforce" }),
        ),
        ("statusCode", Value::from_u32(if of_web { 200 } else { 0 })),
        ("lineNumber", Value::from_u32(place.line)),
        ("columnNumber", Value::from_u32(place.column)),
    ];
    let how = How {
        bubbles: true,
        cancelable: false,
        composed: true,
    };
    let kind = &crate::kinds::SECURITY_POLICY_VIOLATION_EVENT;
    let e = crate::event::trusted(vm, kind, KIND, how, &fields);
    crate::event::dispatch(vm, target, e).map(|_| ())
}
/// Whether a document may use an address.
pub fn may_use(vm: &mut Vm, doc: NodeId, what: What, url: &str) -> bool {
    may_go(vm, (doc, None), what, url, None)
}
/// The same for an element, which hears of it when it may not.
pub fn may_show(vm: &mut Vm, n: NodeId, what: What, url: &str) -> bool {
    let doc = page(vm).dom.node(n).doc;
    may_go(vm, (doc, Some(n)), what, url, None)
}
/// `first` is the address that was asked for, when a server has sent the page
/// on from there. Only that one is told, for the other is news to the page.
fn may_go(
    vm: &mut Vm,
    (doc, whose): (NodeId, Option<NodeId>),
    what: What,
    url: &str,
    first: Option<&str>,
) -> bool {
    let Some(all) = of(vm, doc) else { return true };
    let Some(to) = Url::parse(url, None) else {
        return true;
    };
    // Nothing leaves the page for these.
    if what == What::Frame && matches!(&*to.scheme, "about" | "javascript") {
        return true;
    }
    let nonce = match (whose, what) {
        (Some(n), What::Sheet) => nonce_of(page(vm), n),
        (Some(n), What::Script) => nonce_of(page(vm), n),
        _ => String::new(),
    };
    let asked = Asked {
        doc,
        whose,
        what,
        blocked: first.unwrap_or(url),
        text: "",
    };
    // A script that is trusted may bring others, and it is one that starts a
    // worker or asks for a file by a call.
    let brings = matches!(what, What::Worker | What::Script) && whose.is_none();
    judge(vm, &all, &asked, |p, list| {
        nonce_counts(list, &nonce)
            || match brings && has(list, &Source::Dynamic) {
                true => true,
                false => p.names(list, &to, first.is_some()),
            }
    })
}
/// Whether the document whose scripts run now may use an address.
pub fn may_use_here(vm: &mut Vm, what: What, url: &str) -> bool {
    match page(vm).document {
        Some(doc) => may_use(vm, doc, what, url),
        None => true,
    }
}
/// The same for an address that a server has sent the page on to from another,
/// for an element or for the document whose scripts run now.
pub fn may_go_on(vm: &mut Vm, n: Option<NodeId>, what: What, (url, first): (&str, &str)) -> bool {
    let doc = n.map(|n| page(vm).dom.node(n).doc).or(page(vm).document);
    doc.is_none_or(|doc| may_go(vm, (doc, n), what, url, Some(first)))
}
/// Whether a server has sent the page on to another address.
pub fn went_on(asked: &str, came: &str) -> bool {
    let whole = |u: &str| u.split('#').next().unwrap_or("").to_string();
    !came.is_empty() && !asked.is_empty() && whole(asked) != whole(came)
}
/// An address without what may be nobody's business.
fn short(url: &str) -> String {
    let url = url.split(['?', '#']).next().unwrap_or("");
    url.chars().take(200).collect()
}
fn has(list: &[Source], s: &Source) -> bool {
    list.contains(s)
}
/// The nonce of an element. One in whose attributes another tag begins has
/// none: somebody has left a tag open before it, and took its nonce that way.
fn nonce_of(p: &mut Page, n: NodeId) -> String {
    let begins = |t: &str| {
        let t = t.to_ascii_lowercase();
        t.contains("<script") || t.contains("<style")
    };
    let mut all = p.dom.element(n).into_iter().flat_map(|e| e.attrs.iter());
    if all.any(|a| begins(&a.name.local) || begins(&a.value.to_str())) {
        return String::new();
    }
    crate::global::nonce_of(p, n)
}
fn nonce_counts(list: &[Source], nonce: &str) -> bool {
    let nonce = nonce.trim();
    !nonce.is_empty()
        && list
            .iter()
            .any(|s| matches!(s, Source::Nonce(n) if n == nonce))
}
/// Whether a script element may bring the file at an address. `parsed` says
/// that it stood in the HTML, and the second address, where there is one, is
/// what was asked for before a server sent the page on.
pub fn may_bring(vm: &mut Vm, n: NodeId, (url, first): (&str, Option<&str>), parsed: bool) -> bool {
    let doc = page(vm).dom.node(n).doc;
    let Some(all) = of(vm, doc) else { return true };
    let Some(to) = Url::parse(url, None) else {
        return true;
    };
    let nonce = nonce_of(page(vm), n);
    let sums = page(vm).dom.attr(n, &local_name!("integrity"));
    let sums = sums.map(Text::to_str).unwrap_or_default();
    let asked = Asked {
        doc,
        whose: Some(n),
        what: What::Script,
        blocked: first.unwrap_or(url),
        text: "",
    };
    judge(vm, &all, &asked, |p, list| {
        let known = |sum: &str| {
            list.iter()
                .any(|s| matches!(s, Source::Hash(h) if h == sum))
        };
        let mut named = sums.split_ascii_whitespace().peekable();
        nonce_counts(list, &nonce)
            || named.peek().is_some() && named.all(known)
            || match has(list, &Source::Dynamic) {
                true => !parsed,
                false => p.names(list, &to, first.is_some()),
            }
    })
}
/// Whether a module may import the one at an address. The nonce of the script
/// that began it goes for all it imports, and which script that was is not
/// known any more, so any nonce in the policy will do.
pub fn may_import(vm: &mut Vm, url: &str, kind: crate::modules::Type) -> bool {
    use crate::modules::Type;
    match kind {
        Type::JavaScript => {}
        Type::Css => return may_use_here(vm, What::Sheet, url),
        Type::Json | Type::Text => return may_use_here(vm, What::Connect, url),
    }
    let Some((doc, all)) = here(vm) else {
        return true;
    };
    let Some(to) = Url::parse(url, None) else {
        return true;
    };
    let asked = Asked {
        doc,
        whose: None,
        what: What::Script,
        blocked: url,
        text: "",
    };
    judge(vm, &all, &asked, |p, list| {
        has(list, &Source::Dynamic)
            || list.iter().any(|s| matches!(s, Source::Nonce(_)))
            || p.names(list, &to, false)
    })
}
/// Whether a text of the page may do something: that of a script or `style`
/// element, or for [`What::Handler`] and [`What::StyleHere`] one from an
/// attribute or an address.
pub fn may_run(vm: &mut Vm, n: Option<NodeId>, what: What, text: &str) -> bool {
    may_do(vm, n, what, text, false)
}
/// The same for a script element that another script has put into the page.
/// Where trusted scripts may bring others, that is as good as a file.
pub fn may_run_added(vm: &mut Vm, n: NodeId, text: &str) -> bool {
    may_do(vm, Some(n), What::Script, text, true)
}
fn may_do(vm: &mut Vm, n: Option<NodeId>, what: What, text: &str, added: bool) -> bool {
    let doc = n.map(|n| page(vm).dom.node(n).doc).or(page(vm).document);
    let Some((doc, all)) = doc.and_then(|d| Some((d, of(vm, d)?))) else {
        return true;
    };
    let is_element = matches!(what, What::Script | What::Style);
    let nonce = match n {
        Some(n) if is_element => nonce_of(page(vm), n),
        _ => String::new(),
    };
    let asked = Asked {
        doc,
        whose: n,
        what,
        blocked: "inline",
        text,
    };
    judge(vm, &all, &asked, |_, list| {
        // Whoever names single scripts does not mean all the others.
        let picks = list
            .iter()
            .any(|s| matches!(s, Source::Nonce(_) | Source::Hash(_) | Source::Dynamic));
        let hashes = is_element || has(list, &Source::Hashes);
        has(list, &Source::Inline) && !picks
            || added && has(list, &Source::Dynamic)
            || nonce_counts(list, &nonce)
            || hashes
                && list.iter().any(|s| {
                    matches!(s, Source::Hash(h) if crate::fetch::sha::matches(text.as_bytes(), h))
                })
    })
}
/// Whether a script may make others of a text, with `eval` and the like. This
/// is what the engine asks.
pub fn may_make(vm: &mut Vm) -> bool {
    if policies(page(vm)).asked {
        return true;
    }
    let Some((doc, all)) = here(vm) else {
        return true;
    };
    let asked = Asked {
        doc,
        whose: None,
        what: What::Script,
        blocked: "eval",
        text: "",
    };
    judge(vm, &all, &asked, |_, list| has(list, &Source::Eval))
}
/// Makes a script of a text that has been asked about already.
pub fn as_asked<T>(vm: &mut Vm, run: impl FnOnce(&mut Vm) -> Res<T>) -> Res<T> {
    let before = std::mem::replace(&mut policies(page(vm)).asked, true);
    let r = run(vm);
    policies(page(vm)).asked = before;
    r
}
/// The directive that asks for texts to have been looked at by a policy of the
/// page before they become markup.
const LOOKED: &str = "require-trusted-types-for";
impl Policy {
    fn wants_looked(&self) -> bool {
        self.list(&[LOOKED])
            .is_some_and(|l| has(l, &Source::Looked))
    }
}
/// Whether the document whose scripts run now wants to know who has looked at
/// a text, even if it holds nothing back.
pub fn wants_looked(vm: &mut Vm) -> bool {
    let p = page(vm);
    let Some(doc) = p.document else { return false };
    let all = policies(p).of.get(&doc);
    all.is_some_and(|all| all.iter().any(Policy::wants_looked))
}
/// Tells of a text that nobody has looked at. True when it may not be used.
/// `sink` names what it was given to.
pub fn refuses_text(vm: &mut Vm, sink: &str, text: &Text) -> bool {
    let Some((doc, all)) = here(vm) else {
        return false;
    };
    let mut refused = false;
    for p in all.iter().filter(|p| p.wants_looked()) {
        refused |= !p.tells_only;
        let begin = text.slice(0, text.len().min(40)).to_str();
        let refusal = Refusal {
            doc,
            whose: None,
            blocked: "trusted-types-sink".into(),
            directive: LOOKED,
            policy: p.text.clone(),
            sample: format!("{sink}|{begin}"),
            tells_only: p.tells_only,
            place: vm.place_now(),
        };
        tell_later(vm, refusal);
    }
    if refused {
        let line = format!("The page's own rules ({LOOKED}) do not allow this text for {sink}.");
        page(vm).console.push(line);
    }
    refused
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
