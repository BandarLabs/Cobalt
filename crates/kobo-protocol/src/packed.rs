//! Any bytes, written so that they pass where the wire has room for text.
//!
//! What an application sends with a task is a string, and a string that is not
//! text ends the session. A picture that somebody uploads is not text. So its
//! bits are written seven to a character: every such character is one byte of
//! valid text, and eight of them carry seven bytes. The usual way of writing
//! bytes as text costs a third more instead of a seventh, and buys letters
//! that a person could copy, which nobody does here.

/// How many characters `length` bytes take.
#[must_use]
pub const fn packed_len(length: usize) -> usize {
    length / 7 * 8
        + match length % 7 {
            0 => 0,
            left => left + 1,
        }
}

/// Writes any bytes as text.
#[must_use]
pub fn pack(bytes: &[u8]) -> String {
    let mut text = String::with_capacity(packed_len(bytes.len()));
    for group in bytes.chunks(7) {
        let mut eight = [0; 8];
        eight[1..=group.len()].copy_from_slice(group);
        let bits = u64::from_be_bytes(eight);
        for at in 0..=group.len() {
            let seven = (bits >> (49 - 7 * at)) & 0x7f;
            text.push(char::from(u8::try_from(seven).unwrap_or_default()));
        }
    }
    text
}

/// Reads them back. `None` for anything that [`pack`] does not write, so that
/// there is one way to say a thing and nothing is mended on the way.
#[must_use]
pub fn unpack(text: &str) -> Option<Vec<u8>> {
    let mut bytes = Vec::with_capacity(text.len() / 8 * 7 + 7);
    for group in text.as_bytes().chunks(8) {
        if group.len() == 1 || group.iter().any(|character| *character > 0x7f) {
            return None;
        }
        let mut bits = 0_u64;
        for (at, seven) in group.iter().enumerate() {
            bits |= u64::from(*seven) << (49 - 7 * at);
        }
        let eight = bits.to_be_bytes();
        let (whole, rest) = eight[1..].split_at(group.len() - 1);
        if rest.iter().any(|byte| *byte != 0) {
            return None;
        }
        bytes.extend_from_slice(whole);
    }
    Some(bytes)
}

#[cfg(test)]
mod tests {
    use super::{pack, packed_len, unpack};

    #[test]
    fn any_bytes_come_back_as_they_were_at_every_length() {
        for length in 0..70_usize {
            let bytes: Vec<u8> = (0..length)
                .map(|at| u8::try_from((at * 151 + length * 37) % 256).unwrap())
                .collect();
            for bytes in [bytes, vec![0; length], vec![0xff; length]] {
                let text = pack(&bytes);
                assert_eq!(text.len(), packed_len(length));
                assert_eq!(unpack(&text), Some(bytes), "{length}");
            }
        }
    }

    #[test]
    fn text_that_was_not_written_here_is_refused() {
        for text in ["a", "aaaaaaaaa", "\u{e9}\u{e9}\u{e9}\u{e9}", "\u{0}\u{1}"] {
            assert_eq!(unpack(text), None, "{text:?}");
        }
        assert_eq!(unpack(""), Some(Vec::new()));
    }
}
