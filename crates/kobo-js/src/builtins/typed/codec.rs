//! Numbers to bytes and back. Nothing here knows about the engine's state:
//! these functions take slices, so each loop has one `match` outside it and
//! nothing but arithmetic inside.

use crate::data::ElemKind;
use crate::number;
use crate::value::Value;

/// The element size as a power of two.
#[inline(always)]
pub(super) const fn shift(kind: ElemKind) -> u32 {
    match kind {
        ElemKind::I8 | ElemKind::U8 | ElemKind::U8Clamped => 0,
        ElemKind::I16 | ElemKind::U16 | ElemKind::F16 => 1,
        ElemKind::I32 | ElemKind::U32 | ElemKind::F32 => 2,
        ElemKind::F64 | ElemKind::I64 | ElemKind::U64 => 3,
    }
}

/// The first `N` bytes. Callers have checked that they are there; zeros stand
/// in otherwise, so that a mistake gives a wrong number and not a panic.
#[inline(always)]
pub(super) fn take<const N: usize>(d: &[u8]) -> [u8; N] {
    match d.first_chunk::<N>() {
        Some(c) => *c,
        None => [0; N],
    }
}
#[inline(always)]
fn put<const N: usize>(d: &mut [u8], bytes: [u8; N]) {
    if let Some(c) = d.first_chunk_mut::<N>() {
        *c = bytes;
    }
}

/// `ToUint8Clamp`: halves go to the even neighbour.
#[inline]
pub(super) fn clamp(x: f64) -> u8 {
    // The cast already stops at both ends and turns NaN into zero.
    let floor = x as u8;
    let rest = x - f64::from(floor);
    if floor < 255 && (rest > 0.5 || (rest == 0.5 && floor & 1 == 1)) {
        floor + 1
    } else {
        floor
    }
}

/// The element at the start of `d`. Never called for the BigInt kinds.
#[inline(always)]
pub(super) fn read_value(kind: ElemKind, d: &[u8]) -> Value {
    match kind {
        ElemKind::U8 | ElemKind::U8Clamped => {
            Value::int(i32::from(d.first().copied().unwrap_or(0)))
        }
        ElemKind::I8 => Value::int(i32::from(d.first().copied().unwrap_or(0) as i8)),
        ElemKind::I16 => Value::int(i32::from(i16::from_le_bytes(take(d)))),
        ElemKind::U16 => Value::int(i32::from(u16::from_le_bytes(take(d)))),
        ElemKind::I32 => Value::int(i32::from_le_bytes(take(d))),
        ElemKind::U32 => Value::from_u32(u32::from_le_bytes(take(d))),
        ElemKind::F16 => Value::double(number::f16_bits_to_f64(u16::from_le_bytes(take(d)))),
        ElemKind::F32 => Value::double(f64::from(f32::from_le_bytes(take(d)))),
        ElemKind::F64 => Value::double(f64::from_le_bytes(take(d))),
        ElemKind::I64 | ElemKind::U64 => Value::UNDEFINED,
    }
}

/// Writes a small integer, which needs no trip through a double for most
/// kinds. Does nothing for the BigInt kinds.
#[inline(always)]
pub(super) fn write_int(kind: ElemKind, d: &mut [u8], n: i32) {
    match kind {
        ElemKind::I8 | ElemKind::U8 => put(d, [n as u8]),
        ElemKind::U8Clamped => put(d, [n.clamp(0, 255) as u8]),
        ElemKind::I16 | ElemKind::U16 => put(d, (n as u16).to_le_bytes()),
        ElemKind::I32 | ElemKind::U32 => put(d, n.to_le_bytes()),
        ElemKind::F16 => put(d, number::f64_to_f16_bits(f64::from(n)).to_le_bytes()),
        ElemKind::F32 => put(d, (n as f32).to_le_bytes()),
        ElemKind::F64 => put(d, f64::from(n).to_le_bytes()),
        ElemKind::I64 | ElemKind::U64 => {}
    }
}
#[inline(always)]
pub(super) fn write_num(kind: ElemKind, d: &mut [u8], x: f64) {
    match kind {
        ElemKind::I8 | ElemKind::U8 => put(d, [number::to_int32(x) as u8]),
        ElemKind::U8Clamped => put(d, [clamp(x)]),
        ElemKind::I16 | ElemKind::U16 => put(d, (number::to_int32(x) as u16).to_le_bytes()),
        ElemKind::I32 | ElemKind::U32 => put(d, number::to_int32(x).to_le_bytes()),
        ElemKind::F16 => put(d, number::f64_to_f16_bits(x).to_le_bytes()),
        ElemKind::F32 => put(d, (x as f32).to_le_bytes()),
        ElemKind::F64 => put(d, x.to_le_bytes()),
        ElemKind::I64 | ElemKind::U64 => {}
    }
}
/// The bytes of one element, in the low end of eight.
#[inline]
pub(super) fn encode(kind: ElemKind, x: f64) -> [u8; 8] {
    let mut raw = [0; 8];
    write_num(kind, &mut raw, x);
    raw
}

fn is_float(kind: ElemKind) -> bool {
    matches!(kind, ElemKind::F16 | ElemKind::F32 | ElemKind::F64)
}
/// Whether converting between two kinds leaves the bytes as they are.
pub(super) fn same_bytes(from: ElemKind, to: ElemKind) -> bool {
    from == to
        || (from.size() == to.size()
            && !is_float(from)
            && !is_float(to)
            && (to != ElemKind::U8Clamped || from == ElemKind::U8))
}

/// Elements converted at a time: enough to make the two `match`es around a
/// block cheap, little enough to stay in the first level of cache.
const BLOCK: usize = 64;

fn decode_block(kind: ElemKind, src: &[u8], out: &mut [f64; BLOCK]) {
    macro_rules! each {
        ($n:literal, $f:expr) => {
            for (c, o) in src.chunks_exact($n).zip(out.iter_mut()) {
                *o = $f(take::<$n>(c));
            }
        };
    }
    match kind {
        ElemKind::I8 => each!(1, |b: [u8; 1]| f64::from(b[0] as i8)),
        ElemKind::U8 | ElemKind::U8Clamped => each!(1, |b: [u8; 1]| f64::from(b[0])),
        ElemKind::I16 => each!(2, |b| f64::from(i16::from_le_bytes(b))),
        ElemKind::U16 => each!(2, |b| f64::from(u16::from_le_bytes(b))),
        ElemKind::I32 => each!(4, |b| f64::from(i32::from_le_bytes(b))),
        ElemKind::U32 => each!(4, |b| f64::from(u32::from_le_bytes(b))),
        ElemKind::F16 => each!(2, |b| number::f16_bits_to_f64(u16::from_le_bytes(b))),
        ElemKind::F32 => each!(4, |b| f64::from(f32::from_le_bytes(b))),
        ElemKind::F64 => each!(8, f64::from_le_bytes),
        ElemKind::I64 | ElemKind::U64 => {}
    }
}
fn encode_block(kind: ElemKind, from: &[f64; BLOCK], dst: &mut [u8]) {
    macro_rules! each {
        ($n:literal, $f:expr) => {
            for (c, &x) in dst.chunks_exact_mut($n).zip(from.iter()) {
                put::<$n>(c, $f(x));
            }
        };
    }
    match kind {
        ElemKind::I8 | ElemKind::U8 => each!(1, |x| [number::to_int32(x) as u8]),
        ElemKind::U8Clamped => each!(1, |x| [clamp(x)]),
        ElemKind::I16 | ElemKind::U16 => each!(2, |x| (number::to_int32(x) as u16).to_le_bytes()),
        ElemKind::I32 | ElemKind::U32 => each!(4, |x| number::to_int32(x).to_le_bytes()),
        ElemKind::F16 => each!(2, |x| number::f64_to_f16_bits(x).to_le_bytes()),
        ElemKind::F32 => each!(4, |x: f64| (x as f32).to_le_bytes()),
        ElemKind::F64 => each!(8, f64::to_le_bytes),
        ElemKind::I64 | ElemKind::U64 => {}
    }
}
/// Copies as many elements as both slices hold, from one kind to another.
pub(super) fn convert(from: ElemKind, src: &[u8], to: ElemKind, dst: &mut [u8]) {
    if same_bytes(from, to) {
        let n = src.len().min(dst.len());
        dst[..n].copy_from_slice(&src[..n]);
        return;
    }
    let mut block = [0.0; BLOCK];
    for (s, d) in src
        .chunks(BLOCK << shift(from))
        .zip(dst.chunks_mut(BLOCK << shift(to)))
    {
        let n = (s.len() >> shift(from)).min(d.len() >> shift(to));
        decode_block(from, s, &mut block);
        encode_block(to, &block, &mut d[..n << shift(to)]);
    }
}

/// Repeats one element over a whole slice.
pub(super) fn fill(kind: ElemKind, d: &mut [u8], raw: &[u8; 8]) {
    let size = kind.size();
    let one = &raw[..size];
    if one.iter().all(|&b| b == one[0]) {
        d.fill(one[0]);
        return;
    }
    if d.len() < size {
        return;
    }
    d[..size].copy_from_slice(one);
    let mut done = size;
    while done < d.len() {
        let n = done.min(d.len() - done);
        d.copy_within(..n, done);
        done += n;
    }
}

fn reverse_wide<const N: usize>(d: &mut [u8]) {
    let mut chunks = d.chunks_exact_mut(N);
    while let (Some(a), Some(b)) = (chunks.next(), chunks.next_back()) {
        a.swap_with_slice(b);
    }
}
pub(super) fn reverse(kind: ElemKind, d: &mut [u8]) {
    match shift(kind) {
        0 => d.reverse(),
        1 => reverse_wide::<2>(d),
        2 => reverse_wide::<4>(d),
        _ => reverse_wide::<8>(d),
    }
}

/// What a search looks for, in the form the elements have.
pub(super) enum Needle {
    /// These bytes exactly.
    Bytes([u8; 8]),
    /// A zero of either sign in a float array.
    Zero,
    NotANumber,
}
/// `None` when no element of this kind can be equal to `x`. Not for the
/// BigInt kinds.
pub(super) fn needle(kind: ElemKind, x: f64) -> Option<Needle> {
    if is_float(kind) {
        if x.is_nan() {
            return Some(Needle::NotANumber);
        }
        if x == 0.0 {
            return Some(Needle::Zero);
        }
    }
    let raw = encode(kind, x);
    (read_value(kind, &raw).as_num() == Some(x)).then_some(Needle::Bytes(raw))
}
fn scan<const N: usize>(d: &[u8], back: bool, test: impl Fn([u8; N]) -> bool) -> Option<usize> {
    let mut all = d.chunks_exact(N);
    if back {
        all.rposition(|c| test(take(c)))
    } else {
        all.position(|c| test(take(c)))
    }
}
/// The place of the first match, or of the last with `back`.
pub(super) fn find(kind: ElemKind, d: &[u8], needle: &Needle, back: bool) -> Option<usize> {
    let nan = match needle {
        Needle::Bytes(raw) => {
            return match shift(kind) {
                0 => scan(d, back, |c: [u8; 1]| c[0] == raw[0]),
                1 => {
                    let want = u16::from_le_bytes(take(raw));
                    scan(d, back, |c| u16::from_le_bytes(c) == want)
                }
                2 => {
                    let want = u32::from_le_bytes(take(raw));
                    scan(d, back, |c| u32::from_le_bytes(c) == want)
                }
                _ => {
                    let want = u64::from_le_bytes(*raw);
                    scan(d, back, |c| u64::from_le_bytes(c) == want)
                }
            };
        }
        Needle::Zero => false,
        Needle::NotANumber => true,
    };
    match kind {
        ElemKind::F16 => scan(d, back, |c| {
            let size = u16::from_le_bytes(c) & 0x7FFF;
            if nan {
                size > 0x7C00
            } else {
                size == 0
            }
        }),
        ElemKind::F32 => scan(d, back, |c| {
            let x = f32::from_le_bytes(c);
            if nan {
                x.is_nan()
            } else {
                x == 0.0
            }
        }),
        ElemKind::F64 => scan(d, back, |c| {
            let x = f64::from_le_bytes(c);
            if nan {
                x.is_nan()
            } else {
                x == 0.0
            }
        }),
        _ => None,
    }
}

/// Sorts numbers as `sort` without a function does: minus zero before zero,
/// not-a-number last.
pub(super) fn sort(kind: ElemKind, d: &mut [u8]) {
    macro_rules! through {
        ($n:literal, $read:expr, $write:expr) => {{
            let mut list: Vec<_> = d.chunks_exact($n).map(|c| $read(take::<$n>(c))).collect();
            list.sort_unstable();
            for (c, &x) in d.chunks_exact_mut($n).zip(&list) {
                put::<$n>(c, $write(x));
            }
        }};
    }
    // Floats are sorted as integers: with the other bits of a negative number
    // turned over, the order of the patterns is the order of the numbers. A
    // not-a-number loses its sign first, which puts it at the end.
    macro_rules! floats {
        ($n:literal, $uint:ty, $int:ty, $infinity:expr) => {{
            const TOP: $uint = 1 << (<$uint>::BITS - 1);
            let flip = |n: $int| n ^ ((n >> (<$int>::BITS - 1)) as $uint >> 1) as $int;
            through!(
                $n,
                |c| {
                    let bits = <$uint>::from_le_bytes(c);
                    let bits = if bits & !TOP > $infinity {
                        bits & !TOP
                    } else {
                        bits
                    };
                    flip(bits as $int)
                },
                |n| flip(n).to_le_bytes()
            )
        }};
    }
    match kind {
        ElemKind::U8 | ElemKind::U8Clamped | ElemKind::I8 => {
            let mut counts = [0_usize; 256];
            for &b in d.iter() {
                counts[usize::from(b)] += 1;
            }
            let first = if kind == ElemKind::I8 { 128_u8 } else { 0 };
            let mut at = 0;
            for i in 0..=255_u8 {
                let b = first.wrapping_add(i);
                let n = counts[usize::from(b)];
                d[at..at + n].fill(b);
                at += n;
            }
        }
        ElemKind::I16 => through!(2, i16::from_le_bytes, i16::to_le_bytes),
        ElemKind::U16 => through!(2, u16::from_le_bytes, u16::to_le_bytes),
        ElemKind::I32 => through!(4, i32::from_le_bytes, i32::to_le_bytes),
        ElemKind::U32 => through!(4, u32::from_le_bytes, u32::to_le_bytes),
        ElemKind::I64 => through!(8, i64::from_le_bytes, i64::to_le_bytes),
        ElemKind::U64 => through!(8, u64::from_le_bytes, u64::to_le_bytes),
        ElemKind::F16 => floats!(2, u16, i16, 0x7C00),
        ElemKind::F32 => floats!(4, u32, i32, 0x7F80_0000),
        ElemKind::F64 => floats!(8, u64, i64, 0x7FF0_0000_0000_0000),
    }
}

/// Appends an element as `String(element)` gives it.
pub(super) fn push_text(kind: ElemKind, d: &[u8], out: &mut String) {
    use std::fmt::Write;
    let mut buf = [0; 12];
    let small = match kind {
        ElemKind::I8 => i32::from(d.first().copied().unwrap_or(0) as i8),
        ElemKind::U8 | ElemKind::U8Clamped => i32::from(d.first().copied().unwrap_or(0)),
        ElemKind::I16 => i32::from(i16::from_le_bytes(take(d))),
        ElemKind::U16 => i32::from(u16::from_le_bytes(take(d))),
        ElemKind::I32 => i32::from_le_bytes(take(d)),
        // Writing to a string cannot fail.
        ElemKind::U32 => {
            let _ = write!(out, "{}", u32::from_le_bytes(take(d)));
            return;
        }
        ElemKind::I64 => {
            let _ = write!(out, "{}", i64::from_le_bytes(take(d)));
            return;
        }
        ElemKind::U64 => {
            let _ = write!(out, "{}", u64::from_le_bytes(take(d)));
            return;
        }
        ElemKind::F16 | ElemKind::F32 | ElemKind::F64 => {
            number::push_number(out, read_value(kind, d).as_num().unwrap_or(0.0));
            return;
        }
    };
    out.push_str(number::write_int(small, &mut buf));
}

#[cfg(test)]
mod tests {
    use super::*;

    fn bytes(kind: ElemKind, xs: &[f64]) -> Vec<u8> {
        xs.iter()
            .flat_map(|&x| encode(kind, x)[..kind.size()].to_vec())
            .collect()
    }
    fn numbers(kind: ElemKind, d: &[u8]) -> Vec<f64> {
        d.chunks_exact(kind.size())
            .map(|c| read_value(kind, c).as_num().unwrap())
            .collect()
    }

    #[test]
    fn clamping_rounds_halves_to_the_even_neighbour() {
        let cases = [
            (0.5, 0),
            (1.5, 2),
            (2.5, 2),
            (0.51, 1),
            (-1.0, 0),
            (254.5, 254),
            (254.6, 255),
            (255.5, 255),
            (1e9, 255),
            (f64::NAN, 0),
            (f64::NEG_INFINITY, 0),
            (f64::INFINITY, 255),
        ];
        for (x, want) in cases {
            assert_eq!(clamp(x), want, "{x}");
        }
    }

    #[test]
    fn sorting_puts_minus_zero_first_and_not_a_number_last() {
        for kind in [ElemKind::F16, ElemKind::F32, ElemKind::F64] {
            let list = [
                f64::NAN,
                3.0,
                0.0,
                f64::NEG_INFINITY,
                -0.0,
                -f64::NAN,
                -2.5,
                f64::INFINITY,
                -0.25,
            ];
            let mut d = bytes(kind, &list);
            sort(kind, &mut d);
            let got = numbers(kind, &d);
            assert_eq!(
                got[..7],
                [f64::NEG_INFINITY, -2.5, -0.25, 0.0, 0.0, 3.0, f64::INFINITY]
            );
            assert!(got[3].is_sign_negative() && got[4].is_sign_positive());
            assert!(got[7].is_nan() && got[8].is_nan());
        }
        let mut d = bytes(ElemKind::I8, &[5.0, -1.0, -128.0, 127.0, 0.0]);
        sort(ElemKind::I8, &mut d);
        assert_eq!(numbers(ElemKind::I8, &d), [-128.0, -1.0, 0.0, 5.0, 127.0]);
    }

    #[test]
    fn converting_gives_what_writing_one_by_one_gives() {
        let list: Vec<f64> = (0..200).map(|i| f64::from(i) * 1.75 - 130.0).collect();
        for from in ElemKind::ALL.into_iter().filter(|k| !k.is_big()) {
            let src = bytes(from, &list);
            for to in ElemKind::ALL.into_iter().filter(|k| !k.is_big()) {
                let mut dst = vec![0; list.len() * to.size()];
                convert(from, &src, to, &mut dst);
                assert_eq!(dst, bytes(to, &numbers(from, &src)), "{from:?} to {to:?}");
            }
        }
    }

    #[test]
    fn filling_and_reversing_work_on_whole_elements() {
        let mut d = vec![0; 7 * 4];
        fill(ElemKind::F32, &mut d, &encode(ElemKind::F32, 1.5));
        assert_eq!(numbers(ElemKind::F32, &d), [1.5; 7]);
        let mut d = bytes(ElemKind::I16, &[1.0, 2.0, 3.0, 4.0, 5.0]);
        reverse(ElemKind::I16, &mut d);
        assert_eq!(numbers(ElemKind::I16, &d), [5.0, 4.0, 3.0, 2.0, 1.0]);
    }

    #[test]
    fn searching_finds_zeros_of_both_signs_and_not_a_number() {
        let d = bytes(ElemKind::F32, &[1.0, -0.0, f64::NAN, 0.5, 1.0]);
        let look =
            |x: f64, back| needle(ElemKind::F32, x).and_then(|n| find(ElemKind::F32, &d, &n, back));
        assert_eq!(look(0.0, false), Some(1));
        assert_eq!(look(f64::NAN, false), Some(2));
        assert_eq!(look(1.0, true), Some(4));
        assert_eq!(look(0.1, false), None);
        assert!(needle(ElemKind::U8, 256.0).is_none() && needle(ElemKind::U8, 1.5).is_none());
        assert!(needle(ElemKind::U8, -0.0).is_some() && needle(ElemKind::U8, f64::NAN).is_none());
    }
}
