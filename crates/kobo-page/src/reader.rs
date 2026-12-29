//! Documents that are still being read, and scripts that write into them.
//!
//! Reading stops for every script, and stands still while a script or a style
//! sheet the script depends on is on its way. Nothing in here waits: whoever
//! runs the page calls [`advance`] again when something has arrived.

use crate::error::dom_error;
use crate::event::{Target, BUBBLES, QUIET};
use crate::page::{page, Part};
use crate::performance::{note, Moment};
use crate::rest;
use kobo_dom::parse::{HtmlParser, Reading, Step};
use kobo_dom::xml::{XmlParser, XmlStep};
use kobo_dom::{NodeId, Quirks};
use kobo_js::{Res, Value, Vm};
use std::any::Any;
use std::collections::VecDeque;
use std::time::Instant;

/// So much HTML is read in one go, so that a long page does not hold up
/// everything else.
const PIECE: usize = 32 * 1024;

struct Reader {
    id: u32,
    doc: NodeId,
    /// Away only while it reads.
    parser: Option<HtmlParser>,
    xml: Option<Xml>,
    /// Text that came and has not been given to the parser.
    waiting: VecDeque<String>,
    /// No more text comes from outside.
    ended: bool,
    /// Made by `document.open`, so that scripts may write at any time.
    by_script: bool,
    /// A script that has been read and not run, as another one was ended before
    /// it, with how many lines come before it.
    due: Option<(NodeId, u32)>,
}

/// XML is read once it is there as a whole, as the way it is written can rule
/// out all of it. A document has one of these, so its size does not matter.
#[allow(clippy::large_enum_variant)]
enum Xml {
    Coming(String),
    /// Away only while it reads.
    Reading(Option<XmlParser>),
}

/// How far a document has come on its way to `load`.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum Stage {
    #[default]
    Reading,
    /// Read to its end; the scripts that waited for that are running.
    Read,
    /// `DOMContentLoaded` is about to be sent.
    Telling,
    /// Only pictures, late scripts and the like are missing.
    Waiting,
    Loaded,
}

#[derive(Default)]
pub struct Readers {
    list: Vec<Reader>,
    last: u32,
    pub stage: Stage,
    /// What `load` waits for apart from scripts and style sheets.
    pub holds: u32,
    /// Those of them that are pictures.
    pictures: u32,
    /// When all but what `load` waits for was done.
    since: Option<Instant>,
    /// Constructors of custom elements that run on behalf of the parser,
    /// which must not write.
    pub no_writing: Vec<NodeId>,
    /// Documents that are just being told that their page is being left. They
    /// cannot be begun anew then.
    pub leaving: Vec<NodeId>,
    /// The document whose reading was broken off before it was done. It stays
    /// as it is and is not begun anew.
    cut: Option<NodeId>,
    /// Those of them whose scripts have been told that nobody sees them.
    pub unseen: Vec<NodeId>,
    /// The page's scripts are off, so whatever is one is passed over.
    is_silent: bool,
}
impl Part for Readers {
    fn weigh(&self) -> usize {
        let text = |r: &Reader| r.waiting.iter().map(String::len).sum::<usize>();
        self.list.iter().map(|r| 500 + text(r)).sum()
    }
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
        self.list
            .iter()
            .flat_map(|r| {
                let held = r.parser.as_ref().map(HtmlParser::held);
                let mut all: Vec<NodeId> = held.into_iter().flatten().chain([r.doc]).collect();
                all.extend(r.due.map(|d| d.0));
                if let Some(Xml::Reading(Some(p))) = &r.xml {
                    all.extend(p.held());
                }
                all
            })
            .collect()
    }
}

fn readers(vm: &mut Vm) -> &mut Readers {
    page(vm).part::<Readers>()
}
fn reader(vm: &mut Vm, doc: NodeId) -> Option<&mut Reader> {
    readers(vm).list.iter_mut().find(|r| r.doc == doc)
}
fn parser(vm: &mut Vm, id: u32) -> Option<&mut HtmlParser> {
    let r = readers(vm).list.iter_mut().find(|r| r.id == id)?;
    r.parser.as_mut()
}
pub fn stage(vm: &mut Vm) -> Stage {
    readers(vm).stage
}
/// Whether all of the page in front has been read.
pub fn is_read(p: &crate::page::Page) -> bool {
    let r = p.part_ref::<Readers>();
    r.is_some_and(|r| r.stage != Stage::Reading)
}
/// Makes the `load` event wait for one thing more, or one less.
pub fn hold_load(vm: &mut Vm, more: bool) {
    let r = readers(vm);
    r.holds = if more {
        r.holds + 1
    } else {
        r.holds.saturating_sub(1)
    };
}
/// The same for a picture, for which it does not wait for ever.
pub fn hold_for_picture(vm: &mut Vm, more: bool) {
    hold_load(vm, more);
    let r = readers(vm);
    r.pictures = if more {
        r.pictures + 1
    } else {
        r.pictures.saturating_sub(1)
    };
}
/// When `load` comes although something is missing, if that is only what the
/// page can do without for now: see [`crate::live::Options::load_waits`].
pub fn until(p: &crate::page::Page) -> Option<Instant> {
    let r = p.part_ref::<Readers>()?;
    let is_waiting = r.stage == Stage::Waiting && r.holds == r.pictures;
    let is_extra = is_waiting && p.scripts.sheets == 0 && p.scripts.are_extra();
    Some(r.since.filter(|_| is_extra)? + p.options.load_waits?)
}
/// Whether the script that is being read stands in text another script wrote.
pub fn is_nested(vm: &mut Vm, doc: NodeId) -> bool {
    depth(vm, doc) > 1
}
fn depth(vm: &mut Vm, doc: NodeId) -> usize {
    let parser = reader(vm, doc).and_then(|r| r.parser.as_ref());
    parser.map_or(0, HtmlParser::depth)
}
/// Whether a script the parser is waiting for keeps this document waiting.
fn is_blocked(vm: &mut Vm, doc: NodeId) -> bool {
    let p = page(vm);
    p.document == Some(doc) && p.scripts.is_blocking()
}

/// Whether nothing can be read before something has arrived.
pub fn stands(vm: &mut Vm) -> bool {
    let doc = page(vm).doc();
    if is_blocked(vm, doc) {
        return !crate::script::blocking_ready(vm);
    }
    reader(vm, doc).is_none_or(|r| {
        let has_text = r.parser.as_ref().is_some_and(HtmlParser::has_text);
        !has_text && r.waiting.is_empty() && !r.ended && r.due.is_none()
    })
}

/// Begins to read a document.
pub fn begin(vm: &mut Vm, doc: NodeId, by_script: bool) {
    let is_shown = page(vm).document == Some(doc);
    let how = Reading {
        scripting: is_shown && page(vm).scripting,
        ..Reading::default()
    };
    let html = page(vm).dom.is_html_doc(doc);
    let all = readers(vm);
    all.last += 1;
    let reader = Reader {
        id: all.last,
        doc,
        parser: html.then(|| HtmlParser::new(doc, how)),
        xml: (!html).then(|| Xml::Coming(String::new())),
        waiting: VecDeque::new(),
        ended: false,
        by_script,
        due: None,
    };
    all.list.retain(|r| r.doc != doc);
    all.list.push(reader);
    if is_shown {
        all.stage = Stage::Reading;
        let p = page(vm);
        p.scripts.drop_parsed();
        p.ready_state = "loading";
        p.settled = false;
        p.content_told = false;
        if !by_script {
            crate::frame::reveal::again(vm);
        }
    }
}
/// More of the document came from outside.
pub fn push(vm: &mut Vm, doc: NodeId, mut text: &str) {
    let Some(r) = reader(vm, doc) else { return };
    while !text.is_empty() {
        let mut cut = text.len().min(PIECE);
        while !text.is_char_boundary(cut) {
            cut += 1;
        }
        r.waiting.push_back(text[..cut].to_string());
        text = &text[cut..];
    }
}
/// The page's scripts are off, wherever the one was that ended them. What is
/// left of the document is read all the same with [`advance`].
pub fn go_silent(vm: &mut Vm) {
    let p = page(vm);
    p.scripting = false;
    p.scripts.drop_parsed();
    let all = readers(vm);
    all.is_silent = true;
    for r in &mut all.list {
        r.due = None;
        let Some(p) = &mut r.parser else { continue };
        while p.depth() > 0 {
            p.end_script();
        }
    }
}
/// Nothing more will come from outside.
pub fn end(vm: &mut Vm, doc: NodeId) {
    if let Some(r) = reader(vm, doc) {
        r.ended = true;
    }
}

/// The document of the running window is as complete as it will ever be, as a
/// script has told it to stop. Nobody hears that it has loaded.
pub fn give_up(vm: &mut Vm) -> Res<()> {
    let doc = page(vm).doc();
    let was = stage(vm);
    if was == Stage::Loaded {
        return Ok(());
    }
    readers(vm).stage = Stage::Loaded;
    if let Some(at) = readers(vm).list.iter().position(|r| r.doc == doc) {
        let reader = readers(vm).list.remove(at);
        readers(vm).cut = Some(doc);
        if let Some(mut p) = reader.parser {
            p.end(&mut page(vm).dom);
        }
    }
    let p = page(vm);
    p.scripts.drop_parsed();
    p.settled = true;
    p.content_told = true;
    if was == Stage::Reading {
        p.ready_state = "complete";
        return crate::css::sheets::from_parser(vm);
    }
    ready(vm, "complete")
}

/// Reads a little further: up to the end of the next script, or to the end of
/// a piece. False when there is nothing to read, or a script to wait for.
pub fn advance(vm: &mut Vm, doc: NodeId) -> Res<bool> {
    let ours = rest::takes(vm);
    if is_blocked(vm, doc) {
        return rest::opened(vm, ours, |vm| run_blocking(vm, doc));
    }
    let Some(r) = reader(vm, doc) else {
        return Ok(false);
    };
    if let Some((n, before)) = r.due.take() {
        let id = r.id;
        let run = |vm: &mut Vm| crate::script::from_parser(vm, n, before);
        rest::opened(vm, ours, |vm| around_script(vm, id, run))?;
        return Ok(true);
    }
    if r.xml.is_some() {
        return advance_xml(vm, doc);
    }
    let Some(parser) = &mut r.parser else {
        return Ok(false);
    };
    if !parser.has_text() && r.ended && r.waiting.is_empty() {
        parser.finish();
    }
    if !parser.has_text() {
        match r.waiting.pop_front() {
            Some(t) => parser.push(&t),
            None if r.ended && parser.depth() == 0 => {
                return finish(vm, doc).map(|()| true);
            }
            None => return Ok(false),
        }
    }
    rest::opened(vm, ours, |vm| read(vm, doc))?;
    Ok(true)
}
fn advance_xml(vm: &mut Vm, doc: NodeId) -> Res<bool> {
    let Some(r) = reader(vm, doc) else {
        return Ok(false);
    };
    let ended = r.ended;
    if let Some(Xml::Coming(text)) = &mut r.xml {
        if let Some(t) = r.waiting.pop_front() {
            text.push_str(&t);
            return Ok(true);
        }
        if !ended {
            return Ok(false);
        }
        let parser = XmlParser::new(doc, text, false);
        r.xml = Some(Xml::Reading(Some(parser)));
    }
    let Some(Xml::Reading(parser)) = &mut r.xml else {
        return Ok(false);
    };
    let Some(mut parser) = parser.take() else {
        return Ok(false);
    };
    let step = parser.step(&mut page(vm).dom);
    let line = parser.line();
    if let Some(r) = reader(vm, doc) {
        r.xml = Some(Xml::Reading(Some(parser)));
    }
    match step {
        Ok(XmlStep::Script(n)) => {
            let done = crate::css::sheets::from_parser(vm);
            script(vm, doc, done, n, line)?;
        }
        Ok(XmlStep::Custom(n)) => {
            if !readers(vm).is_silent {
                rest::closed(vm, |vm| crate::custom::from_parser(vm, doc, n))?;
            }
        }
        Ok(XmlStep::Done) => finish(vm, doc)?,
        Err(e) => {
            let root = page(vm).dom.document_element(doc);
            crate::parsing::say_error(vm, doc, root, &e);
            finish(vm, doc)?;
        }
    }
    Ok(true)
}
/// How many lines of the page come before the text of a script that ends in
/// this line.
pub fn lines_before(vm: &mut Vm, script: NodeId, end: u32) -> u32 {
    let text = page(vm).dom.child_text(script);
    let lines = text.units().filter(|&u| u == 10).count() as u32;
    end.saturating_sub(lines + 1)
}
fn run_blocking(vm: &mut Vm, doc: NodeId) -> Res<bool> {
    let ours = rest::takes(vm);
    if depth(vm, doc) > 0 || !crate::script::blocking_ready(vm) {
        return Ok(false);
    }
    let Some(id) = reader(vm, doc).map(|r| r.id) else {
        return Ok(false);
    };
    let run = |vm: &mut Vm| around_script(vm, id, crate::script::run_blocking);
    rest::opened(vm, ours, run)?;
    Ok(true)
}
/// Runs a script at the place the parser has come to.
fn around_script(vm: &mut Vm, id: u32, run: impl FnOnce(&mut Vm) -> Res<()>) -> Res<()> {
    let ours = rest::takes(vm);
    if let Some(p) = parser(vm, id) {
        p.begin_script();
    }
    let run = |vm: &mut Vm| rest::nothing(run(vm));
    let done = rest::then(vm, ours, &[], run, move |vm, done, _| {
        if let Some(p) = parser(vm, id) {
            p.end_script();
        }
        done
    });
    done.map(|_| ())
}
/// Reads until a script has run, or the text at hand is used up.
fn read(vm: &mut Vm, doc: NodeId) -> Res<()> {
    let ours = rest::takes(vm);
    let Some(mut parser) = reader(vm, doc).and_then(|r| r.parser.take()) else {
        return Ok(());
    };
    let step = parser.step(&mut page(vm).dom);
    let line = parser.line() as u32;
    if let Some(r) = reader(vm, doc) {
        r.parser = Some(parser);
    }
    if !page(vm).dom.fetched.is_empty() {
        let around = crate::patches::Around {
            rules: None,
            run: true,
        };
        crate::patches::begin(vm, &around);
    }
    if let Step::Custom(n) = step {
        if readers(vm).is_silent {
            return Ok(());
        }
        return crate::custom::from_parser(vm, doc, n);
    }
    let done = crate::css::sheets::from_parser(vm);
    match step {
        Step::Script(n) => rest::opened(vm, ours, |vm| script(vm, doc, done, n, line)),
        _ => done,
    }
}
/// The parser has come to a script. `done` is how all before it went.
fn script(vm: &mut Vm, doc: NodeId, done: Res<()>, n: NodeId, line: u32) -> Res<()> {
    if readers(vm).is_silent {
        return Ok(());
    }
    let ours = rest::takes(vm);
    let keep = page(vm).held.len();
    page(vm).held.push(n);
    let first = |vm: &mut Vm| rest::nothing(done.and_then(|()| crate::script::checkpoint(vm)));
    let done = rest::then(vm, ours, &[], first, move |vm, done, _| {
        let ours = rest::takes(vm);
        page(vm).held.truncate(keep);
        let before = lines_before(vm, n, line);
        // What the page waits for may be there now and not for long.
        crate::held::settle(vm);
        let Some(r) = reader(vm, doc) else {
            return done;
        };
        if done.is_err() {
            r.due = Some((n, before));
            return done;
        }
        let id = r.id;
        let run = |vm: &mut Vm| {
            let done = crate::script::from_parser(vm, n, before);
            crate::held::look(vm, n);
            done
        };
        rest::nothing(rest::opened(vm, ours, |vm| around_script(vm, id, run)))
    });
    done.map(|_| ())
}
/// The end of the text has been reached.
fn finish(vm: &mut Vm, doc: NodeId) -> Res<()> {
    let all = readers(vm);
    let Some(at) = all.list.iter().position(|r| r.doc == doc) else {
        return Ok(());
    };
    let reader = all.list.remove(at);
    if let Some(mut p) = reader.parser {
        p.end(&mut page(vm).dom);
    }
    let done = crate::css::sheets::from_parser(vm);
    if page(vm).document != Some(doc) {
        return done;
    }
    crate::ahead::end(vm);
    if readers(vm).is_silent {
        // Nobody is left to be told.
        readers(vm).stage = Stage::Loaded;
        page(vm).ready_state = "complete";
        crate::fonts::look(vm);
        return Ok(());
    }
    readers(vm).stage = Stage::Read;
    crate::cut::then(vm, done, |vm, _| ready(vm, "interactive"), Value::UNDEFINED)
}
fn ready(vm: &mut Vm, state: &'static str) -> Res<()> {
    page(vm).ready_state = state;
    note(
        vm,
        match state {
            "interactive" => Moment::Interactive,
            _ => Moment::Complete,
        },
    );
    let doc = page(vm).doc();
    crate::event::fire(vm, Target::Node(doc), "readystatechange", QUIET).map(|_| ())
}
/// The steps between the end of the document and `load`. True when it did
/// one of them.
pub fn finish_loading(vm: &mut Vm) -> Res<bool> {
    match stage(vm) {
        Stage::Reading | Stage::Telling | Stage::Loaded => Ok(false),
        Stage::Read if crate::first::holds_scripts(page(vm)) => Ok(false),
        Stage::Read => {
            if page(vm).scripts.has_deferred() {
                return crate::script::run_deferred(vm);
            }
            if crate::css::sheets::holds_end(vm) {
                return Ok(false);
            }
            readers(vm).stage = Stage::Telling;
            crate::task::queue(vm, tell_content, Value::UNDEFINED);
            Ok(true)
        }
        Stage::Waiting => {
            let p = page(vm);
            let is_late = until(p).is_some_and(|t| p.tasks.now() >= t);
            let waits = p.scripts.waiting() || p.scripts.sheets > 0;
            let waits = waits || crate::frame::has_plan(p) || readers(vm).holds > 0;
            if waits && !is_late {
                return Ok(false);
            }
            readers(vm).stage = Stage::Loaded;
            crate::task::queue(vm, tell_loaded, Value::UNDEFINED);
            Ok(true)
        }
    }
}
fn tell_content(vm: &mut Vm, _: Value) -> Res<()> {
    if stage(vm) != Stage::Telling {
        return Ok(());
    }
    let ours = rest::takes_turn(vm);
    let now = page(vm).tasks.now();
    readers(vm).stage = Stage::Waiting;
    readers(vm).since = Some(now);
    page(vm).content_told = true;
    let doc = page(vm).doc();
    note(vm, Moment::ContentStart);
    let tell = |vm: &mut Vm| {
        let told = crate::event::fire(vm, Target::Node(doc), "DOMContentLoaded", BUBBLES);
        told.map(Value::bool)
    };
    after(vm, ours, tell, |vm, _| {
        rest::takes_turn(vm);
        note(vm, Moment::ContentEnd);
        #[cfg(feature = "offline")]
        crate::offline::clients::page_is_read(vm);
        crate::fonts::look(vm);
        let doc = page(vm).doc();
        crate::frame::sizing::ready(vm, doc);
        crate::frame::reveal::is_read(vm);
        crate::location::show_first(vm)
    })
}
/// Goes on with the next step, in a turn of its own when a script was ended in
/// the one before it.
fn after(
    vm: &mut Vm,
    ours: bool,
    run: impl FnOnce(&mut Vm) -> Res<Value>,
    next: crate::task::Run,
) -> Res<()> {
    let done = rest::then(vm, ours, &[], run, move |vm, done, _| {
        let done = done.map(|_| ());
        rest::nothing(crate::cut::then(vm, done, next, Value::UNDEFINED))
    });
    done.map(|_| ())
}
fn tell_loaded(vm: &mut Vm, _: Value) -> Res<()> {
    if stage(vm) != Stage::Loaded {
        return Ok(());
    }
    let ours = rest::takes_turn(vm);
    let tell = |vm: &mut Vm| {
        let run = |vm: &mut Vm| rest::nothing(ready(vm, "complete"));
        rest::then(vm, ours, &[], run, |vm, done, _| {
            done?;
            rest::nothing(crate::script::checkpoint(vm))
        })
    };
    after(vm, ours, tell, send_load)
}
fn send_load(vm: &mut Vm, _: Value) -> Res<()> {
    let ours = rest::takes_turn(vm);
    // The window hears of it as if the document had been told.
    let e = crate::event::trusted(vm, &crate::event::EVENT, "load", QUIET, &[]);
    let doc = Target::Node(page(vm).doc());
    let window = Target::Obj(vm.global);
    note(vm, Moment::LoadStart);
    crate::svg::moves::started(vm);
    crate::css::motion::shown(vm);
    let tell = |vm: &mut Vm| crate::event::dispatch_shown(vm, window, doc, e).map(Value::bool);
    after(vm, ours, tell, show_page)
}
fn show_page(vm: &mut Vm, _: Value) -> Res<()> {
    let ours = rest::takes_turn(vm);
    note(vm, Moment::LoadEnd);
    crate::refresh::loaded(vm);
    crate::fonts::look(vm);
    let doc = page(vm).doc();
    crate::frame::sizing::ready(vm, doc);
    let e = crate::event::trusted(
        vm,
        &crate::event::PAGE_TRANSITION_EVENT,
        "pageshow",
        crate::event::TRANSITION,
        &[("persisted", Value::FALSE)],
    );
    let doc = Target::Node(page(vm).doc());
    let window = Target::Obj(vm.global);
    let tell = |vm: &mut Vm| crate::event::dispatch_shown(vm, window, doc, e).map(Value::bool);
    let done = rest::then(vm, ours, &[], tell, |vm, done, _| {
        rest::takes(vm);
        page(vm).settled = true;
        if vm.realm() == crate::windows::MAIN {
            page(vm).tasks.draw();
        } else {
            crate::location::show_where_left(vm);
        }
        rest::nothing(done.map(|_| ()).and(crate::frame::loaded(vm)))
    });
    done.map(|_| ())
}

// ---- What scripts do ----

fn may_write(vm: &mut Vm, doc: NodeId) -> Res<()> {
    if !page(vm).dom.is_html_doc(doc) {
        return Err(dom_error(
            vm,
            "InvalidStateError",
            "Only HTML documents can be written to.",
        ));
    }
    if readers(vm).no_writing.contains(&doc) {
        return Err(dom_error(
            vm,
            "InvalidStateError",
            "The constructor of a custom element cannot write.",
        ));
    }
    Ok(())
}
/// Whether a document cannot be begun anew by a script.
fn is_shut(vm: &mut Vm, doc: NodeId) -> bool {
    let all = readers(vm);
    all.leaving.contains(&doc) || all.cut == Some(doc)
}
/// `document.open()`: empties the document and reads it anew from what is
/// written.
pub fn open(vm: &mut Vm, doc: NodeId) -> Res<()> {
    may_write(vm, doc)?;
    // Whoever may look into another page by `document.domain` may still not put
    // another one in its place.
    let by = crate::windows::caller(vm);
    let p = page(vm);
    let of = p.realm_of_doc(doc);
    if by != of
        && p.dom.document(doc).is_some_and(|d| d.has_window)
        && p.origin_of(by) != p.origin_of(of)
    {
        return Err(dom_error(
            vm,
            "SecurityError",
            "The document belongs to another site.",
        ));
    }
    if depth(vm, doc) > 0 || is_shut(vm, doc) {
        return Ok(());
    }
    crate::frame::stop_going(vm, doc);
    crate::frame::begun_anew(vm, doc);
    let mut all = crate::changes::subtree(page(vm), doc);
    while let Some(n) = all.pop() {
        if let Some(s) = page(vm).dom.element(n).and_then(|e| e.shadow) {
            all.extend(crate::changes::subtree(page(vm), s));
        }
        if let Some(o) = page(vm).wrapper(n) {
            crate::event::forget(vm, o, |_| true);
        }
    }
    if page(vm).document == Some(doc) {
        let window = vm.global;
        crate::event::forget(vm, window, |_| true);
    }
    page(vm).dom.replace_all(doc, None);
    if let Some(d) = page(vm).dom.document_mut(doc) {
        d.quirks = Quirks::No;
    }
    begin(vm, doc, true);
    // It has the address of whoever writes it from now on, if it is to be seen
    // at all. That is the one whose script was begun, whichever other window's
    // functions it has called on the way.
    let by = vm.realm_at(0).filter(|&r| vm.has_realm(r)).unwrap_or(by);
    let shown = page(vm).is_shown(doc);
    let by = page(vm).doc_of(by).filter(|&by| by != doc && shown);
    let url = by.and_then(|by| page(vm).dom.document(by));
    let url = url.map(|d| d.url.split('#').next().unwrap_or("").to_string());
    if let (Some(url), Some(d)) = (url, page(vm).dom.document_mut(doc)) {
        d.url = url;
        d.base = None;
    }
    crate::changes::settle(vm)
}
/// `document.write()`: reads the text at once, as far as that goes.
pub fn write(vm: &mut Vm, doc: NodeId, text: &str) -> Res<()> {
    may_write(vm, doc)?;
    let has_place = reader(vm, doc).is_some_and(|r| r.by_script) || depth(vm, doc) > 0;
    if !has_place {
        if is_shut(vm, doc) {
            return Ok(());
        }
        // The script that must not replace a page is one of that page.
        let p = page(vm);
        if p.scripts.quiet > 0 && p.document == Some(doc) {
            return Ok(());
        }
        open(vm, doc)?;
    }
    // A script that writes scripts that write scripts is read within itself.
    if depth(vm, doc) > 20 {
        return Ok(());
    }
    let Some(r) = reader(vm, doc) else {
        return Ok(());
    };
    let id = r.id;
    if let Some(p) = &mut r.parser {
        p.write(text);
    }
    while !is_blocked(vm, doc) && parser(vm, id).is_some_and(|p| p.has_text()) {
        read(vm, doc)?;
    }
    Ok(())
}
/// `document.close()`: what was written is all there is.
pub fn close(vm: &mut Vm, doc: NodeId) -> Res<()> {
    may_write(vm, doc)?;
    match reader(vm, doc) {
        Some(r) if r.by_script => r.ended = true,
        _ => return Ok(()),
    }
    if depth(vm, doc) > 0 {
        return Ok(());
    }
    while reader(vm, doc).is_some() && !is_blocked(vm, doc) {
        if !advance(vm, doc)? {
            break;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests;
