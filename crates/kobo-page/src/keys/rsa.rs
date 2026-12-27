//! What can be done with somebody else's RSA key: to see whether a signature
//! is theirs, and to write to them. Neither knows a secret of ours, so it does
//! not matter that the time it takes tells something of the numbers.

use crate::digest::{digest, Sha};
use kobo_js::atom::View;
use kobo_js::bigint::BigInt;

/// The two numbers of the key, without zeros in front.
#[derive(Clone, PartialEq)]
pub struct Public {
    pub n: Vec<u8>,
    pub e: Vec<u8>,
}
/// Longer keys take a slow machine seconds, and nobody has them.
const MOST: usize = 8192 / 8;

impl Public {
    pub fn new(n: &[u8], e: &[u8]) -> Option<Public> {
        let bare = |b: &[u8]| {
            let from = b.iter().position(|&x| x != 0).unwrap_or(b.len());
            b[from..].to_vec()
        };
        let (n, e) = (bare(n), bare(e));
        let odd = |b: &[u8]| b.last().is_some_and(|b| b & 1 == 1);
        let fits = (32..=MOST).contains(&n.len()) && e.len() <= 8;
        (fits && odd(&n) && odd(&e) && e != [1]).then_some(Public { n, e })
    }
    pub fn bits(&self) -> usize {
        self.n.len() * 8 - self.n[0].leading_zeros() as usize
    }
    /// The number that these bytes are, to the power of the key.
    fn power(&self, of: &[u8]) -> Option<Vec<u8>> {
        let n = big(&self.n);
        let of = big(of);
        if of.cmp(&n).is_ge() {
            return None;
        }
        let mut out = BigInt::from_u64(1);
        for bit in self
            .e
            .iter()
            .flat_map(|b| (0..8).rev().map(move |i| b >> i & 1))
        {
            out = out.mul(&out).ok()?.rem(&n)?;
            if bit == 1 {
                out = out.mul(&of).ok()?.rem(&n)?;
            }
        }
        Some(bytes(&out, self.n.len()))
    }
    /// Whether it is a signature of the data by the first standard, 1.5.
    pub fn signed(&self, sha: Sha, data: &[u8], signature: &[u8]) -> bool {
        if signature.len() != self.n.len() {
            return false;
        }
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
        if self.n.len() < end.len() + 11 {
            return false;
        }
        let mut whole = vec![0, 1];
        whole.resize(self.n.len() - end.len() - 1, 0xff);
        whole.push(0);
        whole.extend(end);
        self.power(signature).is_some_and(|m| m == whole)
    }
    /// The same by the newer one, PSS.
    pub fn signed_pss(&self, sha: Sha, salt: usize, data: &[u8], signature: &[u8]) -> bool {
        let hash = digest(sha, data);
        let bits = self.bits() - 1;
        let size = bits.div_ceil(8);
        if signature.len() != self.n.len() || size < hash.len() + salt + 2 {
            return false;
        }
        let Some(whole) = self.power(signature) else {
            return false;
        };
        let whole = &whole[whole.len() - size..];
        let (db, rest) = whole.split_at(size - hash.len() - 1);
        let (h, last) = rest.split_at(hash.len());
        let unused = 0xffu8 >> (8 * size - bits);
        if last != [0xbc] || db[0] & !unused != 0 {
            return false;
        }
        let mut db = db.to_vec();
        mask(sha, h, &mut db);
        db[0] &= unused;
        let at = db.len() - salt;
        let is_empty = db[..at - 1].iter().all(|&b| b == 0) && db[at - 1] == 1;
        let mut again = vec![0; 8];
        again.extend(&hash);
        again.extend(&db[at..]);
        is_empty && digest(sha, &again) == h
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
        let mut whole = vec![0];
        whole.extend(seed);
        whole.extend(db);
        self.power(&whole)
    }
}
/// Changes bytes by others that are made of a seed.
fn mask(sha: Sha, seed: &[u8], to: &mut [u8]) {
    let mut seed = seed.to_vec();
    let bare = seed.len();
    let size = digest(sha, &[]).len();
    for (i, part) in to.chunks_mut(size).enumerate() {
        seed.truncate(bare);
        seed.extend((i as u32).to_be_bytes());
        let by = digest(sha, &seed);
        part.iter_mut().zip(by).for_each(|(a, b)| *a ^= b);
    }
}
fn big(bytes: &[u8]) -> BigInt {
    let digits: String = bytes.iter().map(|b| format!("{b:02x}")).collect();
    BigInt::parse(View::Latin1(digits.as_bytes()), 16).unwrap_or(BigInt::from_u64(0))
}
fn bytes(n: &BigInt, size: usize) -> Vec<u8> {
    let digits = n.to_string_radix(16);
    let digits = format!("{digits:0>width$}", width = size * 2);
    let value = |c: u8| (c as char).to_digit(16).unwrap_or(0) as u8;
    let pairs = digits.as_bytes().chunks(2);
    pairs.map(|p| value(p[0]) << 4 | value(p[1])).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    const N: &str = "\
        4XbH_aMcscWKtCKUGeXX0i2JX4kioRndYGrIjWR8V7VUrRslJ95ui84UR0XIcbn5POY_J7Mc418ZXd3e\
        WIXZS03I6d4nlUm3Jom9iX93u5n8xQooBbRsOeky-4FwHqwEP0Xi_iy1LGIiMeClTZL3toEYIW0ir2Et\
        kOQE5VWAXM8";
    const D: &str = "\
        v4FW6bdMPiteXxcn2L-Di8Cl-IHQ6inAAY9x_bcmbpFU9RwjeTPTjehjDQ7W7NJcQ0AG0L-wf-hc8X_s\
        xiAaqeV4r4ouCYyNjG3kB-NR0twpr1btd3a8QoSCUSitW3JkC0sqLgILZZyxyORKQLAzan0EBnl-k2dJ\
        IM47tjKvbFE";

    #[test]
    fn what_is_sealed_is_read_with_the_other_number_of_the_key() {
        let read = |t: &str| {
            let t = t.replace('-', "+").replace('_', "/");
            crate::encoding::from_base64(t.encode_utf16()).expect("it is base 64")
        };
        let open = Public::new(&read(N), &[1, 0, 1]).expect("a key");
        let sealed = open
            .seal(Sha::One, b"to", b"some words", &[7; 20])
            .expect("it fits");
        // The secret number does for the owner what the other does for us.
        let own = Public {
            n: open.n.clone(),
            e: read(D),
        };
        let mut whole = own.power(&sealed).expect("it is smaller");
        assert_eq!(whole.remove(0), 0);
        let (seed, db) = whole.split_at_mut(20);
        mask(Sha::One, db, seed);
        assert_eq!(seed, [7; 20]);
        mask(Sha::One, seed, db);
        assert_eq!(db[..20], digest(Sha::One, b"to"));
        assert!(db.ends_with(b"\x00\x01some words"));
        assert!(open.seal(Sha::One, b"", &[0; 87], &[7; 20]).is_none());
    }
}
