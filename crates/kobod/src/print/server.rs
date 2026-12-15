//! The listener senders connect to.
//!
//! Printing rides on plain web requests: a sender posts a request and gets
//! its answer back in the reply. This is as much of a web server as that
//! takes. It reads one request at a time on a connection, hands the body to
//! the printer as a stream, so a document is never held whole, and writes
//! back what the printer says.
//!
//! # Who is let connect
//!
//! The reader has no packet filter, so a port that is open is open on every
//! network the reader is on, a tunnel to the owner's other devices included.
//! The owner switched on a printer for the room. So every connection is
//! held to [`Gate::local_network`] before a byte of it is read: both ends
//! must be on a home or office network, which a tunnel's addresses are not,
//! and the far end must not be the reader itself, which is what a
//! connection relayed in from elsewhere by a program on the reader looks
//! like.

use super::printer::Printer;
use std::io::{self, BufRead, BufReader, Read, Write};
use std::net::{Ipv4Addr, Shutdown, SocketAddr, TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::Arc;
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

/// How many senders are served at once. A home has a handful of devices
/// and each prints over one connection; past this a connection is closed
/// unread, and its sender tries again.
const MAX_CONNECTIONS: usize = 4;
/// How long a connection may go without a byte moving.
const QUIET: Duration = Duration::from_secs(30);
/// How long one request may take from its first byte to its last, document
/// included. A sender that dribbles a byte at a time is let go here.
const REQUEST_LIFE: Duration = Duration::from_secs(15 * 60);
/// The most a request's head may be: its first line and its headers.
const MAX_HEAD_BYTES: usize = 8 * 1024;
/// The most of an unread body that is read and thrown away so the answer
/// can be delivered. Past this the connection is closed instead.
const MAX_DRAINED_BYTES: u64 = 64 * 1024 * 1024;
/// The path a sender posts to.
const POST_PATH: &str = "/ipp/print";

/// Which connections are taken.
pub struct Gate(Box<dyn Fn(SocketAddr, SocketAddr) -> bool + Send + Sync>);

impl Gate {
    /// A gate that takes a connection from `peer` to the reader's own
    /// address `local` when `takes` says so.
    #[must_use]
    pub fn new(takes: impl Fn(SocketAddr, SocketAddr) -> bool + Send + Sync + 'static) -> Self {
        Self(Box::new(takes))
    }

    /// The reader's own network and nothing else. See the module's notes.
    #[must_use]
    pub fn local_network() -> Self {
        Self::new(|peer, local| {
            crate::callers::on_local_network(peer.ip())
                && crate::callers::on_local_network(local.ip())
                && peer.ip() != local.ip()
        })
    }
}

/// The listening thread, for as long as this is kept.
#[derive(Debug)]
pub struct Listener {
    stop: Arc<AtomicBool>,
    thread: Option<JoinHandle<()>>,
    port: u16,
}

impl Listener {
    /// Listens on `port` on every address the reader has, taking the
    /// connections `gate` lets through.
    ///
    /// # Errors
    ///
    /// When the port cannot be opened.
    pub fn start(port: u16, printer: Arc<Printer>, gate: Gate) -> io::Result<Self> {
        Self::serve(
            TcpListener::bind((Ipv4Addr::UNSPECIFIED, port))?,
            printer,
            gate,
        )
    }

    /// Serves on a listener that is already open.
    ///
    /// # Errors
    ///
    /// When the listener's address cannot be read or the thread cannot be
    /// started.
    pub fn serve(listener: TcpListener, printer: Arc<Printer>, gate: Gate) -> io::Result<Self> {
        let port = listener.local_addr()?.port();
        let stop = Arc::new(AtomicBool::new(false));
        let stopped = Arc::clone(&stop);
        let thread = std::thread::Builder::new()
            .name("print-listener".to_owned())
            .spawn(move || accept_until_stopped(&listener, &printer, &gate, &stopped))?;
        Ok(Self {
            stop,
            thread: Some(thread),
            port,
        })
    }

    /// The port being listened on.
    #[must_use]
    pub const fn port(&self) -> u16 {
        self.port
    }
}

impl Drop for Listener {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Release);
        // The thread sleeps in the kernel waiting for a connection, and
        // wakes for nothing else. So it is given one.
        let woken = TcpStream::connect_timeout(
            &SocketAddr::from((Ipv4Addr::LOCALHOST, self.port)),
            Duration::from_secs(1),
        )
        .is_ok();
        if let Some(thread) = self.thread.take() {
            if woken {
                let _ignored = thread.join();
            }
            // Not woken, it is left where it is. It holds the port until
            // the session ends, and the next start says the port is taken.
        }
    }
}

fn accept_until_stopped(
    listener: &TcpListener,
    printer: &Arc<Printer>,
    gate: &Gate,
    stop: &Arc<AtomicBool>,
) {
    let open = Arc::new(AtomicUsize::new(0));
    loop {
        let accepted = listener.accept();
        if stop.load(Ordering::Acquire) {
            return;
        }
        let Ok((stream, peer)) = accepted else {
            // Out of descriptors, or the network went away. Either mends
            // itself or the service is stopped; neither is helped by
            // spinning.
            std::thread::sleep(Duration::from_millis(200));
            continue;
        };
        let Ok(local) = stream.local_addr() else {
            continue;
        };
        if !(gate.0)(peer, local) {
            continue;
        }
        if open.fetch_add(1, Ordering::AcqRel) >= MAX_CONNECTIONS {
            open.fetch_sub(1, Ordering::AcqRel);
            continue;
        }
        let printer = Arc::clone(printer);
        let stop = Arc::clone(stop);
        let counted = Arc::clone(&open);
        let spawned = std::thread::Builder::new()
            .name("print-sender".to_owned())
            .spawn(move || {
                let _ignored = converse(&stream, peer, &printer, &stop);
                let _ignored = stream.shutdown(Shutdown::Both);
                counted.fetch_sub(1, Ordering::AcqRel);
            });
        if spawned.is_err() {
            open.fetch_sub(1, Ordering::AcqRel);
        }
    }
}

/// What a request's head says.
#[derive(Debug, Default, Eq, PartialEq)]
struct Head {
    method: String,
    path: String,
    host: String,
    length: Option<u64>,
    chunked: bool,
    /// The sender is waiting to be told to go on before it sends the body.
    waiting: bool,
    /// The connection closes after this request's answer.
    close: bool,
}

/// Reads a request's head. `None` when the connection closed between
/// requests, which is how a conversation ends.
fn read_head(stream: &mut impl BufRead) -> io::Result<Option<Head>> {
    let mut text = Vec::new();
    loop {
        let before = text.len();
        let limit = u64::try_from(MAX_HEAD_BYTES + 1 - before).unwrap_or(0);
        let read = stream.take(limit).read_until(b'\n', &mut text)?;
        if read == 0 {
            return if text.is_empty() {
                Ok(None)
            } else {
                Err(io::ErrorKind::UnexpectedEof.into())
            };
        }
        if text.len() > MAX_HEAD_BYTES {
            return Err(io::Error::other("a request head too long to read"));
        }
        let line = &text[before..];
        if line == b"\r\n" || line == b"\n" {
            // A blank line before any request is allowed and skipped.
            if before == 0 {
                text.clear();
                continue;
            }
            break;
        }
    }
    let text = String::from_utf8_lossy(&text);
    let mut lines = text.lines();
    let mut first = lines.next().unwrap_or_default().split(' ');
    let mut head = Head {
        method: first.next().unwrap_or_default().to_owned(),
        path: first.next().unwrap_or_default().to_owned(),
        ..Head::default()
    };
    let version = first.next().unwrap_or_default();
    if !version.starts_with("HTTP/1.") {
        return Err(io::Error::other("not a web request"));
    }
    // The first version of the protocol closes the connection after each
    // answer unless asked not to.
    head.close = version == "HTTP/1.0";
    for line in lines {
        let Some((name, value)) = line.split_once(':') else {
            continue;
        };
        let value = value.trim();
        match name.trim().to_ascii_lowercase().as_str() {
            "host" => value.clone_into(&mut head.host),
            "content-length" => {
                head.length = Some(
                    value
                        .parse()
                        .map_err(|_| io::Error::other("a length that is not a number"))?,
                );
            }
            "transfer-encoding" => head.chunked = value.eq_ignore_ascii_case("chunked"),
            "expect" => head.waiting = value.eq_ignore_ascii_case("100-continue"),
            "connection" => {
                if value.eq_ignore_ascii_case("close") {
                    head.close = true;
                } else if value.eq_ignore_ascii_case("keep-alive") {
                    head.close = false;
                }
            }
            _ => {}
        }
    }
    Ok(Some(head))
}

/// A request's body, read off the connection as it is asked for.
struct Body<'a, R> {
    stream: &'a mut R,
    /// Bytes left in the body, or in the chunk being read.
    left: u64,
    /// The body comes in chunks, each led by its own length.
    chunked: bool,
    /// Nothing more is coming.
    ended: bool,
    deadline: Instant,
}

impl<R: BufRead> Body<'_, R> {
    /// Reads the line that says how long the next chunk is, and for the
    /// chunk of no length, the lines that close the body.
    fn next_chunk(&mut self) -> io::Result<()> {
        let mut line = String::new();
        self.stream.take(64).read_line(&mut line)?;
        if line == "\r\n" || line == "\n" {
            // The end of the chunk before this one.
            line.clear();
            self.stream.take(64).read_line(&mut line)?;
        }
        let digits = line.trim().split(';').next().unwrap_or_default().trim();
        self.left = u64::from_str_radix(digits, 16)
            .map_err(|_| io::Error::other("a chunk with no length"))?;
        if self.left == 0 {
            self.ended = true;
            // Whatever follows the last chunk, up to the blank line.
            for _ in 0..16 {
                line.clear();
                let read = self.stream.take(1024).read_line(&mut line)?;
                if read == 0 || line == "\r\n" || line == "\n" {
                    break;
                }
            }
        }
        Ok(())
    }
}

impl<R: BufRead> Read for Body<'_, R> {
    fn read(&mut self, into: &mut [u8]) -> io::Result<usize> {
        if Instant::now() >= self.deadline {
            return Err(io::ErrorKind::TimedOut.into());
        }
        if self.left == 0 && self.chunked && !self.ended {
            self.next_chunk()?;
        }
        if self.left == 0 || into.is_empty() {
            self.ended = true;
            return Ok(0);
        }
        let most = usize::try_from(self.left)
            .unwrap_or(usize::MAX)
            .min(into.len());
        let read = self.stream.read(&mut into[..most])?;
        if read == 0 {
            return Err(io::ErrorKind::UnexpectedEof.into());
        }
        self.left -= u64::try_from(read).unwrap_or(0);
        if self.left == 0 && !self.chunked {
            self.ended = true;
        }
        Ok(read)
    }
}

/// The name a sender reached the reader by, when it is one that is safe to
/// say back in an address, and otherwise the address the connection came
/// in on.
fn host_named(head: &Head, local: SocketAddr) -> String {
    let plain = !head.host.is_empty()
        && head.host.len() <= 255
        && head
            .host
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | ':' | '[' | ']'));
    if plain {
        head.host.clone()
    } else {
        local.to_string()
    }
}

fn write_reply(
    mut stream: &TcpStream,
    status: &str,
    kind: &str,
    body: &[u8],
    close: bool,
) -> io::Result<()> {
    let mut reply = format!(
        "HTTP/1.1 {status}\r\nContent-Type: {kind}\r\nContent-Length: {}\r\n",
        body.len()
    );
    if close {
        reply.push_str("Connection: close\r\n");
    }
    reply.push_str("\r\n");
    stream.write_all(reply.as_bytes())?;
    stream.write_all(body)?;
    stream.flush()
}

/// Serves one connection until its sender is done with it.
fn converse(
    stream: &TcpStream,
    peer: SocketAddr,
    printer: &Printer,
    stop: &AtomicBool,
) -> io::Result<()> {
    stream.set_read_timeout(Some(QUIET))?;
    stream.set_write_timeout(Some(QUIET))?;
    let local = stream.local_addr()?;
    let mut reader = BufReader::with_capacity(16 * 1024, stream);
    while !stop.load(Ordering::Acquire) {
        let Some(head) = read_head(&mut reader)? else {
            return Ok(());
        };
        let host = host_named(&head, local);
        match (head.method.as_str(), head.path.as_str()) {
            ("POST", POST_PATH) => {
                if head.length.is_none() && !head.chunked {
                    return write_reply(stream, "411 Length Required", "text/plain", b"", true);
                }
                if head.waiting {
                    let mut stream = stream;
                    stream.write_all(b"HTTP/1.1 100 Continue\r\n\r\n")?;
                }
                let mut body = Body {
                    stream: &mut reader,
                    left: if head.chunked {
                        0
                    } else {
                        head.length.unwrap_or(0)
                    },
                    chunked: head.chunked,
                    ended: false,
                    deadline: Instant::now() + REQUEST_LIFE,
                };
                let answer = printer.answer(peer.ip(), &host, &mut body);
                // The answer goes first, for a sender that looks for one
                // while it is still sending. One that does not gets it once
                // what it is sending has been read and thrown away.
                write_reply(stream, "200 OK", "application/ipp", &answer, false)?;
                let drained = io::copy(&mut (&mut body).take(MAX_DRAINED_BYTES), &mut io::sink())?;
                if !body.ended || drained >= MAX_DRAINED_BYTES || head.close {
                    return Ok(());
                }
            }
            ("GET" | "HEAD", "/") => {
                // Where a sender sends a person who asks to see the
                // printer's own page. There is nothing to set here, so the
                // page is the printer's name.
                let name = escaped(printer.name());
                let page = format!(
                    "<!doctype html><meta charset=\"utf-8\"><title>{name}</title><p>{name}</p>"
                );
                let body = if head.method == "HEAD" {
                    &[][..]
                } else {
                    page.as_bytes()
                };
                write_reply(
                    stream,
                    "200 OK",
                    "text/html; charset=utf-8",
                    body,
                    head.close,
                )?;
                if head.close {
                    return Ok(());
                }
            }
            ("POST" | "GET" | "HEAD", _) => {
                return write_reply(stream, "404 Not Found", "text/plain", b"", true);
            }
            _ => {
                return write_reply(stream, "405 Method Not Allowed", "text/plain", b"", true);
            }
        }
    }
    Ok(())
}

/// Text made safe to put in a page.
fn escaped(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
}

#[cfg(test)]
#[path = "server_tests.rs"]
mod tests;
