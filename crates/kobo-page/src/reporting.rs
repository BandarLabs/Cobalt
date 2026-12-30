//! What a site wants to hear of when something goes wrong on its own pages: the
//! reports of the Reporting API.
//!
//! A page listens with a `ReportingObserver`. Its server is written to at the
//! addresses that it has named in `Reporting-Endpoints`, or in the older
//! `Report-To`. Nobody else is ever told anything, and a page that names no
//! address has nothing sent.

use crate::conv;
use crate::fetch::load;
use crate::idl::{construct, illegal_this, need, op, Interface, INTERFACE};
use crate::page::{page, Page, Part};
use crate::structured::{self, Member};
use crate::url::Url;
use kobo_dom::NodeId;
use kobo_js::data::HostData;
use kobo_js::{Call, Marker, Obj, Res, Value, Vm};
use std::any::Any;
use std::collections::{HashMap, HashSet, VecDeque};
use std::hash::{Hash, Hasher};
use std::rc::Rc;
use std::sync::Arc;

/// What asks for a report to be sent, for [`load`]: it goes out whatever the
/// page's own rules say of connections.
pub const SENDER: &str = "report";
/// The kind of report that tells of what a policy has refused.
pub const VIOLATION: &str = "csp-violation";
/// How many reports of one kind are kept for observers that come later.
const KEPT: usize = 100;
/// How many reports a page may have sent in all. One that goes wrong all the
/// time would otherwise keep the radio on, and its site has long understood.
const SENT: usize = 200;
/// How many wait to be sent, and how long the text of one letter may be. All
/// that outlives a page may be 64 KiB together.
const WAITING: usize = 100;
const LETTER: usize = 48 << 10;
/// How many addresses one page may name.
const NAMED: usize = 32;

/// A value in the body of a report.
#[derive(Clone, Debug, PartialEq)]
pub enum Says {
    Nothing,
    Text(String),
    Number(f64),
    Truth(bool),
    Inner(Body),
}
impl Says {
    /// Nothing where there is no text.
    pub fn some(text: String) -> Says {
        match text.is_empty() {
            true => Says::Nothing,
            false => Says::Text(text),
        }
    }
    fn value(&self, vm: &mut Vm) -> Value {
        match self {
            Says::Nothing => Value::NULL,
            Says::Text(t) => {
                let v = vm.new_str(t);
                vm.root(v)
            }
            Says::Number(n) => Value::num(*n),
            Says::Truth(is) => Value::bool(*is),
            Says::Inner(body) => value_of(vm, body),
        }
    }
    fn write(&self, out: &mut String) {
        match self {
            Says::Nothing => out.push_str("null"),
            Says::Text(t) => quote(t, out),
            Says::Number(n) => out.push_str(&n.to_string()),
            Says::Truth(is) => out.push_str(if *is { "true" } else { "false" }),
            Says::Inner(body) => write_body(body, out),
        }
    }
}
/// The members of a report's body.
pub type Body = Vec<(&'static str, Says)>;
/// One report.
#[derive(Clone, Debug, PartialEq)]
pub struct Report {
    pub kind: &'static str,
    /// The address of the page that it is about.
    pub url: String,
    pub body: Body,
}
impl Report {
    /// Scripts find the members in the order of their names, as those of every
    /// dictionary.
    pub fn new(kind: &'static str, url: String, mut body: Body) -> Report {
        body.sort_by_key(|m| m.0);
        Report { kind, url, body }
    }
    fn value(&self, vm: &mut Vm) -> Value {
        let body = value_of(vm, &self.body);
        let kind = vm.new_str(self.kind);
        vm.root(kind);
        let url = vm.new_str(&self.url);
        vm.root(url);
        let o = conv::dict(vm, &[("body", body), ("type", kind), ("url", url)]);
        vm.root(o.into())
    }
    fn write(&self, agent: &str, out: &mut String) {
        out.push_str("{\"age\":0,\"body\":");
        write_body(&self.body, out);
        for (name, text) in [
            ("type", self.kind),
            ("url", self.url.as_str()),
            ("user_agent", agent),
        ] {
            out.push(',');
            quote(name, out);
            out.push(':');
            quote(text, out);
        }
        out.push('}');
    }
}
fn value_of(vm: &mut Vm, body: &[(&'static str, Says)]) -> Value {
    let mut all = Vec::with_capacity(body.len());
    for (name, says) in body {
        all.push((*name, says.value(vm)));
    }
    let body = conv::dict(vm, &all);
    vm.root(body.into())
}
fn write_body(body: &[(&'static str, Says)], out: &mut String) {
    out.push('{');
    for (i, (name, says)) in body.iter().enumerate() {
        if i > 0 {
            out.push(',');
        }
        quote(name, out);
        out.push(':');
        says.write(out);
    }
    out.push('}');
}
/// An object as JSON, for a report that is not of the Reporting API.
pub fn json(body: &[(&'static str, Says)]) -> String {
    let mut out = String::new();
    write_body(body, &mut out);
    out
}
fn quote(text: &str, out: &mut String) {
    out.push('"');
    for c in text.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if (c as u32) < 0x20 => out.push_str(&format!("\\u{:04x}", c as u32)),
            c => out.push(c),
        }
    }
    out.push('"');
}

// ---- Where a page has its reports sent ----

/// The addresses that a page names, by their names.
type Ends = Vec<(String, String)>;

/// What the headers of a page say. Only a page that nobody on the way can have
/// changed is believed, and only addresses are taken where nobody listens in.
fn ends_of(url: &str, headers: &[(String, String)]) -> Ends {
    let Some(own) = Url::parse(url, None).filter(load::is_trustworthy) else {
        return Ends::new();
    };
    let good = |to: &str| {
        let to = Url::parse(to, Some(&own))?;
        let is_good = matches!(&*to.scheme, "http" | "https") && load::is_trustworthy(&to);
        is_good.then(|| to.href())
    };
    let mut ends = Ends::new();
    if let Some(text) = structured::joined(headers, "reporting-endpoints") {
        for (name, member) in structured::dictionary(&text).unwrap_or_default() {
            if let Member::One(item) = member {
                let to = item.bare.text().and_then(good);
                ends.extend(to.map(|to| (name, to)));
            }
        }
        // The older header does not count for a page that has the newer one.
        ends.truncate(NAMED);
        return ends;
    }
    if let Some(text) = structured::joined(headers, "report-to") {
        for group in groups_in(&text) {
            if let Some(to) = group.1.iter().find_map(|to| good(to)) {
                if ends.iter().all(|e| e.0 != group.0) {
                    ends.push((group.0, to));
                }
            }
        }
        ends.truncate(NAMED);
    }
    ends
}

/// The groups in the older header, which is JSON objects one after the other:
/// the name of each and its addresses. A group that is to be forgotten at once
/// has none.
fn groups_in(text: &str) -> Vec<(String, Vec<String>)> {
    let mut r = Json {
        text: text.as_bytes(),
        at: 0,
        left: 2000,
    };
    let mut all = Vec::new();
    loop {
        let Some(Found::Object(members)) = r.value(0) else {
            return Vec::new();
        };
        let find = |name: &str| members.iter().find(|m| m.0 == name).map(|m| &m.1);
        let name = match find("group") {
            Some(Found::Text(t)) => t.clone(),
            None => "default".into(),
            Some(_) => return Vec::new(),
        };
        let lasts = matches!(find("max_age"), Some(Found::Number(n)) if *n > 0.0);
        let ends = match find("endpoints") {
            Some(Found::List(all)) if lasts => {
                let of = |end: &Found| match end {
                    Found::Object(m) => m.iter().find(|m| m.0 == "url").and_then(|m| match &m.1 {
                        Found::Text(t) => Some(t.clone()),
                        _ => None,
                    }),
                    _ => None,
                };
                all.iter().filter_map(of).collect()
            }
            _ => Vec::new(),
        };
        all.push((name, ends));
        r.blanks();
        match r.next() {
            None => return all,
            Some(b',') => {}
            Some(_) => return Vec::new(),
        }
    }
}
/// A value of JSON, as far as anybody here asks.
enum Found {
    Other,
    Number(f64),
    Text(String),
    List(Vec<Found>),
    Object(Vec<(String, Found)>),
}
/// Reads JSON from a header, without the engine: which page it is for is not
/// there yet.
struct Json<'a> {
    text: &'a [u8],
    at: usize,
    /// How many values there may still be.
    left: usize,
}
impl Json<'_> {
    fn next(&mut self) -> Option<u8> {
        let b = self.text.get(self.at).copied()?;
        self.at += 1;
        Some(b)
    }
    fn blanks(&mut self) {
        while self.text.get(self.at).is_some_and(u8::is_ascii_whitespace) {
            self.at += 1;
        }
    }
    fn takes(&mut self, word: &str) -> bool {
        self.blanks();
        let rest = self.text.get(self.at..).unwrap_or_default();
        let is = rest.starts_with(word.as_bytes());
        self.at += if is { word.len() } else { 0 };
        is
    }
    fn value(&mut self, deep: usize) -> Option<Found> {
        self.left = self.left.checked_sub(1)?;
        if deep > 8 {
            return None;
        }
        for word in ["true", "false", "null"] {
            if self.takes(word) {
                return Some(Found::Other);
            }
        }
        if self.takes("[") {
            let mut all = Vec::new();
            if self.takes("]") {
                return Some(Found::List(all));
            }
            loop {
                all.push(self.value(deep + 1)?);
                if self.takes("]") {
                    return Some(Found::List(all));
                }
                if !self.takes(",") {
                    return None;
                }
            }
        }
        if self.takes("{") {
            let mut all = Vec::new();
            if self.takes("}") {
                return Some(Found::Object(all));
            }
            loop {
                let name = self.string()?;
                if !self.takes(":") {
                    return None;
                }
                all.push((name, self.value(deep + 1)?));
                if self.takes("}") {
                    return Some(Found::Object(all));
                }
                if !self.takes(",") {
                    return None;
                }
            }
        }
        if self.text.get(self.at) == Some(&b'"') {
            return self.string().map(Found::Text);
        }
        let from = self.at;
        let is_part = |b: &u8| b.is_ascii_digit() || b"+-.eE".contains(b);
        while self.text.get(self.at).is_some_and(is_part) {
            self.at += 1;
        }
        let text = std::str::from_utf8(self.text.get(from..self.at)?).ok()?;
        text.parse().ok().map(Found::Number)
    }
    fn string(&mut self) -> Option<String> {
        if !self.takes("\"") {
            return None;
        }
        // A sign of a header stands for a byte of the text.
        let mut out = Vec::new();
        loop {
            match self.next()? {
                b'"' => return String::from_utf8(out).ok(),
                b'\\' => match self.next()? {
                    b @ (b'"' | b'\\' | b'/') => out.push(b),
                    b'n' => out.push(b'\n'),
                    b't' => out.push(b'\t'),
                    b'r' => out.push(b'\r'),
                    b'u' => {
                        let digits = self.text.get(self.at..self.at.checked_add(4)?)?;
                        let n = u32::from_str_radix(std::str::from_utf8(digits).ok()?, 16).ok()?;
                        self.at += 4;
                        let mut room = [0; 4];
                        let c = char::from_u32(n)?;
                        out.extend_from_slice(c.encode_utf8(&mut room).as_bytes());
                    }
                    _ => return None,
                },
                b if b < 0x20 => return None,
                b => out.push(b),
            }
        }
    }
}

/// What all windows share: where each document has its reports sent.
#[derive(Default)]
struct Named {
    of: HashMap<NodeId, Rc<Ends>>,
    /// How much has been sent already, and digests of it. Nobody has to hear
    /// twice of the same refusal.
    sent: HashMap<NodeId, (usize, HashSet<u64>)>,
    /// The headers of the page itself have been read.
    read: bool,
}
impl Part for Named {
    fn as_any(&self) -> &dyn Any {
        self
    }
    fn as_any_mut(&mut self) -> &mut dyn Any {
        self
    }
    fn freed(&mut self, gone: &dyn Fn(NodeId) -> bool) {
        self.of.retain(|&n, _| !gone(n));
        self.sent.retain(|&n, _| !gone(n));
    }
}
/// What came with the document of a frame or with the script of a worker.
pub fn given(p: &mut Page, doc: NodeId, url: &str, headers: &[(String, String)]) {
    let ends = ends_of(url, headers);
    if !ends.is_empty() {
        p.part::<Named>().of.insert(doc, Rc::new(ends));
    }
}
/// A document that was made here has its reports sent to where those of the one
/// go that made it.
pub fn inherit(p: &mut Page, doc: NodeId, from: NodeId) {
    if let Some(ends) = named(p, from) {
        p.part::<Named>().of.insert(doc, ends);
    }
}
/// Takes back what a document has from another one.
pub fn forget(p: &mut Page, doc: NodeId) {
    p.part::<Named>().of.remove(&doc);
}
fn named(p: &mut Page, doc: NodeId) -> Option<Rc<Ends>> {
    let main = p.main_doc();
    if doc == main && !p.part::<Named>().read {
        p.part::<Named>().read = true;
        let url = crate::windows::address_of(p, main);
        let ends = ends_of(&url, &p.options.headers);
        if !ends.is_empty() {
            p.part::<Named>().of.insert(main, Rc::new(ends));
        }
    }
    p.part::<Named>().of.get(&doc).cloned()
}
fn end_of(p: &mut Page, doc: NodeId, name: &str) -> Option<String> {
    let ends = named(p, doc)?;
    ends.iter().find(|e| e.0 == name).map(|e| e.1.clone())
}
/// Whether something is still to be sent for a document. `once` says that the
/// same is not sent again.
fn is_news(p: &mut Page, doc: NodeId, what: &impl Hash, once: bool) -> bool {
    let mut h = std::collections::hash_map::DefaultHasher::new();
    what.hash(&mut h);
    let (count, sent) = p.part::<Named>().sent.entry(doc).or_default();
    if *count >= SENT || !sent.insert(h.finish()) && once {
        return false;
    }
    *count += 1;
    true
}

// ---- Who listens ----

#[derive(Default)]
struct Observer {
    callback: Value,
    kinds: Option<Vec<String>>,
    /// It wants those that were there before it. Asking is good for one time.
    buffered: bool,
    waiting: Vec<Rc<Report>>,
}
impl HostData for Observer {
    fn as_any(&self) -> &dyn Any {
        self
    }
    fn as_any_mut(&mut self) -> &mut dyn Any {
        self
    }
    fn trace(&self, m: &mut Marker) {
        m.value(self.callback);
    }
}
impl Observer {
    fn wants(&self, r: &Report) -> bool {
        let kinds = self.kinds.as_ref();
        kinds.is_none_or(|all| all.is_empty() || all.iter().any(|k| k == r.kind))
    }
}
/// What each window or worker has.
#[derive(Default)]
struct Reports {
    observers: Vec<Obj>,
    /// Those that are to be called. One that has stopped listening since still
    /// hears of what was there before.
    due: Vec<Obj>,
    kept: VecDeque<Rc<Report>>,
    /// What is to be sent, and where.
    unsent: Vec<(String, Rc<Report>)>,
}
impl Part for Reports {
    fn per_window() -> bool {
        true
    }
    fn as_any(&self) -> &dyn Any {
        self
    }
    fn as_any_mut(&mut self) -> &mut dyn Any {
        self
    }
    fn trace(&self, m: &mut Marker) {
        for &o in self.observers.iter().chain(&self.due) {
            m.object(o);
        }
    }
    fn weigh(&self) -> usize {
        const REPORT: usize = 600;
        (self.kept.len() + self.unsent.len()) * REPORT
    }
}

pub static REPORTING_OBSERVER: Interface = Interface {
    name: "ReportingObserver",
    make: Some((1, |vm, c| {
        if !c.is_construct() {
            return Err(vm.type_error("Constructor ReportingObserver requires 'new'"));
        }
        need(vm, c, 1)?;
        let callback = c.arg(vm, 0);
        let callback = conv::callback(vm, callback)?;
        let options = c.arg(vm, 1);
        if !options.is_nullish() && !options.is_object() {
            return Err(vm.type_error("The options are not an object."));
        }
        let buffered = conv::member_bool(vm, options, "buffered", false)?;
        let mut kinds = None;
        if let Some(v) = conv::member(vm, options, "types")? {
            let mut all = Vec::new();
            conv::each(vm, v, |vm, v| {
                all.push(conv::text(vm, v)?.to_str());
                Ok(())
            })?;
            kinds = Some(all);
        }
        let o = Observer {
            callback,
            kinds,
            buffered,
            waiting: Vec::new(),
        };
        construct(vm, c, &REPORTING_OBSERVER, o)
    })),
    methods: &[
        op("disconnect", 0, |vm, c| {
            let this = this_observer(vm, c)?;
            page(vm).part::<Reports>().observers.retain(|&o| o != this);
            Ok(Value::UNDEFINED)
        }),
        op("observe", 0, observe),
        op("takeRecords", 0, |vm, c| {
            let this = this_observer(vm, c)?;
            let all = waiting(vm, this);
            page(vm).part::<Reports>().due.retain(|&o| o != this);
            Ok(values(vm, &all))
        }),
    ],
    ..INTERFACE
};
fn this_observer(vm: &mut Vm, c: &Call) -> Res<Obj> {
    match c.this.as_object() {
        Some(o) if vm.host_data::<Observer>(c.this).is_some() => Ok(o),
        _ => illegal_this(vm),
    }
}
/// Takes what an observer has not been told yet.
fn waiting(vm: &mut Vm, o: Obj) -> Vec<Rc<Report>> {
    let o = vm.host_data_mut::<Observer>(o.into());
    o.map(|o| std::mem::take(&mut o.waiting))
        .unwrap_or_default()
}
fn values(vm: &mut Vm, all: &[Rc<Report>]) -> Value {
    let all = all.iter().map(|r| r.value(vm)).collect();
    let list = vm.new_array(all).into();
    vm.root(list)
}
fn observe(vm: &mut Vm, c: &Call) -> Res<Value> {
    let this = this_observer(vm, c)?;
    let part = page(vm).part::<Reports>();
    if !part.observers.contains(&this) {
        part.observers.push(this);
    }
    let kept: Vec<_> = part.kept.iter().cloned().collect();
    let Some(o) = vm.host_data_mut::<Observer>(c.this) else {
        return illegal_this(vm);
    };
    if std::mem::take(&mut o.buffered) {
        for r in kept {
            hand(vm, this, &r);
        }
    }
    Ok(Value::UNDEFINED)
}
/// Has an observer told of a report, if it wants to hear of such.
fn hand(vm: &mut Vm, o: Obj, r: &Rc<Report>) {
    let Some(data) = vm.host_data_mut::<Observer>(o.into()) else {
        return;
    };
    if !data.wants(r) || data.waiting.len() >= KEPT * 8 {
        return;
    }
    data.waiting.push(r.clone());
    let due = &mut page(vm).part::<Reports>().due;
    if !due.contains(&o) {
        due.push(o);
        if due.len() == 1 {
            crate::task::queue(vm, tell, Value::UNDEFINED);
        }
    }
}
fn tell(vm: &mut Vm, _: Value) -> Res<()> {
    for o in std::mem::take(&mut page(vm).part::<Reports>().due) {
        vm.root(o.into());
        let all = waiting(vm, o);
        let callback = vm.host_data::<Observer>(o.into()).map(|o| o.callback);
        let Some(callback) = callback.filter(|_| !all.is_empty()) else {
            continue;
        };
        let list = values(vm, &all);
        match vm.call(callback, o.into(), &[list, o.into()]) {
            Err(t) if t.is_stopped() => return Err(t),
            Err(t) => crate::script::report_of(vm, callback, t.value())?,
            Ok(_) => {}
        }
        crate::script::checkpoint(vm)?;
    }
    Ok(())
}

// ---- Something happened ----

/// Tells of something on a document: whoever listens on the page, and the
/// server where `to` is the name of an address that the document has named.
pub fn file(vm: &mut Vm, doc: NodeId, to: Option<&str>, report: Report) {
    let p = page(vm);
    let realm = p.realm_of_doc(doc);
    // A page that is gone listens no more, and has nobody to send from.
    if p.doc_of(realm) != Some(doc) || !crate::frame::is_live(p, realm) {
        return;
    }
    let report = Rc::new(report);
    send(vm, doc, to, &report);
    vm.in_realm(realm, |vm| {
        let part = page(vm).part::<Reports>();
        part.kept.push_back(report.clone());
        let same = |r: &Rc<Report>| r.kind == report.kind;
        if part.kept.iter().filter(|r| same(r)).count() > KEPT {
            if let Some(oldest) = part.kept.iter().position(same) {
                part.kept.remove(oldest);
            }
        }
        for o in part.observers.clone() {
            hand(vm, o, &report);
        }
    });
}
/// The same for something that only the server is to hear of.
pub fn file_away(vm: &mut Vm, doc: NodeId, to: &str, report: Report) {
    send(vm, doc, Some(to), &Rc::new(report));
}
fn send(vm: &mut Vm, doc: NodeId, to: Option<&str>, report: &Rc<Report>) {
    let p = page(vm);
    let Some(to) = to.and_then(|to| end_of(p, doc, to)) else {
        return;
    };
    let mut text = to.clone();
    report.write("", &mut text);
    if !is_news(p, doc, &text, report.kind == VIOLATION) {
        return;
    }
    let realm = p.realm_of_doc(doc);
    vm.in_realm(realm, |vm| {
        let unsent = &mut page(vm).part::<Reports>().unsent;
        if unsent.len() >= WAITING {
            return;
        }
        unsent.push((to, report.clone()));
        if unsent.len() == 1 {
            // What goes wrong together is told together.
            crate::task::queue(vm, |vm, _| post_all(vm), Value::UNDEFINED);
        }
    });
}
/// The window that is running is left, and nothing that waits in it is done any
/// more. What it still has to report goes out now.
pub fn send_all(vm: &mut Vm) {
    if page(vm)
        .part_ref::<Reports>()
        .is_some_and(|r| !r.unsent.is_empty())
    {
        _ = post_all(vm);
    }
}
fn post_all(vm: &mut Vm) -> Res<()> {
    let agent = page(vm).options.user_agent.clone();
    let mut left = std::mem::take(&mut page(vm).part::<Reports>().unsent);
    while let Some((to, _)) = left.first() {
        let to = to.clone();
        let (own, others): (Vec<_>, Vec<_>) = left.into_iter().partition(|x| x.0 == to);
        left = others;
        let mut text = String::from("[");
        for (_, r) in own {
            if text.len() > LETTER {
                text.push(']');
                let whole = std::mem::replace(&mut text, "[".into());
                post(vm, &to, "application/reports+json", whole, load::Mode::Cors);
            }
            if text.len() > 1 {
                text.push(',');
            }
            r.write(&agent, &mut text);
        }
        text.push(']');
        post(vm, &to, "application/reports+json", text, load::Mode::Cors);
    }
    Ok(())
}
/// Sends a letter for the running window. Whether anybody took it is not looked
/// at.
fn post(vm: &mut Vm, to: &str, kind: &str, text: String, mode: load::Mode) {
    let Some(url) = Url::parse(to, None).filter(|u| matches!(&*u.scheme, "http" | "https")) else {
        return;
    };
    let mut ask = load::Ask::get(url);
    ask.method = "POST".into();
    ask.mode = mode;
    ask.credentials = load::Credentials::SameOrigin;
    ask.cache = "no-store";
    ask.keepalive = true;
    ask.initiator = SENDER;
    ask.headers.push(("Content-Type".into(), kind.into()));
    ask.body = Some(Arc::new(text.into_bytes()));
    load::start(vm, ask, load::nobody, Value::UNDEFINED);
}
/// Sends what a policy refused to the addresses that the policy itself names,
/// in the older way that has one letter for each.
pub fn send_plain(vm: &mut Vm, doc: NodeId, to: &[String], text: &str) {
    let p = page(vm);
    let realm = p.realm_of_doc(doc);
    if to.is_empty() || !crate::frame::is_live(p, realm) || !is_news(p, doc, &(to, text), true) {
        return;
    }
    vm.in_realm(realm, |vm| {
        for to in to.iter().take(NAMED) {
            let kind = "application/csp-report";
            post(vm, to, kind, text.into(), load::Mode::NoCors);
        }
    });
}

/// Who hears of a page that is not shown, of which only the head has come.
pub enum Whom<'a> {
    /// The name of an address in its own headers.
    Named(&'a str),
    /// These addresses, which are sent a letter of the older kind.
    These(&'a [String], String),
}
/// Sends word of a page that is not shown to its own server. It has no window
/// to send from, and the one around it is not to be known: so there is no
/// cookie with it, and no address but its own.
pub fn send_for(vm: &mut Vm, page_came: (&str, &[(String, String)]), whom: Whom, report: &Report) {
    let (url, headers) = page_came;
    let (to, kind, text) = match whom {
        Whom::These(all, text) => (all.to_vec(), "application/csp-report", text),
        Whom::Named(name) => {
            let ends = ends_of(url, headers);
            let to = ends.into_iter().find(|e| e.0 == name).map(|e| e.1);
            let mut text = String::from("[");
            report.write(&page(vm).options.user_agent.clone(), &mut text);
            text.push(']');
            let kind = "application/reports+json";
            (to.into_iter().collect(), kind, text)
        }
    };
    let body = Arc::new(text.into_bytes());
    for to in to.into_iter().take(NAMED) {
        if !to.starts_with("http:") && !to.starts_with("https:") {
            continue;
        }
        let mut request = crate::net::Request::get(&to);
        request.method = "POST".into();
        request.credentials = false;
        request.report = true;
        request.is_own_affair = true;
        request.dest = "report";
        request.rank = crate::net::Rank::Later;
        request.headers = vec![
            ("Accept".into(), "*/*".into()),
            ("Content-Type".into(), kind.into()),
            ("Origin".into(), crate::url::origin(url)),
        ];
        request.body = body.clone();
        let mut signed = page(vm).sign(request);
        signed.is_for_somebody();
        page(vm).wire.borrow_mut().start(signed);
    }
}

/// Has a report made for a test, as the driver of tests asks for it.
pub fn make_one(vm: &mut Vm, message: &str) {
    let Some(doc) = page(vm).document else { return };
    let url = address(page(vm), doc);
    let body = vec![("message", Says::Text(message.into()))];
    file(vm, doc, Some("default"), Report::new("test", url, body));
}
/// The address of a document as a report gives it: without the place in the page
/// and without a name and a password.
pub fn address(p: &Page, doc: NodeId) -> String {
    let url = p.dom.document(doc).map_or("", |d| &d.url);
    bare(url)
}
pub fn bare(url: &str) -> String {
    let Some(mut url) = Url::parse(url, None) else {
        return url.into();
    };
    if !matches!(&*url.scheme, "http" | "https") {
        return url.href();
    }
    url.fragment = None;
    (url.username, url.password) = Default::default();
    url.href()
}
/// Where the script stands that runs now, as a report tells it: the file, the
/// line and the column, and nothing where no script runs.
pub fn place(vm: &Vm) -> [(&'static str, Says); 3] {
    let place = vm.place_now().filter(|p| !p.name.is_empty());
    let (file, line, column) = match place {
        Some(p) => (
            Says::Text(bare(&p.name)),
            Says::Number(f64::from(p.line)),
            Says::Number(f64::from(p.column)),
        ),
        None => (Says::Nothing, Says::Nothing, Says::Nothing),
    };
    [
        ("sourceFile", file),
        ("lineNumber", line),
        ("columnNumber", column),
    ]
}

pub fn install(vm: &mut Vm) {
    crate::idl::install(vm, &REPORTING_OBSERVER);
}

#[cfg(test)]
mod tests;
