//! Frames that took so long that a person notices, and the scripts that they
//! took so long for.
//!
//! A frame begins with the first task after the last one and ends when it is
//! drawn, or with that task if nothing changed. Only a screen that shows many
//! frames in a second asks for this; on others nothing here is ever measured.

use super::long::{is_ours, is_within};
use super::{entry_of, json, part, tell_of, Entry, PERFORMANCE_ENTRY};
use crate::conv;
use crate::frame::is_live;
use crate::idl::{illegal_this, new_object, op, ro, Interface, INTERFACE};
use crate::page::{page, Page, Part};
use crate::windows;
use kobo_js::atom::{sym, Atom};
use kobo_js::{Call, Marker, Obj, RealmId, Res, Value, Vm};
use std::any::Any;
use std::time::Duration;

pub const KIND: &str = "long-animation-frame";
/// From so many milliseconds on a frame is long, and a task holds others up.
const LONG: f64 = 50.0;
/// A script that took less is not worth a word.
const LEAST: f64 = 5.0;
/// So many scripts of a frame are told of, and so many frames are kept.
const SCRIPTS: usize = 100;
const KEPT: usize = 200;

/// What has called a script.
pub enum What {
    /// The page, by a function that it was given for this.
    Callback(&'static str, Value),
    /// An event with this name, which came to this object.
    Listener(Obj, Atom),
    /// The script is one of the page: its address, the lines of the page before
    /// it, and whether it is a module.
    Block(String, u32, bool),
}
impl What {
    fn trace(&self, m: &mut Marker) {
        match self {
            What::Callback(_, f) => m.value(*f),
            What::Listener(o, _) => m.object(*o),
            What::Block(..) => {}
        }
    }
}
/// A script that runs, and how long the page stood still in it for other
/// reasons than what it says.
struct Running {
    what: What,
    start: f64,
    laid: Duration,
    waited: Duration,
}
struct Script {
    kind: &'static str,
    by: String,
    /// The window it ran in, and the one it is from.
    at: RealmId,
    of: RealmId,
    start: f64,
    took: f64,
    laid: f64,
    waited: f64,
    place: Option<kobo_js::data::FunctionPlace>,
}
/// The frame that all windows of a page are drawn with. The times are those of
/// the clock they share.
#[derive(Default)]
pub struct Frames {
    is_on: bool,
    /// Whether some observer waits now. Listeners are only timed then, as there
    /// can be very many of them.
    is_watched: bool,
    start: Option<f64>,
    end: f64,
    /// By how much the tasks were too long, and how long the longest was.
    over: f64,
    longest: f64,
    render: f64,
    layout: f64,
    painted: Option<f64>,
    input: Option<f64>,
    of: Vec<RealmId>,
    scripts: Vec<Script>,
    running: Option<Running>,
}
impl Part for Frames {
    fn as_any(&self) -> &dyn Any {
        self
    }
    fn as_any_mut(&mut self) -> &mut dyn Any {
        self
    }
    fn trace(&self, m: &mut Marker) {
        if let Some(r) = &self.running {
            r.what.trace(m);
        }
    }
}
impl Frames {
    /// Nothing is kept of the frame so far.
    fn begin_again(&mut self) {
        *self = Frames {
            is_on: self.is_on,
            is_watched: self.is_watched,
            ..Frames::default()
        };
    }
}
fn running(p: &mut Page) -> Option<&mut Frames> {
    // Asked for with each script, so a page without this is not to get it.
    p.part_ref::<Frames>().filter(|f| f.is_on)?;
    Some(p.part::<Frames>())
}
/// How many frames a window was told of, and how many it was not as there was
/// no room.
#[derive(Default)]
pub struct Count {
    kept: usize,
    pub dropped: usize,
}

// ---- What is measured ----

/// A script is about to be called. Whether it is one to be told of: those that
/// run because of another one are part of that.
pub fn enters(vm: &mut Vm, what: impl FnOnce() -> What) -> bool {
    let p = page(vm);
    let now = match p.part_ref::<Frames>() {
        Some(f) if f.is_on && f.running.is_none() => p.time(),
        _ => return false,
    };
    let what = what();
    p.part::<Frames>().running = Some(Running {
        what,
        start: now,
        laid: Duration::ZERO,
        waited: Duration::ZERO,
    });
    true
}
/// The same for a listener, with the object it is on and the name of the event.
/// There can be so many of them that they are only timed for an observer.
pub fn hears(vm: &mut Vm, o: Obj, name: Atom) -> bool {
    let f = page(vm).part_ref::<Frames>();
    f.is_some_and(|f| f.is_watched) && enters(vm, || What::Listener(o, name))
}
/// The script is over, and all that it had put off until then. `is_first` is
/// what [`enters`] has said.
pub fn ends(vm: &mut Vm, is_first: bool) {
    if !is_first {
        return;
    }
    let p = page(vm);
    let now = p.time();
    let Some(f) = running(p) else { return };
    let Some(r) = f.running.take() else { return };
    let took = now - r.start;
    if took < LEAST || f.scripts.len() >= SCRIPTS {
        return;
    }
    let at = vm.realm();
    let mut before = 0;
    let (kind, by, function) = match r.what {
        What::Callback(name, f) => ("user-callback", name.to_string(), Some(f)),
        What::Listener(o, name) => {
            let by = format!("{}.on{}", name_of(vm, o), vm.heap.atoms.text(name));
            ("event-listener", by, None)
        }
        What::Block(url, line, is_module) => {
            let kind = match is_module {
                true => "module-script",
                false => "classic-script",
            };
            before = line;
            let url = match url.is_empty() {
                true => crate::handler::page_url(vm),
                false => url,
            };
            (kind, url, None)
        }
    };
    let place = match (kind, function) {
        ("classic-script" | "module-script", _) => Some(kobo_js::data::FunctionPlace {
            place: kobo_js::data::Place {
                name: by.clone(),
                line: before.saturating_add(1),
                column: 1,
            },
            at: 0,
            function: String::new(),
        }),
        (_, Some(f)) => vm.function_place(f),
        _ => None,
    };
    // Of a file that the page may not read nothing more is said.
    let place = place.filter(|w| !page(vm).scripts.muted.contains(&w.place.name));
    let of = function.and_then(|f| f.as_object());
    let of = of.and_then(|f| vm.function_realm(f).ok()).unwrap_or(at);
    let ms = |d: Duration| super::tenths(d.as_secs_f64() * 1e3);
    let script = Script {
        kind,
        by,
        at,
        of,
        start: r.start,
        took,
        laid: ms(r.laid),
        waited: ms(r.waited),
        place,
    };
    page(vm).part::<Frames>().scripts.push(script);
}
/// What a listener is on: an element with its id or address, or the kind of
/// object.
fn name_of(vm: &mut Vm, o: Obj) -> String {
    if windows::is_global(vm, o) {
        return "Window".into();
    }
    if let Some(n) = conv::as_node(vm, o.into()) {
        return match super::inputs::selector(vm, n) {
            s if s.is_empty() => "#document".into(),
            s => s,
        };
    }
    let proto = vm.proto_of(o).ok().flatten();
    let tag = proto.and_then(|p| vm.own_data(p, sym::TO_STRING_TAG));
    let tag = tag.filter(|t| t.is_string());
    let tag = tag.and_then(|t| vm.to_text(t).ok());
    tag.map_or_else(|| "Object".into(), |t| t.to_string())
}
/// Whether a script runs whose time is taken, so that it is worth to know how
/// long it waits.
pub fn is_timed(p: &Page) -> bool {
    p.part_ref::<Frames>().is_some_and(|f| f.running.is_some())
}
/// The script that runs has waited so long for the page to be laid out.
pub fn laid(p: &mut Page, took: Duration) {
    if let Some(r) = running(p).and_then(|f| f.running.as_mut()) {
        r.laid += took;
    }
}
/// It has stood still so long, for an answer or for a person.
pub fn waited(p: &mut Page, took: Duration) {
    if let Some(r) = running(p).and_then(|f| f.running.as_mut()) {
        r.waited += took;
    }
}
/// Somebody did something, at this time.
pub fn input(p: &mut Page, at: f64) {
    if let Some(f) = running(p) {
        f.input.get_or_insert(at);
    }
}
/// The frame is about to be made.
pub fn draws(p: &mut Page) {
    let now = p.time();
    if let Some(f) = running(p) {
        f.render = now;
    }
}
/// The scripts of the frame have run, and it is about to be laid out.
pub fn lays_out(p: &mut Page) {
    let now = p.time();
    if let Some(f) = running(p) {
        f.layout = now;
    }
}
/// The frame is there.
pub fn drew(p: &mut Page) {
    let now = p.time();
    if let Some(f) = running(p).filter(|f| f.render > 0.0) {
        f.painted = Some(now);
    }
}
/// A task of the page is over.
pub fn ran(vm: &mut Vm, took: Duration) {
    let p = page(vm);
    if running(p).is_none() {
        return;
    }
    let took = took.as_secs_f64() * 1e3;
    // A page that nobody sees has no frames.
    let is_hidden = crate::ui::is_hidden(p);
    let goes_on =
        p.tasks.wants_frame() || crate::layout::is_stale(p) || crate::css::motion::is_waiting(p);
    let f = p.part::<Frames>();
    let is_begun = f.start.is_some() || f.painted.is_some();
    if is_hidden || !is_begun && !goes_on && took < LONG {
        if is_hidden || f.input.is_some() || f.running.is_some() || !f.scripts.is_empty() {
            f.begin_again();
        }
        return;
    }
    let now = p.time();
    let of = p.ran_in;
    let f = p.part::<Frames>();
    f.running = None;
    let start = super::tenths((now - took).max(0.0));
    if f.start.is_some() && start - f.end > LONG && f.render == 0.0 {
        // Nothing was done for a while: the frame was not late for that.
        let (scripts, input) = (std::mem::take(&mut f.scripts), f.input);
        f.begin_again();
        f.input = input.filter(|&t| t >= start);
        f.scripts = scripts;
        f.scripts.retain(|s| s.start >= start);
    }
    f.start.get_or_insert(start);
    f.end = now;
    if !f.of.contains(&of) && f.of.len() < SCRIPTS {
        f.of.push(of);
    }
    if f.render == 0.0 {
        f.over += (took - LONG).max(0.0);
        f.longest = f.longest.max(took);
    }
    let is_over = match f.painted {
        Some(_) => true,
        // One that is made in several steps is not there yet.
        None => f.render == 0.0 && !goes_on,
    };
    if is_over {
        let done = std::mem::take(f);
        (f.is_on, f.is_watched) = (done.is_on, done.is_watched);
        tell(vm, done);
    }
}

// ---- What is told ----

fn tell(vm: &mut Vm, f: Frames) {
    let Some(start) = f.start else { return };
    let end = f.painted.unwrap_or(f.end);
    if end - start < LONG {
        return;
    }
    let mut over = f.over;
    if f.painted.is_some() {
        // Whoever waits for the longest task waits for the frame too.
        let whole = f.longest + end - f.render;
        over += (whole - LONG).max(0.0) - (f.longest - LONG).max(0.0);
    }
    let p = page(vm);
    let of = f.of.iter().copied().chain(f.scripts.iter().map(|s| s.at));
    let mut of: Vec<RealmId> = of.collect();
    of.sort_unstable();
    of.dedup();
    let mut told = crate::frame::windows(p);
    told.retain(|&r| {
        // What a frame draws is part of the page around it. Its other work is
        // its own affair.
        let is_part =
            |&w: &RealmId| w == r || f.painted.is_some() && is_within(p, w, r) && is_ours(p, w, r);
        of.iter().any(is_part)
    });
    for r in told {
        if is_live(page(vm), r) && vm.has_realm(r) {
            vm.in_realm(r, |vm| tell_here(vm, &f, start, end, over));
        }
    }
}
fn tell_here(vm: &mut Vm, f: &Frames, start: f64, end: f64, over: f64) {
    let me = vm.realm();
    let p = page(vm);
    if end <= p.part::<super::Timeline>().zero {
        return;
    }
    let own = |p: &Page, at: f64| if at > 0.0 { super::own(p, at) } else { 0.0 };
    let (from, to) = (super::own(p, start), super::own(p, end));
    let times = [
        own(p, f.render),
        own(p, f.layout),
        super::tenths(over),
        own(p, f.input.unwrap_or(0.0)),
        own(p, f.painted.unwrap_or(0.0)),
    ];
    let mut scripts = Vec::new();
    for s in &f.scripts {
        if !is_ours(page(vm), me, s.of) {
            continue;
        }
        let o = script_of(vm, me, s);
        scripts.push(o.into());
    }
    let scripts = conv::frozen(vm, scripts).unwrap_or(Value::NULL);
    vm.root(scripts);
    let mut e = Entry::plain(KIND, KIND.into(), from, to - from);
    e.more = times.into_iter().map(Value::num).collect();
    // Nobody says when a frame has reached the eye.
    e.more.extend([Value::NULL, scripts]);
    let o = new_object(vm, &PERFORMANCE_LONG_ANIMATION_FRAME_TIMING, e);
    vm.root(o.into());
    let t = part(vm);
    if t.frames.kept < KEPT {
        t.frames.kept += 1;
        t.entries.push(o);
    } else {
        t.frames.dropped += 1;
    }
    _ = tell_of(vm, o);
}
fn script_of(vm: &mut Vm, me: RealmId, s: &Script) -> Obj {
    let p = page(vm);
    let start = super::own(p, s.start);
    let whose = match s.of {
        of if of == me => "self",
        of if is_within(p, of, me) => "descendant",
        of if is_within(p, me, of) => "ancestor",
        _ => "same-page",
    };
    let window = windows::seen_from(vm, s.of, me);
    // A page is told of hundreds of these and keeps them, which is no reason
    // for the pages of its frames to stay when those are gone.
    let window = vm.hold_weakly(window).map_or(Value::NULL, Value::from);
    vm.root(window);
    let place = s.place.as_ref();
    let mut more = Vec::new();
    for text in [
        s.kind,
        &s.by,
        place.map_or("", |w| &w.place.name),
        place.map_or("", |w| &w.function),
        whose,
    ] {
        let text = conv::from_utf8(text.as_bytes());
        let v = conv::value(vm, &text);
        vm.root(v);
        more.push(v);
    }
    let number = |n: Option<u32>| Value::num(n.map_or(-1.0, f64::from));
    more.extend([
        Value::num(start),
        number(place.map(|w| w.at)),
        number(place.map(|w| w.place.line)),
        number(place.map(|w| w.place.column)),
        Value::num(s.waited),
        Value::num(s.laid),
        window,
    ]);
    let mut e = Entry::plain(SCRIPT, SCRIPT.into(), start, super::tenths(s.took));
    e.more = more;
    let o = new_object(vm, &PERFORMANCE_SCRIPT_TIMING, e);
    vm.root(o.into());
    o
}
const SCRIPT: &str = "script";
const WINDOW: u32 = 11;

fn of_frame(vm: &mut Vm, c: &Call) -> Res<Value> {
    more(vm, c, KIND)
}
fn of_script(vm: &mut Vm, c: &Call) -> Res<Value> {
    let v = more(vm, c, SCRIPT)?;
    if c.data != WINDOW {
        return Ok(v);
    }
    let Some(v) = v.as_object().and_then(|o| vm.held_weakly(o)) else {
        return Ok(Value::NULL);
    };
    let r = windows::realm_behind(vm, v);
    let is_there = r.is_none_or(|r| is_live(page(vm), r));
    Ok(if is_there { v } else { Value::NULL })
}
fn more(vm: &mut Vm, c: &Call, kind: &str) -> Res<Value> {
    let e = entry_of(vm, c.this)?;
    if e.kind != kind {
        return illegal_this(vm);
    }
    Ok(e.more.get(c.data as usize).copied().unwrap_or(Value::NULL))
}
/// What such an entry says as plain data: all but the window.
fn plain(vm: &mut Vm, c: &Call, i: &'static Interface) -> Res<Value> {
    entry_of(vm, c.this)?;
    let mut names = vec!["name", "entryType", "startTime", "duration", "navigationId"];
    let own = i.attrs.iter().filter(|a| a.name != "window");
    names.extend(own.map(|a| a.name).filter(|&n| n != "scripts"));
    let out = json(vm, c.this, &names)?;
    let Some(o) = out
        .as_object()
        .filter(|_| i.attrs.iter().any(|a| a.name == "scripts"))
    else {
        return Ok(out);
    };
    vm.root(out);
    let mut scripts = Vec::new();
    let list = entry_of(vm, c.this)?.more.last().copied();
    let list = list.unwrap_or(Value::NULL);
    let to_json = vm.intern("toJSON");
    for v in conv::sequence(vm, list)? {
        let f = vm.get_v(v, to_json)?;
        let v = vm.call(f, v, &[])?;
        scripts.push(vm.root(v));
    }
    let list = vm.new_array(scripts);
    let key = vm.intern("scripts");
    vm.create_data(o, key, list.into())?;
    Ok(out)
}
pub static PERFORMANCE_LONG_ANIMATION_FRAME_TIMING: Interface = Interface {
    name: "PerformanceLongAnimationFrameTiming",
    parent: Some(&PERFORMANCE_ENTRY),
    attrs: &[
        ro("renderStart", of_frame).with(0),
        ro("styleAndLayoutStart", of_frame).with(1),
        ro("blockingDuration", of_frame).with(2),
        ro("firstUIEventTimestamp", of_frame).with(3),
        ro("paintTime", of_frame).with(4),
        ro("presentationTime", of_frame).with(5),
        ro("scripts", of_frame).with(6),
    ],
    methods: &[op("toJSON", 0, |vm, c| {
        plain(vm, c, &PERFORMANCE_LONG_ANIMATION_FRAME_TIMING)
    })],
    ..INTERFACE
};
pub static PERFORMANCE_SCRIPT_TIMING: Interface = Interface {
    name: "PerformanceScriptTiming",
    parent: Some(&PERFORMANCE_ENTRY),
    attrs: &[
        ro("invokerType", of_script).with(0),
        ro("invoker", of_script).with(1),
        ro("executionStart", of_script).with(5),
        ro("sourceURL", of_script).with(2),
        ro("sourceFunctionName", of_script).with(3),
        ro("sourceCharPosition", of_script).with(6),
        ro("sourceLine", of_script).with(7),
        ro("sourceColumn", of_script).with(8),
        ro("pauseDuration", of_script).with(9),
        ro("forcedStyleAndLayoutDuration", of_script).with(10),
        ro("window", of_script).with(WINDOW),
        ro("windowAttribution", of_script).with(4),
    ],
    methods: &[op("toJSON", 0, |vm, c| {
        plain(vm, c, &PERFORMANCE_SCRIPT_TIMING)
    })],
    ..INTERFACE
};
/// Whether some window waits for such frames may have changed.
pub fn asked(vm: &mut Vm) {
    let p = page(vm);
    if running(p).is_none() {
        return;
    }
    let mut is_watched = false;
    for r in crate::frame::windows(p) {
        if !vm.has_realm(r) {
            continue;
        }
        is_watched |= vm.in_realm(r, |vm| {
            let all = part(vm).observers.clone();
            all.into_iter().any(|o| {
                let o = super::observer(vm, o.into());
                o.is_ok_and(|o| o.kinds.iter().any(|k| k == KIND))
            })
        });
    }
    page(vm).part::<Frames>().is_watched = is_watched;
}
pub fn install(vm: &mut Vm) {
    crate::idl::install(vm, &PERFORMANCE_LONG_ANIMATION_FRAME_TIMING);
    crate::idl::install(vm, &PERFORMANCE_SCRIPT_TIMING);
    page(vm).part::<Frames>().is_on = true;
}

#[cfg(test)]
mod tests {
    use crate::live::{Frames, LivePage, Options};
    use crate::page::page;
    use std::time::Duration;

    fn told(frame: u64, script: &str) -> String {
        let options = Options {
            frame: Duration::from_millis(frame),
            ..Options::default()
        };
        let net = Box::new(crate::net::Offline::new());
        let mut p = LivePage::new("https://a.test/", options, net);
        p.read(&format!(
            "<!DOCTYPE html><p>x</p><script>const log = [];
             const busy = ms => {{ const t = performance.now(); while (performance.now() < t + ms); }};
             const hear = f => new PerformanceObserver(l => l.getEntries().forEach(f))
                 .observe({{ type: 'long-animation-frame' }});
             {script}</script>"
        ));
        p.end();
        p.run(Duration::from_millis(400));
        p.eval("log.join(' ')").expect("the page answers")
    }

    #[test]
    fn a_frame_that_took_long_is_told_of_with_its_scripts() {
        // The clock of a page counts in tenths, so that 70 of them may have
        // been a tenth less.
        let script = "hear(e => {
                const s = e.scripts.find(s => s.sourceFunctionName == 'slow');
                if (!s) return;
                const plain = JSON.parse(JSON.stringify(e));
                log.push(e.duration >= 69, e.blockingDuration >= 19, s.invoker, s.invokerType,
                    s.duration >= 70, s.window === window, s.windowAttribution, s.sourceURL,
                    s.pauseDuration, plain.scripts.length == e.scripts.length,
                    'window' in plain.scripts[0]) });
             setTimeout(() => setTimeout(function slow() { busy(70) }), 100)";
        assert_eq!(
            told(16, script),
            "true true TimerHandler:setTimeout user-callback true true self https://a.test/ 0 \
             true false"
        );
    }
    #[test]
    fn a_frame_may_go_though_the_page_was_told_of_a_script_in_it() {
        let options = Options {
            frame: Duration::from_millis(16),
            frames: Frames::All,
            ..Options::default()
        };
        let net = Box::new(crate::net::Offline::new());
        let mut p = LivePage::new("https://a.test/", options, net);
        p.read("<!DOCTYPE html><div id=box></div>");
        p.end();
        let script = "box.innerHTML = '<iframe></iframe>'; {
            const w = box.firstChild.contentWindow;
            w.setTimeout(w.Function('const t = Date.now(); while (Date.now() < t + 70);'));
        }
        all = () => performance.getEntriesByType('long-animation-frame').flatMap(e => e.scripts);
        new PerformanceObserver(l => told = l.getEntries().flatMap(e => e.scripts))
            .observe({ type: 'long-animation-frame', buffered: true });
        told = []; 0";
        p.eval(script).expect("it has a frame");
        p.run(Duration::from_millis(300));
        let is_told = "String(told.some(s => s.window === box.firstChild.contentWindow))";
        assert_eq!(p.eval(is_told).expect("it answers"), "true");
        p.eval("box.innerHTML = ''").expect("it has gone");
        p.run(Duration::from_millis(50));
        p.vm.collect_garbage();
        p.vm.collect_garbage();
        let left = page(&mut p.vm).windows.iter().flatten().count();
        assert!(left <= 1, "{left} windows are left");
        let gone = "String(told.length > 0 && told.every(s => s.window === null))";
        assert_eq!(p.eval(gone).expect("it answers"), "true");
    }
    #[test]
    fn what_runs_before_the_page_is_drawn_belongs_to_the_same_frame() {
        let script = "hear(e => {
                const all = e.scripts.map(s => s.invoker);
                if (all.includes('FrameRequestCallback')) log.push(all.join('+'),
                    e.renderStart >= e.startTime + 30, e.styleAndLayoutStart >= e.renderStart + 30,
                    e.paintTime >= e.styleAndLayoutStart) });
             setTimeout(() => { busy(30); requestAnimationFrame(() => busy(30)) }, 100)";
        assert_eq!(
            told(16, script),
            "TimerHandler:setTimeout+FrameRequestCallback true true true"
        );
    }
    #[test]
    fn a_screen_with_few_frames_is_not_asked_how_long_they_take() {
        let script = "log.push(typeof PerformanceLongAnimationFrameTiming,
             PerformanceObserver.supportedEntryTypes.includes('long-animation-frame'))";
        assert_eq!(told(125, script), "undefined false");
    }
}
