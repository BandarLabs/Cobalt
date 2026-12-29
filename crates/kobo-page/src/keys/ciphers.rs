//! What is done with bytes and a secret that both sides know.
#![allow(
    deprecated,
    reason = "the newest generic-array that these ciphers take says to use the one after it"
)]

use crate::digest::Sha;
use aes_gcm::aead::consts::{U12, U16};
use aes_gcm::aead::generic_array::GenericArray;
use aes_gcm::aead::AeadInPlace;
use aes_gcm::{AesGcm, KeyInit};
use cbc::cipher::block_padding::Pkcs7;
use cbc::cipher::{BlockDecryptMut, BlockEncrypt, BlockEncryptMut, KeyIvInit};
use ghash::universal_hash::UniversalHash;
use ghash::GHash;
use hmac::{Hmac, Mac};
use sha1::Sha1;
use sha2::{Sha256, Sha384, Sha512};

/// Runs the same for each size of a key, with the cipher as `C`. A key of
/// another size gives `None`.
macro_rules! with_aes {
    ($key:expr, |$C:ident| $do:expr) => {
        match $key.len() {
            16 => {
                type $C = aes::Aes128;
                $do
            }
            24 => {
                type $C = aes::Aes192;
                $do
            }
            32 => {
                type $C = aes::Aes256;
                $do
            }
            _ => None,
        }
    };
}
#[cfg(feature = "rare-keys")]
pub(super) use with_aes;
macro_rules! with_sha {
    ($sha:expr, |$S:ident| $do:expr) => {
        match $sha {
            Sha::One => {
                type $S = Sha1;
                $do
            }
            Sha::S256 => {
                type $S = Sha256;
                $do
            }
            Sha::S384 => {
                type $S = Sha384;
                $do
            }
            Sha::S512 => {
                type $S = Sha512;
                $do
            }
        }
    };
}

/// Whether two are the same, in a time that does not tell where they differ.
pub fn same(a: &[u8], b: &[u8]) -> bool {
    a.len() == b.len() && a.iter().zip(b).fold(0, |d, (a, b)| d | (a ^ b)) == 0
}

pub fn mac(sha: Sha, key: &[u8], data: &[u8]) -> Option<Vec<u8>> {
    with_sha!(sha, |S| {
        let mut m = <Hmac<S> as Mac>::new_from_slice(key).ok()?;
        m.update(data);
        Some(m.finalize().into_bytes().to_vec())
    })
}
pub fn pbkdf2(sha: Sha, secret: &[u8], salt: &[u8], rounds: u32, size: usize) -> Vec<u8> {
    let mut out = vec![0; size];
    with_sha!(sha, |S| pbkdf2::pbkdf2_hmac::<S>(
        secret, salt, rounds, &mut out
    ));
    out
}
pub fn hkdf(sha: Sha, secret: &[u8], salt: &[u8], info: &[u8], size: usize) -> Option<Vec<u8>> {
    let mut out = vec![0; size];
    with_sha!(sha, |S| {
        let h = hkdf::Hkdf::<S>::new(Some(salt), secret);
        h.expand(info, &mut out).ok()
    })?;
    Some(out)
}

pub fn cbc(key: &[u8], iv: &[u8; 16], data: &[u8], seals: bool) -> Option<Vec<u8>> {
    with_aes!(key, |C| if seals {
        let c = cbc::Encryptor::<C>::new_from_slices(key, iv).ok()?;
        Some(c.encrypt_padded_vec_mut::<Pkcs7>(data))
    } else {
        let c = cbc::Decryptor::<C>::new_from_slices(key, iv).ok()?;
        c.decrypt_padded_vec_mut::<Pkcs7>(data).ok()
    })
}
/// The same in both directions. Only the last `bits` of the block count up.
pub fn ctr(key: &[u8], start: &[u8; 16], bits: u32, data: &[u8]) -> Option<Vec<u8>> {
    let start = u128::from_be_bytes(*start);
    let counts = match bits {
        128 => u128::MAX,
        _ => (1 << bits) - 1,
    };
    let blocks = data.len().div_ceil(16) as u128;
    if blocks > 0 && blocks - 1 > counts {
        return None;
    }
    with_aes!(key, |C| {
        let c = C::new_from_slice(key).ok()?;
        let mut out = data.to_vec();
        for (i, part) in out.chunks_mut(16).enumerate() {
            let at = start & !counts | start.wrapping_add(i as u128) & counts;
            let mut block = at.to_be_bytes().into();
            c.encrypt_block(&mut block);
            part.iter_mut().zip(block).for_each(|(a, b)| *a ^= b);
        }
        Some(out)
    })
}
/// Seals data in place and gives the 16 bytes that prove it, or opens what goes
/// with such a proof.
fn gcm_run(
    key: &[u8],
    iv: &[u8],
    beside: &[u8],
    data: &mut [u8],
    proof: Option<&[u8]>,
) -> Option<[u8; 16]> {
    macro_rules! run {
        ($C:ident, $N:ident) => {{
            let c = AesGcm::<$C, $N>::new_from_slice(key).ok()?;
            let iv = GenericArray::from_slice(iv);
            match proof {
                None => c
                    .encrypt_in_place_detached(iv, beside, data)
                    .ok()
                    .map(Into::into),
                Some(p) => {
                    let p = GenericArray::from_slice(p);
                    let is = c.decrypt_in_place_detached(iv, beside, data, p);
                    is.ok().map(|()| [0; 16])
                }
            }
        }};
    }
    with_aes!(key, |C| match iv.len() {
        12 => run!(C, U12),
        16 => run!(C, U16),
        _ => gcm_from(key, iv, beside, data, proof),
    })
}
/// The same for a start of any other length, which the library wants to know
/// when it is built. The standard makes the first block of the counter from it
/// with the sum that also proves the data.
fn gcm_from(
    key: &[u8],
    iv: &[u8],
    beside: &[u8],
    data: &mut [u8],
    proof: Option<&[u8]>,
) -> Option<[u8; 16]> {
    (!iv.is_empty()).then_some(())?;
    let zero = [0; 16];
    let hash = ctr(key, &zero, 32, &zero)?;
    let sum = |beside: &[u8], data: &[u8]| -> [u8; 16] {
        let mut sum = GHash::new(GenericArray::from_slice(&hash));
        sum.update_padded(beside);
        sum.update_padded(data);
        let mut sizes = [0; 16];
        sizes[..8].copy_from_slice(&(beside.len() as u64 * 8).to_be_bytes());
        sizes[8..].copy_from_slice(&(data.len() as u64 * 8).to_be_bytes());
        sum.update(&[sizes.into()]);
        sum.finalize().into()
    };
    let first = sum(&[], iv);
    // Only the last four bytes count up, and the data starts with the second.
    let mut next = first;
    let count = u32::from_be_bytes(*first.last_chunk()?).wrapping_add(1);
    next[12..].copy_from_slice(&count.to_be_bytes());
    let mask: [u8; 16] = ctr(key, &first, 32, &zero)?.try_into().ok()?;
    let prove = |sealed: &[u8]| {
        let mut own = sum(beside, sealed);
        own.iter_mut().zip(mask).for_each(|(a, b)| *a ^= b);
        own
    };
    if let Some(p) = proof {
        same(&prove(data), p).then_some(())?;
    }
    let out = ctr(key, &next, 32, data)?;
    data.copy_from_slice(&out);
    match proof {
        Some(_) => Some(zero),
        None => Some(prove(data)),
    }
}
/// `tag` is the number of bytes that prove it.
pub fn gcm(
    key: &[u8],
    iv: &[u8],
    beside: &[u8],
    tag: usize,
    data: &[u8],
    seals: bool,
) -> Option<Vec<u8>> {
    if seals {
        let mut out = data.to_vec();
        let proof = gcm_run(key, iv, beside, &mut out, None)?;
        out.extend(&proof[..tag]);
        return Some(out);
    }
    let (sealed, proof) = data.split_at(data.len().checked_sub(tag)?);
    let mut out = sealed.to_vec();
    if tag == 16 {
        gcm_run(key, iv, beside, &mut out, Some(proof))?;
        return Some(out);
    }
    // Only a part of the proof has come. Sealing what is sealed opens it, and
    // sealing that again gives all of the proof.
    gcm_run(key, iv, beside, &mut out, None)?;
    let mut again = out.clone();
    let whole = gcm_run(key, iv, beside, &mut again, None)?;
    same(&whole[..tag], proof).then_some(out)
}
/// Keys in keys: whole blocks only.
pub fn wrap(key: &[u8], data: &[u8], seals: bool) -> Option<Vec<u8>> {
    with_aes!(key, |C| {
        let kek = aes_kw::Kek::<C>::new(GenericArray::from_slice(key));
        match seals {
            true => kek.wrap_vec(data).ok(),
            false => kek.unwrap_vec(data).ok(),
        }
    })
}
