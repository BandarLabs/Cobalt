//! Ways of hiding and proving that few pages ask for yet: a cipher that proves
//! what it hides in one go, another that needs no help from the processor, and
//! what is built on the sponge of SHA-3. They cost a program some room, so one
//! for a small device leaves them out, see `rare-keys`.
//!
//! The parts that hide a secret, the block of AES, the stream and the turns of
//! the sponge, are those of libraries. What stands here puts them together.

use super::ciphers::{same, with_aes};
use super::given::Sponge;
use cbc::cipher::{BlockDecrypt, BlockEncrypt, KeyInit};
use chacha20::cipher::{KeyIvInit, StreamCipher};
use chacha20::ChaCha20;

// ---- AES-OCB, RFC 7253 ----

type Block = [u8; 16];

fn add(a: &mut Block, b: &Block) {
    a.iter_mut().zip(b).for_each(|(a, b)| *a ^= b);
}
/// Twice a block in the field of its bits. What falls out comes back in without
/// a question that would take longer for one block than for another.
fn double(b: Block) -> Block {
    let n = u128::from_be_bytes(b);
    (n << 1 ^ (n >> 127) * 0x87).to_be_bytes()
}
/// What each block is changed by before and after the cipher, for the number of
/// zeros that its own number ends in.
struct Steps {
    star: Block,
    dollar: Block,
    by_zeros: Vec<Block>,
}
impl Steps {
    fn new(zero: Block, blocks: usize) -> Steps {
        let dollar = double(zero);
        let mut by_zeros = vec![double(dollar)];
        while blocks >> by_zeros.len() > 0 {
            by_zeros.push(double(by_zeros[by_zeros.len() - 1]));
        }
        Steps {
            star: zero,
            dollar,
            by_zeros,
        }
    }
    /// The one for a block, of which the first is number 1.
    fn of(&self, block: usize) -> &Block {
        &self.by_zeros[block.trailing_zeros() as usize]
    }
}
/// A last piece that is no whole block, with a one behind it.
fn filled(part: &[u8]) -> Block {
    let mut out = [0; 16];
    out[..part.len()].copy_from_slice(part);
    out[part.len()] = 0x80;
    out
}
/// Seals data in place, or opens it, and gives the proof of what was open.
fn ocb_run(
    seal: impl Fn(&mut Block),
    open: impl Fn(&mut Block),
    (iv, beside, tag): (&[u8], &[u8], usize),
    data: &mut [u8],
    seals: bool,
) -> Block {
    let mut zero = [0; 16];
    seal(&mut zero);
    let steps = Steps::new(zero, data.len().max(beside.len()) / 16);
    // The start is a part of a stretched block, taken from where the last six
    // bits of the number say.
    let mut top = [0; 16];
    top[0] = ((tag * 8 % 128) << 1) as u8;
    top[16 - iv.len()..].copy_from_slice(iv);
    top[15 - iv.len()] |= 1;
    let bottom = u32::from(top[15] & 63);
    top[15] &= !63;
    seal(&mut top);
    let mut long = [0; 24];
    long[..16].copy_from_slice(&top);
    for i in 0..8 {
        long[16 + i] = top[i] ^ top[i + 1];
    }
    let (skip, bits) = ((bottom / 8) as usize, bottom % 8);
    let mut at: Block = std::array::from_fn(|i| {
        let two = u16::from_be_bytes([long[skip + i], long[skip + i + 1]]);
        (two >> (8 - bits)) as u8
    });
    let mut sum = [0; 16];
    let mut blocks = data.chunks_exact_mut(16);
    for (i, part) in blocks.by_ref().enumerate() {
        let mut block: Block = std::array::from_fn(|i| part[i]);
        add(&mut at, steps.of(i + 1));
        if seals {
            add(&mut sum, &block);
        }
        add(&mut block, &at);
        match seals {
            true => seal(&mut block),
            false => open(&mut block),
        }
        add(&mut block, &at);
        if !seals {
            add(&mut sum, &block);
        }
        part.copy_from_slice(&block);
    }
    let rest = blocks.into_remainder();
    if !rest.is_empty() {
        add(&mut at, &steps.star);
        let mut pad = at;
        seal(&mut pad);
        if seals {
            add(&mut sum, &filled(rest));
        }
        rest.iter_mut().zip(pad).for_each(|(a, b)| *a ^= b);
        if !seals {
            add(&mut sum, &filled(rest));
        }
    }
    add(&mut sum, &at);
    add(&mut sum, &steps.dollar);
    seal(&mut sum);
    // What goes with it is summed up on its own.
    let mut at = [0; 16];
    let blocks = beside.chunks_exact(16);
    let rest = blocks.remainder();
    for (i, part) in blocks.enumerate() {
        add(&mut at, steps.of(i + 1));
        let mut block: Block = std::array::from_fn(|i| part[i]);
        add(&mut block, &at);
        seal(&mut block);
        add(&mut sum, &block);
    }
    if !rest.is_empty() {
        add(&mut at, &steps.star);
        let mut block = filled(rest);
        add(&mut block, &at);
        seal(&mut block);
        add(&mut sum, &block);
    }
    sum
}
/// `tag` is the number of bytes that prove it. A start has 1 to 15 bytes.
pub fn ocb(
    key: &[u8],
    iv: &[u8],
    beside: &[u8],
    tag: usize,
    data: &[u8],
    seals: bool,
) -> Option<Vec<u8>> {
    ((1..=15).contains(&iv.len()) && tag <= 16).then_some(())?;
    let with = (iv, beside, tag);
    with_aes!(key, |C| {
        let c = C::new_from_slice(key).ok()?;
        let run = |data: &mut [u8]| {
            let seal = |b: &mut Block| c.encrypt_block(b.into());
            let open = |b: &mut Block| c.decrypt_block(b.into());
            ocb_run(seal, open, with, data, seals)
        };
        if seals {
            let mut out = data.to_vec();
            let proof = run(&mut out);
            out.extend(&proof[..tag]);
            return Some(out);
        }
        let (sealed, proof) = data.split_at(data.len().checked_sub(tag)?);
        let mut out = sealed.to_vec();
        let own = run(&mut out);
        same(&own[..tag], proof).then_some(out)
    })
}

// ---- ChaCha20-Poly1305, RFC 8439 ----

/// The sum that proves a message, with a key that is used once. Its numbers
/// have 26 bits in each part, so that a small processor can multiply them, and
/// no step of it depends on what is in them.
fn poly1305(key: &[u8; 32], parts: [&[u8]; 3]) -> [u8; 16] {
    const LOW: u64 = (1 << 26) - 1;
    let number = |b: &[u8]| u128::from_le_bytes(std::array::from_fn(|i| b[i]));
    let split = |n: u128| -> [u64; 5] {
        let at = |i: u32| (n >> (26 * i)) as u64 & LOW;
        [at(0), at(1), at(2), at(3), (n >> 104) as u64]
    };
    let r = split(number(&key[..16]) & 0x0fff_fffc_0fff_fffc_0fff_fffc_0fff_ffff);
    let mut h = [0u64; 5];
    for part in parts {
        for piece in part.chunks(16) {
            // Each part is filled up with zeros to whole blocks.
            let mut block = [0; 16];
            block[..piece.len()].copy_from_slice(piece);
            let m = split(u128::from_le_bytes(block));
            h.iter_mut().zip(m).for_each(|(h, m)| *h += m);
            h[4] += 1 << 24;
            let mut out = [0u64; 5];
            for (i, &a) in h.iter().enumerate() {
                for (j, &b) in r.iter().enumerate() {
                    // What goes over 130 bits comes back in five times.
                    let times = if i + j < 5 { 1 } else { 5 };
                    out[(i + j) % 5] += a * b * times;
                }
            }
            let mut over = 0;
            for o in &mut out {
                *o += over;
                over = *o >> 26;
                *o &= LOW;
            }
            out[0] += over * 5;
            out[1] += out[0] >> 26;
            out[0] &= LOW;
            h = out;
        }
    }
    // Twice, as the first may leave something over.
    for _ in 0..2 {
        let mut over = 0;
        for x in &mut h {
            *x += over;
            over = *x >> 26;
            *x &= LOW;
        }
        h[0] += over * 5;
    }
    // The same less the prime, and that is taken where it is not below zero.
    let mut less = [0u64; 5];
    let mut over = 5;
    for (l, x) in less.iter_mut().zip(h) {
        let n = x + over;
        over = n >> 26;
        *l = n & LOW;
    }
    let take = over.wrapping_neg();
    let mut out = 0u128;
    for i in 0..5 {
        let x = less[i] & take | h[i] & !take;
        out = out.wrapping_add(u128::from(x) << (26 * i));
    }
    out.wrapping_add(number(&key[16..])).to_le_bytes()
}
/// With a start of 12 bytes and a proof of 16.
pub fn chacha(key: &[u8], iv: &[u8], beside: &[u8], data: &[u8], seals: bool) -> Option<Vec<u8>> {
    let mut stream = ChaCha20::new_from_slices(key, iv).ok()?;
    // The first block of the stream is for the proof.
    let mut first = [0; 64];
    stream.try_apply_keystream(&mut first).ok()?;
    let once: [u8; 32] = std::array::from_fn(|i| first[i]);
    let prove = |sealed: &[u8]| {
        let sizes = [beside.len() as u64, sealed.len() as u64];
        let sizes = sizes.map(u64::to_le_bytes).concat();
        poly1305(&once, [beside, sealed, &sizes])
    };
    if seals {
        let mut out = data.to_vec();
        stream.try_apply_keystream(&mut out).ok()?;
        out.extend(prove(&out));
        return Some(out);
    }
    let (sealed, proof) = data.split_at(data.len().checked_sub(16)?);
    same(&prove(sealed), proof).then_some(())?;
    let mut out = sealed.to_vec();
    stream.try_apply_keystream(&mut out).ok()?;
    Some(out)
}

// ---- The sponge, FIPS 202 and SP 800-185 ----

/// Takes in pieces one after the other, and then gives as many bytes as are
/// wanted. Of the 200 bytes that it turns, `rate` are open.
struct Turning {
    state: [u64; 25],
    at: usize,
    rate: usize,
}
impl Turning {
    /// For so many bits of safety, half of which are the length of its digest.
    fn new(capacity: usize) -> Turning {
        Turning {
            state: [0; 25],
            at: 0,
            rate: 200 - capacity / 8,
        }
    }
    fn turn(&mut self) {
        keccak::Keccak::new().with_f1600(|f| f(&mut self.state));
        self.at = 0;
    }
    fn put(&mut self, at: usize, b: u8) {
        self.state[at / 8] ^= u64::from(b) << (at % 8 * 8);
    }
    fn take(&mut self, data: &[u8]) {
        for &b in data {
            self.put(self.at, b);
            self.at += 1;
            if self.at == self.rate {
                self.turn();
            }
        }
    }
    /// Zeros up to the end of a block.
    fn fill(&mut self) {
        if self.at > 0 {
            self.turn();
        }
    }
    /// `ends` stands behind what was taken in, and says which function it is.
    fn give(mut self, ends: u8, size: usize) -> Vec<u8> {
        self.put(self.at, ends);
        self.put(self.rate - 1, 0x80);
        self.turn();
        let mut out = Vec::with_capacity(size);
        while out.len() < size {
            if self.at == self.rate {
                self.turn();
            }
            out.push((self.state[self.at / 8] >> (self.at % 8 * 8)) as u8);
            self.at += 1;
        }
        out
    }
}
/// A number of bytes in as few bytes as it needs, with how many those are
/// before it or behind it.
fn number(n: u64, behind: bool) -> Vec<u8> {
    let all = n.to_be_bytes();
    let from = all.iter().position(|&b| b != 0).unwrap_or(7);
    let size = (8 - from) as u8;
    match behind {
        true => [&all[from..], &[size]].concat(),
        false => [&[size], &all[from..]].concat(),
    }
}
fn bits(size: usize) -> u64 {
    size as u64 * 8
}
/// A sponge that has begun with some words, which fill whole blocks.
fn begun(half: usize, words: &[&[u8]]) -> Turning {
    let mut t = Turning::new(half * 2);
    begin(&mut t, words);
    t
}
fn begin(t: &mut Turning, words: &[&[u8]]) {
    t.take(&number(t.rate as u64, false));
    for w in words {
        t.take(&number(bits(w.len()), false));
        t.take(w);
    }
    t.fill();
}
pub fn digest(kind: &Sponge, data: &[u8]) -> Vec<u8> {
    match kind {
        Sponge::Fixed(bits) => {
            let mut t = Turning::new(bits * 2);
            t.take(data);
            t.give(0x06, bits / 8)
        }
        Sponge::Named {
            half,
            size,
            function,
            custom,
        } => {
            // Without words it is a function that was there before.
            let is_plain = function.is_empty() && custom.is_empty();
            let mut t = match is_plain {
                true => Turning::new(half * 2),
                false => begun(*half, &[function, custom]),
            };
            t.take(data);
            t.give(if is_plain { 0x1f } else { 0x04 }, *size)
        }
    }
}
/// A proof of `size` bytes, made with a secret.
pub fn kmac(half: usize, key: &[u8], custom: &[u8], data: &[u8], size: usize) -> Vec<u8> {
    let mut t = begun(half, &[b"KMAC", custom]);
    begin(&mut t, &[key]);
    t.take(data);
    t.take(&number(bits(size), true));
    t.give(0x04, size)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hex(b: &[u8]) -> String {
        b.iter().map(|b| format!("{b:02x}")).collect()
    }
    fn up_to(n: u8) -> Vec<u8> {
        (0..n).collect()
    }

    #[test]
    fn what_proves_itself_in_one_go_is_as_the_standard_writes_it() {
        let key = up_to(16);
        let iv = |last: u8| {
            let mut iv = [
                0xbb, 0xaa, 0x99, 0x88, 0x77, 0x66, 0x55, 0x44, 0x33, 0x22, 0x11, 0,
            ];
            iv[11] = last;
            iv
        };
        let seal = |last, beside: &[u8], data: &[u8]| {
            let out = ocb(&key, &iv(last), beside, 16, data, true).unwrap();
            assert_eq!(ocb(&key, &iv(last), beside, 16, &out, false).unwrap(), data);
            hex(&out)
        };
        assert_eq!(seal(0, &[], &[]), "785407bfffc8ad9edcc5520ac9111ee6");
        let short = "6820b3657b6f615a5725bda0d3b4eb3a257c9af1f8f03009";
        assert_eq!(seal(1, &up_to(8), &up_to(8)), short);
        assert_eq!(seal(2, &up_to(8), &[]), "81017f8203f081277152fade694a0a00");
        let long = "bd6f6c496201c69296c11efd138a467abd3c707924b964de\
                    affc40319af5a48540fbba186c5553c68ad9f592a79a4240";
        assert_eq!(seal(10, &up_to(32), &up_to(32)), long);
        let mut sealed = ocb(&key, &iv(1), &[], 8, &up_to(100), true).unwrap();
        assert_eq!(sealed.len(), 108);
        sealed[50] ^= 1;
        assert!(ocb(&key, &iv(1), &[], 8, &sealed, false).is_none());
    }
    #[test]
    fn a_stream_with_its_proof_is_as_the_standard_writes_it() {
        let key: Vec<u8> = (0x80..0xa0).collect();
        let iv = [7, 0, 0, 0, 0x40, 0x41, 0x42, 0x43, 0x44, 0x45, 0x46, 0x47];
        let beside = [
            0x50, 0x51, 0x52, 0x53, 0xc0, 0xc1, 0xc2, 0xc3, 0xc4, 0xc5, 0xc6, 0xc7,
        ];
        let text = b"Ladies and Gentlemen of the class of '99: If I could offer you \
                     only one tip for the future, sunscreen would be it.";
        let out = chacha(&key, &iv, &beside, text, true).unwrap();
        assert_eq!(hex(&out[..16]), "d31a8d34648e60db7b86afbc53ef7ec2");
        let proof = &out[out.len() - 16..];
        assert_eq!(hex(proof), "1ae10b594f09e26a7e902ecbd0600691");
        assert_eq!(chacha(&key, &iv, &beside, &out, false).unwrap(), text);
        let mut other = out;
        other[3] ^= 1;
        assert!(chacha(&key, &iv, &beside, &other, false).is_none());
        // The largest numbers there are, which go over at every place.
        let ones = [0xff; 16];
        let mut key = [0; 32];
        key[0] = 2;
        assert_eq!(poly1305(&key, [&ones, &[], &[]])[..2], [3, 0]);
    }
    #[test]
    fn a_sponge_gives_what_the_standards_say() {
        let empty = "a7ffc6f8bf1ed76651c14756a061d662f580ff4de43b49fa82d80a4b80f8434a";
        assert_eq!(hex(&digest(&Sponge::Fixed(256), b"")), empty);
        let named = |custom: &[u8], data: &[u8]| {
            let kind = Sponge::Named {
                half: 128,
                size: 32,
                function: Vec::new(),
                custom: custom.to_vec(),
            };
            hex(&digest(&kind, data))
        };
        let plain = "7f9c2ba4e88f827d616045507605853ed73b8093f6efbc88eb1a6eacfa66ef26";
        assert_eq!(named(b"", b""), plain);
        let own = "c1c36925b6409a04f1b504fcbca9d82b4017277cb5ed2b2065fc1d3814d5aaf5";
        assert_eq!(named(b"Email Signature", &up_to(4)), own);
        let key: Vec<u8> = (0x40..0x60).collect();
        let mac = "e5780b0d3ea6f7d3a429c5706aa43a00fadbd7d49628839e3187243f456ee14e";
        assert_eq!(hex(&kmac(128, &key, b"", &up_to(4), 32)), mac);
    }
}
