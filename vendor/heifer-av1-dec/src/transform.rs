//! Inverse transforms (AV1 §7.13): DCT, ADST, identity and Walsh-Hadamard, in rows then
//! columns.
//!
//! Four or eight rows or columns go through at once. Arithmetic wraps or saturates, so a stream
//! outside the ranges the specification requires gives wrong pixels instead of an overflow panic.

use crate::chunks::InChunks;
use crate::predict::Sample;
use crate::spec_tables::COS128_LOOKUP;

/// `DCT_DCT`.
pub const DCT_DCT: u8 = 0;
/// `IDTX`.
pub const IDTX: u8 = 9;

fn round2(x: i32, n: u32) -> i32 {
    x.wrapping_add((1 << n) >> 1) >> n
}

fn brev(bits: u32, x: usize) -> usize {
    x.reverse_bits() >> (usize::BITS - bits)
}

const COS256: [i32; 256] = {
    let mut t = [0i32; 256];
    let mut a = 0usize;
    while a < 256 {
        t[a] = match a {
            0..=64 => COS128_LOOKUP[a] as i32,
            65..=128 => -(COS128_LOOKUP[128 - a] as i32),
            129..=192 => -(COS128_LOOKUP[a - 128] as i32),
            _ => COS128_LOOKUP[256 - a] as i32,
        };
        a += 1;
    }
    t
};

#[inline(always)]
fn cos128(angle: i32) -> i32 {
    COS256[(angle & 255) as usize]
}

#[inline(always)]
fn sin128(angle: i32) -> i32 {
    COS256[((angle - 64) & 255) as usize]
}

/// One value of a row or a column: `i32`, or `i16` in 8-bit pictures, whose values all fit in 16
/// bits.
trait Value<const WIDE: bool>: Copy {
    const ZERO: Self;
    /// `Round2( a * c + b * s, 12 )`.
    fn mul(a: Self, c: i32, b: Self, s: i32) -> Self;
    /// `a + b` and `a - b`, limited to `r` bits.
    fn hadamard(a: Self, b: Self, r: u32) -> (Self, Self);
    fn neg(self) -> Self;
    /// `self * 2`.
    fn double(self) -> Self;
    /// `Round2( a * m[ 0 ] + b * m[ 1 ] + c * m[ 2 ] + d * m[ 3 ], 12 )`.
    fn mul4(v: [Self; 4], m: [i32; 4]) -> Self;
}

/// The 20-bit rows of 12-bit pictures are `WIDE`: their products need 64 bits.
impl<const WIDE: bool> Value<WIDE> for i32 {
    const ZERO: Self = 0;

    #[inline(always)]
    fn mul(a: Self, c: i32, b: Self, s: i32) -> Self {
        if WIDE {
            let sum = i64::from(a) * i64::from(c) + i64::from(b) * i64::from(s);
            ((sum + 2048) >> 12) as i32
        } else {
            round2(a.wrapping_mul(c).wrapping_add(b.wrapping_mul(s)), 12)
        }
    }

    #[inline(always)]
    fn hadamard(a: Self, b: Self, r: u32) -> (Self, Self) {
        let (lo, hi) = (-(1 << (r - 1)), (1 << (r - 1)) - 1);
        (
            a.wrapping_add(b).max(lo).min(hi),
            a.wrapping_sub(b).max(lo).min(hi),
        )
    }

    #[inline(always)]
    fn neg(self) -> Self {
        self.wrapping_neg()
    }

    #[inline(always)]
    fn double(self) -> Self {
        self.wrapping_mul(2)
    }

    #[inline(always)]
    fn mul4(v: [Self; 4], m: [i32; 4]) -> Self {
        if WIDE {
            let sum: i64 = (0..4).map(|i| i64::from(v[i]) * i64::from(m[i])).sum();
            ((sum + 2048) >> 12) as i32
        } else {
            let sum = (0..4).fold(0i32, |s, i| s.wrapping_add(v[i].wrapping_mul(m[i])));
            round2(sum, 12)
        }
    }
}

/// `r` is always 16 here, which saturation gives.
impl Value<false> for i16 {
    const ZERO: Self = 0;

    #[inline(always)]
    fn mul(a: Self, c: i32, b: Self, s: i32) -> Self {
        round2(i32::from(a) * c + i32::from(b) * s, 12) as i16
    }

    #[inline(always)]
    fn hadamard(a: Self, b: Self, _: u32) -> (Self, Self) {
        (a.saturating_add(b), a.saturating_sub(b))
    }

    #[inline(always)]
    fn neg(self) -> Self {
        self.wrapping_neg()
    }

    #[inline(always)]
    fn double(self) -> Self {
        self.wrapping_mul(2)
    }

    #[inline(always)]
    fn mul4(v: [Self; 4], m: [i32; 4]) -> Self {
        round2((0..4).map(|i| i32::from(v[i]) * m[i]).sum(), 12) as i16
    }
}

/// `L` rows or columns of an 8-bit picture as one value: every step of a transform is done on all
/// of them at once, which compilers turn into vector instructions even in transforms too long for
/// them to vectorize the loop on the rows or columns.
impl<const L: usize> Value<false> for [i16; L] {
    const ZERO: Self = [0; L];

    #[inline(always)]
    fn mul(a: Self, c: i32, b: Self, s: i32) -> Self {
        std::array::from_fn(|k| Value::mul(a[k], c, b[k], s))
    }

    #[inline(always)]
    fn hadamard(a: Self, b: Self, _: u32) -> (Self, Self) {
        (
            std::array::from_fn(|k| a[k].saturating_add(b[k])),
            std::array::from_fn(|k| a[k].saturating_sub(b[k])),
        )
    }

    #[inline(always)]
    fn neg(self) -> Self {
        self.map(i16::wrapping_neg)
    }

    #[inline(always)]
    fn double(self) -> Self {
        self.map(|v| v.wrapping_mul(2))
    }

    #[inline(always)]
    fn mul4(v: [Self; 4], m: [i32; 4]) -> Self {
        std::array::from_fn(|k| Value::mul4(v.map(|v| v[k]), m))
    }
}

/// The butterfly rotation `B( a, b, angle, flip )`.
#[inline(always)]
fn bf<const WIDE: bool, V: Value<WIDE>>(t: &mut [V], a: usize, b: usize, angle: i32, flip: bool) {
    let (c, s) = (cos128(angle), sin128(angle));
    let (ta, tb) = (t[a], t[b]);
    let (a, b) = if flip { (b, a) } else { (a, b) };
    t[a] = V::mul(ta, c, tb, -s);
    t[b] = V::mul(ta, s, tb, c);
}

/// The Hadamard rotation `H( a, b, flip, r )`.
#[inline(always)]
fn hd<const WIDE: bool, V: Value<WIDE>>(t: &mut [V], a: usize, b: usize, flip: bool, r: u32) {
    let (a, b) = if flip { (b, a) } else { (a, b) };
    (t[a], t[b]) = V::hadamard(t[a], t[b], r);
}

/// Writes out `body` for `i` from 0 to `n - 1`: compilers keep some of the loops of [`dct`],
/// whose arrays then stay in memory, where the zero inputs of short blocks are not seen.
macro_rules! unroll {
    (@go $i:ident $body:expr; $($k:literal)*) => { $({ let $i: usize = $k; $body; })* };
    (2, |$i:ident| $body:expr) => { unroll!(@go $i $body; 0 1) };
    (4, |$i:ident| $body:expr) => { unroll!(@go $i $body; 0 1 2 3) };
    (8, |$i:ident| $body:expr) => { unroll!(@go $i $body; 0 1 2 3 4 5 6 7) };
    (16, |$i:ident| $body:expr) => { unroll!(@go $i $body; 0 1 2 3 4 5 6 7 8 9 10 11 12 13 14 15) };
    (32, |$i:ident| $body:expr) => {
        unroll!(@go $i $body; 0 1 2 3 4 5 6 7 8 9 10 11 12 13 14 15 16 17 18 19 20 21 22 23 24 25 26 27 28 29 30 31)
    };
}

/// The inverse DCT process.
#[inline(always)]
fn dct<const LEN: usize, const WIDE: bool, V: Value<WIDE>>(t: &mut [V; LEN], r: u32) {
    let copy = *t;
    for (i, v) in t.iter_mut().enumerate() {
        *v = copy[brev(LEN.ilog2(), i)];
    }
    dct_steps(t, r);
}

/// [`dct`] of values already in bit-reversed order.
#[inline(always)]
fn dct_steps<const LEN: usize, const WIDE: bool, V: Value<WIDE>>(t: &mut [V; LEN], r: u32) {
    let n = LEN.ilog2();
    let b =
        |t: &mut [V], a: usize, b: usize, angle: usize, flip: bool| bf(t, a, b, angle as i32, flip);
    if n == 6 {
        unroll!(16, |i| {
            b(t, 32 + i, 63 - i, 63 - 4 * brev(4, i), false);
        });
    }
    if n >= 5 {
        unroll!(8, |i| {
            b(t, 16 + i, 31 - i, 6 + (brev(3, 7 - i) << 3), false);
        });
    }
    if n == 6 {
        unroll!(16, |i| {
            hd(t, 32 + i * 2, 33 + i * 2, i & 1 == 1, r);
        });
    }
    if n >= 4 {
        unroll!(4, |i| {
            b(t, 8 + i, 15 - i, 12 + (brev(2, 3 - i) << 4), false);
        });
    }
    if n >= 5 {
        unroll!(8, |i| {
            hd(t, 16 + 2 * i, 17 + 2 * i, i & 1 == 1, r);
        });
    }
    if n == 6 {
        unroll!(4, |i| {
            unroll!(2, |j| {
                b(
                    t,
                    62 - i * 4 - j,
                    33 + i * 4 + j,
                    60 - 16 * brev(2, i) + 64 * j,
                    true,
                );
            });
        });
    }
    if n >= 3 {
        unroll!(2, |i| {
            b(t, 4 + i, 7 - i, 56 - 32 * i, false);
        });
    }
    if n >= 4 {
        unroll!(4, |i| {
            hd(t, 8 + 2 * i, 9 + 2 * i, i & 1 == 1, r);
        });
    }
    if n >= 5 {
        unroll!(2, |i| {
            unroll!(2, |j| {
                b(
                    t,
                    30 - 4 * i - j,
                    17 + 4 * i + j,
                    24 + (j << 6) + ((1 - i) << 5),
                    true,
                );
            });
        });
    }
    if n == 6 {
        unroll!(8, |i| {
            unroll!(2, |j| {
                hd(t, 32 + i * 4 + j, 35 + i * 4 - j, i & 1 == 1, r);
            });
        });
    }
    unroll!(2, |i| {
        b(t, 2 * i, 2 * i + 1, 32 + 16 * i, i == 0);
    });
    if n >= 3 {
        unroll!(2, |i| {
            hd(t, 4 + 2 * i, 5 + 2 * i, i == 1, r);
        });
    }
    if n >= 4 {
        unroll!(2, |i| {
            b(t, 14 - i, 9 + i, 48 + 64 * i, true);
        });
    }
    if n >= 5 {
        unroll!(4, |i| {
            unroll!(2, |j| {
                hd(t, 16 + 4 * i + j, 19 + 4 * i - j, i & 1 == 1, r);
            });
        });
    }
    if n == 6 {
        unroll!(2, |i| {
            unroll!(4, |j| {
                b(
                    t,
                    61 - i * 8 - j,
                    34 + i * 8 + j,
                    56 - i * 32 + (j >> 1) * 64,
                    true,
                );
            });
        });
    }
    unroll!(2, |i| {
        hd(t, i, 3 - i, false, r);
    });
    if n >= 3 {
        b(t, 6, 5, 32, true);
    }
    if n >= 4 {
        unroll!(2, |i| {
            unroll!(2, |j| {
                hd(t, 8 + 4 * i + j, 11 + 4 * i - j, i == 1, r);
            });
        });
    }
    if n >= 5 {
        unroll!(4, |i| {
            b(t, 29 - i, 18 + i, 48 + (i >> 1) * 64, true);
        });
    }
    if n == 6 {
        unroll!(4, |i| {
            unroll!(4, |j| {
                hd(t, 32 + 8 * i + j, 39 + 8 * i - j, i & 1 == 1, r);
            });
        });
    }
    if n >= 3 {
        unroll!(4, |i| {
            hd(t, i, 7 - i, false, r);
        });
    }
    if n >= 4 {
        unroll!(2, |i| {
            b(t, 13 - i, 10 + i, 32, true);
        });
    }
    if n >= 5 {
        unroll!(2, |i| {
            unroll!(4, |j| {
                hd(t, 16 + i * 8 + j, 23 + i * 8 - j, i == 1, r);
            });
        });
    }
    if n == 6 {
        unroll!(8, |i| {
            b(t, 59 - i, 36 + i, if i < 4 { 48 } else { 112 }, true);
        });
    }
    if n >= 4 {
        unroll!(8, |i| {
            hd(t, i, 15 - i, false, r);
        });
    }
    if n >= 5 {
        unroll!(4, |i| {
            b(t, 27 - i, 20 + i, 32, true);
        });
    }
    if n == 6 {
        unroll!(8, |i| {
            hd(t, 32 + i, 47 - i, false, r);
            hd(t, 48 + i, 63 - i, true, r);
        });
    }
    if n >= 5 {
        unroll!(16, |i| {
            hd(t, i, 31 - i, false, r);
        });
    }
    if n == 6 {
        unroll!(8, |i| {
            b(t, 55 - i, 40 + i, 32, true);
        });
    }
    if n == 6 {
        unroll!(32, |i| {
            hd(t, i, 63 - i, false, r);
        });
    }
}

#[inline(always)]
fn adst_in_permute<const LEN: usize, V: Copy>(t: &mut [V; LEN]) {
    let copy = *t;
    for (i, v) in t.iter_mut().enumerate() {
        *v = copy[if i & 1 == 1 { i - 1 } else { LEN - i - 1 }];
    }
}

#[inline(always)]
fn adst_out_permute<const LEN: usize, const WIDE: bool, V: Value<WIDE>>(t: &mut [V; LEN]) {
    // Where the outputs of 16 samples come from; those of 8 are the first, halved.
    const FROM: [usize; 16] = [0, 8, 12, 4, 6, 14, 10, 2, 3, 11, 15, 7, 5, 13, 9, 1];
    let copy = *t;
    for i in 0..LEN / 2 {
        t[2 * i] = copy[FROM[2 * i] * LEN / 16];
        t[2 * i + 1] = copy[FROM[2 * i + 1] * LEN / 16].neg();
    }
}

#[inline(always)]
fn adst4<const WIDE: bool, V: Value<WIDE>>(t: &mut [V; 4]) {
    // From SINPI_1_9..SINPI_4_9: 1321, 2482, 3344, 3803.
    const MATRIX: [[i32; 4]; 4] = [
        [1321, 3344, 3803, 2482],
        [2482, 3344, -1321, -3803],
        [3344, 0, -3344, 3344],
        [3803, -3344, 2482, -1321],
    ];
    let copy = *t;
    for (v, m) in t.iter_mut().zip(MATRIX) {
        *v = V::mul4(copy, m);
    }
}

#[inline(always)]
fn adst8<const WIDE: bool, V: Value<WIDE>>(t: &mut [V; 8], r: u32) {
    adst_in_permute(t);
    for i in 0..4 {
        bf(t, 2 * i, 2 * i + 1, 60 - 16 * i as i32, true);
    }
    for i in 0..4 {
        hd(t, i, 4 + i, false, r);
    }
    for i in 0..2 {
        bf(t, 4 + 3 * i, 5 + i, 48 - 32 * i as i32, true);
    }
    for i in 0..2 {
        for j in 0..2 {
            hd(t, 4 * j + i, 2 + 4 * j + i, false, r);
        }
    }
    for i in 0..2 {
        bf(t, 2 + 4 * i, 3 + 4 * i, 32, true);
    }
    adst_out_permute(t);
}

#[inline(always)]
fn adst16<const WIDE: bool, V: Value<WIDE>>(t: &mut [V; 16], r: u32) {
    adst_in_permute(t);
    for i in 0..8 {
        bf(t, 2 * i, 2 * i + 1, 62 - 8 * i as i32, true);
    }
    for i in 0..8 {
        hd(t, i, 8 + i, false, r);
    }
    for i in 0..2 {
        bf(t, 8 + 2 * i, 9 + 2 * i, 56 - 32 * i as i32, true);
        bf(t, 13 + 2 * i, 12 + 2 * i, 8 + 32 * i as i32, true);
    }
    for i in 0..4 {
        for j in 0..2 {
            hd(t, 8 * j + i, 4 + 8 * j + i, false, r);
        }
    }
    for i in 0..2 {
        for j in 0..2 {
            bf(
                t,
                4 + 8 * j + 3 * i,
                5 + 8 * j + i,
                48 - 32 * i as i32,
                true,
            );
        }
    }
    for i in 0..2 {
        for j in 0..4 {
            hd(t, 4 * j + i, 2 + 4 * j + i, false, r);
        }
    }
    for i in 0..4 {
        bf(t, 2 + 4 * i, 3 + 4 * i, 32, true);
    }
    adst_out_permute(t);
}

#[inline(always)]
fn identity<const WIDE: bool, V: Value<WIDE>>(v: V, n: u32) -> V {
    match n {
        2 => V::mul(v, 5793, V::ZERO, 0),
        3 => v.double(),
        4 => V::mul(v, 11586, V::ZERO, 0),
        _ => v.double().double(),
    }
}

fn wht(t: &mut [i32], shift: u32) {
    let mut a = t[0] >> shift;
    let mut c = t[1] >> shift;
    let mut d = t[2] >> shift;
    let mut b = t[3] >> shift;
    a = a.wrapping_add(c);
    d = d.wrapping_sub(b);
    let e = (a.wrapping_sub(d)) >> 1;
    b = e.wrapping_sub(b);
    c = e.wrapping_sub(c);
    a = a.wrapping_sub(b);
    d = d.wrapping_add(c);
    t[..4].copy_from_slice(&[a, b, c, d]);
}

#[derive(Clone, Copy, PartialEq)]
enum Kind {
    Dct,
    Adst,
    Identity,
}

/// Transforms `LEN` values of each of the `N` rows or columns of `t`, zero from `USED` on.
///
/// The loop on the rows or columns is the outer one, with no exit: this is what compilers
/// vectorize, and they remove the steps on zeros.
#[inline(never)]
fn for_each<const LEN: usize, const USED: usize, const N: usize, const WIDE: bool, V>(
    t: &mut [[V; N]],
    transform: impl Fn(&mut [V; LEN]),
) where
    V: Value<WIDE>,
{
    let t: &mut [[V; N]; LEN] = t.first_chunk_mut().expect("LEN values");
    for k in 0..N {
        let mut v = [V::ZERO; LEN];
        for i in 0..USED {
            v[i] = t[i][k];
        }
        transform(&mut v);
        for i in 0..LEN {
            t[i][k] = v[i];
        }
    }
}

/// Transforms the first `1 << n` values of `N` rows or columns, of which only the first `used` are
/// set: the others are zero.
fn transform_1d<const N: usize, const WIDE: bool, V: Value<WIDE>>(
    t: &mut [[V; N]],
    kind: Kind,
    n: u32,
    used: usize,
    r: u32,
) {
    // What is read below.
    let read = match (kind, n) {
        (Kind::Identity, _) => 1 << n,
        (_, 6) => {
            if used <= 8 {
                8
            } else {
                32
            }
        }
        (Kind::Adst, 4) => used.next_power_of_two().max(8),
        _ => used.next_power_of_two().max(4),
    };
    t[used..read].fill([V::ZERO; N]);
    match (kind, n) {
        (Kind::Dct, 2) => for_each::<4, 4, N, WIDE, V>(t, |v| dct(v, r)),
        (Kind::Dct, 3) if used <= 4 => for_each::<8, 4, N, WIDE, V>(t, |v| dct(v, r)),
        (Kind::Dct, 3) => for_each::<8, 8, N, WIDE, V>(t, |v| dct(v, r)),
        (Kind::Dct, 4) if used <= 4 => for_each::<16, 4, N, WIDE, V>(t, |v| dct(v, r)),
        (Kind::Dct, 4) if used <= 8 => for_each::<16, 8, N, WIDE, V>(t, |v| dct(v, r)),
        (Kind::Dct, 4) => for_each::<16, 16, N, WIDE, V>(t, |v| dct(v, r)),
        (Kind::Dct, 5) if used <= 4 => for_each::<32, 4, N, WIDE, V>(t, |v| dct(v, r)),
        (Kind::Dct, 5) if used <= 8 => for_each::<32, 8, N, WIDE, V>(t, |v| dct(v, r)),
        (Kind::Dct, 5) if used <= 16 => for_each::<32, 16, N, WIDE, V>(t, |v| dct(v, r)),
        (Kind::Dct, 5) => for_each::<32, 32, N, WIDE, V>(t, |v| dct(v, r)),
        (Kind::Dct, _) if used <= 8 => for_each::<64, 8, N, WIDE, V>(t, |v| dct(v, r)),
        // The others are always zero.
        (Kind::Dct, _) => for_each::<64, 32, N, WIDE, V>(t, |v| dct(v, r)),
        (Kind::Adst, 2) => for_each::<4, 4, N, WIDE, V>(t, adst4),
        (Kind::Adst, 3) if used <= 4 => for_each::<8, 4, N, WIDE, V>(t, |v| adst8(v, r)),
        (Kind::Adst, 3) => for_each::<8, 8, N, WIDE, V>(t, |v| adst8(v, r)),
        (Kind::Adst, _) if used <= 8 => for_each::<16, 8, N, WIDE, V>(t, |v| adst16(v, r)),
        (Kind::Adst, _) => for_each::<16, 16, N, WIDE, V>(t, |v| adst16(v, r)),
        (Kind::Identity, _) => {
            for t in &mut t[..1 << n] {
                for v in t {
                    *v = identity(*v, n);
                }
            }
        }
    }
}

/// [`transform_1d`] of 8-bit rows or columns.
fn transform_1d_8bit<const N: usize>(t: &mut [[i16; N]], kind: Kind, n: u32, used: usize) {
    if kind == Kind::Dct && n == 6 {
        // Compilers do not vectorize the loop on the rows or columns of these long transforms.
        let t: &mut [[i16; N]; 64] = t.first_chunk_mut().expect("64 values");
        if used <= 8 {
            dct64_lanes::<N, 8>(t, used);
        } else {
            dct64_lanes::<N, 32>(t, used);
        }
        return;
    }
    transform_1d::<N, false, i16>(t, kind, n, used, 16);
}

/// The DCT of 64 values of `N` rows or columns at once, of which the first `used` are set and the
/// others zero, `used` being at most `USED`.
#[inline(never)]
fn dct64_lanes<const N: usize, const USED: usize>(t: &mut [[i16; N]; 64], used: usize) {
    // Values from `USED` on are known zeros, whose steps compilers remove.
    let mut v = [[0; N]; 64];
    // In bit-reversed order at fixed indices: the permutation of `dct()` is a loop that compilers
    // keep, which would hide the zeros.
    for i in 0..USED {
        if i < used {
            v[brev(6, i)] = t[i];
        }
    }
    dct_steps::<64, false, [i16; N]>(&mut v, 16);
    *t = v;
}

#[inline(always)]
fn transpose(m: [[i32; 4]; 4]) -> [[i32; 4]; 4] {
    std::array::from_fn(|i| std::array::from_fn(|j| m[j][i]))
}

/// The transforms of the rows and of the columns.
fn kinds(tx_type: u8) -> (Kind, Kind) {
    /// `kinds` of every type, read from a table and not by branches.
    const KINDS: [(Kind, Kind); 16] = {
        let mut t = [(Kind::Identity, Kind::Identity); 16];
        let mut i = 0;
        while i < 16 {
            t[i] = (
                match i {
                    0 | 1 | 4 | 11 => Kind::Dct,
                    2 | 3 | 5..=8 | 13 | 15 => Kind::Adst,
                    _ => Kind::Identity,
                },
                match i {
                    0 | 2 | 5 | 10 => Kind::Dct,
                    1 | 3 | 4 | 6..=8 | 12 | 14 => Kind::Adst,
                    _ => Kind::Identity,
                },
            );
            i += 1;
        }
        t
    };
    KINDS[usize::from(tx_type & 15)]
}

/// Takes one sample of each half of `from` in turn, `f` applied.
#[inline(always)]
fn interleave2(from: &[i16], to: &mut [i16], f: impl Fn(i16) -> i16) {
    let (a, b) = from.split_at(to.len() / 2);
    for ((to, &a), &b) in to.chunks_exact_mut(2).zip(a).zip(b) {
        to[0] = f(a);
        to[1] = f(b);
    }
}

/// Turns 4 rows of 8 samples into columns. It is not inlined: compilers would mix its moves with
/// those of its caller, and make many more of them.
#[inline(never)]
fn transpose4x8(rows: &[[i16; 8]; 4], columns: &mut [[i16; 4]; 8]) {
    for i in 0..8 {
        for k in 0..4 {
            columns[i][k] = rows[k][i];
        }
    }
}

/// Turns 4 columns of 8 samples into rows, as [`transpose4x8`].
#[inline(never)]
fn transpose8x4(columns: &[[i16; 4]; 8], rows: &mut [[i16; 8]; 4]) {
    for i in 0..8 {
        for k in 0..4 {
            rows[k][i] = columns[i][k];
        }
    }
}

/// [`transpose16`] of 4 or 8 lanes into 4 or 8.
#[inline(always)]
fn transpose_lanes<const A: usize, const B: usize>(
    from: &[[i16; A]; B],
    to: &mut [[i16; B]; A],
    f: impl Fn(i16) -> i16,
) {
    let (from, to) = (from.as_flattened(), to.as_flattened_mut());
    match (A, B) {
        (4, 4) => transpose16::<4>(chunked(from), chunked_mut(to), f),
        (8, 8) => transpose16::<8>(chunked(from), chunked_mut(to), f),
        _ => {
            if A == 8 {
                transpose4x8(chunked(from), chunked_mut(to));
            } else {
                transpose8x4(chunked(from), chunked_mut(to));
            }
            for v in to {
                *v = f(*v);
            }
        }
    }
}

/// `v` as `M` arrays of `N` samples.
#[inline(always)]
fn chunked<const N: usize, const M: usize>(v: &[i16]) -> &[[i16; N]; M] {
    v.in_chunks().0.first_chunk().expect("M arrays")
}

/// [`chunked`], to write them.
#[inline(always)]
fn chunked_mut<const N: usize, const M: usize>(v: &mut [i16]) -> &mut [[i16; N]; M] {
    v.in_chunks_mut().0.first_chunk_mut().expect("M arrays")
}

/// Transposes `from`, `f` applied. Compilers vectorize these loops, and not moving the samples
/// one by one.
#[inline(always)]
fn transpose16<const N: usize>(
    from: &[[i16; N]; N],
    to: &mut [[i16; N]; N],
    f: impl Fn(i16) -> i16,
) {
    if N == 8 {
        let (first, last) = from.as_flattened().split_at(32);
        let (mut left, mut right) = ([[0; 4]; 8], [[0; 4]; 8]);
        transpose4x8(chunked(first), &mut left);
        transpose4x8(chunked(last), &mut right);
        for (to, (left, right)) in to.iter_mut().zip(left.iter().zip(&right)) {
            for k in 0..4 {
                to[k] = f(left[k]);
                to[4 + k] = f(right[k]);
            }
        }
        return;
    }
    let mut half = [[0; N]; N];
    interleave2(from.as_flattened(), half.as_flattened_mut(), |v| v);
    interleave2(half.as_flattened(), to.as_flattened_mut(), f);
}

/// Working memory of the 8-bit transforms: a block, then the samples that are transformed.
pub(crate) type Scratch = [i16; SCRATCH];
/// Length of `Scratch`.
pub(crate) const SCRATCH: usize = 64 * 64 + 64 * 8;

/// Where a transform block goes: its samples from the top left one, the stride, and whether the
/// residual is flipped vertically and horizontally.
pub(crate) struct Output<'a, S> {
    pub data: &'a mut [S],
    pub stride: usize,
    pub flip_ud: bool,
    pub flip_lr: bool,
    /// The largest sample.
    pub max: i16,
}

/// What the absolute values of the coefficients of a block may add up to for the 16-bit
/// transforms to be exact at any bit depth. No step of a DCT or an ADST gives more than that sum,
/// and none of an identity transform more than 4 times it; the rest is for the roundings.
#[inline(always)]
pub(crate) fn narrow_sum(tx_type: u8) -> u32 {
    if tx_type < IDTX { 32_000 } else { 8_000 }
}

/// The largest sample, a constant when they have 8 bits: compilers then clamp by saturating.
#[inline(always)]
fn max_of<S>(max: i16) -> i16 {
    if size_of::<S>() == 1 { 255 } else { max }
}

/// [`inverse_2d_into`] where 16 bits are enough, without the lossless transform: for 8-bit pictures,
/// and for blocks of deeper ones whose coefficients add up to [`narrow_sum`] or less. `coefs` holds the coefficients column by column, zero from row `rows` and column
/// `cols` on, and is zeroed; the residual is added to `out`.
#[allow(clippy::too_many_arguments)] // As [`inverse_2d_into`].
pub(crate) fn add_inverse_2d_narrow<S: Sample>(
    coefs: &mut [i16],
    (rows, cols): (usize, usize),
    log2w: u32,
    log2h: u32,
    tx_type: u8,
    row_shift: u32,
    out: Output<'_, S>,
    scratch: &mut Scratch,
) {
    let rc = (rows, cols);
    // One 1D transform gives the whole block.
    let (row_kind, col_kind) = kinds(tx_type);
    let one = (rows == 1 && col_kind == Kind::Dct) || (cols == 1 && row_kind == Kind::Dct);
    match (log2w, log2h, row_shift, one) {
        (2, 2, 0, _) => {
            return add_inverse_small::<4, 4, 4, 4, 1, 1, 0, S>(coefs, rc, tx_type, out);
        }
        (3, 3, 1, false) => {
            return add_inverse_small::<8, 8, 8, 8, 1, 1, 1, S>(coefs, rc, tx_type, out);
        }
        (4, 4, 2, false) => {
            return add_inverse_small::<16, 16, 8, 8, 2, 2, 2, S>(coefs, rc, tx_type, out);
        }
        (3, 4, 1, false) => {
            return add_inverse_small::<8, 16, 8, 8, 1, 2, 1, S>(coefs, rc, tx_type, out);
        }
        (4, 3, 1, false) => {
            return add_inverse_small::<16, 8, 8, 8, 2, 1, 1, S>(coefs, rc, tx_type, out);
        }
        (2, 3, 0, false) => {
            return add_inverse_small::<4, 8, 8, 4, 1, 1, 0, S>(coefs, rc, tx_type, out);
        }
        (3, 2, 0, false) => {
            return add_inverse_small::<8, 4, 4, 8, 1, 1, 0, S>(coefs, rc, tx_type, out);
        }
        (2, 4, 1, false) => {
            return add_inverse_small::<4, 16, 8, 4, 1, 2, 1, S>(coefs, rc, tx_type, out);
        }
        (4, 2, 1, false) => {
            return add_inverse_small::<16, 4, 4, 8, 2, 1, 1, S>(coefs, rc, tx_type, out);
        }
        (3, 3, 1, true) => return add_inverse_line::<8, 8, 1, S>(coefs, rc, tx_type, out),
        (4, 4, 2, true) => return add_inverse_line::<16, 16, 2, S>(coefs, rc, tx_type, out),
        (3, 4, 1, true) => return add_inverse_line::<8, 16, 1, S>(coefs, rc, tx_type, out),
        (4, 3, 1, true) => return add_inverse_line::<16, 8, 1, S>(coefs, rc, tx_type, out),
        _ => {}
    }
    if log2w.min(log2h) == 2 {
        add_inverse_2d::<4, S>(
            coefs,
            (rows, cols),
            log2w,
            log2h,
            tx_type,
            row_shift,
            out,
            scratch,
        );
    } else {
        add_inverse_2d::<8, S>(
            coefs,
            (rows, cols),
            log2w,
            log2h,
            tx_type,
            row_shift,
            out,
            scratch,
        );
    }
}

/// The 1D transforms of `LEN` values of `L` rows or columns at once: `t[ i ]` holds value `i` of
/// each, zero from `used` on.
#[inline(always)]
fn lanes<const LEN: usize, const L: usize>(t: &mut [[i16; L]; LEN], kind: Kind, used: usize) {
    match (kind, LEN) {
        (Kind::Identity, _) => {
            let n = LEN.ilog2();
            for v in t.as_flattened_mut() {
                *v = identity(*v, n);
            }
        }
        (Kind::Dct, 4) => for_each::<4, 4, L, false, i16>(t, |v| dct(v, 16)),
        (Kind::Dct, 8) if used <= 4 => for_each::<8, 4, L, false, i16>(t, |v| dct(v, 16)),
        (Kind::Dct, 8) => for_each::<8, 8, L, false, i16>(t, |v| dct(v, 16)),
        (Kind::Dct, _) if used <= 4 => for_each::<16, 4, L, false, i16>(t, |v| dct(v, 16)),
        (Kind::Dct, _) if used <= 8 => for_each::<16, 8, L, false, i16>(t, |v| dct(v, 16)),
        (Kind::Dct, _) => for_each::<16, 16, L, false, i16>(t, |v| dct(v, 16)),
        (_, 4) => for_each::<4, 4, L, false, i16>(t, adst4),
        (_, 8) if used <= 4 => for_each::<8, 4, L, false, i16>(t, |v| adst8(v, 16)),
        (_, 8) => for_each::<8, 8, L, false, i16>(t, |v| adst8(v, 16)),
        (_, _) if used <= 8 => for_each::<16, 8, L, false, i16>(t, |v| adst16(v, 16)),
        (_, _) => for_each::<16, 16, L, false, i16>(t, |v| adst16(v, 16)),
    }
}

/// [`add_inverse_2d_narrow`] for `W` by `H` blocks of 4 to 16 samples whose row shift is `SHIFT`,
/// `RL` rows then `CL` columns at once, with `WL = W / CL` and `HL = H / RL`: the block stays in
/// fixed-size arrays, with no loop on runtime sizes but the one on groups of rows of coefficients.
#[inline(never)]
fn add_inverse_small<
    const W: usize,
    const H: usize,
    const RL: usize,
    const CL: usize,
    const WL: usize,
    const HL: usize,
    const SHIFT: u32,
    S: Sample,
>(
    coefs: &mut [i16],
    (rows, cols): (usize, usize),
    tx_type: u8,
    out: Output<'_, S>,
) {
    const { assert!(WL * CL == W && HL * RL == H && W <= 16 && H <= 16) };
    let (row_kind, col_kind) = kinds(tx_type);
    let coefs: &mut [[i16; H]; W] = (coefs.in_chunks_mut().0)
        .first_chunk_mut()
        .expect("W columns");
    // The block as strips of `CL` columns, which the column transforms change in place.
    let mut strips = [[[0; CL]; H]; WL];
    for g in 0..rows.div_ceil(RL).min(HL) {
        // Column `j` of this group of `RL` rows, as the values of these rows.
        let mut t = [[0; RL]; W];
        for (t, column) in t.iter_mut().zip(coefs.iter_mut()) {
            let column: &mut [i16; RL] = column[g * RL..].first_chunk_mut().expect("RL rows");
            *t = *column;
            *column = [0; RL];
        }
        if W == 2 * H || H == 2 * W {
            for v in t.as_flattened_mut() {
                *v = Value::mul(*v, 2896, 0, 0);
            }
        }
        lanes(&mut t, row_kind, cols);
        for (strip, t) in strips.iter_mut().zip(t.in_chunks::<CL>().0) {
            let to: &mut [[i16; CL]; RL] = strip[g * RL..].first_chunk_mut().expect("RL rows");
            // `Round2( v, SHIFT )` without wider integers.
            transpose_lanes(t, to, |v| {
                if SHIFT == 0 {
                    v
                } else {
                    (v >> SHIFT) + (v >> (SHIFT - 1) & 1)
                }
            });
        }
    }
    for strip in &mut strips {
        lanes(strip, col_kind, rows);
        if out.flip_ud {
            strip.reverse();
        }
    }
    if out.flip_lr {
        strips.reverse();
        for row in strips.as_flattened_mut() {
            row.reverse();
        }
    }
    let max = max_of::<S>(out.max);
    for r in 0..H {
        let px: &mut [S; W] = (out.data[r * out.stride..].first_chunk_mut()).expect("W samples");
        for (px, strip) in px.in_chunks_mut::<CL>().0.iter_mut().zip(&strips) {
            add_residual(px, &strip[r], max);
        }
    }
}

/// [`add_inverse_2d_narrow`] for `W` by `H` blocks of 8 to 16 samples whose row shift is `SHIFT`,
/// with one row of coefficients and a DCT down the columns, or one column and a DCT across the
/// rows: as in [`add_inverse_2d`], every row or column of the residual is then the same, and one
/// 1D transform gives it.
#[inline(never)]
fn add_inverse_line<const W: usize, const H: usize, const SHIFT: u32, S: Sample>(
    coefs: &mut [i16],
    (rows, cols): (usize, usize),
    tx_type: u8,
    out: Output<'_, S>,
) {
    const { assert!(W <= 16 && H <= 16) };
    let (row_kind, col_kind) = kinds(tx_type);
    let coefs: &mut [[i16; H]; W] = (coefs.in_chunks_mut().0)
        .first_chunk_mut()
        .expect("W columns");
    let rect = W == 2 * H || H == 2 * W;
    let dc = |v: i16| Value::mul(v, 2896, 0, 0);
    // `Round2( v, SHIFT )` without wider integers.
    let round = |v: i16| {
        if SHIFT == 0 {
            v
        } else {
            (v >> SHIFT) + (v >> (SHIFT - 1) & 1)
        }
    };
    let to_add = |v: i16| (v >> 4) + (v >> 3 & 1);
    // What is added to sample `k` of row `i`: `column[ i ] + row[ k ]`.
    let (mut column, mut row) = ([0; H], [0; W]);
    if rows == 1 && col_kind == Kind::Dct {
        let mut t: [[i16; 1]; W] = std::array::from_fn(|j| {
            let v = std::mem::take(&mut coefs[j][0]);
            [if rect { dc(v) } else { v }]
        });
        lanes(&mut t, row_kind, cols);
        row = t.map(|[v]| to_add(dc(round(v))));
        if out.flip_lr {
            row.reverse();
        }
    } else {
        let mut t: [[i16; 1]; H] = std::array::from_fn(|i| {
            let v = std::mem::take(&mut coefs[0][i]);
            [round(dc(if rect { dc(v) } else { v }))]
        });
        lanes(&mut t, col_kind, rows);
        column = t.map(|[v]| to_add(v));
        if out.flip_ud {
            column.reverse();
        }
    }
    let max = max_of::<S>(out.max);
    for (i, &c) in column.iter().enumerate() {
        let px: &mut [S; W] = (out.data[i * out.stride..].first_chunk_mut()).expect("W samples");
        let sum: [i16; W] = std::array::from_fn(|k| px[k].to_i16().saturating_add(c + row[k]));
        for (px, sum) in px.iter_mut().zip(sum) {
            *px = S::from_i16(sum.clamp(0, max));
        }
    }
}

/// Transforms `N` rows or columns at once.
#[allow(clippy::too_many_arguments)] // As [`inverse_2d_into`].
fn add_inverse_2d<const N: usize, S: Sample>(
    coefs: &mut [i16],
    (rows, cols): (usize, usize),
    log2w: u32,
    log2h: u32,
    tx_type: u8,
    row_shift: u32,
    out: Output<'_, S>,
    scratch: &mut Scratch,
) {
    // `Round2( v, n )` without wider integers.
    let round = |v: i16, n: u32| (v >> n) + (v >> n.saturating_sub(1) & i16::from(n > 0));
    let (w, h) = (1usize << log2w, 1usize << log2h);
    let th = h.min(32);
    let (row_kind, col_kind) = kinds(tx_type);
    let (strips, t) = scratch.split_at_mut(64 * 64);
    let t = &mut t.in_chunks_mut::<N>().0[..w];
    // The block as strips of `N` columns, which the column transforms change in place.
    let strips = &mut strips.in_chunks_mut::<N>().0[..w * h / N];
    // AV1's DCT of `[v, 0, 0, ...]` is `Round2( v * 2896, 12 )` everywhere, so with one row or
    // one column of coefficients and a DCT across it, every row or column of the residual is the
    // same: one 1D transform gives it.
    let dc = |v: i16| Value::mul(v, 2896, 0, 0);
    let to_add = |v: i16| (v >> 4) + (v >> 3 & 1);
    if rows == 1 && col_kind == Kind::Dct {
        for (t, column) in t[..cols].iter_mut().zip(coefs.chunks_exact_mut(th)) {
            t.copy_from_slice(&column[..N]);
            column[..N].fill(0);
        }
        if log2w.abs_diff(log2h) == 1 {
            for v in &mut t[..cols] {
                *v = v.map(dc);
            }
        }
        transform_1d_8bit::<N>(t, row_kind, log2w, cols);
        let mut row = [0; 64];
        for (r, t) in row.iter_mut().zip(&*t) {
            *r = to_add(dc(round(t[0], row_shift)));
        }
        if out.flip_lr {
            row[..w].reverse();
        }
        add_row_narrow(out.data, out.stride, log2w, h, &row, out.max);
        return;
    }
    if cols == 1 && row_kind == Kind::Dct {
        // One strip, all of whose columns are the same.
        let strip = &mut strips[..h];
        let rect = log2w.abs_diff(log2h) == 1;
        for (s, v) in strip.iter_mut().zip(&mut coefs[..rows]) {
            let v = std::mem::take(v);
            *s = [round(dc(if rect { dc(v) } else { v }), row_shift); N];
        }
        transform_1d_8bit::<N>(strip, col_kind, log2h, rows);
        let mut column = [0; 64];
        for (c, s) in column.iter_mut().zip(&*strip) {
            *c = to_add(s[0]);
        }
        if out.flip_ud {
            column[..h].reverse();
        }
        add_column_narrow(out.data, out.stride, log2w, &column[..h], out.max);
        return;
    }
    let (used, rows) = (rows, rows.next_multiple_of(N));
    for i in (0..rows).step_by(N) {
        let t_used = &mut t[..cols];
        for (t, column) in t_used.iter_mut().zip(coefs.chunks_exact_mut(th)) {
            let column = &mut column[i..i + N];
            t.copy_from_slice(column);
            column.fill(0);
        }
        if log2w.abs_diff(log2h) == 1 {
            for v in t_used {
                *v = v.map(|v| Value::mul(v, 2896, 0, 0));
            }
        }
        transform_1d_8bit::<N>(t, row_kind, log2w, cols);
        for (strip, t) in strips.chunks_exact_mut(h).zip(t.in_chunks::<N>().0) {
            let strip = strip[i..].first_chunk_mut().expect("N samples");
            transpose16(t, strip, |v| round(v, row_shift));
        }
    }
    for strip in strips.chunks_exact_mut(h) {
        transform_1d_8bit::<N>(strip, col_kind, log2h, used);
        if out.flip_ud {
            strip.reverse();
        }
    }
    let max = max_of::<S>(out.max);
    if out.flip_lr {
        for (j, strip) in strips.chunks_exact(h).enumerate() {
            let data = &mut out.data[w - N - j * N..];
            add_strip(strip, data, out.stride, max, |v| {
                std::array::from_fn(|k| v[N - 1 - k])
            });
        }
        return;
    }
    let (data, stride) = (out.data, out.stride);
    match w / N {
        1 => add_strips::<N, 1, S>(strips, h, data, stride, max),
        2 => add_strips::<N, 2, S>(strips, h, data, stride, max),
        4 => add_strips::<N, 4, S>(strips, h, data, stride, max),
        _ => add_strips::<N, 8, S>(strips, h, data, stride, max),
    }
}

/// Adds `Round2( v, 4 )` to `px`. `v` is not copied: 4 samples would go through an integer register,
/// out of which compilers take them one by one.
#[inline(always)]
fn add_residual<const N: usize, S: Sample>(px: &mut [S; N], v: &[i16; N], max: i16) {
    let sum: [i16; N] = std::array::from_fn(|k| {
        let v = (v[k] >> 4) + (v[k] >> 3 & 1);
        px[k].to_i16().saturating_add(v)
    });
    for (px, sum) in px.iter_mut().zip(sum) {
        *px = S::from_i16(sum.clamp(0, max));
    }
}

/// Adds `STRIPS` strips of `h` rows, side by side in `strips`, to the rows of `data` as
/// [`add_strip`] adds them: a whole row at a time, so the loop and its bookkeeping run once per
/// row and not once per row of each strip.
#[inline(always)]
fn add_strips<const N: usize, const STRIPS: usize, S: Sample>(
    strips: &[[i16; N]],
    h: usize,
    data: &mut [S],
    stride: usize,
    max: i16,
) {
    let strips: [&[[i16; N]]; STRIPS] = std::array::from_fn(|j| &strips[j * h..][..h]);
    for r in 0..h {
        let row = &mut data[r * stride..][..N * STRIPS];
        for (px, strip) in row.in_chunks_mut::<N>().0.iter_mut().zip(strips) {
            add_residual(px, &strip[r], max);
        }
    }
}

/// Adds the rows of `strip`, rounded and changed by `flip`, to those of `data`.
#[inline(always)]
fn add_strip<const N: usize, S: Sample>(
    strip: &[[i16; N]],
    data: &mut [S],
    stride: usize,
    max: i16,
    flip: impl Fn([i16; N]) -> [i16; N],
) {
    for (px, v) in data.chunks_mut(stride).zip(strip) {
        let px: &mut [S; N] = px.first_chunk_mut().expect("N samples");
        // One array per step: a single loop is only half vectorized.
        let v = flip(v.map(|v| (v >> 4) + (v >> 3 & 1)));
        let sum: [i16; N] = std::array::from_fn(|k| px[k].to_i16().saturating_add(v[k]));
        for (px, sum) in px.iter_mut().zip(sum) {
            *px = S::from_i16(sum.clamp(0, max));
        }
    }
}

/// Calls `$rows::<W, S>( $args )` for the `1 << $log2w` samples of the width of a block, so that its
/// rows are changed in vectors as wide as they are.
macro_rules! for_width {
    ($log2w:expr, $rows:ident($($args:expr),*)) => {
        match $log2w {
            2 => $rows::<4, S>($($args),*),
            3 => $rows::<8, S>($($args),*),
            4 => $rows::<16, S>($($args),*),
            5 => $rows::<32, S>($($args),*),
            _ => $rows::<64, S>($($args),*),
        }
    };
}

/// Adds `row` to the `h` rows of a block `1 << log2w` samples wide, as [`add_strip`] adds. `row`
/// has at least that many values.
pub(crate) fn add_row_narrow<S: Sample>(
    data: &mut [S],
    stride: usize,
    log2w: u32,
    h: usize,
    row: &[i16],
    max: i16,
) {
    fn rows<const W: usize, S: Sample>(
        data: &mut [S],
        stride: usize,
        h: usize,
        row: &[i16],
        max: i16,
    ) {
        // What rises and what falls, for the samples to stay in lanes of their own size.
        let (mut rise, mut fall) = ([S::ZERO; W], [S::ZERO; W]);
        for ((rise, fall), &v) in rise.iter_mut().zip(&mut fall).zip(&row[..W]) {
            *rise = S::from_i16(v.clamp(0, max));
            *fall = S::from_i16(v.saturating_neg().clamp(0, max));
        }
        let max = S::from_i16(max);
        for px in data.chunks_mut(stride).take(h) {
            let px: &mut [S; W] = px.first_chunk_mut().expect("W samples");
            for k in 0..W {
                px[k] = px[k]
                    .saturating_add(rise[k])
                    .min(max)
                    .saturating_sub(fall[k]);
            }
        }
    }
    let max = max_of::<S>(max);
    for_width!(log2w, rows(data, stride, h, row, max));
}

/// Adds `column[ i ]` to the samples of row `i` of a block `1 << log2w` samples wide and
/// `column.len()` rows high, as [`add_strip`] adds.
fn add_column_narrow<S: Sample>(
    data: &mut [S],
    stride: usize,
    log2w: u32,
    column: &[i16],
    max: i16,
) {
    fn rows<const W: usize, S: Sample>(data: &mut [S], stride: usize, column: &[i16], max: i16) {
        for (px, &c) in data.chunks_mut(stride).zip(column) {
            let px: &mut [S; W] = px.first_chunk_mut().expect("W samples");
            let sum: [i16; W] = std::array::from_fn(|k| px[k].to_i16().saturating_add(c));
            for (px, sum) in px.iter_mut().zip(sum) {
                *px = S::from_i16(sum.clamp(0, max));
            }
        }
    }
    let max = max_of::<S>(max);
    for_width!(log2w, rows(data, stride, column, max));
}

/// The 2D inverse transform process: `dequant` holds the `min(32, w)` by `min(32, h)` dequantized
/// coefficients row by row, zero from row `rows` on, the result is the `w` by `h` residual.
#[allow(clippy::too_many_arguments)]
pub fn inverse_2d_into(
    dequant: &[i32],
    rows: usize,
    log2w: u32,
    log2h: u32,
    tx_type: u8,
    lossless: bool,
    row_shift: u32,
    bit_depth: u32,
    residual: &mut [i32],
) {
    let (w, h) = (1usize << log2w, 1usize << log2h);
    let tw = w.min(32);
    let row_range = bit_depth + 8;
    let col_range = (bit_depth + 6).max(16);
    let (row_kind, col_kind) = kinds(tx_type);
    let residual = &mut residual[..w * h];
    if lossless {
        let mut t: [i32; 16] = dequant[..16].try_into().unwrap();
        for row in t.chunks_exact_mut(4) {
            wht(row, 2);
        }
        for j in 0..4 {
            let mut col = [t[j], t[4 + j], t[8 + j], t[12 + j]];
            wht(&mut col, 0);
            for (i, v) in col.into_iter().enumerate() {
                residual[i * 4 + j] = v;
            }
        }
        return;
    }
    // Small blocks, the most common, do not pay for zeroing 64 rows.
    let (mut tiny, mut small, mut large);
    let t = if w.max(h) <= 8 {
        tiny = [[0; 4]; 8];
        &mut tiny[..]
    } else if w.max(h) <= 16 {
        small = [[0; 4]; 16];
        &mut small[..]
    } else {
        large = [[0; 4]; 64];
        &mut large[..]
    };
    let (lo, hi) = (-(1i32 << (col_range - 1)), (1i32 << (col_range - 1)) - 1);
    let (used, rows) = (rows, rows.next_multiple_of(4));
    for i in (0..rows).step_by(4) {
        for j in (0..tw).step_by(4) {
            let m = std::array::from_fn(|k| dequant[(i + k) * tw + j..][..4].try_into().unwrap());
            t[j..j + 4].copy_from_slice(&transpose(m));
        }
        if log2w.abs_diff(log2h) == 1 {
            for v in &mut t[..tw] {
                *v = v.map(|v| Value::<true>::mul(v, 2896, 0, 0));
            }
        }
        if bit_depth > 10 {
            transform_1d::<4, true, _>(&mut t[..w], row_kind, log2w, tw, row_range);
        } else {
            transform_1d::<4, false, _>(&mut t[..w], row_kind, log2w, tw, row_range);
        }
        for j in (0..w).step_by(4) {
            let m = transpose([t[j], t[j + 1], t[j + 2], t[j + 3]]);
            for (k, row) in m.into_iter().enumerate() {
                let row = row.map(|v| round2(v, row_shift).max(lo).min(hi));
                residual[(i + k) * w + j..][..4].copy_from_slice(&row);
            }
        }
    }
    for j in (0..w).step_by(4) {
        let col = &mut t[..h];
        for (v, row) in col[..rows].iter_mut().zip(residual.chunks_exact(w)) {
            *v = row[j..j + 4].try_into().unwrap();
        }
        transform_1d::<4, false, _>(col, col_kind, log2h, used, col_range);
        for (v, row) in col.iter().zip(residual.chunks_exact_mut(w)) {
            row[j..j + 4].copy_from_slice(&v.map(|v| round2(v, 4)));
        }
    }
}

/// [`inverse_2d_into`] for 10-bit pictures, without the lossless transform, adding the residual
/// to `out`. The rows take 32 bits, but the columns have 16 (`colRange`), as in 8-bit pictures:
/// they go through the 16-bit column transforms of [`add_inverse_2d_narrow`], 8 at once.
#[allow(clippy::too_many_arguments)] // As [`inverse_2d_into`].
pub(crate) fn add_inverse_2d_10bit<S: Sample>(
    dequant: &[i32],
    rows: usize,
    log2w: u32,
    log2h: u32,
    tx_type: u8,
    row_shift: u32,
    out: Output<'_, S>,
    scratch: &mut Scratch,
) {
    if log2w == 2 {
        add_inverse_2d_10bit_n::<4, S>(
            dequant, rows, log2w, log2h, tx_type, row_shift, out, scratch,
        );
    } else {
        add_inverse_2d_10bit_n::<8, S>(
            dequant, rows, log2w, log2h, tx_type, row_shift, out, scratch,
        );
    }
}

/// [`add_inverse_2d_10bit`] with columns in strips of `N`.
#[allow(clippy::too_many_arguments)] // As [`inverse_2d_into`].
#[inline(never)]
fn add_inverse_2d_10bit_n<const N: usize, S: Sample>(
    dequant: &[i32],
    rows: usize,
    log2w: u32,
    log2h: u32,
    tx_type: u8,
    row_shift: u32,
    out: Output<'_, S>,
    scratch: &mut Scratch,
) {
    let (w, h) = (1usize << log2w, 1usize << log2h);
    let tw = w.min(32);
    let (row_kind, col_kind) = kinds(tx_type);
    let (strips, _) = scratch.split_at_mut(64 * 64);
    // Strip `j` holds columns `j * N` to `j * N + N - 1`, row by row.
    let strips = &mut strips.in_chunks_mut::<N>().0[..w * h / N];
    let (used, rows) = (rows, rows.next_multiple_of(4));
    let mut t = [[0i32; 4]; 64];
    for i in (0..rows).step_by(4) {
        for j in (0..tw).step_by(4) {
            let m = std::array::from_fn(|k| dequant[(i + k) * tw + j..][..4].try_into().unwrap());
            t[j..j + 4].copy_from_slice(&transpose(m));
        }
        if log2w.abs_diff(log2h) == 1 {
            for v in &mut t[..tw] {
                *v = v.map(|v| Value::<false>::mul(v, 2896, 0, 0));
            }
        }
        transform_1d::<4, false, _>(&mut t[..w], row_kind, log2w, tw, 18);
        for (strip, t) in strips.chunks_exact_mut(h).zip(t[..w].in_chunks::<N>().0) {
            for k in 0..4 {
                // Round2() then the clamp to 16 bits of the spec.
                strip[i + k] = std::array::from_fn(|c| {
                    round2(t[c][k], row_shift).clamp(i16::MIN.into(), i16::MAX.into()) as i16
                });
            }
        }
    }
    for strip in strips.chunks_exact_mut(h) {
        // Values from `used` on are zero: the transform clears those it reads.
        transform_1d_8bit::<N>(strip, col_kind, log2h, used);
        if out.flip_ud {
            strip.reverse();
        }
    }
    let add = |px: &mut [S; N], v: [i16; N]| {
        let sum: [i16; N] = std::array::from_fn(|k| {
            (px[k].to_i16() + (v[k] >> 4) + (v[k] >> 3 & 1)).clamp(0, 1023)
        });
        for (px, sum) in px.iter_mut().zip(sum) {
            *px = S::from_i16(sum);
        }
    };
    let rows = out.data.chunks_mut(out.stride).take(h).enumerate();
    // The flip outside the loops, which then vectorize.
    if out.flip_lr {
        for (r, px) in rows {
            for (j, px) in px[..w].in_chunks_mut::<N>().0.iter_mut().enumerate() {
                let mut v = strips[(w / N - 1 - j) * h + r];
                v.reverse();
                add(px, v);
            }
        }
    } else {
        for (r, px) in rows {
            for (j, px) in px[..w].in_chunks_mut::<N>().0.iter_mut().enumerate() {
                add(px, strips[j * h + r]);
            }
        }
    }
}

#[cfg(test)]
pub fn inverse_2d(
    dequant: &[i32],
    log2w: u32,
    log2h: u32,
    tx_type: u8,
    lossless: bool,
    row_shift: u32,
    bit_depth: u32,
) -> Vec<i32> {
    let (w, h) = (1usize << log2w, 1usize << log2h);
    let mut residual = vec![0i32; w * h];
    inverse_2d_into(
        dequant,
        h.min(32),
        log2w,
        log2h,
        tx_type,
        lossless,
        row_shift,
        bit_depth,
        &mut residual,
    );
    residual
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Floating-point inverse DCT-II, scaled as AV1's: `X[0]` weight 1/√2.
    fn reference_idct(input: &[f64]) -> Vec<f64> {
        let n = input.len();
        (0..n)
            .map(|x| {
                input
                    .iter()
                    .enumerate()
                    .map(|(k, &c)| {
                        let scale = if k == 0 {
                            std::f64::consts::FRAC_1_SQRT_2
                        } else {
                            1.0
                        };
                        scale
                            * c
                            * (std::f64::consts::PI * (2 * x + 1) as f64 * k as f64
                                / (2 * n) as f64)
                                .cos()
                    })
                    .sum::<f64>()
            })
            .collect()
    }

    #[test]
    fn dct_matches_the_continuous_transform() {
        for n in 2..=6 {
            let len = 1usize << n;
            // At most 32 are not zero.
            let input: Vec<i32> = (0..len)
                .map(|i| {
                    if i < 32 {
                        ((i * 37 + 11) % 200) as i32 * 8 - 800
                    } else {
                        0
                    }
                })
                .collect();
            let mut t: Vec<[i32; 4]> = input.iter().map(|&v| [v; 4]).collect();
            transform_1d::<4, true, _>(&mut t, Kind::Dct, n, len.min(32), 24);
            let expected = reference_idct(&input.iter().map(|&v| f64::from(v)).collect::<Vec<_>>());
            for (i, (&[got, ..], want)) in t.iter().zip(expected).enumerate() {
                // Each of the n stages rounds once.
                assert!(
                    (f64::from(got) - want).abs() <= f64::from(n),
                    "n={n} i={i}: {got} vs {want}"
                );
            }
        }
    }

    #[test]
    fn adst4_matches_the_continuous_transform() {
        // AV1's ADST4 is the DST-VII: out[x] = Σ in[k]·sin(π(2x+1)(k+1)/9)·√(4/9)·√2 / √2.
        let input = [400, -300, 200, -100];
        let mut t = input;
        adst4::<false, _>(&mut t);
        for (x, &got) in t.iter().enumerate() {
            let want: f64 = input
                .iter()
                .enumerate()
                .map(|(k, &c)| {
                    f64::from(c)
                        * (std::f64::consts::PI * ((x + 1) * (2 * k + 1)) as f64 / 9.0).sin()
                        * (8.0f64 / 9.0).sqrt()
                        * std::f64::consts::FRAC_1_SQRT_2
                        * 2.0f64.sqrt()
                })
                .sum();
            assert!(
                (f64::from(got) - want).abs() < 2.0,
                "x={x}: {got} vs {want}"
            );
        }
    }

    #[test]
    fn adst_is_orthogonal() {
        // Energy is kept up to the transform's scale: √(N/2) for AV1's integer ADSTs.
        for n in 3..=4u32 {
            let len = 1usize << n;
            for k in 0..len {
                let mut t = vec![[0; 4]; len];
                t[k] = [4096; 4];
                transform_1d::<4, true, _>(&mut t, Kind::Adst, n, len, 24);
                let energy: f64 = t.iter().map(|v| f64::from(v[0]).powi(2)).sum();
                let want = 4096f64.powi(2) * len as f64 / 2.0;
                assert!(
                    (energy / want - 1.0).abs() < 0.01,
                    "n={n} k={k}: {energy} vs {want}"
                );
            }
        }
    }

    #[test]
    fn dc_only_blocks_are_flat() {
        for (log2w, log2h, shift) in [
            (2, 2, 0),
            (3, 3, 1),
            (4, 4, 2),
            (5, 5, 2),
            (6, 6, 2),
            (3, 4, 1),
        ] {
            let tw = 1usize << log2w.min(5);
            let th = 1usize << log2h.min(5);
            let mut dequant = vec![0; tw * th];
            dequant[0] = 1024;
            let res = inverse_2d(&dequant, log2w, log2h, DCT_DCT, false, shift, 8);
            assert!(res.iter().all(|&v| v == res[0]), "{log2w}x{log2h}: {res:?}");
            assert!(res[0] > 0);
        }
    }

    #[test]
    fn walsh_hadamard_round_trips() {
        // Lossless: forward WHT (libaom's av1_fwht4x4) of a residual, then the inverse.
        let block = [[3, -1, 0, 2], [0, 5, -4, 1], [7, 0, 0, -2], [1, 1, 1, 1]];
        let coeffs = fwht4x4(&block);
        let res = inverse_2d(&coeffs, 2, 2, DCT_DCT, true, 0, 8);
        for i in 0..4 {
            for j in 0..4 {
                assert_eq!(res[i * 4 + j], block[i][j], "({i}, {j})");
            }
        }
    }

    /// libaom's `av1_fwht4x4_c` with the AV1 `UNIT_QUANT_SHIFT` of 2.
    fn fwht4x4(input: &[[i32; 4]; 4]) -> Vec<i32> {
        let mut tmp = [[0i32; 4]; 4];
        let mut out = vec![0i32; 16];
        for i in 0..4 {
            let (mut a1, mut b1, mut c1, mut d1) =
                (input[0][i], input[1][i], input[2][i], input[3][i]);
            a1 += b1;
            d1 -= c1;
            let e1 = (a1 - d1) >> 1;
            b1 = e1 - b1;
            c1 = e1 - c1;
            a1 -= c1;
            d1 += b1;
            tmp[0][i] = a1;
            tmp[1][i] = c1;
            tmp[2][i] = d1;
            tmp[3][i] = b1;
        }
        for i in 0..4 {
            let (mut a1, mut b1, mut c1, mut d1) = (tmp[i][0], tmp[i][1], tmp[i][2], tmp[i][3]);
            a1 += b1;
            d1 -= c1;
            let e1 = (a1 - d1) >> 1;
            b1 = e1 - b1;
            c1 = e1 - c1;
            a1 -= c1;
            d1 += b1;
            out[i * 4] = a1 * 4;
            out[i * 4 + 1] = c1 * 4;
            out[i * 4 + 2] = d1 * 4;
            out[i * 4 + 3] = b1 * 4;
        }
        out
    }

    /// One row or one column of coefficients: the shortcut against the full transforms, which
    /// claiming one more row or column of zeros forces.
    #[test]
    fn one_row_or_column_matches_the_full_transforms() {
        use crate::spec_tables::{TRANSFORM_ROW_SHIFT, TX_HEIGHT_LOG2, TX_WIDTH_LOG2};
        let mut seed = 7u32;
        let mut random = |n: u32| {
            seed = seed.wrapping_mul(1_103_515_245).wrapping_add(12345);
            (seed >> 8) % n
        };
        let mut scratch = [0; SCRATCH];
        let mut cases = 0;
        for tx in 0..TX_WIDTH_LOG2.len() {
            let (log2w, log2h) = (u32::from(TX_WIDTH_LOG2[tx]), u32::from(TX_HEIGHT_LOG2[tx]));
            let (w, h) = (1usize << log2w, 1usize << log2h);
            let (tw, th) = (w.min(32), h.min(32));
            for tx_type in 0..16 {
                if w.max(h) > 16 && tx_type != DCT_DCT && (tx_type != IDTX || w.max(h) > 32) {
                    continue;
                }
                for (round, one_row) in (0..24).map(|i| (i, i % 2 == 0)) {
                    let (rows, cols) = if one_row {
                        (1, 1 + random(tw as u32) as usize)
                    } else {
                        (1 + random(th as u32) as usize, 1)
                    };
                    let cols = cols.next_power_of_two();
                    let mut coefs = vec![0i16; tw * th];
                    for i in 0..rows {
                        for j in 0..cols {
                            // Extremes in the first rounds, as large as 16 bits allow.
                            coefs[j * th + i] = match (round, random(4)) {
                                (..8, 0) => i16::MIN,
                                (..8, 1) => i16::MAX,
                                (..8, _) => random(65536) as i16,
                                (_, 0) => 0,
                                _ => random(4000) as i16 - 2000,
                            };
                        }
                    }
                    let row_shift = u32::from(TRANSFORM_ROW_SHIFT[tx]);
                    let (flip_ud, flip_lr) = (random(2) == 1, random(2) == 1);
                    let before: Vec<u8> = (0..w * h).map(|_| random(256) as u8).collect();
                    let [fast, full] = [
                        (rows, cols),
                        (rows + one_row as usize, cols + !one_row as usize),
                    ]
                    .map(|shape| {
                        let mut c = coefs.clone();
                        let mut out = before.clone();
                        let to = Output {
                            data: &mut out,
                            stride: w,
                            flip_ud,
                            flip_lr,
                            max: 255,
                        };
                        add_inverse_2d_narrow(
                            &mut c,
                            shape,
                            log2w,
                            log2h,
                            tx_type,
                            row_shift,
                            to,
                            &mut scratch,
                        );
                        assert!(c.iter().all(|&c| c == 0), "{w}x{h} type {tx_type}");
                        out
                    });
                    assert_eq!(fast, full, "{w}x{h} type {tx_type} rows {rows} cols {cols}");
                    cases += 1;
                }
            }
        }
        assert!(cases > 2000, "{cases}");
    }

    /// [`add_row_narrow`] and [`add_column_narrow`] against [`add_strip`], at every width.
    #[test]
    fn rows_add_as_strips_do() {
        for log2w in 2..=6 {
            let w = 1usize << log2w;
            let stride = w + 3;
            for (dc, base) in [(-2048i16, 255u8), (2047, 0), (-1, 1), (1, 254), (300, 100)] {
                let before: Vec<u8> = (0..stride * 5)
                    .map(|i| base.wrapping_add(i as u8))
                    .collect();
                let mut by_rows = before.clone();
                add_row_narrow(&mut by_rows, stride, log2w, 5, &[dc; 64], 255);
                let mut by_columns = before.clone();
                add_column_narrow(&mut by_columns, stride, log2w, &[dc; 5], 255);
                let mut by_strips = before.clone();
                // `add_strip` rounds by 4 bits first.
                let strip = [[dc << 4; 4]; 5];
                for j in (0..w).step_by(4) {
                    add_strip(&strip, &mut by_strips[j..], stride, 255, |v| v);
                }
                assert_eq!(by_rows, by_strips, "{w} {dc}");
                assert_eq!(by_columns, by_strips, "{w} {dc}");
            }
        }
    }

    /// Whole rows of strips add what the strips add one by one, and nothing past the block.
    #[test]
    fn strips_add_by_rows_as_one_by_one() {
        fn check<const N: usize, const STRIPS: usize>(random: &mut impl FnMut() -> u32) {
            for h in [4, 8, 16, 32, 64] {
                let stride = N * STRIPS + 5;
                // Often the extremes, where the rounding or the sum could overflow.
                let value = |r: u32| match r % 4 {
                    0 => i16::MIN,
                    1 => i16::MAX,
                    _ => (r >> 2) as i16,
                };
                let strips: Vec<[i16; N]> = (0..STRIPS * h)
                    .map(|_| std::array::from_fn(|_| value(random())))
                    .collect();
                let before: Vec<u8> = (0..stride * h).map(|_| random() as u8).collect();
                let mut one_by_one = before.clone();
                for (j, strip) in strips.chunks_exact(h).enumerate() {
                    add_strip(strip, &mut one_by_one[j * N..], stride, 255, |v| v);
                }
                let mut by_rows = before.clone();
                add_strips::<N, STRIPS, u8>(&strips, h, &mut by_rows, stride, 255);
                assert_eq!(by_rows, one_by_one, "{N} {STRIPS} {h}");
                assert_ne!(by_rows, before, "{N} {STRIPS} {h}");
            }
        }
        let mut seed = 3u32;
        let mut random = || {
            seed = seed.wrapping_mul(1_103_515_245).wrapping_add(12345);
            seed >> 8
        };
        check::<4, 1>(&mut random);
        check::<4, 2>(&mut random);
        check::<4, 4>(&mut random);
        check::<8, 1>(&mut random);
        check::<8, 2>(&mut random);
        check::<8, 4>(&mut random);
        check::<8, 8>(&mut random);
    }

    std::thread_local! {
        /// The largest value that a transform of [`Gain`] made.
        static LARGEST: std::cell::Cell<f64> = const { std::cell::Cell::new(0.0) };
    }

    /// A value without roundings nor limits, whose largest one is kept.
    #[derive(Clone, Copy)]
    struct Gain(f64);

    impl Gain {
        fn new(v: f64) -> Self {
            LARGEST.set(LARGEST.get().max(v.abs()));
            Self(v)
        }
    }

    impl Value<false> for Gain {
        const ZERO: Self = Self(0.0);
        fn mul(a: Self, c: i32, b: Self, s: i32) -> Self {
            Self::new((a.0 * f64::from(c) + b.0 * f64::from(s)) / 4096.0)
        }
        fn hadamard(a: Self, b: Self, _: u32) -> (Self, Self) {
            (Self::new(a.0 + b.0), Self::new(a.0 - b.0))
        }
        fn neg(self) -> Self {
            Self(-self.0)
        }
        fn double(self) -> Self {
            Self::new(self.0 * 2.0)
        }
        fn mul4(v: [Self; 4], m: [i32; 4]) -> Self {
            Self::new((0..4).map(|i| v[i].0 * f64::from(m[i])).sum::<f64>() / 4096.0)
        }
    }

    /// Each value of a transform is a sum of the inputs times constants: the largest constant,
    /// found with one input at a time, bounds it from the sum of the absolute inputs.
    #[test]
    fn transforms_do_not_amplify_a_sum() {
        for (kind, sizes) in [
            (Kind::Dct, 2..=6),
            (Kind::Adst, 2..=4),
            (Kind::Identity, 2..=5),
        ] {
            for n in sizes {
                LARGEST.set(0.0);
                for k in 0..(1 << n).min(32) {
                    let mut t = [[Gain(0.0)]; 64];
                    t[k][0] = Gain(1.0);
                    transform_1d::<1, false, Gain>(&mut t, kind, n, 1 << n.min(5), 16);
                }
                let most = if kind == Kind::Identity { 4.0 } else { 1.0 };
                assert!(LARGEST.get() <= most, "{n}: {}", LARGEST.get());
            }
        }
    }

    /// The 16-bit transforms against the 32-bit ones, for every size and type.
    #[test]
    fn eight_bit_pictures_get_the_same_residual() {
        use crate::predict::Sample;
        use crate::spec_tables::{TRANSFORM_ROW_SHIFT, TX_HEIGHT_LOG2, TX_WIDTH_LOG2};
        let mut seed = 1u32;
        let mut random = |n: u32| {
            seed = seed.wrapping_mul(1_103_515_245).wrapping_add(12345);
            (seed >> 16) % n
        };
        let mut scratch = [0; SCRATCH];
        for tx in 0..TX_WIDTH_LOG2.len() {
            let (log2w, log2h) = (u32::from(TX_WIDTH_LOG2[tx]), u32::from(TX_HEIGHT_LOG2[tx]));
            let (w, h) = (1usize << log2w, 1usize << log2h);
            let (tw, th) = (w.min(32), h.min(32));
            let row_shift = u32::from(TRANSFORM_ROW_SHIFT[tx]);
            for tx_type in 0..16 {
                if w.max(h) > 16 && tx_type != DCT_DCT && (tx_type != IDTX || w.max(h) > 32) {
                    continue;
                }
                let rows = 1 + random(th as u32) as usize;
                let cols = 1 + random(tw as u32) as usize;
                let mut dequant = vec![0i32; tw * th];
                let mut coefs = vec![0i16; tw * th];
                for _ in 0..cols * rows / 4 + 1 {
                    let (i, j) = (random(rows as u32) as usize, random(cols as u32) as usize);
                    let v = random(2000) as i32 - 1000;
                    dequant[i * tw + j] = v;
                    coefs[j * th + i] = v as i16;
                }
                let mut residual = vec![0; w * h];
                inverse_2d_into(
                    &dequant,
                    rows,
                    log2w,
                    log2h,
                    tx_type,
                    false,
                    row_shift,
                    8,
                    &mut residual,
                );
                let (flip_ud, flip_lr) = (random(2) == 1, random(2) == 1);
                let before: Vec<u8> = (0..w * h).map(|_| random(256) as u8).collect();
                let mut after = before.clone();
                let out = Output {
                    data: &mut after,
                    stride: w,
                    flip_ud,
                    flip_lr,
                    max: 255,
                };
                add_inverse_2d_narrow(
                    &mut coefs,
                    (rows, cols),
                    log2w,
                    log2h,
                    tx_type,
                    row_shift,
                    out,
                    &mut scratch,
                );
                for (at, &got) in after.iter().enumerate() {
                    let (y, x) = (at / w, at % w);
                    let i = if flip_ud { h - 1 - y } else { y };
                    let j = if flip_lr { w - 1 - x } else { x };
                    let want = (before[at].to_i32() + residual[i * w + j]).clamp(0, 255);
                    assert_eq!(got.to_i32(), want, "{w}x{h} type {tx_type} at {x}, {y}");
                }
                assert!(coefs.iter().all(|&c| c == 0), "{w}x{h} type {tx_type}");
            }
        }
    }

    /// [`add_inverse_2d_10bit`] against the 32-bit transforms, for every size and type, flipped
    /// or not, with coefficients up to 10-bit sizes.
    #[test]
    fn ten_bit_pictures_get_the_same_residual() {
        use crate::spec_tables::{TRANSFORM_ROW_SHIFT, TX_HEIGHT_LOG2, TX_WIDTH_LOG2};
        let mut seed = 2u32;
        let mut random = |n: u32| {
            seed = seed.wrapping_mul(1_103_515_245).wrapping_add(12345);
            (seed >> 16) % n
        };
        let mut scratch = [0; SCRATCH];
        for tx in 0..TX_WIDTH_LOG2.len() {
            let (log2w, log2h) = (u32::from(TX_WIDTH_LOG2[tx]), u32::from(TX_HEIGHT_LOG2[tx]));
            let (w, h) = (1usize << log2w, 1usize << log2h);
            let (tw, th) = (w.min(32), h.min(32));
            let row_shift = u32::from(TRANSFORM_ROW_SHIFT[tx]);
            for tx_type in 0..16 {
                if w.max(h) > 16 && tx_type != DCT_DCT && (tx_type != IDTX || w.max(h) > 32) {
                    continue;
                }
                for round in 0..4 {
                    let rows = 1 + random(th as u32) as usize;
                    let cols = 1 + random(tw as u32) as usize;
                    let mut dequant = vec![0i32; tw * th];
                    for _ in 0..cols * rows / 4 + 1 {
                        let (i, j) = (random(rows as u32) as usize, random(cols as u32) as usize);
                        dequant[i * tw + j] = random(8000) as i32 - 4000;
                    }
                    let mut residual = vec![0; w * h];
                    inverse_2d_into(
                        &dequant,
                        rows,
                        log2w,
                        log2h,
                        tx_type,
                        false,
                        row_shift,
                        10,
                        &mut residual,
                    );
                    let (flip_ud, flip_lr) = (round & 1 == 1, round & 2 == 2);
                    let before: Vec<u16> = (0..w * h).map(|_| random(1024) as u16).collect();
                    let mut after = before.clone();
                    let out = Output {
                        data: &mut after,
                        stride: w,
                        flip_ud,
                        flip_lr,
                        max: 1023,
                    };
                    add_inverse_2d_10bit(
                        &dequant,
                        rows,
                        log2w,
                        log2h,
                        tx_type,
                        row_shift,
                        out,
                        &mut scratch,
                    );
                    for (at, &got) in after.iter().enumerate() {
                        let (y, x) = (at / w, at % w);
                        let i = if flip_ud { h - 1 - y } else { y };
                        let j = if flip_lr { w - 1 - x } else { x };
                        let want = (i32::from(before[at]) + residual[i * w + j]).clamp(0, 1023);
                        assert_eq!(i32::from(got), want, "{w}x{h} type {tx_type} at {x}, {y}");
                    }
                }
            }
        }
    }

    /// The 16-bit transforms of 10-bit and 12-bit blocks whose coefficients add up to
    /// [`narrow_sum`], against the 32-bit ones, for every size and type.
    #[test]
    fn narrow_blocks_of_deep_pictures_get_the_same_residual() {
        use crate::spec_tables::{TRANSFORM_ROW_SHIFT, TX_HEIGHT_LOG2, TX_WIDTH_LOG2};
        let mut seed = 9u32;
        let mut random = |n: u32| {
            seed = seed.wrapping_mul(1_103_515_245).wrapping_add(12345);
            (seed >> 8) % n
        };
        let mut scratch = [0; SCRATCH];
        for tx in 0..TX_WIDTH_LOG2.len() {
            let (log2w, log2h) = (u32::from(TX_WIDTH_LOG2[tx]), u32::from(TX_HEIGHT_LOG2[tx]));
            let (w, h) = (1usize << log2w, 1usize << log2h);
            let (tw, th) = (w.min(32), h.min(32));
            let row_shift = u32::from(TRANSFORM_ROW_SHIFT[tx]);
            for tx_type in 0..16 {
                if w.max(h) > 16 && tx_type != DCT_DCT && (tx_type != IDTX || w.max(h) > 32) {
                    continue;
                }
                for round in 0..64 {
                    let bit_depth = 10 + round % 2 * 2;
                    let max = (1 << bit_depth) - 1;
                    let limit = |n: usize| {
                        if random(4) == 0 {
                            1
                        } else {
                            1 + random(n as u32)
                        }
                    };
                    let [rows, cols] = [th, tw].map(limit).map(|n| n as usize);
                    let (mut dequant, mut coefs) = (vec![0i32; tw * th], vec![0i16; tw * th]);
                    // The whole sum in 1 to 32 parts of any sign.
                    let mut left = narrow_sum(tx_type) as i32;
                    let parts = 1 << random(6);
                    for part in 0..parts {
                        let (i, j) = (random(rows as u32) as usize, random(cols as u32) as usize);
                        if dequant[i * tw + j] != 0 {
                            continue;
                        }
                        let v = if part == 0 {
                            left / parts
                        } else {
                            random(left as u32 / 2 + 1) as i32
                        };
                        let v = if parts == 1 { left } else { v };
                        left -= v;
                        let v = if random(2) == 0 { v } else { -v };
                        dequant[i * tw + j] = v;
                        coefs[j * th + i] = v as i16;
                    }
                    let mut residual = vec![0; w * h];
                    inverse_2d_into(
                        &dequant,
                        rows,
                        log2w,
                        log2h,
                        tx_type,
                        false,
                        row_shift,
                        bit_depth,
                        &mut residual,
                    );
                    let before: Vec<u16> = (0..w * h).map(|_| random(max + 1) as u16).collect();
                    let mut after = before.clone();
                    let out = Output {
                        data: &mut after,
                        stride: w,
                        flip_ud: false,
                        flip_lr: false,
                        max: max as i16,
                    };
                    add_inverse_2d_narrow(
                        &mut coefs,
                        (rows, cols),
                        log2w,
                        log2h,
                        tx_type,
                        row_shift,
                        out,
                        &mut scratch,
                    );
                    for (at, &got) in after.iter().enumerate() {
                        let want = (i32::from(before[at]) + residual[at]).clamp(0, max as i32);
                        assert_eq!(i32::from(got), want, "{w}x{h} type {tx_type} at {at}");
                    }
                }
            }
        }
    }

    /// [`add_inverse_small`] and [`add_inverse_line`], as [`add_inverse_2d_narrow`] picks them,
    /// against the general path, which they replace, for every size and type they take, with one
    /// row or one column of coefficients in half the rounds and extreme coefficients, where the
    /// 16-bit arithmetic wraps, in the others.
    #[test]
    fn small_blocks_match_the_general_path() {
        fn check<const W: usize, const H: usize, const L: usize, const SHIFT: u32>(
            random: &mut impl FnMut(u32) -> u32,
        ) {
            let mut scratch = [0; SCRATCH];
            let stride = W + 3;
            for tx_type in 0..16 {
                for round in 0..96 {
                    let rows = if round % 4 == 1 {
                        1
                    } else {
                        1 + random(H as u32) as usize
                    };
                    let cols = if round % 4 == 3 {
                        1
                    } else {
                        1 + random(W as u32) as usize
                    };
                    let mut coefs = vec![0i16; W * H];
                    for j in 0..cols {
                        for i in 0..rows {
                            coefs[j * H + i] = match (round % 2, random(4)) {
                                (0, 0) => i16::MIN,
                                (0, 1) => i16::MAX,
                                (0, _) => random(65536) as i16,
                                (_, 0) => 0,
                                _ => random(4000) as i16 - 2000,
                            };
                        }
                    }
                    let (flip_ud, flip_lr) = (random(2) == 1, random(2) == 1);
                    let before: Vec<u8> = (0..stride * H).map(|_| random(256) as u8).collect();
                    let (mut fast, mut general) = (before.clone(), before.clone());
                    let mut c = coefs.clone();
                    let out = Output {
                        data: &mut fast,
                        stride,
                        flip_ud,
                        flip_lr,
                        max: 255,
                    };
                    let (log2w, log2h) = (W.ilog2(), H.ilog2());
                    let (rc, s) = ((rows, cols), &mut scratch);
                    add_inverse_2d_narrow(&mut c, rc, log2w, log2h, tx_type, SHIFT, out, s);
                    assert!(c.iter().all(|&c| c == 0), "{W}x{H} type {tx_type}");
                    let out = Output {
                        data: &mut general,
                        stride,
                        flip_ud,
                        flip_lr,
                        max: 255,
                    };
                    add_inverse_2d::<L, u8>(&mut coefs, rc, log2w, log2h, tx_type, SHIFT, out, s);
                    let what = format!("{W}x{H} type {tx_type} rows {rows} cols {cols} {round}");
                    assert_eq!(fast, general, "{what}");
                }
            }
        }
        let mut seed = 5u32;
        let mut random = |n: u32| {
            seed = seed.wrapping_mul(1_103_515_245).wrapping_add(12345);
            (seed >> 8) % n
        };
        check::<4, 4, 4, 0>(&mut random);
        check::<8, 8, 8, 1>(&mut random);
        check::<16, 16, 8, 2>(&mut random);
        check::<8, 16, 8, 1>(&mut random);
        check::<16, 8, 8, 1>(&mut random);
    }

    #[test]
    fn dct64_lanes_match_the_general_path() {
        fn check<const N: usize>(random: &mut impl FnMut(u32) -> u32) {
            for used in 1..=32 {
                for round in 0..8 {
                    let mut t = [[0i16; N]; 64];
                    for v in t.as_flattened_mut() {
                        // Values from `used` on are not read.
                        *v = match (round % 2, random(4)) {
                            (0, 0) => i16::MIN,
                            (0, 1) => i16::MAX,
                            (0, _) => random(65536) as i16,
                            _ => random(4000) as i16 - 2000,
                        };
                    }
                    let mut general = t;
                    transform_1d_8bit::<N>(&mut t, Kind::Dct, 6, used);
                    transform_1d::<N, false, i16>(&mut general, Kind::Dct, 6, used, 16);
                    assert_eq!(t, general, "{N} lanes, used {used}, round {round}");
                }
            }
        }
        let mut seed = 7u32;
        let mut random = |n: u32| {
            seed = seed.wrapping_mul(1_103_515_245).wrapping_add(12345);
            (seed >> 8) % n
        };
        check::<8>(&mut random);
        check::<4>(&mut random);
    }
}
