//! Whole numbers of any size, for the language's BigInt.
//!
//! Most BigInts in real scripts fit 64 bits, so those are kept inline and most
//! operations on them allocate nothing. Longer ones are a list of 32-bit limbs,
//! lowest first: the processor multiplies 32 by 32 bits in one step but has no
//! quick division of 64 bits, so division works with a precomputed reciprocal
//! instead.

use crate::atom::View;
use crate::number::{digit_value, radix_prefix, trim};
use std::cmp::Ordering;

/// The longest value allowed, in bits. The language lets an engine choose. These
/// are 300,000 decimal digits, and a value as long as that is still multiplied
/// and printed while one waits: nothing looks at the time in between.
pub const MAX_BITS: u64 = 1 << 20;

/// The result would need more than [`MAX_BITS`]; scripts see a `RangeError`.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct TooBig;

#[derive(Clone, PartialEq, Eq, Hash, Debug)]
enum Limbs {
    /// Anything below 2^64, always, so that equal values have equal forms.
    Small([u32; 2]),
    /// Three limbs or more, the last one not zero.
    Big(Vec<u32>),
}

#[derive(Clone, PartialEq, Eq, Hash, Debug)]
pub struct BigInt {
    /// Never set for zero.
    negative: bool,
    limbs: Limbs,
}

impl Default for BigInt {
    fn default() -> Self {
        BigInt::from_u64(0)
    }
}

const fn split(n: u64) -> [u32; 2] {
    [n as u32, (n >> 32) as u32]
}

const fn join(limbs: [u32; 2]) -> u64 {
    limbs[0] as u64 | ((limbs[1] as u64) << 32)
}

fn trimmed(limbs: &[u32]) -> &[u32] {
    let len = limbs.iter().rposition(|&l| l != 0).map_or(0, |i| i + 1);
    &limbs[..len]
}

// ---------------------------------------------------------------------------
// Making and reading values
// ---------------------------------------------------------------------------

impl BigInt {
    pub fn from_u64(n: u64) -> BigInt {
        BigInt {
            negative: false,
            limbs: Limbs::Small(split(n)),
        }
    }

    pub fn from_i64(n: i64) -> BigInt {
        BigInt::small(n < 0, n.unsigned_abs())
    }

    fn small(negative: bool, magnitude: u64) -> BigInt {
        BigInt {
            negative: negative && magnitude != 0,
            limbs: Limbs::Small(split(magnitude)),
        }
    }

    /// From limbs that may have zeros on top.
    fn from_vec(negative: bool, mut limbs: Vec<u32>) -> BigInt {
        let len = trimmed(&limbs).len();
        if len <= 2 {
            let at = |i: usize| limbs.get(i).copied().unwrap_or(0);
            return BigInt::small(negative, join([at(0), at(1)]));
        }
        limbs.truncate(len);
        BigInt {
            negative,
            limbs: Limbs::Big(limbs),
        }
    }

    fn from_slice(negative: bool, limbs: &[u32]) -> BigInt {
        match *trimmed(limbs) {
            [] => BigInt::from_u64(0),
            [a] => BigInt::small(negative, join([a, 0])),
            [a, b] => BigInt::small(negative, join([a, b])),
            ref long => BigInt {
                negative,
                limbs: Limbs::Big(long.to_vec()),
            },
        }
    }

    fn capped(self) -> Result<BigInt, TooBig> {
        if self.bit_length() > MAX_BITS {
            Err(TooBig)
        } else {
            Ok(self)
        }
    }

    /// The magnitude, with no zero on top; empty for zero.
    fn mag(&self) -> &[u32] {
        match &self.limbs {
            Limbs::Small([0, 0]) => &[],
            Limbs::Small(two) if two[1] == 0 => &two[..1],
            Limbs::Small(two) => two,
            Limbs::Big(limbs) => limbs,
        }
    }

    fn small_mag(&self) -> Option<u64> {
        match self.limbs {
            Limbs::Small(two) => Some(join(two)),
            Limbs::Big(_) => None,
        }
    }

    #[inline]
    pub fn is_zero(&self) -> bool {
        matches!(self.limbs, Limbs::Small([0, 0]))
    }

    #[inline]
    pub fn is_negative(&self) -> bool {
        self.negative
    }

    /// Bits in the magnitude; zero has none.
    pub fn bit_length(&self) -> u64 {
        bits_of(self.mag())
    }

    /// Memory held outside the value itself, for the heap limit.
    pub fn heap_bytes(&self) -> usize {
        match &self.limbs {
            Limbs::Small(_) => 0,
            Limbs::Big(limbs) => limbs.capacity() * 4,
        }
    }

    /// The low 64 bits in two's complement, as `BigUint64Array` stores them.
    pub fn to_u64_wrapping(&self) -> u64 {
        let low = match &self.limbs {
            Limbs::Small(two) => join(*two),
            Limbs::Big(limbs) => join([limbs[0], limbs[1]]),
        };
        if self.negative {
            low.wrapping_neg()
        } else {
            low
        }
    }

    pub fn to_i64_wrapping(&self) -> i64 {
        self.to_u64_wrapping() as i64
    }

    /// The value itself, when it fits.
    pub fn to_i64(&self) -> Option<i64> {
        let n = self.to_i64_wrapping();
        let mag = self.small_mag()?;
        (n.unsigned_abs() == mag && (n < 0) == self.negative).then_some(n)
    }

    /// The value itself, when it fits.
    pub fn to_u64(&self) -> Option<u64> {
        self.small_mag().filter(|_| !self.negative)
    }

    /// `None` unless `x` is a whole number.
    pub fn from_f64(x: f64) -> Option<BigInt> {
        if !x.is_finite() || x.trunc() != x {
            return None;
        }
        let bits = x.to_bits();
        let shift = ((bits >> 52) & 0x7FF) as i32 - 1075;
        let fraction = bits & ((1 << 52) - 1) | (1 << 52);
        let negative = x < 0.0;
        Some(if x == 0.0 {
            BigInt::from_u64(0)
        } else if shift <= 0 {
            BigInt::small(negative, fraction >> -shift)
        } else if shift <= 11 {
            BigInt::small(negative, fraction << shift)
        } else {
            BigInt::from_vec(negative, shl_mag(&split(fraction), shift as u64))
        })
    }

    /// The nearest double, halves to even; too large is infinite.
    pub fn to_f64(&self) -> f64 {
        let value = match &self.limbs {
            Limbs::Small(two) => join(*two) as f64,
            Limbs::Big(limbs) => {
                let bits = bits_of(limbs);
                if bits > 1024 {
                    f64::INFINITY
                } else {
                    // The top 64 bits, the lowest of them standing for all that
                    // was left out, round the same way the whole would.
                    let shift = bits - 64;
                    let top = shr_mag(limbs, shift);
                    let top = join([top[0], top[1]]) | u64::from(any_below(limbs, shift));
                    top as f64 * f64::from_bits((1023 + shift) << 52)
                }
            }
        };
        if self.negative {
            -value
        } else {
            value
        }
    }
}

// ---------------------------------------------------------------------------
// Order
// ---------------------------------------------------------------------------

impl Ord for BigInt {
    fn cmp(&self, other: &BigInt) -> Ordering {
        match (self.negative, other.negative) {
            (false, true) => Ordering::Greater,
            (true, false) => Ordering::Less,
            (false, false) => cmp_mag(self.mag(), other.mag()),
            (true, true) => cmp_mag(other.mag(), self.mag()),
        }
    }
}

impl PartialOrd for BigInt {
    fn partial_cmp(&self, other: &BigInt) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

impl BigInt {
    /// Compares the two exact values; `None` for NaN.
    pub fn cmp_f64(&self, x: f64) -> Option<Ordering> {
        if x.is_nan() {
            return None;
        }
        if x == f64::INFINITY {
            return Some(Ordering::Less);
        }
        if x == f64::NEG_INFINITY {
            return Some(Ordering::Greater);
        }
        let whole = x.trunc();
        let by_whole = BigInt::from_f64(whole).map_or(Ordering::Equal, |w| self.cmp(&w));
        // Equal to the whole part, so what is behind the point decides.
        Some(by_whole.then_with(|| whole.partial_cmp(&x).unwrap_or(Ordering::Equal)))
    }
}

// ---------------------------------------------------------------------------
// Arithmetic
// ---------------------------------------------------------------------------

impl BigInt {
    #[must_use]
    pub fn neg(&self) -> BigInt {
        let mut out = self.clone();
        out.negative = !self.negative && !self.is_zero();
        out
    }

    pub fn add(&self, other: &BigInt) -> Result<BigInt, TooBig> {
        self.add_signed(other, other.negative)
    }

    pub fn sub(&self, other: &BigInt) -> Result<BigInt, TooBig> {
        self.add_signed(other, !other.negative)
    }

    fn add_signed(&self, other: &BigInt, other_negative: bool) -> Result<BigInt, TooBig> {
        if let (Some(a), Some(b)) = (self.small_mag(), other.small_mag()) {
            if self.negative != other_negative {
                return Ok(if a >= b {
                    BigInt::small(self.negative, a - b)
                } else {
                    BigInt::small(other_negative, b - a)
                });
            }
            if let Some(sum) = a.checked_add(b) {
                return Ok(BigInt::small(self.negative, sum));
            }
        }
        let (a, b) = (self.mag(), other.mag());
        if self.negative == other_negative {
            return BigInt::from_vec(self.negative, add_mag(a, b)).capped();
        }
        Ok(match cmp_mag(a, b) {
            Ordering::Equal => BigInt::from_u64(0),
            Ordering::Greater => BigInt::from_vec(self.negative, sub_mag(a, b)),
            Ordering::Less => BigInt::from_vec(other_negative, sub_mag(b, a)),
        })
    }

    pub fn mul(&self, other: &BigInt) -> Result<BigInt, TooBig> {
        let negative = self.negative != other.negative;
        match (&self.limbs, &other.limbs) {
            (&Limbs::Small([a, 0]), &Limbs::Small([b, 0])) => {
                Ok(BigInt::small(negative, u64::from(a) * u64::from(b)))
            }
            (Limbs::Small(a), Limbs::Small(b)) => {
                let mut out = [0; 4];
                mul_school(&mut out, a, b);
                Ok(BigInt::from_slice(negative, &out))
            }
            _ => {
                if self.is_zero() || other.is_zero() {
                    return Ok(BigInt::from_u64(0));
                }
                if self.bit_length() + other.bit_length() > MAX_BITS + 1 {
                    return Err(TooBig);
                }
                BigInt::from_vec(negative, mul_mag(self.mag(), other.mag())).capped()
            }
        }
    }

    /// Quotient toward zero and the remainder, which has the sign of `self`.
    /// `None` when dividing by zero.
    pub fn div_rem(&self, other: &BigInt) -> Option<(BigInt, BigInt)> {
        if other.is_zero() {
            return None;
        }
        let negative = self.negative != other.negative;
        if let (Some(a), Some(b)) = (self.small_mag(), other.small_mag()) {
            let (q, r) = if (a | b) >> 32 == 0 {
                (
                    u64::from(a as u32 / b as u32),
                    u64::from(a as u32 % b as u32),
                )
            } else {
                (a / b, a % b)
            };
            return Some((BigInt::small(negative, q), BigInt::small(self.negative, r)));
        }
        let (q, r) = div_rem_mag(self.mag(), other.mag());
        Some((
            BigInt::from_vec(negative, q),
            BigInt::from_vec(self.negative, r),
        ))
    }

    /// The remainder alone, which needs no room for a quotient when the
    /// divisor is one limb: `n % 10n` is how programs take numbers apart.
    pub fn rem(&self, other: &BigInt) -> Option<BigInt> {
        if let (Limbs::Big(a), &Limbs::Small([limb, 0])) = (&self.limbs, &other.limbs) {
            if limb != 0 {
                return Some(BigInt::small(
                    self.negative,
                    Divisor::new(limb).remainder(a).into(),
                ));
            }
        }
        self.div_rem(other).map(|d| d.1)
    }

    pub fn pow(&self, exponent: u32) -> Result<BigInt, TooBig> {
        if exponent == 0 {
            return Ok(BigInt::from_u64(1));
        }
        if self.is_zero() || exponent == 1 {
            return Ok(self.clone());
        }
        let bits = self.bit_length();
        let negative = self.negative && exponent & 1 == 1;
        // The result has at least this many bits, and one more.
        let least = (bits - 1).saturating_mul(u64::from(exponent));
        if least >= MAX_BITS {
            return Err(TooBig);
        }
        if !any_below(self.mag(), bits - 1) {
            return Ok(BigInt::from_vec(negative, shl_mag(&[1], least)));
        }
        let base = BigInt {
            negative: false,
            limbs: self.limbs.clone(),
        };
        let mut out = base.clone();
        for bit in (0..31 - exponent.leading_zeros()).rev() {
            out = out.mul(&out)?;
            if (exponent >> bit) & 1 == 1 {
                out = out.mul(&base)?;
            }
        }
        out.negative = negative;
        Ok(out)
    }

    /// [`pow`](Self::pow) for the operator itself, where the exponent is a
    /// BigInt too. The caller has refused negative ones.
    pub fn pow_big(&self, exponent: &BigInt) -> Result<BigInt, TooBig> {
        if self.bit_length() <= 1 {
            // Zero and one in either sign stay small whatever the exponent.
            let odd = exponent.mag().first().is_some_and(|l| l & 1 == 1);
            return self.pow(if exponent.is_zero() {
                0
            } else {
                2 - u32::from(odd)
            });
        }
        let exponent = exponent
            .to_u64()
            .and_then(|e| u32::try_from(e).ok())
            .ok_or(TooBig)?;
        self.pow(exponent)
    }
}

// ---------------------------------------------------------------------------
// Bits
// ---------------------------------------------------------------------------

impl BigInt {
    #[must_use]
    pub fn and(&self, other: &BigInt) -> BigInt {
        self.bitwise(other, |a, b| a & b)
    }

    #[must_use]
    pub fn or(&self, other: &BigInt) -> BigInt {
        self.bitwise(other, |a, b| a | b)
    }

    #[must_use]
    pub fn xor(&self, other: &BigInt) -> BigInt {
        self.bitwise(other, |a, b| a ^ b)
    }

    /// Runs `op` over both values as endless two's complement numbers.
    fn bitwise(&self, other: &BigInt, op: impl Fn(u32, u32) -> u32) -> BigInt {
        let (a, b) = (self.mag(), other.mag());
        // One limb beyond the longer value holds nothing but its sign.
        let len = a.len().max(b.len()) + 1;
        let mut short = [0_u32; 3];
        let mut long = Vec::new();
        let out = if len <= 3 {
            &mut short[..len]
        } else {
            long.resize(len, 0);
            &mut long[..]
        };
        let (mut carry_a, mut carry_b) = (true, true);
        for (i, limb) in out.iter_mut().enumerate() {
            let x = signed_limb(a, i, self.negative, &mut carry_a);
            let y = signed_limb(b, i, other.negative, &mut carry_b);
            *limb = op(x, y);
        }
        let negative = out[len - 1] >> 31 == 1;
        if negative {
            negate(out);
        }
        if long.is_empty() {
            BigInt::from_slice(negative, &short)
        } else {
            BigInt::from_vec(negative, long)
        }
    }

    /// `~x`, which is `-x - 1`.
    #[must_use]
    pub fn not(&self) -> BigInt {
        let one = [1];
        if self.negative {
            BigInt::from_vec(false, sub_mag(self.mag(), &one))
        } else if let Some(sum) = self.small_mag().and_then(|m| m.checked_add(1)) {
            BigInt::small(true, sum)
        } else {
            BigInt::from_vec(true, add_mag(self.mag(), &one))
        }
    }

    pub fn shl(&self, by: u64) -> Result<BigInt, TooBig> {
        if self.is_zero() || by == 0 {
            return Ok(self.clone());
        }
        let bits = self.bit_length().saturating_add(by);
        if bits > MAX_BITS {
            return Err(TooBig);
        }
        Ok(match self.small_mag() {
            Some(m) if bits <= 64 => BigInt::small(self.negative, m << by),
            _ => BigInt::from_vec(self.negative, shl_mag(self.mag(), by)),
        })
    }

    /// Rounds down, as a two's complement shift does: `-5n >> 1n` is `-3n`.
    #[must_use]
    pub fn shr(&self, by: u64) -> BigInt {
        if by >= self.bit_length() {
            return BigInt::small(self.negative, u64::from(self.negative));
        }
        let lost = self.negative && any_below(self.mag(), by);
        let out = match self.small_mag() {
            Some(m) => BigInt::small(self.negative, m >> by),
            None => BigInt::from_vec(self.negative, shr_mag(self.mag(), by)),
        };
        if lost {
            // One further from zero.
            match out.small_mag().and_then(|m| m.checked_add(1)) {
                Some(m) => BigInt::small(true, m),
                None => BigInt::from_vec(true, add_mag(out.mag(), &[1])),
            }
        } else {
            out
        }
    }

    /// `self << by` for the operator itself: a negative count shifts right.
    pub fn shl_big(&self, by: &BigInt) -> Result<BigInt, TooBig> {
        let count = by.small_mag().unwrap_or(u64::MAX);
        if by.negative {
            Ok(self.shr(count))
        } else {
            self.shl(count)
        }
    }

    /// `self >> by` for the operator itself: a negative count shifts left.
    pub fn shr_big(&self, by: &BigInt) -> Result<BigInt, TooBig> {
        let count = by.small_mag().unwrap_or(u64::MAX);
        if by.negative {
            self.shl(count)
        } else {
            Ok(self.shr(count))
        }
    }

    /// `BigInt.asUintN`: the value modulo 2^bits. Only a negative value with a
    /// huge `bits` can be too big.
    pub fn as_uint_n(&self, bits: u64) -> Result<BigInt, TooBig> {
        if bits <= 64 {
            let mask = if bits == 0 {
                0
            } else {
                u64::MAX >> (64 - bits)
            };
            return Ok(BigInt::from_u64(self.to_u64_wrapping() & mask));
        }
        if !self.negative && self.bit_length() <= bits {
            return Ok(self.clone());
        }
        if bits > MAX_BITS {
            return Err(TooBig);
        }
        let len = bits.div_ceil(32) as usize;
        let mut limbs = self.mag().to_vec();
        limbs.resize(len, 0);
        if self.negative {
            negate(&mut limbs);
        }
        if bits % 32 != 0 {
            limbs[len - 1] &= u32::MAX >> (32 - bits % 32);
        }
        Ok(BigInt::from_vec(false, limbs))
    }

    /// `BigInt.asIntN`: the same, taken as a signed number of that width.
    #[must_use]
    pub fn as_int_n(&self, bits: u64) -> BigInt {
        if bits == 0 {
            return BigInt::from_u64(0);
        }
        if bits <= 64 {
            let unused = 64 - bits;
            return BigInt::from_i64((self.to_u64_wrapping() << unused) as i64 >> unused);
        }
        if self.bit_length() < bits {
            return self.clone();
        }
        // Here `bits` is no more than the length, which is within the cap.
        let Ok(low) = self.as_uint_n(bits) else {
            return self.clone();
        };
        if low.bit_length() < bits {
            return low;
        }
        BigInt::from_vec(true, sub_mag(&shl_mag(&[1], bits), low.mag()))
    }
}

/// Limb `i` of a value in two's complement. `carry` starts out set.
fn signed_limb(mag: &[u32], i: usize, negative: bool, carry: &mut bool) -> u32 {
    let limb = mag.get(i).copied().unwrap_or(0);
    if !negative {
        return limb;
    }
    let (out, more) = (!limb).overflowing_add(u32::from(*carry));
    *carry = more;
    out
}

/// Two's complement negation in place.
fn negate(limbs: &mut [u32]) {
    let mut carry = true;
    for limb in limbs {
        (*limb, carry) = (!*limb).overflowing_add(u32::from(carry));
    }
}

// ---------------------------------------------------------------------------
// Text
// ---------------------------------------------------------------------------

impl BigInt {
    /// Digits only, at least one, in a base from 2 to 36. `None` for anything
    /// else, and for a value past [`MAX_BITS`].
    pub fn parse(s: View<'_>, radix: u32) -> Option<BigInt> {
        if s.is_empty() {
            return None;
        }
        let digits: Vec<u8> = s.units().map(digit_value).skip_while(|&d| d == 0).collect();
        if digits.iter().any(|&d| u32::from(d) >= radix) {
            return None;
        }
        // Rounds the bits of a digit down, so it only refuses the hopeless.
        if digits.len() as u64 * u64::from(radix.ilog2()) > MAX_BITS + 8 {
            return None;
        }
        let limbs = if radix.is_power_of_two() {
            pack_bits(&digits, radix.trailing_zeros())
        } else {
            digits_to_limbs(&digits, radix)
        };
        BigInt::from_vec(false, limbs).capped().ok()
    }

    /// A literal as the source spells it, without the `n` and without
    /// separators.
    pub fn from_literal(s: View<'_>) -> Option<BigInt> {
        if s.len() > 2 {
            if let Some(bits) = radix_prefix(s.at(0), s.at(1)) {
                return BigInt::parse(s.slice(2, s.len()), 1 << bits);
            }
        }
        BigInt::parse(s, 10)
    }

    /// StringToBigInt: space around is ignored, nothing at all is zero, and
    /// only decimal digits may have a sign.
    pub fn string_to_bigint(s: View<'_>) -> Option<BigInt> {
        let (from, to) = trim(s, true, true);
        if from == to {
            return Some(BigInt::from_u64(0));
        }
        match s.at(from) {
            0x2B => BigInt::parse(s.slice(from + 1, to), 10),
            0x2D => BigInt::parse(s.slice(from + 1, to), 10).map(|n| n.neg()),
            _ => BigInt::from_literal(s.slice(from, to)),
        }
    }

    pub fn to_string_radix(&self, radix: u32) -> String {
        debug_assert!((2..=36).contains(&radix));
        if self.is_zero() {
            return "0".to_owned();
        }
        let mut out = Vec::new();
        if self.negative {
            out.push(b'-');
        }
        if radix.is_power_of_two() {
            push_bits(&mut out, self, radix.trailing_zeros());
        } else {
            let start = out.len();
            push_digits(&mut out, self.mag(), radix, start);
        }
        String::from_utf8(out).unwrap_or_default()
    }
}

const DIGITS: &[u8; 36] = b"0123456789abcdefghijklmnopqrstuvwxyz";
/// Limbs below which dividing by one limb at a time prints fastest.
const PRINT_SPLIT: usize = 24;
/// Groups of digits read one at a time before halves are combined.
const READ_SPLIT: usize = 32;

/// How many digits of a base fit one limb, and the base to that power.
fn limb_group(radix: u32) -> (usize, u32) {
    let (mut count, mut power) = (1, radix);
    while let Some(next) = power.checked_mul(radix) {
        power = next;
        count += 1;
    }
    (count, power)
}

fn push_bits(out: &mut Vec<u8>, value: &BigInt, bits: u32) {
    let mag = value.mag();
    let count = value.bit_length().div_ceil(u64::from(bits));
    out.reserve(count as usize);
    for digit in (0..count).rev() {
        let at = digit * u64::from(bits);
        let (limb, shift) = ((at / 32) as usize, at % 32);
        let high = mag.get(limb + 1).copied().unwrap_or(0);
        let window = join([mag[limb], high]) >> shift;
        out.push(DIGITS[window as usize & ((1 << bits) - 1)]);
    }
}

fn pack_bits(digits: &[u8], bits: u32) -> Vec<u32> {
    let mut out = Vec::with_capacity(digits.len() * bits as usize / 32 + 1);
    let (mut window, mut filled) = (0_u64, 0);
    for &d in digits.iter().rev() {
        window |= u64::from(d) << filled;
        filled += bits;
        if filled >= 32 {
            out.push(window as u32);
            window >>= 32;
            filled -= 32;
        }
    }
    out.push(window as u32);
    out
}

/// Prints by halves: divide by a power of the base about half as long, print
/// the quotient, then the remainder with its leading zeros. Together with fast
/// division this keeps very long values from taking the square of their length.
fn push_digits(out: &mut Vec<u8>, mag: &[u32], radix: u32, start: usize) {
    let (count, group) = limb_group(radix);
    // powers[i] is the group to the power 2^i. The last one squared is past
    // the value.
    let mut powers = vec![vec![group]];
    while mag.len() > PRINT_SPLIT {
        let last = &powers[powers.len() - 1];
        if last.len() * 2 - 1 > mag.len() {
            break;
        }
        let next = square(last);
        powers.push(next);
    }
    let printer = Printer {
        powers,
        radix,
        count,
        group: Divisor::new(group),
        start,
    };
    printer.print(out, mag.to_vec(), printer.powers.len());
}

fn square(a: &[u32]) -> Vec<u32> {
    let mut out = mul_mag(a, a);
    out.truncate(trimmed(&out).len());
    out
}

struct Printer {
    powers: Vec<Vec<u32>>,
    radix: u32,
    count: usize,
    group: Divisor,
    /// Where the digits begin: until one is written there is nothing to pad.
    start: usize,
}

impl Printer {
    /// `value` is below the group to the power 2^level, or is the whole number.
    fn print(&self, out: &mut Vec<u8>, mut value: Vec<u32>, level: usize) {
        value.truncate(trimmed(&value).len());
        if value.len() > PRINT_SPLIT && level > 0 {
            let (q, r) = div_rem_mag(&value, &self.powers[level - 1]);
            self.print(out, q, level - 1);
            self.print(out, r, level - 1);
            return;
        }
        let from = out.len();
        while !value.is_empty() {
            let mut rest = self.group.divide(&mut value);
            value.truncate(trimmed(&value).len());
            for _ in 0..self.count {
                if value.is_empty() && rest == 0 {
                    break;
                }
                out.push(DIGITS[(rest % self.radix) as usize]);
                rest /= self.radix;
            }
        }
        if from > self.start {
            out.resize(from + (self.count << level), b'0');
        }
        out[from..].reverse();
    }
}

fn digits_to_limbs(digits: &[u8], radix: u32) -> Vec<u32> {
    let (count, group) = limb_group(radix);
    // Runs of digits first, the lowest run first, each by plain multiplication.
    let run = count * READ_SPLIT;
    let mut parts: Vec<Vec<u32>> = digits
        .rchunks(run)
        .map(|run| {
            let mut out = Vec::with_capacity(run.len() / count + 1);
            // The odd digits go first so that every later group is full.
            let (first, rest) = run.split_at(run.len() % count);
            let read = |ds: &[u8]| ds.iter().fold(0, |n, &d| n * radix + u32::from(d));
            out.push(read(first));
            for ds in rest.chunks_exact(count) {
                mul_add_small(&mut out, group, read(ds));
            }
            out
        })
        .collect();
    if parts.len() < 2 {
        return parts.pop().unwrap_or_default();
    }
    // Then neighbours are joined, again and again.
    let mut power = vec![group];
    for _ in 0..READ_SPLIT.trailing_zeros() {
        power = square(&power);
    }
    loop {
        let mut joined = Vec::with_capacity(parts.len().div_ceil(2));
        let mut low_and_high = parts.into_iter();
        while let Some(low) = low_and_high.next() {
            joined.push(match low_and_high.next() {
                Some(high) => add_mag(&mul_mag(trimmed(&high), &power), &low),
                None => low,
            });
        }
        parts = joined;
        if parts.len() == 1 {
            return parts.pop().unwrap_or_default();
        }
        power = square(&power);
    }
}

fn mul_add_small(limbs: &mut Vec<u32>, by: u32, add: u32) {
    let mut carry = u64::from(add);
    for limb in limbs.iter_mut() {
        carry += u64::from(*limb) * u64::from(by);
        *limb = carry as u32;
        carry >>= 32;
    }
    if carry != 0 {
        limbs.push(carry as u32);
    }
}

// ---------------------------------------------------------------------------
// Magnitudes: lists of limbs, lowest first
// ---------------------------------------------------------------------------

fn bits_of(mag: &[u32]) -> u64 {
    match trimmed(mag) {
        [] => 0,
        all @ [.., top] => all.len() as u64 * 32 - u64::from(top.leading_zeros()),
    }
}

/// Whether any of the lowest `count` bits is set.
fn any_below(mag: &[u32], count: u64) -> bool {
    let whole = (count / 32) as usize;
    if whole >= mag.len() {
        return mag.iter().any(|&l| l != 0);
    }
    mag[..whole].iter().any(|&l| l != 0) || mag[whole] & ((1 << (count % 32)) - 1) != 0
}

/// Accepts zeros on top of either.
fn cmp_mag(a: &[u32], b: &[u32]) -> Ordering {
    let (a, b) = (trimmed(a), trimmed(b));
    a.len()
        .cmp(&b.len())
        .then_with(|| a.iter().rev().cmp(b.iter().rev()))
}

/// Adds `b` into `a` and says whether a carry is left over.
fn add_into(a: &mut [u32], b: &[u32]) -> bool {
    let (low, high) = a.split_at_mut(b.len());
    let mut carry = 0;
    for (x, &y) in low.iter_mut().zip(b) {
        carry += u64::from(*x) + u64::from(y);
        *x = carry as u32;
        carry >>= 32;
    }
    let mut carry = carry != 0;
    for x in high {
        if !carry {
            return false;
        }
        (*x, carry) = x.overflowing_add(1);
    }
    carry
}

/// Takes `b` from `a` and says whether it was larger.
fn sub_into(a: &mut [u32], b: &[u32]) -> bool {
    let (low, high) = a.split_at_mut(b.len());
    let mut borrow = 0;
    for (x, &y) in low.iter_mut().zip(b) {
        let diff = i64::from(*x) - i64::from(y) + borrow;
        *x = diff as u32;
        borrow = diff >> 32;
    }
    let mut borrow = borrow != 0;
    for x in high {
        if !borrow {
            return false;
        }
        (*x, borrow) = x.overflowing_sub(1);
    }
    borrow
}

fn add_mag(a: &[u32], b: &[u32]) -> Vec<u32> {
    let (long, short) = if a.len() >= b.len() { (a, b) } else { (b, a) };
    let mut out = Vec::with_capacity(long.len() + 1);
    out.extend_from_slice(long);
    if add_into(&mut out, short) {
        out.push(1);
    }
    out
}

/// `a` is at least as large as `b`, and at least as long.
fn sub_mag(a: &[u32], b: &[u32]) -> Vec<u32> {
    let mut out = a.to_vec();
    let short = sub_into(&mut out, b);
    debug_assert!(!short);
    out
}

fn shl_mag(mag: &[u32], by: u64) -> Vec<u32> {
    let (whole, bits) = ((by / 32) as usize, (by % 32) as u32);
    let mut out = Vec::with_capacity(whole + mag.len() + 1);
    out.resize(whole, 0);
    let mut carry = 0_u64;
    for &limb in mag {
        carry |= u64::from(limb) << bits;
        out.push(carry as u32);
        carry >>= 32;
    }
    out.push(carry as u32);
    out
}

/// At least one limb short of the end must remain; the result may have a zero
/// on top.
fn shr_mag(mag: &[u32], by: u64) -> Vec<u32> {
    let (whole, bits) = ((by / 32) as usize, (by % 32) as u32);
    let kept = mag.get(whole..).unwrap_or(&[]);
    (0..kept.len())
        .map(|i| (join([kept[i], kept.get(i + 1).copied().unwrap_or(0)]) >> bits) as u32)
        .collect()
}

/// Limbs from which three half-size products beat four.
const KARATSUBA: usize = 40;

/// The length of the result is the two lengths together.
fn mul_mag(a: &[u32], b: &[u32]) -> Vec<u32> {
    let mut out = vec![0; a.len() + b.len()];
    mul_add_into(&mut out, a, b);
    out
}

/// Adds `a * b` into `out`, which has room for all of it.
fn mul_add_into(out: &mut [u32], a: &[u32], b: &[u32]) {
    let (a, b) = if a.len() >= b.len() { (a, b) } else { (b, a) };
    if b.len() < KARATSUBA {
        mul_school(out, a, b);
        return;
    }
    let half = a.len().div_ceil(2);
    if b.len() <= half {
        // Too uneven for the trick: cut the long one into pieces like the
        // short one.
        for (i, piece) in a.chunks(b.len()).enumerate() {
            mul_add_into(&mut out[i * b.len()..], piece, b);
        }
        return;
    }
    // (a1 + a0)(b1 + b0) - a1 b1 - a0 b0 gives both middle products at once.
    let (a0, a1) = a.split_at(half);
    let (b0, b1) = b.split_at(half);
    let low = mul_mag(a0, b0);
    let high = mul_mag(a1, b1);
    let mut middle = mul_mag(&add_mag(a0, a1), &add_mag(b0, b1));
    sub_into(&mut middle, &low);
    sub_into(&mut middle, &high);
    add_into(out, &low);
    add_into(&mut out[2 * half..], &high);
    add_into(&mut out[half..], trimmed(&middle));
}

/// Row by row. A product of two limbs plus two more limbs still fits 64 bits.
fn mul_school(out: &mut [u32], a: &[u32], b: &[u32]) {
    for (i, &y) in b.iter().enumerate() {
        if y == 0 {
            continue;
        }
        let row = &mut out[i..];
        let mut carry = 0;
        for (to, &x) in row.iter_mut().zip(a) {
            let sum = u64::from(x) * u64::from(y) + u64::from(*to) + carry;
            *to = sum as u32;
            carry = sum >> 32;
        }
        for to in &mut row[a.len()..] {
            if carry == 0 {
                break;
            }
            carry += u64::from(*to);
            *to = carry as u32;
            carry >>= 32;
        }
    }
}

/// One limb to divide by, with its reciprocal worked out once. A division then
/// costs two multiplications instead of a library call for 64 bits.
#[derive(Clone, Copy)]
struct Divisor {
    /// Shifted so that the top bit is set.
    limb: u32,
    shift: u32,
    /// (2^64 - 1) / limb, less 2^32.
    inverse: u32,
}

impl Divisor {
    fn new(limb: u32) -> Divisor {
        let shift = limb.leading_zeros();
        let limb = limb << shift;
        Divisor {
            limb,
            shift,
            inverse: (u64::MAX / u64::from(limb)) as u32,
        }
    }

    /// Divides two limbs by the shifted one. `high` is below it. The product
    /// with the reciprocal is one too high at most, or in rare cases one too
    /// low, and the remainder tells which.
    #[inline]
    fn step(self, high: u32, low: u32) -> (u32, u32) {
        let guess = u64::from(self.inverse) * u64::from(high);
        let guess = guess.wrapping_add(join([low, high]));
        let mut q = ((guess >> 32) as u32).wrapping_add(1);
        let mut r = low.wrapping_sub(q.wrapping_mul(self.limb));
        if r > guess as u32 {
            q = q.wrapping_sub(1);
            r = r.wrapping_add(self.limb);
        }
        if r >= self.limb {
            q = q.wrapping_add(1);
            r -= self.limb;
        }
        (q, r)
    }

    /// Divides in place and returns the remainder.
    fn divide(self, mag: &mut [u32]) -> u32 {
        let Some(&top) = mag.last() else {
            return 0;
        };
        let mut rest = if self.shift == 0 {
            0
        } else {
            top >> (32 - self.shift)
        };
        for i in (0..mag.len()).rev() {
            let below = if i == 0 { 0 } else { mag[i - 1] };
            let limb = (join([below, mag[i]]) << self.shift >> 32) as u32;
            (mag[i], rest) = self.step(rest, limb);
        }
        rest >> self.shift
    }

    /// The same without keeping the quotient.
    fn remainder(self, mag: &[u32]) -> u32 {
        let Some(&top) = mag.last() else {
            return 0;
        };
        let mut rest = if self.shift == 0 {
            0
        } else {
            top >> (32 - self.shift)
        };
        for i in (0..mag.len()).rev() {
            let below = if i == 0 { 0 } else { mag[i - 1] };
            let limb = (join([below, mag[i]]) << self.shift >> 32) as u32;
            rest = self.step(rest, limb).1;
        }
        rest >> self.shift
    }
}

/// Neither may have a zero on top; `b` is not zero.
fn div_rem_mag(a: &[u32], b: &[u32]) -> (Vec<u32>, Vec<u32>) {
    if cmp_mag(a, b) == Ordering::Less {
        return (Vec::new(), a.to_vec());
    }
    if let [limb] = *b {
        let mut q = a.to_vec();
        let r = Divisor::new(limb).divide(&mut q);
        return (q, vec![r]);
    }
    if b.len() >= DIVIDE_SPLIT && a.len() - b.len() >= DIVIDE_SPLIT {
        return div_blocks(a, b);
    }
    // Both shifted alike until the divisor's top bit is set, which keeps each
    // guessed digit within two of the right one.
    let shift = u64::from(b[b.len() - 1].leading_zeros());
    let mut rest = shl_mag(a, shift);
    let divisor = shl_mag(b, shift);
    let q = div_long(&mut rest, trimmed(&divisor));
    rest.truncate(b.len());
    (q, shr_mag(&rest, shift))
}

/// Long division, a limb of the quotient at a time. `b` has its top bit set and
/// at least two limbs; the top `b.len()` limbs of `a` are below it. Leaves the
/// remainder in `a`.
fn div_long(a: &mut [u32], b: &[u32]) -> Vec<u32> {
    let n = b.len();
    let top = Divisor::new(b[n - 1]);
    let second = b[n - 2];
    let mut quotient = vec![0; a.len() - n];
    for (j, digit) in quotient.iter_mut().enumerate().rev() {
        let row = &mut a[j..=j + n];
        // Guess from the top limbs, then correct with the one below them.
        let (mut q, mut r, mut over);
        if row[n] >= top.limb {
            q = u32::MAX;
            (r, over) = row[n - 1].overflowing_add(top.limb);
        } else {
            (q, r) = top.step(row[n], row[n - 1]);
            over = false;
        }
        while !over && u64::from(q) * u64::from(second) > join([row[n - 2], r]) {
            q -= 1;
            (r, over) = r.overflowing_add(top.limb);
        }
        if sub_mul(row, b, q) {
            // One too many after all; rare.
            q -= 1;
            add_into(row, b);
        }
        *digit = q;
    }
    quotient
}

/// Takes `b * q` from `row`, one limb longer, and says whether it was larger.
fn sub_mul(row: &mut [u32], b: &[u32], q: u32) -> bool {
    let mut carry = 0_u64;
    let (low, high) = row.split_at_mut(b.len());
    for (x, &y) in low.iter_mut().zip(b) {
        carry += u64::from(y) * u64::from(q);
        let (diff, borrow) = x.overflowing_sub(carry as u32);
        *x = diff;
        carry = (carry >> 32) + u64::from(borrow);
    }
    let (diff, borrow) = high[0].overflowing_sub(carry as u32);
    high[0] = diff;
    borrow
}

/// Limbs from which dividing by halves pays, once multiplying does.
const DIVIDE_SPLIT: usize = 80;

/// Division by halves: a quotient twice as long costs two divisions of half the
/// size and two multiplications, so it speeds up as multiplication does.
fn div_blocks(a: &[u32], b: &[u32]) -> (Vec<u32>, Vec<u32>) {
    // Lengthen the divisor until it can be halved down to the plain method's
    // size, and shift its top bit into place.
    let mut halvings = 0;
    while b.len() >> halvings >= DIVIDE_SPLIT {
        halvings += 1;
    }
    let n = b.len().div_ceil(1 << halvings) << halvings;
    let shift = (n as u64) * 32 - bits_of(b);
    let mut divisor = shl_mag(b, shift);
    divisor.truncate(n);
    let mut dividend = shl_mag(a, shift);
    dividend.truncate(trimmed(&dividend).len());
    let blocks = dividend.len().div_ceil(n);
    dividend.resize(blocks * n, 0);

    let mut quotient = vec![0; blocks * n];
    let mut rest = vec![0; n];
    for (i, block) in dividend.chunks_exact(n).enumerate().rev() {
        let mut both = block.to_vec();
        if i == blocks - 1 && cmp_mag(block, &divisor) == Ordering::Less {
            rest = both;
            continue;
        }
        both.extend_from_slice(&rest);
        let q = div_two_by_one(&mut both, &divisor);
        quotient[i * n..(i + 1) * n].copy_from_slice(&q);
        both.truncate(n);
        rest = both;
    }
    (quotient, shr_mag(&rest, shift))
}

/// Divides 2n limbs by n; the upper half is below the divisor. Returns n limbs
/// and leaves the remainder in the lower half of `a`.
fn div_two_by_one(a: &mut [u32], b: &[u32]) -> Vec<u32> {
    let n = b.len();
    if n % 2 == 1 || n < DIVIDE_SPLIT {
        return div_long(a, b);
    }
    let half = n / 2;
    let high = div_three_by_two(&mut a[half..], b);
    let mut q = div_three_by_two(&mut a[..3 * half], b);
    q.extend_from_slice(&high);
    q
}

/// Divides 3h limbs by 2h, the top 2h being below the divisor. Returns h limbs
/// and leaves the remainder in the lower 2h of `a`.
fn div_three_by_two(a: &mut [u32], b: &[u32]) -> Vec<u32> {
    let half = b.len() / 2;
    let (b_low, b_high) = b.split_at(half);
    // Guess from the upper half of the divisor alone.
    let mut q;
    let mut over = false;
    if cmp_mag(&a[2 * half..], b_high) == Ordering::Less {
        q = div_two_by_one(&mut a[half..], b_high);
        a[2 * half..].fill(0);
    } else {
        // The guess is all ones: take b_high * (2^k - 1) by hand.
        q = vec![u32::MAX; half];
        sub_into(&mut a[2 * half..], b_high);
        over = add_into(&mut a[half..], b_high);
    }
    debug_assert!(!over);
    // Then settle for the lower half; the guess is at most two too high.
    let part = mul_mag(&q, b_low);
    let mut below = sub_into(a, &part);
    while below {
        sub_into(&mut q, &[1]);
        below = !add_into(a, b);
    }
    q
}

#[cfg(test)]
mod tests {
    use super::*;

    fn big(s: &str) -> BigInt {
        BigInt::string_to_bigint(View::Latin1(s.as_bytes())).expect(s)
    }
    fn text(n: &BigInt) -> String {
        n.to_string_radix(10)
    }
    /// Repeatable noise.
    fn noise(seed: &mut u64) -> u32 {
        *seed ^= *seed << 13;
        *seed ^= *seed >> 7;
        *seed ^= *seed << 17;
        (*seed >> 16) as u32
    }
    fn random(seed: &mut u64, limbs: usize) -> BigInt {
        let kind = noise(seed) % 4;
        let limbs = (0..limbs).map(|_| match (kind, noise(seed)) {
            (0, r) if r % 3 > 0 => u32::MAX,
            (1, r) if r % 3 > 0 => 0,
            (_, r) => r,
        });
        let limbs = limbs.collect();
        BigInt::from_vec(noise(seed) % 2 == 0, limbs)
    }

    #[test]
    fn text_goes_both_ways() {
        for s in [
            "0",
            "7",
            "-1",
            "18446744073709551616",
            "-340282366920938463463374607431768211456",
        ] {
            assert_eq!(text(&big(s)), s);
        }
        assert_eq!(big(" 0xFF\n"), BigInt::from_u64(255));
        assert_eq!(big(""), BigInt::from_u64(0));
        assert_eq!(big("-0"), BigInt::from_u64(0));
        for s in ["-0x1", "0x", "1n", "1.0", "-", "+", "1e3", "- 1", "0b2"] {
            assert!(
                BigInt::string_to_bigint(View::Latin1(s.as_bytes())).is_none(),
                "{s}"
            );
        }
        let mut seed = 9;
        for limbs in [1, 3, 23, 24, 25, 60, 200, 700] {
            let n = random(&mut seed, limbs);
            for radix in 2..=36 {
                let s = n.to_string_radix(radix);
                let digits = s.trim_start_matches('-');
                let back = BigInt::parse(View::Latin1(digits.as_bytes()), radix).expect("digits");
                assert_eq!(back.limbs, n.limbs, "{limbs} limbs in base {radix}");
            }
        }
    }

    #[test]
    fn division_undoes_multiplication_at_every_size() {
        let mut seed = 77;
        for round in 0..4000 {
            let sizes = if round % 40 == 0 { 900 } else { 12 };
            let a = noise(&mut seed) as usize % sizes;
            let b = noise(&mut seed) as usize % sizes + 1;
            let (a, b) = (random(&mut seed, a), random(&mut seed, b));
            assert_eq!(a.rem(&b), a.div_rem(&b).map(|d| d.1), "the remainder alone");
            let Some((q, r)) = a.div_rem(&b) else {
                continue;
            };
            assert!(cmp_mag(r.mag(), b.mag()) == Ordering::Less);
            assert!(r.is_zero() || r.negative == a.negative);
            assert_eq!(q.mul(&b).and_then(|p| p.add(&r)), Ok(a));
        }
    }

    #[test]
    fn shifts_and_bits_follow_twos_complement() {
        assert_eq!(text(&big("-5").shr(1)), "-3");
        assert_eq!(text(&big("-1").shr(1000)), "-1");
        assert_eq!(text(&big("5").shr(1000)), "0");
        assert_eq!(text(&big("-18446744073709551616").shr(64)), "-1");
        assert_eq!(text(&big("-18446744073709551617").shr(64)), "-2");
        assert_eq!(
            text(&big("-1").and(&big("0xffffffffffffffffffff"))),
            "1208925819614629174706175"
        );
        assert_eq!(
            text(&big("-18446744073709551616").not()),
            "18446744073709551615"
        );
        assert_eq!(
            text(&big("18446744073709551615").not()),
            "-18446744073709551616"
        );
        assert_eq!(
            text(&big("0x8000000000000000").as_int_n(64)),
            "-9223372036854775808"
        );
        assert_eq!(
            text(&big("0x800000000000000000").as_int_n(72)),
            "-2361183241434822606848"
        );
        assert_eq!(
            big("-1").as_uint_n(65).map(|n| text(&n)),
            Ok("36893488147419103231".to_owned())
        );
        assert_eq!(big("-1").as_uint_n(1 << 40), Err(TooBig));
        assert_eq!(big("1").shl(MAX_BITS), Err(TooBig));
        assert_eq!(big("-1").shl_big(&big("-1")), Ok(big("-1")));
    }

    #[test]
    fn powers_stop_at_the_cap() {
        assert_eq!(
            big("-3").pow(41).map(|n| text(&n)),
            Ok("-36472996377170786403".to_owned())
        );
        assert_eq!(
            big("2").pow(MAX_BITS as u32 - 1).map(|n| n.bit_length()),
            Ok(MAX_BITS)
        );
        assert_eq!(big("2").pow(MAX_BITS as u32), Err(TooBig));
        assert_eq!(
            big("-1").pow_big(&big("100000000000000000000001")),
            Ok(big("-1"))
        );
        assert_eq!(big("0").pow_big(&big("0")), Ok(big("1")));
        assert_eq!(
            big("3").pow_big(&big("100000000000000000000001")),
            Err(TooBig)
        );
    }

    #[test]
    fn doubles_compare_and_convert_exactly() {
        assert_eq!(BigInt::from_f64(1.5), None);
        assert_eq!(
            BigInt::from_f64(-1e23).map(|n| text(&n)),
            Some("-99999999999999991611392".into())
        );
        assert_eq!(big("9007199254740993").to_f64(), 9_007_199_254_740_992.0);
        assert_eq!(
            big("0x200000000000010000000000000001").to_f64(),
            2_f64.powi(117) + 2_f64.powi(65)
        );
        assert_eq!(
            big("9007199254740993").cmp_f64(9_007_199_254_740_992.0),
            Some(Ordering::Greater)
        );
        assert_eq!(big("-1").cmp_f64(-1.5), Some(Ordering::Greater));
        assert_eq!(big("0").cmp_f64(-0.5), Some(Ordering::Greater));
        assert_eq!(big("0").cmp_f64(f64::NAN), None);
        assert_eq!(
            big("1").pow(1).map(|n| n.shl(2000).map(|n| n.to_f64())),
            Ok(Ok(f64::INFINITY))
        );
        assert_eq!(big("-9223372036854775808").to_i64(), Some(i64::MIN));
        assert_eq!(big("9223372036854775808").to_i64(), None);
    }
}
