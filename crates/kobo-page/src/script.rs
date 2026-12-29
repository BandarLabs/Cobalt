//! `script` elements: which run, when, and what becomes of their errors.

use crate::conv;
use crate::csp::What;
use crate::event::{fire, Target, ERROR_EVENT, PROMISE_REJECTION_EVENT, QUIET};
use crate::idl::{op, rw, Attr, Method};
use crate::modules::{Asker, Found, How, Type};
use crate::net::{Arrival, Head, Rank, Request};
use crate::page::page;
use crate::rest;
use kobo_dom::tree::script_flag;
use kobo_dom::{local_name, ns, LocalName, NodeId, Text};
use kobo_js::{Call, Marker, ModuleId, Obj, PromiseState, Res, Script, Value, Vm};
use std::collections::{HashMap, HashSet, VecDeque};

static ATTRS: &[Attr] = &[
    rw("text", text, set_text),
    rw("async", is_async, set_async),
    rw("src", src, set_src),
    rw("type", string, set_string).with(0),
    rw("integrity", string, set_string).with(1),
    rw("charset", string, set_string).with(2),
    rw("event", string, set_string).with(3),
    rw("htmlFor", string, set_string).with(4),
    rw("defer", flag, set_flag_attr).with(5),
    rw("noModule", flag, set_flag_attr).with(6),
];
const NAMES: [LocalName; 7] = [
    local_name!("type"),
    local_name!("integrity"),
    local_name!("charset"),
    local_name!("event"),
    local_name!("for"),
    local_name!("defer"),
    local_name!("nomodule"),
];
/// Those of every element, which here are given a script.
static TEXTS: &[Attr] = &[
    rw("textContent", crate::node::node_value, set_text).with(1),
    rw("innerText", crate::rendered::inner_text, set_text).with(2),
];
static STATICS: &[Method] = &[op("supports", 1, supports)];

pub fn install(vm: &mut Vm) {
    let proto = crate::idl::install(vm, &crate::html::SCRIPT);
    crate::idl::more_members(vm, proto, ATTRS, &[]);
    crate::idl::more_members(vm, proto, TEXTS, &[]);
    let ctor = page(vm).ctor(&crate::html::SCRIPT);
    crate::idl::more_members(vm, ctor, &[], STATICS);
}
fn this_script(vm: &mut Vm, c: &Call) -> Res<NodeId> {
    let n = conv::this_element(vm, c)?;
    if page(vm).dom.is_html(n, &local_name!("script")) {
        return Ok(n);
    }
    crate::idl::illegal_this(vm)
}
/// The same for one that may stand in a drawing.
fn this_runner(vm: &mut Vm, c: &Call) -> Res<NodeId> {
    let n = conv::this_element(vm, c)?;
    if is_script(page(vm), n) {
        return Ok(n);
    }
    crate::idl::illegal_this(vm)
}
/// What scripts of drawings have as well.
pub static OF_DRAWINGS: &[Attr] = &[
    rw("type", string, set_string).with(0),
    rw("async", is_async, set_async),
    rw("defer", flag, set_flag_attr).with(5),
];
fn text(vm: &mut Vm, c: &Call) -> Res<Value> {
    let n = this_script(vm, c)?;
    let t = page(vm).dom.child_text(n);
    Ok(conv::value(vm, &t))
}
/// By `text`, `textContent` and `innerText`, in which a script has no other
/// lines than those that stand there.
fn set_text(vm: &mut Vm, c: &Call) -> Res<Value> {
    let n = this_script(vm, c)?;
    let mut v = c.arg(vm, 0);
    if c.data > 0 && v.is_null() || c.data == 1 && v.is_undefined() {
        v = vm.new_str("");
        vm.root(v);
    }
    let by = ["text", "textContent", "innerText"][c.data as usize];
    let t = crate::trusted::comply_script(vm, n, v, by)?;
    if c.data == 2 {
        let f = crate::rendered::lines(vm, n, &t);
        page(vm).dom.replace_all(n, Some(f));
        crate::trusted::vouch(vm, n);
        crate::changes::settle(vm)?;
        return Ok(Value::UNDEFINED);
    }
    let dom = &mut page(vm).dom;
    let doc = dom.node(n).doc;
    let t = (!t.is_empty()).then(|| dom.make_text(doc, t));
    dom.replace_all(n, t);
    crate::trusted::vouch(vm, n);
    crate::changes::settle(vm)?;
    Ok(Value::UNDEFINED)
}
fn is_async(vm: &mut Vm, c: &Call) -> Res<Value> {
    let n = this_runner(vm, c)?;
    let forced = flags(vm, n) & script_flag::NOT_ASYNC == 0;
    let has = page(vm).dom.has_attr(n, &local_name!("async"));
    Ok(Value::bool(forced || has))
}
fn set_async(vm: &mut Vm, c: &Call) -> Res<Value> {
    let n = this_runner(vm, c)?;
    set_flag(vm, n, script_flag::NOT_ASYNC, true);
    write_flag(vm, c, n, local_name!("async"))
}
fn write_flag(vm: &mut Vm, c: &Call, n: NodeId, name: LocalName) -> Res<Value> {
    let on = c.arg(vm, 0);
    let on = vm.truthy(on);
    let dom = &mut page(vm).dom;
    if on {
        dom.set_attr(n, name, Text::new());
    } else {
        dom.remove_attr(n, &name);
    }
    crate::changes::settle(vm)?;
    Ok(Value::UNDEFINED)
}
fn flag(vm: &mut Vm, c: &Call) -> Res<Value> {
    let n = this_runner(vm, c)?;
    Ok(Value::bool(
        page(vm).dom.has_attr(n, &NAMES[c.data as usize]),
    ))
}
fn set_flag_attr(vm: &mut Vm, c: &Call) -> Res<Value> {
    let n = this_runner(vm, c)?;
    write_flag(vm, c, n, NAMES[c.data as usize].clone())
}
fn string(vm: &mut Vm, c: &Call) -> Res<Value> {
    let n = this_runner(vm, c)?;
    let t = page(vm).dom.attr(n, &NAMES[c.data as usize]).cloned();
    Ok(conv::value(vm, &t.unwrap_or_default()))
}
fn write_string(vm: &mut Vm, c: &Call, n: NodeId, name: LocalName) -> Res<Value> {
    let v = c.arg(vm, 0);
    let t = conv::text(vm, v)?;
    page(vm).dom.set_attr(n, name, t);
    crate::changes::settle(vm)?;
    Ok(Value::UNDEFINED)
}
fn set_string(vm: &mut Vm, c: &Call) -> Res<Value> {
    let n = this_runner(vm, c)?;
    write_string(vm, c, n, NAMES[c.data as usize].clone())
}
fn src(vm: &mut Vm, c: &Call) -> Res<Value> {
    let n = this_script(vm, c)?;
    let Some(src) = page(vm).dom.attr(n, &local_name!("src")).cloned() else {
        return Ok(vm.new_str(""));
    };
    let doc = page(vm).dom.node(n).doc;
    let base = crate::document::base_url(vm, doc);
    let whole = crate::url::resolve(&base, src.trimmed().to_str().as_str());
    Ok(match whole {
        Some(url) => conv::str(vm, &url),
        None => conv::value(vm, &src),
    })
}
fn set_src(vm: &mut Vm, c: &Call) -> Res<Value> {
    let n = this_script(vm, c)?;
    let (v, name) = (c.arg(vm, 0), local_name!("src"));
    let t = crate::trusted::comply_attribute(vm, n, (&ns!(), &name), v)?;
    page(vm).dom.set_attr(n, name, t);
    crate::changes::settle(vm)?;
    Ok(Value::UNDEFINED)
}
fn supports(vm: &mut Vm, c: &Call) -> Res<Value> {
    crate::idl::need(vm, c, 1)?;
    let v = c.arg(vm, 0);
    let t = conv::text(vm, v)?.to_str();
    Ok(Value::bool(match &*t {
        "classic" | "module" | "importmap" => true,
        "speculationrules" => crate::speculation::is_on(page(vm)),
        _ => false,
    }))
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Sort {
    Classic,
    Module,
    ImportMap,
    /// Rules for what is fetched before anybody goes there.
    Speculation,
}
/// What there is to run, once it is there.
enum Made {
    /// The text with its name, and what its imports are resolved against.
    Text(String, String, String),
    Module(Result<ModuleId, Value>),
    /// It could not be had.
    Nothing,
}
/// A script on its way to being run.
struct Job {
    id: u64,
    node: NodeId,
    /// The document it was in at the start; in another it does not run.
    doc: NodeId,
    sort: Sort,
    external: bool,
    /// Lines of the page before it.
    line: u32,
    /// The encoding of its file, unless that or the server names another.
    charset: String,
    integrity: String,
    /// The address of its file, before a server sends it on.
    asked: String,
    /// How it and all that it imports are asked for.
    how: How,
    made: Option<Made>,
    /// Another script has put it there.
    is_added: bool,
}

/// The scripts of one piece of markup that is streamed into the page.
struct Streamed {
    id: u32,
    /// What its parser waits for.
    blocking: Option<Job>,
    /// What runs after its end, in this order.
    deferred: VecDeque<Job>,
    ended: bool,
}
impl Streamed {
    fn next(&mut self) -> Option<Job> {
        if !self.ended || self.deferred.front()?.made.is_none() {
            return None;
        }
        self.deferred.pop_front()
    }
}

/// What an answer from the network is for.
pub enum Coming {
    Script(u64),
    Module(String, Type),
}
struct Loading {
    what: Coming,
    head: Head,
    body: Vec<u8>,
    /// It has been with another site on its way.
    strayed: bool,
}

#[derive(Default)]
pub struct Scripts {
    pub current: Option<NodeId>,
    /// The script the parser waits for.
    blocking: Option<Job>,
    /// Scripts to run after the document has been read, in this order.
    deferred: VecDeque<Job>,
    /// Scripts that run as soon as they are there. Those that must keep their
    /// order wait for the ones before them.
    in_order: VecDeque<Job>,
    any_order: Vec<Job>,
    /// Those in markup that is streamed into the page.
    streams: Vec<Streamed>,
    loading: HashMap<u64, Loading>,
    last: u64,
    /// Style sheets on their way that scripts must not run before.
    pub sheets: u32,
    /// Running scripts whose `document.write` does nothing, because nobody
    /// could say where the text should go.
    pub quiet: u32,
    /// Addresses of scripts from elsewhere, whose errors are not told.
    pub muted: HashSet<String>,
    /// Errors that are being reported; one while reporting another is let go.
    reporting: bool,
    /// Failed promises nobody listens to, with the number of the task that is
    /// to tell of them; 0 until there is one.
    rejections: Vec<(Obj, Value, u32)>,
    batches: u32,
    told: Vec<Obj>,
}

impl Scripts {
    fn jobs(&self) -> impl Iterator<Item = &Job> {
        self.blocking
            .iter()
            .chain(&self.deferred)
            .chain(&self.in_order)
            .chain(&self.any_order)
            .chain(
                self.streams
                    .iter()
                    .flat_map(|s| s.blocking.iter().chain(&s.deferred)),
            )
    }
    fn job(&mut self, id: u64) -> Option<&mut Job> {
        self.blocking
            .iter_mut()
            .chain(&mut self.deferred)
            .chain(&mut self.in_order)
            .chain(&mut self.any_order)
            .chain(
                self.streams
                    .iter_mut()
                    .flat_map(|s| s.blocking.iter_mut().chain(&mut s.deferred)),
            )
            .find(|j| j.id == id)
    }
    pub fn trace(&self, m: &mut Marker) {
        for r in &self.rejections {
            m.object(r.0);
            m.value(r.1);
        }
        for j in self.jobs() {
            if let Some(Made::Module(Err(v))) = &j.made {
                m.value(*v);
            }
        }
    }
    pub fn nodes(&self) -> Vec<NodeId> {
        self.jobs()
            .flat_map(|j| [j.node, j.doc])
            .chain(self.current)
            .collect()
    }
    /// Says what the answer to a request is for.
    pub fn expect(&mut self, request: u64, what: Coming) {
        self.loading.insert(
            request,
            Loading {
                what,
                head: Head::default(),
                body: Vec::new(),
                strayed: false,
            },
        );
    }
    /// Whether the script of an element is still to run.
    pub fn waits_for(&self, n: NodeId) -> bool {
        self.jobs().any(|j| j.node == n)
    }
    /// Whether the parser goes on only after the script of an element.
    pub fn holds_parser(&self, n: NodeId) -> bool {
        self.blocking.as_ref().is_some_and(|j| j.node == n)
    }
    /// Whether any script is still to come before the page counts as loaded.
    pub fn waiting(&self) -> bool {
        // Nobody knows whether a stream ever ends.
        let open = self.streams.iter().filter(|s| !s.ended);
        let held: usize = open.map(|s| s.deferred.len()).sum();
        self.count() > held
    }
    /// Whether all that are still to come have been added by other scripts.
    pub fn are_extra(&self) -> bool {
        self.jobs().all(|j| j.is_added)
    }
    fn stream(&mut self, id: u32) -> &mut Streamed {
        let at = self.streams.iter().position(|s| s.id == id);
        let at = at.unwrap_or_else(|| {
            self.streams.push(Streamed {
                id,
                blocking: None,
                deferred: VecDeque::new(),
                ended: false,
            });
            self.streams.len() - 1
        });
        &mut self.streams[at]
    }
    pub fn stream_waits(&self, id: u32) -> bool {
        let mut all = self.streams.iter();
        all.any(|s| s.id == id && s.blocking.is_some())
    }
    /// Nothing more of a stream runs.
    pub fn drop_stream(&mut self, id: u32) {
        self.streams.retain(|s| s.id != id || s.ended);
    }
    pub fn count(&self) -> usize {
        self.jobs().count()
    }
    fn defer(&mut self, stream: Option<u32>, job: Job) {
        match stream {
            Some(id) => self.stream(id).deferred.push_back(job),
            None => self.deferred.push_back(job),
        }
    }
    pub fn is_blocking(&self) -> bool {
        self.blocking.is_some()
    }
    pub fn has_deferred(&self) -> bool {
        !self.deferred.is_empty()
    }
    /// The document is read anew: what waited for the old one's end is gone.
    pub fn drop_parsed(&mut self) {
        self.blocking = None;
        self.deferred.clear();
    }
}

pub fn is_js_mime(essence: &str) -> bool {
    const KNOWN: &[&str] = &[
        "application/ecmascript",
        "application/javascript",
        "application/x-ecmascript",
        "application/x-javascript",
        "text/ecmascript",
        "text/javascript",
        "text/javascript1.0",
        "text/javascript1.1",
        "text/javascript1.2",
        "text/javascript1.3",
        "text/javascript1.4",
        "text/javascript1.5",
        "text/jscript",
        "text/livescript",
        "text/x-ecmascript",
        "text/x-javascript",
    ];
    KNOWN.contains(&essence)
}
/// The type and subtype of a `Content-Type`, without what follows.
pub fn essence(content_type: &str) -> String {
    let t = content_type.split(';').next().unwrap_or("");
    t.trim().to_ascii_lowercase()
}
/// What the `type` of a script says it is. `None` for data.
fn sort_of(t: Option<&Text>, language: Option<&Text>) -> Option<Sort> {
    // Spaces around the name of a script type do not matter, but they do around
    // the other words, and in the old `language`.
    let known = |t: &str| is_js_mime(t).then_some(Sort::Classic);
    let t = match (t, language) {
        (Some(t), _) if t.is_empty() => return Some(Sort::Classic),
        (Some(t), _) => t.to_ascii_lower().to_str(),
        (None, Some(l)) if !l.is_empty() => {
            return known(&format!("text/{}", l.to_ascii_lower().to_str()));
        }
        _ => return Some(Sort::Classic),
    };
    match t.as_str() {
        "module" => Some(Sort::Module),
        "importmap" => Some(Sort::ImportMap),
        "speculationrules" => Some(Sort::Speculation),
        t => known(t.trim_ascii()),
    }
}

/// Whether these attributes are those of a script that is no module.
pub fn is_classic(kind: Option<Text>, language: Option<Text>) -> bool {
    sort_of(kind.as_ref(), language.as_ref()) == Some(Sort::Classic)
}

fn flags(vm: &mut Vm, n: NodeId) -> u8 {
    page(vm).dom.element(n).map_or(0, |e| e.script)
}
fn set_flag(vm: &mut Vm, n: NodeId, flag: u8, on: bool) {
    if let Some(e) = page(vm).dom.element_mut(n) {
        e.script = if on {
            e.script | flag
        } else {
            e.script & !flag
        };
    }
}
/// Lets the scripts in a fragment run when they come into the document, as
/// `createContextualFragment` wants it.
pub fn revive(vm: &mut Vm, fragment: NodeId) {
    let p = page(vm);
    let all: Vec<NodeId> = p.dom.composed_subtree(fragment).collect();
    for n in all {
        if let Some(e) = p.dom.element_mut(n) {
            if e.script & script_flag::CUT == 0 {
                e.script = 0;
            }
        }
    }
    // Whoever let the markup in with its scripts has let their texts in too.
    if crate::csp::is_ruled(vm, fragment) {
        let p = page(vm);
        let all = p.dom.composed_subtree(fragment);
        let all: Vec<NodeId> = all.filter(|&n| is_script(p, n)).collect();
        for n in all {
            crate::trusted::vouch(vm, n);
        }
    }
}

/// A script came into a document, or got its text or address there.
pub fn prepare(vm: &mut Vm, n: NodeId) -> Res<()> {
    if flags(vm, n) & (script_flag::STARTED | script_flag::PARSED) != 0 {
        return Ok(());
    }
    start(vm, n, None, None)
}
/// What a change of an attribute means to a script: an address lets it start,
/// if it has not. In SVG that has to be one where there was none.
pub fn attribute_changed(
    vm: &mut Vm,
    n: NodeId,
    name: &LocalName,
    is_new: bool,
    is_there: bool,
) -> Res<()> {
    if !is_there || !is_script(page(vm), n) {
        return Ok(());
    }
    if *name == local_name!("async") {
        set_flag(vm, n, script_flag::NOT_ASYNC, true);
        return Ok(());
    }
    let html = page(vm).dom.is_html(n, &local_name!("script"));
    let where_text_is = match html {
        true => local_name!("src"),
        false => local_name!("href"),
    };
    if (is_new || html) && *name == where_text_is && page(vm).dom.node(n).connected {
        return prepare(vm, n);
    }
    Ok(())
}
/// The parser has read a script's end. `line` is the line it began in,
/// counted from 0.
pub fn from_parser(vm: &mut Vm, n: NodeId, line: u32) -> Res<()> {
    if flags(vm, n) & script_flag::STARTED != 0 {
        return Ok(());
    }
    crate::trusted::vouch(vm, n);
    start(vm, n, Some(line), None)
}
/// The same for markup that is streamed into the page.
pub fn from_stream(vm: &mut Vm, n: NodeId, line: u32, stream: u32) -> Res<()> {
    if flags(vm, n) & script_flag::STARTED != 0 {
        return Ok(());
    }
    crate::trusted::vouch(vm, n);
    start(vm, n, Some(line), Some(stream))
}
/// Keeps a script from running, now and later.
pub fn never_run(vm: &mut Vm, n: NodeId) {
    set_flag(vm, n, script_flag::STARTED, true);
}
/// The markup of a stream has ended, and the scripts that waited for that run
/// each in a task of its own.
pub fn close_stream(vm: &mut Vm, id: u32) {
    let s = &mut page(vm).scripts;
    let Some(at) = s.streams.iter().position(|s| s.id == id) else {
        return;
    };
    if s.streams[at].deferred.is_empty() {
        s.streams.remove(at);
        return;
    }
    s.streams[at].ended = true;
    crate::task::queue(vm, |vm, _| run_arrived(vm), Value::UNDEFINED);
}
/// What is asked for a script. `across` is what `crossorigin` says, if it is
/// there: another site has to agree then.
pub fn request(url: &str, across: Option<&str>) -> Request {
    let mut request = Request::get(url);
    request.initiator = "script";
    request.dest = "script";
    match across {
        Some(how) => request.across(how),
        None => request.strayed = Some(Default::default()),
    }
    request
}
/// The standard's "prepare the script element". Runs the script when it is its
/// turn, or has it fetched.
fn start(vm: &mut Vm, n: NodeId, parsed: Option<u32>, stream: Option<u32>) -> Res<()> {
    let has_async = page(vm).dom.has_attr(n, &local_name!("async"));
    set_flag(vm, n, script_flag::PARSED, false);
    if parsed.is_some() && !has_async {
        set_flag(vm, n, script_flag::NOT_ASYNC, false);
    }
    let p = page(vm);
    let mut source = p.dom.child_text(n);
    if p.dom.node(n).connected {
        match crate::trusted::comply_running(vm, n, source)? {
            Some(text) => source = text,
            None => return Ok(()),
        }
        // A policy of the page is a script, and may have started this one.
        if flags(vm, n) & script_flag::STARTED != 0 {
            return Ok(());
        }
    }
    let p = page(vm);
    let src = address(p, n);
    if (src.is_none() && source.is_empty()) || !p.dom.node(n).connected {
        return Ok(());
    }
    let a = |name: &LocalName| p.dom.attr(n, name);
    // Drawings have scripts that were never said to be in a language that way.
    let is_html = p.dom.is_html(n, &local_name!("script"));
    let language = a(&local_name!("language")).filter(|_| is_html);
    let Some(sort) = sort_of(a(&local_name!("type")), language) else {
        return Ok(());
    };
    if sort == Sort::Speculation && !crate::speculation::is_on(page(vm)) {
        return Ok(());
    }
    let is_async = has_async || flags(vm, n) & script_flag::NOT_ASYNC == 0 && parsed.is_none();
    if parsed.is_some() {
        set_flag(vm, n, script_flag::NOT_ASYNC, true);
    }
    set_flag(vm, n, script_flag::STARTED, true);
    let p = page(vm);
    let doc = p.dom.node(n).doc;
    if doc != p.doc() || !p.scripting {
        return Ok(());
    }
    if sort == Sort::Classic
        && (p.dom.has_attr(n, &local_name!("nomodule")) || !is_for_window(p, n))
    {
        return Ok(());
    }
    let defer = p.dom.has_attr(n, &local_name!("defer"));
    let charset = p.dom.attr(n, &local_name!("charset")).map(Text::to_str);
    let charset = charset
        .filter(|c| encoding_rs::Encoding::for_label(c.trim().as_bytes()).is_some())
        .or_else(|| p.dom.document(doc).map(|d| d.charset.clone()))
        .unwrap_or_default();
    let integrity = p.dom.attr(n, &local_name!("integrity")).map(Text::to_str);
    let integrity = integrity.unwrap_or_default();
    let how = How::of_element(p, n);
    p.scripts.last += 1;
    let id = p.scripts.last;
    let mut job = Job {
        is_added: parsed.is_none(),
        id,
        node: n,
        doc,
        sort,
        external: src.is_some(),
        line: parsed.unwrap_or(0),
        charset,
        integrity: integrity.clone(),
        asked: String::new(),
        how,
        made: None,
    };
    let base = crate::document::base_url(vm, doc);
    let Some(src) = src else {
        let text = source.to_str();
        let allowed = match parsed {
            _ if sort == Sort::Speculation => crate::csp::may_add_rules(vm, n, &text, parsed),
            Some(line) => crate::csp::may_run_at(vm, n, &text, line),
            None => crate::csp::may_run_added(vm, n, &text),
        };
        if !allowed {
            return Ok(());
        }
        if sort == Sort::Module {
            if parsed.is_some() && !is_async {
                page(vm).scripts.defer(stream, job);
            } else if is_async {
                page(vm).scripts.any_order.push(job);
            } else {
                page(vm).scripts.in_order.push_back(job);
            }
            let name = crate::handler::page_url(vm);
            let script = Script {
                text: source.to_str().into(),
                name: &name,
                base: Some(&base),
                start: (parsed.unwrap_or(0), 0),
                by: how.number(),
            };
            return crate::modules::inline(vm, script, crate::modules::For::Script(id));
        }
        let name = crate::handler::page_url(vm);
        job.made = Some(Made::Text(source.to_str(), name, base));
        // Rules for links do not ask what the page looks like yet.
        let of_page = parsed.is_some() && stream.is_none() && sort != Sort::Speculation;
        if of_page && page(vm).scripts.sheets > 0 && !crate::reader::is_nested(vm, doc) {
            page(vm).scripts.blocking = Some(job);
            return Ok(());
        }
        return execute(vm, job);
    };
    let is_file = !matches!(sort, Sort::ImportMap | Sort::Speculation);
    let url = (!src.is_empty() && is_file)
        .then(|| crate::url::resolve(&base, src.trimmed().to_str().as_str()))
        .flatten();
    let Some(url) = url else {
        let v = crate::page::wrap(vm, n);
        crate::task::queue(vm, |vm, v| fire_at(vm, v, "error"), v);
        return Ok(());
    };
    job.asked.clone_from(&url);
    if !crate::csp::may_bring(vm, n, (&url, None), parsed.is_some())
        || !is_described(vm, n, &url, &integrity, sort == Sort::Module)
    {
        let v = crate::page::wrap(vm, n);
        crate::task::queue(vm, |vm, v| fire_at(vm, v, "error"), v);
        return Ok(());
    }
    let is_waited_for = !is_async && parsed.is_some() && !defer && sort != Sort::Module;
    let scripts = &mut page(vm).scripts;
    if is_async {
        scripts.any_order.push(job);
    } else if parsed.is_none() {
        scripts.in_order.push_back(job);
    } else if defer || sort == Sort::Module {
        scripts.defer(stream, job);
    } else {
        // Nothing after it may be read before it has run.
        match stream {
            Some(id) => scripts.stream(id).blocking = Some(job),
            None => scripts.blocking = Some(job),
        }
    }
    if sort == Sort::Module {
        let whose = crate::modules::For::Script(id);
        let by = Asker {
            how,
            ..Asker::default()
        };
        let file = (&*url, Type::JavaScript);
        crate::modules::fetch(vm, file, &integrity, &by, whose);
        return Ok(());
    }
    let across = page(vm).dom.attr(n, &local_name!("crossorigin"));
    let across = across.map(Text::to_str);
    let mut request = request(&url, across.as_deref());
    request.rank = match is_waited_for {
        true => Rank::First,
        false => Rank::Later,
    };
    let p = page(vm);
    request.policy = crate::fetch::policy::of_element(p, n);
    let blocks = crate::held::would_hold(p, n, is_waited_for);
    let request = p.sign(request);
    let request = p.wire.borrow_mut().start(request);
    if blocks {
        p.wire.borrow_mut().holds_paint(request);
    }
    p.scripts.expect(request, Coming::Script(id));
    Ok(())
}
/// Whether a script says of its file what the page wants said of all of them.
fn is_described(vm: &mut Vm, n: NodeId, url: &str, integrity: &str, is_module: bool) -> bool {
    let mapped = match is_module && integrity.is_empty() {
        true => crate::modules::mapped_sums(vm, url),
        false => None,
    };
    let sums = mapped.as_deref().unwrap_or(integrity);
    let p = page(vm);
    let doc = p.dom.node(n).doc;
    let is_lent = is_module || p.dom.has_attr(n, &local_name!("crossorigin"));
    crate::fetch::required::may_bring(vm, doc, "script", url, (sums, is_lent))
}
/// Where a script's text is: in SVG the address has the name it has for links.
fn address(p: &crate::page::Page, n: NodeId) -> Option<Text> {
    if p.dom.is_html(n, &local_name!("script")) {
        return p.dom.attr(n, &local_name!("src")).cloned();
    }
    let href = local_name!("href");
    let own = p.dom.attr(n, &href);
    own.or_else(|| p.dom.attr_ns(n, &ns!(xlink), &href))
        .cloned()
}
/// The old `for` and `event` attributes, which name what a script is for.
fn is_for_window(p: &crate::page::Page, n: NodeId) -> bool {
    let (Some(f), Some(e)) = (
        p.dom.attr(n, &local_name!("for")),
        p.dom.attr(n, &local_name!("event")),
    ) else {
        return true;
    };
    let e = e.trimmed();
    f.trimmed().eq_ignore_case("window")
        && (e.eq_ignore_case("onload") || e.eq_ignore_case("onload()"))
}

/// Text in the encoding its own first bytes, the server, or `fallback` name.
pub fn decode_as(body: &[u8], content_type: Option<&str>, fallback: &str) -> String {
    let label = content_type
        .and_then(|t| {
            t.to_ascii_lowercase()
                .split("charset=")
                .nth(1)
                .map(str::to_string)
        })
        .unwrap_or_default();
    let label = label.trim_matches(|c: char| c == '"' || c == '\'' || c == ' ' || c == ';');
    let encoding = encoding_rs::Encoding::for_label(label.as_bytes())
        .or_else(|| encoding_rs::Encoding::for_label(fallback.as_bytes()))
        .unwrap_or(encoding_rs::UTF_8);
    encoding.decode(body).0.into_owned()
}
pub fn decode(body: &[u8], content_type: Option<&str>) -> String {
    decode_as(body, content_type, "utf-8")
}

/// Something arrived. True when it was for a script.
pub fn arrived(vm: &mut Vm, id: u64, what: &Arrival) -> Res<bool> {
    let p = page(vm);
    let Some(l) = p.scripts.loading.get_mut(&id) else {
        return Ok(false);
    };
    let failed = match what {
        Arrival::Sent(_) | Arrival::Picture(..) => return Ok(true),
        Arrival::Head(h) => {
            l.head = h.clone();
            l.strayed = p.wire.borrow().has_strayed(id);
            return Ok(true);
        }
        Arrival::Data(d) => {
            l.body.extend_from_slice(d);
            return Ok(true);
        }
        Arrival::Done => None,
        Arrival::Failed(why) => Some(why.clone()),
    };
    let l = p.scripts.loading.remove(&id).expect("just seen");
    let strayed = l.strayed;
    let got = match failed {
        None => Ok((l.head, l.body)),
        Some(why) => Err(why),
    };
    match l.what {
        Coming::Module(url, kind) => crate::modules::arrived(vm, (url, kind), got)?,
        Coming::Script(id) => {
            let made = made(vm, id, got, strayed);
            ready(vm, id, made);
        }
    }
    Ok(true)
}
/// Whether a file is a script by what the server says of it.
pub fn is_script_file(head: &Head) -> bool {
    let kind = crate::fetch::mime::of_header(head.kind().as_deref());
    kind.is_some_and(|m| is_js_mime(&m.essence()))
}
/// Whether the site wants its word on what something is to be taken strictly.
pub fn says_nosniff(head: &Head) -> bool {
    let v = head.header("x-content-type-options").unwrap_or("");
    let first = v.split(',').next().unwrap_or("");
    let first = first.trim_matches([' ', '\t', '\r', '\n']);
    first.eq_ignore_ascii_case("nosniff")
}
fn made(vm: &mut Vm, id: u64, got: Result<(Head, Vec<u8>), String>, strayed: bool) -> Made {
    let Ok((head, body)) = got else {
        return Made::Nothing;
    };
    let kind = head.kind();
    // Of several kinds the last that means something counts.
    let mime = crate::fetch::mime::of_header(kind.as_deref());
    let mime = mime.map_or(String::new(), |m| m.essence());
    let refused = ["image/", "audio/", "video/"]
        .iter()
        .any(|k| mime.starts_with(k))
        || mime == "text/csv"
        || (!is_js_mime(&mime) && says_nosniff(&head));
    if refused || !(200..300).contains(&head.status) {
        return Made::Nothing;
    }
    let job = page(vm).scripts.job(id);
    let of_job = |j: &mut Job| {
        let from = (j.asked.clone(), !j.is_added);
        (j.node, j.charset.clone(), j.integrity.clone(), from)
    };
    let Some((n, charset, integrity, (asked, parsed))) = job.map(of_job) else {
        return Made::Nothing;
    };
    let url = head.url.clone();
    let went_on = crate::csp::went_on(&asked, &url);
    if went_on && !crate::csp::may_bring(vm, n, (&url, Some(&asked)), parsed) {
        return Made::Nothing;
    }
    let own = crate::handler::page_origin(vm);
    let is_foreign = strayed || head.is_foreign_to(&own);
    let is_muted = is_foreign && !page(vm).dom.has_attr(n, &local_name!("crossorigin"));
    if is_muted {
        // Nobody may find out what is in it by guessing.
        if crate::fetch::sha::names_any(&integrity) {
            return Made::Nothing;
        }
        page(vm).scripts.muted.insert(url.clone());
    }
    if !crate::fetch::sha::matches(&body, &integrity)
        || !crate::fetch::sha::is_as_sent(&head.headers, &body)
    {
        return Made::Nothing;
    }
    let doc = page(vm).dom.node(n).doc;
    if crate::csp::any_for(page(vm), doc) {
        crate::csp::tell_of_script(vm, doc, &url, (!is_muted).then_some(&body[..]));
    }
    let text = decode_as(&body, kind.as_deref(), &charset);
    // What it imports by a name that is no whole address would tell the page
    // where the file is from.
    let base = match is_muted {
        true => "about:blank".into(),
        false => url.clone(),
    };
    Made::Text(text, url, base)
}
/// A module script has all it needs, or never will.
pub fn module_ready(vm: &mut Vm, id: u64, found: Found) {
    ready(vm, id, found.map_or(Made::Nothing, Made::Module));
}
fn ready(vm: &mut Vm, id: u64, made: Made) {
    let Some(j) = page(vm).scripts.job(id) else {
        return;
    };
    j.made = Some(made);
    crate::task::queue(vm, |vm, _| run_arrived(vm), Value::UNDEFINED);
}
/// Runs the scripts that need not wait for the document.
fn run_arrived(vm: &mut Vm) -> Res<()> {
    let ours = rest::takes_turn(vm);
    let all = |vm: &mut Vm| rest::nothing(run_all_arrived(vm));
    let done = rest::then(vm, ours, &[], all, |vm, done, _| {
        if done.is_err() {
            // There may be more behind the one that was ended.
            crate::task::queue(vm, |vm, _| run_arrived(vm), Value::UNDEFINED);
        }
        done
    });
    done.map(|_| ())
}
/// Runs those that came while others were to go first.
pub fn run_held(vm: &mut Vm) {
    for r in crate::frame::windows(page(vm)) {
        if vm.has_realm(r) {
            vm.in_realm(r, |vm| {
                crate::task::queue(vm, |vm, _| run_arrived(vm), Value::UNDEFINED);
            });
        }
    }
}
fn run_all_arrived(vm: &mut Vm) -> Res<()> {
    let ours = rest::takes(vm);
    if !crate::first::holds_scripts(page(vm)) {
        let s = &mut page(vm).scripts;
        let next = if s.in_order.front().is_some_and(|c| c.made.is_some()) {
            s.in_order.pop_front()
        } else {
            let at = s.any_order.iter().position(|c| c.made.is_some());
            at.map(|i| s.any_order.remove(i))
        };
        if let Some(c) = next {
            let run = |vm: &mut Vm| rest::nothing(execute(vm, c));
            let done = rest::then(vm, ours, &[], run, |vm, done, _| {
                done?;
                // Many may have come, and between two of them there is time for
                // whoever wants to use the page.
                crate::task::queue(vm, |vm, _| run_arrived(vm), Value::UNDEFINED);
                Ok(Value::UNDEFINED)
            });
            return done.map(|_| ());
        }
    }
    let mut read_on = false;
    loop {
        let of_streams = &mut page(vm).scripts.streams;
        let ready = |s: &Streamed| s.blocking.as_ref().is_some_and(|j| j.made.is_some());
        let Some(s) = of_streams.iter_mut().find(|s| ready(s)) else {
            break;
        };
        let (id, job) = (s.id, s.blocking.take());
        read_on = true;
        crate::streaming::around(vm, id, |vm| job.map_or(Ok(()), |j| execute(vm, j)))?;
    }
    if read_on {
        // Those who wait for the end of a stream hear of it first.
        crate::task::queue(vm, |vm, _| run_arrived(vm), Value::UNDEFINED);
        return Ok(());
    }
    let of_streams = &mut page(vm).scripts.streams;
    let next = of_streams.iter_mut().find_map(Streamed::next);
    of_streams.retain(|s| !s.ended || !s.deferred.is_empty());
    if let Some(j) = next {
        crate::task::queue(vm, |vm, _| run_arrived(vm), Value::UNDEFINED);
        return rest::opened(vm, ours, |vm| execute(vm, j));
    }
    Ok(())
}
/// Runs the next script that waited for the end of the document. False when it
/// has not arrived yet.
pub fn run_deferred(vm: &mut Vm) -> Res<bool> {
    let s = &mut page(vm).scripts;
    if s.sheets > 0 || !s.deferred.front().is_some_and(|j| j.made.is_some()) {
        return Ok(false);
    }
    match s.deferred.pop_front() {
        Some(j) => execute(vm, j).map(|()| true),
        None => Ok(false),
    }
}
/// Whether the script the parser waits for can run now.
pub fn blocking_ready(vm: &mut Vm) -> bool {
    let s = &page(vm).scripts;
    s.sheets == 0 && s.blocking.as_ref().is_some_and(|j| j.made.is_some())
}
pub fn run_blocking(vm: &mut Vm) -> Res<()> {
    match page(vm).scripts.blocking.take() {
        Some(j) => execute(vm, j),
        None => Ok(()),
    }
}

fn fire_at(vm: &mut Vm, v: Value, kind: &str) -> Res<()> {
    if let Some(t) = Target::of(vm, v) {
        fire(vm, t, kind, QUIET)?;
    }
    Ok(())
}
/// The standard's "execute the script element".
fn execute(vm: &mut Vm, job: Job) -> Res<()> {
    let ours = rest::takes(vm);
    if page(vm).dom.node(job.node).doc != job.doc {
        return Ok(());
    }
    if vm.ended().is_some() {
        // It came along with one that was ended, and has a turn of its own.
        page(vm).scripts.any_order.push(job);
        crate::task::queue(vm, |vm, _| run_arrived(vm), Value::UNDEFINED);
        return Ok(());
    }
    let v = crate::page::wrap(vm, job.node);
    let Some(made) = job.made else {
        return Ok(());
    };
    if matches!(made, Made::Nothing) {
        return fire_at(vm, v, "error");
    }
    let quiet = job.external || job.sort == Sort::Module;
    page(vm).scripts.quiet += u32::from(quiet);
    let what = || {
        // A script in the page goes by the address of that.
        let name = match &made {
            Made::Text(_, name, _) => name.clone(),
            _ => job.asked.clone(),
        };
        crate::performance::What::Block(name, job.line, job.sort == Sort::Module)
    };
    let is_run = matches!(job.sort, Sort::Classic | Sort::Module);
    let first = is_run && crate::performance::script_enters(vm, what);
    let run = |vm: &mut Vm| match made {
        Made::Text(text, ..) if job.sort == Sort::Speculation => {
            rest::nothing(add_rules(vm, job.node, &text))
        }
        Made::Text(text, _, base) if job.sort == Sort::ImportMap => {
            rest::nothing(add_map(vm, &text, &base))
        }
        Made::Text(text, name, base) => {
            let script = Script {
                text: text.into(),
                name: &name,
                base: Some(&base),
                start: (job.line, 0),
                by: job.how.number(),
            };
            run_classic(vm, job.node, script)
        }
        Made::Module(m) => rest::nothing(run_module(vm, m)),
        Made::Nothing => Ok(Value::UNDEFINED),
    };
    let done = rest::then(vm, ours, &[v], run, move |vm, done, kept| {
        let ours = rest::takes(vm);
        crate::performance::script_ends(vm, first);
        page(vm).scripts.quiet -= u32::from(quiet);
        if !job.external {
            return done;
        }
        let load = |vm: &mut Vm, v| fire_at(vm, v, "load");
        let done = done.map(|_| ());
        rest::nothing(rest::opened(vm, ours, |vm| {
            crate::cut::then(vm, done, load, kept[0])
        }))
    });
    done.map(|_| ())
}
fn run_classic(vm: &mut Vm, n: NodeId, script: Script) -> Res<Value> {
    let ours = rest::takes(vm);
    let p = page(vm);
    let in_shadow = p.dom.shadow(p.dom.root(n)).is_some();
    let old = std::mem::replace(&mut p.scripts.current, (!in_shadow).then_some(n));
    let run = |vm: &mut Vm| rest::script(vm, ours, |vm| vm.eval_part(script));
    rest::then(vm, ours, &[], run, move |vm, r, _| {
        let ours = rest::takes(vm);
        // The microtasks a script leaves are still part of its run, and ask
        // which one it is.
        let run = |vm: &mut Vm| {
            let ours = rest::takes(vm);
            match r {
                Err(t) if t.is_stopped() => return Err(t),
                Err(t) => report_first(vm, t.value())?,
                Ok(_) => {}
            }
            rest::nothing(rest::opened(vm, ours, checkpoint))
        };
        rest::then(vm, ours, &[], run, move |vm, done, _| {
            page(vm).scripts.current = old;
            done
        })
    })
}
/// Tells the page about an error of a script, and all who listen hear of it
/// before any microtask runs, as the script counts as running until then.
pub fn report_first(vm: &mut Vm, error: Value) -> Res<()> {
    let old = std::mem::replace(&mut page(vm).no_checkpoint, true);
    let done = report(vm, error);
    page(vm).no_checkpoint = old;
    done
}
pub fn run_module(vm: &mut Vm, m: Result<ModuleId, Value>) -> Res<()> {
    let ours = rest::takes(vm);
    let m = match m {
        Ok(m) => m,
        Err(v) => {
            report_first(vm, v)?;
            return rest::opened(vm, ours, checkpoint);
        }
    };
    let old = page(vm).scripts.current.take();
    let run = |vm: &mut Vm| rest::module(vm, ours, |vm| vm.run_module(m).map(Value::from));
    let done = rest::then(vm, ours, &[], run, move |vm, done, _| {
        let ours = rest::takes(vm);
        page(vm).scripts.current = old;
        let p = done?.as_object();
        let name = vm.intern("");
        let no = vm.new_native(name, 1, |vm, c| {
            let v = c.arg(vm, 0);
            report(vm, v)?;
            Ok(Value::UNDEFINED)
        });
        if let Some(p) = p {
            vm.perform_then(p, Value::UNDEFINED, no.into(), Value::UNDEFINED);
        }
        rest::nothing(rest::opened(vm, ours, checkpoint))
    });
    done.map(|_| ())
}
fn add_rules(vm: &mut Vm, n: NodeId, text: &str) -> Res<()> {
    match crate::speculation::add(vm, n, text) {
        Err(t) if !t.is_stopped() => {
            report(vm, t.value())?;
            checkpoint(vm)
        }
        done => done,
    }
}
fn add_map(vm: &mut Vm, text: &str, base: &str) -> Res<()> {
    let mut complaints = Vec::new();
    let map = crate::import_map::parse(vm, text, base, &mut complaints);
    page(vm).console.append(&mut complaints);
    match map {
        Ok(map) => {
            let all = page(vm).part::<crate::modules::Modules>();
            all.import_map.merge(map);
            Ok(())
        }
        Err(t) if t.is_stopped() => Err(t),
        Err(t) => {
            report(vm, t.value())?;
            checkpoint(vm)
        }
    }
}

/// Runs the microtasks, when no script is in the middle of something.
pub fn checkpoint(vm: &mut Vm) -> Res<()> {
    let ours = rest::takes(vm);
    // What runs because of a microtask does not start them all over.
    if vm.is_running() || page(vm).no_checkpoint {
        return Ok(());
    }
    page(vm).no_checkpoint = true;
    let done = rest::script(vm, ours, Vm::run_jobs);
    if vm.is_parked() {
        rest::later(vm, &[], |vm, done, _| {
            page(vm).no_checkpoint = false;
            done?;
            // Those that came after the one that was put aside.
            rest::nothing(checkpoint(vm))
        });
        return done;
    }
    page(vm).no_checkpoint = false;
    done?;
    crate::page::moment_is_over(vm);
    crate::idb::rest(vm);
    note_rejections(vm);
    crate::changes::settle(vm)
}

// ---- Errors ----

/// Tells the window that a function is from about what the function has thrown.
pub fn report_of(vm: &mut Vm, f: Value, error: Value) -> Res<()> {
    let of = f.as_object().filter(|_| f.is_object());
    let of = of.map(|f| vm.function_realm(f).unwrap_or(vm.realm_of(f)));
    match of.filter(|&r| crate::frame::is_live(page(vm), r)) {
        Some(r) => vm.in_realm(r, |vm| report(vm, error)),
        None => report(vm, error),
    }
}
/// Tells the page about an error nobody caught.
pub fn report(vm: &mut Vm, error: Value) -> Res<()> {
    vm.root(error);
    let muted = |vm: &mut Vm, name: &str| page(vm).scripts.muted.contains(name);
    let place = vm.place_of(error);
    vm.thrown = None;
    // Whoever looks after the page is told more than its scripts are.
    let told = match (vm.stack_text(error), &place) {
        (None, Some(p)) => {
            let what = crate::console::inspect(vm, error);
            format!("Uncaught {what}\n    at {}:{}:{}", p.name, p.line, p.column)
        }
        _ => format!("Uncaught {}", crate::console::blame(vm, error)),
    };
    let (message, place, error) = match place {
        Some(p) if muted(vm, &p.name) => ("Script error.".to_string(), None, Value::NULL),
        place => {
            let text = match vm.host_data::<crate::event::Event>(error) {
                Some(_) => "Uncaught".to_string(),
                None => format!("Uncaught {}", vm.describe(error)),
            };
            let at = place.map_or_else(
                || (crate::handler::page_url(vm), 0, 0),
                |p| (p.name, p.line, p.column),
            );
            (text, Some(at), error)
        }
    };
    announce(vm, message, told, place.unwrap_or_default(), error)
}
/// Tells the page of an error in a worker that nobody has dealt with there.
pub fn report_worker(
    vm: &mut Vm,
    message: String,
    told: String,
    place: (String, u32, u32),
) -> Res<()> {
    announce(vm, message, told, place, Value::NULL)
}
/// Tells the page of a fault that no script has thrown.
pub fn report_words(vm: &mut Vm, message: &str) -> Res<()> {
    let place = (crate::handler::page_url(vm), 0, 0);
    announce(vm, message.into(), message.into(), place, Value::NULL)
}
fn announce(
    vm: &mut Vm,
    message: String,
    told: String,
    place: (String, u32, u32),
    error: Value,
) -> Res<()> {
    // It has to be known at once whether somebody has said something.
    rest::takes(vm);
    if page(vm).scripts.reporting {
        // The one that hears of errors has made one itself.
        if !crate::workers::tell_owner(vm, &message, &told, &place) {
            page(vm).console.push(told);
        }
        return Ok(());
    }
    page(vm).scripts.reporting = true;
    let done = tell(vm, &message, &place, error);
    page(vm).scripts.reporting = false;
    if done? && !crate::workers::tell_owner(vm, &message, &told, &place) {
        page(vm).console.push(told);
    }
    Ok(())
}
/// Has the window hear of an error. True when nobody has said that it knows.
fn tell(vm: &mut Vm, message: &str, place: &(String, u32, u32), error: Value) -> Res<bool> {
    let text = vm.new_str(message);
    vm.root(text);
    let file = vm.new_str(&place.0);
    let e = crate::event::trusted(
        vm,
        &ERROR_EVENT,
        "error",
        crate::event::CANCELABLE,
        &[
            ("message", text),
            ("filename", file),
            ("lineno", Value::from_u32(place.1)),
            ("colno", Value::from_u32(place.2)),
            ("error", error),
        ],
    );
    crate::event::dispatch(vm, Target::Obj(vm.global), e)
}

/// Set as the engine's `on_rejection`: collects promises that failed with
/// nobody listening. A second call takes one back.
pub fn on_rejection(vm: &mut Vm, promise: Obj, handled: bool) {
    let r = vm.realm_of(promise);
    vm.in_realm(r, |vm| rejected(vm, promise, handled));
}
fn rejected(vm: &mut Vm, promise: Obj, handled: bool) {
    let reason = match vm.promise_state(promise.into()) {
        PromiseState::Rejected(v) => v,
        _ => Value::UNDEFINED,
    };
    // Nobody hears of what a script of another site does, unless that site
    // lets the page look into it.
    let by = vm.running_script();
    if by.is_some_and(|by| page(vm).scripts.muted.contains(&*by)) {
        return;
    }
    let p = page(vm);
    let s = &mut p.scripts;
    if !handled {
        s.rejections.push((promise, reason, 0));
        p.rejecting.push(p.realm);
        return;
    }
    if let Some(i) = s.rejections.iter().position(|r| r.0 == promise) {
        s.rejections.remove(i);
        return;
    }
    if let Some(i) = s.told.iter().position(|&p| p == promise) {
        s.told.remove(i);
        crate::task::queue(
            vm,
            |vm, p| rejection_event(vm, "rejectionhandled", p, QUIET).map(|_| ()),
            promise.into(),
        );
    }
}
fn rejection_event(vm: &mut Vm, kind: &str, p: Value, how: crate::event::How) -> Res<bool> {
    let reason = match vm.promise_state(p) {
        PromiseState::Rejected(v) => v,
        _ => Value::UNDEFINED,
    };
    let fields = [("promise", p), ("reason", reason)];
    let e = crate::event::trusted(vm, &PROMISE_REJECTION_EVENT, kind, how, &fields);
    crate::event::dispatch(vm, Target::Obj(vm.global), e)
}
/// Sees to it that the page is told of promises that failed and were left
/// alone. It has until then to do something about them.
fn note_rejections(vm: &mut Vm) {
    let mut all = std::mem::take(&mut page(vm).rejecting);
    all.sort_unstable();
    all.dedup();
    for r in all {
        if vm.has_realm(r) {
            vm.in_realm(r, note_rejections_here);
        }
    }
}
fn note_rejections_here(vm: &mut Vm) {
    let s = &mut page(vm).scripts;
    if s.rejections.iter().all(|r| r.2 != 0) {
        return;
    }
    s.batches += 1;
    let batch = s.batches;
    s.rejections
        .iter_mut()
        .filter(|r| r.2 == 0)
        .for_each(|r| r.2 = batch);
    vm.unhandled.clear();
    crate::task::queue(vm, tell_rejections, Value::from_u32(batch));
}
fn tell_rejections(vm: &mut Vm, batch: Value) -> Res<()> {
    let batch = vm.to_uint32(batch)?;
    let s = &page(vm).scripts;
    let list: Vec<Obj> = s
        .rejections
        .iter()
        .filter(|r| r.2 == batch)
        .map(|r| r.0)
        .collect();
    for &p in &list {
        vm.root(p.into());
    }
    for p in list {
        let left = |vm: &mut Vm| {
            let r = &page(vm).scripts.rejections;
            r.iter().find(|r| r.0 == p).map(|r| r.1)
        };
        if left(vm).is_none() {
            continue;
        }
        let quiet = rejection_event(vm, "unhandledrejection", p.into(), crate::event::CANCELABLE)?;
        checkpoint(vm)?;
        // Taken back while the page was being told.
        let Some(reason) = left(vm) else { continue };
        let s = &mut page(vm).scripts;
        s.rejections.retain(|r| r.0 != p);
        s.told.push(p);
        if quiet {
            let text = crate::console::blame(vm, reason);
            page(vm)
                .console
                .push(format!("Uncaught (in promise) {text}"));
        }
    }
    Ok(())
}

/// Elements of the HTML and SVG namespaces both have scripts.
pub fn is_script(p: &crate::page::Page, n: NodeId) -> bool {
    p.dom.element(n).is_some_and(|e| {
        e.name.local == local_name!("script") && (e.name.ns == ns!(html) || e.name.ns == ns!(svg))
    })
}
