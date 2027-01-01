//! SHA-256, as lowercase hexadecimal.
//!
//! Hashing is done in process so a downloaded artifact can be verified
//! against its published digest before anything is written to disk.
//!
//! The arithmetic is `ring`'s, which is already linked in for TLS and has
//! this written for the reader's processor. A Store application's whole
//! binary is hashed every time it is opened, and the plain Rust version that
//! used to be here took 317 ms over a 9.7 MB one on a Clara BW, where this
//! takes 140.

/// Returns the lowercase hexadecimal SHA-256 digest of `message`.
///
/// The message is read in place, so hashing a whole downloaded archive costs
/// no second copy of it.
#[must_use]
pub fn hex_digest(message: &[u8]) -> String {
    hex(&ring::digest::digest(&ring::digest::SHA256, message))
}

/// The same spelling for a digest computed in chunks.
#[must_use]
pub fn hex(hash: &ring::digest::Digest) -> String {
    let mut digest = String::with_capacity(64);
    for byte in hash.as_ref() {
        digest.push(char::from(b"0123456789abcdef"[usize::from(byte >> 4)]));
        digest.push(char::from(b"0123456789abcdef"[usize::from(byte & 0x0f)]));
    }
    digest
}

#[cfg(test)]
mod tests {
    use super::hex_digest;

    #[test]
    fn matches_the_published_test_vectors() {
        assert_eq!(
            hex_digest(b""),
            "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"
        );
        assert_eq!(
            hex_digest(b"abc"),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
        assert_eq!(
            hex_digest(b"abcdbcdecdefdefgefghfghighijhijkijkljklmklmnlmnomnopnopq"),
            "248d6a61d20638b8e5c026930c3e6039a33ce45964ff2167f6ecedd419db06c1"
        );
        assert_eq!(
            hex_digest(&vec![0x61_u8; 1_000_000]),
            "cdc76e5c9914fb9281a1c7e284d73e67f1809a48a497200e046d39ccc7112cd0"
        );
    }

    #[test]
    fn digests_are_always_sixty_four_lowercase_hex_characters() {
        for length in [0_usize, 1, 55, 56, 63, 64, 65, 1000] {
            let digest = hex_digest(&vec![0x5a_u8; length]);
            assert_eq!(digest.len(), 64);
            assert!(digest
                .bytes()
                .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte)));
        }
    }
}
