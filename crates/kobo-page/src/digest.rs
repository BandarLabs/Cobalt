//! The SHA family, for `crypto.subtle.digest`.

/// The first 64 bits behind the point of the cube roots of the first primes.
/// The 32-bit functions use the upper halves.
const ROUNDS: [u64; 80] = [
    0x428a_2f98_d728_ae22,
    0x7137_4491_23ef_65cd,
    0xb5c0_fbcf_ec4d_3b2f,
    0xe9b5_dba5_8189_dbbc,
    0x3956_c25b_f348_b538,
    0x59f1_11f1_b605_d019,
    0x923f_82a4_af19_4f9b,
    0xab1c_5ed5_da6d_8118,
    0xd807_aa98_a303_0242,
    0x1283_5b01_4570_6fbe,
    0x2431_85be_4ee4_b28c,
    0x550c_7dc3_d5ff_b4e2,
    0x72be_5d74_f27b_896f,
    0x80de_b1fe_3b16_96b1,
    0x9bdc_06a7_25c7_1235,
    0xc19b_f174_cf69_2694,
    0xe49b_69c1_9ef1_4ad2,
    0xefbe_4786_384f_25e3,
    0x0fc1_9dc6_8b8c_d5b5,
    0x240c_a1cc_77ac_9c65,
    0x2de9_2c6f_592b_0275,
    0x4a74_84aa_6ea6_e483,
    0x5cb0_a9dc_bd41_fbd4,
    0x76f9_88da_8311_53b5,
    0x983e_5152_ee66_dfab,
    0xa831_c66d_2db4_3210,
    0xb003_27c8_98fb_213f,
    0xbf59_7fc7_beef_0ee4,
    0xc6e0_0bf3_3da8_8fc2,
    0xd5a7_9147_930a_a725,
    0x06ca_6351_e003_826f,
    0x1429_2967_0a0e_6e70,
    0x27b7_0a85_46d2_2ffc,
    0x2e1b_2138_5c26_c926,
    0x4d2c_6dfc_5ac4_2aed,
    0x5338_0d13_9d95_b3df,
    0x650a_7354_8baf_63de,
    0x766a_0abb_3c77_b2a8,
    0x81c2_c92e_47ed_aee6,
    0x9272_2c85_1482_353b,
    0xa2bf_e8a1_4cf1_0364,
    0xa81a_664b_bc42_3001,
    0xc24b_8b70_d0f8_9791,
    0xc76c_51a3_0654_be30,
    0xd192_e819_d6ef_5218,
    0xd699_0624_5565_a910,
    0xf40e_3585_5771_202a,
    0x106a_a070_32bb_d1b8,
    0x19a4_c116_b8d2_d0c8,
    0x1e37_6c08_5141_ab53,
    0x2748_774c_df8e_eb99,
    0x34b0_bcb5_e19b_48a8,
    0x391c_0cb3_c5c9_5a63,
    0x4ed8_aa4a_e341_8acb,
    0x5b9c_ca4f_7763_e373,
    0x682e_6ff3_d6b2_b8a3,
    0x748f_82ee_5def_b2fc,
    0x78a5_636f_4317_2f60,
    0x84c8_7814_a1f0_ab72,
    0x8cc7_0208_1a64_39ec,
    0x90be_fffa_2363_1e28,
    0xa450_6ceb_de82_bde9,
    0xbef9_a3f7_b2c6_7915,
    0xc671_78f2_e372_532b,
    0xca27_3ece_ea26_619c,
    0xd186_b8c7_21c0_c207,
    0xeada_7dd6_cde0_eb1e,
    0xf57d_4f7f_ee6e_d178,
    0x06f0_67aa_7217_6fba,
    0x0a63_7dc5_a2c8_98a6,
    0x113f_9804_bef9_0dae,
    0x1b71_0b35_131c_471b,
    0x28db_77f5_2304_7d84,
    0x32ca_ab7b_40c7_2493,
    0x3c9e_be0a_15c9_bebc,
    0x431d_67c4_9c10_0d4c,
    0x4cc5_d4be_cb3e_42b6,
    0x597f_299c_fc65_7e2a,
    0x5fcb_6fab_3ad6_faec,
    0x6c44_198c_4a47_5817,
];
/// The same of the square roots of the first eight primes and the next eight.
const START: [u64; 16] = [
    0x6a09_e667_f3bc_c908,
    0xbb67_ae85_84ca_a73b,
    0x3c6e_f372_fe94_f82b,
    0xa54f_f53a_5f1d_36f1,
    0x510e_527f_ade6_82d1,
    0x9b05_688c_2b3e_6c1f,
    0x1f83_d9ab_fb41_bd6b,
    0x5be0_cd19_137e_2179,
    0xcbbb_9d5d_c105_9ed8,
    0x629a_292a_367c_d507,
    0x9159_015a_3070_dd17,
    0x152f_ecd8_f70e_5939,
    0x6733_2667_ffc0_0b31,
    0x8eb4_4a87_6858_1511,
    0xdb0c_2e0d_64f9_8fa7,
    0x47b5_481d_befa_4fa4,
];

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Sha {
    One,
    S256,
    S384,
    S512,
}
impl Sha {
    pub fn named(name: &str) -> Option<Sha> {
        match &*name.to_ascii_uppercase() {
            "SHA-1" => Some(Sha::One),
            "SHA-256" => Some(Sha::S256),
            "SHA-384" => Some(Sha::S384),
            "SHA-512" => Some(Sha::S512),
            _ => None,
        }
    }
    pub fn name(self) -> &'static str {
        match self {
            Sha::One => "SHA-1",
            Sha::S256 => "SHA-256",
            Sha::S384 => "SHA-384",
            Sha::S512 => "SHA-512",
        }
    }
    /// Bits of a digest, and of what is digested at once.
    pub fn sizes(self) -> (usize, usize) {
        match self {
            Sha::One => (160, 512),
            Sha::S256 => (256, 512),
            Sha::S384 => (384, 1024),
            Sha::S512 => (512, 1024),
        }
    }
}

/// The data in whole blocks: what is left over gets a one, zeros and the
/// length in bits after it.
fn blocks(data: &[u8], size: usize, mut each: impl FnMut(&[u8])) {
    let mut parts = data.chunks_exact(size);
    parts.by_ref().for_each(&mut each);
    let mut end = parts.remainder().to_vec();
    end.push(0x80);
    let length = size / 8;
    while end.len() % size != size - length {
        end.push(0);
    }
    end.resize(end.len() + length - 8, 0);
    end.extend_from_slice(&(data.len() as u64 * 8).to_be_bytes());
    end.chunks_exact(size).for_each(each);
}

pub fn digest(kind: Sha, data: &[u8]) -> Vec<u8> {
    match kind {
        Sha::One => one(data),
        Sha::S256 => two_small(data),
        Sha::S384 => two_large(data, &START[8..], 48),
        Sha::S512 => two_large(data, &START[..8], 64),
    }
}
fn one(data: &[u8]) -> Vec<u8> {
    let mut h = [
        0x6745_2301u32,
        0xefcd_ab89,
        0x98ba_dcfe,
        0x1032_5476,
        0xc3d2_e1f0,
    ];
    blocks(data, 64, |b| {
        let mut w = [0u32; 80];
        for (w, b) in w.iter_mut().zip(b.chunks_exact(4)) {
            *w = u32::from_be_bytes([b[0], b[1], b[2], b[3]]);
        }
        for i in 16..80 {
            w[i] = (w[i - 3] ^ w[i - 8] ^ w[i - 14] ^ w[i - 16]).rotate_left(1);
        }
        let [mut a, mut b, mut c, mut d, mut e] = h;
        for (i, w) in w.iter().enumerate() {
            let (f, k) = match i / 20 {
                0 => (b & c | !b & d, 0x5a82_7999),
                1 => (b ^ c ^ d, 0x6ed9_eba1),
                2 => (b & c | b & d | c & d, 0x8f1b_bcdc),
                _ => (b ^ c ^ d, 0xca62_c1d6),
            };
            let t = a
                .rotate_left(5)
                .wrapping_add(f)
                .wrapping_add(e)
                .wrapping_add(k)
                .wrapping_add(*w);
            (e, d, c, b, a) = (d, c, b.rotate_left(30), a, t);
        }
        for (h, x) in h.iter_mut().zip([a, b, c, d, e]) {
            *h = h.wrapping_add(x);
        }
    });
    h.iter().flat_map(|x| x.to_be_bytes()).collect()
}

/// SHA-2 is one function in two sizes, which differ in their numbers only.
macro_rules! sha2 {
    ($name:ident, $t:ty, $rounds:literal, $big0:expr, $big1:expr, $small0:expr, $small1:expr) => {
        fn $name(h: &mut [$t; 8], block: &[u8], k: impl Fn(usize) -> $t) {
            const SIZE: usize = std::mem::size_of::<$t>();
            let turn = |x: $t, by: [u32; 3]| {
                x.rotate_right(by[0]) ^ x.rotate_right(by[1]) ^ x.rotate_right(by[2])
            };
            let mix =
                |x: $t, by: [u32; 3]| x.rotate_right(by[0]) ^ x.rotate_right(by[1]) ^ (x >> by[2]);
            let mut w = [0 as $t; $rounds];
            for (w, b) in w.iter_mut().zip(block.chunks_exact(SIZE)) {
                *w = b.iter().fold(0, |n, &b| n << 8 | <$t>::from(b));
            }
            for i in 16..$rounds {
                w[i] = w[i - 16]
                    .wrapping_add(mix(w[i - 15], $small0))
                    .wrapping_add(w[i - 7])
                    .wrapping_add(mix(w[i - 2], $small1));
            }
            let mut s = *h;
            for i in 0..$rounds {
                let [a, b, c, d, e, f, g, last] = s;
                let one = last
                    .wrapping_add(turn(e, $big1))
                    .wrapping_add(e & f ^ !e & g)
                    .wrapping_add(k(i))
                    .wrapping_add(w[i]);
                let two = turn(a, $big0).wrapping_add(a & b ^ a & c ^ b & c);
                s = [one.wrapping_add(two), a, b, c, d.wrapping_add(one), e, f, g];
            }
            for (h, x) in h.iter_mut().zip(s) {
                *h = h.wrapping_add(x);
            }
        }
    };
}
sha2!(
    small,
    u32,
    64,
    [2, 13, 22],
    [6, 11, 25],
    [7, 18, 3],
    [17, 19, 10]
);
sha2!(
    large,
    u64,
    80,
    [28, 34, 39],
    [14, 18, 41],
    [1, 8, 7],
    [19, 61, 6]
);

fn two_small(data: &[u8]) -> Vec<u8> {
    let mut h = [0u32; 8];
    for (h, s) in h.iter_mut().zip(START) {
        *h = (s >> 32) as u32;
    }
    blocks(data, 64, |b| small(&mut h, b, |i| (ROUNDS[i] >> 32) as u32));
    h.iter().flat_map(|x| x.to_be_bytes()).collect()
}
fn two_large(data: &[u8], start: &[u64], length: usize) -> Vec<u8> {
    let mut h = [0u64; 8];
    h.copy_from_slice(start);
    blocks(data, 128, |b| large(&mut h, b, |i| ROUNDS[i]));
    let mut out: Vec<u8> = h.iter().flat_map(|x| x.to_be_bytes()).collect();
    out.truncate(length);
    out
}

#[cfg(test)]
mod tests {
    use super::{digest, Sha};

    fn hex(kind: Sha, data: &[u8]) -> String {
        digest(kind, data)
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect()
    }
    #[test]
    fn digests_are_the_published_ones() {
        assert_eq!(
            hex(Sha::One, b"abc"),
            "a9993e364706816aba3e25717850c26c9cd0d89d"
        );
        assert_eq!(
            hex(Sha::One, &[b'a'; 200]),
            "e61cfffe0d9195a525fc6cf06ca2d77119c24a40"
        );
        assert_eq!(
            hex(Sha::S256, b"abc"),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
        assert_eq!(
            hex(Sha::S256, &[b'a'; 200]),
            "c2a908d98f5df987ade41b5fce213067efbcc21ef2240212a41e54b5e7c28ae5"
        );
        assert_eq!(
            hex(Sha::S384, b"abc"),
            "cb00753f45a35e8bb5a03d699ac65007272c32ab0eded1631a8b605a43ff5bed8086072ba1e7cc2358baeca134c825a7"
        );
        assert_eq!(
            hex(Sha::S384, &[b'a'; 200]),
            "0691b6e978614b67d60557b2a2cddd53406508522efa21c624dbbfa8ab6e726d5c586b489c7c09f24109a64c10211d48"
        );
        assert_eq!(
            hex(Sha::S512, b"abc"),
            "ddaf35a193617abacc417349ae20413112e6fa4e89a97ea20a9eeee64b55d39a2192992a274fc1a836ba3c23a3feebbd454d4423643ce80e2a9ac94fa54ca49f"
        );
        assert_eq!(
            hex(Sha::S512, &[b'a'; 200]),
            "4b11459c33f52a22ee8236782714c150a3b2c60994e9acee17fe68947a3e6789f31e7668394592da7bef827cddca88c4e6f86e4df7ed1ae6cba71f3e98faee9f"
        );
    }
}
