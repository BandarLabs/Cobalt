//! `Permissions-Policy` and the `allow` of a frame: what a site keeps its own
//! pages from, and what it lends to the pages in its frames.
//!
//! A page of another site gets nothing that asks for the reader's attention or
//! for the reader's things unless the page around it says so, and it can never
//! get more than that page has itself. What a frame may do is settled when its
//! page comes in, by what its element said when it was sent there.

use crate::conv;
use crate::idl::{illegal_this, need, new_object, op, ro, same, Interface, Method, INTERFACE};
use crate::page::{page, Page, Part};
use crate::reporting::{self, Report, Says};
use crate::structured::{self, Bare};
use crate::url::Url;
use crate::windows::Origin;
use kobo_dom::{local_name, LocalName, NodeId, Text};
use kobo_js::data::HostData;
use kobo_js::{Call, Marker, Res, Value, Vm};
use std::any::Any;
use std::collections::HashMap;
use std::rc::Rc;

/// Something that a page can be kept from.
struct Feature {
    name: &'static str,
    /// Pages of other sites have it unless they are kept from it.
    everywhere: bool,
    /// It is there at all. Of the others no page is told that it may have
    /// them, but what a site says of them is understood.
    works: bool,
}
const fn own(name: &'static str) -> Feature {
    Feature {
        name,
        everywhere: false,
        works: false,
    }
}
const fn there(name: &'static str, everywhere: bool) -> Feature {
    Feature {
        name,
        everywhere,
        works: true,
    }
}
/// There must not be more than 64 of them; see [`Held`].
static FEATURES: &[Feature] = &[
    own("accelerometer"),
    own("ambient-light-sensor"),
    there("autoplay", false),
    own("bluetooth"),
    own("camera"),
    own("clipboard-read"),
    there("clipboard-write", false),
    there("cross-origin-isolated", false),
    there("deferred-fetch", false),
    there("deferred-fetch-minimal", true),
    own("display-capture"),
    own("encrypted-media"),
    there("fullscreen", false),
    own("geolocation"),
    own("gyroscope"),
    own("hid"),
    own("idle-detection"),
    own("local-fonts"),
    own("magnetometer"),
    own("microphone"),
    own("midi"),
    own("payment"),
    own("publickey-credentials-get"),
    own("screen-wake-lock"),
    own("serial"),
    there("storage-access", true),
    there("sync-xhr", true),
    own("usb"),
    own("web-share"),
    own("window-management"),
    own("xr-spatial-tracking"),
];
const ALL: u64 = u64::MAX;
/// How many sites a page may name for one thing.
const NAMED: usize = 200;

fn number_of(name: &str) -> Option<usize> {
    FEATURES.iter().position(|f| f.name == name)
}

// ---- Who may have something ----

/// A site that is named, or many.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Spot {
    /// An origin as it is written.
    One(String),
    /// Every address of a scheme.
    Scheme(String),
    Many {
        scheme: String,
        /// `None` for every host.
        host: Option<String>,
        /// Only what lies below the host.
        below: bool,
        /// `None` for the usual one, and `Some(None)` for every one.
        port: Option<Option<u16>>,
    },
}
impl Spot {
    /// What a header names. A star may stand for the first part of a host, for
    /// all of it, or for a port, and nowhere else.
    fn read(text: &str) -> Option<Spot> {
        let is_scheme = |s: &str| {
            let mut all = s.chars();
            all.next().is_some_and(|c| c.is_ascii_alphabetic())
                && all.all(|c| c.is_ascii_alphanumeric() || "+-.".contains(c))
        };
        if let Some(s) = text.strip_suffix(':') {
            return is_scheme(s).then(|| Spot::Scheme(s.to_ascii_lowercase()));
        }
        if !text.contains('*') {
            return Spot::site(text);
        }
        let (scheme, rest) = text.split_once("://")?;
        let (host, port) = match rest.rsplit_once(':') {
            Some((h, "*")) => (h, Some(None)),
            Some((h, n)) => (h, Some(Some(n.parse().ok()?))),
            None => (rest, None),
        };
        let below = host.strip_prefix("*.");
        let host = below.unwrap_or(host).to_ascii_lowercase();
        let is_host = |h: &str| {
            let of = |c: char| c.is_ascii_alphanumeric() || c == '-' || c == '.';
            !h.is_empty() && h.chars().all(of)
        };
        let is_any = host == "*" && below.is_none();
        (is_scheme(scheme) && (is_any || is_host(&host))).then(|| Spot::Many {
            scheme: scheme.to_ascii_lowercase(),
            host: (!is_any).then_some(host),
            below: below.is_some(),
            port,
        })
    }
    /// One origin, by an address that belongs to it.
    fn site(text: &str) -> Option<Spot> {
        let origin = Url::parse(text, None)?.origin();
        (origin != "null").then_some(Spot::One(origin))
    }
    fn holds(&self, origin: &str) -> bool {
        if let Spot::One(own) = self {
            return own == origin;
        }
        let Some(url) = Url::parse(origin, None) else {
            return false;
        };
        match self {
            Spot::One(own) => own == origin,
            Spot::Scheme(s) => *s == url.scheme,
            Spot::Many {
                scheme,
                host,
                below,
                port,
            } => {
                let is = url.hostname();
                let host = host.as_ref().is_none_or(|h| match below {
                    true => {
                        let before = is.strip_suffix(h.as_str());
                        before.is_some_and(|b| b.len() > 1 && b.ends_with('.'))
                    }
                    false => is == *h,
                });
                let port = match port {
                    None => url.port.is_none(),
                    Some(None) => true,
                    // An address leaves out the port that its scheme has.
                    Some(Some(n)) => url.port.map_or(usual(scheme) == Some(*n), |p| p == *n),
                };
                *scheme == url.scheme && host && port
            }
        }
    }
    fn written(&self) -> String {
        match self {
            Spot::One(own) => own.clone(),
            Spot::Scheme(s) => format!("{s}:"),
            Spot::Many {
                scheme,
                host,
                below,
                port,
            } => {
                let below = if *below { "*." } else { "" };
                let host = host.as_deref().unwrap_or("*");
                let port = match port {
                    None => String::new(),
                    Some(None) => ":*".into(),
                    Some(Some(n)) => format!(":{n}"),
                };
                format!("{scheme}://{below}{host}{port}")
            }
        }
    }
}
fn usual(scheme: &str) -> Option<u16> {
    match scheme {
        "http" => Some(80),
        "https" => Some(443),
        _ => None,
    }
}
/// Whoever is meant to have something.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
struct Reach {
    any: bool,
    /// The site of the page that says so.
    own: bool,
    /// Whatever page the element of a frame leads to itself.
    led: bool,
    spots: Vec<Spot>,
}
impl Reach {
    /// `is_led` says that a page is the one that its frame was sent to.
    fn holds(&self, own: &Origin, origin: &Origin, is_led: bool) -> bool {
        self.any
            || self.own && own == origin
            || self.led && is_led
            || match origin {
                Origin::Known(_) => self.spots.iter().any(|s| s.holds(origin.text())),
                Origin::Opaque(_) => false,
            }
    }
    /// As scripts are told of it.
    fn written(&self, own: &Origin) -> Vec<String> {
        if self.any {
            return vec!["*".into()];
        }
        let mut all: Vec<String> = self.spots.iter().map(Spot::written).collect();
        if let (true, Origin::Known(_)) = (self.own, own) {
            all.push(own.text().into());
        }
        all.sort_unstable();
        all.dedup();
        all
    }
}
/// What one of the headers says of one thing.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Said {
    what: usize,
    reach: Reach,
    /// The name of the address that wants to hear of it.
    to: Option<String>,
}
fn of_headers(headers: &[(String, String)], name: &str) -> Vec<Said> {
    let all = structured::joined(headers, name);
    let all = all.and_then(|all| structured::dictionary(&all));
    let all = all.unwrap_or_default().into_iter();
    let all = all.filter_map(|(name, member)| {
        let what = number_of(&name)?;
        let mut reach = Reach::default();
        for item in member.items().iter().take(NAMED) {
            match &item.bare {
                Bare::Word(w) if w == "*" => reach.any = true,
                Bare::Word(w) if w == "self" => reach.own = true,
                Bare::Text(t) => reach.spots.extend(Spot::read(t)),
                _ => {}
            }
        }
        let to = structured::param(member.params(), "report-to");
        let to = to.and_then(|to| to.word().or(to.text()));
        Some(Said {
            what,
            reach,
            to: to.map(str::to_string),
        })
    });
    all.collect()
}
/// What the `allow` attribute of a frame says. Of two that speak of the same
/// the first counts.
fn of_attribute(text: &str) -> Vec<(usize, Reach)> {
    let mut all: Vec<(usize, Reach)> = Vec::new();
    for part in text.split(';') {
        let mut words = part.split_ascii_whitespace();
        let name = words.next().map(str::to_ascii_lowercase);
        let Some(what) = name.and_then(|name| number_of(&name)) else {
            continue;
        };
        if all.iter().any(|a| a.0 == what) {
            continue;
        }
        let mut reach = Reach::default();
        let mut words = words.take(NAMED).peekable();
        reach.led = words.peek().is_none();
        for word in words {
            match &*word.to_ascii_lowercase() {
                "*" => reach.any = true,
                "'self'" => reach.own = true,
                "'src'" => reach.led = true,
                "'none'" => {}
                _ => reach.spots.extend(Spot::site(word)),
            }
        }
        all.push((what, reach));
    }
    all
}

// ---- What the documents have ----

/// What the element of a frame said when it was last sent somewhere.
#[derive(Clone, Default)]
struct Wish {
    says: Vec<(usize, Reach)>,
    /// The origin that it leads to itself. Empty when it does not say, or when
    /// that is the page around it.
    from: String,
}
impl Wish {
    fn of(vm: &mut Vm, n: NodeId) -> Wish {
        let dom = &page(vm).dom;
        if !dom.is_html(n, &local_name!("iframe")) {
            return Wish::default();
        }
        let says = dom.attr(n, &local_name!("allow")).map(Text::to_str);
        let mut says = says.map_or(Vec::new(), |t| of_attribute(&t));
        if let Some(what) = number_of("fullscreen") {
            let is_said = says.iter().any(|s| s.0 == what);
            if !is_said && dom.has_attr(n, &LocalName::from("allowfullscreen")) {
                let any = Reach {
                    any: true,
                    ..Reach::default()
                };
                says.push((what, any));
            }
        }
        let src = dom.attr(n, &local_name!("src")).cloned();
        let src = src.filter(|t| !t.trimmed().is_empty());
        let src = src.filter(|_| !page(vm).dom.has_attr(n, &local_name!("srcdoc")));
        let src = src.and_then(|t| crate::html::address(vm, n, &t));
        let src = src.filter(|u| !u.starts_with("about:") && !u.starts_with("javascript:"));
        let from = src.map_or(String::new(), |u| crate::url::origin(&u));
        Wish { says, from }
    }
    fn of_what(&self, what: usize) -> Option<&Reach> {
        self.says.iter().find(|s| s.0 == what).map(|s| &s.1)
    }
    /// Whom the page is from that the element leads to, where the one around it
    /// is from `own`. `is_alone` says that a sandbox leaves it no site.
    fn leads_to(&self, own: &Origin, is_alone: bool) -> Origin {
        match &*self.from {
            _ if is_alone => Origin::Opaque(u32::MAX),
            "" => own.clone(),
            "null" => Origin::Opaque(u32::MAX),
            from => Origin::known(from.into()),
        }
    }
}
/// What one document has.
#[derive(Clone)]
struct Held {
    /// What the pages around it have left it, a bit for each of [`FEATURES`].
    left: u64,
    /// What its own server says.
    says: Rc<[Said]>,
    /// The same that holds nothing back and only tells.
    tells: Rc<[Said]>,
}
impl Default for Held {
    fn default() -> Held {
        Held {
            left: ALL,
            says: Rc::default(),
            tells: Rc::default(),
        }
    }
}
impl Held {
    fn of(headers: &[(String, String)]) -> Held {
        Held {
            left: ALL,
            says: of_headers(headers, "permissions-policy").into(),
            tells: of_headers(headers, "permissions-policy-report-only").into(),
        }
    }
    /// Whether a page from `origin` may have something by the word of this one,
    /// which is from `own`.
    fn lets(&self, what: usize, own: &Origin, origin: &Origin) -> bool {
        self.left & 1 << what != 0 && agrees(&self.says, what, own, origin)
    }
    /// What is left of it for a page in a frame of this one.
    fn within(&self, wish: &Wish, own: &Origin, origin: &Origin, is_led: bool) -> u64 {
        let mut left = 0;
        for (i, f) in FEATURES.iter().enumerate() {
            let wanted = match wish.of_what(i) {
                Some(reach) => reach.holds(own, origin, is_led),
                None => f.everywhere || own == origin,
            };
            if wanted && self.lets(i, own, own) && self.lets(i, own, origin) {
                left |= 1 << i;
            }
        }
        left
    }
}
fn agrees(says: &[Said], what: usize, own: &Origin, origin: &Origin) -> bool {
    let said = says.iter().find(|s| s.what == what);
    said.is_none_or(|s| s.reach.holds(own, origin, false))
}

#[derive(Default)]
struct Allowed {
    of: HashMap<NodeId, Held>,
    wishes: HashMap<NodeId, Wish>,
    /// The headers of the page itself have been read.
    read: bool,
}
impl Part for Allowed {
    fn as_any(&self) -> &dyn Any {
        self
    }
    fn as_any_mut(&mut self) -> &mut dyn Any {
        self
    }
    fn freed(&mut self, gone: &dyn Fn(NodeId) -> bool) {
        self.of.retain(|&n, _| !gone(n));
        self.wishes.retain(|&n, _| !gone(n));
    }
}
fn held(p: &mut Page, doc: NodeId) -> Held {
    let main = p.main_doc();
    if doc == main && !p.part::<Allowed>().read {
        p.part::<Allowed>().read = true;
        let own = Held::of(&p.options.headers);
        p.part::<Allowed>().of.insert(main, own);
    }
    let all = &p.part::<Allowed>().of;
    all.get(&doc).cloned().unwrap_or_default()
}
fn origin_of(p: &Page, doc: NodeId) -> Origin {
    let own = crate::frame::acts_for(p, doc);
    own.cloned().unwrap_or(Origin::Opaque(u32::MAX))
}
/// What came with the document of a frame.
pub fn given(p: &mut Page, doc: NodeId, headers: &[(String, String)]) {
    let own = Held::of(headers);
    if !own.says.is_empty() || !own.tells.is_empty() {
        p.part::<Allowed>().of.insert(doc, own);
    }
}
/// A frame is sent somewhere, and its element says now what the page there will
/// have. The page around it hears of what it cannot lend.
pub fn sent(vm: &mut Vm, n: NodeId) {
    let wish = Wish::of(vm, n);
    let around = page(vm).dom.node(n).doc;
    let held = held(page(vm), around);
    if !wish.says.is_empty() && !(held.says.is_empty() && held.tells.is_empty()) {
        cannot_lend(vm, n, &wish, &held);
    }
    let wishes = &mut page(vm).part::<Allowed>().wishes;
    match wish.says.is_empty() {
        // The page there has what every page has.
        true => drop(wishes.remove(&n)),
        false => drop(wishes.insert(n, wish)),
    }
}
fn cannot_lend(vm: &mut Vm, n: NodeId, wish: &Wish, held: &Held) {
    let p = page(vm);
    let doc = p.dom.node(n).doc;
    let own = origin_of(p, doc);
    let to = wish.leads_to(&own, crate::frame::is_alone(p, n));
    for (what, reach) in &wish.says {
        if !reach.holds(&own, &to, true) {
            continue;
        }
        let refuses = |says: &Rc<[Said]>| {
            let said = says.iter().find(|s| s.what == *what)?;
            (!said.reach.holds(&own, &to, false)).then(|| said.to.clone())
        };
        let (to, how) = match (refuses(&held.says), refuses(&held.tells)) {
            (Some(to), _) => (to, "enforce"),
            (None, Some(to)) => (to, "report"),
            (None, None) => continue,
        };
        let text = |vm: &mut Vm, name: &LocalName| {
            let t = page(vm).dom.attr(n, name).map(Text::to_str);
            t.map_or(Says::Nothing, Says::Text)
        };
        let allow = text(vm, &local_name!("allow"));
        let src = text(vm, &local_name!("src"));
        tell(vm, doc, *what, (how, to), Some((allow, src)));
    }
}
/// A document comes into a frame, and has from now on what that is left. For a
/// window of its own there is nobody around it. `is_led` says that the page
/// around has sent it there.
pub fn enter(p: &mut Page, n: NodeId, doc: NodeId, origin: &Origin, is_led: bool) {
    let around = p.dom.node(n).doc;
    let own = origin_of(p, around);
    let above = held(p, around);
    let wish = p.part::<Allowed>().wishes.get(&n).cloned();
    let wish = wish.unwrap_or_default();
    let is_led = match (origin, &*wish.from) {
        // Nobody can say where a page in a sandbox or in its own address is
        // from, but whether it was sent there from outside or has gone on by
        // itself.
        (Origin::Opaque(_), _) => is_led || *origin == own,
        (Origin::Known(_), "" | "null") => *origin == own,
        (Origin::Known(_), from) => origin.text() == from,
    };
    let left = above.within(&wish, &own, origin, is_led);
    let mut held = held(p, doc);
    if held.left != left {
        held.left = left;
        p.part::<Allowed>().of.insert(doc, held);
    }
}
/// Whether a document may have something.
pub fn has(p: &mut Page, doc: NodeId, name: &str) -> bool {
    let Some(what) = number_of(name) else {
        return false;
    };
    let own = origin_of(p, doc);
    held(p, doc).lets(what, &own, &own)
}
/// The same for a document that is about to use it: its site is told if it may
/// not, or if it would not by the rules that only tell.
pub fn may(vm: &mut Vm, doc: NodeId, name: &str) -> bool {
    let Some(what) = number_of(name) else {
        return false;
    };
    let p = page(vm);
    let own = origin_of(p, doc);
    let held = held(p, doc);
    let whom = |says: &[Said]| {
        let said = says.iter().find(|s| s.what == what);
        said.and_then(|s| s.to.clone())
    };
    let good = held.lets(what, &own, &own);
    if !good {
        tell(vm, doc, what, ("enforce", whom(&held.says)), None);
    } else if !agrees(&held.tells, what, &own, &own) {
        tell(vm, doc, what, ("report", whom(&held.tells)), None);
    }
    good
}
/// `lent` is what the `allow` and the `src` of a frame say that was to have it.
fn tell(
    vm: &mut Vm,
    doc: NodeId,
    what: usize,
    (how, to): (&'static str, Option<String>),
    lent: Option<(Says, Says)>,
) {
    let kind = match lent {
        Some(_) => "potential-permissions-policy-violation",
        None => "permissions-policy-violation",
    };
    let (allow, src) = lent.unwrap_or((Says::Nothing, Says::Nothing));
    let mut body = vec![
        ("featureId", Says::Text(FEATURES[what].name.into())),
        ("disposition", Says::Text(how.into())),
        ("allowAttribute", allow),
        ("srcAttribute", src),
    ];
    body.extend(reporting::place(vm));
    let url = reporting::address(page(vm), doc);
    let to = to.unwrap_or_else(|| "default".into());
    reporting::file(vm, doc, Some(&to), Report::new(kind, url, body));
}

// ---- For scripts ----

/// The policy of a document, or of what a frame would show.
struct Policy {
    /// The document or the frame, which stays as long as this does.
    whose: Value,
}
impl HostData for Policy {
    fn as_any(&self) -> &dyn Any {
        self
    }
    fn as_any_mut(&mut self) -> &mut dyn Any {
        self
    }
    fn trace(&self, m: &mut Marker) {
        m.value(self.whose);
    }
}
/// What a script asks about: whom it is for and what is left of everything.
fn asked(vm: &mut Vm, c: &Call) -> Res<(Held, Origin)> {
    let whose = vm.host_data::<Policy>(c.this).map(|p| p.whose);
    let Some(n) = whose.and_then(|v| conv::as_node(vm, v)) else {
        return illegal_this(vm);
    };
    if page(vm).dom.document(n).is_some() {
        let p = page(vm);
        return Ok((held(p, n), origin_of(p, n)));
    }
    let wish = Wish::of(vm, n);
    let p = page(vm);
    let around = p.dom.node(n).doc;
    let own = origin_of(p, around);
    let to = wish.leads_to(&own, crate::frame::is_alone(p, n));
    let left = held(p, around).within(&wish, &own, &to, true);
    let held = Held {
        left,
        ..Held::default()
    };
    Ok((held, to))
}
fn name_in(vm: &mut Vm, c: &Call) -> Res<Option<usize>> {
    need(vm, c, 1)?;
    let name = c.arg(vm, 0);
    let what = number_of(&conv::text(vm, name)?.to_str());
    Ok(what.filter(|&what| FEATURES[what].works))
}
fn names<'n>(vm: &mut Vm, all: impl Iterator<Item = &'n str>) -> Value {
    let all: Vec<Value> = all
        .map(|n| {
            let v = vm.new_str(n);
            vm.root(v)
        })
        .collect();
    vm.new_array(all).into()
}
const METHODS: &[Method] = &[
    op("allowsFeature", 1, |vm, c| {
        let (held, own) = asked(vm, c)?;
        let what = name_in(vm, c)?;
        let origin = c.arg(vm, 1);
        let origin = match origin.is_undefined() {
            true => own.clone(),
            false => {
                let text = conv::text(vm, origin)?.to_str();
                match Url::parse(&text, None).map(|u| u.origin()) {
                    Some(o) if o != "null" => Origin::known(o),
                    _ => return Ok(Value::FALSE),
                }
            }
        };
        let is = |what| {
            // What nobody has spoken of is for the site itself.
            let is_said = held.says.iter().any(|s| s.what == what);
            let usual = FEATURES[what].everywhere || is_said || own == origin;
            usual && held.lets(what, &own, &origin)
        };
        Ok(Value::bool(what.is_some_and(is)))
    }),
    op("features", 0, |vm, c| {
        asked(vm, c)?;
        let all = FEATURES.iter().filter(|f| f.works);
        Ok(names(vm, all.map(|f| f.name)))
    }),
    op("allowedFeatures", 0, |vm, c| {
        let (held, own) = asked(vm, c)?;
        let all = FEATURES.iter().enumerate();
        let all = all.filter(|(i, f)| f.works && held.lets(*i, &own, &own));
        Ok(names(vm, all.map(|(_, f)| f.name)))
    }),
    op("getAllowlistForFeature", 1, |vm, c| {
        let (held, own) = asked(vm, c)?;
        let what = name_in(vm, c)?.filter(|what| held.left & 1 << what != 0);
        let list = what.map(|what| {
            let said = held.says.iter().find(|s| s.what == what);
            let usual = Reach {
                any: FEATURES[what].everywhere,
                own: true,
                ..Reach::default()
            };
            said.map_or(usual, |s| s.reach.clone()).written(&own)
        });
        let list = list.unwrap_or_default();
        Ok(names(vm, list.iter().map(String::as_str)))
    }),
];
static PERMISSIONS_POLICY: Interface = Interface {
    name: "PermissionsPolicy",
    methods: METHODS,
    ..INTERFACE
};
/// The same as it was called before.
static FEATURE_POLICY: Interface = Interface {
    name: "FeaturePolicy",
    methods: METHODS,
    ..INTERFACE
};
fn policy(vm: &mut Vm, c: &Call) -> Res<Value> {
    let n = conv::this_node(vm, c)?;
    let Some(o) = c.this.as_object() else {
        return illegal_this(vm);
    };
    let slots = &page(vm).slots;
    let (slot, kind) = match c.data {
        0 => (slots.permissions_policy, &PERMISSIONS_POLICY),
        _ => (slots.feature_policy, &FEATURE_POLICY),
    };
    let whose = crate::page::wrap(vm, n);
    same(vm, o, slot, |vm| {
        Ok(new_object(vm, kind, Policy { whose }).into())
    })
}
pub fn install(vm: &mut Vm) {
    use crate::html::IFRAME;
    for i in [&PERMISSIONS_POLICY, &FEATURE_POLICY] {
        crate::idl::install(vm, i);
    }
    let attrs = [
        ro("permissionsPolicy", |vm, c| {
            conv::this_document(vm, c)?;
            policy(vm, c)
        })
        .with(0),
        ro("featurePolicy", |vm, c| {
            conv::this_document(vm, c)?;
            policy(vm, c)
        })
        .with(1),
    ];
    let doc = crate::idl::install(vm, &crate::document::DOCUMENT);
    crate::idl::members(vm, doc, &attrs, &[]);
    let frame = crate::idl::install(vm, &IFRAME);
    let is_frame = |vm: &mut Vm, c: &Call| {
        let n = conv::this_element(vm, c)?;
        match page(vm).dom.is_html(n, &local_name!("iframe")) {
            true => policy(vm, c),
            false => illegal_this(vm),
        }
    };
    let attrs = [
        ro("permissionsPolicy", is_frame).with(0),
        ro("featurePolicy", is_frame).with(1),
    ];
    crate::idl::members(vm, frame, &attrs, &[]);
}

#[cfg(test)]
mod tests;
