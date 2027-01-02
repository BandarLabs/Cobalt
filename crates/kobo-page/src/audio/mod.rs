//! Sound that a page makes itself, as the Web Audio standard says.
//!
//! What makes the sound knows nothing of scripts: [`graph`] and what it uses.
//! The rest is what a script sees of it. A script's objects hold the numbers of
//! a context and of a node in it, and all contexts are here, in one [`Part`].
//!
//! There is no thread for it. A program around the page asks for sound when it
//! needs some, see [`crate::live::LivePage::pull_sound`], and it is made then.
//! A page that plays nothing is never asked, and its contexts cost nothing: the
//! time of one that runs without a sound is worked out when somebody looks.

mod analyse;
mod block;
mod buffer;
mod compress;
mod context;
mod convolve;
mod decode;
mod delay;
pub(crate) mod events;
mod feed;
mod fft;
mod filter;
mod graph;
mod head;
mod knob;
mod node;
mod offline;
mod pan;
mod param;
mod play;
mod resample;
mod shape;
mod source;
mod stream;
mod wav;
mod wave;
mod worklet;

#[cfg(test)]
mod sound_tests;
#[cfg(test)]
mod tests;

pub(crate) use decode::set_decoder;
pub use decode::{Decoded, Decoder};
pub use play::Means;
pub(crate) use play::{plays, pull, set_means, touched, wakes};
pub(crate) use worklet::{is_here, is_live, module_ready, owner_doc, owner_of};

use crate::error::dom_error;
use crate::page::{page, Page, Part};
use graph::Graph;
use kobo_dom::NodeId;
use kobo_js::{Marker, Obj, RealmId, Res, Throw, Value, Vm};
use std::any::Any;
use std::collections::{HashMap, HashSet};
use std::rc::Rc;

/// So many contexts a page may have, and so many nodes in all of them.
const MOST_CONTEXTS: usize = 256;
const MOST_NODES: usize = 20_000;
/// So many bytes all sound may take that is not in buffers of scripts.
const MOST_BYTES: usize = 48 << 20;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum State {
    Suspended,
    Running,
    Closed,
}
/// One context, whatever its kind.
pub(crate) struct Ctx {
    /// Its object, which may go before this does.
    object: Obj,
    realm: RealmId,
    /// Taken out while a block is made.
    graph: Option<Box<Graph>>,
    state: State,
    /// It has been told to close, or its window is gone.
    ended: bool,
    /// The frame that comes next. The graph has the same, when it is here.
    frame: u64,
    rate: f64,
    block: usize,
    /// The objects of nodes. They go when no script has them, unless
    /// something may still happen to them.
    objects: HashMap<u32, Obj>,
    /// Some of them have gone, so that their nodes may go as well.
    untidy: bool,
    /// What is only so for one that is heard, or for one that is not.
    live: play::Live,
    offline: Option<Box<offline::Offline>>,
    scope: Option<Box<worklet::Scope>>,
}
#[derive(Default)]
pub(crate) struct Audio {
    all: HashMap<u32, Ctx>,
    count: u32,
    means: Option<Means>,
    decoder: Option<Box<dyn Decoder>>,
    /// The shapes that oscillators have, once one was asked for.
    shapes: [Option<Rc<wave::Wave>>; 3],
    /// The elements that have a node.
    elements: HashSet<NodeId>,
    /// The bytes of samples that were copied for nodes, at most so many of
    /// which are still there.
    copied: usize,
    /// Windows of contexts that are gone.
    left: Vec<RealmId>,
}
impl Part for Audio {
    fn as_any(&self) -> &dyn Any {
        self
    }
    fn as_any_mut(&mut self) -> &mut dyn Any {
        self
    }
    fn trace(&self, m: &mut Marker) {
        for c in self.all.values() {
            c.trace(m);
        }
    }
    fn weigh(&self) -> usize {
        self.all.values().map(Ctx::weigh).sum()
    }
    fn freed(&mut self, gone: &dyn Fn(NodeId) -> bool) {
        self.elements.retain(|n| !gone(*n));
    }
    fn swept(&mut self, m: &Marker) {
        for c in self.all.values_mut() {
            let Some(graph) = c.graph.as_deref_mut() else {
                continue;
            };
            c.objects.retain(|&id, o| {
                let there = m.has_object(*o);
                if !there {
                    if let Some(n) = graph.node_mut(id) {
                        n.held = false;
                    }
                }
                c.untidy |= !there;
                there
            });
        }
        let left = &mut self.left;
        self.all.retain(|_, c| {
            let there = m.has_object(c.object) || c.graph.is_none();
            if !there {
                left.extend(c.scope.as_ref().map(|s| s.realm));
            }
            there
        });
    }
}
impl Ctx {
    fn trace(&self, m: &mut Marker) {
        self.live.trace(m);
        if let Some(o) = &self.offline {
            o.trace(m);
        }
        if let Some(s) = &self.scope {
            s.trace(m);
        }
        let works = match &self.offline {
            Some(o) => o.is_busy(),
            None => self.state == State::Running || (!self.ended && !self.live.by_script),
        };
        if works && self.offline.is_some() {
            m.object(self.object);
        }
        for (id, o) in &self.objects {
            // While a block is made nothing is known of them.
            let may_act = match &self.graph {
                Some(g) => works && g.node(*id).is_some_and(|n| n.may_act()),
                None => true,
            };
            if may_act {
                m.object(*o);
            }
        }
    }
    fn weigh(&self) -> usize {
        let graph = self.graph.as_ref().map_or(0, |g| g.weigh());
        graph + self.offline.as_ref().map_or(0, |o| o.weigh())
    }
    /// The time that a script sees, in seconds.
    fn time(&self, now: f64) -> f64 {
        self.now(now) as f64 / self.rate
    }
    /// The frame that would be made next. Nothing is made while there is
    /// nothing to be heard, but time goes on.
    fn now(&self, now: f64) -> u64 {
        match self.live.idle {
            Some(since) if self.state == State::Running => {
                let blocks = (now - since).max(0.0) / 1000.0 * self.rate / self.block as f64;
                self.frame + blocks as u64 * self.block as u64
            }
            _ => self.frame,
        }
    }
}

fn audio(vm: &mut Vm) -> &mut Audio {
    page(vm).part::<Audio>()
}
/// A context that is known to be there, as its object is.
fn ctx(vm: &mut Vm, id: u32) -> Res<&mut Ctx> {
    // Its object keeps it. Whoever has only its number may be late.
    if !audio(vm).all.contains_key(&id) {
        return Err(dom_error(vm, "InvalidStateError", "The context is gone."));
    }
    Ok(audio(vm).all.get_mut(&id).expect("looked for just now"))
}
/// The graph of a context, for something that changes it.
fn graph_of(vm: &mut Vm, id: u32) -> Res<&mut Graph> {
    if ctx(vm, id)?.graph.is_none() {
        let why = "The context is busy making sound.";
        return Err(dom_error(vm, "InvalidStateError", why));
    }
    let c = ctx(vm, id)?;
    c.live.changed = true;
    Ok(c.graph.as_deref_mut().expect("looked for just now"))
}
/// The frame that a context is at, for a script.
fn frame_of(vm: &mut Vm, id: u32) -> Res<u64> {
    let now = crate::page::moment(vm);
    Ok(ctx(vm, id)?.now(now))
}
/// How many bytes sound may still take.
fn room(p: &mut Page) -> usize {
    let a = p.part::<Audio>();
    MOST_BYTES.saturating_sub(a.weigh())
}
/// Asks for memory for samples that a node is to have for itself. The script's
/// heap knows nothing of them, but they may not take more than it.
fn copies(vm: &mut Vm, bytes: usize) -> Res<()> {
    vm.reserve(bytes)?;
    let most = vm.heap_bytes().saturating_add(vm.heap_left());
    let held = |vm: &mut Vm| {
        let all = audio(vm).all.values().filter_map(|c| c.graph.as_ref());
        all.map(|g| g.weigh_sounds()).sum::<usize>()
    };
    // They are counted anew only when there may be too many, as each time
    // would take longer the more there are.
    if audio(vm).copied.saturating_add(bytes) > most / 2 {
        let mut there = held(vm);
        if there.saturating_add(bytes) > most / 2 {
            vm.collect_garbage();
            tidy(vm);
            there = held(vm);
        }
        if there.saturating_add(bytes) > most {
            return Err(vm.range_error("There is no memory for more sound."));
        }
        audio(vm).copied = there.min(most / 4);
    }
    audio(vm).copied += bytes;
    Ok(())
}
/// Whether a window has something that may play.
pub(crate) fn has(p: &Page, r: RealmId) -> bool {
    let is_own = |c: &Ctx| c.realm == r && !c.ended;
    p.part_ref::<Audio>()
        .is_some_and(|a| a.all.values().any(is_own))
}
/// A window is shown no more, and what it plays ends.
pub(crate) fn window_gone(p: &mut Page, r: RealmId) {
    if p.part_ref::<Audio>().is_none() {
        return;
    }
    let mut left = Vec::new();
    for c in p.part::<Audio>().all.values_mut() {
        if c.realm == r {
            c.ended = true;
            c.state = State::Closed;
            c.live.let_go();
            left.extend(c.scope.take().map(|s| s.realm));
        }
    }
    for r in left {
        worklet::leave(p, r);
    }
}
/// Clears up after contexts that are gone, and lets go of nodes nobody has.
fn tidy(vm: &mut Vm) {
    for r in std::mem::take(&mut audio(vm).left) {
        worklet::leave(page(vm), r);
    }
    for c in audio(vm).all.values_mut().filter(|c| c.untidy) {
        if let Some(g) = &mut c.graph {
            g.tidy();
            if let Some(s) = &mut c.scope {
                s.tidy(g);
            }
            c.untidy = false;
        }
    }
}

/// What a method answers that gives a promise: the one it has made, or one of
/// what went wrong. Another promise for the first would ask what it is given
/// for its `then` once more.
fn promised(vm: &mut Vm, r: Res<Value>) -> Res<Value> {
    match r {
        Ok(p) => Ok(p),
        r => crate::streams::as_promise(vm, r).map(Value::from),
    }
}
fn not_supported(vm: &mut Vm, why: &str) -> Throw {
    dom_error(vm, "NotSupportedError", why)
}
fn bad_state(vm: &mut Vm, why: &str) -> Throw {
    dom_error(vm, "InvalidStateError", why)
}
/// Which of these words a value is.
fn word(vm: &mut Vm, v: Value, words: &[&str]) -> Res<Option<usize>> {
    let t = crate::conv::text(vm, v)?;
    let t = t.to_str();
    Ok(words.iter().position(|w| *w == t))
}
/// The same for a member of a dictionary, which has to be one of them.
fn word_member(vm: &mut Vm, dict: Value, name: &str, words: &[&str]) -> Res<Option<usize>> {
    let Some(v) = crate::conv::member(vm, dict, name)? else {
        return Ok(None);
    };
    match word(vm, v, words)? {
        Some(i) => Ok(Some(i)),
        None => Err(vm.type_error(&format!("There is no such value for '{name}'."))),
    }
}

/// Puts the interfaces into a window.
pub(crate) fn install(vm: &mut Vm) {
    let is_secure = crate::window::is_secure(vm);
    context::install(vm);
    for i in buffer::ALL
        .iter()
        .chain(knob::ALL)
        .chain(node::ALL)
        .chain(stream::ALL)
    {
        crate::idl::install(vm, i);
    }
    for i in events::ALL {
        crate::idl::install(vm, i);
    }
    if is_secure {
        worklet::install(vm);
    }
}
