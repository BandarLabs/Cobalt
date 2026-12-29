//! `streamHTML()` and its relatives: streams whose text becomes part of the
//! page while it is still coming.
//!
//! What a stream has read so far is kept here, not in the object the stream
//! holds, because scripts it waits for come back to it by its number. An entry
//! goes when its stream ends, or when nobody can write to it any more.

use crate::error::dom_error;
use crate::page::{page, Part};
use crate::patches::Around;
use crate::sanitizer::Rules;
use crate::streams::{caught, host_data, readable, rejected, resolved, writable};
use kobo_dom::parse::{HtmlParser, Reading, Step};
use kobo_dom::stream::{Filter, Place};
use kobo_dom::NodeId;
use kobo_js::data::Kind;
use kobo_js::{Marker, Obj, Res, Value, Vm};
use std::any::Any;
use std::collections::VecDeque;

struct Entry {
    id: u32,
    /// What the stream holds. The entry lives as long as this does.
    state: Obj,
    stream: Option<Obj>,
    /// Away while it reads.
    parser: Option<HtmlParser>,
    /// What goes into the page, and whether scripts in the text run.
    around: Around,
    /// Text that came while a script had to be waited for.
    waiting: VecDeque<String>,
    /// The promise of `close()`, once that was called.
    closing: Option<Obj>,
    /// A script run by this markup is running further up.
    busy: bool,
    /// It waits for a script.
    blocked: bool,
    /// Ended from within, so nothing more is read.
    stopped: bool,
}

#[derive(Default)]
pub struct Streaming {
    list: Vec<Entry>,
    last: u32,
}
impl Streaming {
    /// How many streams are open.
    pub fn count(&self) -> usize {
        self.list.len()
    }
}
impl Part for Streaming {
    fn weigh(&self) -> usize {
        let text = |e: &Entry| e.waiting.iter().map(String::len).sum::<usize>();
        self.list.iter().map(|e| 500 + text(e)).sum()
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
    fn trace(&self, m: &mut Marker) {
        for e in &self.list {
            // The others live only for those who still write to them.
            if e.busy || e.blocked || e.closing.is_some() || !e.waiting.is_empty() {
                m.object(e.state);
            }
        }
    }
    fn trace_more(&self, m: &mut Marker) -> bool {
        let mut more = false;
        for e in &self.list {
            if m.has_object(e.state) {
                for o in e.stream.into_iter().chain(e.closing) {
                    more |= !m.has_object(o);
                    m.object(o);
                }
            }
        }
        more
    }
    fn nodes(&self) -> Vec<NodeId> {
        let parsers = self.list.iter().filter_map(|e| e.parser.as_ref());
        parsers.flat_map(HtmlParser::held).collect()
    }
    fn swept(&mut self, m: &Marker) {
        self.list.retain(|e| m.has_object(e.state));
    }
}

/// The number of an entry, as the stream's object holds it.
struct Handle(u32);
host_data!(Handle, |_s, _m| {});

fn list(vm: &mut Vm) -> &mut Vec<Entry> {
    &mut page(vm).part::<Streaming>().list
}
fn entry(vm: &mut Vm, id: u32) -> Option<&mut Entry> {
    list(vm).iter_mut().find(|e| e.id == id)
}

/// A stream whose text is read as if it stood in `context`, and goes to
/// `place`.
pub fn open(
    vm: &mut Vm,
    context: NodeId,
    place: Place,
    rules: Option<Rules>,
    (scripting, run): (bool, bool),
) -> Res<Obj> {
    let around = Around { rules, run };
    let state = begin(vm, context, place, (scripting, around));
    vm.root(state.into());
    let sink = writable::Sink::Native {
        state: state.into(),
        write,
        close,
        abort,
    };
    let stream = writable::create(vm, sink, readable::Start::None, 1.0, Value::UNDEFINED)?;
    let id = id_of(vm, state.into());
    if let Some(e) = entry(vm, id) {
        e.stream = Some(stream);
    }
    Ok(stream)
}
/// The same without a stream that a script could write to. Gives what the text
/// is handed to, with [`feed`], and lives only as long as somebody holds it.
pub fn begin(
    vm: &mut Vm,
    context: NodeId,
    place: Place,
    (scripting, around): (bool, Around),
) -> Obj {
    let how = Reading {
        registry: None,
        scripting,
        shadows: true,
        inert: !around.run,
    };
    let filter = around.rules.clone();
    let filter = filter.map(|r| Box::new(r) as Box<dyn Filter>);
    let parser = HtmlParser::into(&mut page(vm).dom, context, place, how, filter);
    let all = page(vm).part::<Streaming>();
    all.last += 1;
    let id = all.last;
    let proto = vm.intr.object_proto;
    let state = vm.new_with(proto, Kind::host(Handle(id)));
    vm.root(state.into());
    list(vm).push(Entry {
        id,
        state,
        stream: None,
        parser: Some(parser),
        around,
        waiting: VecDeque::new(),
        closing: None,
        busy: false,
        blocked: false,
        stopped: false,
    });
    state
}
/// Reads more text. False when there is no place for it any more.
pub fn feed(vm: &mut Vm, state: Value, text: String) -> Res<bool> {
    let id = id_of(vm, state);
    if is_lost(vm, id, false) {
        return end(vm, id).map(|()| false);
    }
    let Some(e) = entry(vm, id) else {
        return Ok(false);
    };
    e.waiting.push_back(text);
    read(vm, id)?;
    if is_lost(vm, id, true) {
        return end(vm, id).map(|()| false);
    }
    Ok(true)
}
/// Reads nothing more. What is there stays.
pub fn stop(vm: &mut Vm, state: Obj) -> Res<()> {
    abort(vm, state.into(), Value::UNDEFINED).map(|_| ())
}
/// The window that is running has gone, and with it all that was still to be
/// read for it.
pub fn window_gone(vm: &mut Vm) {
    if page(vm)
        .part_ref::<Streaming>()
        .is_none_or(|s| s.list.is_empty())
    {
        return;
    }
    let all: Vec<(u32, Option<Obj>)> = list(vm).iter().map(|e| (e.id, e.stream)).collect();
    let keep = vm.mark();
    for (id, stream) in all {
        let kobo_js::Throw(e) = gone(vm);
        vm.root(e);
        let closing = entry(vm, id).and_then(|e| e.closing);
        for o in stream.into_iter().chain(closing) {
            vm.root(o.into());
        }
        match entry(vm, id) {
            // Whoever is reading sees to the rest.
            Some(e) if e.busy => e.stopped = true,
            _ => _ = end(vm, id),
        }
        if let Some(p) = closing {
            vm.reject_promise(p, e);
        }
        if let Some(s) = stream {
            // Only a script that is being stopped fails here.
            let _ = writable::fail(vm, s, e);
        }
    }
    vm.release(keep);
}
/// What is thrown for a document whose window has gone.
pub fn gone(vm: &mut Vm) -> kobo_js::Throw {
    let what = "The document is no longer shown anywhere.";
    dom_error(vm, "InvalidStateError", what)
}
fn id_of(vm: &mut Vm, state: Value) -> u32 {
    vm.host_data::<Handle>(state).map_or(0, |h| h.0)
}

fn write(vm: &mut Vm, state: Value, chunk: Value) -> Res<Obj> {
    let id = id_of(vm, state);
    let text = crate::conv::text(vm, chunk);
    let text = match caught(text)? {
        Ok(t) => t.to_str(),
        Err(e) => {
            vm.root(e);
            end(vm, id)?;
            return Ok(rejected(vm, e));
        }
    };
    if is_lost(vm, id, false) {
        let e = lost(vm);
        end(vm, id)?;
        return Ok(rejected(vm, e));
    }
    if let Some(e) = entry(vm, id) {
        e.waiting.push_back(text);
        read(vm, id)?;
    }
    if is_lost(vm, id, true) {
        let e = lost(vm);
        end(vm, id)?;
        return Ok(rejected(vm, e));
    }
    Ok(resolved(vm, Value::UNDEFINED))
}
/// The text is over. The promise is kept once all of it has been read.
pub fn close(vm: &mut Vm, state: Value, _: Value) -> Res<Obj> {
    let id = id_of(vm, state);
    let p = vm.new_promise();
    vm.root(p.into());
    match entry(vm, id) {
        Some(e) => e.closing = Some(p),
        None => vm.resolve_promise(p, Value::UNDEFINED),
    }
    advance(vm, id)?;
    Ok(p)
}
fn abort(vm: &mut Vm, state: Value, _: Value) -> Res<Obj> {
    let id = id_of(vm, state);
    match entry(vm, id) {
        // Whoever is reading sees to the rest.
        Some(e) if e.busy => e.stopped = true,
        _ => end(vm, id)?,
    }
    Ok(resolved(vm, Value::UNDEFINED))
}

/// Whether the place the text goes to is gone; with `tried`, whether something
/// was to go there since.
fn is_lost(vm: &mut Vm, id: u32, tried: bool) -> bool {
    let Some(at) = list(vm).iter().position(|e| e.id == id) else {
        return false;
    };
    let Some(p) = list(vm)[at].parser.take() else {
        return false;
    };
    let is_lost = match tried {
        true => p.has_lost(),
        false => p.is_lost(&page(vm).dom),
    };
    list(vm)[at].parser = Some(p);
    is_lost
}
fn lost(vm: &mut Vm) -> Value {
    let kobo_js::Throw(e) = dom_error(
        vm,
        "HierarchyRequestError",
        "The node that the markup was to go in front of is no longer there.",
    );
    vm.root(e);
    e
}

/// Reads on after a script that had to be waited for, or up to the end that was
/// asked for.
pub fn advance(vm: &mut Vm, id: u32) -> Res<()> {
    read(vm, id)?;
    if is_lost(vm, id, true) {
        return give_up(vm, id);
    }
    let blocked = page(vm).scripts.stream_waits(id);
    let Some(e) = entry(vm, id).filter(|e| !e.busy && !blocked) else {
        return Ok(());
    };
    let Some(p) = e.closing else { return Ok(()) };
    if let Some(parser) = &mut e.parser {
        parser.finish();
    }
    read(vm, id)?;
    // What was left may have been a script.
    if entry(vm, id).is_none_or(|e| e.blocked) {
        return Ok(());
    }
    vm.root(p.into());
    // Even the last bit of text may find its place gone.
    if let Some(mut parser) = entry(vm, id).and_then(|e| e.parser.take()) {
        parser.end(&mut page(vm).dom);
        if parser.has_lost() {
            return give_up(vm, id);
        }
    }
    crate::script::close_stream(vm, id);
    end(vm, id)?;
    vm.resolve_promise(p, Value::UNDEFINED);
    Ok(())
}
/// Tells whoever writes that there is no place for the markup any more.
fn give_up(vm: &mut Vm, id: u32) -> Res<()> {
    let e = lost(vm);
    let ends = entry(vm, id).map(|e| (e.stream, e.closing));
    let (stream, closing) = ends.unwrap_or_default();
    for o in stream.into_iter().chain(closing) {
        vm.root(o.into());
    }
    end(vm, id)?;
    if let Some(p) = closing {
        vm.reject_promise(p, e);
    }
    match stream {
        Some(s) => writable::fail(vm, s, e),
        None => Ok(()),
    }
}
/// Runs the script a stream waited for, and reads on. What the script writes
/// into the stream comes after all that is there already.
pub fn around(vm: &mut Vm, id: u32, run: impl FnOnce(&mut Vm) -> Res<()>) -> Res<()> {
    if let Some(e) = entry(vm, id) {
        e.busy = true;
    }
    let done = run(vm);
    let Some(e) = entry(vm, id) else { return done };
    e.busy = false;
    if e.stopped {
        end(vm, id)?;
    }
    done?;
    advance(vm, id)
}
/// Reads all there is, up to a script that has to be waited for.
fn read(vm: &mut Vm, id: u32) -> Res<()> {
    match entry(vm, id) {
        Some(e) if !e.busy => e.busy = true,
        _ => return Ok(()),
    }
    let mut done = Ok(true);
    while matches!(done, Ok(true)) {
        done = step(vm, id);
    }
    let blocked = page(vm).scripts.stream_waits(id);
    let Some(e) = entry(vm, id) else {
        return done.map(|_| ());
    };
    e.busy = false;
    e.blocked = blocked;
    let stopped = e.stopped;
    done?;
    if stopped {
        end(vm, id)?;
    }
    Ok(())
}
/// One step of the parser. False when it has to stop.
fn step(vm: &mut Vm, id: u32) -> Res<bool> {
    if page(vm).scripts.stream_waits(id) {
        return Ok(false);
    }
    let Some(e) = entry(vm, id).filter(|e| !e.stopped) else {
        return Ok(false);
    };
    let Some(mut parser) = e.parser.take() else {
        return Ok(false);
    };
    let run = e.around.run;
    if !parser.has_text() {
        match e.waiting.pop_front() {
            Some(t) => parser.push(&t),
            None => {
                e.parser = Some(parser);
                return Ok(false);
            }
        }
    }
    let step = parser.step(&mut page(vm).dom);
    let line = parser.line() as u32;
    if let Some(e) = entry(vm, id) {
        e.parser = Some(parser);
    }
    if !page(vm).dom.fetched.is_empty() {
        let around = entry(vm, id).map(|e| e.around.clone());
        if let Some(around) = around {
            crate::patches::begin(vm, &around);
        }
    }
    if let Step::Custom(n) = step {
        let doc = page(vm).dom.node(n).doc;
        return crate::custom::from_parser(vm, doc, n).map(|()| true);
    }
    crate::changes::settle(vm)?;
    if let Step::Script(n) = step {
        if run {
            crate::script::checkpoint(vm)?;
            let before = crate::reader::lines_before(vm, n, line);
            if entry(vm, id).is_some_and(|e| e.stopped) {
                crate::script::never_run(vm, n);
                return Ok(false);
            }
            crate::script::from_stream(vm, n, before, id)?;
        }
    }
    Ok(true)
}
/// Forgets a stream, as if its text ended here.
fn end(vm: &mut Vm, id: u32) -> Res<()> {
    let Some(at) = list(vm).iter().position(|e| e.id == id) else {
        return Ok(());
    };
    let e = list(vm).remove(at);
    page(vm).scripts.drop_stream(id);
    if let Some(mut p) = e.parser {
        p.end(&mut page(vm).dom);
    }
    crate::changes::settle(vm)
}
