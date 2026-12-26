//! `JSON`.
//!
//! Pages carry megabytes of it, so both directions are built around the fact
//! that most of the objects in one text look alike. Reading remembers, for each
//! shape an object has had, which key came next and what shape that gave: the
//! next object like it needs one comparison per key, no hashing and no search.
//! Writing prepares each shape once, with its keys already quoted. Neither uses
//! the machine's stack for nesting, so depth costs memory and nothing else.

use super::object::is_large_index;
use crate::atom::{Atom, View};
use crate::data::Kind;
use crate::heap::{flag, Object};
use crate::number;
use crate::shape::{attr, ShapeId};
use crate::value::{Obj, Res, Str, Throw, Value, V};
use crate::vm::{Call, Vm, MAX_STRING};
use std::collections::HashSet;
use std::hash::BuildHasherDefault;
use std::rc::Rc;

type AtomSet = HashSet<Atom, BuildHasherDefault<crate::shape::QuickHasher>>;
type ObjSet = HashSet<Obj, BuildHasherDefault<crate::shape::QuickHasher>>;

pub(crate) fn init(vm: &mut Vm) {
    let json = vm.new_object();
    vm.def_fn(json, "parse", 2, json_parse);
    vm.def_fn(json, "stringify", 3, json_stringify);
    vm.def_fn(json, "rawJSON", 1, raw_json);
    vm.def_fn(json, "isRawJSON", 1, is_raw_json);
    vm.def_tag(json, "JSON");
    vm.def_value(vm.global, "JSON", json.into(), attr::HIDDEN);
}

/// How many values are handled between looks at the clock and the heap.
const ROUND: u32 = 4096;

// ---- Text ----

/// What may not stand for itself between quotes: 0 for ordinary characters,
/// `u` for those written as a number, otherwise the letter after the
/// backslash. The reader stops at the same characters the writer escapes.
const ESCAPE: [u8; 256] = {
    let mut t = [0; 256];
    let mut i = 0;
    while i < 0x20 {
        t[i] = b'u';
        i += 1;
    }
    t[8] = b'b';
    t[9] = b't';
    t[10] = b'n';
    t[12] = b'f';
    t[13] = b'r';
    t[b'"' as usize] = b'"';
    t[b'\\' as usize] = b'\\';
    t
};

/// How many of the first characters stand for themselves.
#[inline]
fn plain_run(s: &[u8]) -> usize {
    let mut n = 0;
    for chunk in s.chunks_exact(8) {
        if chunk.iter().fold(0, |all, &b| all | ESCAPE[usize::from(b)]) != 0 {
            break;
        }
        n += 8;
    }
    while n < s.len() && ESCAPE[usize::from(s[n])] == 0 {
        n += 1;
    }
    n
}

/// Text being built: one byte per character until something does not fit.
#[derive(Default)]
struct Text {
    narrow: Vec<u8>,
    wide: Vec<u16>,
    is_wide: bool,
}

impl Text {
    fn clear(&mut self) {
        self.narrow.clear();
        self.wide.clear();
        self.is_wide = false;
    }
    fn len(&self) -> usize {
        self.narrow.len() + self.wide.len()
    }
    fn view(&self) -> View<'_> {
        if self.is_wide {
            View::Wide(&self.wide)
        } else {
            View::Latin1(&self.narrow)
        }
    }
    #[cold]
    fn widen(&mut self) {
        if !self.is_wide {
            self.wide
                .reserve(self.narrow.len() + self.narrow.len() / 4 + 64);
            self.wide.extend(self.narrow.iter().map(|&b| u16::from(b)));
            self.narrow = Vec::new();
            self.is_wide = true;
        }
    }
    #[inline]
    fn byte(&mut self, b: u8) {
        if self.is_wide {
            self.wide.push(u16::from(b));
        } else {
            self.narrow.push(b);
        }
    }
    #[inline]
    fn latin1(&mut self, s: &[u8]) {
        if self.is_wide {
            self.wide.extend(s.iter().map(|&b| u16::from(b)));
        } else {
            self.narrow.extend_from_slice(s);
        }
    }
    fn unit(&mut self, u: u16) {
        match u8::try_from(u) {
            Ok(b) => self.byte(b),
            Err(_) => {
                self.widen();
                self.wide.push(u);
            }
        }
    }
    fn units(&mut self, s: &[u16]) {
        if !self.is_wide {
            if s.iter().all(|&u| u < 256) {
                self.narrow.extend(s.iter().map(|&u| u as u8));
                return;
            }
            self.widen();
        }
        self.wide.extend_from_slice(s);
    }
    fn text(&mut self, s: View<'_>) {
        match s {
            View::Latin1(s) => self.latin1(s),
            View::Wide(s) => self.units(s),
        }
    }
    fn escaped(&mut self, u: u16) {
        self.byte(b'\\');
        let letter = if u < 256 {
            ESCAPE[usize::from(u)]
        } else {
            b'u'
        };
        self.byte(letter);
        if letter == b'u' {
            for shift in [12, 8, 4, 0] {
                self.byte(b"0123456789abcdef"[usize::from((u >> shift) & 15)]);
            }
        }
    }
    /// QuoteJSONString.
    fn quoted(&mut self, s: View<'_>) {
        self.byte(b'"');
        match s {
            View::Latin1(mut s) => loop {
                let n = plain_run(s);
                self.latin1(&s[..n]);
                let Some(&b) = s.get(n) else { break };
                self.escaped(u16::from(b));
                s = &s[n + 1..];
            },
            View::Wide(mut s) => loop {
                let n = wide_run(s);
                self.units(&s[..n]);
                let Some(&u) = s.get(n) else { break };
                self.escaped(u);
                s = &s[n + 1..];
            },
        }
        self.byte(b'"');
    }
}

/// The same as [`plain_run`]; halves of a pair count as plain only together.
fn wide_run(s: &[u16]) -> usize {
    let mut n = 0;
    while let Some(&u) = s.get(n) {
        if u < 256 {
            if ESCAPE[usize::from(u)] != 0 {
                break;
            }
        } else if (0xD800..0xE000).contains(&u) {
            let paired = u < 0xDC00 && s.get(n + 1).is_some_and(|v| (0xDC00..0xE000).contains(v));
            if !paired {
                break;
            }
            n += 1;
        }
        n += 1;
    }
    n
}

// ---- Reading ----

/// One character of the text, a byte or a UTF-16 unit.
trait Unit: Copy + PartialEq {
    fn code(self) -> u32;
    /// How many characters come before a quote, a backslash or a control
    /// character.
    fn run(s: &[Self]) -> usize;
    fn view(s: &[Self]) -> View<'_>;
}
impl Unit for u8 {
    #[inline(always)]
    fn code(self) -> u32 {
        u32::from(self)
    }
    #[inline]
    fn run(s: &[u8]) -> usize {
        plain_run(s)
    }
    fn view(s: &[u8]) -> View<'_> {
        View::Latin1(s)
    }
}
impl Unit for u16 {
    #[inline(always)]
    fn code(self) -> u32 {
        u32::from(self)
    }
    #[inline]
    fn run(s: &[u16]) -> usize {
        s.iter()
            .position(|&u| u < 256 && ESCAPE[usize::from(u)] != 0)
            .unwrap_or(s.len())
    }
    fn view(s: &[u16]) -> View<'_> {
        View::Wide(s)
    }
}

/// Stands for the character after the last.
const END: u32 = u32::MAX;
const QUOTE: u32 = b'"' as u32;
/// A key that cannot be compared with the text, because of escapes.
const NO_PLACE: u32 = u32::MAX;

/// Where a value came from, for the reviver.
struct Node {
    value: Value,
    from: u32,
    to: u32,
    /// Elements in order, or members sorted by key, as places in the list of
    /// nodes. Most values are neither arrays nor objects and have none.
    #[allow(clippy::box_collection)]
    kids: Option<Box<Vec<(Atom, u32)>>>,
}
const _: () = assert!(std::mem::size_of::<Node>() <= 24);
/// What a value costs that is noted, with what holds it alive and its place
/// among the children of another.
const NOTED: usize = std::mem::size_of::<Node>() + 16;

/// An array or object whose end has not been seen.
struct Open {
    /// [`Obj::NONE`] for an array.
    obj: Obj,
    /// An array's first place in `vals`; an object's number of slots.
    count: usize,
    /// The key whose value is being read, where the text spells it, and the
    /// shape it leads to when that is known.
    key: Atom,
    key_from: u32,
    key_len: u32,
    next: ShapeId,
}

/// "After this shape came this key": see the module's text.
#[derive(Clone, Copy)]
struct Step {
    shape: ShapeId,
    next: ShapeId,
    key: Atom,
    from: u32,
    len: u32,
}
const NO_STEP: Step = Step {
    shape: ShapeId::NONE,
    next: ShapeId::NONE,
    key: Atom::NONE,
    from: 0,
    len: 0,
};

struct Reader<'a, U, const TRACK: bool> {
    src: &'a [U],
    at: usize,
    object_root: ShapeId,
    array_root: ShapeId,
    /// Elements of all open arrays, one after the other.
    vals: Vec<Value>,
    open: Vec<Open>,
    steps: Vec<Step>,
    scratch: Text,
    left: u32,
    /// How many slots the last large object had: the next is likely the same.
    slots: usize,
    nodes: Vec<Node>,
    kids: Vec<Vec<(Atom, u32)>>,
}

const POWERS: [f64; 23] = [
    1e0, 1e1, 1e2, 1e3, 1e4, 1e5, 1e6, 1e7, 1e8, 1e9, 1e10, 1e11, 1e12, 1e13, 1e14, 1e15, 1e16,
    1e17, 1e18, 1e19, 1e20, 1e21, 1e22,
];

impl<'a, U: Unit, const TRACK: bool> Reader<'a, U, TRACK> {
    fn new(vm: &mut Vm, src: &'a [U]) -> Self {
        let steps = if src.len() < 2048 { 16 } else { 512 };
        Reader {
            src,
            at: 0,
            object_root: vm.shape_of(vm.intr.object_proto),
            array_root: vm.shape_of(vm.intr.array_proto),
            vals: Vec::new(),
            open: Vec::new(),
            steps: vec![NO_STEP; steps],
            scratch: Text::default(),
            left: ROUND,
            slots: 0,
            nodes: Vec::new(),
            kids: Vec::new(),
        }
    }

    #[inline(always)]
    fn peek(&self) -> u32 {
        self.src.get(self.at).map_or(END, |u| u.code())
    }
    /// The next character that is not space, without taking it.
    #[inline(always)]
    fn token(&mut self) -> u32 {
        loop {
            let c = self.peek();
            if c > 0x20 || !matches!(c, 0x20 | 9 | 10 | 13) {
                return c;
            }
            self.at += 1;
        }
    }

    /// The complaint about the character at `self.at`.
    #[cold]
    fn unexpected(&self, vm: &mut Vm, wanted: &str) -> Throw {
        if self.at >= self.src.len() {
            return vm.syntax_error("Unexpected end of JSON input");
        }
        let (c, _) = U::view(self.src).code_point(self.at);
        let c = char::from_u32(c).unwrap_or(char::REPLACEMENT_CHARACTER);
        let what = if wanted.is_empty() {
            format!("Unexpected token '{c}'")
        } else {
            wanted.to_owned()
        };
        self.complain(vm, &what)
    }
    #[cold]
    fn complain(&self, vm: &mut Vm, what: &str) -> Throw {
        let before = &self.src[..self.at.min(self.src.len())];
        let line = before.iter().filter(|u| u.code() == 10).count() + 1;
        let column = before.iter().rev().take_while(|u| u.code() != 10).count() + 1;
        let at = self.at;
        vm.syntax_error(&format!(
            "{what} in JSON at position {at} (line {line} column {column})"
        ))
    }

    /// Lets the engine look at the clock and collect garbage. Everything made
    /// so far is protected meanwhile; remembered shapes are not.
    #[cold]
    #[inline(never)]
    fn pause(&mut self, vm: &mut Vm) -> Res<()> {
        self.left = ROUND;
        let mark = vm.mark();
        let before = vm.heap.collections;
        vm.heap.temps.extend_from_slice(&self.vals);
        vm.heap.temps.extend(
            self.open
                .iter()
                .filter(|o| !o.obj.is_none())
                .map(|o| Value::object(o.obj)),
        );
        vm.heap.temps.extend(self.nodes.iter().map(|n| n.value));
        let done = vm.poll();
        vm.release(mark);
        done?;
        if vm.heap.collections != before {
            self.steps.fill(NO_STEP);
            for o in &mut self.open {
                o.next = ShapeId::NONE;
            }
            self.object_root = vm.shape_of(vm.intr.object_proto);
            self.array_root = vm.shape_of(vm.intr.array_proto);
        }
        Ok(())
    }

    fn read(&mut self, vm: &mut Vm) -> Res<Value> {
        loop {
            self.left -= 1;
            if self.left == 0 {
                self.pause(vm)?;
            }
            let c = self.token();
            let from = self.at;
            let mut v = match c {
                QUOTE => self.string(vm)?,
                0x2D | 0x30..=0x39 => self.number(vm)?,
                0x7B => {
                    self.at += 1;
                    let obj = vm
                        .heap
                        .raw_object(Object::new(self.object_root, Kind::PLAIN));
                    if self.token() != b'}'.into() {
                        self.open.push(Open {
                            obj,
                            count: 0,
                            key: Atom::NONE,
                            key_from: 0,
                            key_len: 0,
                            next: ShapeId::NONE,
                        });
                        if TRACK {
                            self.kids.push(Vec::new());
                        }
                        self.key(vm, "Expected property name or '}'")?;
                        continue;
                    }
                    self.at += 1;
                    obj.into()
                }
                0x5B => {
                    self.at += 1;
                    if self.token() != b']'.into() {
                        self.open.push(Open {
                            obj: Obj::NONE,
                            count: self.vals.len(),
                            key: Atom::NONE,
                            key_from: 0,
                            key_len: 0,
                            next: ShapeId::NONE,
                        });
                        if TRACK {
                            self.kids.push(Vec::new());
                        }
                        continue;
                    }
                    self.at += 1;
                    self.array(vm, self.vals.len())
                }
                0x74 => self.word(vm, b"true", Value::TRUE)?,
                0x66 => self.word(vm, b"false", Value::FALSE)?,
                0x6E => self.word(vm, b"null", Value::NULL)?,
                _ => return Err(self.unexpected(vm, "")),
            };
            if TRACK {
                self.note(vm, v, from, Vec::new())?;
            }
            // A value is complete: put it where it belongs, and close whatever
            // it was the last part of.
            loop {
                let Some(top) = self.open.last() else {
                    if self.token() != END {
                        return Err(self.unexpected(
                            vm,
                            "Unexpected non-whitespace character after the value",
                        ));
                    }
                    return Ok(v);
                };
                if TRACK {
                    let (key, node) = (top.key, self.nodes.len() as u32 - 1);
                    if let Some(kids) = self.kids.last_mut() {
                        kids.push((key, node));
                    }
                }
                if top.obj.is_none() {
                    let start = top.count;
                    self.vals.push(v);
                    let c = self.token();
                    if c == b','.into() {
                        self.at += 1;
                        break;
                    }
                    if c != b']'.into() {
                        return Err(
                            self.unexpected(vm, "Expected ',' or ']' after an array element")
                        );
                    }
                    self.at += 1;
                    v = self.array(vm, start);
                } else {
                    let obj = top.obj;
                    self.member(vm, v)?;
                    let c = self.token();
                    if c == b','.into() {
                        self.at += 1;
                        self.token();
                        self.key(vm, "Expected a property name in double quotes")?;
                        break;
                    }
                    if c != b'}'.into() {
                        return Err(
                            self.unexpected(vm, "Expected ',' or '}' after a property value")
                        );
                    }
                    self.at += 1;
                    if let Some(top) = self.open.last() {
                        if top.count > crate::heap::INLINE {
                            self.slots = top.count.min(64);
                        }
                    }
                    v = obj.into();
                }
                self.open.pop();
                if TRACK {
                    let kids = self.kids.pop().unwrap_or_default();
                    let is_object = v
                        .as_object()
                        .is_some_and(|o| matches!(vm.heap.obj(o).kind, Kind::Plain(_)));
                    self.note(vm, v, self.at, if is_object { by_key(kids) } else { kids })?;
                }
            }
        }
    }

    fn note(&mut self, vm: &mut Vm, value: Value, from: usize, kids: Vec<(Atom, u32)>) -> Res<()> {
        let had = self.nodes.len();
        if had == self.nodes.capacity() {
            let more = (had / 2).max(64);
            // Nothing holds the values yet, so nothing may be collected now.
            let wanted = vm.heap.bytes.saturating_add((had + more) * NOTED);
            if wanted > vm.limits.heap {
                return Err(vm.range_error("Out of memory"));
            }
            self.nodes.reserve_exact(more);
        }
        self.nodes.push(Node {
            value,
            from: from as u32,
            to: self.at as u32,
            kids: (!kids.is_empty()).then(|| Box::new(kids)),
        });
        Ok(())
    }

    /// Makes an array of the values from `start` on.
    #[inline]
    fn array(&mut self, vm: &mut Vm, start: usize) -> Value {
        let mut o = Object::list(self.array_root, self.vals.len() as u32 - start as u32);
        vm.heap.fill(&mut o, self.vals[start..].iter().copied());
        self.vals.truncate(start);
        vm.heap.raw_object(o).into()
    }

    /// Reads a key and its colon into the innermost object.
    #[inline]
    fn key(&mut self, vm: &mut Vm, wanted: &str) -> Res<()> {
        if self.peek() != QUOTE {
            return Err(self.unexpected(vm, wanted));
        }
        let Some(top) = self.open.last_mut() else {
            return Ok(());
        };
        let from = self.at + 1;
        let shape = vm.heap.obj(top.obj).shape;
        let step = self.steps[shape.0 as usize & (self.steps.len() - 1)];
        let known = step.shape == shape && {
            let (len, seen) = (step.len as usize, step.from as usize);
            self.src.get(from + len).is_some_and(|u| u.code() == QUOTE)
                && self.src[from..from + len] == self.src[seen..seen + len]
        };
        if known {
            top.key = step.key;
            top.next = step.next;
            top.key_from = from as u32;
            top.key_len = step.len;
            self.at = from + step.len as usize + 1;
        } else {
            let len = U::run(&self.src[from..]);
            top.next = ShapeId::NONE;
            if self.src.get(from + len).is_some_and(|u| u.code() == QUOTE) {
                top.key = vm.heap.atoms.intern(U::view(&self.src[from..from + len]));
                top.key_from = from as u32;
                top.key_len = len as u32;
                self.at = from + len + 1;
            } else {
                self.unescape(vm)?;
                let key = vm.heap.atoms.intern(self.scratch.view());
                if let Some(top) = self.open.last_mut() {
                    top.key = key;
                    top.key_from = NO_PLACE;
                }
            }
        }
        if self.token() != b':'.into() {
            return Err(self.unexpected(vm, "Expected ':' after a property name"));
        }
        self.at += 1;
        Ok(())
    }

    /// Adds the value just read to the innermost object, under its key.
    #[inline]
    fn member(&mut self, vm: &mut Vm, v: Value) -> Res<()> {
        let Some(top) = self.open.last_mut() else {
            return Ok(());
        };
        if top.next == ShapeId::NONE {
            let shape = vm.heap.obj(top.obj).shape;
            if top.key.is_index() {
                return self.element(vm, v);
            }
            if let Some((slot, _)) = vm.heap.shapes.find(shape, top.key) {
                vm.heap.set_slot(top.obj, slot, v);
                return Ok(());
            }
            top.next = vm.heap.shapes.add(shape, top.key, attr::ALL);
            // A shape of its own grows in place: next time the key is there.
            if top.key_from != NO_PLACE && !vm.heap.shapes.get(top.next).own {
                let at = shape.0 as usize & (self.steps.len() - 1);
                self.steps[at] = Step {
                    shape,
                    next: top.next,
                    key: top.key,
                    from: top.key_from,
                    len: top.key_len,
                };
            }
        }
        let o = vm.heap.obj_mut(top.obj);
        o.shape = top.next;
        if top.count >= crate::heap::INLINE {
            if top.count == crate::heap::INLINE {
                o.reserve_slots(self.slots);
            }
            o.add_slot(top.count as u32, v);
            vm.heap.note(8);
        } else {
            o.add_slot(top.count as u32, v);
        }
        top.count += 1;
        Ok(())
    }

    /// The same for a key that is an index.
    fn element(&mut self, vm: &mut Vm, v: Value) -> Res<()> {
        let Some(top) = self.open.last() else {
            return Ok(());
        };
        let (o, key) = (top.obj, top.key);
        let i = key.index().unwrap_or(0) as usize;
        let ob = vm.heap.obj_mut(o);
        if ob.sparse.is_none() {
            if let Some(place) = ob.elem_mut(i) {
                *place = v;
                return Ok(());
            }
            if i == ob.elems().len() {
                vm.heap.push_elem(o, v);
                return Ok(());
            }
        }
        vm.create_data_or_throw(o, key, v)
    }

    #[inline]
    fn string(&mut self, vm: &mut Vm) -> Res<Value> {
        let from = self.at + 1;
        let end = from + U::run(&self.src[from..]);
        if self.src.get(end).is_some_and(|u| u.code() == QUOTE) {
            self.at = end + 1;
            return Ok(vm.heap.raw_string(U::view(&self.src[from..end])).into());
        }
        self.unescape(vm)?;
        Ok(vm.heap.raw_string(self.scratch.view()).into())
    }

    /// Reads a string with escapes into `scratch`.
    fn unescape(&mut self, vm: &mut Vm) -> Res<()> {
        self.scratch.clear();
        self.at += 1;
        loop {
            let end = self.at + U::run(&self.src[self.at..]);
            self.scratch.text(U::view(&self.src[self.at..end]));
            self.at = end;
            match self.peek() {
                QUOTE => {
                    self.at += 1;
                    return Ok(());
                }
                0x5C => {
                    self.at += 1;
                    let plain = match self.peek() {
                        QUOTE => b'"',
                        0x5C => b'\\',
                        0x2F => b'/',
                        0x62 => 8,
                        0x66 => 12,
                        0x6E => 10,
                        0x72 => 13,
                        0x74 => 9,
                        0x75 => {
                            self.at += 1;
                            let mut u = 0;
                            for _ in 0..4 {
                                let c = self.peek();
                                let Some(d) = char::from_u32(c).and_then(|c| c.to_digit(16)) else {
                                    return Err(self.bad_string(vm, "Bad Unicode escape"));
                                };
                                u = (u << 4) | d;
                                self.at += 1;
                            }
                            self.scratch.unit(u as u16);
                            continue;
                        }
                        _ => return Err(self.bad_string(vm, "Bad escaped character")),
                    };
                    self.scratch.byte(plain);
                    self.at += 1;
                }
                _ => return Err(self.bad_string(vm, "Bad control character in a string literal")),
            }
        }
    }
    #[cold]
    fn bad_string(&self, vm: &mut Vm, what: &str) -> Throw {
        self.complain(
            vm,
            if self.at >= self.src.len() {
                "Unterminated string"
            } else {
                what
            },
        )
    }

    fn word(&mut self, vm: &mut Vm, word: &[u8], v: Value) -> Res<Value> {
        for &b in word {
            if self.peek() != u32::from(b) {
                return Err(self.unexpected(vm, ""));
            }
            self.at += 1;
        }
        Ok(v)
    }

    #[inline(always)]
    fn digit(&self) -> Option<u32> {
        let d = self.peek().wrapping_sub(48);
        (d < 10).then_some(d)
    }

    #[inline]
    fn number(&mut self, vm: &mut Vm) -> Res<Value> {
        let start = self.at;
        let minus = self.peek() == b'-'.into();
        self.at += usize::from(minus);
        let first = self.at;
        let mut n = 0_u32;
        while let Some(d) = self.digit() {
            if self.at - first == 9 {
                break;
            }
            n = n * 10 + d;
            self.at += 1;
        }
        let digits = self.at - first;
        if digits == 0 {
            return Err(self.unexpected(vm, "No number after minus sign"));
        }
        if digits > 1 && self.src[first].code() == 48 {
            self.at = first + 1;
            return Err(self.unexpected(vm, "Unexpected number"));
        }
        if !matches!(self.peek(), 0x30..=0x39 | 0x2E | 0x45 | 0x65) {
            return Ok(match (minus, n) {
                (false, _) => Value::int(n as i32),
                (true, 0) => Value::double(-0.0),
                (true, _) => Value::int(-(n as i32)),
            });
        }
        self.long_number(vm, start, minus, n, digits)
    }

    /// The rest of a number with a fraction, an exponent or many digits.
    fn long_number(
        &mut self,
        vm: &mut Vm,
        start: usize,
        minus: bool,
        n: u32,
        mut digits: usize,
    ) -> Res<Value> {
        let mut m = u64::from(n);
        while let Some(d) = self.digit() {
            if digits < 18 {
                m = m * 10 + u64::from(d);
            }
            digits += 1;
            self.at += 1;
        }
        let mut power = 0_i32;
        if self.peek() == b'.'.into() {
            self.at += 1;
            let from = self.at;
            while let Some(d) = self.digit() {
                if digits < 18 {
                    m = m * 10 + u64::from(d);
                    power -= 1;
                }
                digits += 1;
                self.at += 1;
            }
            if self.at == from {
                return Err(self.unexpected(vm, "Unterminated fractional number"));
            }
        }
        if matches!(self.peek(), 0x45 | 0x65) {
            self.at += 1;
            let minus = self.peek() == b'-'.into();
            if minus || self.peek() == b'+'.into() {
                self.at += 1;
            }
            let from = self.at;
            let mut e = 0_i32;
            while let Some(d) = self.digit() {
                e = (e * 10 + d as i32).min(99_999);
                self.at += 1;
            }
            if self.at == from {
                return Err(self.unexpected(vm, "Exponent part is missing a number"));
            }
            power += if minus { -e } else { e };
        }
        // Both parts are exact doubles here, so one operation rounds once.
        if digits <= 18 && m < 1 << 53 && power.unsigned_abs() < POWERS.len() as u32 {
            let scale = POWERS[power.unsigned_abs() as usize];
            let x = if power < 0 {
                m as f64 / scale
            } else {
                m as f64 * scale
            };
            return Ok(Value::num(if minus { -x } else { x }));
        }
        Ok(Value::num(number::string_to_number(U::view(
            &self.src[start..self.at],
        ))))
    }
}

/// Sorts members by key and keeps the last of each.
fn by_key(mut kids: Vec<(Atom, u32)>) -> Vec<(Atom, u32)> {
    kids.sort_unstable_by_key(|&(key, node)| (key.0, std::cmp::Reverse(node)));
    kids.dedup_by_key(|k| k.0);
    kids
}

/// `JSON.parse` without a reviver. May collect garbage, as a call to a script
/// may. The result is remembered in `heap.temps`.
pub(crate) fn parse(vm: &mut Vm, text: Str) -> Res<Value> {
    Ok(read::<false>(vm, text)?.0)
}

fn read<const TRACK: bool>(vm: &mut Vm, text: Str) -> Res<(Value, Vec<Node>)> {
    vm.root(text.into());
    vm.heap.work(vm.heap.str_len(text));
    vm.reserve(vm.heap.str_len(text) * 2)?;
    // Two letters can be a value. Garbage has to go before the first is read.
    let most = vm.heap.str_len(text).saturating_mul(NOTED / 2);
    if TRACK && vm.heap.bytes.saturating_add(most) > vm.limits.heap {
        vm.collect_garbage();
    }
    // The text is copied because the heap cannot be read and added to at once.
    let (narrow, wide) = match vm.heap.view(text) {
        View::Latin1(s) => (s.to_vec(), None),
        View::Wide(s) => (Vec::new(), Some(s.to_vec())),
    };
    let (v, nodes) = match &wide {
        Some(s) => {
            let mut r = Reader::<u16, TRACK>::new(vm, s);
            (r.read(vm)?, r.nodes)
        }
        None => {
            let mut r = Reader::<u8, TRACK>::new(vm, &narrow);
            (r.read(vm)?, r.nodes)
        }
    };
    vm.root(v);
    Ok((v, nodes))
}

fn json_parse(vm: &mut Vm, c: &Call) -> Res<Value> {
    let text = vm.to_string(c.arg(vm, 0))?;
    let reviver = c.arg(vm, 1);
    if !vm.is_callable(reviver) {
        return parse(vm, text);
    }
    let (v, nodes) = read::<true>(vm, text)?;
    let root = vm.new_object();
    vm.put_new(root, Atom::EMPTY, v, attr::ALL);
    revive(vm, text, reviver, root, &nodes)
}

/// An array or object whose parts are being given to the reviver.
struct Reviving {
    holder: Obj,
    name: Atom,
    val: Obj,
    /// The names to visit; `None` for an array, visited up to `len`.
    keys: Option<Vec<Atom>>,
    len: f64,
    at: f64,
    /// The part being worked on.
    current: Atom,
    node: Option<u32>,
    mark: usize,
}

/// InternalizeJSONProperty, without recursion.
fn revive(vm: &mut Vm, text: Str, reviver: Value, root: Obj, nodes: &[Node]) -> Res<Value> {
    // A node is only believed while its value is still in place, which is
    // decided by comparing, so the values must not be reused for others.
    vm.heap.temps.extend(nodes.iter().map(|n| n.value));
    let mut work: Vec<Reviving> = Vec::new();
    let mut next = (
        root,
        Atom::EMPTY,
        nodes.len().checked_sub(1).map(|n| n as u32),
    );
    loop {
        vm.tick()?;
        let (holder, name, node) = next;
        let v = vm.get(holder, name)?;
        let node = node.filter(|&n| vm.same_value(nodes[n as usize].value, v));
        let mut result = None;
        if let Some(val) = v.as_object() {
            let (keys, len) = if vm.is_array(v)? {
                (None, vm.length_of(val)?)
            } else {
                let keys = enumerable_keys(vm, val)?;
                let len = keys.len() as f64;
                (Some(keys), len)
            };
            vm.root(v);
            let mark = vm.mark();
            work.push(Reviving {
                holder,
                name,
                val,
                keys,
                len,
                at: 0.0,
                current: Atom::NONE,
                node,
                mark,
            });
        } else {
            let source = node.map(|n| {
                (
                    nodes[n as usize].from as usize,
                    nodes[n as usize].to as usize,
                )
            });
            result = Some(call_reviver(vm, text, reviver, holder, name, v, source)?);
        }
        next = loop {
            let Some(top) = work.last_mut() else {
                return Ok(result.unwrap_or_default());
            };
            if let Some(new) = result.take() {
                if new.is_undefined() {
                    vm.delete(top.val, top.current)?;
                } else {
                    vm.create_data(top.val, top.current, new)?;
                }
            }
            vm.release(top.mark);
            if top.at < top.len {
                let kids = top
                    .node
                    .and_then(|n| nodes[n as usize].kids.as_deref())
                    .map(Vec::as_slice)
                    .unwrap_or_default();
                let at = top.at as usize;
                let node = match &top.keys {
                    Some(keys) => {
                        top.current = keys[at];
                        kids.binary_search_by_key(&top.current.0, |k| k.0 .0)
                            .ok()
                            .map(|i| kids[i].1)
                    }
                    None => {
                        top.current = vm.index_key(top.at);
                        kids.get(at).map(|k| k.1)
                    }
                };
                top.at += 1.0;
                break (top.val, top.current, node);
            }
            let (holder, name, val) = (top.holder, top.name, top.val);
            work.pop();
            result = Some(call_reviver(
                vm,
                text,
                reviver,
                holder,
                name,
                val.into(),
                None,
            )?);
        };
    }
}

fn call_reviver(
    vm: &mut Vm,
    text: Str,
    reviver: Value,
    holder: Obj,
    name: Atom,
    v: Value,
    source: Option<(usize, usize)>,
) -> Res<Value> {
    let context = vm.new_object();
    if let Some((from, to)) = source {
        let s = vm.heap.raw_substring(text, from, to);
        let s = vm.root(s.into());
        let key = Atom::SOURCE;
        vm.put_new(context, key, s, attr::ALL);
    }
    let name = vm.atom_str(name);
    vm.call(reviver, holder.into(), &[name, v, context.into()])
}

/// The names EnumerableOwnProperties lists.
fn enumerable_keys(vm: &mut Vm, o: Obj) -> Res<Vec<Atom>> {
    let ob = vm.heap.obj(o);
    if ob.has(flag::EXOTIC | flag::LAZY) {
        let mut keys = vm.own_keys(o)?;
        let mut kept = 0;
        for i in 0..keys.len() {
            let key = keys[i];
            if !key.is_symbol() && vm.get_own(o, key)?.is_some_and(|p| p.enumerable()) {
                keys[kept] = key;
                kept += 1;
            }
        }
        keys.truncate(kept);
        return Ok(keys);
    }
    let mut keys =
        Vec::with_capacity(ob.elems().len() + vm.heap.shapes.get(ob.shape).count as usize);
    keys.extend(
        ob.elems()
            .iter()
            .enumerate()
            .filter(|(_, v)| !v.is_empty())
            .map(|(i, _)| Atom::from_index(i as u32)),
    );
    if let Some(sparse) = &ob.sparse {
        keys.extend(
            sparse
                .iter()
                .filter(|(_, e)| e.attrs & attr::E != 0)
                .map(|(&i, _)| Atom::from_index(i)),
        );
    }
    let named = vm
        .heap
        .shapes
        .props(ob.shape)
        .filter(|(_, p)| p.attrs & attr::E != 0 && !p.key.is_symbol());
    let first = keys.len();
    keys.extend(named.map(|(_, p)| p.key));
    // Large numbers are names to a shape, and still come before all others.
    let number = |k: &Atom| vm.array_index(*k);
    if keys[first..].iter().any(|k| number(k).is_some()) {
        keys[first..].sort_by_key(|k| number(k).map_or(u64::MAX, u64::from));
    }
    Ok(keys)
}

// ---- Raw JSON ----

fn raw_json(vm: &mut Vm, c: &Call) -> Res<Value> {
    let s = vm.to_string(c.arg(vm, 0))?;
    let view = vm.heap.view(s);
    let space = |u: u16| matches!(u, 9 | 10 | 13 | 32);
    if view.is_empty() || space(view.at(0)) || space(view.at(view.len() - 1)) {
        return Err(
            vm.syntax_error("JSON.rawJSON needs text that is not empty and has no space around it")
        );
    }
    if matches!(view.at(0), 0x5B | 0x7B) {
        return Err(vm.syntax_error("JSON.rawJSON cannot hold an array or an object"));
    }
    parse(vm, s)?;
    let o = vm.new_with(Obj::NONE, Kind::RawJson);
    vm.put_new(o, Atom::RAW_JSON, s.into(), attr::E);
    vm.heap.obj_mut(o).flags |= flag::NOT_EXTENSIBLE;
    Ok(o.into())
}

fn is_raw_json(vm: &mut Vm, c: &Call) -> Res<Value> {
    Ok(c.arg(vm, 0)
        .as_object()
        .is_some_and(|o| matches!(vm.heap.obj(o).kind, Kind::RawJson))
        .into())
}

// ---- Writing ----

/// What writing an object of one shape takes: its enumerable names, and each
/// of them quoted with a colon after it.
struct Plan {
    props: Vec<Planned>,
    text: Vec<u8>,
}
struct Planned {
    key: Atom,
    slot: u32,
    accessor: bool,
    /// Part of `text`; empty when the name does not fit one byte a character.
    text: (u32, u32),
}

enum Walk {
    Array {
        at: f64,
        len: f64,
    },
    /// An object without indices, by the plan of the shape it had at first.
    Plan {
        plan: Rc<Plan>,
        at: usize,
    },
    Keys {
        keys: Rc<[Atom]>,
        at: usize,
    },
}

struct Frame {
    o: Obj,
    walk: Walk,
    /// Something has been written inside.
    any: bool,
    /// Value of `Writer::calls` at the start. While it is the same, no script
    /// has run and the object cannot have changed.
    calls: u32,
    mark: usize,
}

const PLANS: usize = 16;
/// Up to this depth a cycle is looked for by walking the open objects.
const SHALLOW: usize = 24;

struct Writer {
    out: Text,
    gap: Vec<u16>,
    replacer: Option<Value>,
    list: Option<Rc<[Atom]>>,
    frames: Vec<Frame>,
    /// The open objects below [`SHALLOW`].
    deep: ObjSet,
    calls: u32,
    plans: [Option<(ShapeId, Rc<Plan>)>; PLANS],
    /// Shapes whose objects are known to have no `toJSON`.
    without_to_json: [ShapeId; PLANS],
    left: u32,
    /// Ask for more memory when `out` gets this long.
    ask: usize,
    digits: String,
}

/// A property's name as `toJSON` and the replacer get it, made into a string
/// only when one of them is called.
#[derive(Clone, Copy)]
enum Name {
    Key(Atom),
    Index(f64),
}

impl Writer {
    fn new() -> Writer {
        Writer {
            out: Text::default(),
            gap: Vec::new(),
            replacer: None,
            list: None,
            frames: Vec::new(),
            deep: ObjSet::default(),
            calls: 0,
            plans: std::array::from_fn(|_| None),
            without_to_json: [ShapeId::NONE; PLANS],
            left: ROUND,
            ask: 1 << 20,
            digits: String::new(),
        }
    }

    /// To be called before anything that may run a script or collect garbage:
    /// from here on nothing remembered about objects holds.
    fn forget(&mut self) {
        self.calls = self.calls.wrapping_add(1);
        self.plans = std::array::from_fn(|_| None);
        self.without_to_json = [ShapeId::NONE; PLANS];
    }

    /// Whether looking for `toJSON` would find nothing and run nothing.
    #[inline]
    fn lacks_to_json(&mut self, vm: &Vm, o: Obj) -> bool {
        let ob = vm.heap.obj(o);
        if ob.has(flag::EXOTIC) {
            return false;
        }
        let shape = ob.shape;
        let place = shape.0 as usize % PLANS;
        if self.without_to_json[place] == shape {
            return true;
        }
        let mut at = o;
        loop {
            let ob = vm.heap.obj(at);
            if ob.has(flag::EXOTIC) || vm.heap.shapes.find(ob.shape, Atom::TO_JSON).is_some() {
                return false;
            }
            at = vm.heap.shapes.proto(ob.shape);
            if at.is_none() {
                self.without_to_json[place] = shape;
                return true;
            }
        }
    }

    /// The first half of SerializeJSONProperty: `toJSON`, the replacer, and
    /// objects that stand for a primitive value.
    #[inline]
    fn prepare(&mut self, vm: &mut Vm, holder: Obj, name: Name, v: Value) -> Res<Value> {
        if self.replacer.is_none() && !v.is_object() && !v.is_bigint() {
            return Ok(v);
        }
        self.prepare_slow(vm, holder, name, v)
    }
    fn prepare_slow(&mut self, vm: &mut Vm, holder: Obj, name: Name, mut v: Value) -> Res<Value> {
        let text = |vm: &mut Vm| {
            let key = match name {
                Name::Key(key) => key,
                Name::Index(i) => vm.index_key(i),
            };
            vm.atom_str(key)
        };
        let ask = match v.as_object() {
            Some(o) => !self.lacks_to_json(vm, o),
            None => v.is_bigint(),
        };
        if ask {
            self.forget();
            vm.root(v);
            let f = vm.get_v(v, Atom::TO_JSON)?;
            if vm.is_callable(f) {
                let key = text(vm);
                v = vm.call(f, v, &[key])?;
            }
        }
        if let Some(f) = self.replacer {
            self.forget();
            vm.root(v);
            let key = text(vm);
            v = vm.call(f, holder.into(), &[key, v])?;
        }
        let Some(o) = v.as_object() else { return Ok(v) };
        match vm.heap.obj(o).kind {
            Kind::Number(_) => {
                self.forget();
                Ok(Value::num(vm.to_number(v)?))
            }
            Kind::StringObject(_) => {
                self.forget();
                Ok(vm.to_string(v)?.into())
            }
            Kind::Boolean(b) => Ok(b.into()),
            Kind::BigIntObject(b) => Ok(b.into()),
            _ => Ok(v),
        }
    }

    /// Whether a prepared value is left out of an object.
    #[inline]
    fn is_nothing(vm: &Vm, v: Value) -> bool {
        match v.unpack() {
            V::Undefined | V::Symbol(_) | V::Internal => true,
            V::Object(_) => vm.is_callable(v),
            _ => false,
        }
    }

    /// Writes a prepared value that is something. An array or object is only
    /// begun: its contents follow in later rounds.
    #[inline]
    fn emit(&mut self, vm: &mut Vm, v: Value) -> Res<()> {
        match v.unpack() {
            V::String(s) => {
                if vm.heap.str_len(s) > 1 << 20 {
                    self.forget();
                    vm.root(v);
                    vm.reserve(vm.heap.str_len(s) * 2)?;
                }
                self.out.quoted(vm.heap.view(s));
            }
            V::Int(n) => self
                .out
                .latin1(number::write_int(n, &mut [0; 12]).as_bytes()),
            V::Double(x) => {
                if x.is_finite() {
                    self.digits.clear();
                    number::push_number(&mut self.digits, x);
                    self.out.latin1(self.digits.as_bytes());
                } else {
                    self.out.latin1(b"null");
                }
            }
            V::Bool(true) => self.out.latin1(b"true"),
            V::Bool(false) => self.out.latin1(b"false"),
            V::Object(o) => return self.begin(vm, o),
            V::BigInt(_) => return Err(vm.type_error("Do not know how to serialize a BigInt")),
            V::Null | V::Undefined | V::Symbol(_) | V::Internal => self.out.latin1(b"null"),
        }
        Ok(())
    }

    fn begin(&mut self, vm: &mut Vm, o: Obj) -> Res<()> {
        let v = Value::object(o);
        if matches!(vm.heap.obj(o).kind, Kind::RawJson) {
            if let Some(s) = vm.own_data(o, Atom::RAW_JSON).and_then(Value::as_string) {
                self.out.text(vm.heap.view(s));
            }
            return Ok(());
        }
        if self.frames.iter().take(SHALLOW).any(|f| f.o == o) || self.deep.contains(&o) {
            return Err(vm.type_error("Converting circular structure to JSON"));
        }
        vm.root(v);
        let mark = vm.mark();
        let walk = if let Kind::Array(len) = vm.heap.obj(o).kind {
            Walk::Array {
                at: 0.0,
                len: f64::from(len),
            }
        } else if vm.is_array(v)? {
            self.forget();
            Walk::Array {
                at: 0.0,
                len: vm.length_of(o)?,
            }
        } else if let Some(keys) = &self.list {
            Walk::Keys {
                keys: keys.clone(),
                at: 0,
            }
        } else {
            let ob = vm.heap.obj(o);
            if ob.has(flag::EXOTIC | flag::LAZY) {
                self.forget();
                Walk::Keys {
                    keys: enumerable_keys(vm, o)?.into(),
                    at: 0,
                }
            } else {
                let only_shape = ob.elems().is_empty() && ob.sparse.is_none();
                let shape = only_shape.then_some(ob.shape);
                match shape.and_then(|s| self.plan(vm, s)) {
                    Some(plan) => Walk::Plan { plan, at: 0 },
                    None => Walk::Keys {
                        keys: enumerable_keys(vm, o)?.into(),
                        at: 0,
                    },
                }
            }
        };
        self.out.byte(if matches!(walk, Walk::Array { .. }) {
            b'['
        } else {
            b'{'
        });
        if self.frames.len() >= SHALLOW {
            self.deep.insert(o);
        }
        self.frames.push(Frame {
            o,
            walk,
            any: false,
            calls: self.calls,
            mark,
        });
        Ok(())
    }

    /// How objects of a shape are written, unless their properties have
    /// another order than the shape keeps.
    fn plan(&mut self, vm: &Vm, shape: ShapeId) -> Option<Rc<Plan>> {
        let place = shape.0 as usize % PLANS;
        if let Some((s, plan)) = &self.plans[place] {
            if *s == shape {
                return Some(plan.clone());
            }
        }
        let mut props = Vec::with_capacity(vm.heap.shapes.get(shape).count as usize);
        let mut text = Text::default();
        for (slot, p) in vm.heap.shapes.props(shape) {
            if p.attrs & attr::E == 0 || p.key.is_symbol() {
                continue;
            }
            let from = text.len() as u32;
            // An index is an element and never in a shape; were one here, the
            // empty part sends it the long way.
            if !p.key.is_index() {
                if is_large_index(vm, p.key) {
                    return None;
                }
                if let name @ View::Latin1(_) = vm.heap.atoms.string(p.key).view() {
                    text.quoted(name);
                    text.byte(b':');
                    if !self.gap.is_empty() {
                        text.byte(b' ');
                    }
                }
            }
            let accessor = p.attrs & attr::ACCESSOR != 0;
            props.push(Planned {
                key: p.key,
                slot,
                accessor,
                text: (from, text.len() as u32),
            });
        }
        let plan = Rc::new(Plan {
            props,
            text: text.narrow,
        });
        self.plans[place] = Some((shape, plan.clone()));
        Some(plan)
    }

    fn quoted_key(&mut self, vm: &mut Vm, key: Atom) {
        if let Some(i) = key.index() {
            self.digits.clear();
            number::push_number(&mut self.digits, f64::from(i));
            self.out.byte(b'"');
            self.out.latin1(self.digits.as_bytes());
            self.out.byte(b'"');
        } else {
            self.out.quoted(vm.heap.atoms.string(key).view());
        }
        self.out.byte(b':');
        if !self.gap.is_empty() {
            self.out.byte(b' ');
        }
    }

    /// The comma before a member that is not the first, and the new line.
    #[inline]
    fn separate(&mut self) {
        let depth = self.frames.len();
        if let Some(f) = self.frames.last_mut() {
            if f.any {
                self.out.byte(b',');
            }
            f.any = true;
        }
        if !self.gap.is_empty() {
            self.new_line(depth);
        }
    }
    fn new_line(&mut self, depth: usize) {
        self.out.byte(b'\n');
        for _ in 0..depth {
            self.out.units(&self.gap);
        }
    }

    fn end(&mut self, bracket: u8) {
        if let Some(f) = self.frames.pop() {
            if f.any && !self.gap.is_empty() {
                self.new_line(self.frames.len());
            }
            if self.frames.len() >= SHALLOW {
                self.deep.remove(&f.o);
            }
        }
        self.out.byte(bracket);
    }

    /// Reads a property by name; `plain` objects first the quick way.
    #[inline]
    fn fetch(&mut self, vm: &mut Vm, o: Obj, key: Atom) -> Res<Value> {
        let ob = vm.heap.obj(o);
        if !ob.has(flag::EXOTIC) {
            if let Some(i) = key.index() {
                if let Some(&v) = ob.elems().get(i as usize) {
                    if !v.is_empty() {
                        return Ok(v);
                    }
                }
            } else if let Some(v) = vm.own_data(o, key) {
                return Ok(v);
            }
        }
        self.forget();
        vm.get(o, key)
    }

    /// Looks at the clock, the heap and the length of what has been written.
    #[cold]
    #[inline(never)]
    fn pause(&mut self, vm: &mut Vm) -> Res<()> {
        self.left = ROUND;
        self.forget();
        if self.out.len() > self.ask {
            if self.out.len() > MAX_STRING {
                return Err(vm.range_error("Invalid string length"));
            }
            let size = if self.out.is_wide { 2 } else { 1 };
            vm.reserve(self.out.len() * size * 2)?;
            self.ask = (self.out.len() * 2).min(MAX_STRING);
        }
        vm.poll()
    }

    /// One round: the next part of the innermost array or object.
    fn step(&mut self, vm: &mut Vm) -> Res<()> {
        self.left -= 1;
        if self.left == 0 || self.out.len() > self.ask {
            self.pause(vm)?;
        }
        let Some(f) = self.frames.last_mut() else {
            return Ok(());
        };
        vm.release(f.mark);
        let o = f.o;
        match &mut f.walk {
            Walk::Array { at, len } => {
                if at >= len {
                    self.end(b']');
                    return Ok(());
                }
                let i = *at;
                *at += 1.0;
                let ob = vm.heap.obj(o);
                let quick = match ob.kind {
                    Kind::Array(_) if ob.sparse.is_none() => ob
                        .elems()
                        .get(i as usize)
                        .copied()
                        .filter(|v| !v.is_empty()),
                    _ => None,
                };
                let v = match quick {
                    Some(v) => v,
                    None => {
                        self.forget();
                        vm.get_index(o, i)?
                    }
                };
                let v = self.prepare(vm, o, Name::Index(i), v)?;
                self.separate();
                if Self::is_nothing(vm, v) {
                    self.out.latin1(b"null");
                    return Ok(());
                }
                self.emit(vm, v)
            }
            Walk::Plan { plan, at } => {
                let Some(p) = plan.props.get(*at) else {
                    self.end(b'}');
                    return Ok(());
                };
                *at += 1;
                let (key, part) = (p.key, p.text);
                let quick = (f.calls == self.calls && !p.accessor).then_some(p.slot);
                let v = match quick {
                    Some(slot) => vm.heap.obj(o).slot(slot),
                    None => self.fetch(vm, o, key)?,
                };
                let v = self.prepare(vm, o, Name::Key(key), v)?;
                if Self::is_nothing(vm, v) {
                    return Ok(());
                }
                self.separate();
                match self.frames.last() {
                    Some(Frame {
                        walk: Walk::Plan { plan, .. },
                        ..
                    }) if part.0 < part.1 => {
                        self.out
                            .latin1(&plan.text[part.0 as usize..part.1 as usize]);
                    }
                    _ => self.quoted_key(vm, key),
                }
                self.emit(vm, v)
            }
            Walk::Keys { keys, at } => {
                let Some(&key) = keys.get(*at) else {
                    self.end(b'}');
                    return Ok(());
                };
                *at += 1;
                let v = self.fetch(vm, o, key)?;
                let v = self.prepare(vm, o, Name::Key(key), v)?;
                if Self::is_nothing(vm, v) {
                    return Ok(());
                }
                self.separate();
                self.quoted_key(vm, key);
                self.emit(vm, v)
            }
        }
    }

    /// Writes everything; false when the value itself is nothing.
    fn run(&mut self, vm: &mut Vm, v: Value) -> Res<bool> {
        let holder = match self.replacer {
            // Only the replacer ever gets to see the object around the value.
            Some(_) => {
                let holder = vm.new_object();
                vm.put_new(holder, Atom::EMPTY, v, attr::ALL);
                holder
            }
            None => Obj::NONE,
        };
        let v = self.prepare(vm, holder, Name::Key(Atom::EMPTY), v)?;
        if Self::is_nothing(vm, v) {
            return Ok(false);
        }
        self.emit(vm, v)?;
        while !self.frames.is_empty() {
            self.step(vm)?;
        }
        Ok(true)
    }

    fn finish(self, vm: &mut Vm) -> Res<Value> {
        if self.out.len() > MAX_STRING {
            return Err(vm.range_error("Invalid string length"));
        }
        Ok(if self.out.is_wide {
            vm.new_units(self.out.wide)
        } else {
            vm.new_latin1(self.out.narrow)
        })
    }
}

/// `JSON.stringify(v)` for the engine's own use and the host's: undefined when
/// there is nothing to write.
#[allow(dead_code)]
pub(crate) fn stringify(vm: &mut Vm, v: Value) -> Res<Value> {
    vm.root(v);
    let mut w = Writer::new();
    if w.run(vm, v)? {
        w.finish(vm)
    } else {
        Ok(Value::UNDEFINED)
    }
}

fn json_stringify(vm: &mut Vm, c: &Call) -> Res<Value> {
    let mut w = Writer::new();
    let replacer = c.arg(vm, 1);
    if let Some(o) = replacer.as_object() {
        if vm.is_callable(replacer) {
            w.replacer = Some(replacer);
        } else if vm.is_array(replacer)? {
            w.list = Some(property_list(vm, o)?);
        }
    }
    let mut space = c.arg(vm, 2);
    if let Some(o) = space.as_object() {
        match vm.heap.obj(o).kind {
            Kind::Number(_) => space = Value::num(vm.to_number(space)?),
            Kind::StringObject(_) => space = vm.to_string(space)?.into(),
            _ => {}
        }
    }
    if space.is_number() {
        let n = vm.to_integer(space)?.clamp(0.0, 10.0);
        w.gap = vec![0x20; n as usize];
    } else if let Some(s) = space.as_string() {
        w.gap = vm.heap.view(s).units().take(10).collect();
    }
    let v = c.arg(vm, 0);
    if w.run(vm, v)? {
        w.finish(vm)
    } else {
        Ok(Value::UNDEFINED)
    }
}

impl Vm {
    /// `JSON.stringify` of a value, for native code: `undefined` when it has no
    /// JSON.
    pub fn write_json(&mut self, v: Value) -> Res<Value> {
        let mut w = Writer::new();
        if w.run(self, v)? {
            w.finish(self)
        } else {
            Ok(Value::UNDEFINED)
        }
    }
}

/// The names in a replacer array, each once.
fn property_list(vm: &mut Vm, o: Obj) -> Res<Rc<[Atom]>> {
    let len = vm.length_of(o)?;
    let mut seen = AtomSet::default();
    let mut list = Vec::new();
    let mut i = 0.0;
    while i < len {
        vm.tick()?;
        let v = vm.get_index(o, i)?;
        i += 1.0;
        let counts = match v.as_object() {
            Some(o) => matches!(vm.heap.obj(o).kind, Kind::Number(_) | Kind::StringObject(_)),
            None => v.is_string() || v.is_number(),
        };
        if counts {
            let s = vm.to_string(v)?;
            let key = vm.heap.str_atom(s);
            if seen.insert(key) {
                list.push(key);
            }
        }
    }
    Ok(list.into())
}
