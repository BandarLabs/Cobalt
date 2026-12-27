//! One body read as it arrives, for sound that plays while it is fetched.
//!
//! Every other request here is answered whole and under a ceiling. Sound is
//! neither: an episode is larger than what the reader has memory for, and a
//! radio station never ends. So the body is handed over as something to read,
//! nothing of it is kept here, and a listener who stops reading stops the
//! server too, because the connection fills up.

use super::{
    connect, content_length, header, parse, resolve_redirect, transfer_is_chunked,
    write_request_head, Address, Held, WriteFailure, MAX_HEADER_BYTES, MAX_RESPONSE_HEADERS,
};
use kobo_protocol::TaskError;
use std::io::{self, ErrorKind, Read};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

/// How many redirects are followed. The address of a podcast goes through one
/// host after another that only counts, and six or seven of them are common.
const MAX_REDIRECTS: usize = 12;
/// How long a server may say nothing at all. Short beside the patience other
/// requests have: whoever listens has a few minutes at hand at best, and
/// asking again usually helps where waiting does not.
const SILENCE: Duration = Duration::from_secs(20);
/// What is read from the connection at a time.
const READ_BYTES: usize = 8 * 1024;

/// An answer whose body has yet to be read.
pub struct Flow {
    /// Where in the whole the body starts. Nothing, for a server that does
    /// not know ranges.
    pub start: u64,
    /// How long the whole is, when the server says so.
    pub total: Option<u64>,
    /// Whether the server answered with the range that was asked for.
    pub ranges: bool,
    /// Whether the server describes itself as a radio station.
    pub station: bool,
    pub content_type: Option<String>,
    /// The address that answered, after every redirect.
    pub address: String,
    pub body: Body,
}

/// Asks for `url` from the byte `from` to its end.
///
/// `cancel` ends the request, and every later read of the body, within a
/// quarter of a second.
///
/// # Errors
/// As [`super::fetch`], with [`TaskError::TimedOut`] for a cancelled request.
pub fn open(url: &str, from: u64, cancel: &Arc<AtomicBool>) -> Result<Flow, TaskError> {
    let mut target = url.to_owned();
    for _ in 0..=MAX_REDIRECTS {
        let address = parse(&target)?;
        let mut body = ask(&address, from, cancel)?;
        let head = body.head()?;
        match head.status {
            200..=299 => return Ok(answered(head, body, from, target)),
            // Asked for from beyond the end. The end is all there is there.
            416 => {
                body.framing = Framing::Length(0);
                return Ok(Flow {
                    start: from,
                    total: head.range.and_then(|(_, total)| total).or(Some(from)),
                    ranges: true,
                    station: false,
                    content_type: None,
                    address: target,
                    body,
                });
            }
            301..=303 | 307 | 308 => {
                let location = head.location.ok_or(TaskError::Unreachable)?;
                // Hosts that only count write these by hand: without the
                // scheme, or with the blanks of a file's name left in.
                let location = location.replace(' ', "%20");
                target = if location.starts_with("//") {
                    format!("https:{location}")
                } else {
                    resolve_redirect(&address, &location)?
                };
            }
            401 | 403 => return Err(TaskError::Unauthorized),
            429 => return Err(TaskError::RateLimited(60)),
            400..=499 => return Err(TaskError::NotFound),
            _ => return Err(TaskError::Unreachable),
        }
    }
    Err(TaskError::Unreachable)
}

fn answered(head: Head, body: Body, from: u64, address: String) -> Flow {
    let ranges = head.status == 206;
    let (start, total) = if ranges {
        let (start, total) = head.range.unwrap_or((from, None));
        (
            start,
            total.or_else(|| head.length.map(|length| start + length)),
        )
    } else {
        (0, head.length)
    };
    Flow {
        start,
        total,
        ranges,
        station: head.station,
        content_type: head.content_type,
        address,
        body,
    }
}

fn ask(address: &Address, from: u64, cancel: &Arc<AtomicBool>) -> Result<Body, TaskError> {
    let cancelled = || cancel.load(Ordering::SeqCst);
    let mut held = connect(address, false, &cancelled)?;
    // The range is sent even for the beginning: the answer to it is how a
    // server says whether it can start in the middle later.
    let request = format!(
        "GET {} HTTP/1.1\r\nHost: {}\r\nConnection: close\r\nAccept: */*\r\n\
         Accept-Encoding: identity\r\nUser-Agent: kobo-runtime\r\nRange: bytes={from}-\r\n\r\n",
        address.path, address.authority
    );
    let mut tls = rustls::Stream::new(&mut held.connection, &mut held.socket);
    write_request_head(&mut tls, &request, &cancelled).map_err(WriteFailure::task_error)?;
    Ok(Body {
        held,
        cancel: Arc::clone(cancel),
        framing: Framing::Close,
        wire: Vec::new(),
        used: 0,
    })
}

/// What the head of an answer said.
struct Head {
    status: u16,
    length: Option<u64>,
    range: Option<(u64, Option<u64>)>,
    location: Option<String>,
    content_type: Option<String>,
    station: bool,
}

enum Framing {
    /// This many bytes are still to come.
    Length(u64),
    /// This many bytes of the current chunk are still to come. `first` is
    /// true until a chunk has been read, because the line break that ends a
    /// chunk is not there before the first.
    Chunk { left: u64, first: bool },
    /// Until the server hangs up.
    Close,
}

/// The bytes of an answer, without what HTTP wraps them in.
///
/// Reading waits for the server. A body that ends before all that was
/// promised has come is an error and never an end.
pub struct Body {
    held: Held,
    cancel: Arc<AtomicBool>,
    framing: Framing,
    /// Read from the connection and not handed on yet, from `used` onwards.
    wire: Vec<u8>,
    used: usize,
}

impl Body {
    fn head(&mut self) -> Result<Head, TaskError> {
        loop {
            let mut headers = [httparse::EMPTY_HEADER; MAX_RESPONSE_HEADERS];
            let mut parsed = httparse::Response::new(&mut headers);
            match parsed.parse(&self.wire) {
                Ok(httparse::Status::Complete(end)) if end <= MAX_HEADER_BYTES => {
                    let head = read_head(&parsed)?;
                    self.framing = if transfer_is_chunked(parsed.headers)? {
                        Framing::Chunk {
                            left: 0,
                            first: true,
                        }
                    } else {
                        head.length.map_or(Framing::Close, Framing::Length)
                    };
                    self.used = end;
                    return Ok(head);
                }
                Ok(httparse::Status::Partial) if self.wire.len() <= MAX_HEADER_BYTES => {}
                Ok(_) | Err(_) => return Err(TaskError::Unreachable),
            }
            if self.receive().map_err(|error| match error.kind() {
                ErrorKind::TimedOut => TaskError::TimedOut,
                _ => TaskError::Unreachable,
            })? == 0
            {
                return Err(TaskError::Unreachable);
            }
        }
    }

    /// Reads more from the connection behind what is still unused.
    fn receive(&mut self) -> io::Result<usize> {
        self.wire.drain(..self.used);
        self.used = 0;
        let filled = self.wire.len();
        self.wire.resize(filled + READ_BYTES, 0);
        let read = self.wait_for(filled);
        self.wire
            .truncate(filled + read.as_ref().copied().unwrap_or(0));
        read
    }

    fn wait_for(&mut self, filled: usize) -> io::Result<usize> {
        let since = Instant::now();
        let mut tls = rustls::Stream::new(&mut self.held.connection, &mut self.held.socket);
        loop {
            if self.cancel.load(Ordering::SeqCst) {
                return Err(ErrorKind::ConnectionAborted.into());
            }
            match tls.read(&mut self.wire[filled..]) {
                Err(error)
                    if matches!(
                        error.kind(),
                        ErrorKind::WouldBlock | ErrorKind::TimedOut | ErrorKind::Interrupted
                    ) =>
                {
                    if since.elapsed() >= SILENCE {
                        return Err(ErrorKind::TimedOut.into());
                    }
                }
                other => return other,
            }
        }
    }

    /// Hands on up to `limit` bytes of what has been received.
    fn give(&mut self, out: &mut [u8], limit: u64) -> io::Result<usize> {
        if self.used == self.wire.len() && self.receive()? == 0 {
            return Ok(0);
        }
        let ready = &self.wire[self.used..];
        let take = ready
            .len()
            .min(out.len())
            .min(usize::try_from(limit).unwrap_or(usize::MAX));
        out[..take].copy_from_slice(&ready[..take]);
        self.used += take;
        Ok(take)
    }

    /// Reads the line that says how long the next chunk is.
    fn next_chunk(&mut self, first: bool) -> io::Result<u64> {
        loop {
            let mut ready = &self.wire[self.used..];
            let mut line_break = 0;
            if !first {
                if ready.starts_with(b"\r\n") {
                    line_break = 2;
                    ready = &ready[2..];
                } else if ready.len() >= 2 {
                    return Err(ErrorKind::InvalidData.into());
                }
            }
            if first || line_break == 2 {
                match httparse::parse_chunk_size(ready) {
                    Ok(httparse::Status::Complete((end, size))) => {
                        self.used += line_break + end;
                        return Ok(size);
                    }
                    Ok(httparse::Status::Partial) if ready.len() < MAX_HEADER_BYTES => {}
                    Ok(_) | Err(_) => return Err(ErrorKind::InvalidData.into()),
                }
            }
            if self.receive()? == 0 {
                return Err(ErrorKind::UnexpectedEof.into());
            }
        }
    }
}

impl Read for Body {
    fn read(&mut self, out: &mut [u8]) -> io::Result<usize> {
        if out.is_empty() {
            return Ok(0);
        }
        match self.framing {
            Framing::Close => self.give(out, u64::MAX),
            Framing::Length(0) => Ok(0),
            Framing::Length(left) => {
                let read = self.give(out, left)?;
                if read == 0 {
                    return Err(ErrorKind::UnexpectedEof.into());
                }
                self.framing = Framing::Length(left - read as u64);
                Ok(read)
            }
            Framing::Chunk { mut left, first } => {
                if left == 0 {
                    left = self.next_chunk(first)?;
                    if left == 0 {
                        self.framing = Framing::Length(0);
                        return Ok(0);
                    }
                }
                let read = self.give(out, left)?;
                if read == 0 {
                    return Err(ErrorKind::UnexpectedEof.into());
                }
                self.framing = Framing::Chunk {
                    left: left - read as u64,
                    first: false,
                };
                Ok(read)
            }
        }
    }
}

fn read_head(parsed: &httparse::Response<'_, '_>) -> Result<Head, TaskError> {
    let headers = &*parsed.headers;
    // Asked for as it is. A server that packs it all the same sends
    // something no decoder of sound can read.
    if header(headers, "content-encoding")
        .is_some_and(|encoding| !encoding.is_empty() && !encoding.eq_ignore_ascii_case("identity"))
    {
        return Err(TaskError::Unreachable);
    }
    Ok(Head {
        status: parsed.code.ok_or(TaskError::Unreachable)?,
        length: content_length(headers)?.map(|length| length as u64),
        range: header(headers, "content-range").and_then(content_range),
        location: header(headers, "location").map(str::to_owned),
        content_type: header(headers, "content-type").map(str::to_owned),
        station: headers
            .iter()
            .any(|header| header.name.to_ascii_lowercase().starts_with("icy-")),
    })
}

/// Where a range starts and how long the whole is, from `bytes 5-9/10`,
/// `bytes 5-9/*` and `bytes */10`.
fn content_range(value: &str) -> Option<(u64, Option<u64>)> {
    let (range, total) = value.trim().strip_prefix("bytes")?.trim().split_once('/')?;
    let total = total.trim().parse().ok();
    let start = match range.split_once('-') {
        Some((start, _)) => start.trim().parse().ok()?,
        None => 0,
    };
    Some((start, total))
}

#[cfg(test)]
mod tests {
    use super::content_range;

    #[test]
    fn a_range_says_where_it_starts_and_how_long_the_whole_is() {
        assert_eq!(content_range("bytes 5-9/10"), Some((5, Some(10))));
        assert_eq!(content_range("bytes 5-9/*"), Some((5, None)));
        assert_eq!(content_range("bytes */10"), Some((0, Some(10))));
        assert_eq!(content_range("lines 5-9/10"), None);
        assert_eq!(content_range("bytes x-9/10"), None);
    }
}
