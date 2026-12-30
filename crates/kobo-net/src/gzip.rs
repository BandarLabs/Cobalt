//! Reading a body the server compressed.
//!
//! # Why this is here at all
//!
//! The runtime asked every host for `Accept-Encoding: identity` until now, so
//! every JSON API answered in full. That is a fifth of the bytes these
//! applications need, sent over a radio that is the slowest and most expensive
//! part of this device. Feedsearch answers for a national newspaper in 150 KB
//! of JSON that compresses to about 12 KB; a Hacker News page, a Gutenberg
//! catalogue and an `OpenAI` reply are all the same shape. Text over the wire
//! uncompressed is time the reader spends with its radio lit.
//!
//! # Why the container is parsed here rather than by a library
//!
//! `miniz_oxide` is already in this workspace, decodes raw deflate, and is the
//! part that is genuinely hard to get right. What it does not do is the gzip
//! wrapper, which is a fixed ten-byte header, a handful of optional
//! variable-length fields, and a trailer. That is small enough to write out in
//! full, and writing it out in full is how the length arithmetic stays
//! checked: every step below is a `checked_add` against the real length,
//! because every one of those optional fields is a length taken from the far
//! end of a socket.
//!
//! # What is deliberately not done
//!
//! Only the first member of a multi-member stream is read. Concatenated gzip
//! members are legal and are what `zcat a.gz b.gz` makes, but no HTTP server
//! sends a response that way, and supporting it would mean looping over
//! attacker-framed lengths for no reader-visible gain.
//!
//! Neither the CRC nor the length in the trailer is checked. Both sit under
//! TLS, which already authenticates every byte with a MAC that is far stronger
//! than a CRC32, and a truncated stream is caught by the decompressor itself.

use kobo_protocol::TaskError;
use miniz_oxide::inflate::stream::{inflate, InflateState};
use miniz_oxide::inflate::{
    decompress_slice_iter_to_slice, decompress_to_vec_with_limit, TINFLStatus,
};
use miniz_oxide::{DataFormat, MZFlush, MZStatus};
use std::io::{self, Read};
use std::iter;

/// The two bytes every gzip member begins with.
const MAGIC: [u8; 2] = [0x1f, 0x8b];

/// Deflate, the only compression method gzip has ever defined.
const DEFLATE: u8 = 8;

/// Magic, method, flags, modification time, extra flags, operating system.
const FIXED_HEADER: usize = 10;

/// The byte the flags live in.
const FLAGS: usize = 3;

/// A CRC over the header follows the other optional fields.
const FHCRC: u8 = 0b0000_0010;
/// A length-prefixed block of extra fields follows the fixed header.
const FEXTRA: u8 = 0b0000_0100;
/// A zero-terminated original file name follows.
const FNAME: u8 = 0b0000_1000;
/// A zero-terminated comment follows.
const FCOMMENT: u8 = 0b0001_0000;

/// Whether a header names an encoding this can read.
///
/// `x-gzip` is the name gzip was registered under first and is still sent by a
/// few hosts. An absent header, or `identity`, means the body arrived as it
/// was written and needs nothing done to it.
#[must_use]
pub fn is_gzip(encoding: &str) -> bool {
    let encoding = encoding.trim();
    encoding.eq_ignore_ascii_case("gzip") || encoding.eq_ignore_ascii_case("x-gzip")
}

/// Whether a header names no encoding at all.
///
/// Anything that is neither this, [`is_gzip`] nor Brotli is something the
/// runtime never asked for and cannot read, which is a failure rather than a
/// body.
#[must_use]
pub fn is_identity(encoding: &str) -> bool {
    let encoding = encoding.trim();
    encoding.is_empty() || encoding.eq_ignore_ascii_case("identity")
}

/// Expands one gzip member, refusing to produce more than `limit` bytes.
///
/// The limit is the same ceiling the task declared, applied to the expanded
/// size rather than the compressed one. That is the number that matters: a
/// megabyte of zeroes is a kilobyte on the wire, and a reader that agreed to
/// hold half a megabyte should not be handed fifty.
///
/// # Errors
///
/// [`TaskError::TooLarge`] when the body expands past `limit`, and
/// [`TaskError::Unreachable`] when it is not a gzip stream this can read,
/// which is the same answer the transport gives for any other reply it cannot
/// make sense of.
pub fn expand(body: &[u8], limit: u32) -> Result<Vec<u8>, TaskError> {
    let deflate = body
        .get(header_length(body)?..)
        .ok_or(TaskError::Unreachable)?;
    if let Some(whole) = expand_to_its_length(body, deflate, limit as usize) {
        return Ok(whole);
    }
    decompress_to_vec_with_limit(deflate, limit as usize).map_err(|error| match error.status {
        // The one failure that is not the server's fault, and the one the
        // caller has a different sentence for.
        TINFLStatus::HasMoreOutput => TaskError::TooLarge,
        _ => TaskError::Unreachable,
    })
}

/// The crc gzip lays over what it carries, checked when a member arrived whole.
fn crc32(bytes: &[u8]) -> u32 {
    let mut crc = u32::MAX;
    for byte in bytes {
        crc ^= u32::from(*byte);
        for _ in 0..8 {
            let mask = 0_u32.wrapping_sub(crc & 1);
            crc = (crc >> 1) ^ (0xedb8_8320 & mask);
        }
    }
    !crc
}

/// The eight bytes after the stream: a crc, then the length of the original.
const TRAILER: usize = 8;

/// As much of one gzip member as fits in `limit` bytes.
///
/// This is [`expand`] for a caller that asked for the beginning of a document
/// and never wanted the end of it. A feed, unlike a JSON reply or an archive,
/// is written newest first and read from the front; its first half megabyte is
/// the part a reader opens, and the remaining eight are last month.
///
/// The decompressor is asked for at most `limit` bytes and is allowed to stop
/// mid-stream. Both the buffer-full status and the truncated-input status carry
/// the bytes decoded before the stop, and that prefix is the answer. A member
/// that arrived whole is checked against its trailer, so that a damaged one is
/// not taken for a cut one; one cut between the stream and its trailer is treated as the cut it is. A
/// stream that is genuinely malformed is still an error: a prefix made of
/// nonsense is not a shorter article.
///
/// # Errors
///
/// [`TaskError::Unreachable`] when the bytes are not a gzip member this can
/// begin to read, or one whose own check values do not hold.
pub fn expand_prefix(body: &[u8], limit: u32) -> Result<Vec<u8>, TaskError> {
    use miniz_oxide::inflate::core::{decompress, inflate_flags, DecompressorOxide};
    let deflate = body
        .get(header_length(body)?..)
        .ok_or(TaskError::Unreachable)?;
    let limit = limit as usize;
    if limit == 0 {
        return Ok(Vec::new());
    }
    let mut out = vec![0_u8; limit];
    let mut decompressor = DecompressorOxide::new();
    let mut at = 0_usize;
    let mut written = 0_usize;
    loop {
        if written >= limit {
            out.truncate(written);
            return Ok(out);
        }
        let (status, consumed, produced) = decompress(
            &mut decompressor,
            &deflate[at..],
            &mut out,
            written,
            inflate_flags::TINFL_FLAG_USING_NON_WRAPPING_OUTPUT_BUF,
        );
        at += consumed;
        written += produced;
        match status {
            TINFLStatus::Done => {
                out.truncate(written);
                // The stream said all it had. When its trailer arrived too,
                // it can be read; when it did not, the wire was cut between
                // the last byte of the stream and the check values, which is
                // a cut and not a lie.
                let trailer = deflate.get(at..at + TRAILER);
                if written < limit {
                    if let Some(trailer) = trailer {
                        let checksum =
                            u32::from_le_bytes([trailer[0], trailer[1], trailer[2], trailer[3]]);
                        let length =
                            u32::from_le_bytes([trailer[4], trailer[5], trailer[6], trailer[7]]);
                        // `written` is at most `limit`, which arrived as a
                        // `u32`, so the length of the original either names
                        // what the stream said or lies.
                        let said = u32::try_from(written).is_ok_and(|said| length != said);
                        if checksum != crc32(&out) || said {
                            return Err(TaskError::Unreachable);
                        }
                    }
                }
                return Ok(out);
            }
            TINFLStatus::NeedsMoreInput
            | TINFLStatus::FailedCannotMakeProgress
            | TINFLStatus::HasMoreOutput => {}
            _ => return Err(TaskError::Unreachable),
        }
        if consumed == 0 && produced == 0 {
            out.truncate(written);
            return Ok(out);
        }
    }
}

/// Expands into room of exactly the length that the trailer names.
///
/// Room that grows as it fills is twice as large in the end as what is in it,
/// and is copied on the way: a script of ten megabytes took thirty for a
/// moment. The length comes from the far end like everything else, so it is
/// only a guess here. `None` when it was wrong, and the body is then expanded
/// without it.
fn expand_to_its_length(body: &[u8], deflate: &[u8], limit: usize) -> Option<Vec<u8>> {
    let trailer = body.last_chunk::<4>()?;
    let length = usize::try_from(u32::from_le_bytes(*trailer)).ok()?;
    // Deflate makes nothing larger than a thousandth of what goes in, and
    // four bytes that are no length would ask for memory for nothing.
    if length == 0 || length > limit || length / 1032 > deflate.len() {
        return None;
    }
    let mut out = vec![0; length];
    let written =
        decompress_slice_iter_to_slice(&mut out, iter::once(deflate), false, true).ok()?;
    (written == length).then_some(out)
}

/// One gzip member, expanded as it is read.
///
/// [`expand`] gives the whole body back at once, which is what a reply wants.
/// A release archive is a different size of thing: expanded it is most of a
/// hundred megabytes, only ever wanted one file at a time, on a reader with
/// under five hundred for everything. This holds the 32 KB of history that
/// deflate refers back to, and nothing else.
///
/// It gives the same bytes as [`expand`] for the same limit and refuses what
/// that refuses. The difference is when: a fault at the end of the stream is
/// only found there, after everything before it has been read out. A caller
/// that must not act on part of a broken stream asks [`expanded_length`]
/// first.
pub struct Expander<'a> {
    deflate: &'a [u8],
    state: Box<InflateState>,
    left: usize,
    ended: bool,
}

impl<'a> Expander<'a> {
    /// Starts on `body`, to give out no more than `limit` bytes.
    ///
    /// # Errors
    ///
    /// [`TaskError::Unreachable`] when it does not begin as a gzip stream.
    pub fn new(body: &'a [u8], limit: u32) -> Result<Self, TaskError> {
        Ok(Self {
            deflate: body
                .get(header_length(body)?..)
                .ok_or(TaskError::Unreachable)?,
            state: InflateState::new_boxed(DataFormat::Raw),
            left: limit as usize,
            ended: false,
        })
    }

    /// The next bytes of the body, and how many: none only at its end.
    fn next(&mut self, out: &mut [u8]) -> Result<usize, TaskError> {
        if out.is_empty() {
            return Ok(0);
        }
        // Asked for with the limit reached. Finding the end is a body of
        // exactly the limit, and finding one byte more is one too large.
        let mut beyond = [0; 1];
        while !self.ended {
            let full = self.left == 0;
            let room = if full {
                &mut beyond[..]
            } else {
                let room = out.len().min(self.left);
                &mut out[..room]
            };
            let step = inflate(&mut self.state, self.deflate, room, MZFlush::None);
            self.deflate = self
                .deflate
                .get(step.bytes_consumed..)
                .ok_or(TaskError::Unreachable)?;
            match step.status {
                Ok(MZStatus::StreamEnd) => self.ended = true,
                // Everything there is has been handed over already, so a step
                // that does nothing is a stream that was cut short.
                Ok(_) if step.bytes_consumed > 0 || step.bytes_written > 0 => {}
                _ => return Err(TaskError::Unreachable),
            }
            if step.bytes_written > 0 {
                if full {
                    return Err(TaskError::TooLarge);
                }
                self.left -= step.bytes_written;
                return Ok(step.bytes_written);
            }
        }
        Ok(0)
    }
}

impl Read for Expander<'_> {
    fn read(&mut self, out: &mut [u8]) -> io::Result<usize> {
        self.next(out).map_err(|error| {
            io::Error::new(
                io::ErrorKind::InvalidData,
                match error {
                    TaskError::TooLarge => "the body expands past its limit",
                    _ => "the body is not a gzip stream",
                },
            )
        })
    }
}

/// How long `body` is once expanded, found by reading all of it and keeping
/// none, so that a caller knows the stream is whole before it uses any.
///
/// # Errors
///
/// The same as [`expand`] for the same body and limit.
pub fn expanded_length(body: &[u8], limit: u32) -> Result<usize, TaskError> {
    let mut expander = Expander::new(body, limit)?;
    let mut piece = vec![0; 32 * 1024];
    let mut length = 0;
    loop {
        match expander.next(&mut piece)? {
            0 => return Ok(length),
            read => length += read,
        }
    }
}

/// How many bytes of `body` are header, and so where the deflate stream starts.
///
/// Every length below comes off the wire, so every step is checked against the
/// real length rather than trusted and indexed with.
fn header_length(body: &[u8]) -> Result<usize, TaskError> {
    let fixed = body.get(..FIXED_HEADER).ok_or(TaskError::Unreachable)?;
    if fixed[..2] != MAGIC || fixed[2] != DEFLATE {
        return Err(TaskError::Unreachable);
    }
    let flags = fixed[FLAGS];
    let mut at = FIXED_HEADER;

    if flags & FEXTRA != 0 {
        let length = body
            .get(at..at.checked_add(2).ok_or(TaskError::Unreachable)?)
            .ok_or(TaskError::Unreachable)?;
        // Little endian, like every other number in this container.
        let length = usize::from(u16::from_le_bytes([length[0], length[1]]));
        at = at
            .checked_add(2)
            .and_then(|at| at.checked_add(length))
            .ok_or(TaskError::Unreachable)?;
    }
    if flags & FNAME != 0 {
        at = after_terminator(body, at)?;
    }
    if flags & FCOMMENT != 0 {
        at = after_terminator(body, at)?;
    }
    if flags & FHCRC != 0 {
        at = at.checked_add(2).ok_or(TaskError::Unreachable)?;
    }
    if at > body.len() {
        return Err(TaskError::Unreachable);
    }
    Ok(at)
}

/// Steps past a zero-terminated field, or fails if it is never terminated.
fn after_terminator(body: &[u8], from: usize) -> Result<usize, TaskError> {
    let rest = body.get(from..).ok_or(TaskError::Unreachable)?;
    let end = rest
        .iter()
        .position(|byte| *byte == 0)
        .ok_or(TaskError::Unreachable)?;
    from.checked_add(end)
        .and_then(|at| at.checked_add(1))
        .ok_or(TaskError::Unreachable)
}

#[cfg(test)]
pub(crate) mod prose_tests {
    use super::{
        expand, expanded_length, is_gzip, is_identity, Expander, DEFLATE, FCOMMENT, FEXTRA, FHCRC,
        FNAME, MAGIC,
    };
    use kobo_protocol::TaskError;
    use miniz_oxide::deflate::compress_to_vec;
    use std::io::Read as _;

    /// A gzip member carrying `content`, with the given optional fields. The
    /// trailer is the real one: a crc and the length of the original.
    fn member(content: &[u8], flags: u8, optional: &[u8]) -> Vec<u8> {
        let mut out = vec![MAGIC[0], MAGIC[1], DEFLATE, flags, 0, 0, 0, 0, 0, 0xff];
        out.extend_from_slice(optional);
        out.extend_from_slice(&compress_to_vec(content, 6));
        out.extend_from_slice(&super::crc32(content).to_le_bytes());
        out.extend_from_slice(&u32::try_from(content.len()).unwrap().to_le_bytes());
        out
    }

    #[test]
    fn a_body_the_server_compressed_comes_back_as_it_was_written() {
        let content = b"{\"feeds\":[\"one\",\"two\"]}";
        let expanded = expand(&member(content, 0, &[]), 1024).expect("a gzip body");
        assert_eq!(expanded, content);
    }

    #[test]
    fn the_optional_fields_are_stepped_over_rather_than_read_as_data() {
        let content = b"a reply";
        // Extra, then a name, then a comment, then a header CRC: every
        // optional field at once, which no server sends and all of which have
        // to be skipped correctly anyway.
        let mut optional = vec![3, 0, b'x', b'y', b'z'];
        optional.extend_from_slice(b"index.json\0");
        optional.extend_from_slice(b"written by a server\0");
        optional.extend_from_slice(&[0, 0]);
        let flags = FEXTRA | FNAME | FCOMMENT | FHCRC;
        let expanded = expand(&member(content, flags, &optional), 1024).expect("a gzip body");
        assert_eq!(expanded, content);
    }

    #[test]
    fn a_body_that_expands_past_the_ceiling_is_too_large_rather_than_unreadable() {
        // Compresses to almost nothing and expands to far more than the
        // ceiling, which is the shape of the attack this limit exists for.
        let content = vec![b'a'; 200_000];
        assert_eq!(
            expand(&member(&content, 0, &[]), 1024),
            Err(TaskError::TooLarge)
        );
    }

    #[test]
    fn a_partial_read_gets_the_beginning_of_a_body_that_expands_past_the_ceiling() {
        let content = b"<rss><channel><item>the opening the reader wanted".repeat(4000);
        let prefix =
            super::expand_prefix(&member(&content, 0, &[]), 4096).expect("a prefix of a gzip body");
        assert_eq!(prefix.len(), 4096);
        assert!(content.starts_with(&prefix));
    }

    #[test]
    fn a_member_that_arrived_whole_is_checked_to_its_trailer() {
        let content = b"<rss><channel>whole</channel></rss>";
        let whole = member(content, 0, &[]);
        let prefix = super::expand_prefix(&whole, 4096).expect("a whole member");
        assert_eq!(prefix, content);
        // The same member with one byte of its crc flipped is refused, the
        // way `expand` refuses it.
        let mut lie = whole.clone();
        let at = lie.len() - super::TRAILER;
        lie[at] ^= 0xff;
        assert_eq!(
            super::expand_prefix(&lie, 4096),
            Err(TaskError::Unreachable)
        );
        // A length that does not name what the stream said is refused too.
        let mut lie = whole;
        let at = lie.len() - 4;
        lie[at] = lie[at].wrapping_add(1);
        assert_eq!(
            super::expand_prefix(&lie, 4096),
            Err(TaskError::Unreachable)
        );
    }

    #[test]
    fn a_member_cut_before_its_trailer_is_still_a_prefix_rather_than_a_lie() {
        let content = b"<rss><channel><item>an item whole in every part</item>".repeat(200);
        let whole = member(&content, 0, &[]);
        // Cut between the last byte of the stream and the check values.
        let cut = &whole[..whole.len() - 4];
        let prefix = super::expand_prefix(cut, 64 * 1024).expect("a member without its trailer");
        assert_eq!(prefix, content);
    }

    #[test]
    fn a_partial_read_gets_what_a_cut_gzip_stream_has_already_said() {
        let content = b"<rss><channel><item>a whole first item</item>".repeat(200);
        let whole = member(&content, 0, &[]);
        // Cut inside the deflate stream, the way a transport ceiling does.
        let cut = &whole[..whole.len() / 2];
        let prefix = super::expand_prefix(cut, 64 * 1024).expect("a prefix of a cut stream");
        assert!(!prefix.is_empty());
        assert!(content.starts_with(&prefix));
    }

    #[test]
    fn a_length_in_the_trailer_is_used_when_right_and_changes_nothing_when_wrong() {
        let content = b"what the page says".repeat(500);
        let length = u32::try_from(content.len()).expect("a length");
        for said in [length, length - 1, length + 1, 0, u32::MAX] {
            let mut body = member(&content, 0, &[]);
            let at = body.len() - 4;
            body[at..].copy_from_slice(&said.to_le_bytes());
            let whole = expand(&body, 64 * 1024).expect("a gzip body");
            assert_eq!(whole, content, "with {said} in the trailer");
            assert!(said != length || whole.capacity() == content.len());
            assert_eq!(expand(&body, length - 1), Err(TaskError::TooLarge));
        }
        let mut cut = member(&content, 0, &[]);
        cut.truncate(cut.len() / 2);
        assert_eq!(expand(&cut, 64 * 1024), Err(TaskError::Unreachable));
    }

    /// Words and runs and noise, so the stream has blocks of every kind and
    /// matches that reach back across the history that is kept.
    pub(crate) fn varied(length: usize) -> Vec<u8> {
        let mut seed = 7_u32;
        let mut out = Vec::with_capacity(length + 64);
        while out.len() < length {
            seed = seed.wrapping_mul(1_103_515_245).wrapping_add(12_345);
            match (seed >> 16) % 4 {
                0 => out.extend_from_slice(&seed.to_le_bytes()),
                1 => out.extend_from_slice(&[b'-'; 60]),
                2 => out.extend_from_slice(format!("line {}\n", seed >> 24).as_bytes()),
                _ => {
                    let from = (seed as usize >> 8) % (out.len() + 1);
                    let to = (from + 40).min(out.len());
                    out.extend_from_within(from..to);
                }
            }
        }
        out.truncate(length);
        out
    }

    /// Everything the reader gives, asked for in pieces of `piece` bytes.
    fn read_out(body: &[u8], limit: u32, piece: usize) -> Result<Vec<u8>, TaskError> {
        let mut expander = Expander::new(body, limit)?;
        let mut out = Vec::new();
        let mut room = vec![0; piece];
        loop {
            match expander.next(&mut room)? {
                0 => return Ok(out),
                read => out.extend_from_slice(&room[..read]),
            }
        }
    }

    #[test]
    fn a_body_read_in_pieces_is_the_body_expanded_at_once_and_is_refused_for_the_same_reasons() {
        for length in [0, 1, 511, 32_768, 200_000] {
            let content = varied(length);
            let whole = member(&content, 0, &[]);
            let mut damaged = whole.clone();
            let middle = damaged.len() / 2;
            damaged[middle] ^= 0x55;
            let bodies = [
                whole.clone(),
                whole[..whole.len() - 8].to_vec(),
                whole[..whole.len() - 9].to_vec(),
                whole[..whole.len() / 2].to_vec(),
                whole[..4].to_vec(),
                damaged,
                Vec::new(),
            ];
            let length = u32::try_from(length).unwrap();
            for (case, body) in bodies.iter().enumerate() {
                for limit in [length + 1, length, length.saturating_sub(1), length / 3, 0] {
                    let at_once = expand(body, limit);
                    let told = format!("body {case} of {length} bytes, limit {limit}");
                    for piece in [1, 700, 65_536] {
                        assert_eq!(read_out(body, limit, piece), at_once, "{told}");
                    }
                    assert_eq!(
                        expanded_length(body, limit),
                        at_once.map(|body| body.len()),
                        "{told}"
                    );
                }
            }
        }
    }

    #[test]
    fn a_broken_body_is_an_error_to_whoever_reads_it_as_a_file_and_never_its_end() {
        let whole = member(&varied(5_000), 0, &[]);
        let mut out = Vec::new();
        let mut cut = Expander::new(&whole[..whole.len() / 2], 1 << 20).expect("a header");
        assert!(cut.read_to_end(&mut out).is_err());
        let mut small = Expander::new(&whole, 4_999).expect("a header");
        assert!(small.read_to_end(&mut out).is_err());
        out.clear();
        let mut good = Expander::new(&whole, 5_000).expect("a header");
        assert_eq!(good.read_to_end(&mut out).expect("a whole body"), 5_000);
        assert_eq!(out, varied(5_000));
    }

    #[test]
    fn a_body_that_is_not_gzip_is_reported_the_way_any_unreadable_reply_is() {
        for body in [
            b"not gzip at all".as_slice(),
            &[0x1f, 0x8b],
            // The right magic and a compression method that has never existed.
            &[0x1f, 0x8b, 9, 0, 0, 0, 0, 0, 0, 0, 1, 2, 3],
        ] {
            assert_eq!(expand(body, 1024), Err(TaskError::Unreachable));
        }
    }

    #[test]
    fn a_header_that_promises_a_field_it_never_ends_is_refused() {
        // A name flag with no terminating zero anywhere: the field runs off
        // the end of the body, and reading it as a length would walk past it.
        let mut body = vec![MAGIC[0], MAGIC[1], DEFLATE, FNAME, 0, 0, 0, 0, 0, 0xff];
        body.extend_from_slice(b"a name that never ends");
        assert_eq!(expand(&body, 1024), Err(TaskError::Unreachable));
    }

    #[test]
    fn an_extra_field_longer_than_the_body_is_refused() {
        let mut body = vec![MAGIC[0], MAGIC[1], DEFLATE, FEXTRA, 0, 0, 0, 0, 0, 0xff];
        // Says sixty thousand bytes of extra follow, and sends two.
        body.extend_from_slice(&[0xff, 0xef, 1, 2]);
        assert_eq!(expand(&body, 1024), Err(TaskError::Unreachable));
    }

    #[test]
    fn the_names_a_server_may_give_this_encoding_are_all_recognised() {
        assert!(is_gzip("gzip"));
        assert!(is_gzip("x-gzip"));
        assert!(is_gzip(" GZIP "));
        assert!(!is_gzip("br"));
        assert!(!is_gzip("deflate"));

        assert!(is_identity(""));
        assert!(is_identity("identity"));
        assert!(!is_identity("gzip"));
    }
}
