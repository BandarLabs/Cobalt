//! Arithmetic with numbers of thousands of bits, some of which are secret.
//!
//! How long something takes tells a page more than it seems, as it can ask as
//! often as it likes and has a clock. So the time that anything here takes is
//! given by how long the numbers are, and never by what they are: there is no
//! branch and no place in memory that depends on a value. The one exception
//! says so in its name. Where one of two results is taken, both are worked out
//! and one is masked away, and the mask is hidden from the compiler, which
//! might otherwise make a branch of it again.
//!
//! This is our own because the libraries for it that the compiler of this
//! project builds have published faults of just that kind.
//!
//! A number is a list of words, the lowest first.

use std::hint::black_box;

/// A word of a number. A machine multiplies those of its own size best.
pub trait Word: Copy + Default + PartialEq + std::fmt::Debug + 'static {
    const BYTES: usize;
    const ONE: Self;
    /// Up to so many bytes, the highest first.
    fn from_bytes(bytes: &[u8]) -> Self;
    fn push_to(self, out: &mut Vec<u8>);
    /// `self * by + a + b` in two words, the lower one first. It always fits.
    fn times(self, by: Self, a: Self, b: Self) -> (Self, Self);
    fn times_low(self, by: Self) -> Self;
    /// The sum of three and what goes over, which is 0 to 2.
    fn plus(self, a: Self, b: Self) -> (Self, Self);
    /// The difference and 1 when it is below zero. `borrow` is 0 or 1.
    fn less(self, by: Self, borrow: Self) -> (Self, Self);
    /// All ones for 1 and nothing for 0.
    fn mask(bit: Self) -> Self;
    /// The first of the two where the mask has ones, otherwise the second.
    fn one_of(mask: Self, a: Self, b: Self) -> Self;
    /// Shifts by one bit. Gives what goes out, and takes what comes in.
    fn double(self, below: Self) -> (Self, Self);
    fn bit(self, i: usize) -> Self;
    /// 1 when both are the same and 0 when not.
    fn same(self, as_this: Self) -> Self;
}
macro_rules! word {
    ($w:ty, $wide:ty) => {
        impl Word for $w {
            const BYTES: usize = std::mem::size_of::<$w>();
            const ONE: $w = 1;
            fn from_bytes(bytes: &[u8]) -> $w {
                bytes.iter().fold(0, |n, &b| n << 8 | <$w>::from(b))
            }
            fn push_to(self, out: &mut Vec<u8>) {
                out.extend(self.to_be_bytes());
            }
            #[inline(always)]
            fn times(self, by: $w, a: $w, b: $w) -> ($w, $w) {
                let n =
                    <$wide>::from(self) * <$wide>::from(by) + <$wide>::from(a) + <$wide>::from(b);
                (n as $w, (n >> <$w>::BITS) as $w)
            }
            #[inline(always)]
            fn times_low(self, by: $w) -> $w {
                self.wrapping_mul(by)
            }
            #[inline(always)]
            fn plus(self, a: $w, b: $w) -> ($w, $w) {
                let n = <$wide>::from(self) + <$wide>::from(a) + <$wide>::from(b);
                (n as $w, (n >> <$w>::BITS) as $w)
            }
            #[inline(always)]
            fn less(self, by: $w, borrow: $w) -> ($w, $w) {
                let n = <$wide>::from(self)
                    .wrapping_sub(<$wide>::from(by))
                    .wrapping_sub(<$wide>::from(borrow));
                (n as $w, (n >> <$w>::BITS) as $w & 1)
            }
            #[inline(always)]
            fn mask(bit: $w) -> $w {
                black_box(bit.wrapping_neg())
            }
            #[inline(always)]
            fn one_of(mask: $w, a: $w, b: $w) -> $w {
                b ^ mask & (a ^ b)
            }
            #[inline(always)]
            fn double(self, below: $w) -> ($w, $w) {
                (self << 1 | below, self >> (<$w>::BITS - 1))
            }
            #[inline(always)]
            fn bit(self, i: usize) -> $w {
                self >> i & 1
            }
            #[inline(always)]
            fn same(self, as_this: $w) -> $w {
                let d = self ^ as_this;
                (d | d.wrapping_neg()) >> (<$w>::BITS - 1) ^ 1
            }
        }
    };
}
word!(u32, u64);
word!(u64, u128);

/// What this machine works with.
#[cfg(target_pointer_width = "64")]
pub type Own = u64;
#[cfg(not(target_pointer_width = "64"))]
pub type Own = u32;

/// How many words these bytes take.
pub fn words<W: Word>(bytes: &[u8]) -> usize {
    bytes.len().div_ceil(W::BYTES)
}
/// The number that these bytes are, the highest first.
pub fn read<W: Word>(bytes: &[u8]) -> Vec<W> {
    bytes.rchunks(W::BYTES).map(W::from_bytes).collect()
}
/// The last bytes of a number, as many as asked for.
pub fn write<W: Word>(n: &[W], size: usize) -> Vec<u8> {
    let mut out = Vec::with_capacity(n.len() * W::BYTES);
    n.iter().rev().for_each(|w| w.push_to(&mut out));
    match out.len().checked_sub(size) {
        Some(more) => out.split_off(more),
        None => {
            let mut whole = vec![0; size - out.len()];
            whole.append(&mut out);
            whole
        }
    }
}
/// Whether two of the same length are the same.
pub fn same<W: Word>(a: &[W], b: &[W]) -> bool {
    let all = a.iter().zip(b).fold(W::ONE, |all, (&a, &b)| {
        W::one_of(W::mask(a.same(b)), all, W::default())
    });
    a.len() == b.len() && all == W::ONE
}
pub fn product<W: Word>(a: &[W], b: &[W]) -> Vec<W> {
    let mut out = vec![W::default(); a.len() + b.len()];
    for (i, &x) in a.iter().enumerate() {
        let mut over = W::default();
        for (o, &y) in out[i..].iter_mut().zip(b) {
            (*o, over) = x.times(y, *o, over);
        }
        out[i + b.len()] = over;
    }
    out
}
/// Adds to a number that has room for it.
pub fn add<W: Word>(to: &mut [W], n: &[W]) {
    let mut over = W::default();
    for (i, t) in to.iter_mut().enumerate() {
        let n = n.get(i).copied().unwrap_or_default();
        (*t, over) = t.plus(n, over);
    }
}
/// Takes away what is not more than the number.
pub fn subtract<W: Word>(from: &mut [W], n: &[W]) {
    let mut under = W::default();
    for (i, f) in from.iter_mut().enumerate() {
        let n = n.get(i).copied().unwrap_or_default();
        (*f, under) = f.less(n, under);
    }
}
/// Takes `by` away once if `n`, with what went over it, is not less.
fn within<W: Word>(n: &mut [W], over: W, by: &[W], spare: &mut [W]) -> W {
    let mut under = W::default();
    for ((s, &n), &b) in spare.iter_mut().zip(&*n).zip(by) {
        (*s, under) = n.less(b, under);
    }
    // It was less when there is something to borrow and nothing to take it of.
    let (_, is_less) = over.less(W::default(), under);
    let mask = W::mask(is_less);
    for (n, &s) in n.iter_mut().zip(&*spare) {
        *n = W::one_of(mask, *n, s);
    }
    is_less.same(W::default())
}
/// How often `by` is in `a`, and what is left. `by` is not zero.
pub fn divide<W: Word>(a: &[W], by: &[W]) -> (Vec<W>, Vec<W>) {
    let (mut times, mut left) = (vec![W::default(); a.len()], vec![W::default(); by.len()]);
    let mut spare = left.clone();
    for (i, &w) in a.iter().enumerate().rev() {
        for bit in (0..W::BYTES * 8).rev() {
            let mut over = w.bit(bit);
            for l in &mut left {
                (*l, over) = l.double(over);
            }
            let once = within(&mut left, over, by, &mut spare);
            times[i] = times[i].double(once).0;
        }
    }
    (times, left)
}

/// An odd number above 1 that all is counted by, after Montgomery: a number is
/// kept multiplied by a power of two, and to multiply two of them divides by
/// that power again, for which no other division is needed.
pub struct Odd<W> {
    n: Vec<W>,
    /// What the lowest word has to be multiplied by to give -1.
    inverse: W,
    /// That power of two, and its square.
    one: Vec<W>,
    square: Vec<W>,
}
impl<W: Word> Odd<W> {
    /// The highest word of `n` must not be zero.
    pub fn new(n: Vec<W>) -> Option<Odd<W>> {
        let is_large = n.len() > 1 || n[..] != [W::ONE];
        let zero = W::default();
        (*n.last()? != zero && n[0].bit(0) == W::ONE && is_large).then_some(())?;
        // Each step makes twice as many of its bits right, from the first one.
        let two = W::ONE.double(zero).0;
        let mut inverse = W::ONE;
        for _ in 0..6 {
            let left = two.less(n[0].times_low(inverse), zero).0;
            inverse = inverse.times_low(left);
        }
        let inverse = zero.less(inverse, zero).0;
        let mut power = vec![zero; n.len()];
        power[0] = W::ONE;
        let mut spare = power.clone();
        let mut twice = |n: &[W], power: &mut Vec<W>| {
            for _ in 0..n.len() * W::BYTES * 8 {
                let mut over = zero;
                for p in power.iter_mut() {
                    (*p, over) = p.double(over);
                }
                within(power, over, n, &mut spare);
            }
        };
        twice(&n, &mut power);
        let one = power.clone();
        twice(&n, &mut power);
        Some(Odd {
            n,
            inverse,
            one,
            square: power,
        })
    }
    /// One of the two must be below the number, the other only as long.
    pub fn times(&self, a: &[W], b: &[W]) -> Vec<W> {
        let size = self.n.len();
        let mut spare = vec![W::default(); size];
        let mut out = vec![W::default(); size];
        self.times_into(a, b, &mut out, &mut spare);
        out
    }
    fn times_into(&self, a: &[W], b: &[W], out: &mut [W], spare: &mut [W]) {
        let size = self.n.len();
        let (n, b, out) = (&self.n[..size], &b[..size], &mut out[..size]);
        out.fill(W::default());
        let mut top = W::default();
        for &x in &a[..size] {
            let (low, mut one) = x.times(b[0], out[0], W::default());
            let by = low.times_low(self.inverse);
            let (_, mut two) = by.times(n[0], low, W::default());
            for j in 1..size {
                let low;
                (low, one) = x.times(b[j], out[j], one);
                (out[j - 1], two) = by.times(n[j], low, two);
            }
            (out[size - 1], top) = top.plus(one, two);
        }
        within(out, top, n, spare);
    }
    /// Any number in the form that is counted with here.
    pub fn enter(&self, x: &[W]) -> Vec<W> {
        let size = self.n.len();
        let mut out = vec![W::default(); size];
        let mut spare = out.clone();
        for part in x.chunks(size).rev() {
            let mut part = part.to_vec();
            part.resize(size, W::default());
            out = self.times(&out, &self.square);
            let part = self.times(&part, &self.square);
            let mut over = W::default();
            for (o, p) in out.iter_mut().zip(part) {
                (*o, over) = o.plus(p, over);
            }
            within(&mut out, over, &self.n, &mut spare);
        }
        out
    }
    pub fn leave(&self, x: &[W]) -> Vec<W> {
        let mut one = vec![W::default(); self.n.len()];
        one[0] = W::ONE;
        self.times(x, &one)
    }
    /// `a - b`, counted by the number.
    pub fn minus(&self, a: &[W], b: &[W]) -> Vec<W> {
        let mut under = W::default();
        let mut out = Vec::with_capacity(a.len());
        for (&a, &b) in a.iter().zip(b) {
            let d;
            (d, under) = a.less(b, under);
            out.push(d);
        }
        let (mask, mut over) = (W::mask(under), W::default());
        for (o, &n) in out.iter_mut().zip(&self.n) {
            (*o, over) = o.plus(W::one_of(mask, n, W::default()), over);
        }
        out
    }
    /// `x` to the power of the number in these bytes. Four of its bits are done
    /// at a time, and all of the table is read for each.
    pub fn power(&self, x: &[W], by: &[u8]) -> Vec<W> {
        let mut table = vec![self.one.clone(), x.to_vec()];
        for i in 2..16 {
            table.push(self.times(&table[i - 1], x));
        }
        let size = self.n.len();
        let mut out = self.one.clone();
        let (mut next, mut spare) = (out.clone(), out.clone());
        let mut chosen = out.clone();
        for four in by.iter().flat_map(|b| [b >> 4, b & 15]) {
            for _ in 0..4 {
                self.times_into(&out, &out, &mut next, &mut spare);
                std::mem::swap(&mut out, &mut next);
            }
            chosen.fill(W::default());
            for (i, t) in table.iter().enumerate() {
                let is = W::from_bytes(&[i as u8]).same(W::from_bytes(&[four]));
                let mask = W::mask(is);
                for (c, &t) in chosen[..size].iter_mut().zip(&t[..size]) {
                    *c = W::one_of(mask, t, *c);
                }
            }
            self.times_into(&out, &chosen, &mut next, &mut spare);
            std::mem::swap(&mut out, &mut next);
        }
        out
    }
    /// The same for a power that everybody may know, whose bits can be told
    /// from the time that this takes.
    pub fn open_power(&self, x: &[W], by: u64) -> Vec<W> {
        let mut out = self.one.clone();
        for i in (0..u64::BITS - by.leading_zeros()).rev() {
            out = self.times(&out, &out);
            if by >> i & 1 == 1 {
                out = self.times(&out, x);
            }
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use kobo_js::atom::View;
    use kobo_js::bigint::BigInt;

    /// Numbers of all kinds, among them those that are nearly all ones or
    /// zeros, where something goes over from word to word.
    fn numbers(size: usize, seed: &mut u64) -> Vec<u8> {
        let mut next = || {
            *seed ^= *seed << 13;
            *seed ^= *seed >> 7;
            *seed ^= *seed << 17;
            *seed
        };
        let kind = next() % 4;
        let byte = |r: u64| match (kind, r % 16) {
            (0, 1..) => 0xff,
            (1, 1..) => 0,
            _ => (r >> 8) as u8,
        };
        (0..size).map(|_| byte(next())).collect()
    }
    fn big(bytes: &[u8]) -> BigInt {
        let digits: String = bytes.iter().map(|b| format!("{b:02x}")).collect();
        BigInt::parse(View::Latin1(digits.as_bytes()), 16).expect("it is a number")
    }
    fn is(ours: &[u8], theirs: &BigInt) {
        assert!(big(ours).cmp(theirs).is_eq());
    }
    fn agrees<W: Word>() {
        let mut seed = 0x9e37_79b9_7f4a_7c15;
        for size in [4, 8, 12, 20, 32, 33, 64] {
            for _ in 0..40 {
                let mut n = numbers(size, &mut seed);
                n[0] |= 1;
                n[size - 1] |= 1;
                let (a, b) = (numbers(size, &mut seed), numbers(size * 2, &mut seed));
                let by = numbers(5, &mut seed);
                let (big_n, big_a, big_b) = (big(&n), big(&a), big(&b));
                let odd = Odd::<W>::new(read(&n)).expect("it is odd");
                let (x, y) = (odd.enter(&read(&a)), odd.enter(&read(&b)));
                let out = |x: &[W]| write(&odd.leave(x), size);
                let left = |x: BigInt| x.rem(&big_n).expect("it is not zero");
                is(&out(&y), &left(big(&b)));
                let both = big_a.mul(&big_b).expect("it is short enough");
                is(
                    &out(&odd.times(&x, &y)),
                    &left(both.rem(&big_n).expect("not zero")),
                );
                let sum = odd.minus(
                    &odd.minus(&x, &y),
                    &odd.minus(&vec![W::default(); x.len()], &y),
                );
                assert_eq!(sum, x);
                let mut power = BigInt::from_u64(1);
                for bit in by
                    .iter()
                    .flat_map(|b| (0..8).rev().map(move |i| b >> i & 1))
                {
                    power = left(power.mul(&power).expect("short"));
                    if bit == 1 {
                        power = left(power.mul(&big_a).expect("short"));
                    }
                }
                is(&out(&odd.power(&x, &by)), &power);
                let few = by.iter().fold(0, |n, &b| n << 8 | u64::from(b));
                assert_eq!(odd.open_power(&x, few), odd.power(&x, &by));
                let (often, rest) = divide::<W>(&read(&b), &read(&n));
                is(&write(&rest, size), &left(big(&b)));
                let mut back = product(&often, &read(&n));
                add(&mut back, &rest);
                is(&write(&back, size * 3), &big_b);
                subtract(&mut back, &rest);
                assert!(same(
                    &divide(&back, &read(&n)).1,
                    &vec![W::default(); rest.len()]
                ));
            }
        }
    }
    #[test]
    fn numbers_come_out_as_in_the_slower_way_with_words_of_either_size() {
        agrees::<u32>();
        agrees::<u64>();
    }
    #[test]
    fn only_odd_numbers_above_one_can_be_counted_by() {
        assert!(Odd::<u32>::new(vec![]).is_none());
        assert!(Odd::<u32>::new(vec![1]).is_none());
        assert!(Odd::<u32>::new(vec![6]).is_none());
        assert!(Odd::<u32>::new(vec![3, 0]).is_none());
        assert!(Odd::<u32>::new(vec![1, 1]).is_some());
    }
}
