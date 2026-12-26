//! Reading a body the server packed with Brotli.
//!
//! Text is a tenth smaller this way than with gzip, and that is a tenth less
//! of the slowest thing about this device, which is its radio. Many hosts
//! offer it, though by no means all: some large ones answer with gzip.
//!
//! # What it costs in memory
//!
//! Gzip refers back to the last 32 KB of what it wrote, and Brotli to as much
//! as 16 MB. That history is held beside the body while it is unpacked. Three
//! things keep it small. The decoder starts with a kilobyte and grows it only
//! as far as the body turns out to need, so a page of 300 KB never pays for a
//! window of 4 MB. The streams with windows of up to a gigabyte that some
//! encoders can write are no part of what `br` means over HTTP, and are
//! refused. And only one body is unpacked at a time, as described at
//! [`expand`].
//!
//! # Why the whole answer is there before any of it is unpacked
//!
//! Unpacking on arrival would hold the history of every answer under way for
//! as long as the radio takes, twelve of them at once, to save the packed
//! bytes, which are a fifth of the body. This way there is one, for the few
//! milliseconds that the work itself takes. Gzip is treated the same.

use brotli_decompressor::{
    BrotliDecoderTakeOutput, BrotliDecompressStream, BrotliResult, BrotliState, StandardAlloc,
};
use kobo_protocol::TaskError;
use std::sync::{Mutex, PoisonError};

/// Held by whoever is unpacking.
///
/// The reader has one core, so taking turns finishes no answer later than
/// doing several at once would finish the last of them.
static TURN: Mutex<()> = Mutex::new(());

/// Whether a header names this encoding.
#[must_use]
pub fn is_brotli(encoding: &str) -> bool {
    encoding.trim().eq_ignore_ascii_case("br")
}

/// Expands one Brotli stream, refusing to produce more than `limit` bytes.
///
/// The limit is on the expanded size, as it is for gzip and for the same
/// reason. One history's length past it may be unpacked before that is
/// noticed, and is never handed out.
///
/// # Errors
///
/// [`TaskError::TooLarge`] when the body expands past `limit`, and
/// [`TaskError::Unreachable`] when it is not a whole Brotli stream.
pub fn expand(body: &[u8], limit: u32) -> Result<Vec<u8>, TaskError> {
    let _turn = TURN.lock().unwrap_or_else(PoisonError::into_inner);
    let mut state = Box::new(BrotliState::new_strict(
        StandardAlloc::default(),
        StandardAlloc::default(),
        StandardAlloc::default(),
    ));
    let mut left = body.len();
    let mut at = 0;
    let mut out = Vec::new();
    loop {
        // It is given no room of ours to write to. What it has unpacked is
        // taken straight out of its history instead, which saves a buffer in
        // between and copying everything through it.
        let result = BrotliDecompressStream(
            &mut left,
            &mut at,
            body,
            &mut 0,
            &mut 0,
            &mut [],
            &mut 0,
            &mut state,
        );
        let mut all = 0;
        let unpacked = BrotliDecoderTakeOutput(&mut state, &mut all);
        let progressed = !unpacked.is_empty();
        if unpacked.len() > limit as usize - out.len() {
            return Err(TaskError::TooLarge);
        }
        out.extend_from_slice(unpacked);
        match result {
            BrotliResult::ResultSuccess => return Ok(out),
            BrotliResult::NeedsMoreOutput if progressed => {}
            // Everything there is was handed over at the start, so wanting
            // more of it is a stream that was cut short.
            BrotliResult::NeedsMoreInput
            | BrotliResult::NeedsMoreOutput
            | BrotliResult::ResultFailure => return Err(TaskError::Unreachable),
        }
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::{expand, is_brotli};
    use crate::gzip::prose_tests::varied;
    use kobo_protocol::TaskError;
    use std::io::Write as _;

    /// `content` packed with a history of two to the `window` bytes, in blocks
    /// of `piece` as a server that packs while it sends would write them.
    pub(crate) fn packed(content: &[u8], window: u32, piece: usize) -> Vec<u8> {
        let mut out = Vec::new();
        let mut writer = brotli::CompressorWriter::new(&mut out, 4096, 5, window);
        for piece in content.chunks(piece) {
            writer.write_all(piece).expect("room in memory");
            writer.flush().expect("room in memory");
        }
        drop(writer);
        out
    }

    #[test]
    fn a_body_comes_back_as_it_was_written_whatever_its_length_and_its_history() {
        for length in [0, 1, 511, 40_000, 700_000] {
            let content = varied(length);
            for (window, piece) in [(10, 5_000), (18, 100_000), (22, 1 << 20), (24, 60_000)] {
                let body = packed(&content, window, piece);
                let told = format!("{length} bytes, history {window}");
                let limit = u32::try_from(length).expect("a length");
                assert!(expand(&body, limit).as_ref() == Ok(&content), "{told}");
                if length > 0 {
                    assert!(
                        expand(&body, limit - 1) == Err(TaskError::TooLarge),
                        "{told}"
                    );
                    assert!(expand(&body, 0) == Err(TaskError::TooLarge), "{told}");
                }
            }
        }
    }

    #[test]
    fn a_kilobyte_that_unpacks_to_fifty_megabytes_is_refused_at_the_limit() {
        let body = packed(&vec![0; 50 << 20], 24, usize::MAX);
        assert!(body.len() < 1024, "{}", body.len());
        assert_eq!(expand(&body, 512 * 1024), Err(TaskError::TooLarge));
    }

    #[test]
    fn a_stream_that_was_cut_short_is_never_taken_for_a_whole_one() {
        let body = packed(&varied(3_000), 18, 700);
        for end in 0..body.len() {
            assert_eq!(
                expand(&body[..end], 1 << 20),
                Err(TaskError::Unreachable),
                "cut to {end} of {}",
                body.len()
            );
        }
    }

    /// A fault in the decoder would stop the runtime and not only the request,
    /// so what matters is that it always returns, and never with too much.
    #[test]
    fn a_damaged_stream_never_stops_the_reader_or_goes_past_the_limit() {
        const LIMIT: u32 = 20_000;
        let bodies = [
            packed(&varied(400), 10, 100),
            packed(&varied(9_000), 22, 4_000),
        ];
        let mut seed = 99_u32;
        let mut noise = || {
            seed = seed.wrapping_mul(1_103_515_245).wrapping_add(12_345);
            (seed >> 16) as usize
        };
        for round in 0..40_000 {
            let mut body = bodies[round % 2].clone();
            for _ in 0..=noise() % 3 {
                let at = noise() % body.len().min(1 << (4 + noise() % 10));
                body[at] = noise().to_le_bytes()[0];
            }
            if let Ok(out) = expand(&body, LIMIT) {
                assert!(out.len() <= LIMIT as usize);
            }
        }
    }

    #[test]
    fn a_history_longer_than_the_web_allows_is_refused() {
        // The first byte that announces a history of up to a gigabyte, and
        // then its length.
        for length in 10..=30 {
            let body = [0x11, length, 0x03, 0, 0];
            assert_eq!(expand(&body, 1024), Err(TaskError::Unreachable));
        }
    }

    #[test]
    fn the_name_of_this_encoding_is_recognised_however_it_is_written() {
        assert!(is_brotli("br"));
        assert!(is_brotli(" BR "));
        assert!(!is_brotli("gzip"));
        assert!(!is_brotli("gzip, br"));
        assert!(!is_brotli(""));
    }
}
