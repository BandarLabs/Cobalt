//! The digests of the `integrity` attribute: SHA-256, SHA-384 and SHA-512.

/// The first bits of the roots of the first primes, which is what both
/// functions take their constants from.
fn root(n: u64, cube: bool) -> u64 {
    // The largest x with x^2 or x^3 at most n * 2^128 or n * 2^192, bit by bit.
    let mut x: u128 = 0;
    for bit in (0..68).rev() {
        let y = x | 1 << bit;
        if at_most(y, n, cube) {
            x = y;
        }
    }
    x as u64
}
/// Whether (y / 2^64)^2, or the cube, is at most n.
fn at_most(y: u128, n: u64, cube: bool) -> bool {
    let y = [y as u32, (y >> 32) as u32, (y >> 64) as u32];
    let mut p = vec![1u32];
    for _ in 0..if cube { 3 } else { 2 } {
        let mut out = vec![0u32; p.len() + 3];
        for (i, &a) in p.iter().enumerate() {
            let mut carry = 0u64;
            for (j, &b) in y.iter().enumerate() {
                let t = u64::from(a) * u64::from(b) + u64::from(out[i + j]) + carry;
                out[i + j] = t as u32;
                carry = t >> 32;
            }
            out[i + 3] = carry as u32;
        }
        p = out;
    }
    let whole = if cube { 6 } else { 4 };
    let above = p[whole..]
        .iter()
        .rev()
        .fold(0u64, |a, &x| a << 32 | u64::from(x));
    above < n
}
fn primes() -> impl Iterator<Item = u64> {
    (2u64..).filter(|&n| (2..n).take_while(|d| d * d <= n).all(|d| n % d != 0))
}

pub fn sha256(data: &[u8]) -> Vec<u8> {
    let k: Vec<u32> = primes()
        .take(64)
        .map(|p| (root(p, true) >> 32) as u32)
        .collect();
    let mut h: Vec<u32> = primes()
        .take(8)
        .map(|p| (root(p, false) >> 32) as u32)
        .collect();
    let mut tail = vec![0x80];
    while (data.len() + tail.len()) % 64 != 56 {
        tail.push(0);
    }
    tail.extend((data.len() as u64 * 8).to_be_bytes());
    let cut = data.len() / 64 * 64;
    let end = [&data[cut..], &tail].concat();
    for block in data[..cut].chunks(64).chain(end.chunks(64)) {
        let mut w: Vec<u32> = block
            .chunks(4)
            .map(|c| c.iter().fold(0, |a, &b| a << 8 | u32::from(b)))
            .collect();
        for i in 16..64 {
            let (a, b) = (w[i - 15], w[i - 2]);
            let s0 = a.rotate_right(7) ^ a.rotate_right(18) ^ a >> 3;
            let s1 = b.rotate_right(17) ^ b.rotate_right(19) ^ b >> 10;
            w.push(
                w[i - 16]
                    .wrapping_add(s0)
                    .wrapping_add(w[i - 7])
                    .wrapping_add(s1),
            );
        }
        let mut v = h.clone();
        for i in 0..64 {
            let e = v[4];
            let s1 = e.rotate_right(6) ^ e.rotate_right(11) ^ e.rotate_right(25);
            let t1 = v[7]
                .wrapping_add(s1)
                .wrapping_add(e & v[5] ^ !e & v[6])
                .wrapping_add(k[i])
                .wrapping_add(w[i]);
            let a = v[0];
            let s0 = a.rotate_right(2) ^ a.rotate_right(13) ^ a.rotate_right(22);
            let t2 = s0.wrapping_add(a & v[1] ^ a & v[2] ^ v[1] & v[2]);
            v.rotate_right(1);
            v[4] = v[4].wrapping_add(t1);
            v[0] = t1.wrapping_add(t2);
        }
        for (h, v) in h.iter_mut().zip(v) {
            *h = h.wrapping_add(v);
        }
    }
    h.iter().flat_map(|x| x.to_be_bytes()).collect()
}
pub fn sha512(data: &[u8]) -> Vec<u8> {
    let start = primes().take(8).map(|p| root(p, false)).collect();
    long(data, start)
}
pub fn sha384(data: &[u8]) -> Vec<u8> {
    let start = primes().skip(8).take(8).map(|p| root(p, false)).collect();
    let mut out = long(data, start);
    out.truncate(48);
    out
}
fn long(data: &[u8], mut h: Vec<u64>) -> Vec<u8> {
    let k: Vec<u64> = primes().take(80).map(|p| root(p, true)).collect();
    let mut tail = vec![0x80];
    while (data.len() + tail.len()) % 128 != 112 {
        tail.push(0);
    }
    tail.extend((data.len() as u128 * 8).to_be_bytes());
    let cut = data.len() / 128 * 128;
    let end = [&data[cut..], &tail].concat();
    for block in data[..cut].chunks(128).chain(end.chunks(128)) {
        let mut w: Vec<u64> = block
            .chunks(8)
            .map(|c| c.iter().fold(0, |a, &b| a << 8 | u64::from(b)))
            .collect();
        for i in 16..80 {
            let (a, b) = (w[i - 15], w[i - 2]);
            let s0 = a.rotate_right(1) ^ a.rotate_right(8) ^ a >> 7;
            let s1 = b.rotate_right(19) ^ b.rotate_right(61) ^ b >> 6;
            w.push(
                w[i - 16]
                    .wrapping_add(s0)
                    .wrapping_add(w[i - 7])
                    .wrapping_add(s1),
            );
        }
        let mut v = h.clone();
        for i in 0..80 {
            let e = v[4];
            let s1 = e.rotate_right(14) ^ e.rotate_right(18) ^ e.rotate_right(41);
            let t1 = v[7]
                .wrapping_add(s1)
                .wrapping_add(e & v[5] ^ !e & v[6])
                .wrapping_add(k[i])
                .wrapping_add(w[i]);
            let a = v[0];
            let s0 = a.rotate_right(28) ^ a.rotate_right(34) ^ a.rotate_right(39);
            let t2 = s0.wrapping_add(a & v[1] ^ a & v[2] ^ v[1] & v[2]);
            v.rotate_right(1);
            v[4] = v[4].wrapping_add(t1);
            v[0] = t1.wrapping_add(t2);
        }
        for (h, v) in h.iter_mut().zip(v) {
            *h = h.wrapping_add(v);
        }
    }
    h.iter().flat_map(|x| x.to_be_bytes()).collect()
}

/// One digest of an `integrity` value, with how strong its kind is. `None` for
/// what is not written as one, which counts as if it were not there.
fn digest_in(item: &str) -> Option<(u8, &str)> {
    let item = item.split('?').next().unwrap_or("");
    let (name, digest) = item.split_once('-')?;
    let strength = match name.to_ascii_lowercase().as_str() {
        "sha256" => 1,
        "sha384" => 2,
        "sha512" => 3,
        _ => return None,
    };
    let signs = digest.trim_end_matches('=');
    let is_sign = |b: u8| b.is_ascii_alphanumeric() || matches!(b, b'+' | b'/' | b'-' | b'_');
    let is_written = !signs.is_empty() && signs.bytes().all(is_sign);
    (is_written && digest.len() - signs.len() <= 2).then_some((strength, digest))
}
/// Whether an `integrity` value says anything at all.
pub fn names_any(integrity: &str) -> bool {
    let mut all = integrity.split_ascii_whitespace();
    all.any(|item| digest_in(item).is_some())
}
/// Whether an answer is what its own server says that it is, in
/// `Unencoded-Digest`. Nearly none has that, and then nothing is counted.
pub fn is_as_sent(headers: &[(String, String)], bytes: &[u8]) -> bool {
    let Some(all) = sent_digests(headers) else {
        return true;
    };
    all.iter().all(|(name, digest)| {
        let own = match name.as_str() {
            "sha-256" => sha256(bytes),
            _ => sha512(bytes),
        };
        super::data::base64(digest.as_bytes()).is_some_and(|d| d == own)
    })
}
/// Whether [`is_as_sent`] is going to look at the whole of an answer.
pub fn is_described(headers: &[(String, String)]) -> bool {
    sent_digests(headers).is_some()
}
fn sent_digests(headers: &[(String, String)]) -> Option<Vec<(String, String)>> {
    use crate::structured::{dictionary, joined, Bare, Member};
    let all = dictionary(&joined(headers, "unencoded-digest")?)?;
    let all: Vec<_> = { all.into_iter() }
        .filter_map(|(name, member)| match member {
            Member::One(item) if matches!(&*name, "sha-256" | "sha-512") => match item.bare {
                Bare::Bytes(digest) => Some((name, digest)),
                _ => None,
            },
            _ => None,
        })
        .collect();
    (!all.is_empty()).then_some(all)
}

/// Whether some bytes are what an `integrity` value promises. Only the
/// strongest kind of digest named counts, and a value that names none says
/// nothing.
pub fn matches(bytes: &[u8], integrity: &str) -> bool {
    let mut strongest = 0;
    let mut wanted: Vec<Vec<u8>> = Vec::new();
    for item in integrity.split_ascii_whitespace() {
        let Some((strength, digest)) = digest_in(item) else {
            continue;
        };
        // Both alphabets of base64 are in use.
        let plain = digest.replace('-', "+").replace('_', "/");
        let digest = super::data::base64(plain.as_bytes()).unwrap_or_default();
        if strength > strongest {
            strongest = strength;
            wanted.clear();
        }
        if strength == strongest {
            wanted.push(digest);
        }
    }
    let own = match strongest {
        0 => return true,
        1 => sha256(bytes),
        2 => sha384(bytes),
        _ => sha512(bytes),
    };
    wanted.contains(&own)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hex(b: &[u8]) -> String {
        b.iter().map(|b| format!("{b:02x}")).collect()
    }
    #[test]
    fn a_digest_that_is_not_written_as_one_says_nothing() {
        for none in [
            "",
            "sha256",
            "sha256-",
            "sha256-...",
            "md5-AAAA",
            "?sha256-AA==",
        ] {
            assert!(!names_any(none) && matches(b"abc", none), "{none}");
        }
        let good = "sha256-ungWv48Bz+pBQUDeXa4iI7ADYaOWF3qctBD/YfIAFa0=";
        assert!(names_any(good) && matches(b"abc", good) && !matches(b"abd", good));
    }
    #[test]
    fn a_server_says_what_its_answer_is_in_a_header() {
        let says = |v: &str| vec![("Unencoded-Digest".to_string(), v.to_string())];
        let good = "sha-256=:ungWv48Bz+pBQUDeXa4iI7ADYaOWF3qctBD/YfIAFa0=:";
        assert!(is_as_sent(&says(good), b"abc"));
        assert!(!is_as_sent(&says(good), b"abd"));
        assert!(!is_as_sent(
            &says(&format!("{good}, sha-512=:AAAA:")),
            b"abc"
        ));
        assert!(!is_described(&says("md5=:AAAA:")) && !is_described(&says("sha-256=x")));
    }
    #[test]
    fn digests_are_those_the_standard_gives_as_examples() {
        assert_eq!(
            hex(&sha256(b"abc")),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
        assert_eq!(
            hex(&sha384(b"abc")),
            "cb00753f45a35e8bb5a03d699ac65007272c32ab0eded1631a8b605a43ff5bed8086072ba1e7cc2358baeca134c825a7"
        );
        assert_eq!(
            hex(&sha512(b"abc")),
            "ddaf35a193617abacc417349ae20413112e6fa4e89a97ea20a9eeee64b55d39a2192992a274fc1a836ba3c23a3feebbd454d4423643ce80e2a9ac94fa54ca49f"
        );
        assert_eq!(
            hex(&sha256(&[b'a'; 200])),
            hex(&sha256(&"a".repeat(200).into_bytes()))
        );
    }
}
