//! Custom elements: tags whose behaviour a script defines.
//!
//! What a script is to be told waits in a queue of the element's own. The
//! queues are worked off in [`react`], at the end of every native function that
//! changed the tree, so a script sees its callbacks run before the call it made
//! returns. While nothing is defined the tree does not mention custom elements
//! at all, and nothing in here runs.

use crate::conv::{self, as_node};
use crate::document::DOCUMENT;
use crate::element::ELEMENT;
use crate::error::dom_error;
use crate::idl::{illegal_this, need, op, ro, Interface, INTERFACE};
use crate::page::{page, wrap, wrap_with, Page, Part};
use kobo_dom::tree::{html_name, valid_custom_name};
use kobo_dom::{
    ns, Change, CustomState, Data, Definition, LocalName, NodeId, QualName, Registry, Text,
    NO_REGISTRY, PAGE_REGISTRY,
};
use kobo_js::atom::Atom;
use kobo_js::data::{HostData, Kind};
use kobo_js::{Call, Marker, Obj, RealmId, Res, Throw, Value, Vm};
use std::any::Any;
use std::collections::{HashMap, VecDeque};

pub static REGISTRY: Interface = Interface {
    name: "CustomElementRegistry",
    make: Some((0, make_registry)),
    methods: &[
        op("define", 2, define),
        op("get", 1, get),
        op("getName", 1, get_name),
        op("whenDefined", 1, when_defined),
        op("upgrade", 1, upgrade_all),
        op("initialize", 1, initialize),
    ],
    ..INTERFACE
};
static REGISTRY_OF: &[crate::idl::Attr] = &[ro("customElementRegistry", registry_of)];

pub fn install(vm: &mut Vm) {
    crate::idl::install(vm, &REGISTRY);
    let own = new_registry(vm);
    page(vm).part::<Own>().0 = own;
    if own != PAGE_REGISTRY {
        page(vm).dom.frame_registries.push(own);
    }
    let g = vm.global;
    crate::idl::members(
        vm,
        g,
        &[ro("customElements", |vm, _| {
            let own = of_window(vm);
            Ok(registry_value(vm, own))
        })],
        &[],
    );
    for i in [&ELEMENT, &DOCUMENT, &crate::document::SHADOW_ROOT] {
        let proto = crate::idl::install(vm, i);
        crate::idl::members(vm, proto, REGISTRY_OF, &[]);
    }
}

// ---- What is known ----

/// The callbacks a definition may have, by their place in [`Defined::calls`].
#[derive(Clone, Copy, PartialEq, Eq)]
enum On {
    Connected,
    Disconnected,
    Moved,
    Adopted,
    Attribute,
    FormAssociated,
    FormReset,
    FormDisabled,
    FormRestore,
}
const CALLS: [&str; 9] = [
    "connectedCallback",
    "disconnectedCallback",
    "connectedMoveCallback",
    "adoptedCallback",
    "attributeChangedCallback",
    "formAssociatedCallback",
    "formResetCallback",
    "formDisabledCallback",
    "formStateRestoreCallback",
];

/// What a script gave to `define`. The tree keeps the rest, under the same
/// number.
struct Defined {
    ctor: Obj,
    calls: [Value; 9],
    observed: Vec<Text>,
    form_associated: bool,
    /// Where it was defined.
    home: Registry,
    no_internals: bool,
    /// The elements being upgraded, the innermost last. `None` once the
    /// constructor of `HTMLElement` has given one out.
    building: Vec<Option<NodeId>>,
}
struct Scope {
    /// None once its window is gone and no script has it.
    object: Obj,
    realm: RealmId,
    /// Documents associated with this scoped registry, in association order.
    /// The registry must not keep the documents alive.
    documents: Vec<NodeId>,
    /// Promises of `whenDefined`.
    awaited: Vec<(LocalName, Obj)>,
    /// `define` is reading what it was given.
    defining: bool,
}

/// Something an element is still to be told, or to have done to it.
enum Reaction {
    Upgrade(usize),
    Call(On, With),
}
/// What a callback is called with.
#[derive(Clone)]
enum With {
    Nothing,
    Attribute(Box<(LocalName, Option<Text>, Option<Text>, String)>),
    Documents(NodeId, NodeId),
    Form(Option<NodeId>),
    Flag(bool),
    State(Value, &'static str),
}

#[derive(Default)]
struct Custom {
    scopes: Vec<Scope>,
    defined: Vec<Defined>,
    by_ctor: HashMap<(Registry, Obj), usize>,
    queues: HashMap<NodeId, VecDeque<Reaction>>,
    /// Constructors that were called for an element of this registry.
    active: Vec<(Obj, Registry)>,
    /// The element the parser has made already, for the constructor to take.
    prepared: Option<(usize, NodeId)>,
    /// Elements whose queues are not worked off, as a script was ended.
    late: Vec<NodeId>,
}
impl Part for Custom {
    fn freed(&mut self, gone: &dyn Fn(NodeId) -> bool) {
        for scope in &mut self.scopes {
            scope.documents.retain(|&doc| !gone(doc));
        }
    }
    fn weigh(&self) -> usize {
        self.scopes
            .iter()
            .map(|s| s.documents.capacity() * std::mem::size_of::<NodeId>())
            .sum()
    }
    fn as_any(&self) -> &dyn Any {
        self
    }
    fn as_any_mut(&mut self) -> &mut dyn Any {
        self
    }
    fn trace(&self, m: &mut Marker) {
        for r in self.queues.values().flatten() {
            if let Reaction::Call(_, With::State(v, _)) = r {
                m.value(*v);
            }
        }
    }
    /// A registry lives as long as its window, which it must not keep alive.
    fn trace_more(&self, m: &mut Marker) -> bool {
        let mut more = false;
        let mut mark = |m: &mut Marker, o: Obj| {
            if !o.is_none() && !m.has_object(o) {
                m.object(o);
                more = true;
            }
        };
        let lives = |m: &Marker, s: &Scope| !s.object.is_none() && m.has_realm(s.realm);
        for s in &self.scopes {
            if lives(m, s) {
                mark(m, s.object);
                s.awaited.iter().for_each(|a| mark(m, a.1));
            }
        }
        for d in &self.defined {
            if lives(m, &self.scopes[d.home as usize - 1]) {
                mark(m, d.ctor);
                let calls = d.calls.iter().filter_map(|v| v.as_object());
                calls.for_each(|o| mark(m, o));
            }
        }
        more
    }
    fn swept(&mut self, m: &Marker) {
        for s in &mut self.scopes {
            if !s.object.is_none() && !m.has_object(s.object) {
                (s.object, s.awaited) = (Obj::NONE, Vec::new());
            }
        }
        for d in &mut self.defined {
            // An element that moved to another page may still be one of these.
            if self.scopes[d.home as usize - 1].object.is_none() {
                (d.ctor, d.calls) = (Obj::NONE, [Value::UNDEFINED; 9]);
            }
        }
        self.by_ctor.retain(|k, _| m.has_object(k.1));
    }
    fn nodes(&self) -> Vec<NodeId> {
        let mut all: Vec<NodeId> = self.queues.keys().copied().collect();
        for r in self.queues.values().flatten() {
            match r {
                Reaction::Call(_, With::Documents(a, b)) => all.extend([*a, *b]),
                Reaction::Call(_, With::Form(f)) => all.extend(*f),
                _ => {}
            }
        }
        all.extend(self.defined.iter().flat_map(|d| &d.building).flatten());
        all.extend(self.prepared.map(|p| p.1));
        all.extend(&self.late);
        all
    }
}
fn custom(vm: &mut Vm) -> &mut Custom {
    page(vm).part::<Custom>()
}

// ---- Registries ----

struct RegistryData(Registry);
impl HostData for RegistryData {
    fn as_any(&self) -> &dyn Any {
        self
    }
    fn as_any_mut(&mut self) -> &mut dyn Any {
        self
    }
}

fn new_registry(vm: &mut Vm) -> Registry {
    if custom(vm).scopes.len() >= Registry::MAX as usize - 1 {
        // A page that has had so many frames does without in the next ones.
        return NO_REGISTRY;
    }
    let number = custom(vm).scopes.len() as Registry + 1;
    let realm = vm.realm();
    let proto = crate::idl::install(vm, &REGISTRY);
    let object = vm.new_with(proto, Kind::host(RegistryData(number)));
    custom(vm).scopes.push(Scope {
        object,
        realm,
        documents: Vec::new(),
        awaited: Vec::new(),
        defining: false,
    });
    number
}
/// Another registry for the running window, which shows another document now.
pub fn renew(vm: &mut Vm) -> Registry {
    let new = new_registry(vm);
    page(vm).dom.frame_registries.push(new);
    page(vm).part::<Own>().0 = new;
    new
}
/// The registry of the running window.
pub fn of_window(vm: &mut Vm) -> Registry {
    page(vm).part::<Own>().0
}
#[derive(Default)]
struct Own(Registry);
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
/// The document new elements of a registry are made in.
fn document_of(p: &Page, r: Registry) -> NodeId {
    let own = if r == PAGE_REGISTRY {
        p.main_doc()
    } else {
        p.doc()
    };
    if !p.dom.frame_registries.contains(&r) || p.dom.registry_at(own) == r {
        return own;
    }
    crate::frame::documents(p)
        .find(|&d| p.dom.registry_at(d) == r)
        .unwrap_or(own)
}
fn make_registry(vm: &mut Vm, c: &Call) -> Res<Value> {
    if !c.is_construct() {
        return Err(vm.type_error("Constructor CustomElementRegistry requires 'new'"));
    }
    let proto = page(vm).proto_for(c, &REGISTRY).resolve(vm)?;
    if custom(vm).scopes.len() >= Registry::MAX as usize - 1 {
        return Err(vm.range_error("There are too many registries."));
    }
    let number = new_registry(vm);
    let object = custom(vm).scopes[number as usize - 1].object;
    vm.set_proto(object, Some(proto))?;
    Ok(object.into())
}
/// The object of a registry; null for none.
pub fn registry_value(vm: &mut Vm, r: Registry) -> Value {
    match r {
        NO_REGISTRY => Value::NULL,
        r => match custom(vm).scopes[r as usize - 1].object {
            Obj::NONE => Value::NULL,
            o => o.into(),
        },
    }
}
/// The number of a registry a script gave, or that of none.
pub fn registry_or_null(vm: &mut Vm, v: Value) -> Res<Registry> {
    if v.is_nullish() {
        return Ok(NO_REGISTRY);
    }
    match vm.host_data::<RegistryData>(v) {
        Some(r) => Ok(r.0),
        None => Err(vm.type_error("The value is not a CustomElementRegistry.")),
    }
}
fn this_registry(vm: &mut Vm, c: &Call) -> Res<Registry> {
    match vm.host_data::<RegistryData>(c.this) {
        Some(r) => Ok(r.0),
        None => illegal_this(vm),
    }
}
fn registry_of(vm: &mut Vm, c: &Call) -> Res<Value> {
    let n = conv::this_node(vm, c)?;
    let dom = &page(vm).dom;
    let r = match &dom.node(n).data {
        Data::Element(e) => e.registry,
        Data::Document(d) => d.registry,
        Data::Fragment(Some(s)) => s.registry,
        _ => return illegal_this(vm),
    };
    Ok(registry_value(vm, r))
}

fn not_supported(vm: &mut Vm, why: &str) -> Throw {
    dom_error(vm, "NotSupportedError", why)
}

fn define(vm: &mut Vm, c: &Call) -> Res<Value> {
    let r = this_registry(vm, c)?;
    need(vm, c, 2)?;
    let (name, ctor, options) = (c.arg(vm, 0), c.arg(vm, 1), c.arg(vm, 2));
    let name = conv::text(vm, name)?.to_str();
    if !vm.is_callable(ctor) {
        return Err(vm.type_error("The constructor is not a function."));
    }
    let extends = match conv::member(vm, options, "extends")? {
        Some(v) => Some(conv::text(vm, v)?.to_str()),
        None => None,
    };
    let Some(ctor) = ctor.as_object().filter(|&o| vm.is_constructor(o.into())) else {
        return Err(vm.type_error("The value given is not a constructor."));
    };
    if !valid_custom_name(&name) {
        return Err(dom_error(
            vm,
            "SyntaxError",
            "This is not a valid name for a custom element.",
        ));
    }
    let name = LocalName::from(name);
    if page(vm).dom.defined(r, &name).is_some() {
        return Err(not_supported(vm, "This name has been defined already."));
    }
    if custom(vm).by_ctor.contains_key(&(r, ctor)) {
        return Err(not_supported(vm, "This constructor has been used already."));
    }
    let mut local = name.clone();
    if let Some(e) = extends {
        if !page(vm).dom.is_of_window(r) {
            return Err(not_supported(
                vm,
                "A scoped registry has no customized built-in elements.",
            ));
        }
        let unknown = crate::html::for_tag(&e).name == "HTMLUnknownElement";
        if valid_custom_name(&e) || unknown {
            return Err(not_supported(vm, "This element cannot be extended."));
        }
        local = LocalName::from(e);
    }
    let scope = &mut custom(vm).scopes[r as usize - 1];
    if std::mem::replace(&mut scope.defining, true) {
        return Err(not_supported(vm, "Another element is being defined."));
    }
    let read = read_definition(vm, r, ctor);
    custom(vm).scopes[r as usize - 1].defining = false;
    let (definition, disable_shadow) = read?;
    let form_associated = definition.form_associated;

    let part = custom(vm);
    let at = part.defined.len();
    part.by_ctor.insert((r, ctor), at);
    part.defined.push(definition);
    page(vm).dom.define(
        r,
        Definition {
            name: name.clone(),
            local: local.clone(),
            disable_shadow,
            form_associated,
        },
    );
    for n in candidates(vm, r, &local) {
        if page(vm).dom.definition_of(n) == Some(at) {
            enqueue(vm, n, Reaction::Upgrade(at));
        }
    }
    let scope = &mut custom(vm).scopes[r as usize - 1];
    let awaited = std::mem::take(&mut scope.awaited);
    let (now, later): (Vec<_>, Vec<_>) = awaited.into_iter().partition(|a| a.0 == name);
    custom(vm).scopes[r as usize - 1].awaited = later;
    for (_, p) in now {
        vm.root(p.into());
        vm.resolve_promise(p, ctor.into());
    }
    crate::changes::settle(vm)?;
    Ok(Value::UNDEFINED)
}
pub fn associate(p: &mut Page, r: Registry, doc: NodeId) {
    if r == NO_REGISTRY || p.dom.is_of_window(r) {
        return;
    }
    let docs = &mut p.part::<Custom>().scopes[r as usize - 1].documents;
    if !docs.contains(&doc) {
        docs.push(doc);
    }
}

/// Adoption associates the scoped registries of the whole shadow-including
/// subtree with the destination, even before any definitions exist.
pub fn adopted(p: &mut Page, top: NodeId) {
    let Some(c) = p.part_ref::<Custom>() else {
        return;
    };
    if c.scopes.len() <= p.dom.frame_registries.len() + 1 {
        return;
    }
    let doc = p.dom.node(top).doc;
    let mut registries = Vec::new();
    for n in p.dom.composed_subtree(top) {
        let r = p.dom.registry_at(n);
        if r != NO_REGISTRY && !p.dom.is_of_window(r) && !registries.contains(&r) {
            registries.push(r);
        }
    }
    for r in registries {
        associate(p, r, doc);
    }
}
/// The elements in documents that a new definition may be about, each document
/// from its top to its end.
fn candidates(vm: &mut Vm, r: Registry, local: &LocalName) -> Vec<NodeId> {
    let scoped = !page(vm).dom.is_of_window(r);
    let mut docs = if scoped {
        custom(vm).scopes[r as usize - 1].documents.clone()
    } else {
        vec![document_of(page(vm), r)]
    };
    let dom = &page(vm).dom;
    let fits = |n: NodeId| {
        dom.element(n).is_some_and(|e| {
            e.custom == CustomState::Undefined && e.registry == r && e.name.local == *local
        })
    };
    if scoped {
        // Include registries that came from markup or cloning as well.
        for i in 1..dom.table_len() as u32 {
            let Some(n) = NodeId::from_raw(i).filter(|_| !dom.is_free(i)) else {
                continue;
            };
            let doc = dom.node(n).doc;
            if dom.node(n).connected && fits(n) && !docs.contains(&doc) {
                docs.push(doc);
            }
        }
    }
    docs.into_iter()
        .flat_map(|d| dom.composed_subtree(d))
        .filter(|&n| fits(n))
        .collect()
}
fn read_definition(vm: &mut Vm, r: Registry, ctor: Obj) -> Res<(Defined, bool)> {
    let proto = vm.get(ctor, Atom::PROTOTYPE)?;
    let Some(proto) = proto.as_object() else {
        return Err(vm.type_error("The constructor's prototype is not an object."));
    };
    let mut calls = [Value::UNDEFINED; 9];
    for (i, name) in CALLS.iter().enumerate().take(5) {
        calls[i] = callback_member(vm, proto, name)?;
    }
    let strings = |vm: &mut Vm, name: &str| -> Res<Vec<Text>> {
        let key = vm.intern(name);
        let v = vm.get(ctor, key)?;
        if v.is_undefined() {
            return Ok(Vec::new());
        }
        let list = conv::sequence(vm, v)?;
        list.into_iter().map(|v| conv::text(vm, v)).collect()
    };
    let observed = if calls[On::Attribute as usize].is_undefined() {
        Vec::new()
    } else {
        strings(vm, "observedAttributes")?
    };
    let disabled = strings(vm, "disabledFeatures")?;
    let key = vm.intern("formAssociated");
    let form_associated = vm.get(ctor, key)?;
    let form_associated = vm.truthy(form_associated);
    if form_associated {
        for (i, name) in CALLS.iter().enumerate().skip(5) {
            calls[i] = callback_member(vm, proto, name)?;
        }
    }
    let definition = Defined {
        ctor,
        calls,
        observed,
        form_associated,
        home: r,
        no_internals: disabled.iter().any(|f| f.eq_str("internals")),
        building: Vec::new(),
    };
    Ok((definition, disabled.iter().any(|f| f.eq_str("shadow"))))
}
fn callback_member(vm: &mut Vm, proto: Obj, name: &str) -> Res<Value> {
    let key = vm.intern(name);
    let v = vm.get(proto, key)?;
    if v.is_undefined() {
        return Ok(v);
    }
    conv::callback(vm, v)
}
fn get(vm: &mut Vm, c: &Call) -> Res<Value> {
    let r = this_registry(vm, c)?;
    need(vm, c, 1)?;
    let v = c.arg(vm, 0);
    let name = LocalName::from(conv::text(vm, v)?.to_str());
    Ok(match page(vm).dom.defined(r, &name) {
        Some(i) => custom(vm).defined[i].ctor.into(),
        None => Value::UNDEFINED,
    })
}
fn get_name(vm: &mut Vm, c: &Call) -> Res<Value> {
    let r = this_registry(vm, c)?;
    need(vm, c, 1)?;
    let v = c.arg(vm, 0);
    let Some(ctor) = v.as_object().filter(|_| vm.is_callable(v)) else {
        return Err(vm.type_error("The value given is not a constructor."));
    };
    Ok(match custom(vm).by_ctor.get(&(r, ctor)).copied() {
        Some(i) => {
            let name = page(vm).dom.definitions[i].name.clone();
            conv::str(vm, &name)
        }
        None => Value::NULL,
    })
}
fn when_defined(vm: &mut Vm, c: &Call) -> Res<Value> {
    crate::idl::promised(vm, |vm| {
        let r = this_registry(vm, c)?;
        need(vm, c, 1)?;
        let v = c.arg(vm, 0);
        let name = conv::text(vm, v)?.to_str();
        if !valid_custom_name(&name) {
            return Err(dom_error(
                vm,
                "SyntaxError",
                "This is not a valid name for a custom element.",
            ));
        }
        let name = LocalName::from(name);
        if let Some(i) = page(vm).dom.defined(r, &name) {
            let ctor = custom(vm).defined[i].ctor.into();
            return Ok(crate::streams::resolved(vm, ctor).into());
        }
        let awaited = &custom(vm).scopes[r as usize - 1].awaited;
        if let Some(p) = awaited.iter().find(|a| a.0 == name) {
            return Ok(p.1.into());
        }
        let p = vm.new_promise();
        custom(vm).scopes[r as usize - 1].awaited.push((name, p));
        Ok(p.into())
    })
}
fn upgrade_all(vm: &mut Vm, c: &Call) -> Res<Value> {
    let r = this_registry(vm, c)?;
    need(vm, c, 1)?;
    let v = c.arg(vm, 0);
    let n = conv::node(vm, v)?;
    upgrade_within(vm, r, n);
    crate::changes::settle(vm)?;
    Ok(Value::UNDEFINED)
}
fn upgrade_within(vm: &mut Vm, r: Registry, top: NodeId) {
    let dom = &page(vm).dom;
    let all: Vec<NodeId> = dom
        .composed_subtree(top)
        .filter(|&n| dom.element(n).is_some_and(|e| e.registry == r))
        .collect();
    for n in all {
        try_to_upgrade(vm, n);
    }
}
fn initialize(vm: &mut Vm, c: &Call) -> Res<Value> {
    let r = this_registry(vm, c)?;
    need(vm, c, 1)?;
    let v = c.arg(vm, 0);
    let root = conv::node(vm, v)?;
    let dom = &mut page(vm).dom;
    let is_document = dom.document(root).is_some();
    let of_doc = dom.registry_at(dom.node(root).doc);
    if (is_document || of_doc != r) && dom.is_of_window(r) {
        return Err(not_supported(
            vm,
            "The registry of a window is not for this node.",
        ));
    }
    match &mut dom.node_mut(root).data {
        Data::Document(d) if d.registry == NO_REGISTRY => d.registry = r,
        Data::Fragment(Some(s)) if s.registry == NO_REGISTRY => {
            s.registry = r;
            s.keep_no_registry = false;
        }
        _ => {}
    }
    let all: Vec<NodeId> = std::iter::once(root).chain(dom.descendants(root)).collect();
    for n in all {
        if let Some(e) = dom.element_mut(n) {
            if e.registry == NO_REGISTRY {
                e.registry = r;
                e.keep_no_registry = false;
            }
        }
    }
    let doc = dom.node(root).doc;
    associate(page(vm), r, doc);
    upgrade_within(vm, r, root);
    crate::changes::settle(vm)?;
    Ok(Value::UNDEFINED)
}

// ---- Making elements ----

/// What `createElement` may be told besides a name.
pub struct Wanted {
    pub is: Option<LocalName>,
    pub registry: Registry,
}
pub fn creation_options(vm: &mut Vm, doc: NodeId, v: Value) -> Res<Wanted> {
    let of_doc = page(vm).dom.registry_at(doc);
    let mut wanted = Wanted {
        is: None,
        registry: of_doc,
    };
    if !v.is_object() {
        if !v.is_nullish() {
            conv::text(vm, v)?;
        }
        return Ok(wanted);
    }
    let registry = conv::member(vm, v, "customElementRegistry")?;
    let registry = match registry {
        Some(v) => Some(registry_or_null(vm, v)?),
        None => None,
    };
    if let Some(is) = conv::member(vm, v, "is")? {
        wanted.is = Some(LocalName::from(conv::text(vm, is)?.to_str()));
    }
    if let Some(r) = registry {
        if wanted.is.is_some() {
            return Err(not_supported(vm, "'is' and a registry exclude each other."));
        }
        if of_doc != r && page(vm).dom.is_of_window(r) {
            return Err(not_supported(
                vm,
                "This registry belongs to another document.",
            ));
        }
        wanted.registry = r;
    }
    Ok(wanted)
}

/// The standard's "create an element" for a script that waits for it, so a
/// constructor runs at once.
pub fn create(vm: &mut Vm, doc: NodeId, name: QualName, wanted: Wanted) -> Res<Value> {
    let Wanted { is, registry } = wanted;
    associate(page(vm), registry, doc);
    let dom = &mut page(vm).dom;
    let found = dom.definition_for(registry, &name, is.as_ref());
    let autonomous = found.filter(|&i| dom.definitions[i].name == dom.definitions[i].local);
    if let Some(i) = autonomous {
        return match construct_new(vm, doc, &name, registry, i) {
            Ok(v) => Ok(v),
            Err(t) if t.is_stopped() => Err(t),
            Err(t) => {
                tell_of(vm, i, t.value())?;
                Ok(failed(vm, doc, name, registry))
            }
        };
    }
    let before = dom.changes.len();
    let n = dom.make_element(doc, name);
    if let Some(is) = is {
        dom.set_is(n, is);
    }
    if let Some(e) = dom.element_mut(n) {
        e.registry = registry;
    }
    dom.changes.truncate(before);
    let v = wrap(vm, n);
    if let Some(i) = found {
        if let Err(t) = upgrade(vm, n, i) {
            if t.is_stopped() {
                return Err(t);
            }
            tell_of(vm, i, t.value())?;
        }
        react(vm, vec![n])?;
    }
    Ok(v)
}
/// The element that stands for one whose constructor threw.
fn failed(vm: &mut Vm, doc: NodeId, name: QualName, registry: Registry) -> Value {
    let dom = &mut page(vm).dom;
    let before = dom.changes.len();
    let n = dom.make_element(doc, name);
    dom.changes.truncate(before);
    let e = dom.element_mut(n).expect("just made");
    e.custom = CustomState::Failed;
    e.registry = registry;
    let proto = crate::idl::install(vm, &crate::html::HTML_UNKNOWN_ELEMENT);
    wrap_with(vm, n, proto)
}
/// Calls a constructor that is to know for which registry it is called.
/// The window that has defined an element hears of what went wrong in making
/// one.
fn tell_of(vm: &mut Vm, at: usize, error: Value) -> Res<()> {
    let ctor = custom(vm).defined[at].ctor;
    let ctor = match ctor.is_none() {
        true => Value::UNDEFINED,
        false => ctor.into(),
    };
    crate::script::report_of(vm, ctor, error)
}
fn call_constructor(vm: &mut Vm, at: usize, registry: Registry) -> Res<Value> {
    let Defined { ctor, home, .. } = custom(vm).defined[at];
    if ctor.is_none() {
        return Err(vm.type_error("The window of this element is gone."));
    }
    // One that was adopted by a document without a registry is still made what
    // it was to become.
    let registry = match registry {
        NO_REGISTRY => home,
        r => r,
    };
    custom(vm).active.push((ctor, registry));
    let made = vm.construct(ctor, &[], ctor);
    custom(vm).active.pop();
    made
}
fn construct_new(
    vm: &mut Vm,
    doc: NodeId,
    name: &QualName,
    registry: Registry,
    definition: usize,
) -> Res<Value> {
    let v = call_constructor(vm, definition, registry)?;
    vm.root(v);
    // When the parser has called it, nothing else is running, and what the
    // constructor left for later happens now.
    crate::script::checkpoint(vm)?;
    let made = as_node(vm, v).filter(|&n| {
        page(vm)
            .dom
            .element(n)
            .is_some_and(|e| e.name.ns == ns!(html))
    });
    let Some(n) = made else {
        return Err(vm.type_error("The constructor did not give an HTML element."));
    };
    let dom = &mut page(vm).dom;
    let node = dom.node(n);
    let e = dom.element(n).expect("checked");
    let wrong = if !e.attrs.is_empty() {
        Some("The constructor must not give the element attributes.")
    } else if node.first.is_some() {
        Some("The constructor must not give the element children.")
    } else if node.parent.is_some() {
        Some("The constructor must not put the element somewhere.")
    } else if node.doc != doc {
        Some("The constructor gave an element of another document.")
    } else if e.name.local != name.local {
        Some("The constructor gave an element with another name.")
    } else {
        None
    };
    if let Some(why) = wrong {
        return Err(not_supported(vm, why));
    }
    let e = dom.element_mut(n).expect("checked");
    e.name.prefix = name.prefix.clone();
    e.is = None;
    Ok(v)
}

/// The constructor of `HTMLElement` and of every interface below it, which
/// works only for the classes of custom elements.
pub fn html_constructor(vm: &mut Vm, c: &Call) -> Res<Value> {
    let Some(target) = c.new_target.as_object() else {
        return Err(vm.type_error("Illegal constructor"));
    };
    if target == c.func {
        return Err(vm.type_error("Illegal constructor"));
    }
    let own = of_window(vm);
    let part = custom(vm);
    let active = part.active.iter().rev().find(|a| a.0 == target).copied();
    let registry = active.map_or(own, |a| a.1);
    let Some(&at) = part.by_ctor.get(&(registry, target)) else {
        return Err(vm.type_error("Illegal constructor: the class is not a defined element"));
    };
    let interface = page(vm)
        .interface_of_ctor(c.func)
        .expect("only interfaces have this constructor");
    let known = &page(vm).dom.definitions[at];
    let (name, local) = (known.name.clone(), known.local.clone());
    let fits = if name == local {
        interface.name == "HTMLElement"
    } else {
        std::ptr::eq(crate::html::for_tag(&local), interface)
    };
    if !fits {
        return Err(vm.type_error("Illegal constructor: the class extends another interface"));
    }
    let proto = page(vm).proto_for(c, interface).resolve(vm)?;
    let part = custom(vm);
    match part.defined[at].building.last_mut() {
        None => {
            let ready = part.prepared.take_if(|p| p.0 == at).map(|p| p.1);
            let doc = document_of(page(vm), registry);
            let dom = &mut page(vm).dom;
            let n = ready.unwrap_or_else(|| {
                let before = dom.changes.len();
                let n = dom.make_element(doc, html_name(&local));
                dom.changes.truncate(before);
                n
            });
            let e = dom.element_mut(n).expect("just made");
            e.custom = CustomState::Custom;
            e.definition = Some(at as u32);
            e.registry = registry;
            if name != local {
                e.is = Some(name);
            }
            if custom(vm).defined[at].form_associated {
                crate::internals::made(vm, n);
            }
            if let Some(o) = page(vm).wrapper(n) {
                vm.set_proto(o, Some(proto))?;
                return Ok(o.into());
            }
            Ok(wrap_with(vm, n, proto))
        }
        Some(slot) => {
            let Some(n) = slot.take() else {
                return Err(vm.type_error("The element has been constructed already."));
            };
            let v = wrap(vm, n);
            let o = v.as_object().expect("nodes are objects");
            vm.set_proto(o, Some(proto))?;
            Ok(v)
        }
    }
}

/// Makes an element that has been there before its definition what it is.
fn upgrade(vm: &mut Vm, n: NodeId, at: usize) -> Res<()> {
    let dom = &mut page(vm).dom;
    let connected = dom.node(n).connected;
    let has_shadow = dom.element(n).is_some_and(|e| e.shadow.is_some());
    let Some(e) = dom.element_mut(n) else {
        return Ok(());
    };
    if !matches!(e.custom, CustomState::Undefined | CustomState::None) {
        return Ok(());
    }
    e.definition = Some(at as u32);
    e.custom = CustomState::Failed;
    let registry = e.registry;
    let before = dom.changes.len();
    let e = dom.element(n).expect("checked");
    let attrs: Vec<_> = e
        .attrs
        .iter()
        .map(|a| (a.name.local.clone(), a.value.clone(), a.name.ns.to_string()))
        .collect();
    for (name, value, ns) in attrs {
        tell_attribute(vm, n, at, (name, None, Some(value), ns));
    }
    if connected {
        tell(vm, n, at, On::Connected, With::Nothing);
    }
    // Whoever runs this works off the queue after it.
    page(vm).dom.changes.truncate(before);
    let part = custom(vm);
    part.defined[at].building.push(Some(n));
    let done = if has_shadow && page(vm).dom.definitions[at].disable_shadow {
        Err(not_supported(
            vm,
            "This custom element does without shadow trees.",
        ))
    } else {
        if let Some(e) = page(vm).dom.element_mut(n) {
            e.custom = CustomState::Coming;
        }
        call_constructor(vm, at, registry).and_then(|v| {
            if as_node(vm, v) == Some(n) {
                return Ok(());
            }
            Err(vm.type_error("The constructor gave another element."))
        })
    };
    custom(vm).defined[at].building.pop();
    let e = page(vm).dom.element_mut(n).expect("still an element");
    if let Err(t) = done {
        e.custom = CustomState::Failed;
        e.definition = None;
        custom(vm).queues.remove(&n);
        return Err(t);
    }
    e.custom = CustomState::Custom;
    // Forms and selectors find another element there now.
    page(vm).dom.version += 1;
    if custom(vm).defined[at].form_associated {
        let before = page(vm).dom.changes.len();
        crate::internals::joined(vm, n);
        page(vm).dom.changes.truncate(before);
    }
    Ok(())
}

// ---- Telling elements ----

fn enqueue(vm: &mut Vm, n: NodeId, r: Reaction) {
    custom(vm).queues.entry(n).or_default().push_back(r);
    // Whoever changed the tree settles it before it returns, and finds the
    // queue by this.
    page(vm).dom.changes.push(Change::Made(n));
}
fn try_to_upgrade(vm: &mut Vm, n: NodeId) {
    if page(vm)
        .dom
        .element(n)
        .is_some_and(|e| e.custom == CustomState::Custom || e.custom == CustomState::Failed)
    {
        return;
    }
    if let Some(at) = page(vm).dom.definition_of(n) {
        enqueue(vm, n, Reaction::Upgrade(at));
    }
}
fn tell(vm: &mut Vm, n: NodeId, at: usize, what: On, with: With) {
    let calls = &custom(vm).defined[at].calls;
    if what == On::Moved && calls[On::Moved as usize].is_undefined() {
        tell(vm, n, at, On::Disconnected, With::Nothing);
        tell(vm, n, at, On::Connected, With::Nothing);
        return;
    }
    if !calls[what as usize].is_undefined() {
        enqueue(vm, n, Reaction::Call(what, with));
    }
}
fn tell_attribute(
    vm: &mut Vm,
    n: NodeId,
    at: usize,
    what: (LocalName, Option<Text>, Option<Text>, String),
) {
    let observed = &custom(vm).defined[at].observed;
    if observed.iter().any(|o| o.eq_str(&what.0)) {
        let with = With::Attribute(Box::new(what));
        tell(vm, n, at, On::Attribute, with);
    }
}
/// The definition of an element whose constructor is done.
pub fn definition_of(vm: &mut Vm, n: NodeId) -> Option<usize> {
    let e = page(vm).dom.element(n)?;
    if e.custom != CustomState::Custom {
        return None;
    }
    e.definition.map(|i| i as usize)
}
/// Whether an element's class says that it takes part in forms.
pub fn is_form_associated(vm: &mut Vm, n: NodeId) -> bool {
    let Some(e) = page(vm).dom.element(n) else {
        return false;
    };
    let Some(at) = e.definition else { return false };
    let page = page(vm);
    page.part::<Custom>().defined[at as usize].form_associated
}
/// The same for whoever only looks.
pub fn is_in_forms(p: &crate::page::Page, n: NodeId) -> bool {
    let at = p.dom.element(n).and_then(|e| e.definition);
    at.zip(p.part_ref::<Custom>())
        .is_some_and(|(at, c)| c.defined[at as usize].form_associated)
}
/// Whether an element's class has given up `attachInternals`.
pub fn has_no_internals(vm: &mut Vm, at: usize) -> bool {
    custom(vm).defined[at].no_internals
}
/// What forms have to say to a custom element. It is told when the tree
/// settles.
pub enum FormNews {
    Owner(Option<NodeId>),
    Reset,
    Disabled(bool),
    /// The value to go back to, and `restore` or `autocomplete`.
    Restore(Value, &'static str),
}
pub fn tell_of_form(vm: &mut Vm, n: NodeId, news: FormNews) {
    let Some(at) = page(vm).dom.element(n).and_then(|e| e.definition) else {
        return;
    };
    let (what, with) = match news {
        FormNews::Owner(f) => (On::FormAssociated, With::Form(f)),
        FormNews::Reset => (On::FormReset, With::Nothing),
        FormNews::Disabled(yes) => (On::FormDisabled, With::Flag(yes)),
        FormNews::Restore(v, mode) => (On::FormRestore, With::State(v, mode)),
    };
    tell(vm, n, at as usize, what, with);
}

/// Queues what follows from changes, and gives the elements that have
/// something waiting, in the order it came.
pub fn follow(vm: &mut Vm, changes: &[Change]) -> Vec<NodeId> {
    if page(vm).dom.definitions.is_empty() {
        return Vec::new();
    }
    let mut waiting = Vec::new();
    for c in changes {
        match c {
            Change::Made(n) => {
                if custom(vm).queues.contains_key(n) {
                    waiting.push(*n);
                } else if !page(vm).dom.is_free(n.raw()) {
                    try_to_upgrade(vm, *n);
                }
            }
            Change::Connected(top) => each_custom(vm, *top, |vm, n, at| match at {
                Some(at) => tell(vm, n, at, On::Connected, With::Nothing),
                None => try_to_upgrade(vm, n),
            }),
            Change::Disconnected(top, _) => each_custom(vm, *top, |vm, n, at| {
                if let Some(at) = at {
                    tell(vm, n, at, On::Disconnected, With::Nothing);
                }
            }),
            Change::Moved(top, _) if page(vm).dom.node(*top).connected => {
                each_custom(vm, *top, |vm, n, at| {
                    if let Some(at) = at {
                        tell(vm, n, at, On::Moved, With::Nothing);
                    }
                })
            }
            Change::Adopted(top, old) => {
                let new = page(vm).dom.node(*top).doc;
                each_custom(vm, *top, |vm, n, at| {
                    if let Some(at) = at {
                        tell(vm, n, at, On::Adopted, With::Documents(*old, new));
                    }
                })
            }
            Change::Attribute {
                target,
                name,
                ns,
                old,
                new,
            } => {
                if let Some(at) = definition_of(vm, *target) {
                    let what = (name.clone(), old.clone(), new.clone(), ns.to_string());
                    tell_attribute(vm, *target, at, what);
                }
            }
            _ => {}
        }
        crate::internals::follow(vm, c);
        // What was queued just now has left its mark behind the changes.
        for c in std::mem::take(&mut page(vm).dom.changes) {
            match c {
                Change::Made(n) => waiting.push(n),
                _ => unreachable!("only queueing went on"),
            }
        }
    }
    waiting
}
/// Visits the elements below a node that are or may become custom ones, with
/// the definition of those that are.
fn each_custom(vm: &mut Vm, top: NodeId, mut run: impl FnMut(&mut Vm, NodeId, Option<usize>)) {
    let dom = &page(vm).dom;
    let all: Vec<_> = dom
        .composed_subtree(top)
        .filter_map(|n| {
            let e = dom.element(n)?;
            match e.custom {
                CustomState::None | CustomState::Failed => None,
                CustomState::Custom => Some((n, e.definition.map(|i| i as usize))),
                CustomState::Undefined | CustomState::Coming => Some((n, None)),
            }
        })
        .collect();
    for (n, at) in all {
        run(vm, n, at);
    }
}

/// Works off the queues of these elements.
pub fn react(vm: &mut Vm, elements: Vec<NodeId>) -> Res<()> {
    for (i, &n) in elements.iter().enumerate() {
        if vm.ended().is_some() {
            put_off(vm, &elements[i..]);
            return Ok(());
        }
        while let Some(r) = custom(vm).queues.get_mut(&n).and_then(VecDeque::pop_front) {
            let mark = vm.mark();
            let done = match r {
                Reaction::Upgrade(at) => upgrade(vm, n, at),
                Reaction::Call(what, with) => call(vm, n, what, with),
            };
            if let Err(t) = done {
                if t.is_stopped() {
                    put_off(vm, &elements[i..]);
                    return Err(t);
                }
                match page(vm).dom.definition_of(n) {
                    Some(at) => tell_of(vm, at, t.value())?,
                    None => crate::script::report(vm, t.value())?,
                }
            }
            vm.release(mark);
        }
        custom(vm).queues.remove(&n);
    }
    Ok(())
}
/// Leaves the queues of these elements for a turn of their own.
fn put_off(vm: &mut Vm, elements: &[NodeId]) {
    custom(vm).late.extend(elements);
    let run = |vm: &mut Vm, _| {
        let all = std::mem::take(&mut custom(vm).late);
        let keep = page(vm).held.len();
        page(vm).held.extend(&all);
        let done = react(vm, all);
        page(vm).held.truncate(keep);
        done
    };
    crate::task::queue(vm, run, Value::UNDEFINED);
}
fn call(vm: &mut Vm, n: NodeId, what: On, with: With) -> Res<()> {
    let Some(at) = page(vm).dom.element(n).and_then(|e| e.definition) else {
        return Ok(());
    };
    let f = custom(vm).defined[at as usize].calls[what as usize];
    if let With::State(v, _) = with {
        vm.root(v);
    }
    let this = wrap(vm, n);
    let args = match with {
        With::Nothing => Vec::new(),
        With::Attribute(a) => {
            let (name, old, new, ns) = *a;
            let mut args = vec![conv::str(vm, &name)];
            args.push(conv::value_or_null(vm, old.as_ref()));
            args.push(conv::value_or_null(vm, new.as_ref()));
            args.push(if ns.is_empty() {
                Value::NULL
            } else {
                conv::str(vm, &ns)
            });
            args
        }
        With::Documents(a, b) => vec![wrap(vm, a), wrap(vm, b)],
        With::Form(f) => vec![crate::page::wrap_or_null(vm, f)],
        With::Flag(b) => vec![Value::bool(b)],
        With::State(v, mode) => vec![v, conv::str(vm, mode)],
    };
    for &a in &args {
        vm.root(a);
    }
    match vm.call(f, this, &args) {
        Err(t) if !t.is_stopped() => crate::script::report_of(vm, f, t.value())?,
        r => _ = r?,
    }
    crate::script::checkpoint(vm)
}

// ---- The parser ----

/// The parser has come past the start tag of a custom element. The element
/// stands in its place already, so it is taken out again for as long as its
/// constructor runs, which must find it without a parent and without
/// attributes.
pub fn from_parser(vm: &mut Vm, read: NodeId, n: NodeId) -> Res<()> {
    let dom = &mut page(vm).dom;
    // What it took to put it there never happened.
    let mut changes = std::mem::take(&mut dom.changes);
    changes.retain(|c| match c {
        Change::Made(m) => *m != n,
        Change::Connected(m) => *m != n,
        Change::Children { added, .. } => added[..] != [n],
        _ => true,
    });
    let place = dom.parent(n).map(|p| (p, dom.next(n)));
    dom.remove(n);
    dom.changes = changes;
    let attrs = match dom.element_mut(n) {
        Some(e) => std::mem::take(&mut e.attrs),
        None => return Ok(()),
    };
    // All that was read before it: scripts wait for a sheet among that.
    let mut done = crate::css::sheets::from_parser(vm);
    let keep = page(vm).held.len();
    page(vm).held.push(n);
    page(vm).held.extend(place.map(|p| p.0));
    page(vm).held.extend(place.and_then(|p| p.1));
    // What is read for one document may go into another.
    let docs = [read, page(vm).dom.node(n).doc];
    let shut = &mut page(vm).part::<crate::reader::Readers>().no_writing;
    let before = shut.len();
    shut.extend(docs);
    done = done.and(crate::script::checkpoint(vm));
    done = done.and(construct_parsed(vm, n));
    let dom = &mut page(vm).dom;
    for a in attrs {
        dom.set_attr_named(n, a.name, a.value);
    }
    done = done.and(crate::changes::settle(vm));
    page(vm)
        .part::<crate::reader::Readers>()
        .no_writing
        .truncate(before);
    let dom = &mut page(vm).dom;
    if let Some((parent, next)) = place {
        // The constructor may have moved what stood behind.
        let next = next.filter(|&x| dom.parent(x) == Some(parent));
        // Nor may it have put that into the element.
        if dom.parent(n).is_none() && !dom.holds(n, parent) {
            dom.insert(n, parent, next);
        }
    }
    done = done.and(crate::changes::settle(vm));
    page(vm).held.truncate(keep);
    done
}
fn construct_parsed(vm: &mut Vm, n: NodeId) -> Res<()> {
    let dom = &page(vm).dom;
    let Some(at) = dom.definition_of(n) else {
        return Ok(());
    };
    let doc = dom.node(n).doc;
    let e = dom.element(n).expect("it has a definition");
    let (name, registry) = (e.name.clone(), e.registry);
    if dom.definitions[at].name != dom.definitions[at].local {
        if let Err(t) = upgrade(vm, n, at) {
            if t.is_stopped() {
                return Err(t);
            }
            tell_of(vm, at, t.value())?;
        }
        return react(vm, vec![n]);
    }
    custom(vm).prepared = Some((at, n));
    let made = construct_new(vm, doc, &name, registry, at);
    custom(vm).prepared = None;
    let mut done = Ok(());
    let v = match made {
        Ok(v) => v,
        Err(t) => {
            done = match t.is_stopped() {
                true => Err(t),
                false => tell_of(vm, at, t.value()),
            };
            vm.root(t.value());
            failed(vm, doc, name, registry)
        }
    };
    let other = as_node(vm, v).expect("checked");
    if other != n {
        // The parser goes on with the node it knows, which becomes the one the
        // script has.
        crate::page::exchange(vm, n, other);
    }
    done
}
