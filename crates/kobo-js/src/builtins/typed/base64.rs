//! Base64 and hex on `Uint8Array`.
//!
//! The decoder follows the language's algorithm to the letter where a string
//! is odd in any way, and takes whole groups of four characters at a time
//! where it is not.

use crate::atom::{Atom, View};
use crate::data::{ElemKind, TypedData};
use crate::shape::attr;
use crate::value::{Obj, Res, Str, Value};
use crate::vm::{Call, Vm, MAX_STRING};

pub(super) fn init(vm: &mut Vm) {
    let ctor = vm.typed_ctors[ElemKind::U8 as usize];
    let proto = vm.typed_protos[ElemKind::U8 as usize];
    vm.def_fn(ctor, "fromBase64", 1, from_base64);
    vm.def_fn(ctor, "fromHex", 1, from_hex);
    vm.def_fn(proto, "toBase64", 0, to_base64);
    vm.def_fn(proto, "toHex", 0, to_hex);
    vm.def_fn(proto, "setFromBase64", 1, set_from_base64);
    vm.def_fn(proto, "setFromHex", 1, set_from_hex);
}

const STANDARD: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
const URL_SAFE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";
/// Not a digit.
const BAD: u8 = 0xFF;

const fn table(alphabet: &[u8; 64]) -> [u8; 256] {
    let mut t = [BAD; 256];
    let mut i = 0;
    while i < 64 {
        t[alphabet[i] as usize] = i as u8;
        i += 1;
    }
    t
}
static FROM_STANDARD: [u8; 256] = table(STANDARD);
static FROM_URL_SAFE: [u8; 256] = table(URL_SAFE);

#[derive(Clone, Copy, PartialEq)]
enum LastChunk {
    Loose,
    Strict,
    StopBeforePartial,
}
/// How far decoding got, and whether it ended at something illegal.
struct Decoded {
    read: usize,
    bytes: Vec<u8>,
    failed: bool,
}

/// `FromBase64`. At most `max` bytes come out.
fn decode(s: View<'_>, digits: &[u8; 256], last: LastChunk, max: usize) -> Decoded {
    match s {
        View::Latin1(s) => decode_units(s, |b| b, digits, last, max),
        // Everything above Latin-1 is as illegal as a question mark.
        View::Wide(s) => decode_units(s, |u| u8::try_from(u).unwrap_or(b'?'), digits, last, max),
    }
}
fn decode_units<T: Copy>(
    s: &[T],
    byte: impl Fn(T) -> u8,
    digits: &[u8; 256],
    last: LastChunk,
    max: usize,
) -> Decoded {
    let mut out = Decoded {
        read: 0,
        bytes: Vec::new(),
        failed: false,
    };
    if max == 0 {
        return out;
    }
    out.bytes.reserve((s.len() / 4 * 3 + 3).min(max));
    let digit = |c: T| digits[usize::from(byte(c))];
    let skip = |mut i: usize| {
        while i < s.len() && matches!(byte(s[i]), b'\t' | b'\n' | 0x0C | b'\r' | b' ') {
            i += 1;
        }
        i
    };
    // The digits read of the group in progress.
    let mut group = 0_u32;
    let mut count = 0;
    let mut i = 0;
    loop {
        if count == 0 {
            while let Some(&[a, b, c, d]) = s.get(i..).and_then(|rest| rest.first_chunk::<4>()) {
                let (a, b, c, d) = (digit(a), digit(b), digit(c), digit(d));
                if a | b | c | d >= 64 || max - out.bytes.len() < 3 {
                    break;
                }
                let n = (u32::from(a) << 18)
                    | (u32::from(b) << 12)
                    | (u32::from(c) << 6)
                    | u32::from(d);
                out.bytes.extend_from_slice(&n.to_be_bytes()[1..]);
                i += 4;
                out.read = i;
                if out.bytes.len() == max {
                    return out;
                }
            }
        }
        i = skip(i);
        if i == s.len() {
            if count > 0 {
                match last {
                    LastChunk::StopBeforePartial => return out,
                    LastChunk::Loose if count > 1 => finish(&mut out.bytes, group, count),
                    _ => {
                        out.failed = true;
                        return out;
                    }
                }
            }
            out.read = s.len();
            return out;
        }
        let c = s[i];
        i += 1;
        if byte(c) == b'=' {
            out.failed = true;
            if count < 2 {
                return out;
            }
            i = skip(i);
            if count == 2 {
                if i == s.len() {
                    out.failed = last != LastChunk::StopBeforePartial;
                    return out;
                }
                if byte(s[i]) == b'=' {
                    i = skip(i + 1);
                }
            }
            // Bits that belong to no byte must be zero, if anybody cares.
            let extra = if count == 2 { group & 0xF } else { group & 3 };
            if i < s.len() || (last == LastChunk::Strict && extra != 0) {
                return out;
            }
            finish(&mut out.bytes, group, count);
            out.read = s.len();
            out.failed = false;
            return out;
        }
        let n = digit(c);
        if n == BAD {
            out.failed = true;
            return out;
        }
        let room = max - out.bytes.len();
        if (room == 1 && count == 2) || (room == 2 && count == 3) {
            return out;
        }
        group = (group << 6) | u32::from(n);
        count += 1;
        if count == 4 {
            out.bytes.extend_from_slice(&group.to_be_bytes()[1..]);
            (group, count) = (0, 0);
            out.read = i;
            if out.bytes.len() == max {
                return out;
            }
        }
    }
}
/// The one or two bytes of a last group of two or three digits.
fn finish(out: &mut Vec<u8>, group: u32, count: u32) {
    if count == 2 {
        out.push((group >> 4) as u8);
    } else {
        out.extend_from_slice(&[(group >> 10) as u8, (group >> 2) as u8]);
    }
}

fn encode(bytes: &[u8], digits: &[u8; 64], pad: bool) -> Vec<u8> {
    let mut out = Vec::with_capacity(bytes.len().div_ceil(3) * 4);
    let mut groups = bytes.chunks_exact(3);
    for g in &mut groups {
        let n = (u32::from(g[0]) << 16) | (u32::from(g[1]) << 8) | u32::from(g[2]);
        out.extend_from_slice(&[18, 12, 6, 0].map(|by| digits[((n >> by) & 63) as usize]));
    }
    let rest = groups.remainder();
    if !rest.is_empty() {
        let n = (u32::from(rest[0]) << 16) | (u32::from(rest.get(1).copied().unwrap_or(0)) << 8);
        for by in [18, 12, 6].into_iter().take(rest.len() + 1) {
            out.push(digits[((n >> by) & 63) as usize]);
        }
        if pad {
            out.extend_from_slice(&b"=="[..3 - rest.len()]);
        }
    }
    out
}

/// `FromHex`. An odd length is refused before anything is read.
fn decode_hex(s: View<'_>, max: usize) -> Decoded {
    let mut out = Decoded {
        read: 0,
        bytes: Vec::new(),
        failed: s.len() % 2 != 0,
    };
    if out.failed {
        return out;
    }
    let n = (s.len() / 2).min(max);
    out.bytes.reserve(n);
    let digit = |i: usize| {
        u8::try_from(s.at(i))
            .ok()
            .and_then(|b| char::from(b).to_digit(16))
    };
    for i in 0..n {
        let (Some(high), Some(low)) = (digit(i * 2), digit(i * 2 + 1)) else {
            out.failed = true;
            return out;
        };
        out.bytes.push(((high << 4) | low) as u8);
        out.read = i * 2 + 2;
    }
    out
}

// ---- The methods ----

/// The receiver, which has to be a `Uint8Array`, in any state.
fn this_bytes(vm: &mut Vm, v: Value, write: bool) -> Res<TypedData> {
    match v.as_object().and_then(|o| vm.typed_data(o)) {
        Some(t) if t.kind == ElemKind::U8 => {
            if write && vm.buf(t.buffer).immutable {
                return Err(vm.type_error("The Uint8Array is immutable"));
            }
            Ok(t)
        }
        _ => Err(vm.type_error("this is not a Uint8Array")),
    }
}
fn live_len(vm: &mut Vm, t: &TypedData) -> Res<usize> {
    match vm.view_len(t) {
        Some(n) => Ok(n),
        None => Err(vm.type_error("The Uint8Array is detached or out of bounds")),
    }
}
fn text(vm: &mut Vm, c: &Call) -> Res<Str> {
    match c.arg(vm, 0).as_string() {
        Some(s) => Ok(s),
        None => Err(vm.type_error("The input is not a string")),
    }
}
fn options(vm: &mut Vm, v: Value) -> Res<Option<Obj>> {
    if v.is_undefined() {
        return Ok(None);
    }
    match v.as_object() {
        Some(o) => Ok(Some(o)),
        None => Err(vm.type_error("The options are not an object")),
    }
}
/// An option that is one of a few words: its place among them. The first is
/// the default. The value is never converted.
fn choice(vm: &mut Vm, o: Option<Obj>, name: &str, words: &[&str]) -> Res<usize> {
    let Some(o) = o else { return Ok(0) };
    let key = vm.intern(name);
    let v = vm.get(o, key)?;
    if v.is_undefined() {
        return Ok(0);
    }
    if let Some(s) = v.as_string() {
        let s = vm.heap.view(s);
        if let Some(i) = words.iter().position(|w| s.is_str(w)) {
            return Ok(i);
        }
    }
    Err(vm.type_error(&format!(
        "The option {name} must be one of: {}",
        words.join(", ")
    )))
}
fn alphabet(vm: &mut Vm, o: Option<Obj>) -> Res<bool> {
    Ok(choice(vm, o, "alphabet", &["base64", "base64url"])? == 1)
}
/// The options both decoding methods take.
fn decoding(vm: &mut Vm, v: Value) -> Res<(&'static [u8; 256], LastChunk)> {
    let o = options(vm, v)?;
    let digits = if alphabet(vm, o)? {
        &FROM_URL_SAFE
    } else {
        &FROM_STANDARD
    };
    let last = match choice(
        vm,
        o,
        "lastChunkHandling",
        &["loose", "strict", "stop-before-partial"],
    )? {
        0 => LastChunk::Loose,
        1 => LastChunk::Strict,
        _ => LastChunk::StopBeforePartial,
    };
    Ok((digits, last))
}

fn from_base64(vm: &mut Vm, c: &Call) -> Res<Value> {
    let s = text(vm, c)?;
    let (digits, last) = decoding(vm, c.arg(vm, 1))?;
    vm.reserve(vm.heap.str_len(s))?;
    let d = decode(vm.heap.view(s), digits, last, usize::MAX);
    if d.failed {
        return Err(vm.syntax_error("The string is not valid base64"));
    }
    Ok(vm.new_bytes(d.bytes).into())
}
fn from_hex(vm: &mut Vm, c: &Call) -> Res<Value> {
    let s = text(vm, c)?;
    vm.reserve(vm.heap.str_len(s) / 2)?;
    let d = decode_hex(vm.heap.view(s), usize::MAX);
    if d.failed {
        return Err(vm.syntax_error("The string is not valid hex"));
    }
    Ok(vm.new_bytes(d.bytes).into())
}
/// Writes what was decoded, even in front of an error, and reports.
fn store(vm: &mut Vm, t: &TypedData, d: Decoded, complaint: &str) -> Res<Value> {
    vm.view_bytes_mut(t)[..d.bytes.len()].copy_from_slice(&d.bytes);
    if d.failed {
        return Err(vm.syntax_error(complaint));
    }
    let o = vm.new_object();
    for (name, n) in [("read", d.read), ("written", d.bytes.len())] {
        let key = vm.intern(name);
        vm.put_new(o, key, Value::from_usize(n), attr::ALL);
    }
    Ok(o.into())
}
fn set_from_base64(vm: &mut Vm, c: &Call) -> Res<Value> {
    let t = this_bytes(vm, c.this, true)?;
    let s = text(vm, c)?;
    let (digits, last) = decoding(vm, c.arg(vm, 1))?;
    let max = live_len(vm, &t)?;
    vm.reserve(vm.heap.str_len(s).min(max))?;
    let d = decode(vm.heap.view(s), digits, last, max);
    store(vm, &t, d, "The string is not valid base64")
}
fn set_from_hex(vm: &mut Vm, c: &Call) -> Res<Value> {
    let t = this_bytes(vm, c.this, true)?;
    let s = text(vm, c)?;
    let max = live_len(vm, &t)?;
    vm.reserve((vm.heap.str_len(s) / 2).min(max))?;
    let d = decode_hex(vm.heap.view(s), max);
    store(vm, &t, d, "The string is not valid hex")
}
/// The most bytes that give a string of an allowed length, checked before
/// the memory is taken.
fn fits(vm: &mut Vm, len: usize) -> Res<()> {
    if len > MAX_STRING {
        return Err(vm.range_error("Invalid string length"));
    }
    vm.reserve(len)
}
fn to_base64(vm: &mut Vm, c: &Call) -> Res<Value> {
    let t = this_bytes(vm, c.this, false)?;
    let o = options(vm, c.arg(vm, 0))?;
    let digits = if alphabet(vm, o)? { URL_SAFE } else { STANDARD };
    let bare = match o {
        Some(o) => {
            let key: Atom = vm.intern("omitPadding");
            let v = vm.get(o, key)?;
            vm.truthy(v)
        }
        None => false,
    };
    let len = live_len(vm, &t)?;
    fits(vm, len.div_ceil(3).saturating_mul(4))?;
    let out = encode(vm.view_bytes(&t), digits, !bare);
    Ok(vm.new_latin1(out))
}
fn to_hex(vm: &mut Vm, c: &Call) -> Res<Value> {
    let t = this_bytes(vm, c.this, false)?;
    let len = live_len(vm, &t)?;
    fits(vm, len.saturating_mul(2))?;
    let digits = b"0123456789abcdef";
    let mut out = Vec::with_capacity(len * 2);
    for &b in vm.view_bytes(&t) {
        out.extend_from_slice(&[digits[usize::from(b >> 4)], digits[usize::from(b & 15)]]);
    }
    Ok(vm.new_latin1(out))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(s: &str, last: LastChunk, max: usize) -> (Vec<u8>, usize, bool) {
        let d = decode(View::Latin1(s.as_bytes()), &FROM_STANDARD, last, max);
        (d.bytes, d.read, d.failed)
    }
    const ALL: usize = usize::MAX;

    #[test]
    fn what_is_encoded_decodes_to_itself_at_every_length() {
        let bytes: Vec<u8> = (0..100_u8)
            .map(|i| i.wrapping_mul(37).wrapping_add(200))
            .collect();
        for n in 0..bytes.len() {
            for pad in [true, false] {
                let text = encode(&bytes[..n], STANDARD, pad);
                let d = decode(View::Latin1(&text), &FROM_STANDARD, LastChunk::Loose, ALL);
                assert!(!d.failed);
                assert_eq!((d.bytes.as_slice(), d.read), (&bytes[..n], text.len()));
            }
        }
    }

    #[test]
    fn the_last_group_is_handled_as_asked() {
        use LastChunk::*;
        assert_eq!(run("ZXhhZg==", Strict, ALL), (b"exaf".to_vec(), 8, false));
        assert_eq!(run("ZXhhZg", Loose, ALL), (b"exaf".to_vec(), 6, false));
        assert_eq!(
            run("ZXhhZg", StopBeforePartial, ALL),
            (b"exa".to_vec(), 4, false)
        );
        assert_eq!(
            run("ZXhhZg=", StopBeforePartial, ALL),
            (b"exa".to_vec(), 4, false)
        );
        assert!(run("ZXhhZg", Strict, ALL).2);
        assert!(run("ZXhhZh==", Strict, ALL).2);
        assert!(!run("ZXhhZh==", Loose, ALL).2);
        for last in [Loose, Strict, StopBeforePartial] {
            for bad in [
                "=",
                "==",
                "A=",
                "A===",
                "AA====",
                "AAA==",
                "AAAA=",
                "ZXhhZg===",
                "Zm.9v",
                "Zg==&",
            ] {
                assert!(run(bad, last, ALL).2, "{bad}");
            }
        }
        assert_eq!(run("A", StopBeforePartial, ALL), (vec![], 0, false));
        assert!(run("A", Loose, ALL).2);
    }

    #[test]
    fn a_full_target_ends_the_reading() {
        use LastChunk::*;
        assert_eq!(run("Zm9vYmFy", Loose, 5), (b"foo".to_vec(), 4, false));
        assert_eq!(run("Zm9vYmE=", Loose, 4), (b"foo".to_vec(), 4, false));
        assert_eq!(run("Zm9vYmE=", Loose, 5), (b"fooba".to_vec(), 8, false));
        assert_eq!(run("Zm9vYmE", Loose, 5), (b"fooba".to_vec(), 7, false));
        assert_eq!(run("aaaa#", Strict, 3).1, 4);
        assert_eq!(run("#", Strict, 0), (vec![], 0, false));
        assert_eq!(run("MjYyZm.9v", Loose, 5), (b"262".to_vec(), 4, true));
        assert_eq!(
            run(" Z m\t9 v\nYg = = ", Loose, ALL),
            (b"foob".to_vec(), 16, false)
        );
    }

    #[test]
    fn hex_reads_pairs_and_stops_at_the_first_bad_one() {
        let d = decode_hex(View::Latin1(b"666F6f"), ALL);
        assert_eq!(
            (d.bytes.as_slice(), d.read, d.failed),
            (&b"foo"[..], 6, false)
        );
        let d = decode_hex(View::Latin1(b"66z0"), ALL);
        assert_eq!((d.bytes.as_slice(), d.failed), (&b"f"[..], true));
        assert!(decode_hex(View::Latin1(b"666"), ALL).failed);
        let d = decode_hex(View::Latin1(b"66zz"), 1);
        assert_eq!((d.read, d.failed), (2, false));
    }
}
