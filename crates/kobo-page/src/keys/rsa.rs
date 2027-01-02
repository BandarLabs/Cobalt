//! RSA: what everybody can do with somebody's open numbers, and what only the
//! owner can with the secret ones.
//!
//! All that touches a secret number goes through [`super::odd`], which takes
//! the same time for each. What is taken out of a sealed message is looked
//! through in the same way, as an answer about how it is wrong, or how soon
//! that was found, is enough to open messages of others with.

use super::odd::{add, divide, product, read, same, subtract, words, write, Odd, Own};
use crate::digest::{digest, Sha};
use std::hint::black_box;

/// The two numbers of the key, without zeros in front.
#[derive(Clone, PartialEq, Debug)]
pub struct Public {
    pub n: Vec<u8>,
    pub e: Vec<u8>,
}
/// Longer keys take a slow machine seconds, and nobody has them.
const MOST: usize = 8192 / 8;
/// Bytes in the shortest one.
const LEAST: usize = 32;

fn bare(b: &[u8]) -> Vec<u8> {
    let from = b.iter().position(|&x| x != 0).unwrap_or(b.len());
    b[from..].to_vec()
}
fn is_odd(b: &[u8]) -> bool {
    b.last().is_some_and(|b| b & 1 == 1)
}
fn is_exponent(e: &[u8]) -> bool {
    is_odd(e) && e != [1] && e.len() <= 8
}

impl Public {
    pub fn new(n: &[u8], e: &[u8]) -> Option<Public> {
        let (n, e) = (bare(n), bare(e));
        let fits = (LEAST..=MOST).contains(&n.len());
        (fits && is_odd(&n) && is_exponent(&e)).then_some(Public { n, e })
    }
    pub fn bits(&self) -> usize {
        self.n.len() * 8 - self.n[0].leading_zeros() as usize
    }
    /// The number that these bytes are, to the power of the key. It has to be
    /// below the first number of the key.
    fn power(&self, of: &[u8]) -> Option<Vec<u8>> {
        (of.len() == self.n.len() && of < &self.n[..]).then_some(())?;
        let n = Odd::<Own>::new(read(&self.n))?;
        let e = self.e.iter().fold(0, |n, &b| n << 8 | u64::from(b));
        let out = n.open_power(&n.enter(&read(of)), e);
        Some(write(&n.leave(&out), self.n.len()))
    }
    /// A digest as the first standard, 1.5, has it signed.
    fn padded(&self, sha: Sha, data: &[u8]) -> Option<Vec<u8>> {
        // The digest behind the name of its kind, as DER.
        let name: &[u8] = match sha {
            Sha::One => b"\x30\x21\x30\x09\x06\x05\x2b\x0e\x03\x02\x1a\x05\x00\x04\x14",
            Sha::S256 => {
                b"\x30\x31\x30\x0d\x06\x09\x60\x86\x48\x01\x65\x03\x04\x02\x01\x05\x00\x04\x20"
            }
            Sha::S384 => {
                b"\x30\x41\x30\x0d\x06\x09\x60\x86\x48\x01\x65\x03\x04\x02\x02\x05\x00\x04\x30"
            }
            Sha::S512 => {
                b"\x30\x51\x30\x0d\x06\x09\x60\x86\x48\x01\x65\x03\x04\x02\x03\x05\x00\x04\x40"
            }
        };
        let mut end = name.to_vec();
        end.extend(digest(sha, data));
        (self.n.len() >= end.len() + 11).then_some(())?;
        let mut whole = vec![0, 1];
        whole.resize(self.n.len() - end.len() - 1, 0xff);
        whole.push(0);
        whole.extend(end);
        Some(whole)
    }
    /// Whether it is a signature of the data by the first standard.
    pub fn signed(&self, sha: Sha, data: &[u8], signature: &[u8]) -> bool {
        let whole = self.padded(sha, data);
        whole.is_some() && self.power(signature) == whole
    }
    /// The size of what is signed by the newer one, PSS, and the bits of its
    /// first byte that are used. `None` when the digest and a salt of this
    /// length do not fit.
    fn room(&self, sha: Sha, salt: usize) -> Option<(usize, u8)> {
        let bits = self.bits() - 1;
        let size = bits.div_ceil(8);
        let needs = salt.checked_add(sha.sizes().0 / 8 + 2)?;
        (size >= needs).then_some((size, 0xffu8 >> (8 * size - bits)))
    }
    /// The digest that goes with a salt.
    fn salted(sha: Sha, hash: &[u8], salt: &[u8]) -> Vec<u8> {
        digest(sha, &[&[0; 8], hash, salt].concat())
    }
    /// The same as [`Public::signed`] by the newer one.
    pub fn signed_pss(&self, sha: Sha, salt: usize, data: &[u8], signature: &[u8]) -> bool {
        let Some((size, used)) = self.room(sha, salt) else {
            return false;
        };
        let Some(whole) = self.power(signature) else {
            return false;
        };
        let hash = digest(sha, data);
        let (over, whole) = whole.split_at(whole.len() - size);
        let (db, rest) = whole.split_at(size - hash.len() - 1);
        let (h, last) = rest.split_at(hash.len());
        if over.iter().any(|&b| b != 0) || last != [0xbc] || db[0] & !used != 0 {
            return false;
        }
        let mut db = db.to_vec();
        mask(sha, h, &mut db);
        db[0] &= used;
        let at = db.len() - salt;
        let is_empty = db[..at - 1].iter().all(|&b| b == 0) && db[at - 1] == 1;
        is_empty && Public::salted(sha, &hash, &db[at..]) == h
    }
    /// Writes something that only the owner of the key can read (OAEP).
    pub fn seal(&self, sha: Sha, label: &[u8], data: &[u8], seed: &[u8]) -> Option<Vec<u8>> {
        let mut db = digest(sha, label);
        let size = db.len();
        let room = self.n.len().checked_sub(2 * size + 2)?;
        if data.len() > room || seed.len() != size {
            return None;
        }
        db.resize(size + room - data.len(), 0);
        db.push(1);
        db.extend(data);
        mask(sha, seed, &mut db);
        let mut seed = seed.to_vec();
        mask(sha, &db, &mut seed);
        self.power(&[&[0], &*seed, &*db].concat())
    }
}
/// Changes bytes by others that are made of a seed.
fn mask(sha: Sha, seed: &[u8], to: &mut [u8]) {
    let mut seed = seed.to_vec();
    let bare = seed.len();
    for (i, part) in to.chunks_mut(sha.sizes().0 / 8).enumerate() {
        seed.truncate(bare);
        seed.extend((i as u32).to_be_bytes());
        let by = digest(sha, &seed);
        part.iter_mut().zip(by).for_each(|(a, b)| *a ^= b);
    }
}

/// The names of the secret numbers in the order in which they are written.
pub const SECRETS: [&str; 6] = ["d", "p", "q", "dp", "dq", "qi"];
/// A key with its secret numbers: the one that undoes the open one, the two
/// primes, what is left of the first by each prime less one, and what undoes
/// the second prime when it is counted by the first.
#[derive(PartialEq)]
pub struct Private {
    pub open: Public,
    pub secrets: [Vec<u8>; 6],
}
/// Takes one from an odd number.
fn before(n: &[Own]) -> Vec<Own> {
    let mut n = n.to_vec();
    n[0] &= !1;
    n
}
/// What is left of one number by another, with as many words as this has.
fn left(a: &[Own], by: &[Own]) -> Vec<Own> {
    divide(a, by).1
}
fn is_one(n: &[Own]) -> bool {
    let mut one = vec![0; n.len()];
    one[0] = 1;
    same(n, &one)
}
impl Private {
    /// The key if its numbers belong together. That the primes are primes is
    /// not seen here; if they are not, nothing can be done with the key, as
    /// each result is tried with the open numbers.
    pub fn new(open: Public, secrets: [Vec<u8>; 6]) -> Option<Private> {
        let secrets = secrets.map(|s| bare(&s));
        let fits = secrets.iter().all(|s| s.len() <= open.n.len());
        let [d, p, q, dp, dq, qi] = &secrets;
        let is_prime = |p: &[u8]| is_odd(p) && p != [1];
        (fits && is_prime(p) && is_prime(q)).then_some(())?;
        let [d, p, q, dp, dq, qi] = [d, p, q, dp, dq, qi].map(|s| read::<Own>(s));
        let mut n = product(&p, &q);
        let all = words::<Own>(&open.n);
        n[all.min(p.len() + q.len())..]
            .iter()
            .all(|&w| w == 0)
            .then_some(())?;
        n.resize(all, 0);
        let both = product(&d, &read(&open.e));
        let goes = |p: &[Own], dp: &[Own]| {
            let less = before(p);
            let own = left(&d, &less);
            let mut dp = dp.to_vec();
            dp.resize(own.len().max(dp.len()), 0);
            same(&own, &dp) && is_one(&left(&both, &less))
        };
        let fits = same(&n, &read(&open.n)) && goes(&p, &dp) && goes(&q, &dq);
        (fits && qi.len() <= p.len() && is_one(&left(&product(&qi, &q), &p))).then_some(())?;
        Some(Private { open, secrets })
    }
    /// Undoes [`Public::power`]. It is done by each prime, which takes a fourth
    /// of the time, and put together. If anything went wrong in only one of
    /// them, the result would give the primes away, so it is tried first.
    fn power(&self, of: &[u8]) -> Option<Vec<u8>> {
        (of.len() == self.open.n.len() && of < &self.open.n[..]).then_some(())?;
        let [_, p, q, dp, dq, qi] = &self.secrets;
        let c = read(of);
        let by_p = Odd::<Own>::new(read(p))?;
        let by_q = Odd::<Own>::new(read(q))?;
        let one = by_p.power(&by_p.enter(&c), dp);
        let two = by_q.leave(&by_q.power(&by_q.enter(&c), dq));
        let more = by_p.minus(&one, &by_p.enter(&two));
        let mut qi = read(qi);
        qi.resize(more.len(), 0);
        let more = by_p.times(&more, &qi);
        let mut out = product(&more, &read(q));
        add(&mut out, &two);
        let out = write(&out, of.len());
        (self.open.power(&out)? == of).then_some(out)
    }
    pub fn sign(&self, sha: Sha, data: &[u8]) -> Option<Vec<u8>> {
        self.power(&self.open.padded(sha, data)?)
    }
    /// Whether a salt of this length has room in a signature of the newer kind.
    pub fn has_room(&self, sha: Sha, salt: usize) -> bool {
        self.open.room(sha, salt).is_some()
    }
    pub fn sign_pss(&self, sha: Sha, data: &[u8], salt: &[u8]) -> Option<Vec<u8>> {
        let (size, used) = self.open.room(sha, salt.len())?;
        let h = Public::salted(sha, &digest(sha, data), salt);
        let mut whole = vec![0; size - h.len() - salt.len() - 2];
        whole.push(1);
        whole.extend(salt);
        mask(sha, &h, &mut whole);
        whole[0] &= used;
        whole.extend(h);
        whole.push(0xbc);
        // A key may have one bit more than whole bytes.
        let mut all = vec![0; self.open.n.len() - size];
        all.append(&mut whole);
        self.power(&all)
    }
    /// Reads what [`Public::seal`] wrote.
    pub fn open(&self, sha: Sha, label: &[u8], sealed: &[u8]) -> Option<Vec<u8>> {
        let hash = digest(sha, label);
        let size = hash.len();
        (self.open.n.len() >= 2 * size + 2).then_some(())?;
        let mut whole = self.power(sealed)?;
        let (first, rest) = whole.split_at_mut(1);
        let (seed, db) = rest.split_at_mut(size);
        mask(sha, db, seed);
        mask(sha, seed, db);
        // Each byte is looked at, whatever the ones before it were. These are
        // all ones or nothing.
        let is_zero = |b: u8| black_box(((u32::from(b).wrapping_sub(1)) >> 8) as u8);
        let mut bad = first[0];
        bad = db.iter().zip(&hash).fold(bad, |bad, (a, b)| bad | a ^ b);
        let (mut found, mut from) = (0u8, 0u32);
        for (i, &b) in db.iter().enumerate().skip(size) {
            let is_one = is_zero(b ^ 1);
            bad |= !found & !is_one & !is_zero(b);
            let here = black_box(u32::from(!found & is_one & 1).wrapping_neg());
            from |= here & (i as u32 + 1);
            found |= is_one;
        }
        let is_good = black_box(bad | !found) == 0;
        is_good.then(|| db[from as usize..].to_vec())
    }
}

// ---- New keys ----

/// Longer ones would take a slow machine many minutes.
pub const MOST_MADE: usize = 4096;
/// A search for the two primes of a new key. That takes a slow machine seconds,
/// so it goes in steps, with room between them for all else.
pub struct Search {
    bits: usize,
    e: Vec<u8>,
    /// Products of small primes that fit into a word each.
    small: Vec<u32>,
    found: Vec<Vec<u8>>,
    /// A number that may be a prime, and how often it was tried.
    trying: Option<(Vec<u8>, u32)>,
}
/// What fills bytes with random ones. False when there are none.
pub type Random<'a> = &'a mut dyn FnMut(&mut [u8]) -> bool;

impl Search {
    pub fn new(bits: usize, e: &[u8]) -> Option<Search> {
        let e = bare(e);
        ((LEAST * 8..=MOST_MADE).contains(&bits) && is_exponent(&e)).then_some(())?;
        let mut small = vec![1u32];
        for p in (3u32..2000).step_by(2) {
            if (3..p).take_while(|d| d * d <= p).all(|d| p % d != 0) {
                match small.last_mut().filter(|s| s.checked_mul(p).is_some()) {
                    Some(s) => *s *= p,
                    None => small.push(p),
                }
            }
        }
        Some(Search {
            bits,
            e,
            small,
            found: Vec::new(),
            trying: None,
        })
    }
    /// Goes on for a moment. Gives the key once there is one, and an error when
    /// there cannot be.
    pub fn step(&mut self, random: Random) -> Result<Option<Private>, ()> {
        let Some((n, tried)) = &mut self.trying else {
            self.trying = self.draw(random)?.map(|n| (n, 0));
            return Ok(None);
        };
        // How often a number is tried that is no prime and passes each time is
        // less than one in 2^100 for such lengths, and far less for most.
        let enough = if n.len() * 8 < 500 { 24 } else { 8 };
        let mut by = vec![0; n.len()];
        random(&mut by).then_some(()).ok_or(())?;
        if !may_be_prime(n, &by) {
            self.trying = None;
            return Ok(None);
        }
        *tried += 1;
        if *tried < enough {
            return Ok(None);
        }
        self.found.extend(self.trying.take().map(|t| t.0));
        if self.found.len() < 2 {
            return Ok(None);
        }
        self.whole().ok_or(()).map(Some)
    }
    /// Draws numbers until one has no small prime in it, though not for long.
    fn draw(&self, random: Random) -> Result<Option<Vec<u8>>, ()> {
        let bits = match self.found.len() {
            0 => self.bits.div_ceil(2),
            _ => self.bits / 2,
        };
        for _ in 0..32 {
            let mut n = vec![0; bits.div_ceil(8)];
            random(&mut n).then_some(()).ok_or(())?;
            // The two highest bits are set, so that the product of both has all
            // the bits that were asked for. The two lowest make it easy to try
            // whether it is a prime.
            n[0] &= 0xff >> (n.len() * 8 - bits);
            for i in [bits - 1, bits - 2, 0, 1] {
                let at = n.len() - 1 - i / 8;
                n[at] |= 1 << (i % 8);
            }
            // Two that are close to each other are easy to find in the product.
            let is_far = self.found.first().is_none_or(|p| p[..12] != n[..12]);
            if is_far && !self.has_small(&n) && self.goes_with_e(&n) {
                return Ok(Some(n));
            }
        }
        Ok(None)
    }
    /// This stops at the first one, so it tells something of a number, but only
    /// of one that is thrown away.
    fn has_small(&self, n: &[u8]) -> bool {
        let n = read::<u32>(n);
        self.small.iter().any(|&s| {
            let left = n
                .iter()
                .rev()
                .fold(0u64, |left, &w| (left << 32 | u64::from(w)) % u64::from(s));
            let (mut a, mut b) = (s, left as u32);
            while b != 0 {
                (a, b) = (b, a % b);
            }
            a != 1
        })
    }
    fn e(&self) -> u64 {
        self.e.iter().fold(0, |n, &b| n << 8 | u64::from(b))
    }
    /// What is left of a number by the open exponent.
    fn by_e(&self, n: &[Own]) -> u64 {
        let left = left(n, &read(&self.e));
        write(&left, 8)
            .iter()
            .fold(0, |n, &b| n << 8 | u64::from(b))
    }
    /// Whether the exponent can be undone when it is counted by this prime.
    fn goes_with_e(&self, n: &[u8]) -> bool {
        undoing(self.by_e(&before(&read(n))), self.e()).is_some()
    }
    /// The key of the two primes.
    fn whole(&mut self) -> Option<Private> {
        let (q, p) = (self.found.pop()?, self.found.pop()?);
        let (big_p, big_q) = (read::<Own>(&p), read::<Own>(&q));
        let n = write(&product(&big_p, &big_q), self.bits.div_ceil(8));
        let (less_p, less_q) = (before(&big_p), before(&big_q));
        // The exponent is short, so that what undoes it is found with a few
        // short numbers: some multiple of `all`, and one more, is a multiple
        // of it.
        let mut all = product(&less_p, &less_q);
        let often = self.e() - undoing(self.by_e(&all), self.e())?;
        all = product(&all, &read(&often.to_be_bytes()));
        add(&mut all, &[1]);
        let d = divide(&all, &read(&self.e)).0;
        let mut two = big_p.clone();
        subtract(&mut two, &[2]);
        let by_p = Odd::new(big_p)?;
        let qi = by_p.leave(&by_p.power(&by_p.enter(&big_q), &write(&two, p.len())));
        let size = |n: Vec<Own>| write(&n, p.len().max(q.len()));
        let secrets = [
            write(&d, n.len()),
            p.clone(),
            q.clone(),
            size(left(&d, &less_p)),
            size(left(&d, &less_q)),
            size(qi),
        ];
        Private::new(Public::new(&n, &self.e)?, secrets)
    }
}
/// What gives 1 when it is multiplied by `n` and counted by `by`, if anything.
fn undoing(n: u64, by: u64) -> Option<u64> {
    let (mut a, mut b) = (i128::from(by), i128::from(n));
    let (mut x, mut y) = (0i128, 1i128);
    while b != 0 {
        let often = a / b;
        (a, b) = (b, a - often * b);
        (x, y) = (y, x - often * y);
    }
    (a == 1).then(|| x.rem_euclid(i128::from(by)) as u64)
}
/// Whether a number that is 3 more than a multiple of four passes for a prime
/// with this witness (Miller and Rabin). One that is no prime passes with less
/// than a fourth of them.
fn may_be_prime(n: &[u8], witness: &[u8]) -> bool {
    let Some(odd) = Odd::<Own>::new(read(n)) else {
        return false;
    };
    let half: Vec<u8> = {
        let mut below = 0;
        n.iter()
            .map(|&b| {
                let out = below << 7 | b >> 1;
                below = b & 1;
                out
            })
            .collect()
    };
    let x = odd.leave(&odd.power(&odd.enter(&read(witness)), &half));
    let mut less = read(n);
    subtract(&mut less, &x);
    is_one(&x) || is_one(&less)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn random(bytes: &mut [u8]) -> bool {
        getrandom::getrandom(bytes).is_ok()
    }
    fn made(bits: usize, e: &[u8]) -> Private {
        let mut search = Search::new(bits, e).expect("such keys can be made");
        loop {
            if let Some(k) = search.step(&mut random).expect("there are random numbers") {
                return k;
            }
        }
    }
    #[test]
    fn what_is_sealed_and_signed_with_a_new_key_is_opened_and_known() {
        for (bits, e) in [
            (1024, &[1, 0, 1][..]),
            (1029, &[3]),
            (1025, &[0, 0xff, 0xff, 0xff, 0xfb]),
        ] {
            let k = made(bits, e);
            assert_eq!(k.open.bits(), bits);
            let sealed = k.open.seal(Sha::One, b"to", b"some words", &[7; 20]);
            let sealed = sealed.expect("it fits");
            let opened = k.open(Sha::One, b"to", &sealed);
            assert_eq!(opened.as_deref(), Some(&b"some words"[..]));
            assert!(k.open(Sha::One, b"else", &sealed).is_none());
            assert!(k.open(Sha::S256, b"to", &sealed).is_none());
            assert!(k.open(Sha::One, b"to", &sealed[1..]).is_none());
            assert!(k.open(Sha::One, b"to", &vec![0xff; sealed.len()]).is_none());
            let s = k.sign(Sha::S256, b"data").expect("it can be signed");
            assert!(k.open.signed(Sha::S256, b"data", &s));
            assert!(!k.open.signed(Sha::S256, b"date", &s));
            for salt in [0, 20, 32] {
                let s = k.sign_pss(Sha::S256, b"data", &vec![9; salt]);
                let s = s.expect("it can be signed");
                assert!(k.open.signed_pss(Sha::S256, salt, b"data", &s));
                assert!(!k.open.signed_pss(Sha::S256, salt + 1, b"data", &s));
            }
            assert!(k.sign_pss(Sha::S512, b"data", &[0; 64]).is_none());
            assert!(!k.open.signed_pss(Sha::S256, usize::MAX, b"data", &s));
        }
    }
    #[test]
    fn nothing_is_opened_that_was_not_sealed_as_it_should_be() {
        let k = made(1024, &[3]);
        let wrap = |first: u8, mut db: Vec<u8>| {
            db.resize(107, 0);
            let mut seed = vec![5; 20];
            mask(Sha::One, &seed, &mut db);
            mask(Sha::One, &db, &mut seed);
            let whole = [&[first], &*seed, &*db].concat();
            k.open(Sha::One, b"", &k.open.power(&whole)?)
        };
        let hash = digest(Sha::One, b"");
        let with = |end: &[u8]| [&hash, end].concat();
        assert_eq!(wrap(0, with(&[0, 0, 1])), Some(vec![0; 84]));
        assert_eq!(wrap(0, with(&[1, 2])).map(|d| d[0]), Some(2));
        assert_eq!(wrap(1, with(&[0, 0, 1])), None);
        assert_eq!(wrap(0, with(&[0, 2, 1])), None);
        assert_eq!(wrap(0, with(&[])), None);
        assert_eq!(wrap(0, vec![1]), None);
    }
    #[test]
    fn a_key_whose_numbers_do_not_belong_together_is_none() {
        let k = made(512, &[1, 0, 1]);
        assert!(Private::new(k.open.clone(), k.secrets.clone()).is_some());
        for i in 0..6 {
            let mut secrets = k.secrets.clone();
            *secrets[i].last_mut().expect("it is not empty") ^= 2;
            assert!(Private::new(k.open.clone(), secrets).is_none(), "{i}");
            let mut secrets = k.secrets.clone();
            secrets[i].clear();
            assert!(Private::new(k.open.clone(), secrets).is_none(), "{i}");
        }
        assert!(Search::new(512, &[1]).is_none());
        assert!(Search::new(512, &[4]).is_none());
        assert!(Search::new(8, &[3]).is_none());
    }
}
