//! The functions and constants found on the global object itself.

use crate::atom::{Atom, View};
use crate::shape::attr;
use crate::value::{Res, Throw, Value};
use crate::vm::{Call, Vm, MAX_STRING};

pub(crate) fn init(vm: &mut Vm) {
    super::function::link_generators(vm);
    let g = vm.global;
    vm.put_new(g, Atom::GLOBAL_THIS, g.into(), attr::HIDDEN);
    vm.def_value(g, "NaN", Value::NAN, 0);
    vm.def_value(g, "Infinity", Value::double(f64::INFINITY), 0);
    vm.put_new(g, Atom::UNDEFINED, Value::UNDEFINED, 0);
    let eval = vm.def_fn(g, "eval", 1, eval);
    vm.intr.eval = eval;
    vm.def_fn(g, "isFinite", 1, is_finite);
    vm.def_fn(g, "isNaN", 1, is_nan);
    share(vm, "parseFloat");
    share(vm, "parseInt");
    vm.def_fn(g, "decodeURI", 1, decode_uri);
    vm.def_fn(g, "decodeURIComponent", 1, decode_uri_component);
    vm.def_fn(g, "encodeURI", 1, encode_uri);
    vm.def_fn(g, "encodeURIComponent", 1, encode_uri_component);
    vm.def_fn(g, "escape", 1, escape);
    vm.def_fn(g, "unescape", 1, unescape);
}

/// `parseInt` and `Number.parseInt` are one function object, which the
/// module for `Number` has made.
fn share(vm: &mut Vm, name: &str) {
    let g = vm.global;
    let key = vm.intern(name);
    let number = vm.intern("Number");
    let number = vm.own_data(g, number).and_then(Value::as_object);
    if let Some(f) = number.and_then(|n| vm.own_data(n, key)) {
        if vm.own_data(g, key).is_none() {
            vm.put_new(g, key, f, attr::HIDDEN);
        }
    }
}

fn eval(vm: &mut Vm, c: &Call) -> Res<Value> {
    let v = c.arg(vm, 0);
    vm.indirect_eval(v)
}

fn is_finite(vm: &mut Vm, c: &Call) -> Res<Value> {
    let v = c.arg(vm, 0);
    Ok(vm.to_number(v)?.is_finite().into())
}

fn is_nan(vm: &mut Vm, c: &Call) -> Res<Value> {
    let v = c.arg(vm, 0);
    Ok(vm.to_number(v)?.is_nan().into())
}

/// Which characters pass through `encodeURI` and `encodeURIComponent`, and
/// which escapes `decodeURI` leaves alone.
fn is_mark(b: u8) -> bool {
    matches!(
        b,
        b'-' | b'_' | b'.' | b'!' | b'~' | b'*' | b'\'' | b'(' | b')'
    )
}
fn is_reserved(b: u8) -> bool {
    matches!(
        b,
        b';' | b'/' | b'?' | b':' | b'@' | b'&' | b'=' | b'+' | b'$' | b',' | b'#'
    )
}

const HEX: &[u8; 16] = b"0123456789ABCDEF";

fn push_escape(out: &mut Vec<u8>, b: u8) {
    out.extend_from_slice(&[b'%', HEX[usize::from(b >> 4)], HEX[usize::from(b & 15)]]);
}

fn uri_error(vm: &mut Vm) -> Throw {
    let p = vm.intr.uri_error_proto;
    Throw(vm.new_error(p, "URI malformed").into())
}

/// How long the encoded text is; `None` when half of a pair stands alone.
fn encoded_len(s: View<'_>, keep: impl Fn(u8) -> bool) -> Option<usize> {
    if let View::Latin1(s) = s {
        return Some(
            s.iter()
                .map(|&b| {
                    if keep(b) {
                        1
                    } else if b < 0x80 {
                        3
                    } else {
                        6
                    }
                })
                .sum(),
        );
    }
    let mut n = 0;
    let mut i = 0;
    while i < s.len() {
        let (c, units) = s.code_point(i);
        n += match c {
            0..=0x7F if keep(c as u8) => 1,
            0..=0x7F => 3,
            0x80..=0x7FF => 6,
            0xD800..=0xDFFF => return None,
            0x800..=0xFFFF => 9,
            _ => 12,
        };
        i += units;
    }
    Some(n)
}

// Keep long native scans interruptible even when encoding needs no new string.
const URI_CHUNK: usize = 32 * 1024;

fn encode(vm: &mut Vm, c: &Call, keep: impl Fn(u8) -> bool + Copy) -> Res<Value> {
    let v = c.arg(vm, 0);
    let s = vm.to_string(v)?;
    let units = vm.heap.str_len(s);
    vm.heap.work(units);
    let view = vm.heap.view(s);
    let mut from = 0;
    let mut len = 0usize;
    while from < units {
        let mut to = (from + URI_CHUNK).min(units);
        if to < units && (0xd800..=0xdbff).contains(&view.at(to - 1)) {
            // Leave a leading surrogate with the following code unit.
            to -= 1;
        }
        let Some(bytes) = encoded_len(view.slice(from, to), keep) else {
            return Err(uri_error(vm));
        };
        len = len.saturating_add(bytes);
        from = to;
        if from < units && vm.watch.is_over() {
            return Err(vm.end(crate::watch::Ended::Time));
        }
    }
    // Nothing gets shorter, so the same length means the same text.
    if len == vm.heap.str_len(s) {
        return Ok(s.into());
    }
    if len > MAX_STRING {
        return Err(vm.range_error("Invalid string length"));
    }
    vm.reserve(len)?;
    let view = vm.heap.view(s);
    let mut out = Vec::with_capacity(len);
    let mut i = 0;
    while i < view.len() {
        let end = (i + URI_CHUNK).min(view.len());
        while i < end {
            let (c, units) = view.code_point(i);
            if c < 0x80 {
                if keep(c as u8) {
                    out.push(c as u8);
                } else {
                    push_escape(&mut out, c as u8);
                }
            } else {
                let mut buf = [0; 4];
                let c = char::from_u32(c).unwrap_or(char::REPLACEMENT_CHARACTER);
                for &b in c.encode_utf8(&mut buf).as_bytes() {
                    push_escape(&mut out, b);
                }
            }
            i += units;
        }
        if i < view.len() && vm.watch.is_over() {
            return Err(vm.end(crate::watch::Ended::Time));
        }
    }
    Ok(vm.new_latin1(out))
}

fn encode_uri(vm: &mut Vm, c: &Call) -> Res<Value> {
    encode(vm, c, |b| {
        b.is_ascii_alphanumeric() || is_mark(b) || is_reserved(b)
    })
}

fn encode_uri_component(vm: &mut Vm, c: &Call) -> Res<Value> {
    encode(vm, c, |b| b.is_ascii_alphanumeric() || is_mark(b))
}

/// The value of `n` hexadecimal digits at `at`.
fn hex(s: View<'_>, at: usize, n: usize) -> Option<u32> {
    if at + n > s.len() {
        return None;
    }
    let mut v = 0;
    for i in at..at + n {
        let digit = u8::try_from(s.at(i))
            .ok()
            .and_then(|b| char::from(b).to_digit(16))?;
        v = v << 4 | digit;
    }
    Some(v)
}

/// The byte written as `%XX` at `at`.
fn escaped_byte(s: View<'_>, at: usize) -> Option<u8> {
    if at >= s.len() || s.at(at) != u16::from(b'%') {
        return None;
    }
    hex(s, at + 1, 2).map(|b| b as u8)
}

fn decoded(s: View<'_>, leave: fn(u8) -> bool) -> Option<Vec<u16>> {
    let mut out = Vec::with_capacity(s.len());
    let mut i = 0;
    while i < s.len() {
        let u = s.at(i);
        if u != u16::from(b'%') {
            out.push(u);
            i += 1;
            continue;
        }
        let first = escaped_byte(s, i)?;
        if first < 0x80 {
            if leave(first) {
                out.extend([u, s.at(i + 1), s.at(i + 2)]);
            } else {
                out.push(u16::from(first));
            }
            i += 3;
            continue;
        }
        let n = first.leading_ones() as usize;
        if n == 1 || n > 4 {
            return None;
        }
        let mut bytes = [first, 0, 0, 0];
        for (k, b) in bytes.iter_mut().enumerate().take(n).skip(1) {
            *b = escaped_byte(s, i + 3 * k)?;
        }
        let c = std::str::from_utf8(&bytes[..n]).ok()?.chars().next()?;
        out.extend_from_slice(c.encode_utf16(&mut [0; 2]));
        i += 3 * n;
    }
    Some(out)
}

fn has_percent(s: View<'_>) -> bool {
    match s {
        View::Latin1(s) => s.contains(&b'%'),
        View::Wide(s) => s.contains(&u16::from(b'%')),
    }
}

fn decode(vm: &mut Vm, c: &Call, leave: fn(u8) -> bool) -> Res<Value> {
    let v = c.arg(vm, 0);
    let s = vm.to_string(v)?;
    vm.heap.work(vm.heap.str_len(s));
    if !has_percent(vm.heap.view(s)) {
        return Ok(s.into());
    }
    vm.reserve(vm.heap.str_len(s) * 2)?;
    match decoded(vm.heap.view(s), leave) {
        Some(out) => Ok(vm.new_units(out)),
        None => Err(uri_error(vm)),
    }
}

fn decode_uri(vm: &mut Vm, c: &Call) -> Res<Value> {
    decode(vm, c, is_reserved)
}

fn decode_uri_component(vm: &mut Vm, c: &Call) -> Res<Value> {
    decode(vm, c, |_| false)
}

fn escape(vm: &mut Vm, c: &Call) -> Res<Value> {
    let keep = |u: u16| {
        u8::try_from(u).is_ok_and(|b| {
            b.is_ascii_alphanumeric() || matches!(b, b'@' | b'*' | b'_' | b'+' | b'-' | b'.' | b'/')
        })
    };
    let v = c.arg(vm, 0);
    let s = vm.to_string(v)?;
    let len: usize = vm
        .heap
        .view(s)
        .units()
        .map(|u| {
            if keep(u) {
                1
            } else if u < 256 {
                3
            } else {
                6
            }
        })
        .sum();
    if len == vm.heap.str_len(s) {
        return Ok(s.into());
    }
    if len > MAX_STRING {
        return Err(vm.range_error("Invalid string length"));
    }
    vm.reserve(len)?;
    let mut out = Vec::with_capacity(len);
    for u in vm.heap.view(s).units() {
        if keep(u) {
            out.push(u as u8);
        } else if u < 256 {
            push_escape(&mut out, u as u8);
        } else {
            out.extend_from_slice(b"%u");
            for shift in [12, 8, 4, 0] {
                out.push(HEX[usize::from(u >> shift & 15)]);
            }
        }
    }
    Ok(vm.new_latin1(out))
}

fn unescape(vm: &mut Vm, c: &Call) -> Res<Value> {
    let v = c.arg(vm, 0);
    let s = vm.to_string(v)?;
    if !has_percent(vm.heap.view(s)) {
        return Ok(s.into());
    }
    vm.reserve(vm.heap.str_len(s) * 2)?;
    let view = vm.heap.view(s);
    let mut out = Vec::with_capacity(view.len());
    let mut i = 0;
    while i < view.len() {
        let u = view.at(i);
        if u == u16::from(b'%') {
            if i + 1 < view.len() && view.at(i + 1) == u16::from(b'u') {
                if let Some(n) = hex(view, i + 2, 4) {
                    out.push(n as u16);
                    i += 6;
                    continue;
                }
            } else if let Some(n) = hex(view, i + 1, 2) {
                out.push(n as u16);
                i += 3;
                continue;
            }
        }
        out.push(u);
        i += 1;
    }
    Ok(vm.new_units(out))
}
