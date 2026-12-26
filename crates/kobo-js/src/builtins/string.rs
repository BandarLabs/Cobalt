//! `String` and its prototype.
//!
//! Page scripts spend much of their time here, so the common work (searching,
//! cutting, joining) runs over the characters themselves, one byte each while
//! a string allows it, and makes no string it does not return.

use super::regexp;
use crate::atom::{sym, Atom, View};
use crate::data::{IterData, IterKind, Kind};
use crate::number;
use crate::regexp::unicode::newer_other;
use crate::shape::attr;
use crate::value::{Res, Str, Value};
use crate::vm::{Call, Vm, MAX_STRING};
use std::borrow::Cow;
use std::cmp::Ordering;
use unicode_normalization::char::canonical_combining_class;
use unicode_normalization::{is_nfc_quick, IsNormalized, UnicodeNormalization};

// ---- Building strings ----

/// Characters being put together: one byte each until something wide arrives.
pub(crate) enum StrBuf {
    Narrow(Vec<u8>),
    Wide(Vec<u16>),
}

impl StrBuf {
    pub(crate) fn new() -> StrBuf {
        StrBuf::Narrow(Vec::new())
    }
    pub(crate) fn with_capacity(n: usize) -> StrBuf {
        StrBuf::Narrow(Vec::with_capacity(n))
    }
    /// Room for `n` units, wide from the start when the text to work on is.
    pub(crate) fn like(text: View<'_>, n: usize) -> StrBuf {
        match text {
            View::Latin1(_) => StrBuf::Narrow(Vec::with_capacity(n)),
            View::Wide(_) => StrBuf::Wide(Vec::with_capacity(n)),
        }
    }
    #[inline]
    pub(crate) fn len(&self) -> usize {
        match self {
            StrBuf::Narrow(b) => b.len(),
            StrBuf::Wide(b) => b.len(),
        }
    }
    #[cold]
    fn widen(&mut self, more: usize) -> &mut Vec<u16> {
        if let StrBuf::Narrow(b) = self {
            let mut wide = Vec::with_capacity(b.capacity().max(b.len() + more));
            wide.extend(b.iter().map(|&c| u16::from(c)));
            *self = StrBuf::Wide(wide);
        }
        match self {
            StrBuf::Wide(b) => b,
            StrBuf::Narrow(_) => unreachable!("just made wide"),
        }
    }
    #[inline]
    pub(crate) fn push(&mut self, s: View<'_>) {
        match (&mut *self, s) {
            (StrBuf::Narrow(b), View::Latin1(s)) => b.extend_from_slice(s),
            (StrBuf::Wide(b), View::Wide(s)) => b.extend_from_slice(s),
            (StrBuf::Wide(b), View::Latin1(s)) => b.extend(s.iter().map(|&c| u16::from(c))),
            (StrBuf::Narrow(b), View::Wide(s)) => {
                // A piece of a wide string can be narrow itself.
                if s.iter().all(|&u| u < 256) {
                    b.extend(s.iter().map(|&u| u as u8));
                } else {
                    self.widen(s.len()).extend_from_slice(s);
                }
            }
        }
    }
    #[inline]
    pub(crate) fn push_unit(&mut self, u: u16) {
        match self {
            StrBuf::Wide(b) => b.push(u),
            StrBuf::Narrow(b) if u < 256 => b.push(u as u8),
            StrBuf::Narrow(_) => self.widen(1).push(u),
        }
    }
    pub(crate) fn push_str(&mut self, ascii: &str) {
        self.push(View::Latin1(ascii.as_bytes()));
    }
    pub(crate) fn push_code(&mut self, c: u32) {
        if c < 0x10000 {
            self.push_unit(c as u16);
        } else {
            let c = c - 0x10000;
            self.push_unit(0xD800 + (c >> 10) as u16);
            self.push_unit(0xDC00 + (c & 0x3FF) as u16);
        }
    }
    /// Fails when `more` units would make the string longer than any may be,
    /// or take more memory than the script has left.
    #[inline]
    pub(crate) fn check(&self, vm: &mut Vm, more: usize) -> Res<()> {
        let len = self.len().saturating_add(more);
        if len < 1 << 19 {
            return Ok(());
        }
        if len > MAX_STRING {
            return Err(vm.range_error("Invalid string length"));
        }
        vm.reserve(if matches!(self, StrBuf::Wide(_)) {
            len * 2
        } else {
            len
        })
    }
    pub(crate) fn finish(self, vm: &mut Vm) -> Value {
        match self {
            StrBuf::Narrow(b) => vm.new_latin1(b),
            StrBuf::Wide(b) => vm.new_units(b),
        }
    }
}

/// Units `from..to` of a string, as a string.
#[inline]
pub(crate) fn cut(vm: &mut Vm, s: Str, from: usize, to: usize) -> Value {
    if from >= to {
        return vm.heap.name(Atom::EMPTY).into();
    }
    let part = vm.heap.raw_substring(s, from, to);
    vm.root(part.into())
}

/// The position after `i`, past a whole surrogate pair in Unicode mode.
#[inline]
pub(crate) fn advance(s: View<'_>, i: usize, unicode: bool) -> usize {
    if unicode && i < s.len() {
        i + s.code_point(i).1
    } else {
        i + 1
    }
}

// ---- Searching ----

/// The first place where one text has `a` and the other `b`, eight bytes at a
/// time. A needle's first and last letter are looked for together: a page is
/// full of places that begin like a word in it, and has few that also end so.
#[inline]
fn both_bytes(s: &[u8], t: &[u8], a: u8, b: u8) -> Option<usize> {
    const LOW: u64 = 0x0101_0101_0101_0101;
    const HIGH: u64 = 0x8080_8080_8080_8080;
    let (first, last) = (u64::from(a) * LOW, u64::from(b) * LOW);
    let word = |c: &[u8]| u64::from_le_bytes(c.try_into().unwrap_or_default());
    let (mut left, mut right) = (s.chunks_exact(8), t.chunks_exact(8));
    let mut at = 0;
    for (x, y) in (&mut left).zip(&mut right) {
        let word = (word(x) ^ first) | (word(y) ^ last);
        // The lowest marked byte is a real match; ones above it may not be.
        let hit = word.wrapping_sub(LOW) & !word & HIGH;
        if hit != 0 {
            return Some(at + hit.trailing_zeros() as usize / 8);
        }
        at += 8;
    }
    let mut rest = s[at..].iter().zip(&t[at..]);
    rest.position(|(&x, &y)| x == a && y == b).map(|i| at + i)
}
#[inline]
fn both_units(s: &[u16], t: &[u16], a: u16, b: u16) -> Option<usize> {
    let mut at = 0;
    for (x, y) in s.chunks(16).zip(t.chunks(16)) {
        let pairs = || x.iter().zip(y);
        if pairs().fold(false, |hit, (&x, &y)| hit | ((x == a) & (y == b))) {
            let i = pairs().position(|(&x, &y)| x == a && y == b);
            return i.map(|i| at + i);
        }
        at += x.len();
    }
    None
}

/// The search that cannot be made slow, for texts and needles built to defeat
/// the plain one. Positions go through functions so that it also runs
/// backwards. `None` in the outer option means there was no memory for its
/// table.
fn careful<T: Eq>(
    len: usize,
    hay: impl Fn(usize) -> T,
    m: usize,
    needle: impl Fn(usize) -> T,
) -> Option<Option<usize>> {
    let mut table: Vec<u32> = Vec::new();
    table.try_reserve_exact(m).ok()?;
    table.push(0);
    let mut k = 0_usize;
    for i in 1..m {
        while k > 0 && needle(i) != needle(k) {
            k = table[k - 1] as usize;
        }
        if needle(i) == needle(k) {
            k += 1;
        }
        table.push(k as u32);
    }
    k = 0;
    for i in 0..len {
        while k > 0 && hay(i) != needle(k) {
            k = table[k - 1] as usize;
        }
        if hay(i) == needle(k) {
            k += 1;
        }
        if k == m {
            return Some(Some(i + 1 - m));
        }
    }
    Some(None)
}

#[inline]
fn search<T: Copy + Eq>(
    hay: &[T],
    needle: &[T],
    from: usize,
    both: impl Fn(&[T], &[T], T, T) -> Option<usize>,
) -> Option<usize> {
    let m = needle.len();
    if from > hay.len() || hay.len() - from < m {
        return None;
    }
    let (Some(&head), Some(&tail)) = (needle.first(), needle.last()) else {
        return Some(from);
    };
    let last = hay.len() - m;
    let mut at = from;
    let mut wasted = 0;
    let mut patient = false;
    while at <= last {
        at += both(&hay[at..=last], &hay[at + m - 1..], head, tail)?;
        let same = hay[at..at + m]
            .iter()
            .zip(needle)
            .take_while(|(a, b)| a == b)
            .count();
        if same == m {
            return Some(at);
        }
        at += 1;
        wasted += same;
        if wasted > (at - from) * 4 + 256 && !patient {
            let rest = &hay[at..];
            match careful(rest.len(), |i| rest[i], m, |i| needle[i]) {
                Some(found) => return found.map(|i| at + i),
                None => patient = true,
            }
        }
    }
    None
}

/// The last place at or before `max` (which the caller keeps in range).
fn search_back<T: Copy + Eq>(hay: &[T], needle: &[T], max: usize) -> Option<usize> {
    let m = needle.len();
    let Some(&head) = needle.first() else {
        return Some(max);
    };
    let mut end = max + 1;
    let mut wasted = 0;
    let mut patient = false;
    loop {
        let at = hay[..end].iter().rposition(|&c| c == head)?;
        let same = hay[at..at + m]
            .iter()
            .zip(needle)
            .take_while(|(a, b)| a == b)
            .count();
        if same == m {
            return Some(at);
        }
        end = at;
        wasted += same;
        if wasted > (max + 1 - end) * 4 + 256 && !patient {
            // Everything that starts before `end`, read from the right.
            let len = (end + m - 1).min(hay.len());
            if end == 0 {
                return None;
            }
            match careful(len, |i| hay[len - 1 - i], m, |i| needle[m - 1 - i]) {
                Some(found) => return found.map(|i| len - i - m),
                None => patient = true,
            }
        }
    }
}

/// Looks for one string again and again in strings of one width.
pub(crate) enum Finder<'a> {
    Bytes(&'a [u8]),
    Units(Cow<'a, [u16]>),
    /// A wide string is never part of a narrow one.
    Never,
}
impl<'a> Finder<'a> {
    pub(crate) fn new(hay: View<'_>, needle: View<'a>) -> Finder<'a> {
        match (hay, needle) {
            (View::Latin1(_), View::Latin1(n)) => Finder::Bytes(n),
            (View::Wide(_), View::Wide(n)) => Finder::Units(Cow::Borrowed(n)),
            (View::Wide(_), View::Latin1(n)) => {
                Finder::Units(Cow::Owned(n.iter().map(|&b| u16::from(b)).collect()))
            }
            (View::Latin1(_), View::Wide(_)) => Finder::Never,
        }
    }
    #[inline]
    pub(crate) fn find(&self, hay: View<'_>, from: usize) -> Option<usize> {
        match (self, hay) {
            (Finder::Bytes(n), View::Latin1(h)) => search(h, n, from, both_bytes),
            (Finder::Units(n), View::Wide(h)) => search(h, n, from, both_units),
            _ => None,
        }
    }
}

pub(crate) fn find(hay: View<'_>, needle: View<'_>, from: usize) -> Option<usize> {
    if hay.len() < needle.len() {
        return None;
    }
    Finder::new(hay, needle).find(hay, from)
}

fn matches_at(hay: View<'_>, needle: View<'_>, at: usize) -> bool {
    at <= hay.len()
        && hay.len() - at >= needle.len()
        && hay.slice(at, at + needle.len()).same(needle)
}

// ---- Templates of `replace` ----

/// A piece of the replacement text of `replace`.
pub(crate) enum Piece {
    Text(usize, usize),
    Match,
    Before,
    After,
    Group(usize),
    /// The name between `$<` and `>`.
    Named(usize, usize),
}

/// Takes a replacement text apart. `groups` counts the captures without the
/// whole match; `named` tells whether `$<` means anything.
pub(crate) fn pieces(t: View<'_>, groups: usize, named: bool) -> Vec<Piece> {
    let mut out = Vec::new();
    let len = t.len();
    let mut text = 0;
    let mut at = 0;
    while at < len {
        let next = match t {
            View::Latin1(s) => s[at..].iter().position(|&b| b == b'$'),
            View::Wide(s) => s[at..].iter().position(|&u| u == u16::from(b'$')),
        };
        let Some(i) = next else { break };
        at += i;
        if at + 1 >= len {
            break;
        }
        let digit = |i: usize| {
            let u = if i < len { t.at(i) } else { 0 };
            (48..58).contains(&u).then(|| usize::from(u - 48))
        };
        let c = t.at(at + 1);
        let (piece, size) = match u8::try_from(c).unwrap_or(0) {
            // The first of the two stays as text.
            b'$' => (Some(Piece::Text(at, at + 1)), 2),
            b'&' => (Some(Piece::Match), 2),
            b'`' => (Some(Piece::Before), 2),
            b'\'' => (Some(Piece::After), 2),
            b'0'..=b'9' => {
                let one = usize::from(c - 48);
                let two = digit(at + 2).map(|d| one * 10 + d);
                match two {
                    Some(n) if (1..=groups).contains(&n) => (Some(Piece::Group(n)), 3),
                    // "$00" and the like are text, not group 0 and a digit.
                    Some(0) => (None, 3),
                    _ if (1..=groups).contains(&one) => (Some(Piece::Group(one)), 2),
                    _ => (None, 2),
                }
            }
            b'<' if named => match (at + 2..len).find(|&i| t.at(i) == u16::from(b'>')) {
                Some(end) => (Some(Piece::Named(at + 2, end)), end + 1 - at),
                None => (None, 2),
            },
            _ => (None, 1),
        };
        if let Some(piece) = piece {
            if text < at {
                out.push(Piece::Text(text, at));
            }
            out.push(piece);
            text = at + size;
        }
        at += size;
    }
    if text < len {
        out.push(Piece::Text(text, len));
    }
    out
}

// ---- Converting arguments ----

/// `this` as a string, refusing `undefined` and `null`.
#[inline]
fn this_str(vm: &mut Vm, c: &Call) -> Res<Str> {
    if let Some(s) = c.this.as_string() {
        return Ok(s);
    }
    coercible(vm, c)?;
    vm.to_string(c.this)
}
fn coercible(vm: &mut Vm, c: &Call) -> Res<()> {
    if !c.this.is_nullish() {
        return Ok(());
    }
    let name = match vm.heap.obj(c.func).kind {
        Kind::Native { id, .. } => vm.natives[id as usize].name,
        _ => Atom::NONE,
    };
    let name = vm.heap.atoms.text(name);
    Err(vm.type_error(&format!(
        "String.prototype.{name} called on null or undefined"
    )))
}
/// `thisStringValue`
fn string_value(vm: &mut Vm, c: &Call) -> Res<Value> {
    if c.this.is_string() {
        return Ok(c.this);
    }
    if let Some(o) = c.this.as_object() {
        if let Kind::StringObject(s) = vm.heap.obj(o).kind {
            return Ok(s.into());
        }
    }
    Err(vm.type_error("The receiver is not a string"))
}
/// The search text of `includes` and its kin, which refuse patterns.
/// Notes that all of a string is looked at.
fn work(vm: &mut Vm, s: Str) {
    let len = vm.heap.str_len(s);
    vm.heap.work(len);
}
fn plain_search(vm: &mut Vm, c: &Call) -> Res<Str> {
    let v = c.arg(vm, 0);
    if v.is_object() && regexp::is_regexp(vm, v)? {
        return Err(vm.type_error("First argument must not be a regular expression"));
    }
    vm.to_string(v)
}
/// Argument `i` as a position within `0..=len`.
#[inline]
fn position(vm: &mut Vm, c: &Call, i: usize, len: usize) -> Res<usize> {
    let v = c.arg(vm, i);
    if v.is_undefined() {
        return Ok(0);
    }
    Ok(vm.to_integer(v)?.clamp(0.0, len as f64) as usize)
}

// ---- The constructor ----

fn construct(vm: &mut Vm, c: &Call) -> Res<Value> {
    let s = if c.argc == 0 {
        vm.heap.name(Atom::EMPTY)
    } else {
        let v = c.arg(vm, 0);
        if let (Some(a), false) = (v.as_symbol(), c.is_construct()) {
            let mut out = StrBuf::new();
            out.push_str("Symbol(");
            if let Some(d) = &vm.heap.atoms.symbol(a).description {
                out.push(d.view());
            }
            out.push_str(")");
            return Ok(out.finish(vm));
        }
        vm.to_string(v)?
    };
    if !c.is_construct() {
        return Ok(s.into());
    }
    let proto = vm.proto_from(c.new_target, |i| i.string_proto)?;
    Ok(vm.new_with(proto, Kind::StringObject(s)).into())
}

fn from_char_code(vm: &mut Vm, c: &Call) -> Res<Value> {
    if c.argc == 1 {
        let v = c.arg(vm, 0);
        let u = vm.to_int32(v)? as u16;
        return Ok(if u < 256 {
            vm.heap.char(u as u8).into()
        } else {
            vm.new_units(vec![u])
        });
    }
    let mut out = StrBuf::with_capacity(c.argc);
    for i in 0..c.argc {
        let v = c.arg(vm, i);
        out.push_unit(vm.to_int32(v)? as u16);
    }
    Ok(out.finish(vm))
}

fn from_code_point(vm: &mut Vm, c: &Call) -> Res<Value> {
    let mut out = StrBuf::with_capacity(c.argc);
    for i in 0..c.argc {
        let v = c.arg(vm, i);
        let x = vm.to_number(v)?;
        if !(0.0..=1_114_111.0).contains(&x) || x.fract() != 0.0 {
            let text = number::to_string(x);
            return Err(vm.range_error(&format!("Invalid code point {text}")));
        }
        out.push_code(x as u32);
    }
    Ok(out.finish(vm))
}

fn raw(vm: &mut Vm, c: &Call) -> Res<Value> {
    let v = c.arg(vm, 0);
    let cooked = vm.to_object(v)?;
    let literals = vm.get(cooked, Atom::RAW)?;
    let literals = vm.to_object(literals)?;
    let len = vm.length_of(literals)?;
    let mut out = StrBuf::new();
    let mut i = 0.0;
    while i < len {
        let mark = vm.mark();
        let part = vm.get_index(literals, i)?;
        let part = vm.to_string(part)?;
        out.check(vm, vm.heap.str_len(part))?;
        out.push(vm.heap.view(part));
        i += 1.0;
        if i < len && i < c.argc as f64 {
            let v = c.arg(vm, i as usize);
            let part = vm.to_string(v)?;
            out.check(vm, vm.heap.str_len(part))?;
            out.push(vm.heap.view(part));
        }
        vm.release(mark);
        vm.tick()?;
    }
    Ok(out.finish(vm))
}

// ---- Characters and parts ----

fn to_string(vm: &mut Vm, c: &Call) -> Res<Value> {
    string_value(vm, c)
}

fn at(vm: &mut Vm, c: &Call) -> Res<Value> {
    let s = this_str(vm, c)?;
    let v = c.arg(vm, 0);
    let i = vm.to_integer(v)?;
    let len = vm.heap.str_len(s) as f64;
    let i = if i < 0.0 { len + i } else { i };
    if i < 0.0 || i >= len {
        return Ok(Value::UNDEFINED);
    }
    Ok(cut(vm, s, i as usize, i as usize + 1))
}
fn char_at(vm: &mut Vm, c: &Call) -> Res<Value> {
    let s = this_str(vm, c)?;
    let v = c.arg(vm, 0);
    let i = vm.to_integer(v)?;
    if i < 0.0 || i >= vm.heap.str_len(s) as f64 {
        return Ok(vm.heap.name(Atom::EMPTY).into());
    }
    Ok(cut(vm, s, i as usize, i as usize + 1))
}
fn char_code_at(vm: &mut Vm, c: &Call) -> Res<Value> {
    let s = this_str(vm, c)?;
    let v = c.arg(vm, 0);
    let i = vm.to_integer(v)?;
    if i < 0.0 || i >= vm.heap.str_len(s) as f64 {
        return Ok(Value::NAN);
    }
    Ok(Value::int(i32::from(vm.heap.view(s).at(i as usize))))
}
fn code_point_at(vm: &mut Vm, c: &Call) -> Res<Value> {
    let s = this_str(vm, c)?;
    let v = c.arg(vm, 0);
    let i = vm.to_integer(v)?;
    if i < 0.0 || i >= vm.heap.str_len(s) as f64 {
        return Ok(Value::UNDEFINED);
    }
    Ok(Value::int(vm.heap.view(s).code_point(i as usize).0 as i32))
}

fn concat(vm: &mut Vm, c: &Call) -> Res<Value> {
    let mut s = this_str(vm, c)?;
    for i in 0..c.argc {
        let v = c.arg(vm, i);
        let next = vm.to_string(v)?;
        s = vm.concat(s, next)?;
    }
    Ok(s.into())
}

fn slice(vm: &mut Vm, c: &Call) -> Res<Value> {
    let s = this_str(vm, c)?;
    let len = vm.heap.str_len(s) as f64;
    let (a, b) = (c.arg(vm, 0), c.arg(vm, 1));
    let from = vm.to_relative(a, len, 0.0)?;
    let to = vm.to_relative(b, len, len)?;
    Ok(cut(vm, s, from as usize, to as usize))
}
fn substring(vm: &mut Vm, c: &Call) -> Res<Value> {
    let s = this_str(vm, c)?;
    let len = vm.heap.str_len(s);
    let a = position(vm, c, 0, len)?;
    let b = if c.arg(vm, 1).is_undefined() {
        len
    } else {
        position(vm, c, 1, len)?
    };
    Ok(cut(vm, s, a.min(b), a.max(b)))
}
fn substr(vm: &mut Vm, c: &Call) -> Res<Value> {
    let s = this_str(vm, c)?;
    let len = vm.heap.str_len(s) as f64;
    let (a, b) = (c.arg(vm, 0), c.arg(vm, 1));
    let from = vm.to_relative(a, len, 0.0)?;
    let count = if b.is_undefined() {
        len
    } else {
        vm.to_integer(b)?
    };
    let to = (from + count.clamp(0.0, len)).min(len);
    Ok(cut(vm, s, from as usize, to as usize))
}

fn repeat(vm: &mut Vm, c: &Call) -> Res<Value> {
    let s = this_str(vm, c)?;
    let v = c.arg(vm, 0);
    let n = vm.to_integer(v)?;
    if n < 0.0 || n.is_infinite() {
        let text = number::to_string(n);
        return Err(vm.range_error(&format!("Invalid count value: {text}")));
    }
    let len = vm.heap.str_len(s);
    if n == 0.0 || len == 0 {
        return Ok(vm.heap.name(Atom::EMPTY).into());
    }
    if len as f64 * n > MAX_STRING as f64 {
        return Err(vm.range_error("Invalid string length"));
    }
    let n = n as usize;
    if n == 1 {
        return Ok(s.into());
    }
    let wide = matches!(vm.heap.view(s), View::Wide(_));
    vm.reserve(len * n * if wide { 2 } else { 1 })?;
    let out = match vm.heap.view(s) {
        View::Latin1(b) => StrBuf::Narrow(b.repeat(n)),
        View::Wide(b) => StrBuf::Wide(b.repeat(n)),
    };
    Ok(out.finish(vm))
}

fn pad(vm: &mut Vm, c: &Call, start: bool) -> Res<Value> {
    let s = this_str(vm, c)?;
    let v = c.arg(vm, 0);
    let max = vm.to_length(v)?;
    let len = vm.heap.str_len(s);
    if max <= len as f64 {
        return Ok(s.into());
    }
    let v = c.arg(vm, 1);
    let fill = if v.is_undefined() {
        vm.heap.char(b' ')
    } else {
        vm.to_string(v)?
    };
    if vm.heap.str_len(fill) == 0 {
        return Ok(s.into());
    }
    if max > MAX_STRING as f64 {
        return Err(vm.range_error("Invalid string length"));
    }
    let max = max as usize;
    vm.reserve(max * 2)?;
    vm.heap.flatten(s);
    vm.heap.flatten(fill);
    let (text, fill) = (vm.heap.peek(s), vm.heap.peek(fill));
    let mut out = StrBuf::with_capacity(max);
    if !start {
        out.push(text);
    }
    let mut left = max - len;
    while left > 0 {
        let n = left.min(fill.len());
        out.push(fill.slice(0, n));
        left -= n;
    }
    if start {
        out.push(text);
    }
    Ok(out.finish(vm))
}
fn pad_start(vm: &mut Vm, c: &Call) -> Res<Value> {
    pad(vm, c, true)
}
fn pad_end(vm: &mut Vm, c: &Call) -> Res<Value> {
    pad(vm, c, false)
}

/// White space and line ends, as the language counts them.
pub(crate) fn is_space(u: u16) -> bool {
    matches!(
        u,
        9..=13 | 32 | 0xA0 | 0x1680 | 0x2000..=0x200A | 0x2028 | 0x2029 | 0x202F | 0x205F | 0x3000 | 0xFEFF
    )
}
fn trimmed(vm: &mut Vm, c: &Call, start: bool, end: bool) -> Res<Value> {
    let s = this_str(vm, c)?;
    work(vm, s);
    let view = vm.heap.view(s);
    let len = view.len();
    let mut from = 0;
    while start && from < len && is_space(view.at(from)) {
        from += 1;
    }
    let mut to = len;
    while end && to > from && is_space(view.at(to - 1)) {
        to -= 1;
    }
    Ok(cut(vm, s, from, to))
}
fn trim(vm: &mut Vm, c: &Call) -> Res<Value> {
    trimmed(vm, c, true, true)
}
fn trim_start(vm: &mut Vm, c: &Call) -> Res<Value> {
    trimmed(vm, c, true, false)
}
fn trim_end(vm: &mut Vm, c: &Call) -> Res<Value> {
    trimmed(vm, c, false, true)
}

fn lone_surrogate(s: &[u16]) -> Option<usize> {
    let mut i = 0;
    while i < s.len() {
        match s[i] {
            0xD800..=0xDBFF if s.get(i + 1).is_some_and(|u| (0xDC00..0xE000).contains(u)) => i += 2,
            0xD800..=0xDFFF => return Some(i),
            _ => i += 1,
        }
    }
    None
}
fn is_well_formed(vm: &mut Vm, c: &Call) -> Res<Value> {
    let s = this_str(vm, c)?;
    work(vm, s);
    Ok(match vm.heap.view(s) {
        View::Latin1(_) => true,
        View::Wide(w) => lone_surrogate(w).is_none(),
    }
    .into())
}
fn to_well_formed(vm: &mut Vm, c: &Call) -> Res<Value> {
    let s = this_str(vm, c)?;
    work(vm, s);
    let View::Wide(w) = vm.heap.view(s) else {
        return Ok(s.into());
    };
    let Some(mut at) = lone_surrogate(w) else {
        return Ok(s.into());
    };
    let mut out = w.to_vec();
    loop {
        out[at] = 0xFFFD;
        match lone_surrogate(&out[at + 1..]) {
            Some(i) => at += 1 + i,
            None => break,
        }
    }
    Ok(vm.new_units(out))
}

// ---- Searching methods ----

fn index_of(vm: &mut Vm, c: &Call) -> Res<Value> {
    let s = this_str(vm, c)?;
    work(vm, s);
    let v = c.arg(vm, 0);
    let what = vm.to_string(v)?;
    let from = position(vm, c, 1, vm.heap.str_len(s))?;
    vm.heap.flatten(s);
    vm.heap.flatten(what);
    let found = find(vm.heap.peek(s), vm.heap.peek(what), from);
    Ok(found.map_or(Value::int(-1), Value::from_usize))
}
fn last_index_of(vm: &mut Vm, c: &Call) -> Res<Value> {
    let s = this_str(vm, c)?;
    work(vm, s);
    let v = c.arg(vm, 0);
    let what = vm.to_string(v)?;
    let v = c.arg(vm, 1);
    let max = vm.to_number(v)?;
    let max = if max.is_nan() {
        f64::INFINITY
    } else {
        max.trunc()
    };
    vm.heap.flatten(s);
    vm.heap.flatten(what);
    let (hay, needle) = (vm.heap.peek(s), vm.heap.peek(what));
    if needle.len() > hay.len() {
        return Ok(Value::int(-1));
    }
    let max = max.clamp(0.0, (hay.len() - needle.len()) as f64) as usize;
    let found = match (hay, needle) {
        (View::Latin1(h), View::Latin1(n)) => search_back(h, n, max),
        (View::Wide(h), View::Wide(n)) => search_back(h, n, max),
        (View::Wide(h), View::Latin1(_)) => search_back(h, &needle.to_units(), max),
        (View::Latin1(_), View::Wide(_)) => None,
    };
    Ok(found.map_or(Value::int(-1), Value::from_usize))
}
fn includes(vm: &mut Vm, c: &Call) -> Res<Value> {
    let s = this_str(vm, c)?;
    work(vm, s);
    let what = plain_search(vm, c)?;
    let from = position(vm, c, 1, vm.heap.str_len(s))?;
    vm.heap.flatten(s);
    vm.heap.flatten(what);
    Ok(find(vm.heap.peek(s), vm.heap.peek(what), from)
        .is_some()
        .into())
}
fn starts_with(vm: &mut Vm, c: &Call) -> Res<Value> {
    let s = this_str(vm, c)?;
    let what = plain_search(vm, c)?;
    let from = position(vm, c, 1, vm.heap.str_len(s))?;
    vm.heap.flatten(s);
    vm.heap.flatten(what);
    Ok(matches_at(vm.heap.peek(s), vm.heap.peek(what), from).into())
}
fn ends_with(vm: &mut Vm, c: &Call) -> Res<Value> {
    let s = this_str(vm, c)?;
    let what = plain_search(vm, c)?;
    let len = vm.heap.str_len(s);
    let end = if c.arg(vm, 1).is_undefined() {
        len
    } else {
        position(vm, c, 1, len)?
    };
    vm.heap.flatten(s);
    vm.heap.flatten(what);
    let (hay, needle) = (vm.heap.peek(s), vm.heap.peek(what));
    Ok((needle.len() <= end && matches_at(hay, needle, end - needle.len())).into())
}

// ---- Methods that may hand over to a pattern ----

/// The method a pattern-like argument brings along. Primitives have none,
/// whatever their prototypes say.
fn handover(vm: &mut Vm, v: Value, key: Atom) -> Res<Option<Value>> {
    if v.is_object() {
        vm.method(v, key)
    } else {
        Ok(None)
    }
}

fn match_(vm: &mut Vm, c: &Call) -> Res<Value> {
    coercible(vm, c)?;
    let v = c.arg(vm, 0);
    if let Some(f) = handover(vm, v, sym::MATCH)? {
        if let Some(rx) = regexp::own_method(vm, f, regexp::MATCH, v) {
            return regexp::match_in(vm, rx, c.this);
        }
        return vm.call(f, v, &[c.this]);
    }
    let s = vm.to_string(c.this)?;
    let rx = regexp::create(vm, v, Value::UNDEFINED)?;
    vm.invoke(rx, sym::MATCH, &[s.into()])
}
fn match_all(vm: &mut Vm, c: &Call) -> Res<Value> {
    coercible(vm, c)?;
    let v = c.arg(vm, 0);
    if v.is_object() {
        needs_global(vm, v, "matchAll")?;
    }
    if let Some(f) = handover(vm, v, sym::MATCH_ALL)? {
        return vm.call(f, v, &[c.this]);
    }
    let s = vm.to_string(c.this)?;
    let g = vm.new_str("g");
    let rx = regexp::create(vm, v, g)?;
    vm.invoke(rx, sym::MATCH_ALL, &[s.into()])
}
fn search_(vm: &mut Vm, c: &Call) -> Res<Value> {
    coercible(vm, c)?;
    let v = c.arg(vm, 0);
    if let Some(f) = handover(vm, v, sym::SEARCH)? {
        return vm.call(f, v, &[c.this]);
    }
    let s = vm.to_string(c.this)?;
    let rx = regexp::create(vm, v, Value::UNDEFINED)?;
    vm.invoke(rx, sym::SEARCH, &[s.into()])
}

/// A pattern given to `matchAll` or `replaceAll` has to be a global one.
fn needs_global(vm: &mut Vm, v: Value, name: &str) -> Res<()> {
    if regexp::is_regexp(vm, v)? {
        let flags = vm.get_v(v, Atom::FLAGS)?;
        if flags.is_nullish() {
            return Err(vm.type_error("The flags are undefined or null"));
        }
        let flags = vm.to_string(flags)?;
        if !vm.heap.view(flags).units().any(|u| u == u16::from(b'g')) {
            return Err(vm.type_error(&format!(
                "String.prototype.{name} needs a regular expression with the g flag"
            )));
        }
    }
    Ok(())
}

fn replace(vm: &mut Vm, c: &Call) -> Res<Value> {
    coercible(vm, c)?;
    let (v, with) = (c.arg(vm, 0), c.arg(vm, 1));
    if let Some(f) = handover(vm, v, sym::REPLACE)? {
        if let Some(rx) = regexp::own_method(vm, f, regexp::REPLACE, v) {
            return regexp::replace_in(vm, rx, c.this, with);
        }
        return vm.call(f, v, &[c.this, with]);
    }
    replace_text(vm, c.this, v, with, false)
}
fn replace_all(vm: &mut Vm, c: &Call) -> Res<Value> {
    coercible(vm, c)?;
    let (v, with) = (c.arg(vm, 0), c.arg(vm, 1));
    if v.is_object() {
        needs_global(vm, v, "replaceAll")?;
    }
    if let Some(f) = handover(vm, v, sym::REPLACE)? {
        if let Some(rx) = regexp::own_method(vm, f, regexp::REPLACE, v) {
            return regexp::replace_in(vm, rx, c.this, with);
        }
        return vm.call(f, v, &[c.this, with]);
    }
    replace_text(vm, c.this, v, with, true)
}

fn replace_text(vm: &mut Vm, this: Value, what: Value, with: Value, all: bool) -> Res<Value> {
    let s = vm.to_string(this)?;
    let what = vm.to_string(what)?;
    let call = vm.is_callable(with);
    let template = if call { what } else { vm.to_string(with)? };
    vm.heap.flatten(s);
    vm.heap.flatten(what);
    vm.heap.flatten(template);
    let len = vm.heap.str_len(s);
    let size = vm.heap.str_len(what);
    let Some(first) = find(vm.heap.peek(s), vm.heap.peek(what), 0) else {
        return Ok(s.into());
    };
    let parts = if call {
        Vec::new()
    } else {
        pieces(vm.heap.peek(template), 0, false)
    };
    // Kept across the calls below, so it cannot borrow from the heap.
    let needle = match vm.heap.peek(s) {
        _ if !all => (Vec::new(), Vec::new()),
        View::Latin1(_) => (
            vm.heap.peek(what).units().map(|u| u as u8).collect(),
            Vec::new(),
        ),
        View::Wide(_) => (Vec::new(), vm.heap.peek(what).to_units()),
    };
    let mut out = StrBuf::like(vm.heap.peek(s), len);
    let mut done = 0;
    let mut at = first;
    loop {
        out.check(vm, at - done)?;
        out.push(vm.heap.peek(s).slice(done, at));
        if call {
            let mark = vm.mark();
            let r = vm.call(
                with,
                Value::UNDEFINED,
                &[what.into(), Value::from_usize(at), s.into()],
            )?;
            let r = vm.to_string(r)?;
            out.check(vm, vm.heap.str_len(r))?;
            out.push(vm.heap.view(r));
            vm.release(mark);
        } else {
            for p in &parts {
                let (view, from, to) = match *p {
                    Piece::Text(from, to) => (template, from, to),
                    Piece::Match => (what, 0, size),
                    Piece::Before => (s, 0, at),
                    Piece::After => (s, at + size, len),
                    Piece::Group(_) | Piece::Named(..) => continue,
                };
                out.check(vm, to - from)?;
                out.push(vm.heap.peek(view).slice(from, to));
            }
        }
        done = at + size;
        if !all {
            break;
        }
        vm.tick()?;
        let next = at + size.max(1);
        let hay = vm.heap.peek(s);
        let found = match hay {
            View::Latin1(h) => search(h, &needle.0, next, both_bytes),
            View::Wide(h) => search(h, &needle.1, next, both_units),
        };
        match found {
            Some(i) => at = i,
            None => break,
        }
    }
    out.check(vm, len - done)?;
    out.push(vm.heap.peek(s).slice(done, len));
    Ok(out.finish(vm))
}

/// Looks now and then whether the pieces a split makes still fit in memory.
/// They are not protected while the list grows, because nothing collects.
#[inline]
pub(crate) fn check_parts(vm: &mut Vm, parts: &[Value]) -> Res<()> {
    if parts.len() & 0xFFF != 0xFFF {
        return Ok(());
    }
    let mark = vm.mark();
    vm.heap.temps.extend_from_slice(parts);
    let fits = vm.reserve(parts.len() * 16 + (1 << 20) + 1);
    vm.release(mark);
    fits
}

fn split(vm: &mut Vm, c: &Call) -> Res<Value> {
    coercible(vm, c)?;
    let (v, limit) = (c.arg(vm, 0), c.arg(vm, 1));
    if let Some(f) = handover(vm, v, sym::SPLIT)? {
        if let Some(rx) = regexp::own_method(vm, f, regexp::SPLIT, v) {
            return regexp::split_in(vm, rx, c.this, limit);
        }
        return vm.call(f, v, &[c.this, limit]);
    }
    let s = vm.to_string(c.this)?;
    let limit = if limit.is_undefined() {
        u32::MAX
    } else {
        vm.to_uint32(limit)?
    } as usize;
    let sep = vm.to_string(v)?;
    if limit == 0 {
        return Ok(vm.new_array(Vec::new()).into());
    }
    if v.is_undefined() {
        return Ok(vm.new_array(vec![s.into()]).into());
    }
    let len = vm.heap.str_len(s);
    let size = vm.heap.str_len(sep);
    if len == 0 {
        let parts = if size == 0 {
            Vec::new()
        } else {
            vec![s.into()]
        };
        return Ok(vm.new_array(parts).into());
    }
    vm.heap.flatten(s);
    vm.heap.flatten(sep);
    if size == 0 {
        let n = len.min(limit);
        vm.reserve(n * 8)?;
        let mut parts = Vec::with_capacity(n);
        for i in 0..n {
            parts.push(vm.heap.raw_substring(s, i, i + 1).into());
            check_parts(vm, &parts)?;
        }
        return Ok(vm.new_array(parts).into());
    }
    // The places first, so that the separator is looked for in one go.
    let mut cuts: Vec<u32> = Vec::new();
    let most = vm.limits.heap / 32;
    {
        let hay = vm.heap.peek(s);
        let finder = Finder::new(hay, vm.heap.peek(sep));
        let mut at = 0;
        while let Some(i) = finder.find(hay, at) {
            cuts.push(i as u32);
            if cuts.len() >= limit || cuts.len() > most {
                break;
            }
            at = i + size;
        }
    }
    if cuts.len() > most {
        return Err(vm.range_error("Out of memory"));
    }
    if cuts.is_empty() {
        return Ok(vm.new_array(vec![s.into()]).into());
    }
    let empty = Value::from(vm.heap.name(Atom::EMPTY));
    let mut parts = Vec::with_capacity(cuts.len() + 1);
    let mut from = 0;
    let more = cuts.len() < limit;
    let ends = cuts
        .into_iter()
        .map(|i| i as usize)
        .chain(more.then_some(len));
    for to in ends {
        parts.push(if from == to {
            empty
        } else {
            vm.heap.raw_substring(s, from, to).into()
        });
        from = to + size;
        check_parts(vm, &parts)?;
    }
    Ok(vm.new_array(parts).into())
}

// ---- Letter case ----

fn lower_byte(b: u8) -> u8 {
    match b {
        b'A'..=b'Z' | 0xC0..=0xD6 | 0xD8..=0xDE => b + 32,
        _ => b,
    }
}

/// Where the letters begin that the standard library does not know.
const NEWER: char = '\u{A7CE}';

fn small(c: char, mut push: impl FnMut(u32)) {
    let mut to = c.to_lowercase();
    match (to.next(), to.next()) {
        (Some(only), None) if only == c && c >= NEWER => push(newer_other(c.into(), false)),
        _ => c.to_lowercase().for_each(|c| push(c.into())),
    }
}
fn capital(c: char, mut push: impl FnMut(u32)) {
    let mut to = c.to_uppercase();
    match (to.next(), to.next()) {
        (Some(only), None) if only == c && c >= NEWER => push(newer_other(c.into(), true)),
        _ => c.to_uppercase().for_each(|c| push(c.into())),
    }
}

/// Lower case for text with a capital sigma, whose small form depends on the
/// letters around it. The standard library knows that rule, and a lone
/// surrogate is neither a letter nor skipped by it, so cutting there is right.
fn lower_with_sigma(w: &[u16]) -> StrBuf {
    let mut out = StrBuf::Wide(Vec::with_capacity(w.len()));
    let mut rest = w;
    loop {
        let stop = lone_surrogate(rest).unwrap_or(rest.len());
        for c in String::from_utf16_lossy(&rest[..stop])
            .to_lowercase()
            .chars()
        {
            small(c, |c| out.push_code(c));
        }
        let Some(&lone) = rest.get(stop) else {
            return out;
        };
        out.push_unit(lone);
        rest = &rest[stop + 1..];
    }
}

/// Text in the other case, or nothing when that changes no letter.
#[inline(never)]
fn lowered(view: View<'_>) -> Option<StrBuf> {
    Some(match view {
        View::Latin1(b) => {
            let i = b.iter().position(|&b| lower_byte(b) != b)?;
            let mut out = Vec::with_capacity(b.len());
            out.extend_from_slice(&b[..i]);
            out.extend(b[i..].iter().map(|&b| lower_byte(b)));
            StrBuf::Narrow(out)
        }
        View::Wide(w) if w.contains(&0x3A3) => lower_with_sigma(w),
        View::Wide(_) => {
            let mut out = StrBuf::Wide(Vec::with_capacity(view.len()));
            let mut i = 0;
            while i < view.len() {
                let (code, size) = view.code_point(i);
                if code < 128 {
                    out.push_unit(u16::from((code as u8).to_ascii_lowercase()));
                } else {
                    match char::from_u32(code) {
                        Some(c) => small(c, |c| out.push_code(c)),
                        None => out.push_code(code),
                    }
                }
                i += size;
            }
            out
        }
    })
}
/// The capital, for the letters whose capital is one byte as well.
fn upper_byte(b: u8) -> u8 {
    match b {
        b'a'..=b'z' | 0xE0..=0xF6 | 0xF8..=0xFE => b - 32,
        _ => b,
    }
}

#[inline(never)]
fn raised(view: View<'_>) -> Option<StrBuf> {
    Some(match view {
        View::Latin1(b) => {
            let i = b
                .iter()
                .position(|&b| upper_byte(b) != b || matches!(b, 0xB5 | 0xDF | 0xFF))?;
            let mut out = Vec::with_capacity(b.len());
            out.extend_from_slice(&b[..i]);
            out.extend(b[i..].iter().map(|&b| upper_byte(b)));
            // Three letters have no capital of one byte.
            if b.is_ascii() || !b.iter().any(|b| matches!(b, 0xB5 | 0xDF | 0xFF)) {
                StrBuf::Narrow(out)
            } else {
                let mut grown = StrBuf::with_capacity(b.len() + 8);
                for b in out {
                    match b {
                        0xB5 => grown.push_unit(0x39C),
                        0xDF => grown.push_str("SS"),
                        0xFF => grown.push_unit(0x178),
                        b => grown.push_unit(u16::from(b)),
                    }
                }
                grown
            }
        }
        View::Wide(_) => {
            let mut out = StrBuf::Wide(Vec::with_capacity(view.len()));
            let mut i = 0;
            while i < view.len() {
                let (code, size) = view.code_point(i);
                if code < 128 {
                    out.push_unit(u16::from((code as u8).to_ascii_uppercase()));
                } else {
                    match char::from_u32(code) {
                        Some(c) => capital(c, |c| out.push_code(c)),
                        None => out.push_code(code),
                    }
                }
                i += size;
            }
            out
        }
    })
}
/// A few plain letters in the other case, worked out without a buffer. Most
/// texts whose case is changed are a word or its first letter.
fn small_case(vm: &mut Vm, s: Str, upper: bool) -> Option<Value> {
    let mut out = [0; 15];
    let View::Latin1(b) = vm.heap.view(s) else {
        return None;
    };
    let here = out.get_mut(..b.len())?;
    let mut changed = false;
    let mut all = 0;
    for (to, &b) in here.iter_mut().zip(b) {
        *to = if upper {
            b.to_ascii_uppercase()
        } else {
            b.to_ascii_lowercase()
        };
        all |= b;
        changed |= *to != b;
    }
    if all >= 128 {
        return None;
    }
    if !changed {
        return Some(s.into());
    }
    let n = b.len();
    Some(vm.heap.string(View::Latin1(&out[..n])).into())
}
fn to_lower(vm: &mut Vm, c: &Call) -> Res<Value> {
    let s = this_str(vm, c)?;
    if let Some(v) = small_case(vm, s, false) {
        return Ok(v);
    }
    work(vm, s);
    let changed = lowered(vm.heap.view(s));
    Ok(changed.map_or(s.into(), |out| out.finish(vm)))
}
fn to_upper(vm: &mut Vm, c: &Call) -> Res<Value> {
    let s = this_str(vm, c)?;
    if let Some(v) = small_case(vm, s, true) {
        return Ok(v);
    }
    work(vm, s);
    let changed = raised(vm.heap.view(s));
    Ok(changed.map_or(s.into(), |out| out.finish(vm)))
}
/// Both for a language that has rules of its own and applied them already.
pub(crate) fn change_case(view: View<'_>, upper: bool) -> Vec<u16> {
    match if upper { raised(view) } else { lowered(view) } {
        Some(StrBuf::Narrow(b)) => b.into_iter().map(u16::from).collect(),
        Some(StrBuf::Wide(w)) => w,
        None => view.to_units(),
    }
}
/// `toLocaleUpperCase` and, without [`Call::data`], `toLocaleLowerCase`.
fn to_locale_case(vm: &mut Vm, c: &Call) -> Res<Value> {
    let s = this_str(vm, c)?;
    work(vm, s);
    let upper = c.data == 1;
    if let Some(units) = super::intl::map_case(vm, s, c.arg(vm, 0), upper)? {
        return Ok(vm.new_units(units));
    }
    let view = vm.heap.view(s);
    let changed = if upper { raised(view) } else { lowered(view) };
    Ok(changed.map_or(s.into(), |out| out.finish(vm)))
}

// ---- Normal forms and comparing ----

#[derive(Clone, Copy, PartialEq)]
enum Form {
    Nfc,
    Nfd,
    Nfkc,
    Nfkd,
}

/// Lone surrogates belong to no form and nothing combines with them, so the
/// text between them is handled piece by piece.
fn normalized(w: &[u16], form: Form) -> Vec<u16> {
    let mut out = Vec::with_capacity(w.len() + w.len() / 8);
    let mut rest = w;
    loop {
        let stop = lone_surrogate(rest).unwrap_or(rest.len());
        let chars =
            char::decode_utf16(rest[..stop].iter().copied()).map(|c| c.unwrap_or('\u{FFFD}'));
        let mut unit = [0; 2];
        let mut push = |c: char| out.extend_from_slice(c.encode_utf16(&mut unit));
        match form {
            Form::Nfc => chars.nfc().for_each(&mut push),
            Form::Nfd => chars.nfd().for_each(&mut push),
            Form::Nfkc => chars.nfkc().for_each(&mut push),
            Form::Nfkd => chars.nfkd().for_each(&mut push),
        }
        let Some(&lone) = rest.get(stop) else {
            return out;
        };
        out.push(lone);
        rest = &rest[stop + 1..];
    }
}

fn normalize(vm: &mut Vm, c: &Call) -> Res<Value> {
    let s = this_str(vm, c)?;
    work(vm, s);
    let v = c.arg(vm, 0);
    let form = if v.is_undefined() {
        Form::Nfc
    } else {
        let f = vm.to_string(v)?;
        let view = vm.heap.view(f);
        if view.is_str("NFC") {
            Form::Nfc
        } else if view.is_str("NFD") {
            Form::Nfd
        } else if view.is_str("NFKC") {
            Form::Nfkc
        } else if view.is_str("NFKD") {
            Form::Nfkd
        } else {
            return Err(
                vm.range_error("The normalization form should be one of NFC, NFD, NFKC, NFKD")
            );
        }
    };
    let out = match vm.heap.view(s) {
        // Nothing below U+0300 changes when composing, and ASCII never does.
        View::Latin1(b) if form == Form::Nfc || b.is_ascii() => return Ok(s.into()),
        View::Latin1(b) => normalized(&b.iter().map(|&b| u16::from(b)).collect::<Vec<_>>(), form),
        View::Wide(w) => {
            let chars = || char::decode_utf16(w.iter().copied()).map(|c| c.unwrap_or('\u{FFFD}'));
            if form == Form::Nfc && is_nfc_quick(chars()) == IsNormalized::Yes {
                return Ok(s.into());
            }
            normalized(w, form)
        }
    };
    Ok(vm.new_units(out))
}

/// ASCII in the order dictionaries and file lists use: spaces, marks,
/// digits, letters. Place in this list is the first thing compared.
const ORDER: &[u8] =
    b"\t\n\x0B\x0C\r _-,;:!?.'\"()[]{}@*/\\&#%`^+<=>|~$0123456789abcdefghijklmnopqrstuvwxyz";
const WEIGHTS: [u8; 128] = {
    let mut w = [0_u8; 128];
    let mut i = 0;
    while i < ORDER.len() {
        let c = ORDER[i];
        w[c as usize] = i as u8 + 1;
        if c.is_ascii_lowercase() {
            w[c as usize - 32] = i as u8 + 1;
        }
        i += 1;
    }
    w
};

/// Three rounds of comparing: which letters, then their accents, then case.
#[derive(Default)]
struct SortKey {
    letters: Vec<u32>,
    accents: Vec<u32>,
    cases: Vec<u8>,
    codes: Vec<u32>,
}
/// How a language or a caller wants strings compared.
pub(crate) struct Order {
    /// Letters with a place of their own: each word is a letter of the plain
    /// alphabet and those that follow it.
    pub alphabet: &'static str,
    /// Whether `ä` counts as `ae`.
    pub phonebook: bool,
    /// Whether digits are compared by the number they make.
    pub numeric: bool,
    /// Whether spaces and punctuation are passed over.
    pub skip_marks: bool,
    pub accents: bool,
    pub cases: bool,
    pub upper_first: bool,
}
const PLAIN: Order = Order {
    alphabet: "",
    phonebook: false,
    numeric: false,
    skip_marks: false,
    accents: true,
    cases: true,
    upper_first: false,
};

fn weight(c: char) -> u32 {
    match c {
        '\0'..='\x7F' => match WEIGHTS[c as usize] {
            // Room behind each letter for those a language adds.
            w if c.is_ascii_alphabetic() => 0x0300_0000 | u32::from(w) << 8,
            w if c.is_ascii_digit() => 0x0200_0000 | u32::from(w),
            w => u32::from(w),
        },
        c if c.is_alphabetic() => 0x0400_0000 | c as u32,
        c if c.is_numeric() => 0x0200_0000 | c as u32,
        c if c.is_whitespace() => u32::from(WEIGHTS[32]),
        c => 0x0100_0000 | c as u32,
    }
}

impl SortKey {
    fn of(s: View<'_>, order: &Order) -> SortKey {
        let mut key = SortKey::default();
        let whole = !order.alphabet.is_empty() || order.phonebook;
        let form = if whole { Form::Nfc } else { Form::Nfd };
        let units = normalized(&s.to_units(), form);
        let view = View::Wide(&units);
        let mut i = 0;
        while i < view.len() {
            let (code, size) = view.code_point(i);
            let Some(c) = char::from_u32(code) else {
                i += size;
                key.codes.push(code);
                key.letter(0x0400_0000 | code, 0, false);
                continue;
            };
            if order.numeric && c.is_ascii_digit() {
                i += key.number(&units[i..]);
                continue;
            }
            i += size;
            if whole && !c.is_ascii() && !key.own_letter(c, order) {
                let mut parts = String::new();
                parts.extend(std::iter::once(c).nfd());
                parts.chars().for_each(|c| key.push(c, order));
            } else if !whole || c.is_ascii() {
                key.push(c, order);
            }
        }
        key
    }

    /// A run of digits as its length and then the digits, which sorts it by
    /// value. Returns how many units it took.
    fn number(&mut self, units: &[u16]) -> usize {
        let digit = |u: &&u16| (0x30..=0x39).contains(*u);
        let len = units.iter().take_while(digit).count();
        let run = &units[..len];
        let zeros = run.iter().take_while(|&&u| u == 0x30).count();
        self.letter(0x0200_0100 + (len - zeros) as u32, 0, false);
        for &u in &run[zeros..] {
            self.letter(0x0200_0000 | u32::from(u), 0, false);
        }
        self.codes.extend(run.iter().map(|&u| u32::from(u)));
        len
    }

    /// Letters the language of the reader counts as letters of their own.
    fn own_letter(&mut self, c: char, order: &Order) -> bool {
        let small = c.to_lowercase().next().unwrap_or(c);
        let upper = small != c;
        if order.phonebook {
            let base = match small {
                'ä' => 'a',
                'ö' => 'o',
                'ü' => 'u',
                _ => return false,
            };
            self.codes.push(c as u32);
            self.letter(weight(base), 1, upper);
            self.letter(weight('e'), 1, upper);
            return true;
        }
        let place = order.alphabet.split(' ').find_map(|word| {
            let place = word.chars().position(|l| l == small)?;
            Some((word.chars().next()?, place))
        });
        let Some((base, place)) = place else {
            return false;
        };
        self.codes.push(c as u32);
        self.letter(weight(base) + place as u32, 0, upper);
        true
    }

    fn push(&mut self, c: char, order: &Order) {
        self.codes.push(c as u32);
        if canonical_combining_class(c) != 0 {
            self.accents.push(c as u32);
            return;
        }
        // Letters that carry their difference inside, sorted beside the
        // plain ones; everything of the alphabet keeps the ASCII weights.
        let small = c.to_lowercase().next().unwrap_or(c);
        let upper = small != c;
        let (base, second, mark) = match small {
            'ß' => ('s', Some('s'), 1),
            'æ' => ('a', Some('e'), 1),
            'œ' => ('o', Some('e'), 1),
            'ø' => ('o', None, 0x338),
            'ł' => ('l', None, 0x338),
            'đ' | 'ð' => ('d', None, 0x335),
            'ħ' => ('h', None, 0x335),
            'ŧ' => ('t', None, 0x335),
            'ı' => ('i', None, 1),
            c => (c, None, 0),
        };
        let w = weight(base);
        if w == 0 {
            // Control characters are not there when sorting.
            return;
        }
        if order.skip_marks && w < 0x0200_0000 {
            self.codes.pop();
            return;
        }
        self.letter(w, mark, upper);
        if let Some(second) = second {
            self.letter(weight(second), mark, upper);
        }
    }
    fn letter(&mut self, weight: u32, mark: u32, upper: bool) {
        self.letters.push(weight);
        self.accents.push(0);
        if mark != 0 {
            self.accents.push(mark);
        }
        self.cases.push(u8::from(upper));
    }
}

/// How two strings sort for a reader. Strings that are different ways to
/// write the same characters are equal.
pub(crate) fn collate(a: View<'_>, b: View<'_>) -> Ordering {
    if let (View::Latin1(x), View::Latin1(y)) = (a, b) {
        if let Some(order) = collate_ascii(x, y) {
            return order;
        }
    }
    if a.same(b) {
        return Ordering::Equal;
    }
    collate_by(a, b, &PLAIN)
}
/// The same with the wishes of a language or a caller.
pub(crate) fn collate_by(a: View<'_>, b: View<'_>, order: &Order) -> Ordering {
    let (x, y) = (SortKey::of(a, order), SortKey::of(b, order));
    let mut result = x.letters.cmp(&y.letters);
    if order.accents {
        result = result.then_with(|| x.accents.cmp(&y.accents));
    }
    if order.cases {
        let cases = || match order.upper_first {
            // Texts of the same letters have equally many cases.
            true => y.cases.cmp(&x.cases),
            false => x.cases.cmp(&y.cases),
        };
        result = result.then_with(cases);
    }
    if order.accents && order.cases {
        result = result.then_with(|| x.codes.cmp(&y.codes));
    }
    result
}
/// `None` as soon as something other than plain ASCII text could matter.
fn collate_ascii(x: &[u8], y: &[u8]) -> Option<Ordering> {
    let weight = |b: u8| match WEIGHTS.get(usize::from(b)) {
        Some(0) | None => None,
        Some(&w) => Some(w),
    };
    let mut case = Ordering::Equal;
    let mut letters = Ordering::Equal;
    for (&a, &b) in x.iter().zip(y) {
        if a == b && a < 128 {
            weight(a)?;
            continue;
        }
        let (v, w) = (weight(a)?, weight(b)?);
        if v != w {
            letters = v.cmp(&w);
            break;
        }
        // Same letter, so exactly one of the two is a capital.
        case = case.then(b.cmp(&a));
    }
    if letters != Ordering::Equal {
        // A mark right after the difference would belong to it, but marks are
        // never Latin-1.
        return Some(letters);
    }
    let shared = x.len().min(y.len());
    for &b in x[shared..].iter().chain(&y[shared..]) {
        weight(b)?;
    }
    Some(x.len().cmp(&y.len()).then(case))
}

fn locale_compare(vm: &mut Vm, c: &Call) -> Res<Value> {
    let s = this_str(vm, c)?;
    work(vm, s);
    let v = c.arg(vm, 0);
    let t = vm.to_string(v)?;
    vm.root(t.into());
    super::intl::locale_compare(vm, s, t, c.arg(vm, 1), c.arg(vm, 2))
}

// ---- Old HTML helpers ----

const HTML: &[(&str, &str, &str)] = &[
    ("anchor", "a", "name"),
    ("big", "big", ""),
    ("blink", "blink", ""),
    ("bold", "b", ""),
    ("fixed", "tt", ""),
    ("fontcolor", "font", "color"),
    ("fontsize", "font", "size"),
    ("italics", "i", ""),
    ("link", "a", "href"),
    ("small", "small", ""),
    ("strike", "strike", ""),
    ("sub", "sub", ""),
    ("sup", "sup", ""),
];
fn html(vm: &mut Vm, c: &Call) -> Res<Value> {
    let (_, tag, attribute) = HTML[c.data as usize];
    let s = this_str(vm, c)?;
    let mut out = StrBuf::new();
    out.push_str("<");
    out.push_str(tag);
    if !attribute.is_empty() {
        let v = c.arg(vm, 0);
        let v = vm.to_string(v)?;
        out.push_str(" ");
        out.push_str(attribute);
        out.push_str("=\"");
        let view = vm.heap.view(v);
        let mut from = 0;
        for (i, u) in view.units().enumerate() {
            if u == u16::from(b'"') {
                out.push(view.slice(from, i));
                out.push_str("&quot;");
                from = i + 1;
            }
        }
        out.push(view.slice(from, view.len()));
        out.push_str("\"");
    }
    out.push_str(">");
    out.check(vm, vm.heap.str_len(s) + 16)?;
    out.push(vm.heap.view(s));
    out.push_str("</");
    out.push_str(tag);
    out.push_str(">");
    Ok(out.finish(vm))
}

// ---- Iterating ----

fn iterator(vm: &mut Vm, c: &Call) -> Res<Value> {
    let s = this_str(vm, c)?;
    Ok(new_string_iterator(vm, s.into()))
}
pub(crate) fn new_string_iterator(vm: &mut Vm, target: Value) -> Value {
    let data = IterData {
        kind: IterKind::String,
        target,
        at: 0,
        extra: [Value::UNDEFINED; 3],
    };
    let proto = vm.intr.string_iterator_proto;
    vm.new_with(proto, Kind::Iter(Box::new(data))).into()
}
fn iterator_next(vm: &mut Vm, c: &Call) -> Res<Value> {
    let state = c
        .this
        .as_object()
        .and_then(|o| match &vm.heap.head(o).kind {
            Kind::Iter(it) if it.kind == IterKind::String => Some((o, it.target, it.at as usize)),
            _ => None,
        });
    let Some((o, target, at)) = state else {
        return Err(vm.type_error("The receiver is not a String Iterator"));
    };
    let Some(s) = target.as_string() else {
        return Ok(vm.iter_result(Value::UNDEFINED, true));
    };
    let view = vm.heap.view(s);
    let size = if at < view.len() {
        view.code_point(at).1
    } else {
        0
    };
    if let Kind::Iter(it) = &mut vm.heap.obj_mut(o).kind {
        if size == 0 {
            it.target = Value::UNDEFINED;
        }
        it.at = (at + size) as u64;
    }
    if size == 0 {
        return Ok(vm.iter_result(Value::UNDEFINED, true));
    }
    let part = cut(vm, s, at, at + size);
    Ok(vm.iter_result(part, false))
}

/// The functions that a step of a script can do in place of a call.
pub(crate) fn step_for(run: crate::vm::NativeFn) -> Option<crate::fast::Own> {
    use crate::fast::Own;
    let all: [(crate::vm::NativeFn, Own); 3] = [
        (char_code_at, Own::CharCodeAt),
        (char_at, Own::CharAt),
        (from_char_code, Own::FromCharCode),
    ];
    let same = |f: crate::vm::NativeFn| std::ptr::fn_addr_eq(f, run);
    all.into_iter().find(|&(f, _)| same(f)).map(|(_, own)| own)
}

pub(crate) fn init(vm: &mut Vm) {
    let empty = vm.heap.name(Atom::EMPTY);
    let proto = vm.new_with(vm.intr.object_proto, Kind::StringObject(empty));
    vm.intr.string_proto = proto;
    let ctor = vm.def_class("String", 1, construct, proto);
    vm.def_fn(ctor, "fromCharCode", 1, from_char_code);
    vm.def_fn(ctor, "fromCodePoint", 1, from_code_point);
    vm.def_fn(ctor, "raw", 1, raw);

    vm.def_fn(proto, "at", 1, at);
    vm.def_fn(proto, "charAt", 1, char_at);
    vm.def_fn(proto, "charCodeAt", 1, char_code_at);
    vm.def_fn(proto, "codePointAt", 1, code_point_at);
    vm.def_fn(proto, "concat", 1, concat);
    vm.def_fn(proto, "endsWith", 1, ends_with);
    vm.def_fn(proto, "includes", 1, includes);
    vm.def_fn(proto, "indexOf", 1, index_of);
    vm.def_fn(proto, "isWellFormed", 0, is_well_formed);
    vm.def_fn(proto, "lastIndexOf", 1, last_index_of);
    vm.def_fn(proto, "localeCompare", 1, locale_compare);
    vm.def_fn(proto, "match", 1, match_);
    vm.def_fn(proto, "matchAll", 1, match_all);
    vm.def_fn(proto, "normalize", 0, normalize);
    vm.def_fn(proto, "padEnd", 1, pad_end);
    vm.def_fn(proto, "padStart", 1, pad_start);
    vm.def_fn(proto, "repeat", 1, repeat);
    vm.def_fn(proto, "replace", 2, replace);
    vm.def_fn(proto, "replaceAll", 2, replace_all);
    vm.def_fn(proto, "search", 1, search_);
    vm.def_fn(proto, "slice", 2, slice);
    vm.def_fn(proto, "split", 2, split);
    vm.def_fn(proto, "startsWith", 1, starts_with);
    vm.def_fn(proto, "substr", 2, substr);
    vm.def_fn(proto, "substring", 2, substring);
    vm.def_fn_data(proto, "toLocaleLowerCase", 0, to_locale_case, 0);
    vm.def_fn_data(proto, "toLocaleUpperCase", 0, to_locale_case, 1);
    vm.def_fn(proto, "toLowerCase", 0, to_lower);
    vm.def_fn(proto, "toString", 0, to_string);
    vm.def_fn(proto, "toUpperCase", 0, to_upper);
    vm.def_fn(proto, "toWellFormed", 0, to_well_formed);
    vm.def_fn(proto, "trim", 0, trim);
    let end = vm.def_fn(proto, "trimEnd", 0, trim_end);
    let start = vm.def_fn(proto, "trimStart", 0, trim_start);
    vm.def_value(proto, "trimLeft", start.into(), attr::HIDDEN);
    vm.def_value(proto, "trimRight", end.into(), attr::HIDDEN);
    vm.def_fn(proto, "valueOf", 0, to_string);
    for (i, &(name, _, attribute)) in HTML.iter().enumerate() {
        vm.def_fn_data(proto, name, u8::from(!attribute.is_empty()), html, i as u32);
    }
    vm.intr.string_values =
        vm.def_symbol_fn(proto, sym::ITERATOR, "[Symbol.iterator]", 0, iterator);

    let iter = vm.new_with(vm.intr.iterator_proto, Kind::PLAIN);
    vm.intr.string_iterator_proto = iter;
    vm.intr.string_iterator_next = vm.def_fn(iter, "next", 0, iterator_next);
    vm.def_tag(iter, "String Iterator");
}

#[cfg(test)]
mod tests {
    use super::*;

    fn latin(s: &str) -> View<'_> {
        View::Latin1(s.as_bytes())
    }

    #[test]
    fn searching_forwards_agrees_with_the_standard_library() {
        for (hay, needle) in [
            ("hello world", "o w"),
            ("aaaaaaaaab", "aab"),
            ("abc", ""),
            ("", "a"),
            ("xyzxyzxyzxya", "xya"),
        ] {
            assert_eq!(
                find(latin(hay), latin(needle), 0),
                hay.find(needle),
                "{hay} {needle}"
            );
            let wide: Vec<u16> = hay.encode_utf16().collect();
            assert_eq!(
                find(View::Wide(&wide), latin(needle), 0),
                hay.find(needle),
                "{hay} {needle}"
            );
        }
    }

    #[test]
    fn a_text_built_to_be_slow_is_searched_in_a_short_time() {
        let hay = vec![b'a'; 400_000];
        let mut needle = vec![b'a'; 200_000];
        needle.push(b'b');
        assert_eq!(find(View::Latin1(&hay), View::Latin1(&needle), 0), None);
        needle.insert(0, b'b');
        needle.pop();
        assert_eq!(search_back(&hay, &needle, hay.len() - needle.len()), None);
        let mut hay = hay;
        hay[1000] = b'b';
        assert_eq!(
            find(View::Latin1(&hay), View::Latin1(&needle), 0),
            Some(1000)
        );
        assert_eq!(
            search_back(&hay, &needle, hay.len() - needle.len()),
            Some(1000)
        );
    }

    #[test]
    fn searching_backwards_agrees_with_the_standard_library() {
        let long = "ab".repeat(2000) + &"a".repeat(3000);
        for (hay, needle) in [
            ("hello world", "o"),
            ("abcabc", "abc"),
            ("abab", "bb"),
            (long.as_str(), "abab"),
            (long.as_str(), "aaaaab"),
        ] {
            let max = hay.len() - needle.len();
            assert_eq!(
                search_back(hay.as_bytes(), needle.as_bytes(), max),
                hay.rfind(needle),
                "{needle}"
            );
        }
        // The careful search takes over in the middle of this one.
        let hay = "x".to_string() + &"a".repeat(5000);
        let needle = "x".to_string() + &"a".repeat(300);
        assert_eq!(
            search_back(hay.as_bytes(), needle.as_bytes(), 4700),
            Some(0)
        );
        let hay = "a".repeat(5000);
        let needle = "a".repeat(300) + "b";
        assert_eq!(search_back(hay.as_bytes(), needle.as_bytes(), 4699), None);
    }

    fn render(template: &str, groups: usize, named: bool) -> String {
        pieces(latin(template), groups, named)
            .iter()
            .map(|p| match *p {
                Piece::Text(a, b) => template[a..b].to_string(),
                Piece::Match => "[M]".into(),
                Piece::Before => "[B]".into(),
                Piece::After => "[A]".into(),
                Piece::Group(n) => format!("[{n}]"),
                Piece::Named(a, b) => format!("[{}]", &template[a..b]),
            })
            .collect()
    }

    #[test]
    fn replacement_texts_are_read_as_the_language_says() {
        assert_eq!(render("a$$b$&c$`d$'", 0, false), "a$b[M]c[B]d[A]");
        assert_eq!(render("$1$2$10$01$00$0", 2, false), "[1][2][1]0[1]$00$0");
        assert_eq!(render("$10$11$12", 11, false), "[10][11][1]2");
        assert_eq!(render("$3$", 2, false), "$3$");
        assert_eq!(render("$<a>$<b", 1, true), "[a]$<b");
        assert_eq!(render("$<a>", 1, false), "$<a>");
        assert_eq!(render("$x$$$1", 1, false), "$x$[1]");
    }

    #[test]
    fn sorting_puts_letters_before_accents_before_case() {
        let mut words = vec![
            "Zebra", "zebra", "Über", "uber", "apple", "Apple", "10", "_x", "éclair", "eclair",
            "eclat", "naïve", "Naive",
        ];
        let units = |s: &str| s.encode_utf16().collect::<Vec<_>>();
        words.sort_by(|a, b| {
            let (a, b) = (units(a), units(b));
            collate(View::Wide(&a), View::Wide(&b))
        });
        assert_eq!(
            words,
            [
                "_x", "10", "apple", "Apple", "eclair", "éclair", "eclat", "Naive", "naïve",
                "uber", "Über", "zebra", "Zebra"
            ]
        );
        let (a, b) = (units("o\u{308}"), units("ö"));
        assert_eq!(
            collate(View::Wide(&a), View::Latin1(&[0xF6])),
            Ordering::Equal
        );
        assert_eq!(collate(View::Wide(&a), View::Wide(&b)), Ordering::Equal);
        assert_eq!(collate(latin("a"), latin("B")), Ordering::Less);
        assert_eq!(collate(latin("a"), latin("A")), Ordering::Less);
        assert_eq!(collate(latin("ab"), latin("Aa")), Ordering::Greater);
    }

    #[test]
    fn a_word_final_sigma_is_told_from_the_others() {
        let mut units: Vec<u16> = "\u{391}\u{3A3} \u{391}\u{3A3}\u{391} \u{3A3}"
            .encode_utf16()
            .collect();
        units.push(0xD800);
        // One of the letters that only the newest Unicode has in both cases.
        units.push(0xA7CE);
        let StrBuf::Wide(small) = lower_with_sigma(&units) else {
            panic!("a sigma does not fit in a byte");
        };
        assert_eq!(
            small,
            [0x3B1, 0x3C2, 32, 0x3B1, 0x3C3, 0x3B1, 32, 0x3C3, 0xD800, 0xA7CF]
        );
    }
}
