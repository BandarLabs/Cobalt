//! `AudioWorklet`: a page's own scripts that make sound, block by block.
//!
//! They run in a scope of their own, one for each context, on the page's thread
//! and in the page's line of tasks. Their modules are scripts to the page's
//! rules, and what goes in and out of the scope is a copy.

use super::block::Block;
use super::graph::{self, At, Graph, Host, Input, Kind, Node, Turner};
use super::node::{self, knob_of, New, Tag};
use super::param::{Param, Spec};
use super::{audio, bad_state, buffer, ctx, dom_error, not_supported, promised, word_member};
use crate::cloning::{self, Message, Packed};
use crate::conv;
use crate::error::exception;
use crate::event::{self, Target, CANCELABLE, ERROR_EVENT};
use crate::handler::on;
use crate::idl::{
    construct, illegal_this, members, need, new_object, op, ro, Interface, INTERFACE,
};
use crate::messaging;
use crate::modules::{self, Asker, For, Found, How, Known};
use crate::page::{page, Page, Part};
use crate::streams::host_data;
use crate::task;
use kobo_dom::NodeId;
use kobo_js::builtins::collections as sets;
use kobo_js::data::{ElemKind, IterKind};
use kobo_js::{Call, Marker, Obj, RealmId, Res, Value, Vm};
use std::any::Any;
use std::collections::{HashMap, VecDeque};

/// So many scopes a page may have. Each is as large as a small window.
const MOST: usize = 32;

/// What a context has when it runs scripts.
pub(super) struct Scope {
    pub realm: RealmId,
    global: Obj,
    /// The kinds of processors, by the names they were registered under.
    kinds: HashMap<String, Registered>,
    /// The processors, by the number of their node.
    made: HashMap<u32, Processor>,
    /// Those that are to be made, in this order.
    wanted: VecDeque<Wanted>,
    /// The port that the next processor gets.
    pending: Option<Obj>,
    /// Who waits for which module.
    jobs: HashMap<u32, Obj>,
    count: u32,
    port: Obj,
}
struct Registered {
    make: Obj,
    names: Vec<String>,
    specs: Vec<Spec>,
}
struct Wanted {
    node: u32,
    name: String,
    ins: usize,
    outs: usize,
    counts: Option<Vec<usize>>,
    values: Option<Vec<(String, f64)>>,
    options: Option<Message>,
    port: Packed,
}
struct Processor {
    object: Obj,
    names: Vec<String>,
    /// The arrays of the last block, for the next one that is like it.
    last: Option<Arrays>,
}
struct Arrays {
    /// How many channels each input and output has, and how many values each
    /// parameter.
    shape: Vec<usize>,
    /// What the script is called with.
    args: [Obj; 3],
    ins: Vec<Obj>,
    outs: Vec<Obj>,
    params: Vec<Obj>,
}
impl Scope {
    pub fn trace(&self, m: &mut Marker) {
        m.object(self.global);
        m.object(self.port);
        for o in self.jobs.values().chain(&self.pending) {
            m.object(*o);
        }
        self.kinds.values().for_each(|k| m.object(k.make));
        for p in self.made.values() {
            m.object(p.object);
            if let Some(a) = &p.last {
                let all = a.args.iter().chain(&a.ins).chain(&a.outs);
                all.chain(&a.params).for_each(|o| m.object(*o));
            }
        }
    }
    /// Lets go of processors whose nodes are gone.
    pub fn tidy(&mut self, g: &Graph) {
        let is_there = |id: &u32| {
            let n = g.node(*id);
            n.is_some_and(|n| matches!(n.kind, Kind::Worklet(_)))
        };
        self.made.retain(|id, _| is_there(id));
    }
}
/// Whether the running realm is such a scope, which has few of the page's
/// interfaces.
pub(crate) fn is_here(vm: &mut Vm) -> bool {
    page(vm).part_ref::<Own>().is_some()
}
/// Which context the running scope is of.
#[derive(Default)]
struct Own(u32);
impl Part for Own {
    fn per_window() -> bool {
        true
    }
    fn as_any(&self) -> &dyn Any {
        self
    }
    fn as_any_mut(&mut self) -> &mut dyn Any {
        self
    }
}
fn own(vm: &mut Vm) -> u32 {
    page(vm).part::<Own>().0
}
fn scope(vm: &mut Vm, id: u32) -> Res<&mut Scope> {
    if ctx(vm, id)?.scope.is_none() {
        return Err(bad_state(vm, "The context has no scope."));
    }
    let s = ctx(vm, id)?.scope.as_mut();
    Ok(s.expect("looked for just now"))
}
/// Whether a realm is a scope whose tasks may run.
pub(crate) fn is_live(p: &Page, r: RealmId) -> bool {
    let Some(a) = p.part_ref::<super::Audio>() else {
        return false;
    };
    let mut all = a.all.values().filter_map(|c| c.scope.as_ref());
    all.any(|s| s.realm == r)
}
/// The window that a scope works for.
pub(crate) fn owner_of(p: &Page, r: RealmId) -> Option<RealmId> {
    let all = p.part_ref::<super::Audio>()?.all.values();
    let is_it = |c: &&super::Ctx| c.scope.as_ref().is_some_and(|s| s.realm == r);
    all.into_iter().find(is_it).map(|c| c.realm)
}
/// The document of that window, by the one that the scope has for its rules.
pub(crate) fn owner_doc(p: &Page, doc: NodeId) -> Option<NodeId> {
    p.part_ref::<super::Audio>()?;
    p.doc_of(owner_of(p, p.realm_of_doc(doc))?)
}
/// Nothing more happens in a scope.
pub(super) fn leave(p: &mut Page, r: RealmId) {
    p.tasks.forget(r);
    p.wire.borrow_mut().cancel_all(r);
    messaging::forget(p, r);
}

// ---- What the page sees ----

struct Worklet {
    ctx: u32,
    context: Obj,
    port: Obj,
    /// The other end of it, until there is a scope that can have it.
    other: Option<Packed>,
}
host_data!(Worklet, |w, m| {
    m.object(w.context);
    m.object(w.port);
});
static WORKLET: Interface = Interface {
    name: "Worklet",
    methods: &[op("addModule", 1, |vm, c| {
        let r = add_module(vm, c);
        promised(vm, r)
    })],
    ..INTERFACE
};
static AUDIO_WORKLET: Interface = Interface {
    name: "AudioWorklet",
    parent: Some(&WORKLET),
    attrs: &[ro("port", |vm, c| match vm.host_data::<Worklet>(c.this) {
        Some(w) => Ok(w.port.into()),
        None => illegal_this(vm),
    })],
    ..INTERFACE
};
pub(super) fn object(vm: &mut Vm, id: u32, context: Obj) -> Obj {
    let [port, other] = messaging::new_pair(vm);
    let other = messaging::pack(vm, other).ok();
    let w = Worklet {
        ctx: id,
        context,
        port,
        other,
    };
    new_object(vm, &AUDIO_WORKLET, w)
}
pub(super) fn install(vm: &mut Vm) {
    for i in [&WORKLET, &AUDIO_WORKLET, &PARAMS, &NODE] {
        crate::idl::install(vm, i);
    }
}
fn add_module(vm: &mut Vm, c: &Call) -> Res<Value> {
    let Some(w) = vm.host_data::<Worklet>(c.this) else {
        return illegal_this(vm);
    };
    let id = w.ctx;
    need(vm, c, 1)?;
    let (url, options) = (c.arg(vm, 0), c.arg(vm, 1));
    let url = conv::usv(vm, url)?;
    let words = ["omit", "same-origin", "include"];
    let known = match word_member(vm, options, "credentials", &words)? {
        Some(0) => Known::None,
        Some(2) => Known::All,
        _ => Known::Own,
    };
    let Some(url) = crate::url_class::found(vm, &url) else {
        let why = "The address of the module cannot be read.";
        return Err(dom_error(vm, "SyntaxError", why));
    };
    let r = ctx(vm, id)?.realm;
    if !crate::frame::is_live(page(vm), r) {
        return Err(bad_state(vm, "The window is shown no more."));
    }
    let r = open(vm, id, c.this)?;
    let p = vm.new_promise();
    vm.root(p.into());
    let s = scope(vm, id)?;
    s.count += 1;
    let job = s.count;
    s.jobs.insert(job, p);
    vm.in_realm(r, |vm| {
        let kind = modules::Type::JavaScript;
        let how = How {
            known,
            ..How::default()
        };
        let by = Asker {
            how,
            ..Asker::default()
        };
        modules::fetch(vm, (&url, kind), "", &by, For::Worklet(job));
    });
    Ok(p.into())
}
/// A module has all it needs, or never will.
pub(crate) fn module_ready(vm: &mut Vm, job: u32, found: Found) {
    let id = own(vm);
    let Some(p) = scope(vm, id).ok().and_then(|s| s.jobs.remove(&job)) else {
        return;
    };
    vm.root(p.into());
    let (how, v) = match found {
        Some(Ok(m)) => {
            // Whoever has called this has more to do afterwards.
            let done = crate::rest::closed(vm, |vm| crate::script::run_module(vm, Ok(m)));
            if done.is_err() {
                return;
            }
            (0, Value::UNDEFINED)
        }
        Some(Err(e)) => (1, e),
        None => (2, Value::UNDEFINED),
    };
    let state = vm.new_array(vec![p.into(), Value::int(how), v]);
    let Ok(r) = ctx(vm, id).map(|c| c.realm) else {
        return;
    };
    task::queue_in(vm, r, settle, state.into());
}
fn settle(vm: &mut Vm, state: Value) -> Res<()> {
    let all = vm.collect(state)?;
    let &[p, how, v] = &all[..] else {
        return Ok(());
    };
    let Some(p) = p.as_object() else {
        return Ok(());
    };
    match how.as_num() {
        Some(0.0) => vm.resolve_promise(p, Value::UNDEFINED),
        Some(1.0) => {
            // It is one of the scope, and is to be one of this window.
            let text = vm.describe(v);
            let v = match text.split_once(": ") {
                Some(("SyntaxError", why)) => vm.syntax_error(why).value(),
                Some(("TypeError", why)) => vm.type_error(why).value(),
                _ => v,
            };
            vm.reject_promise(p, v);
        }
        _ => {
            let e = exception(vm, "AbortError", "The module could not be loaded.");
            vm.reject_promise(p, e);
        }
    }
    Ok(())
}
/// Makes the scope of a context, unless it is there.
fn open(vm: &mut Vm, id: u32, worklet: Value) -> Res<RealmId> {
    if let Some(s) = &ctx(vm, id)?.scope {
        return Ok(s.realm);
    }
    let count = |vm: &mut Vm| {
        let all = audio(vm).all.values();
        all.filter(|c| c.scope.is_some()).count()
    };
    if count(vm) >= MOST {
        vm.collect_garbage();
        super::tidy(vm);
        if count(vm) >= MOST {
            return Err(not_supported(vm, "There are too many worklets."));
        }
    }
    let owner = ctx(vm, id)?.realm;
    let (url, origin) = vm.in_realm(owner, |vm| {
        (crate::handler::page_url(vm), page(vm).origin.clone())
    });
    let data = crate::document::blank_html(&url);
    let doc = page(vm).dom.make_document(data);
    if let Some(from) = page(vm).doc_of(owner) {
        crate::csp::inherit(page(vm), doc, from);
    }
    let is_apart = crate::isolation::of_worker(vm, doc, Some(owner));
    let other = vm.host_data_mut::<Worklet>(worklet);
    let other = other.and_then(|w| w.other.take());
    let (r, (global, port)) = vm.new_realm(|vm| {
        let (global, r) = (vm.global, vm.realm());
        let p = page(vm);
        (p.global, p.origin, p.scripting) = (global, origin, true);
        p.document = Some(doc);
        if let Some(d) = p.dom.document_mut(doc) {
            d.realm = r;
        }
        p.part::<Own>().0 = id;
        crate::isolation::set(p, is_apart);
        install_scope(vm);
        let port = other.and_then(|o| messaging::unpack(vm, &o).ok());
        (global, port)
    });
    let port = match port {
        Some(p) => p,
        None => vm.in_realm(r, messaging::new_pair)[0],
    };
    ctx(vm, id)?.scope = Some(Box::new(Scope {
        realm: r,
        global,
        kinds: HashMap::new(),
        made: HashMap::new(),
        wanted: VecDeque::new(),
        pending: None,
        jobs: HashMap::new(),
        count: 0,
        port,
    }));
    Ok(r)
}

// ---- The scope ----

static SCOPE: Interface = Interface {
    name: "WorkletGlobalScope",
    ..INTERFACE
};
static AUDIO_SCOPE: Interface = Interface {
    name: "AudioWorkletGlobalScope",
    parent: Some(&SCOPE),
    ..INTERFACE
};
fn install_scope(vm: &mut Vm) {
    let g = vm.global;
    let proto = crate::idl::install(vm, &AUDIO_SCOPE);
    let _ = vm.set_proto(g, Some(proto));
    crate::event::install(vm);
    crate::abort::install(vm);
    crate::idl::install(vm, &crate::error::DOM_EXCEPTION);
    crate::idl::install(vm, &crate::error::QUOTA_EXCEEDED);
    crate::url_class::install(vm);
    crate::encoding::install(vm);
    crate::messaging::install_channels(vm);
    crate::console::install(vm);
    crate::streams::install(vm);
    crate::idl::install(vm, &PROCESSOR);
    let attrs = [
        ro("currentFrame", |vm, _| {
            let id = own(vm);
            Ok(Value::num(ctx(vm, id)?.frame as f64))
        }),
        ro("currentTime", |vm, _| {
            let id = own(vm);
            let c = ctx(vm, id)?;
            Ok(Value::num(c.frame as f64 / c.rate))
        }),
        ro("sampleRate", |vm, _| {
            let id = own(vm);
            Ok(Value::num(ctx(vm, id)?.rate))
        }),
        ro("renderQuantumSize", |vm, _| {
            let id = own(vm);
            Ok(Value::num(ctx(vm, id)?.block as f64))
        }),
        ro("port", |vm, _| {
            let id = own(vm);
            Ok(scope(vm, id)?.port.into())
        }),
    ];
    members(vm, g, &attrs, &[op("registerProcessor", 2, register)]);
    crate::isolation::hide(vm);
}
fn register(vm: &mut Vm, c: &Call) -> Res<Value> {
    need(vm, c, 2)?;
    let id = own(vm);
    let (name, make) = (c.arg(vm, 0), c.arg(vm, 1));
    let name = conv::text(vm, name)?.to_str().to_string();
    conv::callback(vm, make)?;
    let is_known = |vm: &mut Vm| Ok(scope(vm, id)?.kinds.contains_key(&name));
    if name.is_empty() || is_known(vm)? {
        let why = "The name is empty, or there is one with it already.";
        return Err(not_supported(vm, why));
    }
    if !vm.is_constructor(make) {
        return Err(vm.type_error("The processor cannot be made with 'new'."));
    }
    let make = make.as_object().expect("it can be called");
    let key = vm.intern("prototype");
    if vm.get(make, key)?.as_object().is_none() {
        return Err(vm.type_error("The prototype of the processor is no object."));
    }
    let key = vm.intern("parameterDescriptors");
    let list = vm.get(make, key)?;
    let (mut names, mut specs) = (Vec::new(), Vec::new());
    if !list.is_undefined() {
        conv::each(vm, list, |vm, v| {
            let (name, spec) = descriptor(vm, v)?;
            if names.contains(&name) {
                return Err(not_supported(vm, "Two parameters have the same name."));
            }
            if !(spec.min..=spec.max).contains(&spec.default) {
                let why = "A parameter's default is outside its range.";
                return Err(bad_state(vm, why));
            }
            if names.len() >= 1000 {
                return Err(vm.range_error("There are too many parameters."));
            }
            names.push(name);
            specs.push(spec);
            Ok(())
        })?;
    }
    // A script has run meanwhile that may have used the name.
    if is_known(vm)? {
        return Err(not_supported(vm, "There is one with that name already."));
    }
    let new = Registered { make, names, specs };
    scope(vm, id)?.kinds.insert(name.clone(), new);
    Ok(Value::UNDEFINED)
}
fn descriptor(vm: &mut Vm, v: Value) -> Res<(String, Spec)> {
    let rate = word_member(vm, v, "automationRate", &["a-rate", "k-rate"])?;
    let mut number = |name: &str, missing: f32| -> Res<f32> {
        match conv::member(vm, v, name)? {
            Some(v) => Ok(conv::float(vm, v)? as f32),
            None => Ok(missing),
        }
    };
    let default = number("defaultValue", 0.0)?;
    let max = number("maxValue", f32::MAX)?;
    let min = number("minValue", f32::MIN)?;
    let Some(name) = conv::member(vm, v, "name")? else {
        return Err(vm.type_error("A parameter needs a 'name'."));
    };
    let spec = Spec {
        name: "",
        default,
        min,
        max,
        fine: rate != Some(1),
        fixed: false,
    };
    Ok((conv::text(vm, name)?.to_str().to_string(), spec))
}
struct Base {
    port: Obj,
    /// It is the processor of a node, and cannot be that of another one.
    taken: bool,
}
host_data!(Base, |b, m| {
    m.object(b.port);
});
static PROCESSOR: Interface = Interface {
    name: "AudioWorkletProcessor",
    make: Some((0, |vm, c| {
        let id = own(vm);
        // Each node has one, and only what makes it for the node has its port.
        let Some(port) = scope(vm, id)?.pending.take() else {
            return Err(vm.type_error("A processor is made for a node."));
        };
        construct(vm, c, &PROCESSOR, Base { port, taken: false })
    })),
    attrs: &[ro("port", |vm, c| match vm.host_data::<Base>(c.this) {
        Some(b) => Ok(b.port.into()),
        None => illegal_this(vm),
    })],
    ..INTERFACE
};

// ---- The node ----

/// `node.parameters`
struct Params {
    names: Vec<String>,
    node: Obj,
}
host_data!(Params, |p, m| {
    m.object(p.node);
});
static PARAMS: Interface = Interface {
    name: "AudioParamMap",
    attrs: &[ro("size", |vm, c| match vm.host_data::<Params>(c.this) {
        Some(p) => Ok(Value::num(p.names.len() as f64)),
        None => illegal_this(vm),
    })],
    methods: &[
        op("entries", 0, |vm, c| walk(vm, c, IterKind::MapEntries)),
        op("forEach", 1, |vm, c| {
            let all = map(vm, c)?;
            crate::highlights::for_each(vm, c, all, false)
        }),
        op("get", 1, |vm, c| {
            Ok(match named(vm, c)? {
                Some((u, i)) => knob_of(vm, &u, i).into(),
                None => Value::UNDEFINED,
            })
        }),
        op("has", 1, |vm, c| Ok(Value::bool(named(vm, c)?.is_some()))),
        op("keys", 0, |vm, c| walk(vm, c, IterKind::MapKeys)),
        op("values", 0, |vm, c| walk(vm, c, IterKind::MapValues)),
    ],
    later: Some(|vm, _, proto| crate::highlights::walked_by(vm, proto, "entries")),
    ..INTERFACE
};
fn named(vm: &mut Vm, c: &Call) -> Res<Option<(node::Ref, usize)>> {
    if vm.host_data::<Params>(c.this).is_none() {
        return illegal_this(vm);
    }
    need(vm, c, 1)?;
    let name = c.arg(vm, 0);
    let name = conv::text(vm, name)?;
    let name = name.to_str();
    let Some(p) = vm.host_data::<Params>(c.this) else {
        return illegal_this(vm);
    };
    let at = p.names.iter().position(|n| *n == name);
    let u = node::known(vm, p.node.into());
    Ok(at.and_then(|i| Some((u?, i))))
}
fn map(vm: &mut Vm, c: &Call) -> Res<Obj> {
    let Some(p) = vm.host_data::<Params>(c.this) else {
        return illegal_this(vm);
    };
    let (names, u) = (p.names.clone(), node::known(vm, p.node.into()));
    let all = sets::new_map(vm);
    vm.root(all.into());
    for (i, name) in names.iter().enumerate() {
        if let Some(u) = &u {
            let name = vm.new_str(name);
            vm.root(name);
            let k = knob_of(vm, u, i);
            sets::map_set(vm, all, name, k.into())?;
        }
    }
    Ok(all)
}
fn walk(vm: &mut Vm, c: &Call, kind: IterKind) -> Res<Value> {
    let all = map(vm, c)?;
    Ok(sets::new_iterator(vm, all, kind))
}
pub(super) static NODE: Interface = Interface {
    name: "AudioWorkletNode",
    parent: Some(&node::NODE),
    make: Some((2, make)),
    attrs: &[
        ro("parameters", |vm, c| {
            let u = node::this(vm, c, Tag::Worklet)?;
            Ok(node::unit(vm, u.object).kept)
        }),
        ro("port", |vm, c| {
            let u = node::this(vm, c, Tag::Worklet)?;
            Ok(node::unit(vm, u.object).port)
        }),
        on("onprocessorerror"),
    ],
    ..INTERFACE
};
fn count(vm: &mut Vm, options: Value, name: &str) -> Res<usize> {
    match conv::member(vm, options, name)? {
        Some(n) => Ok(conv::unsigned_long(vm, n)? as usize),
        None => Ok(1),
    }
}
fn make(vm: &mut Vm, c: &Call) -> Res<Value> {
    if !c.is_construct() {
        return Err(vm.type_error("A node is made with 'new'."));
    }
    need(vm, c, 2)?;
    let (context, name, options) = (c.arg(vm, 0), c.arg(vm, 1), c.arg(vm, 2));
    let id = super::context::id_of(vm, context)?;
    let context = context.as_object().expect("it is a context");
    let name = conv::text(vm, name)?.to_str().to_string();
    let mut new = New::read(vm, Tag::Worklet, options)?;
    let ins = count(vm, options, "numberOfInputs")?;
    let outs = count(vm, options, "numberOfOutputs")?;
    let counts = match conv::member(vm, options, "outputChannelCount")? {
        Some(list) => {
            let mut all = Vec::new();
            conv::each(vm, list, |vm, v| {
                all.push(conv::unsigned_long(vm, v)?);
                Ok(())
            })?;
            Some(all)
        }
        None => None,
    };
    let values = match conv::member(vm, options, "parameterData")? {
        Some(v) => {
            let Some(o) = v.as_object() else {
                return Err(vm.type_error("The 'parameterData' is no object."));
            };
            let mut all = Vec::new();
            conv::record(vm, o, |vm, name, v| {
                all.push((name.to_str().to_string(), conv::double(vm, v)?));
                Ok(())
            })?;
            Some(all)
        }
        None => None,
    };
    let own = conv::member(vm, options, "processorOptions")?;
    if own.is_some_and(|v| !v.is_null() && v.as_object().is_none()) {
        return Err(vm.type_error("The 'processorOptions' are no object."));
    }
    let kinds = ctx(vm, id)?.scope.as_ref().map(|s| &s.kinds);
    let Some(kind) = kinds.and_then(|k| k.get(&name)) else {
        let why = "No processor is registered under that name.";
        return Err(bad_state(vm, why));
    };
    let (names, specs) = (kind.names.clone(), kind.specs.clone());
    if ins + outs == 0 {
        return Err(not_supported(vm, "The node has no way in or out."));
    }
    // More than there can be connections serves nobody.
    if ins.max(outs) > usize::from(u16::MAX) {
        return Err(not_supported(
            vm,
            "The node has too many inputs or outputs.",
        ));
    }
    let known = counts.map(|all| {
        let fits: Option<Vec<usize>> = all.iter().map(|n| graph::channels(*n)).collect();
        (fits, all.len())
    });
    let counts = match known {
        Some((None, _)) => return Err(not_supported(vm, "No output has so many channels.")),
        Some((Some(_), n)) if n != outs => {
            let why = "There are not as many counts as outputs.";
            return Err(dom_error(vm, "IndexSizeError", why));
        }
        Some((fits, _)) => fits,
        None => None,
    };
    let message = own.map(|v| cloning::write(vm, v, &[])).transpose()?;
    new.values = names
        .iter()
        .map(|n| {
            let all = values.iter().flatten();
            all.filter(|v| v.0 == *n).last().map(|v| v.1 as f32)
        })
        .collect();
    (new.ins, new.outs, new.specs) = (ins, outs, specs);
    new.kind = Kind::Worklet(Turner {
        counts: counts.clone(),
        ready: false,
        goes_on: true,
    });
    let o = node::place(vm, context, new, Some(c))?;
    let params = new_object(vm, &PARAMS, Params { names, node: o });
    let [port, other] = messaging::new_pair(vm);
    let other = messaging::pack(vm, other)?;
    let u = node::unit(vm, o);
    (u.kept, u.port) = (params.into(), port.into());
    let number = u.id;
    let s = scope(vm, id)?;
    s.wanted.push_back(Wanted {
        node: number,
        name,
        ins,
        outs,
        counts,
        values,
        options: message,
        port: other,
    });
    let r = s.realm;
    task::queue_in(vm, r, build, Value::from_u32(id));
    Ok(o.into())
}
/// Makes the next processor that a node waits for.
fn build(vm: &mut Vm, id: Value) -> Res<()> {
    let id = id.as_num().unwrap_or(0.0) as u32;
    let Some(mut w) = scope(vm, id)?.wanted.pop_front() else {
        return Ok(());
    };
    let kind = scope(vm, id)?.kinds.get(&w.name);
    let Some((make, names)) = kind.map(|k| (k.make, k.names.clone())) else {
        return Ok(());
    };
    let port = messaging::unpack(vm, &w.port)?;
    let mut all = vec![
        ("numberOfInputs", Value::num(w.ins as f64)),
        ("numberOfOutputs", Value::num(w.outs as f64)),
    ];
    if let Some(counts) = &w.counts {
        let list = counts.iter().map(|n| Value::num(*n as f64)).collect();
        let list = vm.new_array(list);
        vm.root(list.into());
        all.push(("outputChannelCount", list.into()));
    }
    if let Some(values) = &w.values {
        let values: Vec<(&str, Value)> = values
            .iter()
            .map(|(n, v)| (n.as_str(), Value::num(*v)))
            .collect();
        let o = conv::dict(vm, &values);
        vm.root(o.into());
        all.push(("parameterData", o.into()));
    }
    if let Some(m) = &mut w.options {
        match cloning::read(vm, m) {
            Ok((v, _)) => all.push(("processorOptions", vm.root(v))),
            Err(t) if t.is_stopped() => return Err(t),
            Err(t) => return fail(vm, id, w.node, t.value()),
        }
    }
    let options = conv::dict(vm, &all);
    vm.root(options.into());
    scope(vm, id)?.pending = Some(port);
    let made = crate::rest::closed(vm, |vm| vm.construct(make, &[options.into()], make));
    // One that has made a processor and gives back another one has none. One
    // that has made none may give what it has.
    let has_made = scope(vm, id)?.pending.take().is_none();
    let made = made.and_then(|v| {
        let own = vm.host_data_mut::<Base>(v);
        match own.is_some_and(|b| std::mem::replace(&mut b.taken, true)) {
            true if has_made => Err(vm.type_error("The processor is that of another node.")),
            _ => Ok(v),
        }
    });
    match made {
        Ok(v) => {
            if let Some(object) = v.as_object() {
                let new = Processor {
                    object,
                    names,
                    last: None,
                };
                scope(vm, id)?.made.insert(w.node, new);
                if let Some(t) = turner(vm, id, w.node)? {
                    t.ready = true;
                }
            }
        }
        Err(t) if t.is_stopped() => return Err(t),
        Err(t) => fail(vm, id, w.node, t.value())?,
    }
    crate::script::checkpoint(vm)
}
fn turner(vm: &mut Vm, id: u32, node: u32) -> Res<Option<&mut Turner>> {
    let c = ctx(vm, id)?;
    c.live.changed = true;
    let n = c.graph.as_mut().and_then(|g| g.node_mut(node));
    Ok(match n.map(|n: &mut Node| &mut n.kind) {
        Some(Kind::Worklet(t)) => Some(t),
        _ => None,
    })
}
/// A processor has thrown something, and is silent from now on. Its node hears
/// of it.
fn fail(vm: &mut Vm, id: u32, node: u32, error: Value) -> Res<()> {
    vm.root(error);
    let place = vm.place_of(error);
    vm.thrown = None;
    let text = format!("Uncaught {}", vm.describe(error));
    let place = place.map_or((String::new(), 0, 0), |p| (p.name, p.line, p.column));
    page(vm).console.push(format!(
        "{text}\n    at {}:{}:{}",
        place.0, place.1, place.2
    ));
    scope(vm, id)?.made.remove(&node);
    if let Some(t) = turner(vm, id, node)? {
        (t.ready, t.goes_on) = (false, false);
    }
    let c = ctx(vm, id)?;
    let (r, Some(o)) = (c.realm, c.objects.get(&node).copied()) else {
        return Ok(());
    };
    let (text, file) = (vm.new_str(&text), vm.new_str(&place.0));
    let (line, column) = (Value::from_u32(place.1), Value::from_u32(place.2));
    let state = vm.new_array(vec![o.into(), text, file, line, column]);
    task::queue_in(vm, r, tell_error, state.into());
    Ok(())
}
fn tell_error(vm: &mut Vm, state: Value) -> Res<()> {
    let all = vm.collect(state)?;
    let &[o, text, file, line, column] = &all[..] else {
        return Ok(());
    };
    let fields = [
        ("message", text),
        ("filename", file),
        ("lineno", line),
        ("colno", column),
        ("error", Value::NULL),
    ];
    let e = event::trusted(vm, &ERROR_EVENT, "processorerror", CANCELABLE, &fields);
    if let Some(o) = o.as_object() {
        event::dispatch(vm, Target::Obj(o), e)?;
    }
    Ok(())
}

// ---- One block ----

/// Runs the scripts of a context while it makes a block.
pub(super) struct Turn<'a> {
    vm: &'a mut Vm,
    id: u32,
    /// The scope, once one of its scripts has run.
    ran: Option<RealmId>,
    /// What failed, that not even a script may catch.
    done: Res<()>,
    /// Nodes that have failed. Their graph is not to be had just now.
    failed: Vec<(u32, Value)>,
}
impl Turn<'_> {
    pub fn new(vm: &mut Vm, id: u32) -> Turn<'_> {
        Turn {
            vm,
            id,
            ran: None,
            done: Ok(()),
            failed: Vec::new(),
        }
    }
    /// The block is done, and what the scripts have left for afterwards runs.
    pub fn end(self) -> (Res<()>, Vec<(u32, Value)>) {
        let mut done = self.done;
        if let (Ok(()), Some(r)) = (&done, self.ran) {
            done = self.vm.in_realm(r, crate::script::checkpoint);
        }
        (done, self.failed)
    }
}
/// Tells of what has failed, once the graph is back.
pub(super) fn tell(vm: &mut Vm, id: u32, failed: Vec<(u32, Value)>) -> Res<()> {
    let Some(r) = ctx(vm, id)?.scope.as_ref().map(|s| s.realm) else {
        return Ok(());
    };
    failed
        .into_iter()
        .try_for_each(|(n, e)| vm.in_realm(r, |vm| fail(vm, id, n, e)))
}
impl Host for Turn<'_> {
    fn turn(
        &mut self,
        at: &At,
        node: u32,
        ins: &[Input],
        outs: &mut [Block],
        params: &[Param],
    ) -> bool {
        if self.done.is_err() || self.failed.iter().any(|f| f.0 == node) {
            return false;
        }
        let (vm, id) = (&mut *self.vm, self.id);
        let Some(s) = ctx(vm, id).ok().and_then(|c| c.scope.as_ref()) else {
            return false;
        };
        let (r, Some(object)) = (s.realm, s.made.get(&node).map(|p| p.object)) else {
            return false;
        };
        let mark = vm.mark();
        self.ran = Some(r);
        let done = vm.in_realm(r, |vm| run(vm, id, node, object, at, ins, outs, params));
        let goes_on = match done {
            Ok(goes_on) => goes_on,
            Err(t) if t.is_stopped() => {
                self.done = Err(t);
                false
            }
            Err(t) => {
                // It is read again only when the graph is back, and has to be
                // there then.
                let v = t.value();
                self.failed.push((node, v));
                vm.release(mark);
                vm.root(v);
                return false;
            }
        };
        vm.release(mark);
        goes_on
    }
}
/// How many numbers of a parameter a script gets.
fn shown(p: &Param) -> usize {
    match p.constant() {
        Some(_) => 1,
        None => p.values().len(),
    }
}
#[allow(clippy::too_many_arguments)]
fn run(
    vm: &mut Vm,
    id: u32,
    node: u32,
    object: Obj,
    at: &At,
    ins: &[Input],
    outs: &mut [Block],
    params: &[Param],
) -> Res<bool> {
    let shape = || {
        let i = ins.iter().map(|i| match i.block.active {
            true => i.block.count(),
            false => 0,
        });
        let o = outs.iter().map(Block::count);
        i.chain(o).chain(params.iter().map(shown))
    };
    let made = scope(vm, id)?.made.get_mut(&node);
    let last = made.and_then(|p| p.last.take());
    let fits = |vm: &Vm, a: &Arrays| {
        // A script may have sent one of them away.
        let mut all = a.ins.iter().chain(&a.outs);
        a.shape.iter().copied().eq(shape())
            && all.all(|o| vm.typed_len(*o) == Some(at.frames))
            && a.params
                .iter()
                .all(|o| vm.typed_len(*o).is_some_and(|n| n > 0))
    };
    let a = match last.filter(|a| fits(vm, a)) {
        Some(a) => a,
        None => {
            let own = scope(vm, id)?.made.get(&node);
            let names = own.map(|p| p.names.clone()).unwrap_or_default();
            arrays(vm, shape().collect(), (ins.len(), outs.len()), &names, at)?
        }
    };
    for o in a.args {
        vm.root(o.into());
    }
    let from = ins.iter().filter(|i| i.block.active);
    let from = from.flat_map(|i| i.block.channels());
    a.ins
        .iter()
        .zip(from)
        .for_each(|(o, c)| buffer::write(vm, *o, c));
    let silence = vec![0; at.frames * 4];
    a.outs.iter().for_each(|o| vm.write_bytes(*o, &silence));
    for (o, p) in a.params.iter().zip(params) {
        buffer::write(vm, *o, &p.values()[..shown(p)]);
    }
    let args = a.args.map(Value::from);
    let to = a.outs.clone();
    if let Some(p) = scope(vm, id)?.made.get_mut(&node) {
        p.last = Some(a);
    }
    let key = vm.intern("process");
    let f = vm.get(object, key)?;
    let f = conv::callback(vm, f)?;
    let v = crate::rest::closed(vm, |vm| vm.call(f, object.into(), &args))?;
    let mut to = to.iter();
    for b in outs {
        let count = b.count();
        let own = to.by_ref().take(count);
        let own: Vec<Obj> = own.copied().collect();
        let is_heard = |o: &Obj| buffer::floats(vm, *o).is_some_and(|mut c| c.any(|v| v != 0.0));
        if !own.iter().any(is_heard) {
            continue;
        }
        b.begin(count);
        for (c, o) in b.channels_mut().zip(&own) {
            let all = buffer::floats(vm, *o).into_iter().flatten();
            c.iter_mut().zip(all).for_each(|(c, v)| *c = v);
        }
    }
    Ok(vm.truthy(v))
}
/// Makes the arrays that a script is called with.
fn arrays(
    vm: &mut Vm,
    shape: Vec<usize>,
    (ins, outs): (usize, usize),
    names: &[String],
    at: &At,
) -> Res<Arrays> {
    let new = |vm: &mut Vm, long: usize| -> Res<Obj> {
        let o = vm.new_typed(ElemKind::F32, long)?;
        vm.root(o.into());
        Ok(o)
    };
    let mut both = [Vec::new(), Vec::new()];
    let mut args = [Obj::NONE; 3];
    let parts = [&shape[..ins], &shape[ins..ins + outs]];
    for (k, counts) in parts.into_iter().enumerate() {
        let mut lists = Vec::with_capacity(counts.len());
        for &n in counts {
            let from = both[k].len();
            for _ in 0..n {
                both[k].push(new(vm, at.frames)?);
            }
            let list = both[k][from..].iter().map(|o| Value::from(*o)).collect();
            let list = conv::frozen(vm, list)?;
            lists.push(vm.root(list));
        }
        let all = conv::frozen(vm, lists)?;
        vm.root(all);
        args[k] = all.as_object().unwrap_or(Obj::NONE);
    }
    let mut params = Vec::new();
    for &n in &shape[ins + outs..] {
        params.push(new(vm, n)?);
    }
    let all = names.iter().zip(&params);
    let all: Vec<(&str, Value)> = all.map(|(n, o)| (n.as_str(), (*o).into())).collect();
    args[2] = conv::dict(vm, &all);
    vm.root(args[2].into());
    vm.set_integrity(args[2], true)?;
    let [ins, outs] = both;
    Ok(Arrays {
        shape,
        args,
        ins,
        outs,
        params,
    })
}
