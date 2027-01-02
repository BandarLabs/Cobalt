//! An answer that is used while the rest of it is still on its way.
//!
//! A page is a megabyte long at some sites, and what stands at its top can be
//! shown when the first tenth is here. So its body is taken out of its framing
//! and unpacked piece by piece. What everybody else gets is not touched by
//! this: an answer that nobody listens to is put together once, at its end.

use crate::exchanged::{front, Exchanged};
use crate::{
    content_length, gzip, transfer_is_chunked, Coding, MAX_HEADER_BYTES, MAX_RESPONSE_HEADERS,
};
use brotli_decompressor::{
    BrotliDecoderTakeOutput, BrotliDecompressStream, BrotliResult, BrotliState, StandardAlloc,
};
use kobo_protocol::TaskError;
use miniz_oxide::inflate::stream::{inflate, InflateState};
use miniz_oxide::{DataFormat, MZFlush, MZStatus};

/// Told of an answer as it comes. The first call has its status and headers
/// and an empty body, and says by `false` that the whole is wanted at once
/// after all. Each later one has only the next bytes of the body.
pub type Listener<'a> = dyn FnMut(Piece<'_>) -> bool + 'a;

pub enum Piece<'a> {
    Head(&'a Exchanged<'a>),
    Body(&'a [u8]),
}

/// How a body is framed, and how far it has been taken out of that.
enum Framing {
    /// So many bytes are still to come.
    Length(usize),
    /// So many of this chunk are. Behind each but the first is a line break.
    Chunk {
        left: usize,
        is_first: bool,
    },
    Close,
    Over,
}

type Alloc = StandardAlloc;
enum Unpacking {
    Identity,
    /// What has come of the header, until all of it is there.
    GzipHeader(Vec<u8>),
    Gzip(Box<InflateState>),
    Brotli(Box<BrotliState<Alloc, Alloc, Alloc>>),
    Over,
}

/// The state of one answer between two arrivals.
pub(crate) struct Arriving<'a> {
    listener: &'a mut Listener<'a>,
    address: &'a str,
    /// Bytes of the body that may still be handed on.
    left: usize,
    /// Up to where the answer has been used.
    at: usize,
    body: Option<(Framing, Unpacking)>,
    is_wanted: bool,
}

impl<'a> Arriving<'a> {
    pub(crate) fn new(listener: &'a mut Listener<'a>, address: &'a str, limit: u32) -> Self {
        Self {
            listener,
            address,
            left: limit as usize,
            at: 0,
            body: None,
            is_wanted: true,
        }
    }
    /// Whether what came so far has been handed on.
    pub(crate) fn has_begun(&self) -> bool {
        self.is_wanted && self.body.is_some()
    }

    /// Takes the answer as far as it is here, always from its beginning, in the
    /// form it has in HTTP/1.1.
    ///
    /// # Errors
    ///
    /// As for an answer that is read whole, but only when it gets there.
    pub(crate) fn hear(&mut self, answer: &[u8]) -> Result<(), TaskError> {
        if !self.is_wanted {
            return Ok(());
        }
        if self.body.is_none() {
            let mut headers = [httparse::EMPTY_HEADER; MAX_RESPONSE_HEADERS];
            let mut parsed = httparse::Response::new(&mut headers);
            let end = match parsed.parse(answer) {
                Ok(httparse::Status::Complete(end)) if end <= MAX_HEADER_BYTES => end,
                Ok(httparse::Status::Partial) => return Ok(()),
                _ => return Err(TaskError::Unreachable),
            };
            let status = parsed.code.ok_or(TaskError::Unreachable)?;
            let chunked = transfer_is_chunked(parsed.headers)?;
            let framing = match content_length(parsed.headers)? {
                Some(_) if chunked => return Err(TaskError::Unreachable),
                _ if matches!(status, 204 | 304) => Framing::Over,
                Some(length) => Framing::Length(length),
                None if chunked => Framing::Chunk {
                    left: 0,
                    is_first: true,
                },
                None => Framing::Close,
            };
            let unpacking = match Coding::of(parsed.headers)? {
                Coding::Identity => Unpacking::Identity,
                Coding::Gzip => Unpacking::GzipHeader(Vec::new()),
                Coding::Brotli => Unpacking::Brotli(Box::new(BrotliState::new_strict(
                    Alloc::default(),
                    Alloc::default(),
                    Alloc::default(),
                ))),
                Coding::Zstd => {
                    // This is only unpacked once all of it is here.
                    self.is_wanted = false;
                    return Ok(());
                }
            };
            let front = front(status, self.address, parsed.headers)?;
            let head = Exchanged::parse(&front).ok_or(TaskError::Unreachable)?;
            self.is_wanted = (self.listener)(Piece::Head(&head));
            (self.at, self.body) = (end, Some((framing, unpacking)));
            if !self.is_wanted {
                return Ok(());
            }
        }
        while let Some(piece) = self.next(answer)? {
            self.unpack(&answer[piece])?;
        }
        Ok(())
    }

    /// Where the next bytes of the body stand in the answer.
    fn next(&mut self, answer: &[u8]) -> Result<Option<std::ops::Range<usize>>, TaskError> {
        let Some((framing, _)) = &mut self.body else {
            return Ok(None);
        };
        loop {
            let here = answer.len().saturating_sub(self.at);
            let from = self.at;
            let take = match framing {
                Framing::Over => return Ok(None),
                Framing::Close => here,
                Framing::Length(left) => {
                    let take = here.min(*left);
                    *left -= take;
                    take
                }
                Framing::Chunk { left, .. } if *left > 0 => {
                    let take = here.min(*left);
                    *left -= take;
                    take
                }
                Framing::Chunk { left, is_first } => {
                    let mut rest = &answer[from..];
                    let gap = if *is_first { 0 } else { 2 };
                    match rest.get(..gap) {
                        None => return Ok(None),
                        Some(b"" | b"\r\n") => rest = &rest[gap..],
                        Some(_) => return Err(TaskError::Unreachable),
                    }
                    let (end, size) = match httparse::parse_chunk_size(rest) {
                        Ok(httparse::Status::Complete(found)) => found,
                        Ok(httparse::Status::Partial) => return Ok(None),
                        Err(_) => return Err(TaskError::Unreachable),
                    };
                    self.at += gap + end;
                    *left = usize::try_from(size).map_err(|_| TaskError::Unreachable)?;
                    *is_first = false;
                    if *left == 0 {
                        *framing = Framing::Over;
                    }
                    continue;
                }
            };
            self.at += take;
            return Ok((take > 0).then_some(from..from + take));
        }
    }

    fn unpack(&mut self, mut packed: &[u8]) -> Result<(), TaskError> {
        let Some((_, unpacking)) = &mut self.body else {
            return Ok(());
        };
        if let Unpacking::GzipHeader(header) = unpacking {
            header.extend_from_slice(packed);
            // It cannot be told from a broken one while it is cut off.
            let Ok(end) = gzip::header_length(header) else {
                return if header.len() > MAX_HEADER_BYTES {
                    Err(TaskError::Unreachable)
                } else {
                    Ok(())
                };
            };
            let rest = header.split_off(end.min(header.len()));
            *unpacking = Unpacking::Gzip(InflateState::new_boxed(DataFormat::Raw));
            return self.unpack(&rest);
        }
        let mut hand_on = |bytes: &[u8]| {
            self.left = self
                .left
                .checked_sub(bytes.len())
                .ok_or(TaskError::TooLarge)?;
            if !bytes.is_empty() {
                (self.listener)(Piece::Body(bytes));
            }
            Ok(())
        };
        match unpacking {
            Unpacking::Identity => hand_on(packed)?,
            Unpacking::GzipHeader(_) | Unpacking::Over => {}
            Unpacking::Gzip(state) => {
                let mut out = vec![0; 64 * 1024];
                loop {
                    let step = inflate(state, packed, &mut out, MZFlush::None);
                    packed = &packed[step.bytes_consumed..];
                    hand_on(&out[..step.bytes_written])?;
                    match step.status {
                        Ok(MZStatus::StreamEnd) => {
                            *unpacking = Unpacking::Over;
                            break;
                        }
                        Ok(_) if step.bytes_consumed > 0 || step.bytes_written > 0 => {}
                        // It has used all there is, and waits for more.
                        _ if packed.is_empty() => break,
                        _ => return Err(TaskError::Unreachable),
                    }
                }
            }
            Unpacking::Brotli(state) => {
                let (mut left, mut at) = (packed.len(), 0);
                loop {
                    let result = BrotliDecompressStream(
                        &mut left,
                        &mut at,
                        packed,
                        &mut 0,
                        &mut 0,
                        &mut [],
                        &mut 0,
                        state,
                    );
                    let mut all = 0;
                    let unpacked = BrotliDecoderTakeOutput(state, &mut all);
                    let is_some = !unpacked.is_empty();
                    hand_on(unpacked)?;
                    match result {
                        BrotliResult::ResultSuccess => {
                            *unpacking = Unpacking::Over;
                            break;
                        }
                        BrotliResult::NeedsMoreOutput if is_some => {}
                        BrotliResult::NeedsMoreInput => break,
                        BrotliResult::NeedsMoreOutput | BrotliResult::ResultFailure => {
                            return Err(TaskError::Unreachable)
                        }
                    }
                }
            }
        }
        Ok(())
    }

    /// The connection has nothing more of it.
    ///
    /// # Errors
    ///
    /// [`TaskError::Unreachable`] when that is not all there should be.
    pub(crate) fn end(&self) -> Result<(), TaskError> {
        let is_whole = match &self.body {
            Some((Framing::Over | Framing::Close | Framing::Length(0), unpacking)) => {
                matches!(unpacking, Unpacking::Identity | Unpacking::Over)
                    || Self::left_untouched(unpacking)
            }
            _ => false,
        };
        is_whole.then_some(()).ok_or(TaskError::Unreachable)
    }
    /// A body of no bytes at all is none, however it says that it is packed.
    fn left_untouched(unpacking: &Unpacking) -> bool {
        matches!(unpacking, Unpacking::GzipHeader(header) if header.is_empty())
    }
}

#[cfg(test)]
mod tests {
    use super::{Arriving, Piece};
    use crate::brotli::tests::packed;
    use crate::gzip::prose_tests::varied;
    use kobo_protocol::TaskError;

    /// What a listener hears of an answer that comes `step` bytes at a time,
    /// and how that ends.
    fn heard(answer: &[u8], step: usize, limit: u32) -> (u16, Vec<u8>, Result<(), TaskError>) {
        let (mut status, mut body) = (0, Vec::new());
        let mut listener = |piece: Piece<'_>| {
            match piece {
                Piece::Head(head) => status = head.status,
                Piece::Body(more) => body.extend_from_slice(more),
            }
            true
        };
        let mut arriving = Arriving::new(&mut listener, "https://a.example/", limit);
        let mut ends = (0..=answer.len()).step_by(step).chain([answer.len()]);
        let went = ends.try_for_each(|end| arriving.hear(&answer[..end]));
        let went = went.and_then(|()| arriving.end());
        (status, body, went)
    }
    fn answer(headers: &str, body: &[u8]) -> Vec<u8> {
        let mut all = format!("HTTP/1.1 200 OK\r\n{headers}\r\n").into_bytes();
        all.extend_from_slice(body);
        all
    }
    fn chunked(body: &[u8], size: usize) -> Vec<u8> {
        let mut all = Vec::new();
        for piece in body.chunks(size) {
            all.extend_from_slice(format!("{:x}\r\n", piece.len()).as_bytes());
            all.extend_from_slice(piece);
            all.extend_from_slice(b"\r\n");
        }
        all.extend_from_slice(b"0\r\n\r\n");
        all
    }

    #[test]
    fn a_body_is_the_same_however_it_was_framed_packed_and_cut_on_its_way() {
        let text = varied(40_000);
        let gzip = crate::tests::gzipped(&text);
        let brotli = packed(&text, 18, 3000);
        for (coding, body) in [("identity", &text), ("gzip", &gzip), ("br", &brotli)] {
            let named = format!("Content-Encoding: {coding}\r\n");
            let long = format!("{named}Content-Length: {}\r\n", body.len());
            let pieces = format!("{named}Transfer-Encoding: chunked\r\n");
            for all in [
                answer(&long, body),
                answer(&pieces, &chunked(body, 700)),
                answer(&named, body),
            ] {
                for step in [1, 7, 1400, 100_000] {
                    let (status, got, went) = heard(&all, step, 1 << 20);
                    assert_eq!((status, went), (200, Ok(())), "{coding} {step}");
                    assert!(got == text, "{coding} {step}");
                }
            }
        }
    }

    #[test]
    fn what_has_come_is_handed_on_before_the_rest_is_there() {
        let text = varied(200_000);
        // As from a server that sends each part when it has it.
        let brotli = packed(&text, 18, 10_000);
        let all = answer("Content-Encoding: br\r\n", &brotli);
        let half = &all[..all.len() / 2];
        let (_, got, went) = heard(half, 1400, 1 << 20);
        assert!(
            got.len() > 60_000 && text.starts_with(&got),
            "{}",
            got.len()
        );
        assert_eq!(went, Err(TaskError::Unreachable));
    }

    #[test]
    fn a_body_that_ends_early_is_too_large_or_makes_no_sense_is_refused() {
        let text = varied(5000);
        let cut = answer("Content-Length: 6000\r\n", &text);
        assert_eq!(heard(&cut, 900, 1 << 20).2, Err(TaskError::Unreachable));
        let packed = answer("Content-Encoding: gzip\r\n", &crate::tests::gzipped(&text));
        assert_eq!(heard(&packed, 900, 4999).2, Err(TaskError::TooLarge));
        assert_eq!(heard(&packed, 900, 5000).2, Ok(()));
        let wrong = answer("Transfer-Encoding: chunked\r\n", b"3\r\nabcde\r\n0\r\n\r\n");
        assert_eq!(heard(&wrong, 4, 1 << 20).2, Err(TaskError::Unreachable));
        let unknown = answer("Content-Encoding: secret\r\n", &text);
        assert_eq!(heard(&unknown, 900, 1 << 20).2, Err(TaskError::Unreachable));
    }

    #[test]
    fn who_wants_the_whole_at_once_hears_nothing_but_the_head() {
        let mut calls = 0;
        let mut listener = |_: Piece<'_>| {
            calls += 1;
            false
        };
        let mut arriving = Arriving::new(&mut listener, "https://a.example/", 1000);
        let all = answer("Content-Length: 4\r\n", b"text");
        arriving.hear(&all[..all.len() - 2]).unwrap();
        arriving.hear(&all).unwrap();
        assert!(!arriving.has_begun());
        assert_eq!(calls, 1);
    }
}
