//! Copies of values that go from one place to another: `structuredClone`,
//! messages, and what `history` keeps.
//!
//! A value is first written into a [`Message`], which holds no objects of the
//! engine and so can lie about for as long as it likes, and is made anew from
//! there. Both ways work through a list and not by calling themselves, since a
//! script can nest objects as deep as it has memory.

pub mod bytes;

use crate::conv;
use crate::error::dom_error;
use crate::idl::{need, op, Method};
use crate::isolation::Memory;
use kobo_dom::Text;
use kobo_js::atom::{Atom, View};
use kobo_js::bigint::BigInt;
use kobo_js::builtins::{collections, regexp, typed};
use kobo_js::data::{ElemKind, ErrorData, Kind, TypedData};
use kobo_js::shape::attr;
use kobo_js::{Call, Obj, Res, Value, Vm};
use std::any::Any;
use std::collections::HashMap;
use std::rc::Rc;

/// What an object of the page's own, such as a `Blob`, becomes on the way.
pub type Packed = Rc<dyn Any>;
/// How such objects are copied. `pack` answers `None` for objects of another
/// kind and `unpack` for what another has packed.
pub struct Cloner {
    pub pack: fn(&mut Vm, Obj) -> Res<Option<Packed>>,
    pub unpack: fn(&mut Vm, &Packed) -> Res<Option<Value>>,
}
static CLONERS: &[&Cloner] = &[
    &crate::error::CLONER,
    &crate::blob::CLONER,
    &crate::blob::LIST_CLONER,
    &crate::canvas::CLONER,
    &crate::canvas::bitmap::CLONER,
    &crate::matrix::CLONER,
    &crate::keys::CLONER,
    &crate::files::CLONER,
];
/// How objects are handed over, which leaves the old one useless.
/// `free` tells whether it can be, `None` for objects of another kind.
pub struct Mover {
    pub free: fn(&mut Vm, Obj) -> Option<bool>,
    pub pack: fn(&mut Vm, Obj) -> Res<Packed>,
    pub unpack: fn(&mut Vm, &Packed) -> Res<Option<Value>>,
}
static MOVERS: &[&Mover] = &[
    &crate::messaging::MOVER,
    &crate::streams::moved::MOVER,
    &crate::canvas::bitmap::MOVER,
    &crate::canvas::offscreen::MOVER,
];

/// A value inside a message: simple ones as they are, objects by their number.
enum Val {
    Undefined,
    Null,
    Bool(bool),
    Num(f64),
    Big(BigInt),
    Text(Text),
    Item(u32),
}
enum Item {
    BoolObject(bool),
    NumObject(f64),
    BigObject(BigInt),
    TextObject(Text),
    Date(f64),
    RegExp(Text, Text),
    Buffer(Vec<u8>, Option<usize>),
    /// The memory itself, which whoever reads this is to see as well.
    Shared(Rc<Memory>),
    /// The buffer, the kind with `None` for a `DataView`, offset and length.
    View(u32, Option<ElemKind>, usize, Option<usize>),
    Map(Vec<Val>),
    Set(Vec<Val>),
    Error {
        name: &'static str,
        message: Option<Text>,
        cause: Option<Val>,
        /// Where it was made.
        made: Rc<ErrorData>,
    },
    Array(u32, Vec<(Text, Val)>),
    Object(Vec<(Text, Val)>),
    Packed(Packed),
    /// The object at this place of the list of those handed over.
    Moved(u32),
}
enum Moved {
    Buffer(Vec<u8>, Option<usize>),
    Packed(Packed),
}
pub struct Message {
    root: Val,
    items: Vec<Item>,
    /// Empty after the first reading, because they are there only once.
    moved: Vec<Moved>,
}

impl Val {
    fn weigh(&self) -> usize {
        match self {
            Val::Text(t) => 32 + t.bytes(),
            Val::Big(n) => 48 + n.bit_length() as usize / 8,
            _ => 32,
        }
    }
}
impl Item {
    fn weigh(&self) -> usize {
        let field = |f: &(Text, Val)| 32 + f.0.bytes() + f.1.weigh();
        match self {
            Item::TextObject(t) => 100 + t.bytes(),
            Item::Buffer(b, _) => 100 + b.len(),
            Item::Map(v) | Item::Set(v) => 100 + v.iter().map(Val::weigh).sum::<usize>(),
            Item::Array(_, v) | Item::Object(v) => 100 + v.iter().map(field).sum::<usize>(),
            _ => 100,
        }
    }
}
impl Message {
    /// Roughly how many bytes it takes.
    pub fn weigh(&self) -> usize {
        let items = self.items.iter().map(Item::weigh);
        let moved = self.moved.iter().map(|m| match m {
            Moved::Buffer(b, _) => 100 + b.len(),
            Moved::Packed(_) => 100,
        });
        100 + self.root.weigh() + items.chain(moved).sum::<usize>()
    }
}

const ERRORS: &[&str] = &[
    "Error",
    "EvalError",
    "RangeError",
    "ReferenceError",
    "SyntaxError",
    "TypeError",
    "URIError",
];

fn refuse<T>(vm: &mut Vm, what: &str) -> Res<T> {
    Err(dom_error(
        vm,
        "DataCloneError",
        &format!("{what} could not be cloned."),
    ))
}

// ---- Writing ----

enum Left {
    /// Properties still to be read.
    Props(std::vec::IntoIter<Atom>),
    Entries(std::vec::IntoIter<Value>),
}
struct Open {
    item: u32,
    object: Obj,
    left: Left,
}
#[derive(Default)]
struct Writer {
    /// It is for whoever comes later, and not for a script that runs now.
    keeps: bool,
    items: Vec<Item>,
    seen: HashMap<Obj, u32>,
    open: Vec<Open>,
    /// Roughly how many bytes that is, and how many the engine was asked for.
    bytes: usize,
    asked: usize,
}

fn str_text(vm: &mut Vm, s: kobo_js::value::Str) -> Text {
    match vm.heap.view(s) {
        View::Latin1(b) => Text::from_latin1(b),
        View::Wide(u) => Text::from_units(u.to_vec()),
    }
}

/// Writes a value down. What is in `transfer` is not copied but handed over.
pub fn write(vm: &mut Vm, v: Value, transfer: &[Value]) -> Res<Message> {
    let mark = vm.mark();
    let out = write_rooted(vm, v, transfer, false);
    vm.release(mark);
    if let Err(t) = &out {
        vm.root(t.value());
    }
    out
}
/// The same for what is to be kept, where nobody can have memory in common with
/// whoever reads it one day.
pub fn write_to_keep(vm: &mut Vm, v: Value) -> Res<Message> {
    let mark = vm.mark();
    let out = write_rooted(vm, v, &[], true);
    vm.release(mark);
    if let Err(t) = &out {
        vm.root(t.value());
    }
    out
}
fn write_rooted(vm: &mut Vm, v: Value, transfer: &[Value], keeps: bool) -> Res<Message> {
    let mut w = Writer {
        keeps,
        ..Writer::default()
    };
    let mut moving = Vec::new();
    for &t in transfer {
        let Some(o) = t.as_object() else {
            return refuse(vm, "A value that is not an object and is to be transferred");
        };
        let mover = match &vm.heap.head(o).kind {
            Kind::Buffer(b)
                if !b.shared && !b.immutable && !b.non_transferable && !b.bytes.is_lent() =>
            {
                None
            }
            Kind::Buffer(_) => return refuse(vm, "A buffer that cannot be transferred"),
            _ => {
                let found = MOVERS.iter().find(|m| (m.free)(vm, o).is_some());
                match found {
                    Some(m) => Some(*m),
                    None => return refuse(vm, "A value that cannot be transferred"),
                }
            }
        };
        if w.seen.contains_key(&o) {
            return refuse(vm, "An object that is to be transferred twice");
        }
        vm.root(t);
        w.items.push(Item::Moved(moving.len() as u32));
        w.seen.insert(o, w.items.len() as u32 - 1);
        moving.push((o, mover));
    }
    let root = w.value(vm, v)?;
    while let Some(open) = w.open.last_mut() {
        let object = open.object;
        let item = open.item;
        match &mut open.left {
            Left::Props(keys) => {
                let Some(key) = keys.next() else {
                    w.open.pop();
                    continue;
                };
                if !vm.has_own(object, key)? {
                    continue;
                }
                let v = vm.get(object, key)?;
                let v = w.value(vm, v)?;
                let name = crate::lists::atom_text(vm, key);
                w.grew(vm, 32 + name.bytes() + v.weigh())?;
                match &mut w.items[item as usize] {
                    Item::Object(p) | Item::Array(_, p) => p.push((name, v)),
                    Item::Error { cause, .. } => *cause = Some(v),
                    _ => {}
                }
            }
            Left::Entries(values) => {
                let Some(v) = values.next() else {
                    w.open.pop();
                    continue;
                };
                let v = w.value(vm, v)?;
                w.grew(vm, v.weigh())?;
                if let Item::Map(l) | Item::Set(l) = &mut w.items[item as usize] {
                    l.push(v);
                }
            }
        }
    }
    let mut moved = Vec::new();
    for (o, mover) in moving {
        // Handing over the one before may have taken this one along.
        let gone = match mover {
            None => matches!(&vm.heap.head(o).kind, Kind::Buffer(b) if b.detached),
            Some(m) => (m.free)(vm, o) != Some(true),
        };
        if gone {
            return refuse(vm, "An object that was transferred before");
        }
        moved.push(match mover {
            Some(m) => Moved::Packed((m.pack)(vm, o)?),
            None => {
                let (bytes, max) = match &mut vm.heap.obj_mut(o).kind {
                    Kind::Buffer(b) => (b.bytes.take(), b.max),
                    _ => unreachable!("only buffers have no mover"),
                };
                typed::detach_buffer(vm, o);
                Moved::Buffer(bytes, max)
            }
        });
    }
    Ok(Message {
        root,
        items: w.items,
        moved,
    })
}

impl Writer {
    /// Notes what has come, and sees to it that there is room.
    fn grew(&mut self, vm: &mut Vm, bytes: usize) -> Res<()> {
        vm.tick()?;
        self.bytes += bytes;
        if self.bytes > self.asked {
            self.asked = self.bytes + (1 << 20);
            vm.reserve(self.asked + 1)?;
        }
        Ok(())
    }
    fn value(&mut self, vm: &mut Vm, v: Value) -> Res<Val> {
        if let Some(o) = v.as_object() {
            return self.object(vm, o).map(Val::Item);
        }
        Ok(if v.is_undefined() || v.is_empty() {
            Val::Undefined
        } else if v.is_null() {
            Val::Null
        } else if v.is_bool() {
            Val::Bool(vm.truthy(v))
        } else if let Some(n) = v.as_num() {
            Val::Num(n)
        } else if let Some(s) = v.as_string() {
            Val::Text(str_text(vm, s))
        } else if let Some(b) = v.as_bigint() {
            Val::Big(vm.big(b).clone())
        } else {
            return refuse(vm, "A symbol");
        })
    }
    fn object(&mut self, vm: &mut Vm, o: Obj) -> Res<u32> {
        if let Some(&i) = self.seen.get(&o) {
            return Ok(i);
        }
        // It has to stay alive: its number stands for it until the end.
        vm.root(o.into());
        let mut left = None;
        let item = match &vm.heap.head(o).kind {
            _ if crate::windows::realm_behind(vm, o.into()).is_some() => {
                return refuse(vm, "The window")
            }
            Kind::Boolean(b) => Item::BoolObject(*b),
            Kind::Number(n) => Item::NumObject(n.0),
            Kind::BigIntObject(b) => Item::BigObject(vm.big(*b).clone()),
            Kind::StringObject(s) => {
                let s = *s;
                Item::TextObject(str_text(vm, s))
            }
            Kind::Date(t) => Item::Date(t.0),
            Kind::RegExp(r) => {
                let (source, flags) = (r.source, r.flags_text);
                Item::RegExp(str_text(vm, source), str_text(vm, flags))
            }
            Kind::Buffer(b) if b.shared && self.keeps => {
                return refuse(vm, "A SharedArrayBuffer");
            }
            Kind::Buffer(b) if b.shared => match crate::isolation::pass(vm, o) {
                Some(memory) => Item::Shared(memory),
                None => return refuse(vm, "A SharedArrayBuffer"),
            },
            Kind::Buffer(b) if b.detached => return refuse(vm, "A detached ArrayBuffer"),
            Kind::Buffer(b) => Item::Buffer(b.bytes.to_vec(), b.max),
            Kind::Typed(t) | Kind::DataView(t) => {
                let t = **t;
                let is_view = matches!(&vm.heap.head(o).kind, Kind::DataView(_));
                let size = if is_view { 1 } else { t.kind.size() };
                let end = t.offset + t.len.unwrap_or(0) * size;
                let there = match vm.buffer_data(t.buffer) {
                    Some(b) if !b.detached => b.bytes.len(),
                    _ => return refuse(vm, "A view of a detached ArrayBuffer"),
                };
                if end > there {
                    return refuse(vm, "A view that is out of bounds");
                }
                let buffer = self.object(vm, t.buffer)?;
                Item::View(buffer, (!is_view).then_some(t.kind), t.offset, t.len)
            }
            Kind::Map(m) => {
                let all = m.entries.iter().filter(|e| !e.0.is_empty());
                let all: Vec<Value> = all.flat_map(|e| [e.0, e.1]).collect();
                left = Some(Left::Entries(all.into_iter()));
                Item::Map(Vec::new())
            }
            Kind::Set(m) => {
                let all = m.entries.iter().filter(|e| !e.0.is_empty());
                let all: Vec<Value> = all.map(|e| e.0).collect();
                left = Some(Left::Entries(all.into_iter()));
                Item::Set(Vec::new())
            }
            Kind::Error(e) if e.host.is_none() => {
                let made = Rc::new(copy_of(e));
                return self.error(vm, o, made);
            }
            Kind::Array(n) => Item::Array(*n, Vec::new()),
            Kind::Plain | Kind::Arguments | Kind::MappedArguments(_) => Item::Object(Vec::new()),
            Kind::Host(_) | Kind::Page { .. } | Kind::Error(_) => {
                let mut found = None;
                for c in CLONERS {
                    found = (c.pack)(vm, o)?;
                    if found.is_some() {
                        break;
                    }
                }
                match found {
                    Some(p) => Item::Packed(p),
                    None => {
                        let name = class_name(vm, o);
                        return refuse(vm, &name);
                    }
                }
            }
            _ => {
                let name = class_name(vm, o);
                return refuse(vm, &name);
            }
        };
        if matches!(item, Item::Array(..) | Item::Object(_)) {
            let keys = vm.own_enumerable_keys(o)?;
            left = Some(Left::Props(keys.into_iter()));
        }
        // Map and set entries may be dropped by a script before their turn.
        if let Some(Left::Entries(e)) = &left {
            for &v in e.as_slice() {
                vm.root(v);
            }
        }
        self.grew(vm, 200 + item.weigh())?;
        let at = self.add(o, item);
        if let Some(left) = left {
            self.open.push(Open {
                item: at,
                object: o,
                left,
            });
        }
        Ok(at)
    }
    fn add(&mut self, o: Obj, item: Item) -> u32 {
        self.items.push(item);
        let at = self.items.len() as u32 - 1;
        self.seen.insert(o, at);
        at
    }
    fn error(&mut self, vm: &mut Vm, o: Obj, made: Rc<ErrorData>) -> Res<u32> {
        let name = vm.get(o, Atom::NAME)?;
        let name = if name.is_undefined() {
            "Error".into()
        } else {
            vm.to_text(name)?
        };
        let name = ERRORS.iter().find(|n| **n == name).copied();
        let message = match vm.get_own(o, Atom::MESSAGE)? {
            Some(p) if !p.is_accessor() => Some(conv::text(vm, p.value)?),
            _ => None,
        };
        let item = Item::Error {
            name: name.unwrap_or("Error"),
            message,
            cause: None,
            made,
        };
        let at = self.add(o, item);
        let cause = vm.get_own(o, Atom::CAUSE)?;
        if cause.is_some_and(|p| !p.is_accessor()) {
            self.open.push(Open {
                item: at,
                object: o,
                left: Left::Props(vec![Atom::CAUSE].into_iter()),
            });
        }
        Ok(at)
    }
}
/// Where an error was made, for its copy.
pub fn copy_of(e: &ErrorData) -> ErrorData {
    ErrorData {
        trace: e.trace.clone(),
        place: e.place.clone(),
        host: None,
    }
}
fn class_name(vm: &mut Vm, o: Obj) -> String {
    let v = vm.show(o.into());
    if vm.is_callable(o.into()) {
        "A function".into()
    } else {
        v.chars().take(60).collect()
    }
}

// ---- Reading ----

/// Makes the value again, and gives the objects that were handed over. A
/// message can be read any number of times as long as nothing was.
pub fn read(vm: &mut Vm, m: &mut Message) -> Res<(Value, Vec<Value>)> {
    let mark = vm.mark();
    let out = read_rooted(vm, m);
    vm.release(mark);
    match &out {
        Ok((v, moved)) => {
            vm.root(*v);
            moved.iter().for_each(|&v| {
                vm.root(v);
            });
        }
        Err(t) => {
            vm.root(t.value());
        }
    }
    out
}
fn host_buffer(vm: &mut Vm, bytes: Vec<u8>, max: Option<usize>) -> Value {
    let o = vm.new_buffer(bytes);
    if let Kind::Buffer(b) = &mut vm.heap.obj_mut(o).kind {
        b.max = max;
    }
    o.into()
}
fn read_rooted(vm: &mut Vm, m: &mut Message) -> Res<(Value, Vec<Value>)> {
    let mut moved = Vec::new();
    for t in std::mem::take(&mut m.moved) {
        let v = match t {
            Moved::Buffer(bytes, max) => host_buffer(vm, bytes, max),
            Moved::Packed(p) => {
                let mut v = Value::NULL;
                for m in MOVERS {
                    if let Some(x) = (m.unpack)(vm, &p)? {
                        v = x;
                        break;
                    }
                }
                v
            }
        };
        moved.push(vm.root(v));
    }
    // Objects take about as much as what is written down of them.
    vm.reserve(m.weigh())?;
    let mut made = vec![Value::NULL; m.items.len()];
    let wrapped = |vm: &mut Vm, proto: Obj, kind: Kind| Value::from(vm.new_with(proto, kind));
    for (i, item) in m.items.iter().enumerate() {
        vm.tick()?;
        let v = match item {
            Item::BoolObject(b) => wrapped(vm, vm.intr.boolean_proto, Kind::Boolean(*b)),
            Item::NumObject(n) => wrapped(vm, vm.intr.number_proto, Kind::number(*n)),
            Item::BigObject(b) => {
                let b = vm.new_big(b.clone());
                vm.root(b);
                vm.to_object(b)?.into()
            }
            Item::TextObject(t) => {
                let t = conv::value(vm, t);
                vm.root(t);
                vm.to_object(t)?.into()
            }
            Item::Date(t) => wrapped(vm, vm.intr.date_proto, Kind::date(*t)),
            Item::RegExp(source, flags) => {
                let source = conv::value(vm, source);
                vm.root(source);
                let flags = conv::value(vm, flags);
                vm.root(flags);
                regexp::create(vm, source, flags)?
            }
            Item::Buffer(bytes, max) => {
                vm.reserve(bytes.len())?;
                host_buffer(vm, bytes.clone(), *max)
            }
            Item::Shared(memory) => match crate::isolation::receive(vm, memory) {
                Some(o) => o.into(),
                None => return refuse(vm, "A SharedArrayBuffer of others"),
            },
            Item::View(..) => continue,
            Item::Map(_) => collections::new_map(vm).into(),
            Item::Set(_) => collections::new_set(vm).into(),
            Item::Error {
                name,
                message,
                made,
                ..
            } => {
                let proto = error_proto(vm, name);
                let kind = Kind::Error(Box::new(copy_of(made)));
                let o = vm.new_with(proto, kind);
                vm.root(o.into());
                if let Some(t) = message {
                    let t = conv::value(vm, t);
                    vm.put_new(o, Atom::MESSAGE, t, attr::HIDDEN);
                }
                o.into()
            }
            Item::Array(..) => vm.new_array(Vec::new()).into(),
            Item::Object(_) => vm.new_object().into(),
            Item::Packed(p) => {
                let mut v = Value::NULL;
                for c in CLONERS {
                    if let Some(x) = (c.unpack)(vm, p)? {
                        // Errors are known everywhere, the others in windows and
                        // workers.
                        #[cfg(feature = "sound")]
                        if crate::audio::is_here(vm) && !std::ptr::eq(*c, &crate::error::CLONER) {
                            let why = "There are no such objects here.";
                            return Err(crate::error::dom_error(vm, "DataCloneError", why));
                        }
                        v = x;
                        break;
                    }
                }
                v
            }
            Item::Moved(i) => moved.get(*i as usize).copied().unwrap_or(Value::NULL),
        };
        made[i] = vm.root(v);
    }
    // Views need their buffers, which may come after them.
    for (i, item) in m.items.iter().enumerate() {
        let &Item::View(buffer, kind, offset, len) = item else {
            continue;
        };
        let Some(buffer) = made[buffer as usize].as_object() else {
            continue;
        };
        let data = Box::new(TypedData {
            buffer,
            kind: kind.unwrap_or(ElemKind::U8),
            offset,
            len,
        });
        let o = match kind {
            Some(k) => vm.new_with(vm.typed_protos[k as usize], Kind::Typed(data)),
            None => vm.new_with(vm.intr.data_view_proto, Kind::DataView(data)),
        };
        made[i] = vm.root(o.into());
    }
    let value = |vm: &mut Vm, v: &Val| match v {
        Val::Undefined => Value::UNDEFINED,
        Val::Null => Value::NULL,
        Val::Bool(b) => Value::bool(*b),
        Val::Num(n) => Value::num(*n),
        Val::Big(b) => vm.new_big(b.clone()),
        Val::Text(t) => conv::value(vm, t),
        Val::Item(i) => made[*i as usize],
    };
    for (i, item) in m.items.iter().enumerate() {
        let Some(o) = made[i].as_object() else {
            continue;
        };
        match item {
            Item::Map(list) => {
                for pair in list.chunks_exact(2) {
                    vm.tick()?;
                    let mark = vm.mark();
                    let k = value(vm, &pair[0]);
                    vm.root(k);
                    let v = value(vm, &pair[1]);
                    vm.root(v);
                    collections::map_set(vm, o, k, v)?;
                    vm.release(mark);
                }
            }
            Item::Set(list) => {
                for v in list {
                    vm.tick()?;
                    let v = value(vm, v);
                    collections::map_set(vm, o, v, v)?;
                }
            }
            Item::Error { cause: Some(v), .. } => {
                let v = value(vm, v);
                vm.put_new(o, Atom::CAUSE, v, attr::HIDDEN);
            }
            Item::Array(_, props) | Item::Object(props) => {
                if let Item::Array(n, _) = item {
                    vm.set_array_length(o, *n)?;
                }
                for (name, v) in props {
                    vm.tick()?;
                    let v = value(vm, v);
                    let mark = vm.mark();
                    vm.root(v);
                    let key = conv::value(vm, name);
                    let key = vm.to_key(key)?;
                    vm.create_data(o, key, v)?;
                    vm.release(mark);
                }
            }
            _ => {}
        }
    }
    let root = value(vm, &m.root);
    Ok((root, moved))
}
fn error_proto(vm: &Vm, name: &str) -> Obj {
    let i = &vm.intr;
    match name {
        "EvalError" => i.eval_error_proto,
        "RangeError" => i.range_error_proto,
        "ReferenceError" => i.reference_error_proto,
        "SyntaxError" => i.syntax_error_proto,
        "TypeError" => i.type_error_proto,
        "URIError" => i.uri_error_proto,
        _ => i.error_proto,
    }
}

// ---- For scripts ----

/// The list of what to hand over: a sequence, or the member of a dictionary.
pub fn transfer_list(vm: &mut Vm, v: Value) -> Res<Vec<Value>> {
    let list = conv::sequence(vm, v)?;
    for &v in &list {
        vm.root(v);
        if !v.is_object() {
            return Err(vm.type_error("Only objects can be transferred."));
        }
    }
    Ok(list)
}
/// `transfer` of an options dictionary.
pub fn transfer_option(vm: &mut Vm, options: Value) -> Res<Vec<Value>> {
    match conv::member(vm, options, "transfer")? {
        Some(v) => transfer_list(vm, v),
        None => Ok(Vec::new()),
    }
}

pub static METHODS: &[Method] = &[op("structuredClone", 1, structured_clone)];

fn structured_clone(vm: &mut Vm, c: &Call) -> Res<Value> {
    need(vm, c, 1)?;
    let options = c.arg(vm, 1);
    let transfer = transfer_option(vm, options)?;
    let v = c.arg(vm, 0);
    let mut m = write(vm, v, &transfer)?;
    Ok(read(vm, &mut m)?.0)
}

pub fn install(vm: &mut Vm) {
    let g = vm.global;
    crate::idl::members(vm, g, &[], METHODS);
}
