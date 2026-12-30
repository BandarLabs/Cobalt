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
//! what it was refused, by the event that sites listen for, and its server
//! where a policy names an address for it; see [`crate::reporting`]. A `sandbox` that a header asks for is made by [`crate::frame`].

use crate::embedding::Embeds;
use crate::event::{How, Target};
use crate::page::{page, Page, Part};
use crate::reporting::{self, Report, Says};
use crate::url::Url;
use kobo_dom::{local_name, NodeId, Text};
use kobo_js::{Res, Value, Vm};
use std::any::Any;
use std::collections::{HashMap, VecDeque};
use std::rc::Rc;
use std::sync::Arc;

/// What the header is called.
pub const HEADER: &str = "content-security-policy";
/// The header whose policies hold nothing back and only tell.
const TELLS_ONLY: &str = "content-security-policy-report-only";
/// How many refusals wait to be told of at once. A page can cause them without
/// end, and nobody reads the thousandth.
const WAITING: usize = 200;
/// How many addresses one policy may have its refusals sent to.
const NAMED: usize = 8;

/// What somebody wants to do, by the word that a policy has for it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum What {
    Script,
    Handler,
    /// A `javascript:` address that somebody is sent to.
    Address,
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
            What::Address => &["script-src-elem", "script-src", "default-src"],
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
    /// Only for WebAssembly.
    WasmEval,
    /// As [`Source::Eval`] for a page that has its texts looked at.
    LookedEval,
    /// Hashes count for what stands in attributes too.
    Hashes,
    /// Scripts that are trusted may bring others.
    Dynamic,
    /// Whoever is told of a refusal may see how the refused text begins.
    Sample,
    /// `'script'`, for which texts have to be looked at before they are used.
    Looked,
    /// The digest of an address, as it is written in the page.
    HashOfUrl(String),
    /// The digest of a text that may be made into a script.
    HashOfEval(String),
    /// As [`Source::Dynamic`], for what the digest of an address lets in.
    DynamicUrl,
    /// The server wants to hear what each script was, by a digest of this kind.
    Tell(&'static str),
    /// Rules for what is fetched ahead may stand in the page. They can do less
    /// than a script, so a page may let them in and no script.
    Rules,
}
#[derive(Clone, Debug, PartialEq, Eq)]
struct Place {
    scheme: Option<String>,
    /// Empty stands for all of them.
    host: String,
    /// `*.` stood before the host.
    below: bool,
    port: Option<String>,
    path: String,
}

/// Who is told of what a policy refuses.
#[derive(Debug, Default, PartialEq, Eq)]
struct Tells {
    /// Addresses that it names itself.
    urls: Vec<String>,
    /// The name of one that the page has named; see [`crate::reporting`]. It
    /// goes before the others.
    group: Option<String>,
}

/// One policy. Where a page has several, all of them have to agree.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
struct Policy {
    /// The address of the page that it came with, which `'self'` means.
    own: Option<Url>,
    says: Vec<(String, Vec<Source>)>,
    /// As it was written, for whoever is told of what it refused.
    text: String,
    /// It holds nothing back and only tells.
    tells_only: bool,
    /// The names that policies for texts may have, of `trusted-types`.
    names: Option<Vec<String>>,
    /// It came with the page, and does not stand in it.
    is_sent: bool,
    tells: Arc<Tells>,
}

impl Policy {
    fn read(text: &str, own: Option<&Url>) -> Option<Policy> {
        let mut says: Vec<(String, Vec<Source>)> = Vec::new();
        let mut names = None;
        let mut tells = Tells::default();
        for part in text.split(';') {
            // A sign that has no place in a policy makes all of its directive
            // mean nothing.
            let is_known = |c: char| c.is_ascii_graphic() || c.is_ascii_whitespace();
            if !part.chars().all(is_known) {
                continue;
            }
            let mut words = part.split_ascii_whitespace();
            let Some(name) = words.next().map(str::to_ascii_lowercase) else {
                continue;
            };
            // Of two with one name the first counts.
            if says.iter().all(|s| s.0 != name) {
                if name == NAMES {
                    names = Some(words.clone().map(str::to_string).collect());
                }
                match &*name {
                    "report-to" => tells.group = words.clone().next().map(str::to_string),
                    "report-uri" => {
                        let to = words.clone().take(NAMED);
                        let to = to.filter_map(|to| Some(Url::parse(to, own)?.href()));
                        tells.urls = to.collect();
                    }
                    _ => {}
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
            names,
            is_sent: true,
            tells: Arc::new(tells),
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
        let host = if p.host.is_empty() {
            true
        } else if p.below {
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
    // A page that is all in its address is alone in the world.
    if !matches!(&*own.scheme, "http" | "https" | "file") {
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
            "trusted-types-eval" => Source::LookedEval,
            "unsafe-hashes" => Source::Hashes,
            "strict-dynamic" => Source::Dynamic,
            "report-sample" => Source::Sample,
            "script" => Source::Looked,
            "strict-dynamic-url" => Source::DynamicUrl,
            "report-sha256" => Source::Tell("sha256"),
            "report-sha384" => Source::Tell("sha384"),
            "report-sha512" => Source::Tell("sha512"),
            "inline-speculation-rules" => Source::Rules,
            _ if small.starts_with("url-") => Source::HashOfUrl(digest(quoted.get(4..)?)?),
            _ if small.starts_with("eval-") => Source::HashOfEval(digest(quoted.get(5..)?)?),
            _ if small.starts_with("nonce-") => Source::Nonce(quoted[6..].into()),
            _ if small.starts_with("sha256-")
                || small.starts_with("sha384-")
                || small.starts_with("sha512-") =>
            {
                let (kind, sum) = quoted.split_at(6);
                Source::Hash(kind.to_ascii_lowercase() + sum)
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
    if host.is_empty() {
        return None;
    }
    Some(Source::Place(Place {
        scheme,
        host: if host == "*" { String::new() } else { host },
        below,
        port,
        path: path.into(),
    }))
}
/// A digest of the kinds that count, with the name of its kind in small letters.
fn digest(word: &str) -> Option<String> {
    let (kind, sum) = word.split_once('-')?;
    let kind = kind.to_ascii_lowercase();
    let is_sum = |c: char| c.is_ascii_alphanumeric() || "+/-_=".contains(c);
    let is_known = matches!(&*kind, "sha256" | "sha384" | "sha512");
    (is_known && !sum.is_empty() && sum.chars().all(is_sum)).then(|| format!("{kind}-{sum}"))
}
/// Whether a digest is that of a text.
fn is_of(digest: &str, text: &str) -> bool {
    crate::fetch::sha::matches(text.as_bytes(), digest)
}
/// The digest of a text, as somebody writes it who wants to let it in.
fn sum_of(text: &str) -> String {
    let sum = crate::fetch::sha::sha256(text.as_bytes());
    format!("sha256-{}", crate::fetch::load::base64(&sum))
}
impl Source {
    /// The word for it in a policy, if it names an address. The path is left
    /// out, as it does not count where a server has led to.
    fn written(&self) -> Option<String> {
        match self {
            Source::Any => Some("*".into()),
            Source::Own => Some("'self'".into()),
            Source::Scheme(s) => Some(format!("{s}:")),
            Source::Place(p) => {
                let scheme = p.scheme.as_ref().map(|s| format!("{s}://"));
                let below = if p.below { "*." } else { "" };
                let host = if p.host.is_empty() { "*" } else { &p.host };
                let port = p.port.as_ref().map(|n| format!(":{n}"));
                let (scheme, port) = (scheme.unwrap_or_default(), port.unwrap_or_default());
                Some(format!("{scheme}{below}{host}{port}"))
            }
            _ => None,
        }
    }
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
/// The words of every sandbox that the headers of an answer ask for.
pub fn sandboxes(headers: &[(String, String)]) -> Vec<Vec<String>> {
    let asks = |h: &&(String, String)| {
        h.0.eq_ignore_ascii_case(HEADER) && h.1.to_ascii_lowercase().contains("sandbox")
    };
    let mut out = Vec::new();
    for policy in headers.iter().filter(asks).flat_map(|h| h.1.split(',')) {
        let mut parts = policy.split(';').map(str::split_ascii_whitespace);
        let ours = parts.find_map(|mut words| {
            let is_it = words.next()?.eq_ignore_ascii_case("sandbox");
            is_it.then(|| words.map(str::to_ascii_lowercase).collect())
        });
        out.extend(ours);
    }
    out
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
    of: HashMap<NodeId, Rc<Vec<Policy>>>,
    /// What each document tells others of its address; see
    /// [`crate::fetch::policy`].
    told: HashMap<NodeId, &'static str>,
    /// What those take in that do not take in anything.
    embeds: HashMap<NodeId, Embeds>,
    /// The address of what a document is there to show; see [`shows`].
    shows: HashMap<NodeId, String>,
    /// The rules of whoever has given a blob an address, where there are any.
    blobs: HashMap<String, Handed>,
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
    /// Where the script stood that asked for it, or what is refused itself.
    place: Option<kobo_js::data::Place>,
    tells: Arc<Tells>,
    /// What a policy would have to name to let in the address, or the text for
    /// a script.
    url_sum: String,
    eval_sum: String,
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
        self.embeds.retain(|&n, _| !gone(n));
        self.shows.retain(|&n, _| !gone(n));
        self.untold.retain(|r| !gone(r.doc));
        for b in self.blobs.values_mut() {
            b.from = b.from.filter(|&n| !gone(n));
        }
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
            p.part::<Policies>().of.insert(doc, Rc::new(all));
        }
        if let Some(told) = crate::fetch::policy::of_answer(&p.options.headers) {
            // A page that has said something since means that.
            p.part::<Policies>().told.entry(doc).or_insert(told);
        }
    }
    p.part::<Policies>()
}
fn add(p: &mut Page, doc: NodeId, more: Vec<Policy>) {
    let all = policies(p).of.entry(doc).or_default();
    Rc::make_mut(all).extend(more);
}
/// What the server has said of the document in a frame.
pub fn given(p: &mut Page, doc: NodeId, url: &str, head: &crate::net::Head) {
    let own = Url::parse(url, None);
    let all = of_answer(&head.headers, own.as_ref());
    if !all.is_empty() {
        add(p, doc, all);
    }
    crate::fetch::required::given(p, doc, &head.headers);
    if let Some(told) = crate::fetch::policy::of_answer(&head.headers) {
        policies(p).told.insert(doc, told);
    }
    reporting::given(p, doc, url, &head.headers);
    crate::allow::given(p, doc, &head.headers);
    crate::document_policy::given(p, doc, &head.headers);
    crate::embedding::given(p, doc, url, &head.headers);
    let embeds = Embeds::read(url, &head.headers);
    if embeds != Embeds::Anything {
        policies(p).embeds.insert(doc, embeds);
    }
}
/// What a document takes in from other sites.
pub fn embeds(p: &Page, doc: NodeId) -> Embeds {
    let all = p.part_ref::<Policies>();
    if let Some(&own) = all.and_then(|all| all.embeds.get(&doc)) {
        return own;
    }
    if doc != p.main_doc() {
        return Embeds::Anything;
    }
    let url = p.dom.document(doc).map_or("", |d| &d.url);
    Embeds::read(url, &p.options.headers)
}
/// A document shows a picture or a film that a frame was sent to. What a site
/// lets its pages bring in is not about that one thing.
pub fn shows(p: &mut Page, doc: NodeId, url: &str) {
    if any_for(p, doc) {
        policies(p).shows.insert(doc, url.into());
    }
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
    crate::fetch::required::inherit(p, doc, from);
    let all = policies(p);
    if let Some(list) = all.of.get(&from).cloned() {
        all.of.insert(doc, list);
    }
    if let Some(told) = all.told.get(&from).copied() {
        all.told.insert(doc, told);
    }
    reporting::inherit(p, doc, from);
    crate::document_policy::inherit(p, doc, from);
    crate::embedding::inherit(p, doc, from);
    let taken = embeds(p, from);
    if taken != Embeds::Anything {
        policies(p).embeds.insert(doc, taken);
    }
}
/// The rules that one document leaves to another which has no server to say any:
/// one that is read from its own address, or from a blob. Otherwise such a page
/// would be a way around them, and one from a blob even acts for the same site.
#[derive(Clone, Default)]
pub struct Handed {
    all: Option<Rc<Vec<Policy>>>,
    told: Option<&'static str>,
    pub embeds: Embeds,
    from: Option<NodeId>,
}
/// Those that a page at an address will have, which `from` leads to. A blob has
/// them from the document that has made its address. They are noted when the
/// page is sent there, as that document may be gone when it comes.
pub fn handed(p: &mut Page, url: &str, from: Option<NodeId>) -> Handed {
    if url.starts_with("blob:") {
        let url = url.split('#').next().unwrap_or(url);
        return policies(p).blobs.get(url).cloned().unwrap_or_default();
    }
    match from {
        Some(from) if url.starts_with("data:") => rules_of(p, from),
        _ => Handed::default(),
    }
}
fn rules_of(p: &mut Page, from: NodeId) -> Handed {
    let all = policies(p);
    Handed {
        all: all.of.get(&from).cloned(),
        told: all.told.get(&from).copied(),
        embeds: embeds(p, from),
        from: Some(from),
    }
}
impl Handed {
    /// The document that they are from, which has to stay until they are given.
    pub fn node(&self) -> Option<NodeId> {
        self.from
    }
}
/// Gives a document what [`handed`] has noted for it, in place of what it has
/// from the page around it.
pub fn hand(p: &mut Page, doc: NodeId, it: Handed) {
    let all = policies(p);
    all.of.remove(&doc);
    all.told.remove(&doc);
    all.embeds.remove(&doc);
    crate::fetch::required::forget(p, doc);
    reporting::forget(p, doc);
    crate::document_policy::forget(p, doc);
    crate::embedding::forget(p, doc);
    let all = policies(p);
    if let Some(list) = it.all {
        all.of.insert(doc, list);
    }
    if let Some(told) = it.told {
        all.told.insert(doc, told);
    }
    if it.embeds != Embeds::Anything {
        all.embeds.insert(doc, it.embeds);
    }
    // Where to tell of it is asked of the document itself if it is there still.
    if let Some(from) = it.from {
        crate::fetch::required::inherit(p, doc, from);
        reporting::inherit(p, doc, from);
        crate::document_policy::inherit(p, doc, from);
        crate::embedding::inherit(p, doc, from);
    }
}
/// Nothing is at these addresses any more.
pub fn forget_blobs(p: &mut Page, gone: &[String]) {
    let all = &mut policies(p).blobs;
    gone.iter().for_each(|url| drop(all.remove(url)));
}
/// The running window or worker has given a blob an address, or taken it back.
pub fn note_blob(vm: &mut Vm, url: &str, there: bool) {
    let p = page(vm);
    if !there {
        policies(p).blobs.remove(url);
        return;
    }
    let Some(doc) = p.document else { return };
    let own = rules_of(p, doc);
    let is_ruled = own.all.is_some()
        || own.told.is_some()
        || own.embeds != Embeds::Anything
        || crate::fetch::required::asks_of(p, doc);
    if is_ruled {
        policies(p).blobs.insert(url.into(), own);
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
/// Whether a document has a policy that holds and names a directive which is a
/// wish of its own and no list.
pub fn says(p: &Page, doc: NodeId, name: &str) -> bool {
    let is_said = |all: &[Policy]| {
        all.iter()
            .any(|p| !p.tells_only && p.says.iter().any(|s| s.0 == name))
    };
    let all = p.part_ref::<Policies>();
    if all.is_some_and(|all| all.read) || doc != p.main_doc() {
        let own = all.and_then(|all| all.of.get(&doc));
        return own.is_some_and(|all| is_said(all));
    }
    // Nobody has looked at the page's own headers yet.
    is_said(&of_answer(&p.options.headers, None))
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
    // An empty page, or one from a blob, has the address of whoever made it.
    let made = match p.origin_of(p.realm_of_doc(doc)) {
        Some(o @ crate::windows::Origin::Known(_)) => Url::parse(o.text(), None),
        _ => None,
    };
    let own = made.or_else(|| Url::parse(&p.dom.document(doc)?.url, None));
    let mut all = of_headers(std::iter::once(content.as_str()), own.as_ref());
    for policy in &mut all {
        policy.is_sent = false;
        let not_here = ["frame-ancestors", "report-uri", "sandbox"];
        policy.says.retain(|s| !not_here.contains(&&*s.0));
        let group = policy.tells.group.clone();
        let urls = Vec::new();
        policy.tells = Arc::new(Tells { urls, group });
    }
    crate::css::style::read_all_inline(vm, doc);
    add(page(vm), doc, all);
}
/// The policies of the document whose scripts run now.
fn here(vm: &mut Vm) -> Option<(NodeId, Rc<Vec<Policy>>)> {
    let doc = page(vm).document?;
    Some((doc, of(vm, doc)?))
}
/// Whether the document of an element has any. Most have none, and then what
/// would be asked about need not be made ready.
pub fn has_rules(vm: &mut Vm, n: NodeId) -> bool {
    let p = page(vm);
    let doc = p.dom.node(n).doc;
    any_for(p, doc)
}
/// Whether the server of a document has sent rules with it.
pub fn is_sent_with_rules(p: &mut Page, doc: NodeId) -> bool {
    let all = policies(p).of.get(&doc);
    all.is_some_and(|all| all.iter().any(|p| p.is_sent))
}
/// The same for the document in the window that an element belongs to, which
/// the documents without a window of their own go by too.
pub fn is_ruled(vm: &mut Vm, n: NodeId) -> bool {
    let p = page(vm);
    if policies(p).of.is_empty() {
        return false;
    }
    let doc = p.dom.node(n).doc;
    let shown = p.doc_of(p.realm_of_doc(doc));
    let all = &policies(p).of;
    all.contains_key(&doc) || shown.is_some_and(|d| all.contains_key(&d))
}
/// The same for the document whose scripts run now.
pub fn has_rules_here(vm: &mut Vm) -> bool {
    let p = page(vm);
    let doc = p.document;
    doc.is_some_and(|doc| policies(p).of.contains_key(&doc))
}
/// Whether a document has any rules at all.
pub fn any_for(p: &mut Page, doc: NodeId) -> bool {
    policies(p).of.contains_key(&doc)
}
fn of(vm: &mut Vm, doc: NodeId) -> Option<Rc<Vec<Policy>>> {
    let all = policies(page(vm)).of.get(&doc)?;
    (!all.is_empty()).then(|| all.clone())
}

// ---- Questions ----

/// What somebody asked for, as whoever is told of a refusal sees it.
struct Asked<'a> {
    /// The document whose rules hold.
    doc: NodeId,
    /// The element that the text belongs to. Of an address that was refused
    /// the document hears.
    whose: Option<NodeId>,
    what: What,
    /// The address, or the word for what has none.
    blocked: &'a str,
    /// The text, when it was one.
    text: &'a str,
    /// The line of the page that the text begins in, if that is known.
    line: Option<u32>,
    /// The address of a script as it is written in the page.
    written: Option<&'a str>,
}
impl Asked<'_> {
    fn directive(&self) -> &'static str {
        // An address that is a script is no attribute, though it is asked
        // about like one.
        match (self.what, self.blocked, self.whose) {
            (What::Script, "eval" | "wasm-eval", _) => "script-src",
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
    for p in all.iter() {
        let Some(list) = p.list(names).filter(|list| !ok(p, list)) else {
            continue;
        };
        good &= p.tells_only;
        let sample = has(list, &Source::Sample).then(|| begin_of(asked.text));
        let refusal = Refusal {
            doc: asked.doc,
            whose: asked.whose,
            blocked: blocked_of(vm, asked),
            directive: asked.directive(),
            policy: p.text.clone(),
            sample: sample.unwrap_or_default(),
            tells_only: p.tells_only,
            place: match asked.line {
                Some(line) => Some(kobo_js::data::Place {
                    name: crate::windows::address_of(page(vm), asked.doc),
                    line,
                    column: 1,
                }),
                None => vm.place_now(),
            },
            tells: p.tells.clone(),
            url_sum: asked
                .written
                .map_or(String::new(), |w| format!("url-{}", sum_of(w))),
            eval_sum: match asked.blocked {
                "eval" => format!("eval-{}", sum_of(asked.text)),
                _ => String::new(),
            },
        };
        tell_later(vm, refusal);
    }
    if !good {
        let whom = match (asked.blocked, asked.what) {
            ("", _) => "a thing without an address",
            ("eval", _) => "to make a script of a text",
            ("wasm-eval", _) => "WebAssembly",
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
/// What was refused, as it is told. Where a frame of another site was led is
/// the business of that site, of which only the name is told.
fn blocked_of(vm: &mut Vm, asked: &Asked) -> String {
    let told = told_of(asked.blocked);
    if !matches!(asked.what, What::Frame | What::Object) || !told.starts_with("http") {
        return told;
    }
    let p = page(vm);
    let own = p.origin_of(p.realm_of_doc(asked.doc));
    let origin = crate::url::origin(&told);
    match own.is_some_and(|own| own.text() == origin) {
        true => told,
        false => origin,
    }
}
/// The file that a script stands in, as it is told: without what is asked of
/// the server.
fn file_of(name: &str) -> String {
    let Some(mut url) = Url::parse(name, None) else {
        return String::new();
    };
    if !matches!(&*url.scheme, "http" | "https" | "ws" | "wss") {
        return url.scheme;
    }
    (url.fragment, url.query) = (None, None);
    (url.username, url.password) = Default::default();
    url.href()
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
#[cfg_attr(not(feature = "sound"), allow(unused_mut))]
fn tell_later(vm: &mut Vm, mut r: Refusal) {
    // A scope that makes sound has no document to tell, but its window has.
    #[cfg(feature = "sound")]
    if let Some(doc) = crate::audio::owner_doc(page(vm), r.doc) {
        r.doc = doc;
    }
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
    report(vm, &r);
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
    let (url_sum, eval_sum) = (text(&r.url_sum), text(&r.eval_sum));
    let fields = [
        ("documentURI", text(&told_of(&url))),
        ("referrer", text(&referrer)),
        ("blockedURI", text(&r.blocked)),
        ("violatedDirective", text(r.directive)),
        ("effectiveDirective", text(r.directive)),
        ("originalPolicy", text(&r.policy)),
        ("sourceFile", text(&file_of(&place.name))),
        ("sample", text(&r.sample)),
        (
            "disposition",
            text(if r.tells_only { "report" } else { "enforce" }),
        ),
        ("statusCode", Value::from_u32(if of_web { 200 } else { 0 })),
        ("lineNumber", Value::from_u32(place.line)),
        ("columnNumber", Value::from_u32(place.column)),
        ("urlHash", url_sum),
        ("evalHash", eval_sum),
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
/// Tells the server of a refusal, and whoever reads the reports of the page.
fn report(vm: &mut Vm, r: &Refusal) {
    let p = page(vm);
    let url = p.dom.document(r.doc).map_or("", |d| &d.url).to_string();
    let referrer = crate::frame::referrer_of(p, r.doc);
    let (kind, body, old) = letters(r, &url, &referrer);
    if !r.tells.urls.is_empty() && r.tells.group.is_none() {
        reporting::send_plain(vm, r.doc, &r.tells.urls, &old);
    }
    let to = r.tells.group.as_deref();
    reporting::file(vm, r.doc, to, Report::new(kind, told_of(&url), body));
}
/// What is said of a refusal: the kind and the body of the report, and the text
/// of the older letter.
fn letters(r: &Refusal, url: &str, referrer: &str) -> (&'static str, reporting::Body, String) {
    let text = |t: &str| Says::Text(t.into());
    let status = Says::Number(if url.starts_with("http") { 200.0 } else { 0.0 });
    let place = r.place.as_ref().filter(|p| !p.name.is_empty());
    let file = place.map_or(Says::Nothing, |p| text(&file_of(&p.name)));
    let line = place.map_or(Says::Nothing, |p| Says::Number(f64::from(p.line)));
    let column = place.map_or(Says::Nothing, |p| Says::Number(f64::from(p.column)));
    let how = if r.tells_only { "report" } else { "enforce" };
    let mut old = vec![
        ("document-uri", text(&told_of(url))),
        ("referrer", text(referrer)),
        ("violated-directive", text(r.directive)),
        ("effective-directive", text(r.directive)),
        ("original-policy", text(&r.policy)),
        ("disposition", text(how)),
        ("blocked-uri", text(&r.blocked)),
        ("status-code", status.clone()),
        ("script-sample", text(&r.sample)),
    ];
    if place.is_some() {
        old.push(("source-file", file.clone()));
        old.push(("line-number", line.clone()));
        old.push(("column-number", column.clone()));
    }
    for (name, sum) in [("url-hash", &r.url_sum), ("eval-hash", &r.eval_sum)] {
        if !sum.is_empty() {
            old.push((name, text(sum)));
        }
    }
    let body = vec![
        ("documentURL", text(&told_of(url))),
        ("referrer", text(referrer)),
        ("blockedURL", text(&r.blocked)),
        ("effectiveDirective", text(r.directive)),
        ("originalPolicy", text(&r.policy)),
        ("sourceFile", file),
        ("sample", text(&r.sample)),
        ("disposition", text(how)),
        ("statusCode", status),
        ("lineNumber", line),
        ("columnNumber", column),
    ];
    let old = reporting::json(&[("csp-report", Says::Inner(old))]);
    (reporting::VIOLATION, body, old)
}
/// Whether a document may use an address.
pub fn may_use(vm: &mut Vm, doc: NodeId, what: What, url: &str) -> bool {
    may_go(vm, (doc, None), what, url, None)
}
/// The same for an element, whose nonce may say that it may.
pub fn may_show(vm: &mut Vm, n: NodeId, what: What, url: &str) -> bool {
    let doc = page(vm).dom.node(n).doc;
    may_go(vm, (doc, Some(n)), what, url, None)
}
/// The same for a file that a header names, with the nonce that it says.
pub fn may_use_with(vm: &mut Vm, doc: NodeId, nonce: &str, what: What, url: &str) -> bool {
    may_go_by(vm, doc, (nonce.into(), false), what, url, None)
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
    let nonce = match (whose, what) {
        (Some(n), What::Sheet | What::Script) if of(vm, doc).is_some() => nonce_of(page(vm), n),
        _ => String::new(),
    };
    // A script that is trusted may bring others, and it is one that starts a
    // worker or asks for a file by a call.
    let brings = matches!(what, What::Worker | What::Script) && whose.is_none();
    may_go_by(vm, doc, (nonce, brings), what, url, first)
}
fn may_go_by(
    vm: &mut Vm,
    doc: NodeId,
    (nonce, brings): (String, bool),
    what: What,
    url: &str,
    first: Option<&str>,
) -> bool {
    let Some(all) = of(vm, doc) else { return true };
    let Some(to) = Url::parse(url, None) else {
        return true;
    };
    if matches!(what, What::Picture | What::Media) {
        let shown = policies(page(vm)).shows.get(&doc);
        if shown.is_some_and(|shown| shown == first.unwrap_or(url)) {
            return true;
        }
    }
    // Nothing leaves the page for these.
    if what == What::Frame && matches!(&*to.scheme, "about" | "javascript") {
        return true;
    }
    // Rules that only tell are asked before an open line gives way to a safe
    // one, as somebody who wants to know of those has written them.
    let is_twin = first.is_some() && page(vm).wire.borrow().was_named_open(url);
    let named = is_twin.then(|| Url {
        scheme: "http".into(),
        ..to.clone()
    });
    let asked = Asked {
        doc,
        whose: None,
        what,
        blocked: first.unwrap_or(url),
        text: "",
        line: None,
        // How a script has written it is not known here.
        written: (what == What::Script).then(|| first.unwrap_or(url)),
    };
    judge(vm, &all, &asked, |p, list| {
        let to = named.as_ref().filter(|_| p.tells_only).unwrap_or(&to);
        let names = |redirected| p.names(list, to, redirected);
        nonce_counts(list, &nonce)
            || match (brings && has(list, &Source::Dynamic), asked.written) {
                (true, _) => true,
                (_, Some(w)) => by_sum(list, to, w).unwrap_or_else(|| names(first.is_some())),
                _ => names(first.is_some()),
            }
    })
}
/// The rules that a request takes along, for whoever sends it to look at when a
/// server leads it elsewhere. The page is told of what they refuse when the
/// answer is there.
#[derive(Clone, Default)]
pub struct Ways(Option<Arc<Vec<(Policy, Vec<Source>)>>>);
impl std::fmt::Debug for Ways {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        write!(f, "Ways({})", self.0.as_ref().map_or(0, |all| all.len()))
    }
}
impl Ways {
    pub fn lead_to(&self, url: &Url) -> bool {
        let all = self.0.iter().flat_map(|all| all.iter());
        { all }.all(|(p, list)| p.names(list, url, true))
    }
    /// Those of a document for one kind of thing. Rules that let something
    /// through by more than its address are asked when it has come.
    pub fn of(p: &Page, doc: NodeId, what: What) -> Ways {
        let all = p.part_ref::<Policies>().and_then(|all| all.of.get(&doc));
        let Some(all) = all else {
            return Ways::default();
        };
        let more = |s: &Source| {
            let by_file = matches!(s, Source::HashOfUrl(_) | Source::DynamicUrl);
            by_file || matches!(s, Source::Nonce(_) | Source::Hash(_) | Source::Dynamic)
        };
        let all = all.iter().filter(|p| !p.tells_only).filter_map(|p| {
            let list = p.list(what.names())?;
            (!list.iter().any(more)).then(|| {
                let bare = Policy {
                    own: p.own.clone(),
                    ..Policy::default()
                };
                (bare, list.to_vec())
            })
        });
        let all: Vec<_> = all.collect();
        Ways((!all.is_empty()).then(|| Arc::new(all)))
    }
    /// As text, for a host that sends requests from another process: the page
    /// that each list came with, and what the list names.
    pub fn written(&self) -> Vec<(String, String)> {
        let all = self.0.iter().flat_map(|all| all.iter());
        let all = all.map(|(p, list)| {
            let words: Vec<String> = list.iter().filter_map(Source::written).collect();
            let own = p.own.as_ref().map_or(String::new(), Url::href);
            (own, words.join(" "))
        });
        all.collect()
    }
    /// What [`Ways::written`] has written. A list that says nothing that is
    /// understood lets nothing through.
    pub fn read(all: impl IntoIterator<Item = (String, String)>) -> Ways {
        let all = all.into_iter().map(|(own, words)| {
            let bare = Policy {
                own: Url::parse(&own, None),
                ..Policy::default()
            };
            let list = words.split_ascii_whitespace().filter_map(source);
            (bare, list.collect())
        });
        let all: Vec<_> = all.collect();
        Ways((!all.is_empty()).then(|| Arc::new(all)))
    }
    pub fn and(self, other: Ways) -> Ways {
        match (self.0, other.0) {
            (Some(a), Some(b)) => Ways(Some(Arc::new(a.iter().chain(b.iter()).cloned().collect()))),
            (a, b) => Ways(a.or(b)),
        }
    }
}
/// The word for what a request is for, by what it is going to be.
pub fn what_for(dest: &str) -> What {
    match dest {
        "script" => What::Script,
        #[cfg(feature = "sound")]
        "audioworklet" => What::Script,
        "style" => What::Sheet,
        "image" => What::Picture,
        "font" => What::Font,
        "audio" | "video" | "track" => What::Media,
        "iframe" | "frame" => What::Frame,
        "object" | "embed" => What::Object,
        "worker" | "sharedworker" => What::Worker,
        _ => What::Connect,
    }
}
/// Whether two documents go by the very same policies, as one does that was
/// made by the other.
pub fn is_same(vm: &mut Vm, a: NodeId, b: NodeId) -> bool {
    match (of(vm, a), of(vm, b)) {
        (Some(a), Some(b)) => Rc::ptr_eq(&a, &b),
        (None, None) => true,
        _ => false,
    }
}
/// An `object` or `embed` is there that names no address. Only rules that let in
/// none at all are against it. There is nothing to be kept from showing, but the
/// page is told as it is of the others.
pub fn embeds_nothing(vm: &mut Vm, n: NodeId) {
    let p = page(vm);
    let doc = p.dom.node(n).doc;
    if !p.dom.has_attr(n, &local_name!("type")) {
        return;
    }
    let Some(all) = of(vm, doc) else { return };
    let asked = Asked {
        doc,
        whose: None,
        what: What::Object,
        blocked: "",
        text: "",
        line: None,
        written: None,
    };
    judge(vm, &all, &asked, |_, list| !list.is_empty());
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
/// Whether a server has sent the page on to another address. The safe address in
/// place of an open one is nobody's doing but ours.
pub fn went_on(asked: &str, came: &str) -> bool {
    let whole = |u: &str| u.split('#').next().unwrap_or("").to_string();
    let (asked, came) = (whole(asked), whole(came));
    let is_same = asked == came || crate::safe::is_safe_twin(&asked, &came);
    !came.is_empty() && !asked.is_empty() && !is_same
}
/// An address without what may be nobody's business.
fn short(url: &str) -> String {
    let url = url.split(['?', '#']).next().unwrap_or("");
    url.chars().take(200).collect()
}
fn has(list: &[Source], s: &Source) -> bool {
    list.contains(s)
}
/// Whether a list that names scripts by the digests of their addresses has the
/// one that is written so. Whoever names single scripts does not mean all that
/// their servers have, so the names of servers count for nothing beside them.
fn by_sum(list: &[Source], to: &Url, written: &str) -> Option<bool> {
    let mut sums = list.iter().filter_map(|s| match s {
        Source::HashOfUrl(sum) => Some(sum),
        _ => None,
    });
    let first = sums.next()?;
    let of_web = matches!(&*to.scheme, "http" | "https");
    Some(of_web && (is_of(first, written) || sums.any(|sum| is_of(sum, written))))
}
/// The nonce of an element. One in whose attributes another tag begins has
/// none: somebody has left a tag open before it, and took its nonce that way.
fn nonce_of(p: &mut Page, n: NodeId) -> String {
    let begins = |t: &str| {
        let t = t.to_ascii_lowercase();
        ["<script", "<style", "<link"].iter().any(|w| t.contains(w))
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
    let written = {
        let dom = &page(vm).dom;
        let own = dom.attr(n, &local_name!("src"));
        let own = own.or_else(|| dom.attr(n, &local_name!("href")));
        own.map(Text::to_str)
    };
    let written = written.as_deref().unwrap_or(first.unwrap_or(url)).trim();
    let asked = Asked {
        doc,
        whose: None,
        what: What::Script,
        blocked: first.unwrap_or(url),
        text: "",
        line: None,
        written: Some(written),
    };
    judge(vm, &all, &asked, |p, list| {
        let known = |sum: &str| {
            list.iter()
                .any(|s| matches!(s, Source::Hash(h) if h == sum))
        };
        // What is not known is passed over, as when the file is looked at.
        let strong = |s: &&str| {
            ["sha256-", "sha384-", "sha512-"]
                .iter()
                .any(|k| s.starts_with(k))
        };
        let plain = |s: &'_ str| s.split('?').next().unwrap_or("").to_string();
        let mut named = sums.split_ascii_whitespace();
        let mut named = named.by_ref().filter(strong).map(plain).peekable();
        nonce_counts(list, &nonce)
            || named.peek().is_some() && named.all(|s| known(&s))
            || match (by_sum(list, &to, written), has(list, &Source::Dynamic)) {
                (Some(true), _) => true,
                (_, true) => !parsed,
                (Some(false), _) => !parsed && has(list, &Source::DynamicUrl),
                (None, _) => {
                    !parsed && has(list, &Source::DynamicUrl) || p.names(list, &to, first.is_some())
                }
            }
    })
}
/// Whether a module may import the one at an address. The nonce of the script
/// that began it goes for all it imports, and which script that was is not
/// known any more, so any nonce in the policy will do.
///
/// `first` is what was asked for, where a server has sent the page on.
pub fn may_import(
    vm: &mut Vm,
    (url, first): (&str, Option<&str>),
    kind: crate::modules::Type,
) -> bool {
    use crate::modules::Type;
    let other = match kind {
        Type::JavaScript => None,
        Type::Css => Some(What::Sheet),
        Type::Json | Type::Text => Some(What::Connect),
    };
    if let Some(what) = other {
        return match first {
            Some(first) => may_go_on(vm, None, what, (url, first)),
            None => may_use_here(vm, what, url),
        };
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
        blocked: first.unwrap_or(url),
        text: "",
        line: None,
        written: Some(first.unwrap_or(url)),
    };
    judge(vm, &all, &asked, |p, list| {
        has(list, &Source::Dynamic)
            || has(list, &Source::DynamicUrl)
            || list.iter().any(|s| matches!(s, Source::Nonce(_)))
            || by_sum(list, &to, first.unwrap_or(url))
                .unwrap_or_else(|| p.names(list, &to, first.is_some()))
    })
}
/// The same for what the script of a worker says in its text that it imports.
/// It is brought for whoever has made the worker, by the rules for workers
/// there, and the worker's own rules hold too.
pub fn may_bring_worker(
    vm: &mut Vm,
    (url, first): (&str, Option<&str>),
    kind: crate::modules::Type,
) -> bool {
    let (own, maker) = (page(vm).document, crate::workers::maker_doc(vm));
    let Some(maker) = maker else {
        return may_import(vm, (url, first), kind);
    };
    if !may_go(vm, (maker, None), What::Worker, url, first) {
        return false;
    }
    own.is_some_and(|own| is_same(vm, own, maker)) || may_import(vm, (url, first), kind)
}
/// Whether a text of the page may do something: that of a script or `style`
/// element, or for [`What::Handler`], [`What::StyleHere`] and [`What::Address`]
/// one from an attribute or an address, which stands there as a whole.
pub fn may_run(vm: &mut Vm, n: Option<NodeId>, what: What, text: &str) -> bool {
    may_do(vm, n, what, text, (By::Page, None))
}
/// The same for a script that the parser has read, with the line of the page
/// that it begins in.
pub fn may_run_at(vm: &mut Vm, n: NodeId, text: &str, line: u32) -> bool {
    may_do(vm, Some(n), What::Script, text, (By::Page, Some(line)))
}
/// The same for a script element that another script has put into the page.
/// Where trusted scripts may bring others, that is as good as a file.
pub fn may_run_added(vm: &mut Vm, n: NodeId, text: &str) -> bool {
    may_do(vm, Some(n), What::Script, text, (By::Script, None))
}
/// The same for a script element that holds rules for what is fetched ahead,
/// see [`crate::speculation`], whoever has put it there. Its line is known when
/// that was the parser.
pub fn may_add_rules(vm: &mut Vm, n: NodeId, text: &str, line: Option<u32>) -> bool {
    let by = By::Rules(line.is_none());
    may_do(vm, Some(n), What::Script, text, (by, line))
}
/// How a text has come into the page.
#[derive(Clone, Copy, PartialEq, Eq)]
enum By {
    Page,
    Script,
    /// It is no script but rules, and says whether a script has added them.
    Rules(bool),
}
fn may_do(
    vm: &mut Vm,
    n: Option<NodeId>,
    what: What,
    text: &str,
    (by, line): (By, Option<u32>),
) -> bool {
    let added = matches!(by, By::Script | By::Rules(true));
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
        line,
        written: None,
    };
    judge(vm, &all, &asked, |_, list| {
        // Whoever names single scripts does not mean all the others.
        let picks = list
            .iter()
            .any(|s| matches!(s, Source::Nonce(_) | Source::Hash(_) | Source::Dynamic));
        let hashes = is_element || has(list, &Source::Hashes);
        has(list, &Source::Inline) && !picks
            || matches!(by, By::Rules(_)) && has(list, &Source::Rules)
            || added && has(list, &Source::Dynamic)
            || nonce_counts(list, &nonce)
            || hashes
                && list.iter().any(|s| {
                    matches!(s, Source::Hash(h) if crate::fetch::sha::matches(text.as_bytes(), h))
                })
    })
}
/// Whether a text is being made into a script that has been asked about.
pub fn is_asked(vm: &mut Vm) -> bool {
    policies(page(vm)).asked
}
/// Whether a script may make others of a text, with `eval` and the like.
pub fn may_make(vm: &mut Vm, text: &str) -> bool {
    let Some((doc, all)) = here(vm) else {
        return true;
    };
    let asked = Asked {
        doc,
        whose: None,
        what: What::Script,
        blocked: "eval",
        text,
        line: None,
        written: None,
    };
    let is_looked = all.iter().any(|p| !p.tells_only && p.wants_looked());
    judge(vm, &all, &asked, |_, list| {
        // Whoever names single texts does not mean all the others.
        let mut sums = list.iter().filter_map(|s| match s {
            Source::HashOfEval(sum) => Some(sum),
            _ => None,
        });
        let is_named = sums.clone().any(|sum| is_of(sum, text));
        is_named
            || sums.next().is_none() && has(list, &Source::Eval)
            || is_looked && has(list, &Source::LookedEval)
    })
}
/// Whether a page may have WebAssembly.
#[cfg(feature = "wasm")]
pub fn may_compile(vm: &mut Vm) -> bool {
    let Some((doc, all)) = here(vm) else {
        return true;
    };
    let asked = Asked {
        doc,
        whose: None,
        what: What::Script,
        blocked: "wasm-eval",
        text: "",
        line: None,
        written: None,
    };
    judge(vm, &all, &asked, |_, list| {
        has(list, &Source::Eval) || has(list, &Source::WasmEval)
    })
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
/// The one that names the policies which may look at them.
const NAMES: &str = "trusted-types";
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
impl Policy {
    /// Whether a policy for texts may have a name. `is_new` says that no other
    /// has it.
    fn names_policy(&self, name: &str, is_new: bool) -> bool {
        let Some(names) = &self.names else {
            return true;
        };
        let word = |w: &str| names.iter().any(|n| n.eq_ignore_ascii_case(w));
        // Whatever else a rule has in it is no name and allows none.
        let fits = |c: char| c.is_ascii_alphanumeric() || "-#=_/@.%".contains(c);
        let is_named = || name.chars().all(fits) && names.iter().any(|n| n == name);
        (is_new || word("'allow-duplicates'")) && (word("*") || is_named())
    }
}
/// Whether a script may make a policy of this name. The page is told of every
/// one that it may not.
pub fn may_have_policy(vm: &mut Vm, name: &str, is_new: bool) -> bool {
    let Some((doc, all)) = here(vm) else {
        return true;
    };
    let mut good = true;
    for p in all.iter().filter(|p| !p.names_policy(name, is_new)) {
        good &= p.tells_only;
        let refusal = Refusal {
            doc,
            whose: None,
            blocked: "trusted-types-policy".into(),
            directive: NAMES,
            policy: p.text.clone(),
            sample: begin_of(name),
            tells_only: p.tells_only,
            place: vm.place_now(),
            tells: p.tells.clone(),
            url_sum: String::new(),
            eval_sum: String::new(),
        };
        tell_later(vm, refusal);
    }
    good
}
/// How a text begins, as far as whoever is told of a refusal may see it.
fn begin_of(text: &str) -> String {
    let mut units = 0;
    let short = text.chars().take_while(|c| {
        units += c.len_utf16();
        units <= 40
    });
    short.collect()
}
/// Tells of a text that nobody has looked at. True when it may not be used.
/// `sink` names what it was given to.
pub fn refuses_text(vm: &mut Vm, sink: &str, text: &Text) -> bool {
    let Some((doc, all)) = here(vm) else {
        return false;
    };
    let mut refused = false;
    // Of what makes functions the beginning would always be the same.
    let own = match sink {
        "Function" => (0..text.len().min(40)).find(|&i| text.at(i) == u16::from(b'(')),
        _ => None,
    };
    let own = own.unwrap_or(0);
    let begin = text.slice(own, text.len().min(own + 40)).to_str();
    for p in all.iter().filter(|p| p.wants_looked()) {
        refused |= !p.tells_only;
        let refusal = Refusal {
            doc,
            whose: None,
            blocked: "trusted-types-sink".into(),
            directive: LOOKED,
            policy: p.text.clone(),
            sample: format!("{sink}|{begin}"),
            tells_only: p.tells_only,
            place: vm.place_now(),
            tells: p.tells.clone(),
            url_sum: String::new(),
            eval_sum: String::new(),
        };
        tell_later(vm, refusal);
    }
    if refused {
        let line = format!("The page's own rules ({LOOKED}) do not allow this text for {sink}.");
        page(vm).console.push(line);
    }
    refused
}
/// Whether a list as in a policy names the origin of a page. `own` is what
/// `'self'` stands for in it.
pub fn is_listed(list: &str, own: &str, whom: &str) -> bool {
    let list: Vec<Source> = list.split_ascii_whitespace().filter_map(source).collect();
    let p = Policy {
        own: Url::parse(own, None),
        ..Policy::default()
    };
    list.contains(&Source::Any)
        || Url::parse(whom, None).is_some_and(|whom| p.names(&list, &whom, true))
}
/// Tells the servers that want to know it what a script was that has come to a
/// document. `text` is `None` for one that the page itself must not look into.
pub fn tell_of_script(vm: &mut Vm, doc: NodeId, url: &str, text: Option<&[u8]>) {
    use crate::fetch::sha;
    let Some(all) = of(vm, doc) else { return };
    for p in all.iter() {
        let list = p.list(What::Script.names()).unwrap_or(&[]);
        let Some(to) = p.tells.group.as_deref() else {
            continue;
        };
        for kind in list.iter() {
            let Source::Tell(kind) = kind else { continue };
            let sum = text.map(|text| match *kind {
                "sha256" => sha::sha256(text),
                "sha384" => sha::sha384(text),
                _ => sha::sha512(text),
            });
            let sum = sum.map(|sum| format!("{kind}-{}", crate::fetch::load::base64(&sum)));
            let own = told_of(&crate::windows::address_of(page(vm), doc));
            let body = vec![
                ("documentURL", Says::Text(own.clone())),
                ("subresourceURL", Says::Text(told_of(url))),
                ("hash", Says::Text(sum.unwrap_or_default())),
                ("type", Says::Text("subresource".into())),
                ("destination", Says::Text("script".into())),
            ];
            reporting::file_away(vm, doc, to, Report::new("csp-hash", own, body));
        }
    }
}
/// The directive that names who may show a page in a frame.
const ANCESTORS: &str = "frame-ancestors";
/// Whether a page may be shown in others, if it says anything of that, and the
/// policies that do not agree, each with the page around it that it is about.
fn framed(
    url: &str,
    head: &crate::net::Head,
    around: &[String],
) -> (Option<bool>, Vec<(Policy, String)>) {
    let own = Url::parse(url, None);
    let mut good = None;
    let mut against = Vec::new();
    for p in of_answer(&head.headers, own.as_ref()) {
        let Some(list) = p.list(&[ANCESTORS]) else {
            continue;
        };
        // One that has no address of its own is like no other. Of the others
        // the path is nobody's business, so one that is named with a path is
        // never met.
        let is_fine = |a: &String| Url::parse(a, None).is_some_and(|a| p.names(list, &a, false));
        let bad = around.iter().find(|a| !is_fine(a)).cloned();
        if !p.tells_only {
            good = Some(good.unwrap_or(true) && bad.is_none());
        }
        against.extend(bad.map(|bad| (p.clone(), bad)));
    }
    (good, against)
}
/// What the page at an address says about who may show it in a frame, if it
/// says anything. `around` are the addresses of the pages around it. Its own
/// server is told where it does not agree, and nobody else.
pub fn may_be_framed(
    vm: &mut Vm,
    url: &str,
    head: &crate::net::Head,
    around: &[String],
) -> Option<bool> {
    let (good, against) = framed(url, head, around);
    for (p, bad) in against {
        let refusal = Refusal {
            doc: page(vm).main_doc(),
            whose: None,
            // Of the page around it the framed one may know no more.
            blocked: Url::parse(&bad, None).map_or(String::new(), |a| a.origin()),
            directive: ANCESTORS,
            policy: p.text.clone(),
            sample: String::new(),
            tells_only: p.tells_only,
            place: None,
            tells: p.tells.clone(),
            url_sum: String::new(),
            eval_sum: String::new(),
        };
        let (kind, body, old) = letters(&refusal, url, "");
        let whom = match &p.tells.group {
            Some(name) => reporting::Whom::Named(name),
            None => reporting::Whom::These(&p.tells.urls, old),
        };
        let report = Report::new(kind, told_of(url), body);
        reporting::send_for(vm, (url, &head.headers), whom, &report);
    }
    good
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
        let by_element = |s: &Source| {
            matches!(
                s,
                Source::Nonce(_) | Source::Hash(_) | Source::HashOfUrl(_) | Source::DynamicUrl
            )
        };
        list.iter().any(by_element) || p.names(list, &to, false)
    })
}

#[cfg(test)]
mod tests;
