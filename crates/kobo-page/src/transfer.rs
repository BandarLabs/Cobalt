//! What events carry besides numbers and words: fingers on the screen, and the
//! data of a drag or a paste.

use crate::conv;
use crate::event::Target;
use crate::idl::{illegal_this, need, op, ro, rw, same, Interface, INTERFACE};
use crate::kinds::{convert, missing, Ty};
use crate::page::{page, wrap};
use kobo_dom::{NodeId, Text};
use kobo_js::atom::Atom;
use kobo_js::data::{HostData, Kind};
use kobo_js::shape::attr;
use kobo_js::{Call, Marker, Obj, Res, Value, Vm};
use std::any::Any;

macro_rules! host_data {
    ($t:ty, $($trace:item)?) => {
        impl HostData for $t {
            fn as_any(&self) -> &dyn Any {
                self
            }
            fn as_any_mut(&mut self) -> &mut dyn Any {
                self
            }
            $($trace)?
        }
    };
}

// ---- Fingers ----

/// The members of `TouchInit` by name, as the values of the attributes.
struct Touch {
    fields: Vec<(Atom, Value)>,
    /// What a finger of the browser's own touched, and the host on the page
    /// that it is in the tree of. Each listener sees as much as it may.
    on: Option<(NodeId, Option<NodeId>)>,
}
host_data!(
    Touch,
    fn trace(&self, m: &mut Marker) {
        for v in &self.fields {
            m.value(v.1);
        }
    }
);

const TOUCH_FIELDS: &[(&str, Ty)] = &[
    ("altitudeAngle", Ty::Float),
    ("azimuthAngle", Ty::Float),
    ("clientX", Ty::Double),
    ("clientY", Ty::Double),
    ("force", Ty::Float),
    ("identifier", Ty::Long),
    ("pageX", Ty::Double),
    ("pageY", Ty::Double),
    ("radiusX", Ty::Float),
    ("radiusY", Ty::Float),
    ("rotationAngle", Ty::Float),
    ("screenX", Ty::Double),
    ("screenY", Ty::Double),
    ("target", Ty::Target),
    ("touchType", Ty::Text),
];

pub static TOUCH: Interface = Interface {
    name: "Touch",
    make: Some((1, make_touch)),
    later: Some(|vm, _, proto| {
        for (name, _) in TOUCH_FIELDS {
            let key = vm.intern(name);
            let label = vm.intern(&format!("get {name}"));
            let get = vm.new_native_data(label, 0, touch_field, key.0);
            let pair = vm.heap.pair(get.into(), Value::UNDEFINED);
            vm.put_new(proto, key, pair, attr::E | attr::C | attr::ACCESSOR);
        }
    }),
    ..INTERFACE
};
fn make_touch(vm: &mut Vm, c: &Call) -> Res<Value> {
    if !c.is_construct() {
        return Err(vm.type_error("Constructor Touch requires 'new'"));
    }
    need(vm, c, 1)?;
    let init = c.arg(vm, 0);
    let mut fields = Vec::new();
    for &(name, ty) in TOUCH_FIELDS {
        let v = conv::member(vm, init, name)?;
        let v = match (name, v) {
            // It is one of the page's own objects, but nothing listens there.
            ("target", Some(v)) if conv::is_a(vm, v, "Location") => {
                return Err(vm.type_error("That is no target of events."))
            }
            ("identifier" | "target", None) => {
                return Err(vm.type_error("A touch needs an identifier and a target."))
            }
            ("target", Some(v)) if v.is_null() => {
                return Err(vm.type_error("The target of a touch cannot be null."))
            }
            ("touchType", None) => vm.new_str("direct"),
            ("touchType", Some(v)) => {
                let t = vm.to_text(v)?;
                if t != "direct" && t != "stylus" {
                    return Err(vm.type_error("There is no such type of touch."));
                }
                vm.new_str(&t)
            }
            (_, Some(v)) => convert(vm, ty, v)?,
            (_, None) => missing(vm, ty)?,
        };
        vm.root(v);
        fields.push((vm.intern(name), v));
    }
    let proto = page(vm).proto_for(c, &TOUCH).resolve(vm)?;
    Ok(vm
        .new_with(proto, Kind::host(Touch { fields, on: None }))
        .into())
}
/// A finger of the browser's own making.
pub fn new_touch(
    vm: &mut Vm,
    on: (NodeId, Option<NodeId>),
    id: i32,
    at: (f64, f64),
    page_at: (f64, f64),
) -> Obj {
    let proto = crate::idl::install(vm, &TOUCH);
    let mut fields = Vec::new();
    for &(name, ty) in TOUCH_FIELDS {
        let v = match name {
            "identifier" => Value::int(id),
            "target" => wrap(vm, on.0),
            "clientX" | "screenX" => Value::num(at.0),
            "clientY" | "screenY" => Value::num(at.1),
            "pageX" => Value::num(page_at.0),
            "pageY" => Value::num(page_at.1),
            "radiusX" | "radiusY" | "force" => Value::int(1),
            "touchType" => vm.new_str("direct"),
            _ => missing(vm, ty).unwrap_or(Value::ZERO),
        };
        vm.root(v);
        fields.push((vm.intern(name), v));
    }
    let o = vm.new_with(
        proto,
        Kind::host(Touch {
            fields,
            on: Some(on),
        }),
    );
    vm.root(o.into());
    page(vm).hold(o, move |v| {
        v.extend([Some(on.0), on.1].into_iter().flatten())
    });
    o
}
/// What was touched as far as whoever is told of it may see. A piece of a tree
/// of its own that was taken out of it would show what that is made of.
fn touched(vm: &mut Vm, (n, host): (NodeId, Option<NodeId>)) -> Value {
    let Some(host) = host else { return wrap(vm, n) };
    let to = crate::event::listener(vm);
    let dom = &page(vm).dom;
    let seen = match crate::event::retarget(dom, Target::Node(n), to) {
        Target::Node(seen) if dom.node(seen).connected => seen,
        _ => host,
    };
    wrap(vm, seen)
}
fn touch_field(vm: &mut Vm, c: &Call) -> Res<Value> {
    let target = vm.intern("target");
    match vm.host_data::<Touch>(c.this) {
        Some(&Touch { on: Some(on), .. }) if Atom(c.data) == target => Ok(touched(vm, on)),
        Some(t) => {
            let found = t.fields.iter().find(|f| f.0 == Atom(c.data));
            Ok(found.map_or(Value::UNDEFINED, |f| f.1))
        }
        None => illegal_this(vm),
    }
}

/// A list that is written once. Its elements are plain properties besides, so
/// that reading them needs nothing special.
struct Fixed(Vec<Value>);
host_data!(
    Fixed,
    fn trace(&self, m: &mut Marker) {
        m.values(&self.0);
    }
);
pub static TOUCH_LIST: Interface = Interface {
    name: "TouchList",
    attrs: &[ro("length", |vm, c| match vm.host_data::<Fixed>(c.this) {
        Some(l) => Ok(Value::from_usize(l.0.len())),
        None => illegal_this(vm),
    })],
    methods: &[op("item", 1, |vm, c| {
        if vm.host_data::<Fixed>(c.this).is_none() {
            return illegal_this(vm);
        }
        need(vm, c, 1)?;
        let i = c.arg(vm, 0);
        let i = vm.to_uint32(i)? as usize;
        let l = vm.host_data::<Fixed>(c.this);
        Ok(l.and_then(|l| l.0.get(i).copied()).unwrap_or(Value::NULL))
    })],
    later: Some(|vm, i, proto| {
        crate::lists::iterable_values(vm, i, proto);
    }),
    ..INTERFACE
};
pub fn touch_list(vm: &mut Vm, list: Vec<Value>) -> Value {
    let proto = crate::idl::install(vm, &TOUCH_LIST);
    let o = vm.new_with(proto, Kind::host(Fixed(list.clone())));
    vm.root(o.into());
    for (i, v) in list.into_iter().enumerate() {
        vm.put_new(o, Atom::from_index(i as u32), v, attr::E | attr::C);
    }
    o.into()
}

// ---- Dragging and pasting ----

struct Item {
    /// Tells an item apart from one that took its place.
    id: u32,
    kind: Text,
    data: What,
}
impl Item {
    fn copy(&self) -> Item {
        Item {
            id: self.id,
            kind: self.kind.clone(),
            data: self.data.clone(),
        }
    }
}
#[derive(Clone)]
enum What {
    Text(Text),
    File(Value),
}
struct Transfer {
    items: Vec<Item>,
    next: u32,
    drop_effect: &'static str,
    effect_allowed: &'static str,
    hands: Hands,
    /// The list of its files, once a script has asked for it.
    files: Option<Obj>,
}
/// What a script may do with the data.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Hands {
    /// Put something in, as the script that made it or one that hears of a
    /// drag's beginning may.
    Free,
    Reading,
    /// See of what kinds it is, while it is carried over a page.
    Closed,
    /// Nothing any more: its event is over.
    Gone,
}
impl Transfer {
    fn is_open(&self) -> bool {
        self.hands == Hands::Free
    }
    fn can_be_read(&self) -> bool {
        matches!(self.hands, Hands::Free | Hands::Reading)
    }
}
host_data!(
    Transfer,
    fn trace(&self, m: &mut Marker) {
        if let Some(o) = self.files {
            m.object(o);
        }
        for i in &self.items {
            if let What::File(v) = i.data {
                m.value(v);
            }
        }
    }
);
/// The `items` of a `DataTransfer`.
struct Items(Obj);
host_data!(
    Items,
    fn trace(&self, m: &mut Marker) {
        m.object(self.0);
    }
);
struct ItemRef(Obj, u32);
host_data!(
    ItemRef,
    fn trace(&self, m: &mut Marker) {
        m.object(self.0);
    }
);

const DROP_EFFECTS: &[&str] = &["none", "copy", "link", "move"];
const EFFECTS_ALLOWED: &[&str] = &[
    "none",
    "copy",
    "copyLink",
    "copyMove",
    "link",
    "linkMove",
    "move",
    "all",
    "uninitialized",
];

pub static DATA_TRANSFER: Interface = Interface {
    name: "DataTransfer",
    make: Some((0, make_transfer)),
    attrs: &[
        rw("dropEffect", effect, set_effect).with(0),
        rw("effectAllowed", effect, set_effect).with(1),
        ro("items", items),
        ro("types", types),
        ro("files", files),
    ],
    methods: &[
        op("setDragImage", 3, |vm, c| {
            this_transfer(vm, c)?;
            need(vm, c, 3)?;
            let v = c.arg(vm, 0);
            conv::element(vm, v)?;
            Ok(Value::UNDEFINED)
        }),
        op("getData", 1, get_data),
        op("setData", 2, set_data),
        op("clearData", 0, clear_data),
    ],
    ..INTERFACE
};
pub static ITEM_LIST: Interface = Interface {
    name: "DataTransferItemList",
    attrs: &[ro("length", |vm, c| {
        let t = this_items(vm, c)?;
        Ok(Value::from_usize(transfer(vm, t).items.len()))
    })],
    methods: &[
        op("add", 1, add_item),
        op("remove", 1, remove_item),
        op("clear", 0, |vm, c| {
            let t = this_items(vm, c)?;
            if transfer(vm, t).is_open() && !transfer(vm, t).items.is_empty() {
                transfer(vm, t).items.clear();
                changed(vm, t)?;
            }
            Ok(Value::UNDEFINED)
        }),
    ],
    later: Some(|vm, i, proto| {
        crate::lists::iterable_values(vm, i, proto);
    }),
    ..INTERFACE
};
pub static ITEM: Interface = Interface {
    name: "DataTransferItem",
    attrs: &[ro("kind", item_info).with(0), ro("type", item_info).with(1)],
    methods: &[
        op("getAsString", 1, |vm, c| {
            let found = this_item(vm, c)?;
            need(vm, c, 1)?;
            let f = c.arg(vm, 0);
            if f.is_nullish() {
                return Ok(Value::UNDEFINED);
            }
            let f = conv::callback(vm, f)?;
            if let Some((_, What::Text(t))) = found.filter(|_| is_readable(vm, c)) {
                let v = conv::value(vm, &t);
                let pair = vm.new_array(vec![f, v]);
                crate::task::queue(
                    vm,
                    |vm, pair| {
                        let pair = vm.list_from(pair)?;
                        crate::task::call_back(vm, pair[0], &pair[1..])
                    },
                    pair.into(),
                );
            }
            Ok(Value::UNDEFINED)
        }),
        op("getAsFile", 0, |vm, c| {
            Ok(match this_item(vm, c)?.filter(|_| is_readable(vm, c)) {
                Some((_, What::File(v))) => v,
                _ => Value::NULL,
            })
        }),
    ],
    ..INTERFACE
};

pub fn install(vm: &mut Vm) {
    for i in [&TOUCH, &TOUCH_LIST, &DATA_TRANSFER, &ITEM_LIST, &ITEM] {
        crate::idl::install(vm, i);
    }
}

fn make_transfer(vm: &mut Vm, c: &Call) -> Res<Value> {
    if !c.is_construct() {
        return Err(vm.type_error("Constructor DataTransfer requires 'new'"));
    }
    let proto = page(vm).proto_for(c, &DATA_TRANSFER).resolve(vm)?;
    Ok(new_with(vm, proto, Hands::Free).into())
}
fn new_with(vm: &mut Vm, proto: Obj, hands: Hands) -> Obj {
    let t = Transfer {
        items: Vec::new(),
        next: 0,
        drop_effect: "none",
        effect_allowed: match hands {
            Hands::Free => "none",
            _ => "uninitialized",
        },
        hands,
        files: None,
    };
    let o = vm.new_with(proto, Kind::host(t));
    vm.root(o.into());
    o
}
/// What a script is handed when something is copied: it may put things in.
pub fn empty(vm: &mut Vm) -> Obj {
    let proto = crate::idl::install(vm, &DATA_TRANSFER);
    new_with(vm, proto, Hands::Free)
}
/// The text of a kind that a script put in, such as `text/plain`.
pub fn text_in(vm: &mut Vm, o: Obj, kind: &str) -> Option<Text> {
    let items = &transfer(vm, o).items;
    items.iter().find_map(|i| match &i.data {
        What::Text(t) if i.kind.eq_str(kind) => Some(t.clone()),
        _ => None,
    })
}
/// What a script is handed for a paste or a drop of some text.
pub fn with_text(vm: &mut Vm, text: &Text, html: Option<&Text>) -> Obj {
    let proto = crate::idl::install(vm, &DATA_TRANSFER);
    let o = new_with(vm, proto, Hands::Reading);
    let t = transfer(vm, o);
    let kinds = [("text/plain", Some(text)), ("text/html", html)];
    for (kind, text) in kinds {
        let Some(text) = text else { continue };
        t.items.push(Item {
            id: t.next,
            kind: kind.into(),
            data: What::Text(text.clone()),
        });
        t.next += 1;
    }
    o
}

/// The data of something that is about to be carried off, with the address when
/// it is a link or picture.
pub fn load(vm: &mut Vm, address: Option<&str>) -> Obj {
    let proto = crate::idl::install(vm, &DATA_TRANSFER);
    let o = new_with(vm, proto, Hands::Reading);
    if let Some(a) = address {
        let t = transfer(vm, o);
        t.next = 1;
        t.items.push(Item {
            id: 0,
            kind: "text/uri-list".into(),
            data: What::Text(a.into()),
        });
    }
    o
}
/// What one event of it hands to scripts.
pub fn lend(vm: &mut Vm, from: Obj, hands: Hands, effect: &'static str) -> Obj {
    let proto = crate::idl::install(vm, &DATA_TRANSFER);
    let o = new_with(vm, proto, hands);
    let t = transfer(vm, from);
    let all: Vec<Item> = t.items.iter().map(Item::copy).collect();
    let (next, allowed) = (t.next, t.effect_allowed);
    let t = transfer(vm, o);
    (t.items, t.next) = (all, next);
    (t.drop_effect, t.effect_allowed) = (effect, allowed);
    o
}
/// The event is over: what scripts put in is kept, and what they hold of it is
/// empty from now on. Gives the effect they wished for.
pub fn take_back(vm: &mut Vm, o: Obj, to: Obj, hands: Hands) -> &'static str {
    let t = transfer(vm, o);
    let items = std::mem::take(&mut t.items);
    t.hands = Hands::Gone;
    let (next, wish, allowed) = (t.next, t.drop_effect, t.effect_allowed);
    if hands == Hands::Free {
        let t = transfer(vm, to);
        (t.items, t.next, t.effect_allowed) = (items, next, allowed);
    }
    // What a script holds of a list shows its items as properties.
    let _ = changed(vm, o);
    wish
}
pub fn allowed(vm: &mut Vm, o: Obj) -> &'static str {
    transfer(vm, o).effect_allowed
}

/// The state of an object that is known to be a `DataTransfer`.
fn transfer(vm: &mut Vm, o: Obj) -> &mut Transfer {
    vm.host_data_mut(o.into()).expect("checked by its caller")
}
fn this_transfer(vm: &mut Vm, c: &Call) -> Res<Obj> {
    match (vm.host_data::<Transfer>(c.this), c.this.as_object()) {
        (Some(_), Some(o)) => Ok(o),
        _ => illegal_this(vm),
    }
}
fn this_items(vm: &mut Vm, c: &Call) -> Res<Obj> {
    match vm.host_data::<Items>(c.this) {
        Some(i) => Ok(i.0),
        None => illegal_this(vm),
    }
}
/// What an item holds, unless it has been taken out of its list.
fn this_item(vm: &mut Vm, c: &Call) -> Res<Option<(Text, What)>> {
    let Some(&ItemRef(o, id)) = vm.host_data::<ItemRef>(c.this) else {
        return illegal_this(vm);
    };
    let t = transfer(vm, o);
    let found = t.items.iter().find(|i| i.id == id);
    Ok(found.map(|i| (i.kind.clone(), i.data.clone())))
}

fn is_readable(vm: &mut Vm, c: &Call) -> bool {
    let of = vm.host_data::<ItemRef>(c.this).map(|i| i.0);
    of.is_some_and(|o| transfer(vm, o).can_be_read())
}

fn effect(vm: &mut Vm, c: &Call) -> Res<Value> {
    let o = this_transfer(vm, c)?;
    let t = transfer(vm, o);
    let s = if c.data == 0 {
        t.drop_effect
    } else {
        t.effect_allowed
    };
    Ok(vm.new_str(s))
}
fn set_effect(vm: &mut Vm, c: &Call) -> Res<Value> {
    let o = this_transfer(vm, c)?;
    let v = c.arg(vm, 0);
    let v = vm.to_text(v)?;
    let known = if c.data == 0 {
        DROP_EFFECTS
    } else {
        EFFECTS_ALLOWED
    };
    if let Some(s) = known.iter().find(|s| **s == v) {
        let t = transfer(vm, o);
        if c.data == 0 {
            t.drop_effect = s;
        } else if t.is_open() {
            t.effect_allowed = s;
        }
    }
    Ok(Value::UNDEFINED)
}

/// The names of old that `getData` and its like still take.
fn format(vm: &mut Vm, v: Value) -> Res<Text> {
    let f = conv::text(vm, v)?.to_ascii_lower();
    Ok(match &*f.to_str() {
        "text" => "text/plain".into(),
        "url" => "text/uri-list".into(),
        _ => f,
    })
}
fn get_data(vm: &mut Vm, c: &Call) -> Res<Value> {
    let o = this_transfer(vm, c)?;
    need(vm, c, 1)?;
    let v = c.arg(vm, 0);
    let url = vm.to_text(v)?.eq_ignore_ascii_case("url");
    let f = format(vm, v)?;
    let t = transfer(vm, o);
    let all: &[Item] = if t.can_be_read() { &t.items } else { &[] };
    let found = all.iter().find_map(|i| match &i.data {
        What::Text(t) if i.kind == f => Some(t.clone()),
        _ => None,
    });
    let mut t = found.unwrap_or_default();
    if url {
        // The first address of the list, whose lines may be comments.
        let s = t.to_str();
        let first = s.lines().find(|l| !l.starts_with('#')).unwrap_or("");
        t = first.into();
    }
    Ok(conv::value(vm, &t))
}
fn set_data(vm: &mut Vm, c: &Call) -> Res<Value> {
    let o = this_transfer(vm, c)?;
    need(vm, c, 2)?;
    let (f, v) = (c.arg(vm, 0), c.arg(vm, 1));
    let f = format(vm, f)?;
    let data = conv::text(vm, v)?;
    let t = transfer(vm, o);
    if t.is_open() {
        t.items
            .retain(|i| !(matches!(i.data, What::Text(_)) && i.kind == f));
        t.next += 1;
        t.items.push(Item {
            id: t.next,
            kind: f,
            data: What::Text(data),
        });
        changed(vm, o)?;
    }
    Ok(Value::UNDEFINED)
}
fn clear_data(vm: &mut Vm, c: &Call) -> Res<Value> {
    let o = this_transfer(vm, c)?;
    let f = c.arg(vm, 0);
    let f = if f.is_undefined() {
        None
    } else {
        Some(format(vm, f)?)
    };
    let t = transfer(vm, o);
    if t.is_open() {
        let had = t.items.len();
        t.items.retain(|i| match (&i.data, &f) {
            (What::File(_), _) => true,
            (What::Text(_), Some(f)) => i.kind != *f,
            (What::Text(_), None) => false,
        });
        // A script may compare the list of types with the one it had.
        if t.items.len() != had {
            changed(vm, o)?;
        }
    }
    Ok(Value::UNDEFINED)
}
fn types(vm: &mut Vm, c: &Call) -> Res<Value> {
    let o = this_transfer(vm, c)?;
    let t = transfer(vm, o);
    let mut names: Vec<Text> = Vec::new();
    let mut has_file = false;
    for i in &t.items {
        match i.data {
            What::Text(_) => names.push(i.kind.clone()),
            What::File(_) => has_file = true,
        }
    }
    if has_file {
        names.push("Files".into());
    }
    // The same list as long as it says the same.
    let slot = page(vm).slots.slot_b;
    if let Some(old) = vm.own_data(o, slot) {
        let had = vm.list_from(old)?;
        let mut same = had.len() == names.len();
        for (v, n) in had.into_iter().zip(&names) {
            same = same && conv::text(vm, v)? == *n;
        }
        if same {
            return Ok(old);
        }
    }
    let values = names.iter().map(|n| conv::value(vm, n)).collect();
    let list = conv::frozen(vm, values)?;
    vm.root(list);
    vm.delete(o, slot)?;
    vm.put_new(o, slot, list, attr::HIDDEN);
    Ok(list)
}
fn files(vm: &mut Vm, c: &Call) -> Res<Value> {
    let o = this_transfer(vm, c)?;
    if let Some(list) = transfer(vm, o).files {
        return Ok(list.into());
    }
    let list = crate::blob::new_file_list(vm, Vec::new());
    transfer(vm, o).files = Some(list);
    show_files(vm, o);
    Ok(list.into())
}
/// Something was put in or taken out, which shows in what scripts already hold
/// of it.
fn changed(vm: &mut Vm, o: Obj) -> Res<()> {
    let slot = page(vm).slots.slot_b;
    vm.delete(o, slot)?;
    show_files(vm, o);
    show_items(vm, o)
}
fn show_files(vm: &mut Vm, o: Obj) {
    let t = transfer(vm, o);
    let Some(list) = t.files else { return };
    let all: &[Item] = if t.can_be_read() { &t.items } else { &[] };
    let files = all.iter().filter_map(|i| match i.data {
        What::File(v) => v.as_object(),
        What::Text(_) => None,
    });
    let files = files.collect();
    crate::blob::fill_list(vm, list, files);
}

fn items(vm: &mut Vm, c: &Call) -> Res<Value> {
    let o = this_transfer(vm, c)?;
    let slot = page(vm).slots.slot_a;
    let list = same(vm, o, slot, |vm| {
        let proto = crate::idl::install(vm, &ITEM_LIST);
        Ok(vm.new_with(proto, Kind::host(Items(o))).into())
    })?;
    show_items(vm, o)?;
    Ok(list)
}
/// Brings the numbered properties of the list a script holds up to date. An
/// item that stays keeps its object.
fn show_items(vm: &mut Vm, o: Obj) -> Res<()> {
    let slot = page(vm).slots.slot_a;
    let Some(list) = vm.own_data(o, slot).and_then(Value::as_object) else {
        return Ok(());
    };
    let ids: Vec<u32> = transfer(vm, o).items.iter().map(|i| i.id).collect();
    let mut old = Vec::new();
    loop {
        let v = vm.get(list, Atom::from_index(old.len() as u32))?;
        if v.is_undefined() {
            break;
        }
        vm.root(v);
        let id = vm.host_data::<ItemRef>(v).map(|i| i.1);
        old.push((id, v));
    }
    for i in (0..old.len()).rev() {
        vm.delete(list, Atom::from_index(i as u32))?;
    }
    for (at, id) in ids.into_iter().enumerate() {
        let v = match old.iter().find(|x| x.0 == Some(id)) {
            Some(x) => x.1,
            None => {
                let proto = crate::idl::install(vm, &ITEM);
                let made = vm.new_with(proto, Kind::host(ItemRef(o, id)));
                vm.root(made.into())
            }
        };
        vm.put_new(list, Atom::from_index(at as u32), v, attr::E | attr::C);
    }
    Ok(())
}
fn add_item(vm: &mut Vm, c: &Call) -> Res<Value> {
    let o = this_items(vm, c)?;
    need(vm, c, 1)?;
    let (v, kind) = (c.arg(vm, 0), c.arg(vm, 1));
    let (kind, data) = if conv::is_a(vm, v, "File") {
        let key = vm.intern("type");
        let kind = vm.get_v(v, key)?;
        (conv::text(vm, kind)?, What::File(v))
    } else {
        need(vm, c, 2)?;
        let text = conv::text(vm, v)?;
        (conv::text(vm, kind)?.to_ascii_lower(), What::Text(text))
    };
    let t = transfer(vm, o);
    if !t.is_open() {
        return Ok(Value::NULL);
    }
    let is_text = matches!(data, What::Text(_));
    if is_text
        && t.items
            .iter()
            .any(|i| matches!(i.data, What::Text(_)) && i.kind == kind)
    {
        return Err(crate::error::dom_error(
            vm,
            "NotSupportedError",
            "There is text of this type already.",
        ));
    }
    t.next += 1;
    t.items.push(Item {
        id: t.next,
        kind,
        data,
    });
    let last = t.items.len() as u32 - 1;
    changed(vm, o)?;
    let Some(list) = c.this.as_object() else {
        return Ok(Value::NULL);
    };
    vm.get(list, Atom::from_index(last))
}
fn remove_item(vm: &mut Vm, c: &Call) -> Res<Value> {
    let o = this_items(vm, c)?;
    need(vm, c, 1)?;
    let i = c.arg(vm, 0);
    let i = vm.to_uint32(i)? as usize;
    let t = transfer(vm, o);
    if !t.is_open() {
        return Err(crate::error::dom_error(
            vm,
            "InvalidStateError",
            "The data can only be read.",
        ));
    }
    if i < t.items.len() {
        t.items.remove(i);
        changed(vm, o)?;
    }
    Ok(Value::UNDEFINED)
}
fn item_info(vm: &mut Vm, c: &Call) -> Res<Value> {
    Ok(match this_item(vm, c)? {
        None => vm.new_str(""),
        Some((_, What::Text(_))) if c.data == 0 => vm.new_str("string"),
        Some((_, What::File(_))) if c.data == 0 => vm.new_str("file"),
        Some((kind, _)) => conv::value(vm, &kind),
    })
}
