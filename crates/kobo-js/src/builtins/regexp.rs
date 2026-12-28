//! `RegExp`, its prototype, and the pattern side of the string methods.
//!
//! The language describes `replace`, `match`, `split` and the others through
//! `exec`, one result object per match, because a script may replace every
//! step. Nearly none does. So each of these methods first asks whether the
//! pattern is untouched ([`plain`]), and if it is, runs the matcher in a loop
//! and works from positions alone; the described way is the other branch.

use super::string::{advance, check_parts, cut, is_space, pieces, Piece, StrBuf};
use crate::atom::{sym, Atom, JsStr, View};
use crate::data::{IterData, IterKind, Kind, RegExpData};
use crate::heap::Object;
use crate::regexp::{self, Flags, Program, Stop};
use crate::shape::attr;
use crate::value::{Obj, Res, Str, Value};
use crate::vm::{Call, Vm};
use crate::watch::Ended;
use std::rc::Rc;

const UNSET: u32 = u32::MAX;

// ---- What this module keeps ----
//
// A row of values in `vm.roots`, where the collector finds them. The
// constructor's number says where the row starts. The first part is what
// `RegExp.$1` and its old companions read.

/// What `RegExp.input` answers. [`Value::EMPTY`] when the last match was made
/// by a subclass, which these properties must not tell about.
const INPUT: usize = 0;
/// The string the positions below belong to, or [`Value::EMPTY`].
const SUBJECT: usize = 1;
/// How many groups have positions, at most [`KEPT`].
const COUNT: usize = 2;
const PAREN: usize = 3;
const POSITIONS: usize = 5;
/// The whole match and `$1` to `$9`.
const KEPT: usize = 10;
/// Objects whose shapes new ones are made with: a pattern, and the results
/// of `exec` without and with indices.
const PATTERN: usize = POSITIONS + 2 * KEPT;
const RESULT: usize = PATTERN + 1;
const RESULT_WITH_INDICES: usize = PATTERN + 2;
/// The getters behind [`FLAG_NAMES`], to notice when one is replaced.
const GETTERS: usize = PATTERN + 3;
/// The prototype's shape as it was made, and the slots of `exec` and the
/// getters in it.
const SHAPE: usize = GETTERS + 9;
const SLOTS: usize = SHAPE + 1;
/// The library's own methods, by the numbers `string.rs` asks for them with.
pub(crate) const MATCH: usize = SLOTS + 10;
pub(crate) const REPLACE: usize = MATCH + 1;
pub(crate) const SPLIT: usize = MATCH + 2;
const SPECIES: usize = MATCH + 3;
/// An object with one pattern for every literal that has run, by source.
const LITERALS: usize = MATCH + 4;
const ROW: usize = MATCH + 5;

const FLAG_NAMES: [Atom; 9] = [
    Atom::FLAGS,
    Atom::HAS_INDICES,
    Atom::GLOBAL,
    Atom::IGNORE_CASE,
    Atom::MULTILINE,
    Atom::DOT_ALL,
    Atom::UNICODE,
    Atom::UNICODE_SETS,
    Atom::STICKY,
];

#[inline]
fn row(vm: &Vm) -> usize {
    match vm.heap.obj(vm.intr.regexp).kind {
        Kind::Native { data, .. } => data as usize,
        _ => 0,
    }
}
#[inline]
fn kept(vm: &Vm, i: usize) -> Value {
    vm.roots[row(vm) + i]
}
#[inline]
fn kept_obj(vm: &Vm, i: usize) -> Obj {
    kept(vm, i).as_object().unwrap_or(vm.intr.regexp_proto)
}

// ---- Asking whether something is untouched ----

/// No own properties, the library's prototype, `lastIndex` writable.
#[inline]
fn plain_object(vm: &Vm, o: Obj) -> bool {
    vm.heap.obj(o).shape == vm.heap.obj(kept_obj(vm, PATTERN)).shape
}

/// Whether `exec` and everything `flags` reads are the library's own, so that
/// a pattern's methods can work from what is inside it.
fn plain(vm: &mut Vm, re: Obj) -> bool {
    if !plain_object(vm, re) || !matches!(vm.heap.obj(re).kind, Kind::RegExp(_)) {
        return false;
    }
    let at = row(vm);
    let proto = vm.intr.regexp_proto;
    let exec = Value::object(vm.intr.regexp_exec);
    let shape = vm.heap.obj(proto).shape;
    let slot = |vm: &Vm, i: usize| vm.roots[at + SLOTS + i].as_index().unwrap_or(0);
    // As long as the prototype has its first shape, the slots are known.
    if vm.roots[at + SHAPE] == Value::from_u32(shape.0)
        && vm.heap.shapes.get(shape).count > slot(vm, 9)
    {
        let o = vm.heap.obj(proto);
        if o.slot(slot(vm, 0)) != exec {
            return false;
        }
        return (0..9)
            .all(|i| getter_in(vm, o.slot(slot(vm, i + 1))) == Some(vm.roots[at + GETTERS + i]));
    }
    if vm.own_data(proto, Atom::EXEC) != Some(exec) {
        return false;
    }
    FLAG_NAMES
        .iter()
        .enumerate()
        .all(|(i, &name)| own_getter(vm, proto, name) == Some(vm.roots[at + GETTERS + i]))
}
#[inline]
fn getter_in(vm: &Vm, pair: Value) -> Option<Value> {
    pair.as_env().map(|e| vm.heap.env(e).get(0))
}
fn own_getter(vm: &mut Vm, o: Obj, key: Atom) -> Option<Value> {
    let shape = vm.heap.obj(o).shape;
    let (slot, attrs) = vm.heap.shapes.find_quick(shape, key)?;
    if attrs & attr::ACCESSOR == 0 {
        return None;
    }
    getter_in(vm, vm.heap.obj(o).slot(slot))
}

/// Whether copying a pattern through its constructor, as `split` and
/// `matchAll` do, would run nothing but the library.
fn plain_species(vm: &mut Vm) -> bool {
    let (proto, ctor) = (vm.intr.regexp_proto, vm.intr.regexp);
    vm.own_data(proto, Atom::CONSTRUCTOR) == Some(ctor.into())
        && own_getter(vm, ctor, sym::SPECIES) == Some(kept(vm, SPECIES))
        && vm.own_data(proto, sym::MATCH).is_some()
}

/// The pattern `v` when `f` is the library's own method `which`, which can
/// then be entered directly.
#[inline]
pub(crate) fn own_method(vm: &Vm, f: Value, which: usize, v: Value) -> Option<Obj> {
    if f == kept(vm, which) {
        v.as_object()
    } else {
        None
    }
}

/// `IsRegExp`
pub(crate) fn is_regexp(vm: &mut Vm, v: Value) -> Res<bool> {
    let Some(o) = v.as_object() else {
        return Ok(false);
    };
    let m = vm.get(o, sym::MATCH)?;
    if !m.is_undefined() {
        return Ok(vm.truthy(m));
    }
    Ok(matches!(vm.heap.obj(o).kind, Kind::RegExp(_)))
}

// ---- Making patterns ----

/// The flags as the `flags` getter spells them.
fn flags_text(vm: &mut Vm, f: Flags) -> Str {
    let mut text = [0_u8; 8];
    let mut n = 0;
    let all = [
        (f.has_indices, b'd'),
        (f.global, b'g'),
        (f.ignore_case, b'i'),
        (f.multiline, b'm'),
        (f.dot_all, b's'),
        (f.unicode, b'u'),
        (f.unicode_sets, b'v'),
        (f.sticky, b'y'),
    ];
    for (_, letter) in all.into_iter().filter(|(on, _)| *on) {
        text[n] = letter;
        n += 1;
    }
    let atom = vm.heap.atoms.intern(View::Latin1(&text[..n]));
    vm.heap.name(atom)
}

fn owned(s: View<'_>) -> JsStr {
    match s {
        View::Latin1(b) => JsStr::Latin1(b.into()),
        View::Wide(w) => JsStr::Wide(w.into()),
    }
}

/// How many compiled patterns are remembered. Pages that build patterns from
/// data would otherwise fill the memory with them.
const REMEMBERED: usize = 512;

fn make_data(vm: &mut Vm, source: Str, flags: Str, legacy: bool) -> Res<RegExpData> {
    let Some(f) = Flags::parse(vm.heap.view(flags)) else {
        let text = vm.heap.text(flags);
        return Err(vm.syntax_error(&format!(
            "Invalid flags supplied to RegExp constructor '{text}'"
        )));
    };
    let text = flags_text(vm, f);
    // Whether a pattern is global or sticky makes no difference to its code.
    let matter = flags_text(
        vm,
        Flags {
            has_indices: false,
            global: false,
            sticky: false,
            ..f
        },
    );
    let key = (owned(vm.heap.view(source)), owned(vm.heap.view(matter)));
    let program = match vm.regexp_cache.get(&key) {
        Some(p) => p.clone(),
        None => {
            let program = match regexp::compile(key.0.view(), f) {
                Ok(p) => Rc::new(p),
                Err(message) => return Err(vm.syntax_error(&message)),
            };
            if vm.regexp_cache.len() >= REMEMBERED {
                vm.regexp_cache.clear();
            }
            vm.heap.note(program.bytes());
            vm.regexp_cache.insert(key, program.clone());
            program
        }
    };
    Ok(RegExpData {
        source,
        flags: f,
        flags_text: text,
        program,
        legacy,
    })
}

/// A pattern object with the library's prototype, not yet in the heap.
#[inline]
fn pattern(vm: &mut Vm, data: RegExpData) -> Object {
    let shape = vm.heap.obj(kept_obj(vm, PATTERN)).shape;
    let mut o = Object::new(shape, Kind::RegExp(Box::new(data)));
    vm.heap.make_slots(&mut o, std::iter::once(Value::ZERO));
    o
}

/// What `/source/flags` in a program evaluates to. It runs every time the
/// literal is reached, so the second time costs one lookup. The object is not
/// protected; the interpreter stores it at once.
pub(crate) fn new_regexp(vm: &mut Vm, source: Atom, flags: Atom) -> Res<Value> {
    let known = kept_obj(vm, LITERALS);
    let earlier = if source.is_index() {
        None
    } else {
        vm.own_data(known, source)
    };
    if let Some(o) = earlier.and_then(Value::as_object) {
        let text = vm.heap.name(flags);
        if let Kind::RegExp(d) = &vm.heap.head(o).kind {
            if d.flags_text == text || Flags::parse(vm.heap.peek(text)) == Some(d.flags) {
                let data = RegExpData {
                    source: d.source,
                    flags: d.flags,
                    flags_text: d.flags_text,
                    program: d.program.clone(),
                    legacy: true,
                };
                let o = pattern(vm, data);
                return Ok(vm.heap.raw_object(o).into());
            }
        }
    }
    let (s, f) = (vm.heap.name(source), vm.heap.name(flags));
    let make = |vm: &mut Vm| -> Res<Obj> {
        let data = make_data(vm, s, f, true)?;
        let o = pattern(vm, data);
        Ok(vm.heap.object(o))
    };
    let result = make(vm)?;
    if !source.is_index() {
        let copy = make(vm)?;
        let shape = vm.heap.obj(known).shape;
        match vm.heap.shapes.find_quick(shape, source) {
            Some((slot, _)) => vm.heap.set_slot(known, slot, copy.into()),
            None => vm.put_new(known, source, copy.into(), attr::ALL),
        }
    }
    Ok(result.into())
}

/// `RegExpCreate` with values as a script gives them.
pub fn create(vm: &mut Vm, source: Value, flags: Value) -> Res<Value> {
    let empty = vm.heap.name(Atom::EMPTY);
    let source = if source.is_undefined() {
        empty
    } else {
        vm.to_string(source)?
    };
    let flags = if flags.is_undefined() {
        empty
    } else {
        vm.to_string(flags)?
    };
    let data = make_data(vm, source, flags, true)?;
    let o = pattern(vm, data);
    Ok(vm.heap.object(o).into())
}

/// Source and flags of a pattern object.
fn inside(vm: &Vm, v: Value) -> Option<(Str, Str)> {
    match &vm.heap.head(v.as_object()?).kind {
        Kind::RegExp(d) => Some((d.source, d.flags_text)),
        _ => None,
    }
}

fn construct(vm: &mut Vm, c: &Call) -> Res<Value> {
    let (p, f) = (c.arg(vm, 0), c.arg(vm, 1));
    let like = is_regexp(vm, p)?;
    let mut new_target = c.new_target;
    if new_target.is_undefined() {
        new_target = c.func.into();
        if like && f.is_undefined() {
            let ctor = vm.get_v(p, Atom::CONSTRUCTOR)?;
            if ctor == new_target {
                return Ok(p);
            }
        }
    }
    let (source, flags) = if let Some((source, flags)) = inside(vm, p) {
        (
            source.into(),
            if f.is_undefined() { flags.into() } else { f },
        )
    } else if like {
        let source = vm.get_v(p, Atom::SOURCE)?;
        (
            source,
            if f.is_undefined() {
                vm.get_v(p, Atom::FLAGS)?
            } else {
                f
            },
        )
    } else {
        (p, f)
    };
    let own = new_target == Value::object(vm.intr.regexp);
    let proto = if own {
        vm.intr.regexp_proto
    } else {
        vm.proto_from(new_target, |i| i.regexp_proto)?
    };
    let result = create(vm, source, flags)?;
    if !own {
        let Some(o) = result.as_object() else {
            return Ok(result);
        };
        if let Kind::RegExp(d) = &mut vm.heap.obj_mut(o).kind {
            d.legacy = false;
        }
        if proto != vm.intr.regexp_proto {
            let shape = vm.shape_of(proto);
            let shape = vm.heap.shapes.add(shape, Atom::LAST_INDEX, attr::W);
            vm.heap.obj_mut(o).shape = shape;
        }
    }
    Ok(result)
}

fn compile(vm: &mut Vm, c: &Call) -> Res<Value> {
    let Some((o, legacy)) = c
        .this
        .as_object()
        .and_then(|o| match &vm.heap.head(o).kind {
            Kind::RegExp(d) => Some((o, d.legacy)),
            _ => None,
        })
    else {
        return Err(vm.type_error("RegExp.prototype.compile needs a regular expression"));
    };
    if vm.realm_of(o) != vm.realm() {
        return Err(vm.type_error("RegExp.prototype.compile does not work on another realm's"));
    }
    if !legacy {
        return Err(vm.type_error("RegExp.prototype.compile does not work on subclasses"));
    }
    let (p, f) = (c.arg(vm, 0), c.arg(vm, 1));
    let empty = vm.heap.name(Atom::EMPTY);
    let (source, flags) = match inside(vm, p) {
        Some(_) if !f.is_undefined() => {
            return Err(vm.type_error("Flags cannot be given together with a regular expression"));
        }
        Some(both) => both,
        None => {
            let source = if p.is_undefined() {
                empty
            } else {
                vm.to_string(p)?
            };
            (
                source,
                if f.is_undefined() {
                    empty
                } else {
                    vm.to_string(f)?
                },
            )
        }
    };
    let data = make_data(vm, source, flags, true)?;
    if let Kind::RegExp(d) = &mut vm.heap.obj_mut(o).kind {
        **d = data;
    }
    set_last_index(vm, o, 0)?;
    Ok(c.this)
}

fn escape(vm: &mut Vm, c: &Call) -> Res<Value> {
    let Some(s) = c.arg(vm, 0).as_string() else {
        return Err(vm.type_error("RegExp.escape needs a string"));
    };
    let mut out = StrBuf::with_capacity(vm.heap.str_len(s) + 8);
    // At most six units come out for one that goes in.
    out.check(vm, vm.heap.str_len(s))?;
    let hex = |out: &mut StrBuf, u: u16| {
        if u < 256 {
            out.push_str(&format!("\\x{u:02x}"));
        } else {
            out.push_str(&format!("\\u{u:04x}"));
        }
    };
    let view = vm.heap.view(s);
    let mut i = 0;
    while i < view.len() {
        let (code, size) = view.code_point(i);
        if size == 2 {
            out.push_code(code);
            i += 2;
            continue;
        }
        let u = code as u16;
        match u8::try_from(u).unwrap_or(0) {
            b'0'..=b'9' | b'a'..=b'z' | b'A'..=b'Z' if i == 0 => hex(&mut out, u),
            b'^' | b'$' | b'\\' | b'.' | b'*' | b'+' | b'?' | b'(' | b')' | b'[' | b']' | b'{'
            | b'}' | b'|' | b'/' => {
                out.push_str("\\");
                out.push_unit(u);
            }
            b'\t' => out.push_str("\\t"),
            b'\n' => out.push_str("\\n"),
            0x0B => out.push_str("\\v"),
            0x0C => out.push_str("\\f"),
            b'\r' => out.push_str("\\r"),
            b',' | b'-' | b'=' | b'<' | b'>' | b'#' | b'&' | b'!' | b'%' | b':' | b';' | b'@'
            | b'~' | b'\'' | b'`' | b'"' => {
                hex(&mut out, u);
            }
            _ if is_space(u) || (0xD800..0xE000).contains(&u) => hex(&mut out, u),
            _ => out.push_unit(u),
        }
        i += 1;
    }
    out.check(vm, 0)?;
    Ok(out.finish(vm))
}

// ---- Matching ----

/// What a method needs from a pattern, taken out because the object may be
/// changed by whatever the method calls.
struct Rx {
    program: Rc<Program>,
    flags: Flags,
    legacy: bool,
}
impl Rx {
    fn of(vm: &Vm, o: Obj) -> Option<Rx> {
        match &vm.heap.head(o).kind {
            Kind::RegExp(d) => Some(Rx {
                program: d.program.clone(),
                flags: d.flags,
                legacy: d.legacy,
            }),
            _ => None,
        }
    }
    fn unicode(&self) -> bool {
        self.flags.unicode || self.flags.unicode_sets
    }
    /// How many positions a match has.
    fn width(&self) -> usize {
        self.program.captures * 2
    }
}

/// Runs the matcher on a string in one piece. Positions are left in
/// `vm.regexp_scratch.caps`.
#[inline]
fn run(vm: &mut Vm, program: &Program, s: Str, start: usize, sticky: bool) -> Res<bool> {
    let watch = &mut vm.watch;
    let mut tick = || watch.is_over();
    let len = vm.heap.str_len(s);
    let found = regexp::exec(
        program,
        vm.heap.peek(s),
        start,
        sticky,
        &mut vm.regexp_scratch,
        &mut tick,
    );
    // A search that ends before it has to look at the time still counts.
    let end = match found {
        Ok(true) => vm.regexp_scratch.caps[1] as usize,
        _ if sticky => start,
        _ => len,
    };
    vm.heap.work(end.saturating_sub(start) >> 2);
    match found {
        Ok(found) => Ok(found),
        Err(Stop::Interrupted) => Err(vm.end(Ended::Time)),
        Err(Stop::TooDeep) => Err(vm.range_error("Regular expression too complex for this text")),
    }
}
/// Looks for the first match in a text that is no string of a script, for what
/// the page around it matches by such an expression. The answer has the places
/// of the groups, without the whole match, and the search counts against the
/// time of the script that asked.
pub fn find(vm: &mut Vm, program: &Program, text: &[u16]) -> Res<Option<Vec<Group>>> {
    let mut scratch = regexp::Scratch::default();
    let watch = &mut vm.watch;
    let mut tick = || watch.is_over();
    let found = regexp::exec(program, View::Wide(text), 0, false, &mut scratch, &mut tick);
    vm.heap.work(text.len() >> 2);
    match found {
        Ok(false) => return Ok(None),
        Ok(true) => {}
        Err(Stop::Interrupted) => return Err(vm.end(Ended::Time)),
        Err(Stop::TooDeep) => {
            return Err(vm.range_error("Regular expression too complex for this text"))
        }
    }
    let groups = scratch.caps[2..program.captures * 2].chunks_exact(2);
    let place = |p: &[u32]| (p[0] != UNSET).then_some((p[0] as usize, p[1] as usize));
    Ok(Some(groups.map(place).collect()))
}
/// Where a group matched, if it took part.
pub type Group = Option<(usize, usize)>;
/// Start and end of the match just made.
#[inline]
fn whole(vm: &Vm) -> (usize, usize) {
    let caps = &vm.regexp_scratch.caps;
    (caps[0] as usize, caps[1] as usize)
}

/// Remembers a match for `RegExp.$1` and the like.
fn remember(vm: &mut Vm, s: Str, caps: &[u32], legacy: bool) {
    let at = row(vm);
    let kept = &mut vm.roots[at..at + PATTERN];
    if !legacy {
        kept[INPUT] = Value::EMPTY;
        kept[SUBJECT] = Value::EMPTY;
        return;
    }
    kept[INPUT] = s.into();
    kept[SUBJECT] = s.into();
    let place = |p: u32| {
        if p == UNSET {
            Value::UNDEFINED
        } else {
            Value::int(p as i32)
        }
    };
    let n = caps.len().min(2 * KEPT);
    kept[COUNT] = Value::from_usize(n / 2);
    for (to, &p) in kept[POSITIONS..].iter_mut().zip(&caps[..n]) {
        *to = place(p);
    }
    // Without groups the last one is empty.
    let last = if caps.len() > 2 {
        [caps[caps.len() - 2], caps[caps.len() - 1]]
    } else {
        [UNSET; 2]
    };
    kept[PAREN] = place(last[0]);
    kept[PAREN + 1] = place(last[1]);
}
/// The same for the positions the matcher just left.
fn remember_last(vm: &mut Vm, s: Str, rx: &Rx) {
    let caps = std::mem::take(&mut vm.regexp_scratch.caps);
    remember(vm, s, &caps[..rx.width()], rx.legacy);
    vm.regexp_scratch.caps = caps;
}

/// `lastIndex` is the first property every pattern gets and can never be
/// deleted or become an accessor, so it always is in slot 0.
fn set_last_index(vm: &mut Vm, re: Obj, n: usize) -> Res<()> {
    if !plain_object(vm, re) {
        let shape = vm.heap.obj(re).shape;
        let writable = vm
            .heap
            .shapes
            .find_quick(shape, Atom::LAST_INDEX)
            .is_some_and(|(_, a)| a & attr::W != 0);
        if !writable {
            return Err(vm.type_error(
                "Cannot assign to read only property 'lastIndex' of a regular expression",
            ));
        }
    }
    vm.heap.set_slot(re, 0, Value::from_usize(n));
    Ok(())
}

/// `RegExpBuiltinExec` as far as the positions. `re` has to be a pattern.
fn exec_positions(vm: &mut Vm, re: Obj, s: Str) -> Res<Option<Rx>> {
    let last = vm.heap.obj(re).slot(0);
    let last = match last.as_index() {
        Some(n) => f64::from(n),
        None => {
            // Its own conversion may put something else in the slot.
            vm.root(last);
            vm.to_length(last)?
        }
    };
    let Some(rx) = Rx::of(vm, re) else {
        return Ok(None);
    };
    let stateful = rx.flags.global || rx.flags.sticky;
    let start = if stateful { last } else { 0.0 };
    vm.heap.flatten(s);
    if start > vm.heap.str_len(s) as f64
        || !run(vm, &rx.program, s, start as usize, rx.flags.sticky)?
    {
        if stateful {
            set_last_index(vm, re, 0)?;
        }
        return Ok(None);
    }
    if stateful {
        let end = whole(vm).1;
        set_last_index(vm, re, end)?;
    }
    remember_last(vm, s, &rx);
    Ok(Some(rx))
}

/// Part of a string as a value nobody protects yet.
#[inline]
fn part(vm: &mut Vm, s: Str, from: u32, to: u32) -> Value {
    if from == UNSET {
        Value::UNDEFINED
    } else if from >= to {
        vm.heap.name(Atom::EMPTY).into()
    } else {
        vm.heap.raw_substring(s, from as usize, to as usize).into()
    }
}

/// The `groups` object: what `value` gives for each name's group.
fn groups_object(
    vm: &mut Vm,
    rx: &Rx,
    caps: &[u32],
    mut value: impl FnMut(&mut Vm, u32, u32) -> Value,
) -> Value {
    if rx.program.names.is_empty() {
        return Value::UNDEFINED;
    }
    let o = vm.new_with(Obj::NONE, Kind::PLAIN);
    for (name, numbers) in &rx.program.names {
        let (a, b) = named(caps, numbers);
        let v = if a == UNSET {
            Value::UNDEFINED
        } else {
            value(vm, a, b)
        };
        let key = vm.heap.atoms.intern(name.view());
        vm.put_new(o, key, v, attr::ALL);
    }
    o.into()
}
/// The positions of whichever group of one name took part.
fn named(caps: &[u32], numbers: &[u32]) -> (u32, u32) {
    let taken = numbers
        .iter()
        .map(|&n| n as usize * 2)
        .find(|&n| caps[n] != UNSET);
    taken.map_or((UNSET, UNSET), |n| (caps[n], caps[n + 1]))
}

/// The array `exec` returns for the positions the matcher just left.
fn result_array(vm: &mut Vm, rx: &Rx, s: Str) -> Value {
    let caps = std::mem::take(&mut vm.regexp_scratch.caps);
    let n = rx.program.captures;
    let mut elems = Vec::with_capacity(n);
    for c in caps[..rx.width()].chunks_exact(2) {
        elems.push(part(vm, s, c[0], c[1]));
    }
    let groups = groups_object(vm, rx, &caps, |vm, a, b| part(vm, s, a, b));
    let which = if rx.flags.has_indices {
        RESULT_WITH_INDICES
    } else {
        RESULT
    };
    let shape = vm.heap.obj(kept_obj(vm, which)).shape;
    let mut o = Object::new(shape, Kind::Array(n as u32));
    vm.heap.fill(&mut o, elems.into_iter());
    let mut named = [Value::int(caps[0] as i32), s.into(), groups, Value::EMPTY];
    if rx.flags.has_indices {
        let pair = |vm: &mut Vm, a: u32, b: u32| -> Value {
            vm.new_array(vec![Value::int(a as i32), Value::int(b as i32)])
                .into()
        };
        let mut elems = Vec::with_capacity(n);
        for c in caps[..rx.width()].chunks_exact(2) {
            elems.push(if c[0] == UNSET {
                Value::UNDEFINED
            } else {
                pair(vm, c[0], c[1])
            });
        }
        let groups = groups_object(vm, rx, &caps, pair);
        let indices = vm.new_array(elems);
        vm.put_new(indices, Atom::GROUPS, groups, attr::ALL);
        named[3] = indices.into();
    }
    vm.regexp_scratch.caps = caps;
    let count = 3 + usize::from(rx.flags.has_indices);
    vm.heap.make_slots(&mut o, named[..count].iter().copied());
    vm.heap.object(o).into()
}

fn builtin_exec(vm: &mut Vm, re: Obj, s: Str) -> Res<Value> {
    Ok(match exec_positions(vm, re, s)? {
        Some(rx) => result_array(vm, &rx, s),
        None => Value::NULL,
    })
}

/// `RegExpExec` with the `exec` method already read.
fn exec_with(vm: &mut Vm, re: Obj, f: Value, s: Str) -> Res<Value> {
    let real = matches!(vm.heap.obj(re).kind, Kind::RegExp(_));
    if vm.is_callable(f) && !(real && f == Value::object(vm.intr.regexp_exec)) {
        let r = vm.call(f, re.into(), &[s.into()])?;
        if !r.is_object() && !r.is_null() {
            return Err(vm.type_error("The exec method gave neither an object nor null"));
        }
        return Ok(r);
    }
    if !real {
        return Err(vm.type_error("The receiver is not a regular expression"));
    }
    builtin_exec(vm, re, s)
}
fn exec_any(vm: &mut Vm, re: Obj, s: Str) -> Res<Value> {
    let f = vm.get(re, Atom::EXEC)?;
    exec_with(vm, re, f, s)
}

// ---- Methods ----

/// `this` as an object, for the methods that work on any.
fn this_obj(vm: &mut Vm, c: &Call) -> Res<Obj> {
    match c.this.as_object() {
        Some(o) => Ok(o),
        None => {
            let t = vm.show(c.this);
            Err(vm.type_error(&format!("RegExp method called on {t}")))
        }
    }
}

fn exec(vm: &mut Vm, c: &Call) -> Res<Value> {
    let o = this_obj(vm, c)?;
    if !matches!(vm.heap.obj(o).kind, Kind::RegExp(_)) {
        return Err(vm.type_error("RegExp.prototype.exec needs a regular expression"));
    }
    let v = c.arg(vm, 0);
    let s = vm.to_string(v)?;
    builtin_exec(vm, o, s)
}

fn test(vm: &mut Vm, c: &Call) -> Res<Value> {
    let o = this_obj(vm, c)?;
    let v = c.arg(vm, 0);
    let s = vm.to_string(v)?;
    let f = vm.get(o, Atom::EXEC)?;
    if f == Value::object(vm.intr.regexp_exec) && matches!(vm.heap.obj(o).kind, Kind::RegExp(_)) {
        return Ok(exec_positions(vm, o, s)?.is_some().into());
    }
    Ok((!exec_with(vm, o, f, s)?.is_null()).into())
}

fn to_string(vm: &mut Vm, c: &Call) -> Res<Value> {
    let o = this_obj(vm, c)?;
    let source = vm.get(o, Atom::SOURCE)?;
    let source = vm.to_string(source)?;
    let flags = vm.get(o, Atom::FLAGS)?;
    let flags = vm.to_string(flags)?;
    let mut out = StrBuf::with_capacity(vm.heap.str_len(source) + 8);
    out.check(vm, vm.heap.str_len(source) + vm.heap.str_len(flags) + 2)?;
    out.push_str("/");
    out.push(vm.heap.view(source));
    out.push_str("/");
    out.push(vm.heap.view(flags));
    Ok(out.finish(vm))
}

/// The source as it could stand between slashes, when that is not simply the
/// source itself.
fn escaped(s: View<'_>) -> Option<StrBuf> {
    let special = |u: u16| matches!(u, 0x0A | 0x0D | 0x2F | 0x2028 | 0x2029);
    if !s.units().any(special) {
        return None;
    }
    let mut out = StrBuf::with_capacity(s.len() + 8);
    let mut class = false;
    let mut after_slash = false;
    for u in s.units() {
        let end = match u {
            0x0A => "n",
            0x0D => "r",
            0x2028 => "u2028",
            0x2029 => "u2029",
            _ => "",
        };
        if !end.is_empty() {
            if !after_slash {
                out.push_str("\\");
            }
            out.push_str(end);
        } else {
            if u == u16::from(b'/') && !class && !after_slash {
                out.push_str("\\");
            }
            out.push_unit(u);
        }
        if after_slash {
            after_slash = false;
        } else {
            match u8::try_from(u).unwrap_or(0) {
                b'\\' => after_slash = true,
                b'[' => class = true,
                b']' => class = false,
                _ => {}
            }
        }
    }
    Some(out)
}

fn source(vm: &mut Vm, c: &Call) -> Res<Value> {
    let o = this_obj(vm, c)?;
    let Some((s, _)) = inside(vm, c.this) else {
        if o == vm.intr.regexp_proto {
            return Ok(vm.new_str("(?:)"));
        }
        return Err(vm.type_error("RegExp.prototype.source needs a regular expression"));
    };
    if vm.heap.str_len(s) == 0 {
        return Ok(vm.new_str("(?:)"));
    }
    Ok(match escaped(vm.heap.view(s)) {
        Some(text) => text.finish(vm),
        None => s.into(),
    })
}

fn flags(vm: &mut Vm, c: &Call) -> Res<Value> {
    let o = this_obj(vm, c)?;
    if plain(vm, o) {
        if let Some((_, text)) = inside(vm, c.this) {
            return Ok(text.into());
        }
    }
    let mut out = StrBuf::with_capacity(8);
    for (&name, letter) in FLAG_NAMES[1..].iter().zip(b"dgimsuvy") {
        let v = vm.get(o, name)?;
        if vm.truthy(v) {
            out.push_unit(u16::from(*letter));
        }
    }
    Ok(out.finish(vm))
}

/// Every flag's getter; the number says which.
fn flag(vm: &mut Vm, c: &Call) -> Res<Value> {
    if let Some(o) = c.this.as_object() {
        if let Kind::RegExp(d) = &vm.heap.head(o).kind {
            let f = d.flags;
            let all = [
                f.has_indices,
                f.global,
                f.ignore_case,
                f.multiline,
                f.dot_all,
                f.unicode,
                f.unicode_sets,
                f.sticky,
            ];
            return Ok(all[c.data as usize & 7].into());
        }
        if o == vm.intr.regexp_proto {
            return Ok(Value::UNDEFINED);
        }
    }
    let name = vm.heap.atoms.text(FLAG_NAMES[(c.data as usize & 7) + 1]);
    Err(vm.type_error(&format!(
        "RegExp.prototype.{name} needs a regular expression"
    )))
}

/// The `flags` of any object as `(global, unicode, text)`.
fn read_flags(vm: &mut Vm, re: Obj) -> Res<(bool, bool, Str)> {
    let f = vm.get(re, Atom::FLAGS)?;
    let f = vm.to_string(f)?;
    let (mut global, mut unicode) = (false, false);
    for u in vm.heap.view(f).units() {
        global |= u == u16::from(b'g');
        unicode |= u == u16::from(b'u') || u == u16::from(b'v');
    }
    Ok((global, unicode, f))
}
/// Moves `lastIndex` on after an empty match, on any object.
fn step(vm: &mut Vm, re: Obj, s: Str, unicode: bool) -> Res<()> {
    let at = vm.get(re, Atom::LAST_INDEX)?;
    let at = vm.to_length(at)?;
    let next = if at < vm.heap.str_len(s) as f64 {
        advance(vm.heap.view(s), at as usize, unicode) as f64
    } else {
        at + 1.0
    };
    vm.set(re, Atom::LAST_INDEX, Value::num(next))
}

// ---- match ----

fn symbol_match(vm: &mut Vm, c: &Call) -> Res<Value> {
    let o = this_obj(vm, c)?;
    let v = c.arg(vm, 0);
    match_in(vm, o, v)
}

pub(crate) fn match_in(vm: &mut Vm, re: Obj, string: Value) -> Res<Value> {
    let s = vm.to_string(string)?;
    if plain(vm, re) {
        if let Some(rx) = Rx::of(vm, re) {
            if !rx.flags.global {
                return builtin_exec(vm, re, s);
            }
            vm.heap.set_slot(re, 0, Value::ZERO);
            vm.heap.flatten(s);
            let mut found = Vec::new();
            let mut last: Vec<u32> = Vec::with_capacity(rx.width());
            let mut at = 0;
            while run(vm, &rx.program, s, at, rx.flags.sticky)? {
                last.clear();
                last.extend_from_slice(&vm.regexp_scratch.caps[..rx.width()]);
                let (from, to) = whole(vm);
                found.push(part(vm, s, from as u32, to as u32));
                check_parts(vm, &found)?;
                vm.tick()?;
                at = if from == to {
                    advance(vm.heap.peek(s), to, rx.unicode())
                } else {
                    to
                };
                if at > vm.heap.str_len(s) {
                    break;
                }
            }
            if found.is_empty() {
                return Ok(Value::NULL);
            }
            remember(vm, s, &last, rx.legacy);
            return Ok(vm.new_array(found).into());
        }
    }
    let (global, unicode, _) = read_flags(vm, re)?;
    if !global {
        return exec_any(vm, re, s);
    }
    vm.set(re, Atom::LAST_INDEX, Value::ZERO)?;
    let list = vm.new_array(Vec::new());
    let mut n = 0.0;
    loop {
        let mark = vm.mark();
        let r = exec_any(vm, re, s)?;
        let Some(r) = r.as_object() else {
            return Ok(if n == 0.0 { Value::NULL } else { list.into() });
        };
        let text = vm.get_index(r, 0.0)?;
        let text = vm.to_string(text)?;
        vm.create_index(list, n, text.into())?;
        n += 1.0;
        if vm.heap.str_len(text) == 0 {
            step(vm, re, s, unicode)?;
        }
        vm.release(mark);
        vm.tick()?;
    }
}

// ---- matchAll ----

fn symbol_match_all(vm: &mut Vm, c: &Call) -> Res<Value> {
    let o = this_obj(vm, c)?;
    let v = c.arg(vm, 0);
    let s = vm.to_string(v)?;
    let (matcher, global, unicode, last);
    if plain(vm, o) && plain_species(vm) {
        let copy = match &vm.heap.head(o).kind {
            Kind::RegExp(d) => RegExpData {
                source: d.source,
                flags: d.flags,
                flags_text: d.flags_text,
                program: d.program.clone(),
                legacy: true,
            },
            _ => return Ok(Value::UNDEFINED),
        };
        (global, unicode) = (
            copy.flags.global,
            copy.flags.unicode || copy.flags.unicode_sets,
        );
        let copy = pattern(vm, copy);
        matcher = vm.heap.object(copy);
        last = vm.heap.obj(o).slot(0);
    } else {
        let default = vm.intr.regexp;
        let ctor = vm.species(o, default)?;
        let text;
        (global, unicode, text) = read_flags(vm, o)?;
        let made = vm.construct(ctor, &[o.into(), text.into()], ctor)?;
        let Some(made) = made.as_object() else {
            return Err(vm.type_error("The constructor did not make an object"));
        };
        matcher = made;
        last = vm.get(o, Atom::LAST_INDEX)?;
    }
    vm.root(last);
    let last = vm.to_length(last)?;
    vm.set(matcher, Atom::LAST_INDEX, Value::num(last))?;
    let data = IterData {
        kind: IterKind::RegExpString,
        target: matcher.into(),
        at: 0,
        extra: [s.into(), global.into(), unicode.into()],
    };
    let proto = vm.intr.regexp_string_iterator_proto;
    Ok(vm.new_with(proto, Kind::Iter(Box::new(data))).into())
}

/// `at` is 1 while a step runs: like a generator, the iterator cannot be
/// asked for the next match by the `exec` that is finding this one.
fn iterator_next(vm: &mut Vm, c: &Call) -> Res<Value> {
    let state = c
        .this
        .as_object()
        .and_then(|o| match &vm.heap.head(o).kind {
            Kind::Iter(it) if it.kind == IterKind::RegExpString => {
                Some((o, it.target, it.extra, it.at))
            }
            _ => None,
        });
    let Some((o, target, extra, running)) = state else {
        return Err(vm.type_error("The receiver is not a RegExp String Iterator"));
    };
    if running != 0 {
        return Err(vm.type_error("The iterator is already running"));
    }
    let (Some(re), Some(s)) = (target.as_object(), extra[0].as_string()) else {
        return Ok(vm.iter_result(Value::UNDEFINED, true));
    };
    let (global, unicode) = (extra[1] == Value::TRUE, extra[2] == Value::TRUE);
    let set = |vm: &mut Vm, running: u64, over: bool| {
        if let Kind::Iter(it) = &mut vm.heap.obj_mut(o).kind {
            it.at = running;
            if over {
                it.target = Value::UNDEFINED;
            }
        }
    };
    set(vm, 1, false);
    let found = next_match(vm, re, s, global, unicode);
    let over = !global || !matches!(found, Ok(v) if v.is_object());
    set(vm, 0, over);
    let found = found?;
    if found.is_null() {
        return Ok(vm.iter_result(Value::UNDEFINED, true));
    }
    Ok(vm.iter_result(found, false))
}
fn next_match(vm: &mut Vm, re: Obj, s: Str, global: bool, unicode: bool) -> Res<Value> {
    if plain(vm, re) {
        let Some(rx) = exec_positions(vm, re, s)? else {
            return Ok(Value::NULL);
        };
        let (from, to) = whole(vm);
        if global && from == to {
            let next = advance(vm.heap.peek(s), to, unicode);
            set_last_index(vm, re, next)?;
        }
        return Ok(result_array(vm, &rx, s));
    }
    let r = exec_any(vm, re, s)?;
    if let (Some(found), true) = (r.as_object(), global) {
        let text = vm.get_index(found, 0.0)?;
        let text = vm.to_string(text)?;
        if vm.heap.str_len(text) == 0 {
            step(vm, re, s, unicode)?;
        }
    }
    Ok(r)
}

// ---- search ----

fn symbol_search(vm: &mut Vm, c: &Call) -> Res<Value> {
    let o = this_obj(vm, c)?;
    let v = c.arg(vm, 0);
    let s = vm.to_string(v)?;
    if plain(vm, o) {
        // The described way puts `lastIndex` back in the end, so it is left
        // alone here.
        if let Some(rx) = Rx::of(vm, o) {
            vm.heap.flatten(s);
            if !run(vm, &rx.program, s, 0, rx.flags.sticky)? {
                return Ok(Value::int(-1));
            }
            remember_last(vm, s, &rx);
            return Ok(Value::from_usize(whole(vm).0));
        }
    }
    let before = vm.get(o, Atom::LAST_INDEX)?;
    if !vm.same_value(before, Value::ZERO) {
        vm.set(o, Atom::LAST_INDEX, Value::ZERO)?;
    }
    let r = exec_any(vm, o, s)?;
    let after = vm.get(o, Atom::LAST_INDEX)?;
    if !vm.same_value(after, before) {
        vm.set(o, Atom::LAST_INDEX, before)?;
    }
    match r.as_object() {
        Some(r) => vm.get(r, Atom::INDEX_NAME),
        None => Ok(Value::int(-1)),
    }
}

// ---- split ----

fn symbol_split(vm: &mut Vm, c: &Call) -> Res<Value> {
    let o = this_obj(vm, c)?;
    let (v, limit) = (c.arg(vm, 0), c.arg(vm, 1));
    split_in(vm, o, v, limit)
}

fn split_limit(vm: &mut Vm, limit: Value) -> Res<usize> {
    Ok(if limit.is_undefined() {
        u32::MAX
    } else {
        vm.to_uint32(limit)?
    } as usize)
}

pub(crate) fn split_in(vm: &mut Vm, re: Obj, string: Value, limit: Value) -> Res<Value> {
    let s = vm.to_string(string)?;
    // The number in an object comes from a script, which may change things
    // before the first match is looked for.
    if !limit.is_object() && plain(vm, re) && plain_species(vm) {
        if let Some(rx) = Rx::of(vm, re) {
            return split_plain(vm, &rx, s, limit);
        }
    }
    let default = vm.intr.regexp;
    let ctor = vm.species(re, default)?;
    let (_, unicode, text) = read_flags(vm, re)?;
    let text = if vm.heap.view(text).units().any(|u| u == u16::from(b'y')) {
        text
    } else {
        let y = vm.heap.char(b'y');
        vm.concat(text, y)?
    };
    let splitter = vm.construct(ctor, &[re.into(), text.into()], ctor)?;
    let Some(splitter) = splitter.as_object() else {
        return Err(vm.type_error("The constructor did not make an object"));
    };
    let limit = split_limit(vm, limit)?;
    let list = vm.new_array(Vec::new());
    if limit == 0 {
        return Ok(list.into());
    }
    let size = vm.heap.str_len(s);
    if size == 0 {
        if exec_any(vm, splitter, s)?.is_null() {
            vm.create_index(list, 0.0, s.into())?;
        }
        return Ok(list.into());
    }
    let (mut p, mut q, mut n) = (0, 0, 0_usize);
    while q < size {
        let mark = vm.mark();
        vm.tick()?;
        vm.set(splitter, Atom::LAST_INDEX, Value::from_usize(q))?;
        let r = exec_any(vm, splitter, s)?;
        let Some(r) = r.as_object() else {
            q = advance(vm.heap.view(s), q, unicode);
            vm.release(mark);
            continue;
        };
        let e = vm.get(splitter, Atom::LAST_INDEX)?;
        let e = vm.to_length(e)?.min(size as f64) as usize;
        if e == p {
            q = advance(vm.heap.view(s), q, unicode);
            vm.release(mark);
            continue;
        }
        let piece = cut(vm, s, p, q);
        vm.create_index(list, n as f64, piece)?;
        n += 1;
        if n == limit {
            return Ok(list.into());
        }
        p = e;
        let groups = vm.length_of(r)?;
        let mut i = 1.0;
        while i < groups {
            let v = vm.get_index(r, i)?;
            vm.create_index(list, n as f64, v)?;
            i += 1.0;
            n += 1;
            if n == limit {
                return Ok(list.into());
            }
            vm.tick()?;
        }
        q = p;
        vm.release(mark);
    }
    let piece = cut(vm, s, p, size);
    vm.create_index(list, n as f64, piece)?;
    Ok(list.into())
}

/// Trying the pattern at one place after the other, as the language says,
/// finds what one search ahead finds.
fn split_plain(vm: &mut Vm, rx: &Rx, s: Str, limit: Value) -> Res<Value> {
    let limit = split_limit(vm, limit)?;
    if limit == 0 {
        return Ok(vm.new_array(Vec::new()).into());
    }
    vm.heap.flatten(s);
    let size = vm.heap.str_len(s);
    let mut parts = Vec::new();
    let mut last: Vec<u32> = Vec::with_capacity(rx.width());
    if size == 0 {
        if run(vm, &rx.program, s, 0, true)? {
            remember_last(vm, s, rx);
        } else {
            parts.push(s.into());
        }
        return Ok(vm.new_array(parts).into());
    }
    let (mut p, mut q) = (0, 0);
    let mut full = false;
    'all: while q < size && run(vm, &rx.program, s, q, false)? {
        vm.tick()?;
        let (from, to) = whole(vm);
        if from >= size {
            break;
        }
        last.clear();
        last.extend_from_slice(&vm.regexp_scratch.caps[..rx.width()]);
        if to == p {
            q = advance(vm.heap.peek(s), from, rx.unicode());
            continue;
        }
        parts.push(part(vm, s, p as u32, from as u32));
        p = to;
        q = to;
        full = parts.len() == limit;
        for c in last[2..].chunks_exact(2) {
            if full {
                break 'all;
            }
            parts.push(part(vm, s, c[0], c[1]));
            full = parts.len() == limit;
            check_parts(vm, &parts)?;
        }
        if full {
            break;
        }
        check_parts(vm, &parts)?;
    }
    if !full {
        parts.push(part(vm, s, p as u32, size as u32));
    }
    let list = vm.new_array(parts);
    if !last.is_empty() {
        remember(vm, s, &last, true);
    }
    Ok(list.into())
}

// ---- replace ----

fn symbol_replace(vm: &mut Vm, c: &Call) -> Res<Value> {
    let o = this_obj(vm, c)?;
    let (v, with) = (c.arg(vm, 0), c.arg(vm, 1));
    replace_in(vm, o, v, with)
}

pub(crate) fn replace_in(vm: &mut Vm, re: Obj, string: Value, with: Value) -> Res<Value> {
    let s = vm.to_string(string)?;
    let template = if vm.is_callable(with) {
        None
    } else {
        Some(vm.to_string(with)?)
    };
    if plain(vm, re) {
        let global = matches!(&vm.heap.head(re).kind, Kind::RegExp(d) if d.flags.global);
        let rx = if global {
            vm.heap.set_slot(re, 0, Value::ZERO);
            vm.heap.flatten(s);
            let Some(rx) = Rx::of(vm, re) else {
                return Ok(s.into());
            };
            if !run(vm, &rx.program, s, 0, rx.flags.sticky)? {
                return Ok(s.into());
            }
            rx
        } else {
            match exec_positions(vm, re, s)? {
                Some(rx) => rx,
                None => return Ok(s.into()),
            }
        };
        return match template {
            Some(t) => replace_text(vm, &rx, s, t),
            None => replace_calling(vm, &rx, s, with),
        };
    }
    replace_any(vm, re, s, with, template)
}

/// Looks for the next match after the one just made, in a global pattern.
#[inline]
fn again(vm: &mut Vm, rx: &Rx, s: Str) -> Res<bool> {
    if !rx.flags.global {
        return Ok(false);
    }
    let (from, to) = whole(vm);
    let next = if from == to {
        advance(vm.heap.peek(s), to, rx.unicode())
    } else {
        to
    };
    if next > vm.heap.str_len(s) {
        return Ok(false);
    }
    vm.tick()?;
    run(vm, &rx.program, s, next, rx.flags.sticky)
}

/// Replaces with a text. The first match has just been made.
fn replace_text(vm: &mut Vm, rx: &Rx, s: Str, template: Str) -> Res<Value> {
    vm.heap.flatten(template);
    let len = vm.heap.str_len(s);
    let t = vm.heap.peek(template);
    let parts = pieces(t, rx.program.captures - 1, !rx.program.names.is_empty());
    // For each `$<name>`, the groups it may stand for.
    let names: Vec<&[u32]> = parts
        .iter()
        .map(|p| match *p {
            Piece::Named(a, b) => {
                let name = t.slice(a, b);
                rx.program
                    .names
                    .iter()
                    .find(|n| n.0.view().same(name))
                    .map_or(&[][..], |n| &n.1)
            }
            _ => &[],
        })
        .collect();
    let mut out = StrBuf::like(vm.heap.peek(s), len);
    let mut last: Vec<u32> = Vec::with_capacity(rx.width());
    let mut done = 0;
    loop {
        last.clear();
        last.extend_from_slice(&vm.regexp_scratch.caps[..rx.width()]);
        let (from, to) = (last[0] as usize, last[1] as usize);
        out.check(vm, from - done)?;
        out.push(vm.heap.peek(s).slice(done, from));
        for (p, numbers) in parts.iter().zip(&names) {
            let (of, a, b) = match *p {
                Piece::Text(a, b) => (template, a, b),
                Piece::Match => (s, from, to),
                Piece::Before => (s, 0, from),
                Piece::After => (s, to, len),
                Piece::Group(n) if last[2 * n] != UNSET => {
                    (s, last[2 * n] as usize, last[2 * n + 1] as usize)
                }
                Piece::Named(..) => match named(&last, numbers) {
                    (UNSET, _) => continue,
                    (a, b) => (s, a as usize, b as usize),
                },
                Piece::Group(_) => continue,
            };
            out.check(vm, b - a)?;
            out.push(vm.heap.peek(of).slice(a, b));
        }
        done = to;
        if !again(vm, rx, s)? {
            break;
        }
    }
    remember(vm, s, &last, rx.legacy);
    out.check(vm, len - done)?;
    out.push(vm.heap.peek(s).slice(done, len));
    Ok(out.finish(vm))
}

/// Replaces with what a function returns. All matches are found before the
/// first call, which can tell: `RegExp.lastMatch` is then the last of them.
fn replace_calling(vm: &mut Vm, rx: &Rx, s: Str, with: Value) -> Res<Value> {
    let len = vm.heap.str_len(s);
    let width = rx.width();
    let mut all: Vec<u32> = Vec::with_capacity(width * 4);
    loop {
        if all.len() == all.capacity() {
            vm.reserve(all.len() * 8)?;
        }
        all.extend_from_slice(&vm.regexp_scratch.caps[..width]);
        if !again(vm, rx, s)? {
            break;
        }
    }
    remember(vm, s, &all[all.len() - width..], rx.legacy);
    let mut out = StrBuf::like(vm.heap.peek(s), len);
    let mut args = Vec::with_capacity(rx.program.captures + 3);
    let mut done = 0;
    for caps in all.chunks_exact(width) {
        let mark = vm.mark();
        let (from, to) = (caps[0] as usize, caps[1] as usize);
        args.clear();
        for c in caps.chunks_exact(2) {
            args.push(part(vm, s, c[0], c[1]));
        }
        args.push(Value::from_usize(from));
        args.push(s.into());
        let groups = groups_object(vm, rx, caps, |vm, a, b| part(vm, s, a, b));
        if !groups.is_undefined() {
            args.push(groups);
        }
        let r = vm.call(with, Value::UNDEFINED, &args)?;
        let r = vm.to_string(r)?;
        out.check(vm, vm.heap.str_len(r) + (from - done))?;
        out.push(vm.heap.peek(s).slice(done, from));
        out.push(vm.heap.view(r));
        done = to;
        vm.release(mark);
        vm.tick()?;
    }
    out.check(vm, len - done)?;
    out.push(vm.heap.peek(s).slice(done, len));
    Ok(out.finish(vm))
}

/// The described way, with result objects that may be anything.
fn replace_any(vm: &mut Vm, re: Obj, s: Str, with: Value, template: Option<Str>) -> Res<Value> {
    let (global, unicode, _) = read_flags(vm, re)?;
    if global {
        vm.set(re, Atom::LAST_INDEX, Value::ZERO)?;
    }
    let mut results = Vec::new();
    while let Some(r) = exec_any(vm, re, s)?.as_object() {
        results.push(r);
        if !global {
            break;
        }
        let text = vm.get_index(r, 0.0)?;
        let text = vm.to_string(text)?;
        if vm.heap.str_len(text) == 0 {
            step(vm, re, s, unicode)?;
        }
        vm.tick()?;
    }
    vm.heap.flatten(s);
    let len = vm.heap.str_len(s);
    let mut out = StrBuf::like(vm.heap.peek(s), len);
    let mut done = 0;
    for r in results {
        let mark = vm.mark();
        let count = vm.length_of(r)?;
        let matched = vm.get_index(r, 0.0)?;
        let matched = vm.to_string(matched)?;
        let at = vm.get(r, Atom::INDEX_NAME)?;
        let at = vm.to_integer(at)?.clamp(0.0, len as f64) as usize;
        let mut captures: Vec<Value> = vec![matched.into()];
        let mut i = 1.0;
        while i < count {
            let v = vm.get_index(r, i)?;
            let v = if v.is_undefined() {
                v
            } else {
                vm.to_string(v)?.into()
            };
            captures.push(v);
            i += 1.0;
            if captures.len() & 0xFFFF == 0 {
                vm.reserve(captures.len() * 32)?;
            }
            vm.tick()?;
        }
        let groups = vm.get(r, Atom::GROUPS)?;
        let mut text = StrBuf::new();
        match template {
            None => {
                if captures.len() > 65_000 {
                    return Err(vm.range_error("Too many arguments"));
                }
                captures.push(Value::from_usize(at));
                captures.push(s.into());
                if !groups.is_undefined() {
                    captures.push(groups);
                }
                let v = vm.call(with, Value::UNDEFINED, &captures)?;
                let v = vm.to_string(v)?;
                text.push(vm.heap.view(v));
            }
            Some(t) => {
                let groups = if groups.is_undefined() {
                    None
                } else {
                    Some(vm.to_object(groups)?)
                };
                vm.heap.flatten(t);
                let end = (at + vm.heap.str_len(matched)).min(len);
                for p in pieces(vm.heap.peek(t), captures.len() - 1, groups.is_some()) {
                    let (of, a, b) = match p {
                        Piece::Text(a, b) => (t, a, b),
                        Piece::Match => (matched, 0, vm.heap.str_len(matched)),
                        Piece::Before => (s, 0, at),
                        Piece::After => (s, end, len),
                        Piece::Group(n) => match captures[n].as_string() {
                            Some(c) => (c, 0, vm.heap.str_len(c)),
                            None => continue,
                        },
                        Piece::Named(a, b) => {
                            let Some(o) = groups else { continue };
                            let name = cut(vm, t, a, b);
                            let key = vm.to_key(name)?;
                            let v = vm.get(o, key)?;
                            if v.is_undefined() {
                                continue;
                            }
                            let v = vm.to_string(v)?;
                            (v, 0, vm.heap.str_len(v))
                        }
                    };
                    text.check(vm, b - a)?;
                    text.push(vm.heap.view(of).slice(a, b));
                }
            }
        }
        if at >= done {
            out.check(vm, at - done + text.len())?;
            out.push(vm.heap.peek(s).slice(done, at));
            match &text {
                StrBuf::Narrow(b) => out.push(View::Latin1(b)),
                StrBuf::Wide(b) => out.push(View::Wide(b)),
            }
            done = at + vm.heap.str_len(matched);
        }
        vm.release(mark);
    }
    if done < len {
        out.check(vm, len - done)?;
        out.push(vm.heap.peek(s).slice(done, len));
    }
    Ok(out.finish(vm))
}

// ---- RegExp.$1 and its companions ----

const LAST_PAREN: u32 = 10;
const LEFT: u32 = 11;
const RIGHT: u32 = 12;
const WHOLE_INPUT: u32 = 13;

fn legacy_receiver(vm: &mut Vm, c: &Call) -> Res<()> {
    if c.this == Value::object(vm.intr.regexp) {
        return Ok(());
    }
    Err(vm.type_error("Properties of the last match exist on RegExp itself only"))
}
fn legacy_get(vm: &mut Vm, c: &Call) -> Res<Value> {
    legacy_receiver(vm, c)?;
    let of = kept(
        vm,
        if c.data == WHOLE_INPUT {
            INPUT
        } else {
            SUBJECT
        },
    );
    let Some(s) = of.as_string() else {
        return Err(vm.type_error("The last match was made by a subclass of RegExp"));
    };
    if c.data == WHOLE_INPUT {
        return Ok(of);
    }
    let place = |vm: &Vm, i: usize| kept(vm, i).as_index().map(|n| n as usize);
    let count = place(vm, COUNT).unwrap_or(0);
    let (from, to) = match c.data {
        _ if count == 0 => (None, None),
        LEFT => (Some(0), place(vm, POSITIONS)),
        RIGHT => (place(vm, POSITIONS + 1), Some(vm.heap.str_len(s))),
        LAST_PAREN => (place(vm, PAREN), place(vm, PAREN + 1)),
        n if (n as usize) < count => (
            place(vm, POSITIONS + 2 * n as usize),
            place(vm, POSITIONS + 2 * n as usize + 1),
        ),
        _ => (None, None),
    };
    match (from, to) {
        (Some(from), Some(to)) => Ok(cut(vm, s, from, to)),
        _ => Ok(vm.heap.name(Atom::EMPTY).into()),
    }
}
fn legacy_set(vm: &mut Vm, c: &Call) -> Res<Value> {
    legacy_receiver(vm, c)?;
    let v = c.arg(vm, 0);
    let s = vm.to_string(v)?;
    let at = row(vm);
    vm.roots[at + INPUT] = s.into();
    Ok(Value::UNDEFINED)
}

fn this_value(_: &mut Vm, c: &Call) -> Res<Value> {
    Ok(c.this)
}

pub(crate) fn init(vm: &mut Vm) {
    let proto = vm.new_object();
    vm.intr.regexp_proto = proto;
    let ctor = vm.def_class("RegExp", 2, construct, proto);
    vm.intr.regexp = ctor;
    let at = vm.roots.len();
    vm.roots.resize(at + ROW, Value::UNDEFINED);
    if let Kind::Native { data, .. } = &mut vm.heap.obj_mut(ctor).kind {
        *data = at as u32;
    }

    let species = vm.def_getter(ctor, sym::SPECIES, this_value);
    vm.def_fn(ctor, "escape", 1, escape);
    let input = legacy_pair(vm, "input", WHOLE_INPUT);
    let input_short = legacy_pair(vm, "$_", WHOLE_INPUT);
    for (name, pair) in [("input", input), ("$_", input_short)] {
        vm.def_value(ctor, name, pair, attr::C | attr::ACCESSOR);
    }
    let old = [
        ("lastMatch", 0),
        ("$&", 0),
        ("lastParen", LAST_PAREN),
        ("$+", LAST_PAREN),
    ];
    let old = old.into_iter().chain([
        ("leftContext", LEFT),
        ("$`", LEFT),
        ("rightContext", RIGHT),
        ("$'", RIGHT),
    ]);
    let groups = ["$1", "$2", "$3", "$4", "$5", "$6", "$7", "$8", "$9"];
    for (name, what) in old.chain(groups.into_iter().zip(1..)) {
        let pair = legacy_pair(vm, name, what);
        vm.def_value(ctor, name, pair, attr::C | attr::ACCESSOR);
    }

    // The slots `plain` looks at come first, close together.
    let exec = vm.def_fn(proto, "exec", 1, exec);
    vm.intr.regexp_exec = exec;
    let getter = vm.def_getter(proto, Atom::FLAGS, flags);
    vm.roots[at + GETTERS] = getter.into();
    for (i, &key) in FLAG_NAMES[1..].iter().enumerate() {
        let name = format!("get {}", vm.heap.atoms.text(key));
        let name = vm.intern(&name);
        let getter = vm.new_native_data(name, 0, flag, i as u32);
        let pair = vm.heap.pair(getter.into(), Value::UNDEFINED);
        vm.put_new(proto, key, pair, attr::C | attr::ACCESSOR);
        vm.roots[at + GETTERS + 1 + i] = getter.into();
    }
    vm.def_getter(proto, Atom::SOURCE, source);
    vm.def_fn(proto, "compile", 2, compile);
    vm.def_fn(proto, "test", 1, test);
    vm.def_fn(proto, "toString", 0, to_string);
    let match_ = vm.def_symbol_fn(proto, sym::MATCH, "[Symbol.match]", 1, symbol_match);
    vm.def_symbol_fn(
        proto,
        sym::MATCH_ALL,
        "[Symbol.matchAll]",
        1,
        symbol_match_all,
    );
    let replace = vm.def_symbol_fn(proto, sym::REPLACE, "[Symbol.replace]", 2, symbol_replace);
    vm.def_symbol_fn(proto, sym::SEARCH, "[Symbol.search]", 1, symbol_search);
    let split = vm.def_symbol_fn(proto, sym::SPLIT, "[Symbol.split]", 2, symbol_split);

    let empty = Value::from(vm.heap.name(Atom::EMPTY));
    let pattern = vm.new_with(proto, Kind::PLAIN);
    vm.put_new(pattern, Atom::LAST_INDEX, Value::ZERO, attr::W);
    let results = [false, true].map(|indices| {
        let list = vm.new_array(Vec::new());
        for key in [Atom::INDEX_NAME, Atom::INPUT, Atom::GROUPS] {
            vm.put_new(list, key, Value::UNDEFINED, attr::ALL);
        }
        if indices {
            vm.put_new(list, Atom::INDICES, Value::UNDEFINED, attr::ALL);
        }
        list
    });
    let literals = vm.new_with(Obj::NONE, Kind::PLAIN);
    for (i, v) in [
        (INPUT, empty),
        (SUBJECT, empty),
        (COUNT, Value::ZERO),
        (PATTERN, pattern.into()),
        (RESULT, results[0].into()),
        (RESULT_WITH_INDICES, results[1].into()),
        (MATCH, match_.into()),
        (REPLACE, replace.into()),
        (SPLIT, split.into()),
        (SPECIES, species.into()),
        (LITERALS, literals.into()),
    ] {
        vm.roots[at + i] = v;
    }
    let shape = vm.heap.obj(proto).shape;
    vm.roots[at + SHAPE] = Value::from_u32(shape.0);
    for (i, &key) in [Atom::EXEC].iter().chain(&FLAG_NAMES).enumerate() {
        if let Some((slot, _)) = vm.heap.shapes.find(shape, key) {
            vm.roots[at + SLOTS + i] = Value::from_u32(slot);
        }
    }

    let iter = vm.new_with(vm.intr.iterator_proto, Kind::PLAIN);
    vm.intr.regexp_string_iterator_proto = iter;
    vm.def_fn(iter, "next", 0, iterator_next);
    vm.def_tag(iter, "RegExp String Iterator");
}

/// The accessor of one old property; only the input can be set.
fn legacy_pair(vm: &mut Vm, name: &str, what: u32) -> Value {
    let get = vm.intern(&format!("get {name}"));
    let get = vm.new_native_data(get, 0, legacy_get, what);
    let set = if what == WHOLE_INPUT {
        let set = vm.intern(&format!("set {name}"));
        vm.new_native(set, 1, legacy_set).into()
    } else {
        Value::UNDEFINED
    };
    vm.heap.pair(get.into(), set)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn shown(source: &str) -> String {
        match escaped(View::Latin1(source.as_bytes())) {
            Some(StrBuf::Narrow(b)) => String::from_utf8(b).expect("the test uses ASCII"),
            Some(StrBuf::Wide(_)) => unreachable!("the test uses ASCII"),
            None => source.to_string(),
        }
    }

    #[test]
    fn a_source_is_shown_so_that_it_could_stand_between_slashes() {
        assert_eq!(shown("a/b"), "a\\/b");
        assert_eq!(shown("a\\/b"), "a\\/b");
        assert_eq!(shown("[/]/"), "[/]\\/");
        assert_eq!(shown("[\\]/]/"), "[\\]/]\\/");
        assert_eq!(shown("\n"), "\\n");
        assert_eq!(shown("\\\n"), "\\n");
        assert_eq!(shown("\\\\/"), "\\\\\\/");
    }

    /// Everything a string method gives for one pattern, one line each, with
    /// `lastIndex` and an old property after it.
    fn answers(vm: &mut Vm, source: &str, flags: &str, text: &str, slow: bool) -> Vec<String> {
        let mut out = Vec::new();
        let calls = [
            ("match", ""),
            ("search", ""),
            ("split", ""),
            ("replace", "[$&$1$<n>$`$']"),
            ("matchAll", ""),
        ];
        for (name, with) in calls {
            let (source, flags) = (vm.intern(source), vm.intern(flags));
            let re = new_regexp(vm, source, flags).expect("the pattern is good");
            vm.root(re);
            let o = re.as_object().expect("a pattern is an object");
            if slow {
                let extra = vm.intern("extra");
                vm.put_new(o, extra, Value::ZERO, attr::ALL);
            }
            set_last_index(vm, o, 1).expect("lastIndex is writable");
            let text = vm.new_str(text);
            let name = vm.intern(name);
            let args = if with.is_empty() {
                vec![re]
            } else {
                vec![re, vm.new_str(with)]
            };
            let mut line = match vm.invoke(text, name, &args) {
                Ok(v) if name != vm.intern("matchAll") => shown_value(vm, v),
                Ok(iter) => {
                    let mut all = String::new();
                    for _ in 0..40 {
                        let r = vm
                            .invoke(iter, Atom::NEXT, &[])
                            .expect("nothing throws here");
                        let v = vm.get_v(r, Atom::VALUE).expect("nothing throws here");
                        all += &shown_value(vm, v);
                    }
                    all
                }
                Err(t) => vm.describe(t.0),
            };
            line += &shown_value(vm, vm.heap.obj(o).slot(0));
            out.push(line);
        }
        out
    }
    fn shown_value(vm: &mut Vm, v: Value) -> String {
        let Some(o) = v.as_object() else {
            return vm.show(v);
        };
        let n = vm.length_of(o).unwrap_or(0.0) as u32;
        let mut text = String::from("[");
        for key in (0..n)
            .map(Atom::from_index)
            .chain([Atom::INDEX_NAME, Atom::GROUPS])
        {
            let v = vm.get(o, key).unwrap_or_default();
            text += &if v.is_object() {
                "{}".into()
            } else {
                vm.show(v)
            };
            text += ",";
        }
        text
    }

    #[test]
    fn the_short_way_gives_what_the_described_way_gives() {
        let mut vm = Vm::new(crate::vm::Limits::default());
        let patterns = [
            "",
            "a",
            "a*",
            "(a)|(b)",
            "\\b",
            "(?=b)",
            "(?<=a)",
            "(?<n>b)|(?<n>c)",
            "^a",
            "$",
            "(.)(x)?",
            "[^,]*",
            ",",
        ];
        for source in patterns {
            for flags in ["", "g", "y", "gy", "u", "gu", "gv", "giy", "gd"] {
                for text in [
                    "",
                    "a",
                    "abcabc",
                    "aa,b,,c",
                    "x\u{1F600}a\u{1F600}",
                    "\u{1F600}",
                ] {
                    let mark = vm.mark();
                    let short = answers(&mut vm, source, flags, text, false);
                    let long = answers(&mut vm, source, flags, text, true);
                    assert_eq!(short, long, "/{source}/{flags} on {text:?}");
                    vm.release(mark);
                }
            }
        }
    }

    #[test]
    fn a_limit_that_runs_a_script_is_read_before_anything_is_matched() {
        let text = "
            const limit = { valueOf() { RegExp.prototype.exec = () => null; return 9 } };
            /b/[Symbol.split]('abc', limit).join('|')";
        let mut vm = Vm::new(crate::Limits::default());
        let got = vm.eval_script(text, "test").ok();
        let got = got.map(|v| vm.describe(v));
        assert_eq!(got.as_deref(), Some("abc"));
    }
}
