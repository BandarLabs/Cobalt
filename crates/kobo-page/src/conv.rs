//! Turns script values into what the standards ask for, and back.

use crate::page::page;
use kobo_dom::{NodeId, Text};
use kobo_js::atom::View;
use kobo_js::{Call, Obj, Res, Value, Vm};

/// `DOMString`
pub fn text(vm: &mut Vm, v: Value) -> Res<Text> {
    let s = vm.to_string(v)?;
    let size = vm.heap.view(s).len();
    if size > 1 << 20 {
        // Whoever wants it makes copies of it, one in another encoding and
        // one that stays, and there has to be room for all of them.
        vm.root(s.into());
        vm.reserve(size * 3)?;
    }
    Ok(match vm.heap.view(s) {
        View::Latin1(b) => Text::from_latin1(b),
        View::Wide(u) => Text::from_units(u.to_vec()),
    })
}
/// `USVString`
pub fn usv(vm: &mut Vm, v: Value) -> Res<Text> {
    Ok(text(vm, v)?.well_formed())
}
/// `DOMString?`
pub fn text_or_null(vm: &mut Vm, v: Value) -> Res<Option<Text>> {
    if v.is_nullish() {
        return Ok(None);
    }
    text(vm, v).map(Some)
}
/// `[LegacyNullToEmptyString] DOMString`
pub fn text_null_empty(vm: &mut Vm, v: Value) -> Res<Text> {
    if v.is_null() {
        return Ok(Text::new());
    }
    text(vm, v)
}
pub fn value(vm: &mut Vm, t: &Text) -> Value {
    match t {
        Text::Latin1(s) => vm.new_latin1(s.clone()),
        Text::Wide(s) => vm.new_units(s.clone()),
    }
}
pub fn value_or_null(vm: &mut Vm, t: Option<&Text>) -> Value {
    t.map_or(Value::NULL, |t| value(vm, t))
}
/// `UTF-8 decode`: a mark at the start is not part of the text.
pub fn from_utf8(bytes: &[u8]) -> Text {
    let bytes = bytes.strip_prefix(b"\xef\xbb\xbf").unwrap_or(bytes);
    if bytes.is_ascii() {
        return Text::from_latin1(bytes);
    }
    let s = String::from_utf8_lossy(bytes);
    Text::from_units(s.encode_utf16().collect())
}
pub fn str(vm: &mut Vm, s: &str) -> Value {
    vm.new_str(s)
}

/// The integer types: the number wrapped into so many bits.
pub fn long(vm: &mut Vm, v: Value) -> Res<i32> {
    vm.to_int32(v)
}
pub fn unsigned_long(vm: &mut Vm, v: Value) -> Res<u32> {
    vm.to_uint32(v)
}
pub fn unsigned_short(vm: &mut Vm, v: Value) -> Res<u16> {
    Ok(vm.to_uint32(v)? as u16)
}
/// `double`, which refuses what is not finite.
pub fn double(vm: &mut Vm, v: Value) -> Res<f64> {
    let x = vm.to_number(v)?;
    if x.is_finite() {
        return Ok(x);
    }
    Err(vm.type_error("The provided double value is non-finite."))
}
/// `float`, which has less room and refuses what does not fit into it.
pub fn float(vm: &mut Vm, v: Value) -> Res<f64> {
    let x = vm.to_number(v)?;
    let x = x as f32;
    if x.is_finite() {
        return Ok(f64::from(x));
    }
    Err(vm.type_error("The provided float value is non-finite."))
}
/// `[EnforceRange]` for an integer type between these ends.
pub fn enforce(vm: &mut Vm, v: Value, low: f64, high: f64) -> Res<f64> {
    let x = vm.to_number(v)?;
    let n = x.trunc();
    if x.is_finite() && n >= low && n <= high {
        return Ok(n + 0.0);
    }
    Err(vm.type_error("The number is outside the range that is allowed here."))
}

/// A member of a dictionary, `None` when it is missing or undefined. The
/// dictionary may be missing itself; anything but an object throws.
pub fn member(vm: &mut Vm, dict: Value, name: &str) -> Res<Option<Value>> {
    if dict.is_nullish() {
        return Ok(None);
    }
    let Some(o) = dict.as_object() else {
        return Err(vm.type_error("The provided value is not an object."));
    };
    let key = vm.intern(name);
    let v = vm.get(o, key)?;
    Ok((!v.is_undefined()).then_some(v))
}
pub fn member_bool(vm: &mut Vm, dict: Value, name: &str, missing: bool) -> Res<bool> {
    Ok(match member(vm, dict, name)? {
        Some(v) => vm.truthy(v),
        None => missing,
    })
}

/// A callback: any object that can be called.
pub fn callback(vm: &mut Vm, v: Value) -> Res<Value> {
    if vm.is_callable(v) {
        return Ok(v);
    }
    Err(vm.type_error("The provided value is not a function."))
}

/// The node behind a value.
pub fn as_node(vm: &Vm, v: Value) -> Option<NodeId> {
    match vm.page_thing(v)? {
        (class, id) if crate::named::is_node(class) => NodeId::from_raw(id),
        _ => None,
    }
}
pub fn node(vm: &mut Vm, v: Value) -> Res<NodeId> {
    match as_node(vm, v) {
        Some(n) => Ok(n),
        None => Err(vm.type_error("The argument is not of type 'Node'.")),
    }
}
pub fn node_or_null(vm: &mut Vm, v: Value) -> Res<Option<NodeId>> {
    if v.is_nullish() {
        return Ok(None);
    }
    node(vm, v).map(Some)
}
pub fn element(vm: &mut Vm, v: Value) -> Res<NodeId> {
    match as_node(vm, v) {
        Some(n) if page(vm).dom.is_element(n) => Ok(n),
        _ => Err(vm.type_error("The argument is not of type 'Element'.")),
    }
}

/// The node a method was called on.
#[inline]
pub fn this_node(vm: &mut Vm, c: &Call) -> Res<NodeId> {
    match as_node(vm, c.this) {
        Some(n) => Ok(n),
        None => crate::idl::illegal_this(vm),
    }
}
#[inline]
pub fn this_element(vm: &mut Vm, c: &Call) -> Res<NodeId> {
    let n = this_node(vm, c)?;
    if page(vm).dom.is_element(n) {
        return Ok(n);
    }
    crate::idl::illegal_this(vm)
}
pub fn this_document(vm: &mut Vm, c: &Call) -> Res<NodeId> {
    let n = this_node(vm, c)?;
    if page(vm).dom.document(n).is_some() {
        return Ok(n);
    }
    crate::idl::illegal_this(vm)
}
/// `sequence<...>` for anything that can be iterated.
pub fn sequence(vm: &mut Vm, v: Value) -> Res<Vec<Value>> {
    if v.as_object().is_none() {
        return Err(vm.type_error("The provided value cannot be converted to a sequence."));
    }
    vm.collect(v)
}
/// The same for elements that are converted one by one: each is given to `f`
/// before the next is asked for.
pub fn each(vm: &mut Vm, v: Value, mut f: impl FnMut(&mut Vm, Value) -> Res<()>) -> Res<()> {
    if v.as_object().is_none() {
        return Err(vm.type_error("The provided value cannot be converted to a sequence."));
    }
    let items = vm.iter_open(v)?;
    loop {
        let mark = vm.mark();
        let Some(v) = vm.iter_step(&items)? else {
            return Ok(());
        };
        vm.root(v);
        f(vm, v)?;
        vm.release(mark);
    }
}
/// `record<...>`: an object's own names with their values, each value given to
/// `each` before the next is asked for.
pub fn record(
    vm: &mut Vm,
    o: Obj,
    mut each: impl FnMut(&mut Vm, Text, Value) -> Res<()>,
) -> Res<()> {
    for key in vm.own_keys(o)? {
        if !vm.get_own(o, key)?.is_some_and(|p| p.enumerable()) {
            continue;
        }
        let name = vm.atom_value(key);
        let name = text(vm, name)?;
        let v = vm.get(o, key)?;
        vm.root(v);
        each(vm, name, v)?;
    }
    Ok(())
}
pub fn frozen(vm: &mut Vm, values: Vec<Value>) -> Res<Value> {
    let a = vm.new_array(values);
    vm.set_integrity(a, true)?;
    Ok(a.into())
}
/// A plain object with these properties.
pub fn dict(vm: &mut Vm, members: &[(&str, Value)]) -> Obj {
    let o = vm.new_object();
    for (name, v) in members {
        vm.def_value(o, name, *v, kobo_js::shape::attr::ALL);
    }
    o
}

/// Whether a value is one of the page's own objects and has this interface or
/// one below it.
pub fn is_a(vm: &mut Vm, v: Value, interface: &str) -> bool {
    use kobo_js::data::Kind;
    let Some(o) = v.as_object() else { return false };
    if !matches!(vm.heap.obj(o).kind, Kind::Host(_) | Kind::Page { .. }) {
        return false;
    }
    let Some(want) = page(vm).proto_named(interface) else {
        return false;
    };
    let mut at = vm.proto_of(o).ok().flatten();
    while let Some(p) = at {
        if p == want {
            return true;
        }
        at = vm.proto_of(p).ok().flatten();
    }
    false
}
