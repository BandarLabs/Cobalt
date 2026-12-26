//! What events carry besides numbers and words: fingers on the screen, and the
//! data of a drag or a paste.

use crate::conv;
use crate::event::Target;
use crate::idl::{illegal_this, need, op, ro, rw, same, Interface, INTERFACE};
use crate::kinds::{convert, missing, Ty};
use crate::page::page;
use kobo_dom::Text;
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
struct Touch(Vec<(Atom, Value)>);
host_data!(
    Touch,
    fn trace(&self, m: &mut Marker) {
        for v in &self.0 {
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
    Ok(vm.new_with(proto, Kind::host(Touch(fields))).into())
}
/// A finger of the browser's own making.
pub fn new_touch(vm: &mut Vm, target: Target, id: i32, at: (f64, f64), page_at: (f64, f64)) -> Obj {
    let proto = crate::idl::install(vm, &TOUCH);
    let mut fields = Vec::new();
    for &(name, ty) in TOUCH_FIELDS {
        let v = match name {
            "identifier" => Value::int(id),
            "target" => target.value(vm),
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
    let o = vm.new_with(proto, Kind::host(Touch(fields)));
    vm.root(o.into());
    o
}
fn touch_field(vm: &mut Vm, c: &Call) -> Res<Value> {
    match vm.host_data::<Touch>(c.this) {
        Some(t) => {
            let found = t.0.iter().find(|f| f.0 == Atom(c.data));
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
    /// Only the script that made it, or one that hears of a drag's beginning,
    /// may put something in.
    open: bool,
}
host_data!(
    Transfer,
    fn trace(&self, m: &mut Marker) {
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
            if transfer(vm, t).open {
                transfer(vm, t).items.clear();
                show_items(vm, t)?;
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
            if let Some((_, What::Text(t))) = found {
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
            Ok(match this_item(vm, c)? {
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
    Ok(new_with(vm, proto, true).into())
}
fn new_with(vm: &mut Vm, proto: Obj, open: bool) -> Obj {
    let t = Transfer {
        items: Vec::new(),
        next: 0,
        drop_effect: "none",
        effect_allowed: if open { "none" } else { "uninitialized" },
        open,
    };
    let o = vm.new_with(proto, Kind::host(t));
    vm.root(o.into());
    o
}
/// What a script is handed when something is copied: it may put things in.
pub fn empty(vm: &mut Vm) -> Obj {
    let proto = crate::idl::install(vm, &DATA_TRANSFER);
    new_with(vm, proto, true)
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
    let o = new_with(vm, proto, false);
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
        } else if t.open {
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
    let found = transfer(vm, o).items.iter().find_map(|i| match &i.data {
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
    if t.open {
        t.items
            .retain(|i| !(matches!(i.data, What::Text(_)) && i.kind == f));
        t.next += 1;
        t.items.push(Item {
            id: t.next,
            kind: f,
            data: What::Text(data),
        });
        show_items(vm, o)?;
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
    if t.open {
        t.items.retain(|i| match (&i.data, &f) {
            (What::File(_), _) => true,
            (What::Text(_), Some(f)) => i.kind != *f,
            (What::Text(_), None) => false,
        });
        show_items(vm, o)?;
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
    let files = transfer(vm, o).items.iter().filter_map(|i| match i.data {
        What::File(v) => v.as_object(),
        What::Text(_) => None,
    });
    let files = files.collect();
    Ok(crate::blob::new_file_list(vm, files).into())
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
    while let Some(v) = vm.own_data(list, Atom::from_index(old.len() as u32)) {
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
    if !t.open {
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
    show_items(vm, o)?;
    let list = c.this.as_object();
    Ok(list
        .and_then(|l| vm.own_data(l, Atom::from_index(last)))
        .unwrap_or(Value::NULL))
}
fn remove_item(vm: &mut Vm, c: &Call) -> Res<Value> {
    let o = this_items(vm, c)?;
    need(vm, c, 1)?;
    let i = c.arg(vm, 0);
    let i = vm.to_uint32(i)? as usize;
    let t = transfer(vm, o);
    if !t.open {
        return Err(crate::error::dom_error(
            vm,
            "InvalidStateError",
            "The data can only be read.",
        ));
    }
    if i < t.items.len() {
        t.items.remove(i);
        show_items(vm, o)?;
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
