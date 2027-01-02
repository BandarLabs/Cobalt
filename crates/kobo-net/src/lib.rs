//! The one place in this workspace that talks to the internet.
//!
//! Applications never open a socket. They submit a `Fetch` task, the runtime
//! decides whether the capability was granted, and this module performs the
//! request under a byte ceiling and a deadline. Keeping it in a crate of its
//! own means the other packages stay free of external dependencies, and it
//! means the cryptography can be replaced without any application changing.
//!
//! ## Why the runtime carries its own TLS
//!
//! Measured on a Clara BW: the newest OpenSSL present is 1.0.1j from 2014,
//! there is no CA bundle anywhere on the filesystem, and `s_client` fails with
//! `sslv3 alert handshake failure` against a large share of modern hosts while
//! succeeding against others. A platform whose network calls work for some
//! addresses and silently fail for others is not one anybody can build on, so
//! the runtime links its own verifier and its own roots and ignores the
//! device's libraries entirely.
//!
//! ## Parsing and cryptography
//!
//! URL syntax is parsed by [`http::Uri`], and response heads and chunk sizes
//! by `httparse`, rather than by request-line and header string splitting.
//! The transport remains deliberately small so its byte ceilings, range
//! requests and Kobo-specific TLS roots stay visible, while Rustls uses its
//! maintained ring provider instead of an experimental provider.

mod arriving;
mod brotli;
pub mod exchanged;
#[cfg(debug_assertions)]
pub mod fixture;
pub mod flow;
pub mod gzip;
mod lines;
mod messages;
mod moment;
mod names;
pub mod pem;
pub mod refusal;
mod reply;
pub mod serve;
pub mod sha256;
mod shared;
pub mod sockets;
mod upload;
mod way;
#[allow(
    clippy::cast_possible_truncation,
    clippy::cast_possible_wrap,
    clippy::precedence
)]
pub mod zstd;

use arriving::Arriving;
pub use arriving::{Listener, Piece};
pub use exchanged::{Asking, Exchange, Exchanged, SignIn, Verb, Wanted};
pub use lines::{LineStreamAction, LineStreamOwner, LineStreams, MAX_RETAINED_STREAMS};
pub use refusal::Refusal;
pub use reply::Reply;
use shared::Lost;
pub use shared::{be_patient_for, is_shared};
pub use sockets::Sockets;
pub use upload::Upload;
pub use way::Told;

use kobo_protocol::home::{at_home, names_home, names_home_server};
use kobo_protocol::{TaskError, MAX_TASK_URL_LEN};
use moment::Moment;
use std::borrow::Cow;
use std::cell::{Cell, OnceCell, RefCell};
use std::fmt::Write as _;
use std::io::{Read, Write};
use std::net::{IpAddr, SocketAddr, TcpStream, ToSocketAddrs};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::mpsc::{sync_channel, Receiver, RecvTimeoutError, SyncSender, TrySendError};
use std::sync::{Arc, Mutex, OnceLock};
use std::thread;
use std::time::{Duration, Instant};

/// How long opening a connection may take before the host is called
/// unreachable.
///
/// Short on purpose. A reader whose radio is off, or which is associated with
/// a network that goes nowhere, should be told so in seconds rather than
/// minutes, and nothing has been said yet that would be worth waiting for.
const CONNECT_TIMEOUT: Duration = Duration::from_secs(30);

/// The first socket attempt before trying another resolved address or
/// checking the shared connection deadline again.
const CONNECT_ATTEMPT: Duration = Duration::from_millis(500);

/// The longest a single socket attempt is ever given, which is also the
/// longest a cancelled task can go on waiting for one.
const CONNECT_ATTEMPT_MAX: Duration = Duration::from_secs(4);

/// How long each attempt in the given pass over the addresses may take.
///
/// The first pass is short, so an address that goes nowhere, usually an IPv6
/// one on a network without IPv6, costs half a second before the next is
/// tried. Every pass used to be that short, and each attempt starts the
/// handshake again from nothing: a host whose answer took longer than half a
/// second to arrive, over a satellite link, a relayed tunnel or a busy
/// hotspot, was abandoned sixty times in a row and reported as unreachable
/// with its answers still on their way. So the time doubles with each pass.
fn connect_attempt(pass: u32) -> Duration {
    CONNECT_ATTEMPT
        .saturating_mul(1_u32.checked_shl(pass).unwrap_or(u32::MAX))
        .min(CONNECT_ATTEMPT_MAX)
}

/// A request head is small and must not pin application shutdown.
const REQUEST_HEAD_TIMEOUT: Duration = Duration::from_secs(10);

/// How long a server has to finish the handshake once it can be reached.
///
/// It was as short as the time for a request head. A connection that loses
/// packets sends each of them again after a second, then two, then four, and
/// was given up while the answer was on its way.
const HANDSHAKE_TIMEOUT: Duration = Duration::from_secs(30);

/// How long a connection may take to be ready before a second one is opened
/// beside it, and whichever is ready first is used.
///
/// Two connections to one server may take different ways through the network,
/// and when one of those loses most of what it carries the other is often
/// good. Long enough that a slow radio or a satellite does not pay for two
/// handshakes each time.
const SPARE_AFTER: Duration = Duration::from_secs(2);

/// DNS can return many addresses; attempting an unbounded list would turn one
/// application task into an unbounded number of sockets.
const MAX_RESOLVED_ADDRESSES: usize = 8;

/// Blocking system resolution is confined to this many process-wide workers.
///
/// A web page names some eight hosts, and one with advertisements forty, most
/// of them at the same moment. Where a question or its answer is lost the
/// system asks again only after seconds, and four such names used to hold up
/// all the others. A worker that has nothing to do costs a few kilobytes.
const RESOLVER_WORKERS: usize = 12;

/// Canceled lookups can wait behind a blocked resolver, but never without a
/// strict process-wide bound. One that finds no room waits outside.
const RESOLVER_QUEUE: usize = 24;

/// How long a server that has accepted the connection may stay silent.
///
/// Deliberately much longer than [`CONNECT_TIMEOUT`], because the two are not
/// the same failure. A host that will not answer at all is broken; a host that
/// has taken the request and is working on it is not. A reasoning model
/// answering a request for a four chapter script takes a measured hundred
/// seconds to send its first byte, and at thirty seconds every audiobook this
/// project generates failed as "the network was too slow to answer" -- which
/// was the runtime giving up, not the network.
const RESPONSE_TIMEOUT: Duration = Duration::from_secs(180);

/// How often somebody looks for room in the resolver's queue, which is hardly
/// ever full.
const RESOLVER_ROOM_POLL: Duration = Duration::from_millis(20);

/// How often a blocking socket wakes to notice task cancellation.
const IO_POLL: Duration = Duration::from_millis(250);

/// The largest response header block accepted before the body is refused.
const MAX_HEADER_BYTES: usize = 32 * 1024;

/// A malicious server cannot ask an e-reader UI to suppress retry forever.
const MAX_RETRY_AFTER_SECONDS: u32 = 60 * 60;

/// Runtime-only behavior layered on the existing protocol-11 request shape.
#[allow(
    clippy::struct_excessive_bools,
    reason = "each is one thing that a caller asks for by itself"
)]
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct RequestOptions {
    /// Prefix an uncredentialed page with the transport's final HTTPS address.
    pub report_address: bool,
    /// Refuse a page longer than asked for instead of cutting it short. Half
    /// an article can be read, and half a script does nothing.
    pub whole: bool,
    /// Return a small status envelope for HTTP 429 instead of flattening it
    /// into `NotFound`, so an opted-in application can honor `Retry-After`.
    pub report_rate_limit: bool,
    /// Keep a successful POST open until its task is cancelled, discarding
    /// blank keepalives. This is for APIs whose open request is the resource.
    pub wait_until_cancelled: bool,
    /// The body of this POST is a framed request, read with [`Asking`]. What
    /// it asks for is sent in place of the POST, and the answer comes back as
    /// [`Exchanged`] reads it: no redirect is followed and no status becomes a
    /// failure. Refused beside a credential, a header or any other option.
    pub exchange: bool,
    /// This POST may go to a server at home over plain `http` although it
    /// carries no credential, because it is how the reader gets one.
    ///
    /// The server says "not yet", "slow down" and "no" alike with a refusal,
    /// and which it was is in the body, so that body is the answer here.
    pub signs_in: bool,
}

/// Where Linux lists the routes it holds, and so whether there is a network.
const ROUTE_TABLE: &str = "/proc/net/route";

/// Decides whether a failure to connect was this reader's fault or the host's.
///
/// Only ever called *after* something has already failed, and that ordering is
/// the whole design. The radio on this reader powers down when idle and wakes
/// when a socket asks for it, so a check made before a request would report a
/// reader offline that was about to succeed. Asked afterwards it costs nothing
/// on the path where everything worked, and it can only sharpen a failure that
/// has already happened.
///
/// A default route is the question, not a ping: a ping needs a host to answer
/// and would fail for the same reasons the request just did.
///
/// Anywhere without a Linux route table, which is every host this is tested
/// on, is treated as having a network. A simulator that claimed to be offline
/// because it is not a Kobo would teach the apps the wrong lesson.
fn no_route_to_anywhere() -> bool {
    let Ok(table) = std::fs::read_to_string(ROUTE_TABLE) else {
        return false;
    };
    !has_default_route(&table)
}

/// True when the route table holds a usable default route.
///
/// The columns are iface, destination, gateway, flags, and the rest. A default
/// route is the one whose destination is all zeroes. Loopback is skipped
/// because a reader with nothing but `lo` is a reader with no network, and it
/// is exactly the state a powered-down radio leaves behind.
fn has_default_route(table: &str) -> bool {
    table
        .lines()
        .skip(1)
        .filter_map(|line| {
            let mut fields = line.split_whitespace();
            let interface = fields.next()?;
            let destination = fields.next()?;
            let flags = fields.nth(1)?;
            Some((interface, destination, flags))
        })
        .any(|(interface, destination, flags)| {
            let up = u32::from_str_radix(flags, 16).is_ok_and(|flags| flags & 1 != 0);
            interface != "lo" && destination.trim_start_matches('0').is_empty() && up
        })
}

/// The failure to report when a socket could not be opened.
fn could_not_connect() -> TaskError {
    if no_route_to_anywhere() {
        TaskError::Offline
    } else {
        TaskError::Unreachable
    }
}

/// The most response headers retained while parsing.
const MAX_RESPONSE_HEADERS: usize = 64;

/// How many redirects to follow before giving up.
///
/// Download links are almost always redirects: the one measured here,
/// Gutenberg's `.epub` URL, answers 302 and sends the caller elsewhere. Not
/// following them would make the runtime useless for the thing it exists for.
/// The chain is bounded so a server that loops cannot hold a task open.
const MAX_REDIRECTS: usize = 5;

/// A URL split into the parts a request needs.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Address {
    pub host: String,
    pub port: u16,
    pub path: String,
    authority: String,
    /// Spoken to without TLS. Only [`parse_server`] makes one of these.
    plain: bool,
}

impl Address {
    /// Whether this is a server at home that is reached over plain `http`.
    #[must_use]
    pub const fn is_plain(&self) -> bool {
        self.plain
    }
}

/// Splits an `https` URL, refusing anything this runtime will not fetch.
///
/// Plain `http` is rejected rather than upgraded. An application asking for an
/// unencrypted URL has made a mistake worth reporting, and silently rewriting
/// it would hide that the request it believed it made was not the one sent.
///
/// # Errors
///
/// Returns [`TaskError::NotFound`] for anything that is not a well formed
/// `https` URL with a host.
pub fn parse(url: &str) -> Result<Address, TaskError> {
    parse_server(url).and_then(|address| {
        if address.plain {
            Err(TaskError::NotFound)
        } else {
            Ok(address)
        }
    })
}

/// [`parse`], which also takes a plain `http` address on the home network.
///
/// Most people who run a server for their books or their house run it without
/// a certificate, and the address they type is `http://192.168.1.20:8083`. A
/// certificate for such an address is a day's work, and what it would protect
/// against is somebody already inside the house. So that one case is allowed,
/// and nothing else is: the host has to say by itself that it is at home, and
/// every address it turns out to have is checked again before it is dialled.
///
/// This is for the server an account is signed in to. Whatever an application
/// asks for without one still goes through [`parse`].
///
/// # Errors
///
/// Returns [`TaskError::NotFound`] for anything else, as [`parse`] does.
pub fn parse_server(url: &str) -> Result<Address, TaskError> {
    let target = url.parse::<http::Uri>().map_err(|_| TaskError::NotFound)?;
    let plain = match target.scheme_str() {
        Some("https") => false,
        Some("http") => true,
        _ => return Err(TaskError::NotFound),
    };
    let authority = target.authority().ok_or(TaskError::NotFound)?;
    // Credentials in a URL would be sent to the host and written into any log
    // that records the request, so they are refused rather than stripped.
    if authority.as_str().contains('@') {
        return Err(TaskError::NotFound);
    }
    let host = authority.host();
    if host.is_empty() {
        return Err(TaskError::NotFound);
    }
    if plain && !names_home_server(host) {
        return Err(TaskError::NotFound);
    }
    let port = authority.port_u16().unwrap_or(if plain { 80 } else { 443 });
    let path = target
        .path_and_query()
        .map_or("/", http::uri::PathAndQuery::as_str);
    Ok(Address {
        host: host.to_string(),
        port,
        path: path.to_string(),
        authority: authority.as_str().to_string(),
        plain,
    })
}

/// Where a request may go: with an account to sign in with, to the owner's
/// own server as well, which may be one at home without a certificate.
fn parse_for(url: &str, credential: Option<(&str, &str)>) -> Result<Address, TaskError> {
    if credential.is_some() {
        parse_server(url)
    } else {
        parse(url)
    }
}

/// Whether `url` has exactly the supplied HTTPS host and port.
///
/// Credential policy uses this instead of string prefixes, for which
/// `api.example.com.attacker.invalid` would look like the intended host.
#[must_use]
pub fn has_origin(url: &str, host: &str, port: u16) -> bool {
    parse(url).is_ok_and(|address| address.host.eq_ignore_ascii_case(host) && address.port == port)
}

/// What a server said, once the status line has been understood.
#[derive(Debug, Eq, PartialEq)]
pub enum Response<'a> {
    /// Borrowed when the server framed the body with a length, owned when it
    /// arrived chunked and had to be reassembled.
    Body(Cow<'a, [u8]>),
    /// The value of the `Location` header, which may be relative.
    Redirect(String),
}

/// A protocol-neutral body used only by requests that explicitly opt in to
/// HTTP rate-limit metadata.
///
/// It travels as ordinary task bytes, so the protocol remains version 11.
/// The upstream response body is deliberately omitted: rate-limit pages often
/// contain request identifiers and are not needed to decide when to retry.
fn rate_limit_envelope(seconds: Option<u32>) -> Vec<u8> {
    format!(
        "COBALT-HTTP/1 429\nRetry-After: {}\n\n",
        seconds.map_or_else(|| "-".to_owned(), |seconds| seconds.to_string())
    )
    .into_bytes()
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum RateLimit {
    No,
    Limited(Option<u32>),
}

/// Reads bounded rate-limit metadata without retaining the response body.
fn rate_limit(response: &[u8]) -> Result<RateLimit, TaskError> {
    let mut headers = [httparse::EMPTY_HEADER; MAX_RESPONSE_HEADERS];
    let mut parsed = httparse::Response::new(&mut headers);
    match parsed.parse(response) {
        Ok(httparse::Status::Complete(end)) if end <= MAX_HEADER_BYTES => {}
        Ok(httparse::Status::Complete(_) | httparse::Status::Partial) | Err(_) => {
            return Err(TaskError::Unreachable);
        }
    }
    if parsed.code != Some(429) {
        return Ok(RateLimit::No);
    }
    Ok(RateLimit::Limited(
        header(parsed.headers, "retry-after")
            .and_then(|value| value.parse::<u32>().ok())
            .map(|seconds| seconds.min(MAX_RETRY_AFTER_SECONDS)),
    ))
}

/// Undoes what the server wrapped a body in to send it.
///
/// # Errors
///
/// Returns [`TaskError::Unreachable`] for a body that is not the one its
/// headers describe, and [`TaskError::TooLarge`] for one that unpacks to more
/// than `max_bytes`.
fn whole_body<'a>(
    headers: &[httparse::Header<'_>],
    body: &'a [u8],
    max_bytes: u32,
) -> Result<Cow<'a, [u8]>, TaskError> {
    // Framing first, then encoding. A chunked gzip reply is two
    // separate wrappers in a fixed order, and every large CDN sends
    // exactly that: the chunks are how the body was sent, the gzip is
    // what the body is.
    expanded(headers, unwrapped(headers, body)?, max_bytes)
}

/// Undoes only how a body was sent, and leaves it packed if it is.
fn unwrapped<'a>(
    headers: &[httparse::Header<'_>],
    body: &'a [u8],
) -> Result<Cow<'a, [u8]>, TaskError> {
    // Chunked is not an exotic case to handle later: every large CDN
    // answers HTTP/1.1 with it, and api.openai.com behind Cloudflare
    // always does. Handing the framing back as if it were the body
    // means the caller sees `1f4\r\n{"id":...` and reports the reply as
    // unreadable, which is exactly how this was found.
    let chunked = transfer_is_chunked(headers)?;
    let length = content_length(headers)?;
    if chunked && length.is_some() {
        return Err(TaskError::Unreachable);
    }
    if chunked {
        return decode_chunked(body).map(Cow::Owned);
    }
    if length.is_some_and(|length| body.len() != length) {
        return Err(TaskError::Unreachable);
    }
    Ok(Cow::Borrowed(body))
}

/// Separates a response into its status code and its body.
///
/// # Errors
///
/// Returns [`TaskError::Unreachable`] if the response is not recognisable
/// HTTP, [`TaskError::NotFound`] for a 4xx status, and
/// [`TaskError::Unreachable`] for a 5xx one.
pub fn split_response(response: &[u8], max_bytes: u32) -> Result<Response<'_>, TaskError> {
    let mut headers = [httparse::EMPTY_HEADER; MAX_RESPONSE_HEADERS];
    let mut parsed = httparse::Response::new(&mut headers);
    let head_end = match parsed.parse(response) {
        Ok(httparse::Status::Complete(end)) if end <= MAX_HEADER_BYTES => end,
        Ok(httparse::Status::Complete(_) | httparse::Status::Partial) | Err(_) => {
            return Err(TaskError::Unreachable);
        }
    };
    let status = parsed.code.ok_or(TaskError::Unreachable)?;
    let headers = parsed.headers;
    match status {
        200..=299 => whole_body(headers, &response[head_end..], max_bytes).map(Response::Body),
        // The range started past the end of the document, which is what asking
        // for the next piece of a book that has just ended looks like. An
        // empty body says "nothing further" to a caller reading in pieces; the
        // alternative is reporting the last page of every book as a failure.
        416 => Ok(Response::Body(Cow::Borrowed(&[]))),
        // 304 carries no body and no Location, so it is not a redirect here.
        301..=303 | 307 | 308 => header(headers, "location")
            .map(|target| Response::Redirect(target.to_string()))
            .ok_or(TaskError::Unreachable),
        // Told apart from every other refusal because it is the one a reader
        // can do something about. A catalogue behind a subscription answers
        // exactly this, and reporting it as "not found" sent them looking for
        // a book rather than for a login.
        //
        // A host that counts requests may say 403 where 429 is meant. Its
        // headers tell the two apart: nothing left of the allowance, or a
        // time to come back. Said as a refusal, that reached the owner as
        // Settings not being allowed to use the network.
        403 if header(headers, "retry-after").is_some()
            || header(headers, "x-ratelimit-remaining").is_some_and(|left| left.trim() == "0") =>
        {
            Err(TaskError::RateLimited(retry_after_seconds(headers)))
        }
        401 | 403 => Err(TaskError::Unauthorized),
        429 => Err(TaskError::RateLimited(retry_after_seconds(headers))),
        // A server that has broken is not a host answering "no". NotFound is
        // documented as a real answer from a host that is working, and every
        // 5xx used to land there: when the poetry service started returning
        // its framework's error page, the poetry application told readers
        // there were no poems matching their search. The reader was blamed for
        // the query, and the one thing worth doing about it, trying again
        // later, is what Unreachable already says.
        //
        // A 408 is the host giving up on a request that was slow to reach it,
        // and says nothing about what was asked for.
        408 => Err(TaskError::TimedOut),
        400..=499 => Err(TaskError::NotFound),
        // 5xx lands here with everything else this runtime does not recognise,
        // which is what Unreachable is for: the host did not answer usefully.
        _ => Err(TaskError::Unreachable),
    }
}

/// What [`take_response`] gives back: a [`Response`] that owns its body.
#[derive(Debug, Eq, PartialEq)]
enum Taken {
    Body(Vec<u8>),
    Redirect(String),
}

/// [`split_response`] for a caller that is finished with the response, which
/// is every ordinary request.
///
/// A body that arrived as it was written is the tail of the response, so it
/// is moved to the front of the memory it is already in. It used to be copied
/// out with the response still held, and a picture or a book of several
/// megabytes was in memory twice at the moment it arrived.
///
/// # Errors
///
/// The same as [`split_response`].
fn take_response(mut response: Vec<u8>, max_bytes: u32) -> Result<Taken, TaskError> {
    if let Some((start, coding)) = chunked_body(&response)? {
        let length = join_chunks(&mut response[start..])?;
        response.truncate(start + length);
        if coding != Coding::Identity {
            return coding
                .expand(&response[start..], max_bytes)
                .map(Taken::Body);
        }
        response.drain(..start);
        response.shrink_to_fit();
        return Ok(Taken::Body(response));
    }
    let tail = match split_response(&response, max_bytes)? {
        Response::Redirect(location) => return Ok(Taken::Redirect(location)),
        Response::Body(Cow::Owned(mut body)) => {
            body.shrink_to_fit();
            return Ok(Taken::Body(body));
        }
        Response::Body(Cow::Borrowed(body)) => body.len(),
    };
    response.drain(..response.len() - tail);
    response.shrink_to_fit();
    Ok(Taken::Body(response))
}

/// Where the body of an answer that came in chunks starts, and how it is
/// packed. `None` for every other answer, which [`split_response`] reads.
///
/// # Errors
///
/// The same as [`split_response`] for the framing and the coding.
fn chunked_body(response: &[u8]) -> Result<Option<(usize, Coding)>, TaskError> {
    let mut headers = [httparse::EMPTY_HEADER; MAX_RESPONSE_HEADERS];
    let mut parsed = httparse::Response::new(&mut headers);
    let Ok(httparse::Status::Complete(end)) = parsed.parse(response) else {
        return Ok(None);
    };
    if end > MAX_HEADER_BYTES || !matches!(parsed.code, Some(200..=299)) {
        return Ok(None);
    }
    if !transfer_is_chunked(parsed.headers)? {
        return Ok(None);
    }
    if content_length(parsed.headers)?.is_some() {
        return Err(TaskError::Unreachable);
    }
    Ok(Some((end, Coding::of(parsed.headers)?)))
}

/// How a server packed a body, of the ways that it is offered.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Coding {
    /// Not at all.
    Identity,
    Gzip,
    Brotli,
    /// This one is not offered, and still comes from some.
    Zstd,
}

impl Coding {
    /// # Errors
    ///
    /// Anything else is a coding the runtime never offered to read. Rather
    /// than hand a caller bytes that look like a truncated document, it is
    /// refused the way any unreadable reply is.
    fn of(headers: &[httparse::Header<'_>]) -> Result<Self, TaskError> {
        match header(headers, "content-encoding") {
            None => Ok(Self::Identity),
            Some(encoding) if gzip::is_identity(encoding) => Ok(Self::Identity),
            Some(encoding) if gzip::is_gzip(encoding) => Ok(Self::Gzip),
            Some(encoding) if brotli::is_brotli(encoding) => Ok(Self::Brotli),
            Some(encoding) if zstd::is_zstd(encoding) => Ok(Self::Zstd),
            Some(_) => Err(TaskError::Unreachable),
        }
    }

    fn expand(self, body: &[u8], max_bytes: u32) -> Result<Vec<u8>, TaskError> {
        match self {
            Self::Identity => Ok(body.to_vec()),
            Self::Gzip => gzip::expand(body, max_bytes),
            Self::Brotli => brotli::expand(body, max_bytes),
            Self::Zstd => zstd::expand(body, max_bytes as usize).map_err(|wrong| match wrong {
                zstd::Wrong::TooLarge => TaskError::TooLarge,
                zstd::Wrong::Broken => TaskError::Unreachable,
            }),
        }
    }
}

/// Reads either Retry-After form and bounds hostile values to one hour.
fn retry_after_seconds(headers: &[httparse::Header<'_>]) -> u32 {
    let Some(value) = header(headers, "retry-after").map(str::trim) else {
        return 60;
    };
    if let Ok(seconds) = value.parse::<u64>() {
        return seconds.clamp(1, 60 * 60) as u32;
    }
    if value.bytes().all(|byte| byte.is_ascii_digit()) {
        return 60 * 60;
    }
    httpdate::parse_http_date(value)
        .ok()
        .and_then(|deadline| deadline.duration_since(std::time::SystemTime::now()).ok())
        .map_or(1, |delay| delay.as_secs().clamp(1, 60 * 60) as u32)
}

/// Undoes the content coding the server applied, if it applied one.
///
/// A body with no `Content-Encoding`, or one that says `identity`, is handed
/// straight back and never copied.
fn expanded<'a>(
    headers: &[httparse::Header<'_>],
    body: Cow<'a, [u8]>,
    max_bytes: u32,
) -> Result<Cow<'a, [u8]>, TaskError> {
    match Coding::of(headers)? {
        Coding::Identity => Ok(body),
        coding => coding.expand(&body, max_bytes).map(Cow::Owned),
    }
}

/// Reads one ASCII header value, matching the name case insensitively.
fn header<'a>(headers: &[httparse::Header<'a>], wanted: &str) -> Option<&'a str> {
    headers.iter().find_map(|header| {
        if header.name.eq_ignore_ascii_case(wanted) {
            std::str::from_utf8(header.value).ok().map(str::trim)
        } else {
            None
        }
    })
}

/// Accepts the one transfer coding this transport implements.
fn transfer_is_chunked(headers: &[httparse::Header<'_>]) -> Result<bool, TaskError> {
    let mut codings = 0_u8;
    for header in headers
        .iter()
        .filter(|header| header.name.eq_ignore_ascii_case("transfer-encoding"))
    {
        let value = std::str::from_utf8(header.value).map_err(|_| TaskError::Unreachable)?;
        for coding in value.split(',') {
            codings = codings.checked_add(1).ok_or(TaskError::Unreachable)?;
            if !coding.trim().eq_ignore_ascii_case("chunked") {
                return Err(TaskError::Unreachable);
            }
        }
    }
    match codings {
        0 => Ok(false),
        1 => Ok(true),
        _ => Err(TaskError::Unreachable),
    }
}

/// Reads a unique, decimal content length.
fn content_length(headers: &[httparse::Header<'_>]) -> Result<Option<usize>, TaskError> {
    let mut length = None;
    for header in headers
        .iter()
        .filter(|header| header.name.eq_ignore_ascii_case("content-length"))
    {
        let parsed = std::str::from_utf8(header.value)
            .ok()
            .and_then(|value| value.trim().parse::<usize>().ok())
            .ok_or(TaskError::Unreachable)?;
        if length.is_some_and(|previous| previous != parsed) {
            return Err(TaskError::Unreachable);
        }
        length = Some(parsed);
    }
    Ok(length)
}

/// Resolves a `Location` value against the request it answered.
///
/// Servers are entitled to send a relative target, and a runtime that only
/// understood absolute ones would fail on a large share of real download
/// links. Anything that resolves to something other than `https` is refused,
/// so a redirect cannot quietly downgrade a request to plaintext.
///
/// # Errors
///
/// Returns [`TaskError::NotFound`] for a target this runtime will not follow.
pub fn resolve_redirect(from: &Address, location: &str) -> Result<String, TaskError> {
    let base = format!("https://{}{}", from.authority, from.path);
    let mut to = url::Url::parse(&base)
        .and_then(|base| base.join(location))
        .map_err(|_| TaskError::NotFound)?;
    // An `http` target is upgraded rather than followed. This is not a
    // relaxation of the rule that a redirect may never downgrade a request:
    // the request still goes over TLS, and a host that does not serve the
    // target over TLS fails rather than falling back.
    //
    // It exists because real servers do this. Project Gutenberg answers
    // `https://www.gutenberg.org/ebooks/2641.txt.utf-8` with a redirect to
    // `http://www.gutenberg.org/cache/epub/2641/pg2641.txt`, and the same file
    // is served perfectly well over TLS. Refusing outright made a large part
    // of the catalogue undownloadable, which is how this was found.
    if to.scheme() == "http" {
        to.set_scheme("https").map_err(|()| TaskError::NotFound)?;
    }
    // Every other scheme is no fetch, and a name or a password in an address
    // is refused as it is by `parse`.
    if to.scheme() != "https" || !to.username().is_empty() || to.password().is_some() {
        return Err(TaskError::NotFound);
    }
    // One that no task could have named is not asked for either. It would only
    // be found out once the whole answer had come.
    if to.as_str().len() > MAX_TASK_URL_LEN {
        return Err(TaskError::NotFound);
    }
    // Whether the host may be reached is not decided here, where there is only
    // its name: a public name can stand for an address in the house. That is
    // checked for each step, on the addresses that the name turns out to have.
    Ok(to.into())
}

/// Reassembles a `Transfer-Encoding: chunked` body.
///
/// The format is a hexadecimal length, an optional `;extension`, CRLF, that
/// many bytes, CRLF, repeated until a zero length. Trailers may follow and are
/// discarded: nothing this runtime does acts on one.
///
/// # Errors
///
/// Returns [`TaskError::Unreachable`] for framing that does not parse or a body
/// that ends mid-chunk. A partial body is not returned as if it were complete,
/// because a caller cannot tell truncated JSON from malformed JSON and would
/// report the wrong thing to the reader.
fn decode_chunked(body: &[u8]) -> Result<Vec<u8>, TaskError> {
    let mut out = body.to_vec();
    let length = join_chunks(&mut out)?;
    out.truncate(length);
    Ok(out)
}

/// [`decode_chunked`] in the memory the body is already in: moves the chunks
/// together at its start and answers how long they are.
fn join_chunks(body: &mut [u8]) -> Result<usize, TaskError> {
    let mut at = 0;
    let mut joined = 0;
    loop {
        let rest = body.get(at..).ok_or(TaskError::Unreachable)?;
        let (line_end, size) = match httparse::parse_chunk_size(rest) {
            Ok(httparse::Status::Complete(parsed)) => parsed,
            Ok(httparse::Status::Partial) | Err(_) => return Err(TaskError::Unreachable),
        };
        let size = usize::try_from(size).map_err(|_| TaskError::Unreachable)?;
        let rest = &rest[line_end..];
        if size == 0 {
            let mut trailers = [httparse::EMPTY_HEADER; MAX_RESPONSE_HEADERS];
            let end = match httparse::parse_headers(rest, &mut trailers) {
                Ok(httparse::Status::Complete((end, _))) => end,
                Ok(httparse::Status::Partial) | Err(_) => return Err(TaskError::Unreachable),
            };
            return if end == rest.len() {
                Ok(joined)
            } else {
                Err(TaskError::Unreachable)
            };
        }
        let framed = size.checked_add(2).ok_or(TaskError::Unreachable)?;
        if rest.len() < framed || &rest[size..framed] != b"\r\n" {
            return Err(TaskError::Unreachable);
        }
        let start = at + line_end;
        body.copy_within(start..start + size, joined);
        joined += size;
        at = start + framed;
    }
}

/// Fetches `url`, returning at most `max_bytes` of body.
///
/// # Errors
///
/// Distinguishes the failures an application can act on: a name that does not
/// resolve or a host that refuses is [`TaskError::Unreachable`], a response
/// past the ceiling is [`TaskError::TooLarge`], and a refusal by the server is
/// [`TaskError::NotFound`].
pub fn fetch(url: &str, max_bytes: u32) -> Result<Vec<u8>, TaskError> {
    let cancel = AtomicBool::new(false);
    get(
        url,
        None,
        max_bytes,
        None,
        &[],
        RequestOptions::default(),
        FetchMode::Normal,
        &cancel,
    )
    .map(|fetched| fetched.body)
}

/// Fetches `url` starting `offset` bytes in, returning at most `max_bytes`.
///
/// This is what makes a long book readable on a device with a small transport
/// ceiling. A plain-text Gutenberg novel is regularly several times the
/// largest response this runtime will carry, and without a way to ask for the
/// next part the only options are refusing the book or truncating it silently.
///
/// The range is sent for every piece, **including the first**. Asking for the
/// first 256 KB of a book without one means the server sends all 738 KB of it
/// and the ceiling then rejects the answer, so the opening page of any book
/// larger than one chunk could never be read at all.
///
/// A server that ignores the range answers `200` with the whole document, and
/// the ceiling then reports it as too large rather than handing back the
/// beginning of the book labelled as the middle.
///
/// `credential`, when present, is the runtime-owned secret header, kept apart
/// so redirects cannot mistake it for an ordinary application header.
///
/// `headers` are the non-secret headers the application asked for, already
/// checked by the runtime against the ones it owns itself: an application
/// cannot be one of these headers, because `offset` is the only thing
/// permitted to become `Range`, so a `Fetch` could never ask for a piece
/// other than the one the byte ceiling agreed to.
///
/// # Errors
///
/// The same distinctions [`fetch`] makes.
pub fn fetch_from(
    url: &str,
    offset: u32,
    max_bytes: u32,
    credential: Option<(&str, &str)>,
    headers: &[(&str, &str)],
) -> Result<Vec<u8>, TaskError> {
    let cancel = AtomicBool::new(false);
    fetch_from_controlled(
        url,
        offset,
        max_bytes,
        credential,
        headers,
        RequestOptions::default(),
        &cancel,
    )
}

/// The cancellable runtime form of [`fetch_from`].
///
/// Applications cannot call this function: the policy runner supplies both
/// the resolved credential and the runtime-only options.
///
/// # Errors
///
/// Returns the same bounded transport failures as [`fetch_from`], plus
/// cancellation as [`TaskError::TimedOut`] for the policy runner to translate.
pub fn fetch_from_controlled(
    url: &str,
    offset: u32,
    max_bytes: u32,
    credential: Option<(&str, &str)>,
    headers: &[(&str, &str)],
    options: RequestOptions,
    cancel: &AtomicBool,
) -> Result<Vec<u8>, TaskError> {
    let ask = |offset| {
        fetch_checked(
            url,
            offset,
            max_bytes,
            credential,
            headers,
            options,
            FetchMode::Normal,
            cancel,
        )
    };
    if !options.report_address {
        return ask(Some(offset)).map(|fetched| fetched.body);
    }
    let fetched = match ask((offset > 0).then_some(offset)) {
        // A page, a sheet or a script is wanted from its beginning, and
        // nobody counts its bytes, so it is asked for as browsers ask: whole,
        // and packed. Text is a quarter of its size that way, and over Wi-Fi
        // that is worth more than anything else done here. Only one too long
        // for the caller is asked for as a piece, which opens it cut short.
        Err(TaskError::TooLarge) if !options.whole => ask(Some(offset))?,
        fetched => fetched?,
    };
    let room = (max_bytes as usize).saturating_sub(fetched.address.len() + ADDRESS_FRAME);
    if options.whole && fetched.body.len() > room {
        return Err(TaskError::TooLarge);
    }
    addressed_page(fetched, max_bytes)
}

/// What stands around the address in front of a page.
const ADDRESS_FRAME: usize = "\0Cobalt-URL \n".len();

// Always frame opted-in responses, including unchanged destinations. A
// server-supplied body must never be able to claim another site's address.
//
// The address takes its room from the end of the body rather than pushing
// the answer past the cap. A long page arrives as exactly the first `limit`
// bytes the range asked for, so refusing whatever no longer fits once the
// address is in front turned every page of that length into a failure where
// it used to open cut short. Only a page within an address's length of the
// cap gives anything up, and only its last bytes; the caller still never
// receives more than it asked for.
fn addressed_page(fetched: Fetched, limit: u32) -> Result<Vec<u8>, TaskError> {
    let Fetched { address, mut body } = fetched;
    if address.len() > MAX_TASK_URL_LEN || address.contains(['\n', '\r']) {
        return Err(TaskError::TooLarge);
    }
    let prefix = format!("\0Cobalt-URL {address}\n");
    let Some(room) = (limit as usize).checked_sub(prefix.len()) else {
        return Err(TaskError::TooLarge);
    };
    body.truncate(room);
    let size = prefix.len() + body.len();
    body.resize(size, 0);
    body.copy_within(..size - prefix.len(), prefix.len());
    body[..prefix.len()].copy_from_slice(prefix.as_bytes());
    Ok(body)
}

/// A body, and the address it was served from once redirects were followed.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Fetched {
    pub body: Vec<u8>,
    pub address: String,
}

/// [`fetch_from_controlled`], also answering where the body finally came
/// from.
///
/// A caller that resolves addresses written inside the body, as a web page's
/// pictures and links are, needs the address after redirects: a page asked
/// for at `/go` and served from `/articles/story/` names its `photo.jpg`
/// relative to the second.
///
/// # Errors
///
/// The same failures as [`fetch_from_controlled`].
pub fn fetch_from_controlled_at(
    url: &str,
    offset: u32,
    max_bytes: u32,
    credential: Option<(&str, &str)>,
    headers: &[(&str, &str)],
    options: RequestOptions,
    cancel: &AtomicBool,
) -> Result<Fetched, TaskError> {
    fetch_checked(
        url,
        Some(offset),
        max_bytes,
        credential,
        headers,
        options,
        FetchMode::Normal,
        cancel,
    )
}

/// Fetch a page or picture for a paired reader. Restrict every redirect and
/// every connection to public destinations, including subresources.
///
/// # Errors
/// As for [`fetch_from_controlled_at`], with [`TaskError::Denied`] for
/// non-public destinations.
pub fn fetch_public_at(
    url: &str,
    max_bytes: u32,
    headers: &[(&str, &str)],
    cancel: &AtomicBool,
) -> Result<Fetched, TaskError> {
    fetch_checked(
        url,
        Some(0),
        max_bytes,
        None,
        headers,
        RequestOptions::default(),
        FetchMode::Public,
        cancel,
    )
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum FetchMode {
    Normal,
    Refusals,
    Public,
}

/// [`fetch_from_controlled`], but a 4xx answer comes back as a [`Refusal`]
/// status envelope holding the start of its body, instead of being flattened
/// into a [`TaskError`].
///
/// For a caller that has to tell refusals apart by what the server said,
/// such as "slow down" from "out of credit", which share a status. Read the
/// bytes with [`Refusal::parse_envelope`] before treating them as a body.
///
/// # Errors
/// The same failures as [`fetch_from_controlled`], except that a 4xx is not
/// one of them.
pub fn fetch_from_with_refusals(
    url: &str,
    offset: u32,
    max_bytes: u32,
    credential: Option<(&str, &str)>,
    headers: &[(&str, &str)],
    options: RequestOptions,
    cancel: &AtomicBool,
) -> Result<Vec<u8>, TaskError> {
    fetch_checked(
        url,
        Some(offset),
        max_bytes,
        credential,
        headers,
        options,
        FetchMode::Refusals,
        cancel,
    )
    .map(|fetched| fetched.body)
}

#[allow(
    clippy::too_many_arguments,
    clippy::fn_params_excessive_bools,
    reason = "one validation path for all fetch modes"
)]
fn fetch_checked(
    url: &str,
    offset: Option<u32>,
    max_bytes: u32,
    credential: Option<(&str, &str)>,
    headers: &[(&str, &str)],
    options: RequestOptions,
    mode: FetchMode,
    cancel: &AtomicBool,
) -> Result<Fetched, TaskError> {
    // The last gate before the socket, and the same one `post` applies to its
    // own headers: both names and values may ultimately originate outside the
    // runtime, so grammar is checked here rather than trusted from upstream.
    let valid_header = |name: &str, value: &str| {
        name.parse::<http::HeaderName>().is_ok() && value.parse::<http::HeaderValue>().is_ok()
    };
    if credential.is_some_and(|(name, value)| !valid_header(name, value))
        || headers
            .iter()
            .any(|(name, value)| !valid_header(name, value))
    {
        return Err(TaskError::Denied);
    }
    if options.wait_until_cancelled || options.exchange {
        return Err(TaskError::Denied);
    }
    get(
        url, offset, max_bytes, credential, headers, options, mode, cancel,
    )
}

/// The one implementation behind [`fetch`] and [`fetch_from`].
#[allow(
    clippy::too_many_arguments,
    clippy::fn_params_excessive_bools,
    reason = "one private implementation behind every public fetch form"
)]
fn get(
    url: &str,
    offset: Option<u32>,
    max_bytes: u32,
    credential: Option<(&str, &str)>,
    headers: &[(&str, &str)],
    options: RequestOptions,
    mode: FetchMode,
    cancel: &AtomicBool,
) -> Result<Fetched, TaskError> {
    let mut target = url.to_string();
    let mut forwarded = headers;
    for _ in 0..=MAX_REDIRECTS {
        // The public mode never carries a credential, so it never gets here
        // with a plain address.
        let address = parse_for(&target, credential)?;
        let response = request(
            &address,
            &Method::Get {
                offset,
                credential,
                headers: forwarded,
                streaming: false,
            },
            max_bytes,
            if mode == FetchMode::Public {
                Reach::Public
            } else {
                Reach::Anywhere
            },
            cancel,
        )?;
        if mode == FetchMode::Refusals {
            if let Some(refusal) =
                Refusal::from_response(&response, &refusal::secrets_of(credential))?
            {
                return Ok(Fetched {
                    body: refusal.envelope(),
                    address: target,
                });
            }
        }
        if options.report_rate_limit {
            if let RateLimit::Limited(delay) = rate_limit(&response)? {
                return Ok(Fetched {
                    body: rate_limit_envelope(delay),
                    address: target,
                });
            }
        }
        match take_response(response, max_bytes)? {
            Taken::Body(body) => {
                return if body.len() > max_bytes as usize {
                    Err(TaskError::TooLarge)
                } else {
                    Ok(Fetched {
                        body,
                        address: target,
                    })
                };
            }
            Taken::Redirect(location) => {
                let next = resolve_redirect(&address, &location)?;
                let next_address = parse(&next)?;
                forwarded = redirect_headers(&address, &next_address, credential, forwarded)?;
                target = next;
            }
        }
    }
    Err(TaskError::Unreachable)
}

/// Keeps ordinary application headers on same-origin redirects. Any redirect
/// carrying a runtime credential is denied: the target cannot be re-authorized
/// after the server chooses it, even when it has the same origin.
fn redirect_headers<'a>(
    current: &Address,
    next: &Address,
    credential: Option<(&str, &str)>,
    headers: &'a [(&'a str, &'a str)],
) -> Result<&'a [(&'a str, &'a str)], TaskError> {
    if credential.is_some() {
        return Err(TaskError::Denied);
    }
    if next.host.eq_ignore_ascii_case(&current.host) && next.port == current.port {
        return Ok(headers);
    }
    Ok(&[])
}

/// What is sent, beyond the address.
/// Explicit methods for requests carrying a body. Callers must authorize the
/// selected method separately; this type does not confer credential permission.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum WriteMethod {
    Post,
    Put,
    Patch,
}
impl WriteMethod {
    const fn verb(self) -> &'static str {
        match self {
            Self::Post => "POST",
            Self::Put => "PUT",
            Self::Patch => "PATCH",
        }
    }
}

enum Method<'a> {
    Get {
        /// Where to start reading, as a byte offset, or `None` to ask for the
        /// whole document with no range header at all.
        offset: Option<u32>,
        /// The runtime-owned credential, kept separate from application
        /// headers so redirect handling retains its provenance.
        credential: Option<(&'a str, &'a str)>,
        /// Further headers the request needs, none of them secret and none of
        /// them `Range`: that one is derived from `offset` alone, in [`head`],
        /// so an application cannot widen or move the piece it was granted.
        headers: &'a [(&'a str, &'a str)],
        /// A retained line stream asks for identity encoding and is never put
        /// in the ordinary idle-connection cache.
        streaming: bool,
    },
    Body {
        method: WriteMethod,
        body: &'a [u8],
        content_type: &'a str,
        /// The credential header, already assembled as a name and its value.
        credential: Option<(&'a str, &'a str)>,
        /// Further headers the request needs, none of them secret.
        headers: &'a [(&'a str, &'a str)],
    },
    /// A request the application wrote out, already checked.
    Framed(&'a Exchange<'a>),
}

impl Method<'_> {
    fn verb(&self) -> &'static str {
        match self {
            Self::Get { .. } => "GET",
            Self::Body { method, .. } => method.verb(),
            Self::Framed(exchange) => exchange.asking.verb.as_str(),
        }
    }

    /// Whether this may be sent a second time, and so whether it may be
    /// written to a kept connection, which is where it can get lost without
    /// anybody having read it.
    fn repeats(&self) -> bool {
        match self {
            Self::Get { .. } => true,
            Self::Body { .. } => false,
            Self::Framed(exchange) => exchange.repeats(),
        }
    }

    /// What is sent behind the head, if all of it is here.
    fn body(&self) -> Option<&[u8]> {
        match self {
            Self::Get { .. } => None,
            Self::Body { body, .. } => Some(body),
            Self::Framed(exchange) => exchange.bytes(),
        }
    }

    /// What is sent behind the head while it still arrives.
    fn upload(&self) -> Option<&Upload> {
        match self {
            Self::Framed(exchange) => exchange.upload(),
            Self::Get { .. } | Self::Body { .. } => None,
        }
    }

    /// Whether this may go over a connection that others share.
    ///
    /// The files of a page do. A stream of lines holds its connection for as
    /// long as it is listened to. A write to a service, which goes out once
    /// and may be answered minutes later, keeps one of its own as well: there
    /// is only ever one of them at a time, so there is nothing to gain. So does
    /// a body that is sent as it arrives, which is long, and would keep what
    /// the page is waiting for from getting through.
    fn shares(&self) -> bool {
        match self {
            Self::Get { streaming, .. } => !streaming,
            Self::Framed(exchange) => exchange.upload().is_none(),
            Self::Body { .. } => false,
        }
    }

    /// Tells whoever uses an answer while it comes what there is of it.
    fn hears(&self, answer: &[u8]) -> Result<(), TaskError> {
        match self {
            Self::Framed(Exchange { hears: Some(h), .. }) => h(answer),
            _ => Ok(()),
        }
    }

    /// Whether there is anybody to tell.
    fn is_heard(&self) -> bool {
        matches!(self, Self::Framed(Exchange { hears: Some(_), .. }))
    }

    /// Whether the body behind this head is wanted.
    fn wants(&self, head: &[u8]) -> bool {
        match self {
            Self::Framed(exchange) => exchange.wanted.is_none_or(|wanted| wanted(head)),
            Self::Get { .. } | Self::Body { .. } => true,
        }
    }

    /// What the application asked for in a frame, if this is one.
    fn framed(&self) -> Option<Verb> {
        match self {
            Self::Framed(exchange) => Some(exchange.asking.verb),
            Self::Get { .. } | Self::Body { .. } => None,
        }
    }

    /// Notes how it goes, for whoever has asked to be told of that.
    fn note(&self, note: impl FnOnce(&mut way::Steps)) {
        if let Self::Framed(Exchange { way: Some(way), .. }) = self {
            way.note(note);
        }
    }

    /// It is sent now, for the first time or once more: over a connection that
    /// was opened for it, or over one that was there.
    fn goes_over(&self, line: Option<way::Connected>) {
        self.note(|steps| {
            *steps = way::Steps {
                line,
                asked: Some(Instant::now()),
                ..way::Steps::default()
            };
        });
    }
}

/// Sends `body` to `url` and returns at most `max_bytes` of the answer.
///
/// `credential`, when present, is a header name and its complete value, the
/// caller decides whether that is `Authorization: Bearer …`, `x-api-key: …` or
/// something else, because the convention differs by service and choosing one
/// here would mean every other service needs a proxy in front of it.
///
/// It is taken as a parameter rather than read from anywhere here because the
/// only caller that has one is the runtime: an application names a secret and
/// never sees its value, so a credential cannot leak through an application's
/// own memory, logs or crash dump.
///
/// Redirects are deliberately **not** followed. Replaying a body at whatever
/// address a server names is how a request meant for one host ends up, headers
/// and credential included, at another.
///
/// # Errors
///
/// The same distinctions [`fetch`] makes: [`TaskError::Unreachable`] for a
/// host that cannot be reached, [`TaskError::TooLarge`] past the ceiling, and
/// [`TaskError::NotFound`] for a refusal by the server.
pub fn post(
    url: &str,
    body: &[u8],
    content_type: &str,
    credential: Option<(&str, &str)>,
    headers: &[(&str, &str)],
    max_bytes: u32,
) -> Result<Vec<u8>, TaskError> {
    let cancel = AtomicBool::new(false);
    post_controlled(
        url,
        body,
        content_type,
        credential,
        headers,
        max_bytes,
        RequestOptions::default(),
        &cancel,
    )
}

/// The cancellable runtime form of [`post`].
///
/// A wait-until-cancelled POST is sent exactly once. Once the server accepts
/// it, body bytes are discarded until the task is cancelled; neither stale
/// connections nor transport failures ever replay the request.
///
/// # Errors
///
/// Returns the same bounded transport failures as [`post`]. Cancellation is
/// returned as [`TaskError::TimedOut`] so the policy runner can report the
/// task's explicit cancelled outcome.
#[allow(
    clippy::too_many_arguments,
    reason = "the runtime transport boundary keeps body, credential, headers, limits, options, and cancellation explicit"
)]
pub fn post_controlled(
    url: &str,
    body: &[u8],
    content_type: &str,
    credential: Option<(&str, &str)>,
    headers: &[(&str, &str)],
    max_bytes: u32,
    options: RequestOptions,
    cancel: &AtomicBool,
) -> Result<Vec<u8>, TaskError> {
    write_controlled(
        WriteMethod::Post,
        url,
        body,
        content_type,
        credential,
        headers,
        max_bytes,
        options,
        cancel,
    )
}

/// Sends one explicitly selected POST, PUT or PATCH request. Neither redirects
/// nor stale-connection failures replay it. The runtime must apply method-aware
/// credential authorization before calling this transport boundary.
///
/// # Errors
/// Returns the bounded failures of [`post_controlled`]. Retained requests are
/// supported only for POST; PUT/PATCH with that option are refused before I/O.
#[allow(
    clippy::too_many_arguments,
    reason = "explicit authorized HTTP transport boundary"
)]
pub fn write_controlled(
    method: WriteMethod,
    url: &str,
    body: &[u8],
    content_type: &str,
    credential: Option<(&str, &str)>,
    headers: &[(&str, &str)],
    max_bytes: u32,
    options: RequestOptions,
    cancel: &AtomicBool,
) -> Result<Vec<u8>, TaskError> {
    let write = WriteRequest {
        method,
        url,
        body,
        content_type,
        credential,
        headers,
    };
    write_checked(&write, max_bytes, options, false, cancel)
}

/// [`write_controlled`], but a 4xx answer comes back as a [`Refusal`] status
/// envelope holding the start of its body, as [`fetch_from_with_refusals`]
/// does for a fetch. A retained POST that is refused keeps only its status,
/// because its body is never read.
///
/// # Errors
/// The same failures as [`write_controlled`], except that a 4xx is not one
/// of them.
#[allow(
    clippy::too_many_arguments,
    reason = "explicit authorized HTTP transport boundary"
)]
pub fn write_with_refusals(
    method: WriteMethod,
    url: &str,
    body: &[u8],
    content_type: &str,
    credential: Option<(&str, &str)>,
    headers: &[(&str, &str)],
    max_bytes: u32,
    options: RequestOptions,
    cancel: &AtomicBool,
) -> Result<Vec<u8>, TaskError> {
    let write = WriteRequest {
        method,
        url,
        body,
        content_type,
        credential,
        headers,
    };
    write_checked(&write, max_bytes, options, true, cancel)
}

/// One body request, as the public write forms receive it.
struct WriteRequest<'a> {
    method: WriteMethod,
    url: &'a str,
    body: &'a [u8],
    content_type: &'a str,
    credential: Option<(&'a str, &'a str)>,
    headers: &'a [(&'a str, &'a str)],
}

fn write_checked(
    write: &WriteRequest<'_>,
    max_bytes: u32,
    options: RequestOptions,
    refusals: bool,
    cancel: &AtomicBool,
) -> Result<Vec<u8>, TaskError> {
    let WriteRequest {
        method,
        url,
        body,
        content_type,
        credential,
        headers,
    } = *write;
    if options.exchange {
        return write_framed(write, max_bytes, options, cancel);
    }
    if method != WriteMethod::Post && options.wait_until_cancelled {
        return Err(TaskError::Denied);
    }
    // Header grammar is checked by the same maintained types used for URI
    // syntax. This is the last gate before the socket, and both names and
    // values may ultimately originate outside the runtime.
    let valid_header = |name: &str, value: &str| {
        name.parse::<http::HeaderName>().is_ok() && value.parse::<http::HeaderValue>().is_ok()
    };
    if let Some((name, value)) = credential {
        if !valid_header(name, value) {
            return Err(TaskError::Denied);
        }
    }
    if headers
        .iter()
        .any(|(name, value)| !valid_header(name, value))
    {
        return Err(TaskError::Denied);
    }
    if content_type.parse::<http::HeaderValue>().is_err() {
        return Err(TaskError::Denied);
    }
    let address = if options.signs_in {
        parse_server(url)?
    } else {
        parse_for(url, credential)?
    };
    if options.wait_until_cancelled {
        // A stream is held open over TLS alone.
        if address.plain {
            return Err(TaskError::NotFound);
        }
        return post_until_cancelled(
            &address,
            body,
            content_type,
            credential,
            headers,
            options,
            refusals,
            cancel,
        );
    }
    let response = request(
        &address,
        &Method::Body {
            method,
            body,
            content_type,
            credential,
            headers,
        },
        max_bytes,
        Reach::Anywhere,
        cancel,
    )?;
    if refusals {
        if let Some(refusal) = Refusal::from_response(&response, &refusal::secrets_of(credential))?
        {
            return Ok(refusal.envelope());
        }
    }
    if options.report_rate_limit {
        if let RateLimit::Limited(delay) = rate_limit(&response)? {
            return Ok(rate_limit_envelope(delay));
        }
    }
    if options.signs_in {
        if let Some(said) = sign_in_refusal(&response, max_bytes) {
            return Ok(said);
        }
    }
    match take_response(response, max_bytes)? {
        Taken::Body(body) => {
            if body.len() > max_bytes as usize {
                Err(TaskError::TooLarge)
            } else {
                Ok(body)
            }
        }
        Taken::Redirect(_) => Err(TaskError::NotFound),
    }
}

/// The body of a 400 or 401 that explains itself the way RFC 6749 has it, with
/// an `error` in a JSON record. Anything else is the refusal it looks like.
fn sign_in_refusal(response: &[u8], max_bytes: u32) -> Option<Vec<u8>> {
    let mut headers = [httparse::EMPTY_HEADER; MAX_RESPONSE_HEADERS];
    let mut parsed = httparse::Response::new(&mut headers);
    let Ok(httparse::Status::Complete(end)) = parsed.parse(response) else {
        return None;
    };
    if end > MAX_HEADER_BYTES || !matches!(parsed.code, Some(400 | 401)) {
        return None;
    }
    let body = whole_body(parsed.headers, &response[end..], max_bytes).ok()?;
    kobo_json::parse(std::str::from_utf8(&body).ok()?)
        .ok()?
        .get("error")?
        .as_str()?;
    (body.len() <= max_bytes as usize).then(|| body.into_owned())
}

/// Sends the request framed in the body of `write`, and frames its answer.
///
/// Everything that can be refused is refused before the address is resolved.
/// A credential is one of those things: the answer returns everything the
/// server said, a server may repeat what it was sent, and the application must
/// never see that value.
fn write_framed(
    write: &WriteRequest<'_>,
    max_bytes: u32,
    options: RequestOptions,
    cancel: &AtomicBool,
) -> Result<Vec<u8>, TaskError> {
    let alone = RequestOptions {
        exchange: true,
        whole: options.whole,
        ..RequestOptions::default()
    };
    if write.method != WriteMethod::Post
        || options != alone
        || write.credential.is_some()
        || !write.headers.is_empty()
        || write.content_type != exchanged::REQUEST_TYPE
    {
        return Err(TaskError::Denied);
    }
    let exchange = std::str::from_utf8(write.body)
        .ok()
        .and_then(Exchange::parse)
        // Who signs in goes another way, which knows whether it may.
        .filter(|exchange| !exchange.signs_in())
        .ok_or(TaskError::Denied)?;
    exchange_framed(write.url, &exchange, max_bytes, options.whole, cancel)
}

/// Sends a framed request together with what does not fit in a frame: a body
/// that is not text, one that is still arriving, or what the owner has typed
/// for the site.
///
/// `whole` refuses an answer that is longer than `max_bytes` instead of
/// cutting it.
///
/// # Errors
///
/// As for every framed request, and [`TaskError::Denied`] for one that would
/// take a password to another site than the one it was typed for.
pub fn exchange_framed(
    url: &str,
    exchange: &Exchange<'_>,
    max_bytes: u32,
    whole: bool,
    cancel: &AtomicBool,
) -> Result<Vec<u8>, TaskError> {
    if !exchange.may_go_to(url) {
        return Err(TaskError::Denied);
    }
    let response = request(
        &parse(url)?,
        &Method::Framed(exchange),
        max_bytes,
        Reach::NotHome,
        cancel,
    )?;
    exchanged::frame(
        response,
        exchange.asking.verb,
        url,
        max_bytes,
        whole,
        exchange.way.as_ref(),
    )
}

/// The same for an answer that is used while it comes. `listener` hears of its
/// head, and then of its body piece by piece. `None` once it has heard all, or
/// the whole answer when it did not want that.
///
/// # Errors
///
/// As for [`exchange_framed`]. Some of the body may have been heard by then.
pub fn exchange_arriving(
    url: &str,
    exchange: Exchange<'_>,
    max_bytes: u32,
    cancel: &AtomicBool,
    listener: &mut Listener<'_>,
) -> Result<Option<Vec<u8>>, TaskError> {
    if !exchange.may_go_to(url) {
        return Err(TaskError::Denied);
    }
    let verb = exchange.asking.verb;
    let mut listener = |piece: Piece<'_>| listener(piece);
    let arriving = RefCell::new(Arriving::new(&mut listener, url, max_bytes));
    let hears = |answer: &[u8]| arriving.borrow_mut().hear(answer);
    let exchange = Exchange {
        hears: Some(&hears),
        ..exchange
    };
    let method = Method::Framed(&exchange);
    let response = request(&parse(url)?, &method, max_bytes, Reach::NotHome, cancel)?;
    // One that came all at once was over before anybody was told.
    hears(&response)?;
    if arriving.borrow().has_begun() {
        arriving.borrow().end()?;
        return Ok(None);
    }
    let way = exchange.way.as_ref();
    exchanged::frame(response, verb, url, max_bytes, true, way).map(Some)
}

#[allow(
    clippy::too_many_arguments,
    reason = "the retained POST keeps the same explicit transport boundary as every write"
)]
fn post_until_cancelled(
    address: &Address,
    body: &[u8],
    content_type: &str,
    credential: Option<(&str, &str)>,
    headers: &[(&str, &str)],
    options: RequestOptions,
    refusals: bool,
    cancel: &AtomicBool,
) -> Result<Vec<u8>, TaskError> {
    let method = Method::Body {
        method: WriteMethod::Post,
        body,
        content_type,
        credential,
        headers,
    };
    let cancelled = || cancel.load(Ordering::SeqCst);
    let mut held = connect(address, Reach::Anywhere, &cancelled)?;
    let mut tls = rustls::Stream::new(&mut held.connection, &mut held.socket);
    write_request_head(&mut tls, &retained_post_head(address, &method), &cancelled)
        .map_err(WriteFailure::task_error)?;
    let body_deadline = Instant::now() + RESPONSE_TIMEOUT;
    write_all_cancellable(&mut tls, body, body_deadline, &cancelled)
        .and_then(|()| flush_cancellable(&mut tls, body_deadline, &cancelled))
        .map_err(WriteFailure::task_error)?;

    let mut response = Vec::new();
    let mut buffer = [0_u8; 4096];
    let mut last_progress = Instant::now();
    let status = loop {
        if cancel.load(Ordering::SeqCst) {
            return Err(TaskError::TimedOut);
        }
        let mut parsed_headers = [httparse::EMPTY_HEADER; MAX_RESPONSE_HEADERS];
        let mut parsed = httparse::Response::new(&mut parsed_headers);
        match parsed.parse(&response) {
            Ok(httparse::Status::Complete(end)) if end <= MAX_HEADER_BYTES => {
                let status = parsed.code.ok_or(TaskError::Unreachable)?;
                let delay = (status == 429).then(|| {
                    header(parsed.headers, "retry-after")
                        .and_then(|value| value.parse::<u32>().ok())
                        .map(|seconds| seconds.min(MAX_RETRY_AFTER_SECONDS))
                });
                let complete =
                    matches!(status, 204 | 205) || content_length(parsed.headers)? == Some(0);
                break (status, delay, complete);
            }
            Ok(httparse::Status::Complete(_)) | Err(_) => return Err(TaskError::Unreachable),
            Ok(httparse::Status::Partial) => {}
        }
        match tls.read(&mut buffer) {
            Ok(0) => return Err(TaskError::Unreachable),
            Ok(read) => {
                response.extend_from_slice(&buffer[..read]);
                last_progress = Instant::now();
                if response.len() > MAX_HEADER_BYTES {
                    return Err(TaskError::Unreachable);
                }
            }
            Err(error)
                if matches!(
                    error.kind(),
                    std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut
                ) =>
            {
                if last_progress.elapsed() >= RESPONSE_TIMEOUT {
                    return Err(TaskError::TimedOut);
                }
            }
            Err(_) => return Err(TaskError::Unreachable),
        }
    };

    match status {
        (200..=299, _, true) => return Ok(Vec::new()),
        (200..=299, _, false) => {}
        (status @ 400..=499, delay, _) if refusals => {
            return Ok(retained_refusal(status, delay.flatten()));
        }
        (401 | 403, _, _) => return Err(TaskError::Unauthorized),
        (429, Some(delay), _) if options.report_rate_limit => {
            return Ok(rate_limit_envelope(delay));
        }
        // The same distinction the fetch path draws: a 4xx is the host
        // refusing this request, and a 5xx is a server that has broken, which
        // falls through to Unreachable below.
        (301..=303 | 307 | 308 | 400..=499, _, _) => return Err(TaskError::NotFound),
        _ => return Err(TaskError::Unreachable),
    }

    loop {
        if cancel.load(Ordering::SeqCst) {
            return Err(TaskError::TimedOut);
        }
        match tls.read(&mut buffer) {
            // The authenticated 2xx already says the seek was accepted.
            // Turning its normal end into a retryable transport failure could
            // make the application submit the non-idempotent seek twice.
            Ok(0) => return Ok(Vec::new()),
            Ok(_) => last_progress = Instant::now(),
            Err(error)
                if matches!(
                    error.kind(),
                    std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut
                ) =>
            {
                if last_progress.elapsed() >= RESPONSE_TIMEOUT {
                    return Err(TaskError::TimedOut);
                }
            }
            Err(error) if error.kind() == std::io::ErrorKind::UnexpectedEof => {
                return Ok(Vec::new());
            }
            Err(_) => return Err(TaskError::Unreachable),
        }
    }
}

/// A refused retained POST, whose body is never read: its status alone.
fn retained_refusal(status: u16, retry_after: Option<u32>) -> Vec<u8> {
    Refusal {
        status,
        retry_after,
        excerpt: String::new(),
    }
    .envelope()
}

/// Builds the request line and headers.
///
/// Separated from the socket so it can be tested. The bug this exists to stop
/// recurring was invisible from the outside: a missing range header on the
/// first piece of a document, which no test could see because it only showed
/// up as a server sending more than the ceiling allowed.
fn head(address: &Address, method: &Method<'_>, max_bytes: u32) -> String {
    request_head(address, method, max_bytes, false)
}

fn retained_post_head(address: &Address, method: &Method<'_>) -> String {
    request_head(address, method, 1, true)
}

/// How a request says what sent it, unless the app that asked says for
/// itself.
///
/// It names the software and where to reach the people who make it, and
/// nothing about the reader or its owner. Some sites ask this of everything
/// that is not a browser, and answer what does not say so far less often.
pub const USER_AGENT: &str = "Cobalt (https://github.com/BandarLabs/Cobalt)";

fn request_head(
    address: &Address,
    method: &Method<'_>,
    max_bytes: u32,
    retain_post: bool,
) -> String {
    let (verb, path, host) = (
        method.verb(),
        address.path.as_str(),
        address.authority.as_str(),
    );
    // A range is a range of the bytes the server sends, so a ranged request
    // that is answered compressed asks for a window into a deflate stream and
    // gets a fragment that cannot be expanded on its own. Every caller reading
    // a document in pieces is counting the bytes it asked for, too. So the
    // reader that pages through a book keeps asking for the bytes as written,
    // and everything else, which is every JSON API here, takes the fifth of
    // the bytes that Brotli or gzip costs instead. Brotli is named first
    // because it is the smaller of the two, and either is a server's to pick.
    let encoding = match method {
        Method::Get {
            offset: Some(_), ..
        }
        | Method::Get {
            streaming: true, ..
        } => "identity",
        // A part is one of the file as it lies there.
        Method::Framed(exchange) if exchange.asking.wants_a_part() => "identity",
        Method::Get {
            offset: None,
            streaming: false,
            ..
        }
        | Method::Body { .. }
        | Method::Framed(_) => "br, gzip",
    };
    // Ordinary POSTs hang up after their answer so they can never be replayed
    // on a stale pooled connection. A retained POST is itself the resource:
    // closing it cancels the server-side seek, so it stays open like a GET.
    let connection = match method {
        Method::Get { .. } => "keep-alive",
        Method::Body { .. } if retain_post => "keep-alive",
        Method::Framed(exchange) if exchange.repeats() => "keep-alive",
        Method::Body { .. } | Method::Framed(_) => "close",
    };
    let mut head = format!(
        "{verb} {path} HTTP/1.1\r\nHost: {host}\r\nConnection: {connection}\r\nAccept-Encoding: {encoding}\r\n"
    );
    // A browser says itself what it is, and saying it twice says nothing. An
    // application that sets the header in its own words is heard too.
    let named = match &method {
        Method::Framed(exchange) => exchange.asking.names_the_client(),
        Method::Get { headers, .. } | Method::Body { headers, .. } => headers
            .iter()
            .any(|(name, _)| name.eq_ignore_ascii_case("user-agent")),
    };
    if !named {
        write!(head, "User-Agent: {USER_AGENT}\r\n").expect("writing to a String cannot fail");
    }
    match method {
        Method::Get {
            offset,
            credential,
            headers,
            ..
        } => {
            // Closed at both ends, because an open-ended range invites the
            // server to send the rest of a book that does not fit. Sent for
            // the first piece as well as later ones: a request for the opening
            // 256 KB of a 738 KB novel without a range is answered with the
            // whole novel, and then rejected by the ceiling.
            if let Some(start) = offset {
                let last = u64::from(*start) + u64::from(max_bytes.saturating_sub(1));
                write!(head, "Range: bytes={start}-{last}\r\n")
                    .expect("writing to a String cannot fail");
            }
            if let Some((name, value)) = credential {
                write!(head, "{name}: {value}\r\n").expect("writing to a String cannot fail");
            }
            // Written after `Range`, and never able to replace it: `headers`
            // here has already been through the same reserved-name gate
            // `Post`'s headers pass through, so `Range` can never be one of
            // these pairs in the first place.
            for (name, value) in *headers {
                write!(head, "{name}: {value}\r\n").expect("writing to a String cannot fail");
            }
        }
        Method::Body {
            body,
            content_type,
            credential,
            headers,
            ..
        } => {
            if let Some((name, value)) = credential {
                write!(head, "{name}: {value}\r\n").expect("writing to a String cannot fail");
            }
            for (name, value) in *headers {
                write!(head, "{name}: {value}\r\n").expect("writing to a String cannot fail");
            }
            write!(
                head,
                "Content-Type: {content_type}\r\nContent-Length: {}\r\n",
                body.len()
            )
            .expect("writing to a String cannot fail");
        }
        Method::Framed(exchange) => {
            for (name, value) in &exchange.asking.headers {
                write!(head, "{name}: {value}\r\n").expect("writing to a String cannot fail");
            }
            if let Some(sign_in) = exchange.sign_in {
                write!(head, "Authorization: {}\r\n", sign_in.value)
                    .expect("writing to a String cannot fail");
            }
            if let Some(length) = exchange.length() {
                write!(head, "Content-Length: {length}\r\n")
                    .expect("writing to a String cannot fail");
            }
        }
    }
    head.push_str("\r\n");
    head
}

/// Performs one request and returns the whole response, headers included.
/// The TLS configuration, built once for the life of the process.
///
/// Not for the reason it looks like. Building one costs about five
/// microseconds, so copying the webpki root store per request was never the
/// problem, and it is worth saying so rather than leaving a plausible wrong
/// answer lying next to a right one.
///
/// The cost was that rustls keeps its TLS session store *inside* the config.
/// A config discarded after one request discards the resumption tickets with
/// it, so every request paid a full handshake -- an extra round trip and the
/// asymmetric signature verification -- even when it was the sixth cover from
/// the host we had been talking to a second earlier. That verification is the
/// expensive half on a 1 GHz ARM core.
///
/// Measured over four runs of five sequential requests to gutenberg.org:
/// 7.7s with a config per request against 6.1s with one shared, consistently
/// around a fifth faster, on a machine far quicker than the reader.
static TLS_CONFIG: OnceLock<Arc<rustls::ClientConfig>> = OnceLock::new();

/// Roots the owner has installed beside the ones every browser carries.
///
/// Empty on almost every reader. It exists for the one case public roots
/// cannot serve: a daemon on the owner's own machine, on the owner's own
/// network, holding a certificate no public authority would sign for a
/// private address. The owner installs that certificate once, over the same
/// attended channel that installs a credential, and the runtime then verifies
/// the daemon exactly as it verifies any public host -- rather than being
/// handed a switch that turns verification off.
///
/// Held apart from [`TLS_CONFIG`] because installation happens once at
/// runtime start, before any request; after the shared configuration is
/// built, further installs are refused rather than silently ignored.
static OWNER_ROOTS: Mutex<Vec<rustls::pki_types::CertificateDer<'static>>> = Mutex::new(Vec::new());

/// Installs one DER certificate as a trust root for this process.
///
/// # Errors
///
/// Refuses a certificate the verifier cannot use as an anchor, and refuses
/// every certificate once the TLS configuration has been built, because a
/// root added after that point would appear installed while never being
/// consulted.
pub fn trust_owner_root(certificate: Vec<u8>) -> Result<(), TaskError> {
    if TLS_CONFIG.get().is_some() {
        return Err(TaskError::Denied);
    }
    let der = rustls::pki_types::CertificateDer::from(certificate);
    // Proven usable as an anchor now, so a corrupt file fails at install
    // time with a message, rather than at request time as `Unreachable`.
    let mut probe = rustls::RootCertStore::empty();
    probe.add(der.clone()).map_err(|_| TaskError::Denied)?;
    let mut roots = OWNER_ROOTS
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    roots.push(der);
    Ok(())
}

/// Installs every certificate found in a directory of `.pem` or `.der` files.
///
/// Returns how many roots were installed. A missing or empty directory is
/// zero rather than an error: almost no reader has one, and the runtime
/// calls this unconditionally at start.
#[must_use]
pub fn trust_owner_roots_from_dir(directory: &std::path::Path) -> usize {
    let Ok(entries) = std::fs::read_dir(directory) else {
        return 0;
    };
    let mut installed = 0;
    for entry in entries.flatten() {
        let path = entry.path();
        let Ok(bytes) = std::fs::read(&path) else {
            continue;
        };
        let ders = match path.extension().and_then(|extension| extension.to_str()) {
            Some("pem") => pem::certificates(&String::from_utf8_lossy(&bytes)),
            Some("der") => vec![bytes],
            _ => continue,
        };
        for der in ders {
            if trust_owner_root(der).is_ok() {
                installed += 1;
            }
        }
    }
    installed
}

fn tls_config() -> Result<Arc<rustls::ClientConfig>, TaskError> {
    if let Some(config) = TLS_CONFIG.get() {
        return Ok(Arc::clone(config));
    }
    let mut roots = rustls::RootCertStore {
        roots: webpki_roots::TLS_SERVER_ROOTS.to_vec(),
    };
    #[cfg(test)]
    roots
        .add(rustls::pki_types::CertificateDer::from(
            include_bytes!("../tests/fixtures/localhost-ca.der").to_vec(),
        ))
        .map_err(|_| TaskError::Unreachable)?;
    {
        let owner = OWNER_ROOTS
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        for der in owner.iter() {
            // Already proven addable at install time; a failure here would
            // mean the certificate changed while held, which it cannot.
            let _ = roots.add(der.clone());
        }
    }
    let config = rustls::ClientConfig::builder_with_provider(Arc::new(
        rustls::crypto::ring::default_provider(),
    ))
    .with_safe_default_protocol_versions()
    .map_err(|_| TaskError::Unreachable)?
    .with_root_certificates(roots)
    .with_no_client_auth();
    // Whichever call built it first wins; the loser drops its own copy. Both
    // are the same configuration, so it does not matter which.
    Ok(Arc::clone(TLS_CONFIG.get_or_init(|| Arc::new(config))))
}

/// One open connection to one origin, TLS session and socket together.
///
/// The two cannot be separated: a rustls session is the encryption state of
/// exactly one socket, and either one alone is useless.
struct Held {
    /// What the address it leads to was checked for.
    reach: Reach,
    connection: rustls::ClientConnection,
    socket: TcpStream,
    /// How it was opened, for the request that this was done for.
    opened: way::Connected,
}

/// Connections that finished a request cleanly and could carry another.
///
/// # Why this exists
///
/// Every request used to open a socket, complete a TLS handshake, ask one
/// question and hang up. Hacker News is read one item at a time because that
/// is the only shape its API has, so a screen of comments was two dozen
/// handshakes; a shelf of book covers and a round of feeds are the same. On
/// this reader a handshake is the expensive part by a wide margin: the radio
/// has to be awake for a round trip it did not need, and the signature
/// arithmetic runs on a processor from 2013.
///
/// # Why there are this many
///
/// As many as one application may have at work at once, and no more. A web
/// page asks some eight hosts for its files, in turn and several at a time,
/// and a connection that had to make room for another host's is opened again
/// a moment later: three times to the server and back, and a handshake.
static IDLE: Mutex<Vec<Kept>> = Mutex::new(Vec::new());

/// How many connections are kept, to however many hosts. The runtime runs up
/// to twelve of an application's requests at once.
const IDLE_CONNECTIONS: usize = 12;

/// One held connection, and what it would have to match to be used.
struct Kept {
    host: String,
    port: u16,
    held: Held,
    since: Moment,
}

impl Kept {
    fn is_fresh(&self) -> bool {
        self.since.age() <= IDLE_LIMIT
    }
}

/// How long a connection nobody used is still worth trying.
///
/// Long enough to read a screen or two of a page and follow one of its links.
/// Servers close idle connections on their own schedule, many after a minute
/// or so. One that did is seen before anything is sent: see [`is_open`].
const IDLE_LIMIT: Duration = Duration::from_secs(60);

/// How long a kept connection may stay silent before the request is sent
/// again on a new one.
///
/// Wi-Fi that went away and came back leaves connections behind that answer
/// nothing and say nothing about it, and waiting for one took minutes. Only a
/// request that may be sent twice ever gets a kept connection.
const KEPT_PATIENCE: Duration = Duration::from_secs(10);

/// One used this lately has not had time to be lost. Its server may answer
/// slowly on purpose, as those do that are asked over and over for news.
const JUST_USED: Duration = Duration::from_secs(5);

/// Whether the far end has kept its side of an idle connection open.
///
/// It has nothing to say on one, so anything there is to read is the end, or
/// the notice of it.
fn is_open(held: &Held) -> bool {
    let mut byte = [0_u8; 1];
    if held.socket.set_nonblocking(true).is_err() {
        return false;
    }
    let silent = held
        .socket
        .peek(&mut byte)
        .is_err_and(|error| error.kind() == std::io::ErrorKind::WouldBlock);
    held.socket.set_nonblocking(false).is_ok() && silent
}

/// Takes the connection to this origin used most lately, if one is still
/// fresh and open and its address was checked for no less than `reach` asks,
/// with how long it may stay silent. Those that are not fresh or not open are
/// hung up.
fn take_idle(address: &Address, reach: Reach) -> Option<(Held, Duration)> {
    let mut idle = IDLE.lock().ok()?;
    idle.retain(Kept::is_fresh);
    loop {
        let at = idle.iter().rposition(|kept| {
            kept.host == address.host && kept.port == address.port && kept.held.reach.covers(reach)
        })?;
        let kept = idle.remove(at);
        if is_open(&kept.held) {
            let patience = if kept.since.age() < JUST_USED {
                RESPONSE_TIMEOUT
            } else {
                KEPT_PATIENCE
            };
            return Some((kept.held, patience));
        }
    }
}

/// Keeps a connection for the next request, displacing the one that has
/// waited longest when there is no room.
fn keep_idle(address: &Address, held: Held) {
    if let Ok(mut idle) = IDLE.lock() {
        idle.retain(Kept::is_fresh);
        if idle.len() >= IDLE_CONNECTIONS {
            idle.remove(0);
        }
        idle.push(Kept {
            host: address.host.clone(),
            port: address.port,
            held,
            since: Moment::now(),
        });
    }
}

/// Why an exchange did not produce a response.
enum Failed {
    /// The far end had already closed a connection this borrowed from the
    /// pool. Nothing was said, so it can be said again on a new socket.
    Stale,
    /// Something that would have happened on a new connection too.
    Real(TaskError),
}

#[derive(Clone, Copy)]
enum WriteFailure {
    Cancelled,
    TimedOut,
    Io,
}

impl WriteFailure {
    fn task_error(self) -> TaskError {
        match self {
            Self::Cancelled | Self::TimedOut => TaskError::TimedOut,
            Self::Io => TaskError::Unreachable,
        }
    }
}

fn write_all_cancellable(
    writer: &mut impl Write,
    mut bytes: &[u8],
    deadline: Instant,
    cancelled: &dyn Fn() -> bool,
) -> Result<(), WriteFailure> {
    while !bytes.is_empty() {
        if cancelled() {
            return Err(WriteFailure::Cancelled);
        }
        if Instant::now() >= deadline {
            return Err(WriteFailure::TimedOut);
        }
        match writer.write(bytes) {
            Ok(0) => return Err(WriteFailure::Io),
            Ok(written) => bytes = &bytes[written..],
            Err(error) if error.kind() == std::io::ErrorKind::Interrupted => {}
            Err(error)
                if matches!(
                    error.kind(),
                    std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut
                ) =>
            {
                std::thread::sleep(Duration::from_millis(2));
            }
            Err(_) => return Err(WriteFailure::Io),
        }
    }
    Ok(())
}

fn flush_cancellable(
    writer: &mut impl Write,
    deadline: Instant,
    cancelled: &dyn Fn() -> bool,
) -> Result<(), WriteFailure> {
    loop {
        if cancelled() {
            return Err(WriteFailure::Cancelled);
        }
        if Instant::now() >= deadline {
            return Err(WriteFailure::TimedOut);
        }
        match writer.flush() {
            Ok(()) => return Ok(()),
            Err(error) if error.kind() == std::io::ErrorKind::Interrupted => {}
            Err(error)
                if matches!(
                    error.kind(),
                    std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut
                ) =>
            {
                std::thread::sleep(Duration::from_millis(2));
            }
            Err(_) => return Err(WriteFailure::Io),
        }
    }
}

fn write_request_head(
    writer: &mut impl Write,
    request: &str,
    cancelled: &dyn Fn() -> bool,
) -> Result<(), WriteFailure> {
    let deadline = Instant::now() + REQUEST_HEAD_TIMEOUT;
    write_all_cancellable(writer, request.as_bytes(), deadline, cancelled)?;
    flush_cancellable(writer, deadline, cancelled)
}

fn request(
    address: &Address,
    method: &Method<'_>,
    max_bytes: u32,
    reach: Reach,
    cancel: &AtomicBool,
) -> Result<Vec<u8>, TaskError> {
    if address.plain {
        return request_plain(address, method, max_bytes, cancel);
    }
    // Only a request that changes nothing is replayed. Any other that failed
    // after leaving this machine may have been acted on by the far end, and
    // asking a model to answer twice or a daemon to run a command twice is a
    // worse failure than the one being recovered from.
    // Public requests must never borrow a socket opened without the check.
    let reusable = reach != Reach::Public && method.repeats();
    let cancelled = || cancel.load(Ordering::SeqCst);
    let mut opened = None;
    if reach != Reach::Public && method.shares() {
        match request_shared(address, method, max_bytes, reach, &cancelled) {
            Ok(response) => return Ok(response),
            Err(NotShared::Failed(error)) => return Err(error),
            Err(NotShared::Alone(held)) => opened = held,
        }
    }
    if reusable && opened.is_none() {
        if let Some((mut held, patience)) = take_idle(address, reach) {
            method.goes_over(None);
            match exchange(&mut held, address, method, max_bytes, patience, cancel) {
                Ok((response, again)) => {
                    if again {
                        keep_idle(address, held);
                    }
                    return Ok(response);
                }
                Err(Failed::Stale) => {}
                Err(Failed::Real(error)) => return Err(error),
            }
        }
    }
    let mut held = match opened {
        Some(held) => *held,
        None => connect(address, reach, &cancelled)?,
    };
    method.goes_over(Some(held.opened));
    match exchange(
        &mut held,
        address,
        method,
        max_bytes,
        RESPONSE_TIMEOUT,
        cancel,
    ) {
        Ok((response, again)) => {
            if reusable && again {
                keep_idle(address, held);
            }
            Ok(response)
        }
        // A fresh connection that ended before it said anything is a host
        // that will not talk, not a connection to try again.
        Err(Failed::Stale) => Err(TaskError::Unreachable),
        Err(Failed::Real(error)) => Err(error),
    }
}

/// Sends one request to a server at home that has no certificate, over a
/// connection of its own.
///
/// Nothing is kept or shared: opening a socket inside the house costs a
/// fraction of the handshake those exist to avoid.
fn request_plain(
    address: &Address,
    method: &Method<'_>,
    max_bytes: u32,
    cancel: &AtomicBool,
) -> Result<Vec<u8>, TaskError> {
    let cancelled = || cancel.load(Ordering::SeqCst);
    // A frame is how a web page asks, and a page never gets here.
    if method.framed().is_some() {
        return Err(TaskError::Denied);
    }
    let (mut socket, opened) = connect_socket(address, Reach::Home, 0, &cancelled)?;
    socket
        .set_read_timeout(Some(IO_POLL))
        .and_then(|()| socket.set_write_timeout(Some(IO_POLL)))
        .map_err(|_| TaskError::Unreachable)?;
    let _ = socket.set_nodelay(true);
    method.goes_over(Some(opened));
    send_request(&mut socket, address, method, max_bytes, &cancelled)
        .and_then(|()| {
            receive(
                &mut socket,
                Vec::new(),
                method,
                max_bytes,
                RESPONSE_TIMEOUT,
                &cancelled,
            )
        })
        .map(|(response, _)| response)
        .map_err(|error| match error {
            Failed::Stale => TaskError::Unreachable,
            Failed::Real(error) => error,
        })
}

/// How often a request is given to a shared connection. The first may be one
/// that its server was about to close.
const SHARED_ATTEMPTS: usize = 2;

/// Why a request was not answered over a shared connection.
enum NotShared {
    Failed(TaskError),
    /// It has to go over a connection of its own, which may be open already.
    Alone(Option<Box<Held>>),
}

/// Sends a request over the connection that everything to its host shares.
fn request_shared(
    address: &Address,
    method: &Method<'_>,
    max_bytes: u32,
    reach: Reach,
    cancelled: &dyn Fn() -> bool,
) -> Result<Vec<u8>, NotShared> {
    for _ in 0..SHARED_ATTEMPTS {
        let (line, opened) =
            match shared::way(address, reach, cancelled).map_err(NotShared::Failed)? {
                shared::Way::Shared(line, opened) => (line, opened),
                shared::Way::Alone(held) => return Err(NotShared::Alone(held)),
            };
        method.goes_over(opened);
        match line.ask(address, method, max_bytes, cancelled) {
            Ok(response) => return Ok(response),
            Err(Lost::Real(error)) => return Err(NotShared::Failed(error)),
            Err(Lost::Elsewhere) => break,
            Err(Lost::Again) => {}
        }
    }
    Err(NotShared::Alone(None))
}

/// Opens a connection to `address` that is ready for a request.
fn connect(
    address: &Address,
    reach: Reach,
    cancelled: &dyn Fn() -> bool,
) -> Result<Held, TaskError> {
    connect_ready(&tls_config()?, address, reach, cancelled)?.ok_or(TaskError::Unreachable)
}

/// A second connection that is being opened because the first one takes long.
struct Spare {
    ready: Receiver<Result<Option<Held>, TaskError>>,
    /// Nobody wants it any more.
    stop: Arc<AtomicBool>,
}

impl Spare {
    fn open(
        config: &Arc<rustls::ClientConfig>,
        address: &Address,
        reach: Reach,
    ) -> std::io::Result<Self> {
        let (tell, ready) = sync_channel(1);
        let stop = Arc::new(AtomicBool::new(false));
        let is_stopped = Arc::clone(&stop);
        let (config, address) = (Arc::clone(config), address.clone());
        thread::Builder::new()
            .name("kobo-spare".to_owned())
            .spawn(move || {
                let cancelled = || is_stopped.load(Ordering::SeqCst);
                // From the next address on, which often is one of the other
                // kind. The first may lead nowhere from here.
                let _ = tell.send(shake_hands(config, &address, reach, 1, &cancelled));
            })?;
        Ok(Self { ready, stop })
    }
}

impl Drop for Spare {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
    }
}

/// Opens a connection and finishes its handshake, with the help of a second
/// one if that takes long. `None` where the server can be reached and does not
/// speak this protocol, or not with what was offered.
fn connect_ready(
    config: &Arc<rustls::ClientConfig>,
    address: &Address,
    reach: Reach,
    cancelled: &dyn Fn() -> bool,
) -> Result<Option<Held>, TaskError> {
    let began = Instant::now();
    let spare: OnceCell<Option<Spare>> = OnceCell::new();
    let won: RefCell<Option<Held>> = RefCell::new(None);
    // Whoever opens the first asks this several times a second. So there is no
    // other thread as long as all goes well.
    let is_over = || {
        if cancelled() || won.borrow().is_some() {
            return true;
        }
        if began.elapsed() < SPARE_AFTER {
            return false;
        }
        let spare = spare.get_or_init(|| Spare::open(config, address, reach).ok());
        match spare.as_ref().map(|spare| spare.ready.try_recv()) {
            Some(Ok(Ok(Some(held)))) => {
                *won.borrow_mut() = Some(held);
                true
            }
            _ => false,
        }
    };
    let first = shake_hands(Arc::clone(config), address, reach, 0, &is_over);
    // What has come of it in the meantime is as good as the first, unless
    // that got there after all.
    if matches!(first, Ok(Some(_)) | Err(TaskError::Denied)) {
        return first;
    }
    if let Some(held) = won.take() {
        return Ok(Some(held));
    }
    while let Some(spare) = spare.get().and_then(Option::as_ref) {
        if cancelled() {
            return Err(TaskError::TimedOut);
        }
        match spare.ready.recv_timeout(IO_POLL) {
            Ok(Ok(Some(held))) => return Ok(Some(held)),
            Ok(_) | Err(RecvTimeoutError::Disconnected) => break,
            Err(RecvTimeoutError::Timeout) => {}
        }
    }
    // There are networks that cut connections to a host in the middle of the
    // handshake, and only those to one kind of its addresses, or only some.
    // So the next address is tried before anything is thought of the server.
    if matches!(first, Ok(None)) && spare.get().is_none() {
        let next = shake_hands(Arc::clone(config), address, reach, 1, cancelled);
        if matches!(next, Ok(Some(_))) || cancelled() {
            return next;
        }
    }
    first
}

/// One connection, from the lookup of its host to the end of its handshake.
fn shake_hands(
    config: Arc<rustls::ClientConfig>,
    address: &Address,
    reach: Reach,
    turn: usize,
    cancelled: &dyn Fn() -> bool,
) -> Result<Option<Held>, TaskError> {
    let mut held = connect_with(config, address, reach, turn, cancelled)?;
    let deadline = Instant::now() + HANDSHAKE_TIMEOUT;
    while held.connection.is_handshaking() {
        if cancelled() || Instant::now() >= deadline {
            return Err(TaskError::TimedOut);
        }
        match held.connection.complete_io(&mut held.socket) {
            Ok(_) => {}
            Err(error) if is_a_pause(&error) => {}
            // Nothing that is offered makes a certificate better.
            Err(error) if is_about_the_certificate(&error) => return Err(TaskError::Unreachable),
            Err(_) => return Ok(None),
        }
    }
    held.opened.to = Instant::now();
    Ok(Some(held))
}

fn is_a_pause(error: &std::io::Error) -> bool {
    use std::io::ErrorKind::{Interrupted, TimedOut, WouldBlock};
    matches!(error.kind(), WouldBlock | TimedOut | Interrupted)
}

fn is_about_the_certificate(error: &std::io::Error) -> bool {
    error
        .get_ref()
        .and_then(|inner| inner.downcast_ref::<rustls::Error>())
        .is_some_and(|error| matches!(error, rustls::Error::InvalidCertificate(_)))
}

/// Opens a socket to `address`, beginning with the so-manieth of those that
/// its host has.
///
/// Name resolution runs in a fixed-size service because the standard resolver
/// has no cancellation API. The application task polls its bounded reply and
/// performs socket attempts in short intervals, so either phase can stop
/// promptly without creating an unbounded number of resolver threads.
fn connect_with(
    config: Arc<rustls::ClientConfig>,
    address: &Address,
    reach: Reach,
    turn: usize,
    cancelled: &dyn Fn() -> bool,
) -> Result<Held, TaskError> {
    if cancelled() {
        return Err(TaskError::TimedOut);
    }
    let name = address
        .host
        .clone()
        .try_into()
        .map_err(|_| TaskError::NotFound)?;
    // The session cache lives on the shared configuration, so a second
    // connection to a host this reader has already met resumes rather than
    // doing the full handshake again. That is why the configuration is built
    // once and cloned rather than built per request.
    let connection =
        rustls::ClientConnection::new(config, name).map_err(|_| TaskError::Unreachable)?;
    // The two places a request fails before anything has been said. Both are
    // asked which kind of failure it was, because a name that will not resolve
    // and a socket that will not open are the same event on a reader whose
    // radio is off, and different events on one that is on a network.
    let (socket, opened) = connect_socket(address, reach, turn, cancelled)?;
    if cancelled() {
        return Err(TaskError::TimedOut);
    }
    socket
        .set_read_timeout(Some(IO_POLL))
        .and_then(|()| socket.set_write_timeout(Some(IO_POLL)))
        .map_err(|_| TaskError::Unreachable)?;
    // Nagle's algorithm holds a small write back waiting for company. A
    // request head is exactly that write, and there is no company coming.
    let _ = socket.set_nodelay(true);
    Ok(Held {
        reach,
        connection,
        socket,
        opened,
    })
}

/// The renderer's list of addresses that are not on the public internet:
/// this computer, the home network, the tailnet, and the reserved ranges.
fn public(address: IpAddr) -> bool {
    match address {
        IpAddr::V4(v4) => {
            let [a, b, c, _] = v4.octets();
            !(a == 0
                || a == 10
                || (a == 100 && (64..128).contains(&b))
                || a == 127
                || (a == 169 && b == 254)
                || (a == 172 && (16..32).contains(&b))
                || (a == 192 && b == 0 && (c == 0 || c == 2))
                || (a == 192 && b == 88 && c == 99)
                || (a == 192 && b == 168)
                || (a == 198 && (18..20).contains(&b))
                || (a == 198 && b == 51 && c == 100)
                || (a == 203 && b == 0 && c == 113)
                || a >= 224)
        }
        IpAddr::V6(v6) => {
            if let Some(v4) = v6.to_ipv4_mapped() {
                return public(IpAddr::V4(v4));
            }
            // Global unicast only. Reject documentation, transition and
            // special-purpose prefixes even within that range.
            let [a, b, ..] = v6.segments();
            (0x2000..0x4000).contains(&a)
                && !(a == 0x2001 && (b < 0x200 || b == 0xdb8))
                && a != 0x2002
                && !(a == 0x3fff && b < 0x1000)
        }
    }
}

/// Which addresses a name may lead to.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Reach {
    Anywhere,
    /// Only the public internet, whatever was asked for.
    Public,
    /// Not the reader itself, the home network or the tailnet, unless that is
    /// what was asked for by name. A web page chooses what is asked for here,
    /// and anybody can point a name of their own at an address in the house.
    NotHome,
    /// Only the home network or the tailnet, for a server there that is spoken
    /// to without TLS. Nothing may leave the house in the clear.
    Home,
}

impl Reach {
    /// Whether a connection whose address was checked for this will do for a
    /// request that asks for `other`. A public one is never kept, and nothing
    /// public is ever sent on one that was.
    fn covers(self, other: Self) -> bool {
        other != Self::Public && (other == Self::Anywhere || other == self)
    }

    /// Whether a host with these addresses may be reached.
    fn check(self, host: &str, found: &[SocketAddr]) -> Result<(), TaskError> {
        match self {
            Self::Public => public_destinations(found),
            // One home address among public ones is refused with them. Which of
            // them would be dialled is up to whoever answers for the name.
            Self::NotHome if !names_home(host) && found.iter().any(|found| at_home(found.ip())) => {
                Err(TaskError::Denied)
            }
            Self::Home if found.is_empty() || found.iter().any(|found| !at_home(found.ip())) => {
                Err(TaskError::Denied)
            }
            Self::NotHome | Self::Anywhere | Self::Home => Ok(()),
        }
    }
}

fn public_destinations(addresses: &[SocketAddr]) -> Result<(), TaskError> {
    if addresses.is_empty() || addresses.iter().any(|address| !public(address.ip())) {
        return Err(TaskError::Denied);
    }
    Ok(())
}

/// Gives the socket with when each step up to it was taken.
fn connect_socket(
    address: &Address,
    reach: Reach,
    turn: usize,
    cancelled: &dyn Fn() -> bool,
) -> Result<(TcpStream, way::Connected), TaskError> {
    let began = Cell::new(Instant::now());
    let deadline = began.get() + CONNECT_TIMEOUT;
    let bare = address.host.trim_start_matches('[').trim_end_matches(']');
    let is_name = bare.parse::<IpAddr>().is_err();
    let opened = |named: Option<Instant>, from: Instant| {
        let now = Instant::now();
        // What is an address already is not looked up.
        let named = named.filter(|_| is_name);
        way::Connected {
            named: named.map(|named| (named, from)),
            from,
            safe: now,
            // Until the two sides have agreed on a cipher.
            to: now,
        }
    };
    #[cfg(debug_assertions)]
    if reach != Reach::Public {
        if let Some(destination) = fixture::destination(address) {
            // No name was looked up for it.
            let socket = connect_resolved(&[destination?], deadline, cancelled)?;
            return Ok((socket, opened(None, began.get())));
        }
    }
    let resolver = resolver_service()?;
    let dialled = Cell::new(began.get());
    let dial = |found: &[SocketAddr]| {
        let mut found = found.to_vec();
        let turn = turn % found.len().max(1);
        found.rotate_left(turn);
        dialled.set(Instant::now());
        let socket = connect_resolved(&found, deadline, cancelled);
        if socket.is_err() {
            // The name may be looked up anew after this, and only that brings
            // the address that is connected to.
            began.set(Instant::now());
        }
        socket
    };
    if reach == Reach::Public {
        let found = resolve_for_connection(resolver, address, reach, deadline, cancelled)?;
        let socket = dial(&found)?;
        return Ok((socket, opened(Some(began.get()), dialled.get())));
    }
    let look_up = || resolve_addresses(resolver, address, deadline, cancelled);
    let socket = connect_by_name(&names::NAMES, address, reach, &look_up, cancelled, &dial)?;
    let opened = opened(Some(began.get()), dialled.get());
    if let Ok(peer) = socket.peer_addr() {
        names::NAMES.prefer(&(address.host.clone(), address.port), peer);
    }
    Ok((socket, opened))
}

/// Puts addresses of both kinds in turn, beginning with the kind that the
/// system has put first.
///
/// All of one kind came before any of the other. On a network where one kind
/// leads nowhere, a host with four such addresses cost two seconds for each
/// connection, and one with eight was never reached.
fn in_turn(addresses: impl Iterator<Item = SocketAddr>) -> Vec<SocketAddr> {
    let mut addresses = addresses.peekable();
    let first_kind = addresses.peek().is_some_and(SocketAddr::is_ipv6);
    let (first, second): (Vec<_>, Vec<_>) =
        addresses.partition(|address| address.is_ipv6() == first_kind);
    (0..first.len().max(second.len()))
        .flat_map(|at| first.get(at).into_iter().chain(second.get(at)))
        .take(MAX_RESOLVED_ADDRESSES)
        .copied()
        .collect()
}

/// Connects to a host whose addresses may be known from a moment ago.
///
/// What is remembered was looked up for whoever came first, and says nothing
/// about whether this request may go there. So it is checked each time it is
/// taken out, and never only when it is put in.
fn connect_by_name<T>(
    names: &names::Names,
    address: &Address,
    reach: Reach,
    look_up: &dyn Fn() -> Result<Vec<SocketAddr>, TaskError>,
    cancelled: &dyn Fn() -> bool,
    dial: &dyn Fn(&[SocketAddr]) -> Result<T, TaskError>,
) -> Result<T, TaskError> {
    let key = (address.host.clone(), address.port);
    let (found, fresh) = names.find(&key, cancelled, look_up)?;
    reach.check(&address.host, &found)?;
    match dial(&found) {
        // What was right a minute ago may not be on this network.
        Err(error) if !cancelled() => {
            names.forget(&key);
            if fresh {
                return Err(error);
            }
            let (found, _) = names.find(&key, cancelled, look_up)?;
            reach.check(&address.host, &found)?;
            dial(&found)
        }
        connected => connected,
    }
}

// Dial precisely the checked socket addresses. Never resolve again
// between the policy check and the connection.
fn resolve_for_connection(
    service: &ResolverService,
    address: &Address,
    reach: Reach,
    deadline: Instant,
    cancelled: &dyn Fn() -> bool,
) -> Result<Vec<SocketAddr>, TaskError> {
    let addresses = resolve_addresses(service, address, deadline, cancelled)?;
    reach.check(&address.host, &addresses)?;
    Ok(addresses)
}

type Resolver = dyn Fn(&str, u16) -> Result<Vec<SocketAddr>, ()> + Send + Sync;

struct ResolveJob {
    host: String,
    port: u16,
    deadline: Instant,
    stop: Arc<AtomicBool>,
    reply: SyncSender<Result<Vec<SocketAddr>, ()>>,
}

/// Looks the names of hosts up: the addresses of one, the best first, or an
/// error where there are none.
pub type LookUp = fn(&str, u16) -> Result<Vec<SocketAddr>, ()>;
static LOOKED_UP_BY: OnceLock<LookUp> = OnceLock::new();

/// Has names looked up in another way than the standard library does, which
/// waits for the addresses of both kinds before it says any. It holds for all
/// that is asked for afterwards, and only the first time.
pub fn look_names_up_with(way: LookUp) {
    let _ = LOOKED_UP_BY.set(way);
}

struct ResolverService {
    sender: SyncSender<ResolveJob>,
    live_workers: Arc<AtomicUsize>,
}

impl ResolverService {
    fn system() -> Option<Self> {
        let resolver: Arc<Resolver> = match LOOKED_UP_BY.get() {
            Some(own) => Arc::new(own),
            None => Arc::new(|host, port| {
                let found = (host, port).to_socket_addrs();
                found.map_err(|_| ()).map(in_turn)
            }),
        };
        Self::with_resolver(&resolver, RESOLVER_WORKERS, RESOLVER_QUEUE)
    }

    fn with_resolver(resolver: &Arc<Resolver>, workers: usize, queue: usize) -> Option<Self> {
        if workers == 0 || queue == 0 {
            return None;
        }
        let (sender, receiver) = sync_channel::<ResolveJob>(queue);
        let receiver = Arc::new(Mutex::new(receiver));
        let live_workers = Arc::new(AtomicUsize::new(0));
        for index in 0..workers {
            let receiver = Arc::clone(&receiver);
            let resolver = Arc::clone(resolver);
            let live = Arc::clone(&live_workers);
            live_workers.fetch_add(1, Ordering::SeqCst);
            if thread::Builder::new()
                .name(format!("kobo-resolver-{index}"))
                .spawn(move || resolver_worker(&receiver, &resolver, &live))
                .is_err()
            {
                live_workers.fetch_sub(1, Ordering::SeqCst);
                return None;
            }
        }
        Some(Self {
            sender,
            live_workers,
        })
    }
}

struct ResolverWorkerGuard {
    live: Arc<AtomicUsize>,
}

impl ResolverWorkerGuard {
    fn new(live: &Arc<AtomicUsize>) -> Self {
        Self {
            live: Arc::clone(live),
        }
    }
}

impl Drop for ResolverWorkerGuard {
    fn drop(&mut self) {
        self.live.fetch_sub(1, Ordering::SeqCst);
    }
}

fn resolver_worker(
    receiver: &Mutex<Receiver<ResolveJob>>,
    resolver: &Arc<Resolver>,
    live: &Arc<AtomicUsize>,
) {
    let _worker = ResolverWorkerGuard::new(live);
    loop {
        let job = {
            let Ok(receiver) = receiver.lock() else {
                return;
            };
            let Ok(job) = receiver.recv() else {
                return;
            };
            job
        };
        if job.stop.load(Ordering::SeqCst) || Instant::now() >= job.deadline {
            let _ = job.reply.send(Err(()));
            continue;
        }
        let result = resolver(&job.host, job.port).map(|mut addresses| {
            addresses.truncate(MAX_RESOLVED_ADDRESSES);
            addresses
        });
        let result = if job.stop.load(Ordering::SeqCst) || Instant::now() >= job.deadline {
            Err(())
        } else {
            result
        };
        let _ = job.reply.send(result);
    }
}

static RESOLVER_SERVICE: OnceLock<Option<ResolverService>> = OnceLock::new();

fn resolver_service() -> Result<&'static ResolverService, TaskError> {
    RESOLVER_SERVICE
        .get_or_init(ResolverService::system)
        .as_ref()
        .ok_or(TaskError::Unreachable)
}

fn resolve_addresses(
    service: &ResolverService,
    address: &Address,
    deadline: Instant,
    cancelled: &dyn Fn() -> bool,
) -> Result<Vec<SocketAddr>, TaskError> {
    if service.live_workers.load(Ordering::SeqCst) == 0 {
        return Err(TaskError::Unreachable);
    }
    let stop = Arc::new(AtomicBool::new(false));
    let (reply, result) = sync_channel(1);
    let job = ResolveJob {
        host: address.host.clone(),
        port: address.port,
        deadline,
        stop: Arc::clone(&stop),
        reply,
    };
    // A full queue says nothing about the host. It used to be reported as one
    // that cannot be reached.
    let mut waiting = Some(job);
    while let Some(job) = waiting.take() {
        match service.sender.try_send(job) {
            Ok(()) => {}
            Err(TrySendError::Disconnected(_)) => return Err(TaskError::Unreachable),
            Err(TrySendError::Full(job)) => {
                if cancelled() {
                    return Err(TaskError::TimedOut);
                }
                if Instant::now() >= deadline {
                    return Err(could_not_connect());
                }
                thread::sleep(RESOLVER_ROOM_POLL);
                waiting = Some(job);
            }
        }
    }
    loop {
        if cancelled() {
            stop.store(true, Ordering::SeqCst);
            return Err(TaskError::TimedOut);
        }
        let remaining = deadline.saturating_duration_since(Instant::now());
        if remaining.is_zero() {
            stop.store(true, Ordering::SeqCst);
            return Err(could_not_connect());
        }
        match result.recv_timeout(remaining.min(IO_POLL)) {
            Ok(Ok(addresses)) if !addresses.is_empty() => return Ok(addresses),
            Ok(Ok(_) | Err(())) | Err(RecvTimeoutError::Disconnected) => {
                return Err(could_not_connect());
            }
            Err(RecvTimeoutError::Timeout) => {}
        }
    }
}

fn connect_resolved(
    addresses: &[SocketAddr],
    deadline: Instant,
    cancelled: &dyn Fn() -> bool,
) -> Result<TcpStream, TaskError> {
    let mut pass = 0;
    while Instant::now() < deadline {
        let mut timed_out = false;
        let attempt = connect_attempt(pass);
        pass += 1;
        for address in addresses {
            if cancelled() {
                return Err(TaskError::TimedOut);
            }
            let remaining = deadline.saturating_duration_since(Instant::now());
            if remaining.is_zero() {
                return Err(could_not_connect());
            }
            match TcpStream::connect_timeout(address, remaining.min(attempt)) {
                Ok(socket) => return Ok(socket),
                Err(error)
                    if matches!(
                        error.kind(),
                        std::io::ErrorKind::TimedOut | std::io::ErrorKind::WouldBlock
                    ) =>
                {
                    timed_out = true;
                }
                Err(_) => {}
            }
        }
        if !timed_out {
            return Err(could_not_connect());
        }
    }
    Err(could_not_connect())
}

/// Writes the request, with whatever body it has.
fn send_request<T: Write>(
    tls: &mut T,
    address: &Address,
    method: &Method<'_>,
    max_bytes: u32,
    cancelled: &dyn Fn() -> bool,
) -> Result<(), Failed> {
    // A write failure here is the ordinary way a pooled connection reports
    // that the far end closed it while it was idle, so it is not fatal on its
    // own; the caller decides, knowing whether this socket was reused.
    write_request_head(tls, &head(address, method, max_bytes), cancelled).map_err(|error| {
        match error {
            WriteFailure::Io => Failed::Stale,
            WriteFailure::Cancelled | WriteFailure::TimedOut => Failed::Real(TaskError::TimedOut),
        }
    })?;
    if let Some(body) = method.body() {
        let body_deadline = Instant::now() + RESPONSE_TIMEOUT;
        write_all_cancellable(tls, body, body_deadline, cancelled).map_err(
            |error| match error {
                WriteFailure::Io => Failed::Stale,
                WriteFailure::Cancelled | WriteFailure::TimedOut => {
                    Failed::Real(TaskError::TimedOut)
                }
            },
        )?;
        flush_cancellable(tls, body_deadline, cancelled).map_err(|error| match error {
            WriteFailure::Io => Failed::Stale,
            WriteFailure::Cancelled | WriteFailure::TimedOut => Failed::Real(TaskError::TimedOut),
        })?;
    }
    Ok(())
}

/// Sends a body as it arrives, piece by piece.
///
/// A server may answer before it has all of it, to say that it is too long or
/// that nobody is signed in, and then often reads no further. What it said is
/// left in `response`, and the rest is not sent: it would only be thrown away
/// at the other end, and over a slow radio that can take minutes. A connection
/// that breaks may also hold such an answer, so whoever reads finds out.
fn send_upload(
    held: &mut Held,
    upload: &Upload,
    response: &mut Vec<u8>,
    cancelled: &dyn Fn() -> bool,
) -> Result<(), Failed> {
    // A timed-out blocking send on Windows can have sent part of a TLS
    // record without reporting how much. Use nonblocking writes instead so
    // the TLS stream knows exactly which bytes are still pending.
    held.socket
        .set_nonblocking(true)
        .map_err(|_| Failed::Real(TaskError::Unreachable))?;
    let sent = send_pieces(held, upload, response, cancelled);
    held.socket
        .set_nonblocking(false)
        .map_err(|_| Failed::Real(TaskError::Unreachable))?;
    sent
}

fn send_pieces(
    held: &mut Held,
    upload: &Upload,
    response: &mut Vec<u8>,
    cancelled: &dyn Fn() -> bool,
) -> Result<(), Failed> {
    while let Some(piece) = upload.next(cancelled).map_err(Failed::Real)? {
        for part in piece.chunks(16 * 1024) {
            if hear_early(held, response) {
                return Ok(());
            }
            let mut tls = rustls::Stream::new(&mut held.connection, &mut held.socket);
            let deadline = Instant::now() + RESPONSE_TIMEOUT;
            let sent = write_all_cancellable(&mut tls, part, deadline, cancelled)
                .and_then(|()| flush_cancellable(&mut tls, deadline, cancelled));
            match sent {
                Ok(()) => {}
                Err(WriteFailure::Io) => return Ok(()),
                Err(error) => return Err(Failed::Real(error.task_error())),
            }
        }
    }
    Ok(())
}

/// Takes what a server has said while a body is being sent to it, without
/// waiting for any. Says whether that is the beginning of its answer, or its
/// end, and not only the announcement of one.
fn hear_early(held: &mut Held, response: &mut Vec<u8>) -> bool {
    let mut piece = [0; 4096];
    let mut is_over = false;
    while response.len() <= MAX_HEADER_BYTES {
        match held.connection.reader().read(&mut piece) {
            Ok(0) => is_over = true,
            Ok(read) => {
                response.extend_from_slice(&piece[..read]);
                continue;
            }
            Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => {}
            Err(_) => is_over = true,
        }
        if is_over {
            break;
        }
        match held.connection.read_tls(&mut held.socket) {
            Ok(0) => is_over = true,
            Ok(_) => is_over = held.connection.process_new_packets().is_err(),
            Err(error) if error.kind() == std::io::ErrorKind::Interrupted => {}
            Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => break,
            Err(_) => is_over = true,
        }
    }
    // `HTTP/1.1 1xx` only announces an answer, and may not be all here yet.
    let begins = |response: &[u8]| response.get(9).is_some_and(|digit| *digit != b'1');
    is_over || pass_announcements(response).is_err() || begins(response)
}

/// Sends one request on `held` and reads exactly one response back, as
/// [`receive`] does.
fn exchange(
    held: &mut Held,
    address: &Address,
    method: &Method<'_>,
    max_bytes: u32,
    patience: Duration,
    cancel: &AtomicBool,
) -> Result<(Vec<u8>, bool), Failed> {
    let cancelled = || cancel.load(Ordering::SeqCst);
    let mut tls = rustls::Stream::new(&mut held.connection, &mut held.socket);
    send_request(&mut tls, address, method, max_bytes, &cancelled)?;
    let mut response = Vec::new();
    if let Some(upload) = method.upload() {
        send_upload(held, upload, &mut response, &cancelled)?;
        tls = rustls::Stream::new(&mut held.connection, &mut held.socket);
    }
    receive(&mut tls, response, method, max_bytes, patience, &cancelled)
}

/// Reads exactly one response, behind whatever of it is in `response` already.
///
/// Returns the response bytes and whether the connection may carry another.
/// `patience` is how long the first of them may take. After that a connection
/// that is silent for less than [`RESPONSE_TIMEOUT`] is taken for a stale one.
#[allow(clippy::too_many_lines)]
fn receive<T: Read>(
    stream: &mut T,
    mut response: Vec<u8>,
    method: &Method<'_>,
    max_bytes: u32,
    patience: Duration,
    cancelled: &dyn Fn() -> bool,
) -> Result<(Vec<u8>, bool), Failed> {
    // The ceiling is applied to the whole response as it arrives, so a server
    // that never stops sending cannot fill memory before the body is examined.
    let ceiling = (max_bytes as usize).saturating_add(MAX_HEADER_BYTES);
    let framed = method.framed();
    let mut framing = Framing {
        bodyless: framed == Some(Verb::Head),
        ..Framing::default()
    };
    // As much as one piece of a TLS stream can hold.
    let mut buffer = [0_u8; 16 * 1024];
    let mut last_progress = Instant::now();
    // When the first byte came of what the server is saying now, and when that
    // of the first thing which was not its answer yet.
    let mut began = last_progress;
    let mut early = None;
    let came = |response: &[u8], began: Instant, early: Option<Instant>, last: Instant| {
        method.note(|steps| {
            (steps.early, steps.first, steps.last) = (early, Some(began), Some(last));
            steps.speaks = Some(if response.starts_with(b"HTTP/1.0") {
                "http/1.0"
            } else {
                "http/1.1"
            });
        });
    };
    let mut announced = 0;
    let mut is_looked_at = false;
    // Nothing at all is what a kept connection that had been closed answers.
    // Once a server has announced an answer, its silence is not that.
    let said_nothing = |announced: usize| {
        if announced == 0 {
            Failed::Stale
        } else {
            Failed::Real(TaskError::Unreachable)
        }
    };
    loop {
        if cancelled() {
            return Err(Failed::Real(TaskError::TimedOut));
        }
        if framed.is_some() && framing.head.is_none() {
            let passed = pass_announcements(&mut response).map_err(Failed::Real)?;
            if passed > 0 {
                early.get_or_insert(began);
                // What is left came with the last of them.
                began = last_progress;
            }
            announced += passed;
            // Each one counts as progress, so without a bound a server could
            // keep a task alive by announcing an answer for ever.
            if announced > MAX_HEADER_BYTES {
                return Err(Failed::Real(TaskError::Unreachable));
            }
        }
        // Asked before each read rather than after, so a response that is
        // already complete never waits on a socket that has nothing more to
        // send. Reading to the end of the socket is what made every request
        // need its own connection.
        match framing.end(&response) {
            Ok(Some(end)) => {
                // Bytes behind the answer would be read as the beginning of
                // the next one. A server may also send the body that a HEAD
                // must not have a moment later, so that one is never kept.
                let clean = response.len() == end && framed != Some(Verb::Head);
                response.truncate(end);
                let again = clean && stays_open(&response);
                came(&response, began, early, last_progress);
                return Ok((response, again));
            }
            Ok(None) => {}
            Err(error) => return Err(Failed::Real(error)),
        }
        if let (Some((start, _)), false) = (&framing.head, is_looked_at) {
            is_looked_at = true;
            if !method.wants(&response[..*start]) {
                return Err(Failed::Real(TaskError::TooLarge));
            }
        }
        framing.reserve(&mut response, ceiling)?;
        if is_looked_at {
            method.hears(&response).map_err(Failed::Real)?;
        }
        match stream.read(&mut buffer) {
            // The far end hung up. If it had already sent a whole response
            // the loop above would have returned, so this is either a
            // response framed by the close itself or nothing at all.
            Ok(0) => {
                return if response.is_empty() {
                    Err(said_nothing(announced))
                } else {
                    came(&response, began, early, last_progress);
                    Ok((response, false))
                }
            }
            Ok(read) => {
                last_progress = Instant::now();
                if response.is_empty() {
                    began = last_progress;
                }
                response.extend_from_slice(&buffer[..read]);
                if response.len() > ceiling {
                    return Err(Failed::Real(TaskError::TooLarge));
                }
            }
            Err(error)
                if matches!(
                    error.kind(),
                    std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut
                ) =>
            {
                let silent = last_progress.elapsed();
                if silent >= RESPONSE_TIMEOUT {
                    return Err(Failed::Real(TaskError::TimedOut));
                }
                // Nor is a connection lost on which an answer was announced.
                if response.is_empty() && announced == 0 && silent >= patience {
                    return Err(Failed::Stale);
                }
            }
            Err(_) if response.is_empty() => return Err(said_nothing(announced)),
            Err(_) => {
                came(&response, began, early, last_progress);
                return Ok((response, false));
            }
        }
    }
}

/// Finds out where a response ends while it arrives.
///
/// It keeps what it has found. Reading the head and every chunk again for each
/// packet took longer than the network for a script of several megabytes.
#[derive(Default)]
struct Framing {
    /// Not a property of the answer: only who asked knows that a HEAD is
    /// answered with the length of a body that never comes.
    bodyless: bool,
    head: Option<(usize, Body)>,
}

/// How the end of a body is known.
enum Body {
    Length(usize),
    /// Up to here its chunks have all been seen.
    Chunked(usize),
    /// By the server hanging up.
    UntilClosed,
}

impl Framing {
    /// Where this response ends, if enough of it has arrived to say.
    ///
    /// `Ok(None)` means the answer is not yet knowable and more bytes are
    /// needed. A response the server frames by closing the connection is never
    /// knowable, so it stays `Ok(None)` until the socket ends, which is the old
    /// behaviour kept for the servers that still do that.
    fn end(&mut self, response: &[u8]) -> Result<Option<usize>, TaskError> {
        if self.head.is_none() {
            self.head = body_framing(response, self.bodyless)?;
        }
        let Some((start, body)) = &mut self.head else {
            return Ok(None);
        };
        Ok(match body {
            Body::Length(length) => start
                .checked_add(*length)
                .filter(|end| *end <= response.len()),
            Body::Chunked(seen) => chunked_end(&response[*start..], seen)?.map(|end| *start + end),
            Body::UntilClosed => None,
        })
    }

    /// Make room for the whole response as soon as its length is known.
    fn reserve(&self, response: &mut Vec<u8>, ceiling: usize) -> Result<(), Failed> {
        let Some((start, Body::Length(length))) = self.head else {
            return Ok(());
        };
        let whole = start.saturating_add(length);
        if whole > ceiling {
            return Err(Failed::Real(TaskError::TooLarge));
        }
        // Room that grows by itself is doubled each time, and a script of
        // ten megabytes took sixteen, and more while it was moved.
        if response.capacity() < whole {
            response.reserve_exact(whole - response.len());
        }
        Ok(())
    }
}

/// Drops the 1xx answers in front of the real one, and says how long they
/// were. A server sends them to say that an answer is coming, or what the page
/// it is still working on will need.
///
/// # Errors
///
/// Refuses 101, which would mean that the server has started to speak another
/// protocol. Only [`sockets`] ever asks for that, and reads its own answers.
fn pass_announcements(response: &mut Vec<u8>) -> Result<usize, TaskError> {
    let mut skipped = 0;
    loop {
        let mut headers = [httparse::EMPTY_HEADER; MAX_RESPONSE_HEADERS];
        let mut parsed = httparse::Response::new(&mut headers);
        let end = match parsed.parse(&response[skipped..]) {
            Ok(httparse::Status::Complete(end)) => end,
            // Whatever is wrong with it is for the reader of answers to say.
            Ok(httparse::Status::Partial) | Err(_) => break,
        };
        match parsed.code {
            Some(101) => return Err(TaskError::Unreachable),
            Some(100..=199) => skipped += end,
            _ => break,
        }
    }
    response.drain(..skipped);
    Ok(skipped)
}

#[cfg(test)]
fn message_end(response: &[u8], bodyless: bool) -> Result<Option<usize>, TaskError> {
    let mut framing = Framing {
        bodyless,
        ..Framing::default()
    };
    framing.end(response)
}

/// Where the body of a response starts and how it is framed, once its head has
/// arrived.
fn body_framing(response: &[u8], bodyless: bool) -> Result<Option<(usize, Body)>, TaskError> {
    let mut headers = [httparse::EMPTY_HEADER; MAX_RESPONSE_HEADERS];
    let mut parsed = httparse::Response::new(&mut headers);
    let head_end = match parsed.parse(response) {
        Ok(httparse::Status::Complete(end)) if end <= MAX_HEADER_BYTES => end,
        Ok(httparse::Status::Partial) => return Ok(None),
        Ok(httparse::Status::Complete(_)) | Err(_) => return Err(TaskError::Unreachable),
    };
    let status = parsed.code.ok_or(TaskError::Unreachable)?;
    // Two statuses are defined to carry no body at all, whatever their headers
    // say. Waiting for one is waiting for something nobody is sending.
    let body = if bodyless || matches!(status, 204 | 304) {
        Body::Length(0)
    } else if transfer_is_chunked(parsed.headers)? {
        Body::Chunked(0)
    } else {
        content_length(parsed.headers)?.map_or(Body::UntilClosed, Body::Length)
    };
    Ok(Some((head_end, body)))
}

/// Where a chunked body ends, if its last chunk has arrived. `at` is how far
/// its chunks had all been seen, and is moved on.
///
/// This walks the same framing [`decode_chunked`] walks, without copying any
/// of it. Anything incomplete is `None` rather than an error: a body arrives a
/// packet at a time, and every one of those packets ends mid-chunk.
fn chunked_end(body: &[u8], at: &mut usize) -> Result<Option<usize>, TaskError> {
    loop {
        let Some(rest) = body.get(*at..) else {
            return Ok(None);
        };
        let (line_end, size) = match httparse::parse_chunk_size(rest) {
            Ok(httparse::Status::Complete(parsed)) => parsed,
            Ok(httparse::Status::Partial) => return Ok(None),
            Err(_) => return Err(TaskError::Unreachable),
        };
        let size = usize::try_from(size).map_err(|_| TaskError::Unreachable)?;
        if size == 0 {
            let mut trailers = [httparse::EMPTY_HEADER; MAX_RESPONSE_HEADERS];
            return match httparse::parse_headers(&rest[line_end..], &mut trailers) {
                Ok(httparse::Status::Complete((end, _))) => Ok(Some(*at + line_end + end)),
                Ok(httparse::Status::Partial) => Ok(None),
                Err(_) => Err(TaskError::Unreachable),
            };
        }
        *at = at
            .checked_add(line_end)
            .and_then(|at| at.checked_add(size))
            .and_then(|at| at.checked_add(2))
            .ok_or(TaskError::Unreachable)?;
    }
}

/// Whether the server is willing to answer again on this connection.
///
/// HTTP/1.1 is persistent unless somebody says otherwise, and HTTP/1.0 is the
/// reverse. Both are honoured, because a connection kept against a server that
/// has already decided to close it is a guaranteed retry on the next request.
fn stays_open(response: &[u8]) -> bool {
    let mut headers = [httparse::EMPTY_HEADER; MAX_RESPONSE_HEADERS];
    let mut parsed = httparse::Response::new(&mut headers);
    if !matches!(parsed.parse(response), Ok(httparse::Status::Complete(_))) {
        return false;
    }
    let said = header(parsed.headers, "connection").unwrap_or_default();
    if said
        .split(',')
        .any(|token| token.trim().eq_ignore_ascii_case("close"))
    {
        return false;
    }
    match parsed.version {
        Some(0) => said
            .split(',')
            .any(|token| token.trim().eq_ignore_ascii_case("keep-alive")),
        _ => true,
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::public;
    use crate::{fetch_from_with_refusals, parse_server, Reach, RequestOptions};
    use std::io::{Read as _, Write as _};
    use std::net::SocketAddr;
    use std::sync::atomic::AtomicBool;

    #[test]
    fn only_public_addresses_are_ones_the_clipper_may_download_from() {
        for address in ["93.184.215.14", "2606:2800:21f:cb07:6820:80da:af6b:8b2c"] {
            assert!(public(address.parse().expect("an address")), "{address}");
        }
        for address in [
            "0.0.0.0",
            "10.0.0.2",
            "100.100.100.100",
            "127.0.0.1",
            "169.254.169.254",
            "172.31.1.2",
            "192.168.1.3",
            "198.18.0.1",
            "224.0.0.1",
            "255.255.255.255",
            "::1",
            "fd7a:115c:a1e0::1",
            "fe80::1",
            "::ffff:192.168.1.3",
        ] {
            assert!(!public(address.parse().expect("an address")), "{address}");
        }
    }

    #[test]
    fn a_public_download_rejects_mixed_destinations_before_connecting() {
        let web = "93.184.215.14:443".parse().unwrap();
        let local = "127.0.0.1:443".parse().unwrap();
        assert!(super::public_destinations(&[web]).is_ok());
        assert!(super::public_destinations(&[]).is_err());
        assert!(super::public_destinations(&[web, local]).is_err());
        assert!(super::public_destinations(&[local, web]).is_err());
    }

    #[test]
    fn every_public_connection_checks_the_actual_resolver_answer() {
        use std::sync::{
            atomic::{AtomicUsize, Ordering},
            Arc,
        };
        use std::time::{Duration, Instant};
        let calls = Arc::new(AtomicUsize::new(0));
        let count = Arc::clone(&calls);
        let resolver: Arc<super::Resolver> = Arc::new(move |_, port| {
            let ip = if count.fetch_add(1, Ordering::SeqCst) == 0 {
                [93, 184, 215, 14]
            } else {
                [127, 0, 0, 1]
            };
            Ok(vec![(ip, port).into()])
        });
        let service = super::ResolverService::with_resolver(&resolver, 1, 4).unwrap();
        let resolve = |url| {
            let address = super::parse(url).unwrap();
            super::resolve_for_connection(
                &service,
                &address,
                super::Reach::Public,
                Instant::now() + Duration::from_secs(5),
                &|| false,
            )
        };
        let initial = resolve("https://example.org/story").unwrap();
        assert_eq!(initial, ["93.184.215.14:443".parse().unwrap()]);
        for url in [
            "https://example.org/redirect",
            "https://images.example.org/photo.jpg",
        ] {
            assert_eq!(resolve(url), Err(super::TaskError::Denied));
        }
        assert_eq!(calls.load(Ordering::SeqCst), 3);
    }

    #[test]
    fn addresses_in_the_house_are_told_from_those_outside_however_they_are_written() {
        for address in [
            "0.0.0.0",
            "10.0.0.2",
            "100.64.0.1",
            "100.127.255.254",
            "127.0.0.1",
            "169.254.169.254",
            "172.16.0.1",
            "172.31.255.254",
            "192.168.1.3",
            "::",
            "::1",
            "fc00::1",
            "fd7a:115c:a1e0::1",
            "fe80::1",
            "febf::1",
            "::ffff:192.168.1.3",
            "::ffff:0:192.168.1.3",
            "::192.168.1.3",
            "64:ff9b::10.0.0.2",
            "2002:c0a8:103::1",
        ] {
            let address = address.parse().expect("an address");
            assert!(super::at_home(address), "{address}");
        }
        for address in [
            "93.184.215.14",
            "100.63.255.255",
            "100.128.0.1",
            "172.15.0.1",
            "172.32.0.1",
            "192.167.1.1",
            "2606:2800:21f:cb07:6820:80da:af6b:8b2c",
            "fec0::1",
            "::ffff:93.184.215.14",
            "64:ff9b::93.184.215.14",
            "2002:5db8:d70e::1",
        ] {
            let address = address.parse().expect("an address");
            assert!(!super::at_home(address), "{address}");
        }
    }

    #[test]
    fn a_public_name_that_leads_home_is_refused_and_a_host_that_is_at_home_is_not() {
        use std::sync::Arc;
        use std::time::{Duration, Instant};
        let resolver: Arc<super::Resolver> = Arc::new(|host, port| {
            let found: &[&str] = match host {
                "outside.example.org" => &["93.184.215.14"],
                "both.example.org" => &["93.184.215.14", "192.168.1.3"],
                "six.example.org" => &["::ffff:127.0.0.1"],
                _ => &["192.168.1.3"],
            };
            Ok(found
                .iter()
                .map(|ip| (ip.parse::<std::net::IpAddr>().unwrap(), port).into())
                .collect())
        });
        let service = super::ResolverService::with_resolver(&resolver, 1, 4).unwrap();
        let resolve = |host: &str, reach| {
            super::resolve_for_connection(
                &service,
                &super::parse(&format!("https://{host}/")).unwrap(),
                reach,
                Instant::now() + Duration::from_secs(5),
                &|| false,
            )
        };
        for host in [
            "home.example.org",
            "both.example.org",
            "six.example.org",
            "local.example.org",
            "nas.local.example.org",
            "notlocal.example",
            // The address of the host itself is outside, so what it leads to
            // is not what was asked for.
            "93.184.215.14",
        ] {
            assert_eq!(
                resolve(host, super::Reach::NotHome),
                Err(super::TaskError::Denied),
                "{host}"
            );
            assert!(resolve(host, super::Reach::Anywhere).is_ok(), "{host}");
        }
        for host in [
            "outside.example.org",
            "192.168.1.3",
            "[fd00::1]",
            "localhost",
            "nas",
            "nas.local",
            "NAS.Local.",
            "router.home.arpa",
        ] {
            assert!(resolve(host, super::Reach::NotHome).is_ok(), "{host}");
        }
    }

    #[test]
    fn addresses_of_both_kinds_are_tried_in_turn() {
        let at = |ip: &str| super::SocketAddr::new(ip.parse().unwrap(), 443);
        let six = |last: u8| at(&format!("2001:db8::{last}"));
        let four = |last: u8| at(&format!("192.0.2.{last}"));
        let turns = |all: Vec<super::SocketAddr>| super::in_turn(all.into_iter());
        assert_eq!(
            turns(vec![six(1), six(2), six(3), four(1), four(2)]),
            [six(1), four(1), six(2), four(2), six(3)]
        );
        assert_eq!(
            turns(vec![four(1), four(2), six(1)]),
            [four(1), six(1), four(2)]
        );
        assert_eq!(turns(vec![four(2), four(1)]), [four(2), four(1)]);
        assert!(turns(Vec::new()).is_empty());
        // As many of one kind as are ever tried leave room for the other.
        assert!(turns((0..9).map(six).chain([four(1)]).collect()).contains(&four(1)));
    }

    #[test]
    fn a_kept_connection_serves_only_what_asks_for_no_more_than_was_checked() {
        use super::Reach::{Anywhere, NotHome, Public};
        for (kept, asked, serves) in [
            (Anywhere, Anywhere, true),
            (NotHome, Anywhere, true),
            (Public, Anywhere, true),
            (Anywhere, NotHome, false),
            (NotHome, NotHome, true),
            (Public, NotHome, false),
            (Anywhere, Public, false),
            (NotHome, Public, false),
            (Public, Public, false),
        ] {
            assert_eq!(kept.covers(asked), serves, "{kept:?} for {asked:?}");
        }
    }

    #[test]
    fn an_address_known_from_a_moment_ago_is_checked_again_for_each_request() {
        use super::{names::Names, Reach, SocketAddr, TaskError};
        use std::cell::{Cell, RefCell};
        let at = |ip: &str| SocketAddr::new(ip.parse().unwrap(), 443);
        let (outside, inside) = (at("93.184.215.14"), at("192.168.1.3"));
        let names = Names::new();
        let address = super::parse("https://turns.example.org/").unwrap();
        // What the name leads to now, and whether anybody answers there.
        let leads_to = Cell::new(outside);
        let looked_up = Cell::new(0);
        let answers = Cell::new(true);
        let dialled = RefCell::new(Vec::new());
        let connect = |reach| {
            super::connect_by_name(
                &names,
                &address,
                reach,
                &|| {
                    looked_up.set(looked_up.get() + 1);
                    Ok(vec![leads_to.get()])
                },
                &|| false,
                &|found| {
                    dialled.borrow_mut().extend_from_slice(found);
                    if answers.get() || found[0] == inside {
                        Ok(())
                    } else {
                        Err(TaskError::Unreachable)
                    }
                },
            )
        };
        assert_eq!(connect(Reach::NotHome), Ok(()));
        // The name is turned to the house. Nobody asks again while the first
        // answer is good, so nothing goes there.
        leads_to.set(inside);
        assert_eq!(connect(Reach::NotHome), Ok(()));
        assert_eq!((looked_up.get(), dialled.take()), (1, vec![outside; 2]));
        // When the old address stops answering it is looked up again, and what
        // is found then is refused before anything is sent.
        answers.set(false);
        assert_eq!(connect(Reach::NotHome), Err(TaskError::Denied));
        assert_eq!((looked_up.get(), dialled.take()), (2, vec![outside]));
        // It is known now, also from a request that may go there, and is
        // refused each time to one that may not.
        assert_eq!(connect(Reach::Anywhere), Ok(()));
        assert_eq!(connect(Reach::NotHome), Err(TaskError::Denied));
        assert_eq!((looked_up.get(), dialled.take()), (2, vec![inside]));
    }

    use super::WriteMethod;

    #[test]
    fn each_pass_over_the_addresses_waits_twice_as_long_up_to_a_limit() {
        use std::time::Duration;
        let attempts = (0..6).map(super::connect_attempt).collect::<Vec<_>>();
        assert_eq!(
            attempts,
            [500, 1000, 2000, 4000, 4000, 4000].map(Duration::from_millis)
        );
        assert_eq!(super::connect_attempt(u32::MAX), super::CONNECT_ATTEMPT_MAX);
        // Slow answers still fit well inside the time a connection is given.
        assert!(attempts.iter().sum::<Duration>() < super::CONNECT_TIMEOUT);
    }
    #[test]
    fn body_methods_use_the_selected_verb_and_never_request_connection_reuse() {
        let address = super::parse("https://library.test/v1/entries").unwrap();
        for (method, verb) in [
            (WriteMethod::Post, "POST"),
            (WriteMethod::Put, "PUT"),
            (WriteMethod::Patch, "PATCH"),
        ] {
            let body = "{\"title\":\"Café\"}".as_bytes();
            let wire = super::head(
                &address,
                &super::Method::Body {
                    method,
                    body,
                    content_type: "application/json",
                    credential: Some(("X-Auth-Token", "fixture-token")),
                    headers: &[],
                },
                1024,
            );
            assert!(wire.starts_with(&format!("{verb} /v1/entries HTTP/1.1\r\n")));
            assert!(wire.contains("Connection: close\r\n"));
            assert!(wire.contains(&format!("Content-Length: {}\r\n", body.len())));
            assert!(wire.contains("X-Auth-Token: fixture-token\r\n"));
        }
    }
    #[test]
    fn retained_updates_are_refused_before_connecting() {
        let cancel = std::sync::atomic::AtomicBool::new(false);
        for method in [WriteMethod::Put, WriteMethod::Patch] {
            let result = super::write_controlled(
                method,
                "not-a-url",
                b"{}",
                "application/json",
                None,
                &[],
                1024,
                super::RequestOptions {
                    wait_until_cancelled: true,
                    ..super::RequestOptions::default()
                },
                &cancel,
            );
            assert_eq!(result, Err(super::TaskError::Denied));
        }
    }

    /// A ceiling for tests that are about framing rather than size. Large
    /// enough that nothing in this module ever reaches it.
    const CEILING: u32 = 64 * 1024;

    #[test]
    #[allow(
        clippy::too_many_lines,
        reason = "one fixture covers worker, queue, cancellation, cleanup, and service shutdown bounds"
    )]
    fn repeated_cancelled_resolutions_stay_within_the_worker_and_queue_bounds() {
        use std::net::SocketAddr;
        use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
        use std::sync::{Arc, Condvar, Mutex};
        use std::time::{Duration, Instant};

        const WORKERS: usize = 2;
        const QUEUE: usize = 4;
        const CALLERS: usize = 20;

        let release = Arc::new((Mutex::new(false), Condvar::new()));
        let active = Arc::new(AtomicUsize::new(0));
        let maximum = Arc::new(AtomicUsize::new(0));
        let calls = Arc::new(AtomicUsize::new(0));
        let resolver: Arc<super::Resolver> = {
            let release = Arc::clone(&release);
            let active = Arc::clone(&active);
            let maximum = Arc::clone(&maximum);
            let calls = Arc::clone(&calls);
            Arc::new(move |_: &str, _: u16| {
                calls.fetch_add(1, Ordering::SeqCst);
                let now = active.fetch_add(1, Ordering::SeqCst) + 1;
                maximum.fetch_max(now, Ordering::SeqCst);
                let (lock, ready) = &*release;
                let mut released = lock.lock().expect("release lock");
                while !*released {
                    released = ready.wait(released).expect("release wait");
                }
                active.fetch_sub(1, Ordering::SeqCst);
                Ok(vec![SocketAddr::from(([127, 0, 0, 1], 443))])
            })
        };
        let service = Arc::new(
            super::ResolverService::with_resolver(&resolver, WORKERS, QUEUE)
                .expect("resolver service"),
        );
        let live = Arc::clone(&service.live_workers);
        let live_deadline = Instant::now() + Duration::from_secs(2);
        while live.load(Ordering::SeqCst) != WORKERS && Instant::now() < live_deadline {
            std::thread::yield_now();
        }
        assert_eq!(live.load(Ordering::SeqCst), WORKERS);

        let mut cancellations = Vec::new();
        let mut callers = Vec::new();
        for index in 0..CALLERS {
            let service = Arc::clone(&service);
            let cancel = Arc::new(AtomicBool::new(false));
            cancellations.push(Arc::clone(&cancel));
            callers.push(std::thread::spawn(move || {
                let address =
                    super::parse(&format!("https://blocked-{index}.invalid/")).expect("URL");
                super::resolve_addresses(
                    &service,
                    &address,
                    Instant::now() + super::CONNECT_TIMEOUT,
                    &|| cancel.load(Ordering::SeqCst),
                )
            }));
        }

        let active_deadline = Instant::now() + Duration::from_secs(2);
        while active.load(Ordering::SeqCst) != WORKERS && Instant::now() < active_deadline {
            std::thread::yield_now();
        }
        assert_eq!(active.load(Ordering::SeqCst), WORKERS);
        assert_eq!(maximum.load(Ordering::SeqCst), WORKERS);
        assert_eq!(live.load(Ordering::SeqCst), WORKERS);

        let cancelled_at = Instant::now();
        for cancel in cancellations {
            cancel.store(true, Ordering::SeqCst);
        }
        let results = callers
            .into_iter()
            .map(|caller| caller.join().expect("resolver caller"))
            .collect::<Vec<_>>();
        assert!(cancelled_at.elapsed() < Duration::from_secs(1));
        // Also those for which there was no room in the queue: nobody has
        // found out anything about their hosts.
        assert!(results
            .iter()
            .all(|result| matches!(result, Err(TaskError::TimedOut))));
        assert_eq!(maximum.load(Ordering::SeqCst), WORKERS);
        assert_eq!(live.load(Ordering::SeqCst), WORKERS);

        {
            let (lock, ready) = &*release;
            *lock.lock().expect("release lock") = true;
            ready.notify_all();
        }
        let cleanup_deadline = Instant::now() + Duration::from_secs(2);
        while active.load(Ordering::SeqCst) != 0 && Instant::now() < cleanup_deadline {
            std::thread::yield_now();
        }
        assert_eq!(active.load(Ordering::SeqCst), 0);

        let probe = super::parse("https://probe.invalid/").expect("probe URL");
        let probe_deadline = Instant::now() + Duration::from_secs(2);
        let probe_addresses = loop {
            match super::resolve_addresses(&service, &probe, probe_deadline, &|| false) {
                Ok(addresses) => break addresses,
                Err(TaskError::Unreachable) if Instant::now() < probe_deadline => {
                    std::thread::sleep(Duration::from_millis(5));
                }
                other => panic!("resolver queue did not recover: {other:?}"),
            }
        };
        assert_eq!(
            probe_addresses,
            vec![SocketAddr::from(([127, 0, 0, 1], 443))]
        );
        assert_eq!(calls.load(Ordering::SeqCst), WORKERS + 1);
        assert_eq!(maximum.load(Ordering::SeqCst), WORKERS);

        drop(service);
        let shutdown_deadline = Instant::now() + Duration::from_secs(2);
        while live.load(Ordering::SeqCst) != 0 && Instant::now() < shutdown_deadline {
            std::thread::yield_now();
        }
        assert_eq!(
            live.load(Ordering::SeqCst),
            0,
            "resolver workers survived service shutdown"
        );
    }

    #[test]
    fn runtime_credentials_are_refused_on_any_redirect() {
        let zotero_current =
            super::parse("https://api.zotero.org/users/123/items/ABCD2345?format=json")
                .expect("Zotero item route");
        let zotero_next =
            super::parse("https://api.zotero.org/users/123/items/EFGH6789?format=json")
                .expect("Zotero full-text route");
        let other_current =
            super::parse("https://api.openai.com/v1/chat/completions").expect("OpenAI route");
        let other_next =
            super::parse("https://api.openai.com/v1/responses").expect("same-origin OpenAI route");
        let other_origin = super::parse("https://attacker.invalid/collect").expect("other origin");
        for credential in [
            ("Authorization", "Bearer private"),
            ("x-api-key", "private"),
            ("x-goog-api-key", "private"),
            ("xi-api-key", "private"),
        ] {
            for (current, next) in [
                (&zotero_current, &zotero_next),
                (&other_current, &other_next),
                (&other_current, &other_origin),
            ] {
                assert_eq!(
                    super::redirect_headers(current, next, Some(credential), &[]),
                    Err(TaskError::Denied)
                );
            }
        }
    }

    #[test]
    fn ordinary_headers_survive_same_origin_redirects() {
        let current =
            super::parse("https://api.openai.com/v1/chat/completions").expect("OpenAI route");
        let same_origin =
            super::parse("https://api.openai.com/v1/responses").expect("same-origin route");
        let other_origin = super::parse("https://attacker.invalid/collect").expect("other origin");
        let ordinary = [("Accept", "application/json")];

        assert_eq!(
            super::redirect_headers(&current, &same_origin, None, &ordinary),
            Ok(&ordinary[..])
        );
        assert_eq!(
            super::redirect_headers(&current, &other_origin, None, &ordinary),
            Ok(&[][..])
        );
    }

    use super::has_default_route;

    /// Read off a Clara BW on Wi-Fi, header and spacing untouched.
    const READER_ONLINE: &str = "Iface\tDestination\tGateway \tFlags\tRefCnt\tUse\tMetric\tMask\t\tMTU\tWindow\tIRTT\nwlan0\t00000000\t0101A8C0\t0003\t0\t0\t307\t00000000\t0\t0\t0\nwlan0\t0001A8C0\t00000000\t0001\t0\t0\t307\t00FFFFFF\t0\t0\t0\n";

    #[test]
    fn a_reader_on_wifi_has_a_route() {
        assert!(has_default_route(READER_ONLINE));
    }

    #[test]
    fn a_reader_with_only_a_subnet_route_has_no_way_out() {
        // The second line of the real table on its own. A reader that can
        // reach its own subnet and nothing else cannot fetch anything, and
        // calling that reachable would send the app looking for a host to
        // blame.
        let table = "Iface\tDestination\tGateway \tFlags\tRefCnt\tUse\tMetric\tMask\t\tMTU\tWindow\tIRTT\nwlan0\t0001A8C0\t00000000\t0001\t0\t0\t307\t00FFFFFF\t0\t0\t0\n";
        assert!(!has_default_route(table));
    }

    #[test]
    fn loopback_is_not_a_network() {
        // What a reader with its radio powered down is left holding.
        let table = "Iface\tDestination\tGateway \tFlags\tRefCnt\tUse\tMetric\tMask\t\tMTU\tWindow\tIRTT\nlo\t00000000\t00000000\t0003\t0\t0\t0\t00000000\t0\t0\t0\n";
        assert!(!has_default_route(table));
    }

    #[test]
    fn a_route_that_is_not_up_does_not_count() {
        // Flags without bit one set: the entry is in the table but the kernel
        // will not send anything down it.
        let table = "Iface\tDestination\tGateway \tFlags\tRefCnt\tUse\tMetric\tMask\t\tMTU\tWindow\tIRTT\nwlan0\t00000000\t0101A8C0\t0002\t0\t0\t307\t00000000\t0\t0\t0\n";
        assert!(!has_default_route(table));
    }

    #[test]
    fn an_empty_or_broken_table_is_not_read_as_a_network() {
        assert!(!has_default_route(""));
        assert!(!has_default_route("Iface\tDestination\tGateway\tFlags\n"));
        assert!(!has_default_route("nonsense"));
        assert!(!has_default_route("Iface\nwlan0\t00000000\n"));
    }

    #[test]
    fn a_second_interface_keeps_its_own_route() {
        // A reader on both Wi-Fi and a USB network. Only one needs a way out.
        let table = "Iface\tDestination\tGateway \tFlags\tRefCnt\tUse\tMetric\tMask\t\tMTU\tWindow\tIRTT\nusb0\t0002A8C0\t00000000\t0001\t0\t0\t0\t00FFFFFF\t0\t0\t0\nwlan0\t00000000\t0101A8C0\t0003\t0\t0\t307\t00000000\t0\t0\t0\n";
        assert!(has_default_route(table));
    }

    /// Sharing the configuration is the whole optimisation, so it is worth a
    /// test that fails if someone moves it back inside `request`.
    ///
    /// Pointer equality is the assertion rather than anything about the
    /// contents, because what matters is that it is the *same* config: that is
    /// what carries the TLS session store, and therefore what lets the second
    /// request to a host resume instead of handshaking from nothing.
    #[test]
    fn every_request_shares_one_tls_configuration() {
        let first = super::tls_config().expect("a usable TLS configuration");
        let second = super::tls_config().expect("a usable TLS configuration");
        assert!(
            std::sync::Arc::ptr_eq(&first, &second),
            "the TLS config must be built once and shared, or session resumption is impossible"
        );
    }

    #[test]
    fn a_reply_is_not_finished_until_its_content_length_has_arrived() {
        let head = b"HTTP/1.1 200 OK\r\nContent-Length: 5\r\n\r\n";
        assert_eq!(
            message_end(b"HTTP/1.1 200 OK\r\nContent-Len", false),
            Ok(None)
        );
        assert_eq!(message_end(head, false), Ok(None));
        assert_eq!(
            message_end(b"HTTP/1.1 200 OK\r\nContent-Length: 5\r\n\r\nhel", false),
            Ok(None)
        );
        let whole = b"HTTP/1.1 200 OK\r\nContent-Length: 5\r\n\r\nhello";
        assert_eq!(message_end(whole, false), Ok(Some(whole.len())));
    }

    #[test]
    fn a_reply_ends_where_it_said_it_would_and_not_where_the_socket_does() {
        // The bug this stops: a kept connection carrying the front of the
        // next answer, or a server that pads, silently becoming part of a
        // body an application then tries to parse.
        let response = b"HTTP/1.1 200 OK\r\nContent-Length: 5\r\n\r\nhelloHTTP/1.1 200 OK\r\n";
        let end = message_end(response, false)
            .expect("a framed reply")
            .expect("a complete reply");
        assert_eq!(
            &response[..end],
            b"HTTP/1.1 200 OK\r\nContent-Length: 5\r\n\r\nhello"
        );
    }

    #[test]
    fn the_two_statuses_that_carry_no_body_are_not_waited_on() {
        for response in [
            &b"HTTP/1.1 204 No Content\r\nContent-Length: 9\r\n\r\n"[..],
            &b"HTTP/1.1 304 Not Modified\r\nContent-Length: 9\r\n\r\n"[..],
        ] {
            assert_eq!(
                message_end(response, false),
                Ok(Some(response.len())),
                "a bodiless status must not be read as owing a body"
            );
        }
    }

    #[test]
    fn a_reply_with_no_framing_at_all_ends_only_when_the_socket_does() {
        let response = b"HTTP/1.1 200 OK\r\nContent-Type: text/plain\r\n\r\nhello";
        assert_eq!(
            message_end(response, false),
            Ok(None),
            "without a length or chunking the close is the framing, so the read must go on"
        );
    }

    #[test]
    fn a_chunked_reply_is_finished_by_its_terminator_and_not_before() {
        let head = b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n";
        let mut response = head.to_vec();
        assert_eq!(message_end(&response, false), Ok(None));
        response.extend_from_slice(b"5\r\nhello\r\n");
        assert_eq!(message_end(&response, false), Ok(None));
        response.extend_from_slice(b"0\r\n");
        assert_eq!(
            message_end(&response, false),
            Ok(None),
            "a last chunk still owes its trailer terminator"
        );
        response.extend_from_slice(b"\r\n");
        assert_eq!(message_end(&response, false), Ok(Some(response.len())));
    }

    #[test]
    fn a_chunked_reply_carries_its_trailers_to_the_end() {
        let response =
            b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n5\r\nhello\r\n0\r\nDigest: x\r\n\r\n";
        assert_eq!(message_end(response, false), Ok(Some(response.len())));
    }

    #[test]
    fn a_reply_that_cannot_be_parsed_is_refused_rather_than_waited_on() {
        assert_eq!(
            message_end(b"nonsense\r\n\r\n", false),
            Err(TaskError::Unreachable)
        );
        assert_eq!(
            message_end(
                b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\nzz\r\n",
                false
            ),
            Err(TaskError::Unreachable)
        );
    }

    #[test]
    fn a_connection_is_kept_only_where_the_server_agrees_to_it() {
        // HTTP/1.1 is persistent unless the server says otherwise; 1.0 is the
        // reverse. Keeping one the server has already closed costs a whole
        // extra round trip on the next request, so both are honoured.
        assert!(stays_open(b"HTTP/1.1 200 OK\r\nContent-Length: 0\r\n\r\n"));
        assert!(!stays_open(
            b"HTTP/1.1 200 OK\r\nConnection: close\r\nContent-Length: 0\r\n\r\n"
        ));
        assert!(!stays_open(
            b"HTTP/1.1 200 OK\r\nConnection: keep-alive, close\r\nContent-Length: 0\r\n\r\n"
        ));
        assert!(!stays_open(b"HTTP/1.0 200 OK\r\nContent-Length: 0\r\n\r\n"));
        assert!(stays_open(
            b"HTTP/1.0 200 OK\r\nConnection: Keep-Alive\r\nContent-Length: 0\r\n\r\n"
        ));
    }

    #[test]
    fn only_a_get_offers_to_hold_its_connection_open() {
        // A POST replayed on a connection the far end had dropped could ask a
        // model to answer twice or a daemon to run a command twice, so it
        // hangs up rather than risk being the request that gets repeated.
        let address = book();
        assert!(head(
            &address,
            &Method::Get {
                offset: None,
                credential: None,
                headers: &[],
                streaming: false,
            },
            1024
        )
        .contains("Connection: keep-alive"));
        assert!(head(
            &address,
            &Method::Get {
                offset: Some(1024),
                credential: None,
                headers: &[],
                streaming: false,
            },
            1024
        )
        .contains("Connection: keep-alive"));
        assert!(head(
            &address,
            &Method::Body {
                method: WriteMethod::Post,
                body: b"{}",
                content_type: "application/json",
                credential: None,
                headers: &[],
            },
            1024
        )
        .contains("Connection: close"));
    }

    use super::{
        fetch, head, message_end, parse, post, resolve_redirect, split_response, stays_open,
        Address, Cow, Method, Response,
    };
    use kobo_protocol::TaskError;

    fn book() -> Address {
        Address {
            host: "www.gutenberg.org".into(),
            port: 443,
            path: "/files/1342/1342-0.txt".into(),
            authority: "www.gutenberg.org".into(),
            plain: false,
        }
    }

    #[test]
    fn the_first_piece_of_a_document_is_asked_for_by_range_like_every_other_piece() {
        // This is the whole reason a long book can be opened at all. Without a
        // range on the first request the server sends all 738 KB of Pride and
        // Prejudice, the 256 KB ceiling rejects it, and the opening page of
        // every book larger than one piece is unreachable. The symptom on the
        // device was a download that appeared to hang.
        let request = head(
            &book(),
            &Method::Get {
                offset: Some(0),
                credential: None,
                headers: &[],
                streaming: false,
            },
            262_144,
        );
        assert!(
            request.contains("\r\nRange: bytes=0-262143\r\n"),
            "no range on the first piece: {request}"
        );
    }

    #[test]
    fn a_later_piece_starts_where_the_last_one_ended() {
        let request = head(
            &book(),
            &Method::Get {
                offset: Some(262_144),
                credential: None,
                headers: &[],
                streaming: false,
            },
            262_144,
        );
        assert!(
            request.contains("\r\nRange: bytes=262144-524287\r\n"),
            "{request}"
        );
    }

    #[test]
    fn asking_for_a_whole_document_sends_no_range_at_all() {
        // A catalogue response is meant to be complete or nothing; a partial
        // one is not shorter JSON, it is broken JSON.
        let request = head(
            &book(),
            &Method::Get {
                offset: None,
                credential: None,
                headers: &[],
                streaming: false,
            },
            262_144,
        );
        assert!(!request.contains("Range:"), "{request}");
    }

    #[test]
    fn a_range_past_the_end_of_a_document_is_the_end_of_the_book_rather_than_a_failure() {
        // Every book ends, and the last top-up asks for a piece that is not
        // there. Reported as an error it would put a warning on the panel at
        // the end of every book that happens to divide evenly.
        let response = b"HTTP/1.1 416 Range Not Satisfiable\r\nContent-Length: 0\r\n\r\n";
        assert_eq!(
            split_response(response, CEILING),
            Ok(Response::Body(Cow::Borrowed(&[])))
        );
    }

    #[test]
    fn a_partial_answer_is_a_success_rather_than_something_to_retry() {
        let response = b"HTTP/1.1 206 Partial Content\r\nContent-Length: 5\r\n\r\nCHAP1";
        assert_eq!(
            split_response(response, CEILING),
            Ok(Response::Body(Cow::Borrowed(b"CHAP1")))
        );
    }

    #[test]
    fn a_plain_url_uses_the_default_port_and_root_path() {
        assert_eq!(
            parse("https://example.com"),
            Ok(Address {
                host: "example.com".into(),
                port: 443,
                path: "/".into(),
                authority: "example.com".into(),
                plain: false,
            })
        );
    }

    #[test]
    fn a_port_and_path_are_both_kept() {
        assert_eq!(
            parse("https://example.com:8443/feed.xml?since=1"),
            Ok(Address {
                host: "example.com".into(),
                port: 8443,
                path: "/feed.xml?since=1".into(),
                authority: "example.com:8443".into(),
                plain: false,
            })
        );
    }

    #[test]
    fn plain_http_is_for_a_server_at_home_only() {
        for (url, port) in [
            ("http://192.168.1.20:8083/opds", 8083),
            ("http://10.0.0.4", 80),
            ("http://nas/komga", 80),
            ("http://nas.local:25600", 25600),
            ("http://books.lan", 80),
            ("http://[fd00::4]:8083/", 8083),
        ] {
            let address = parse_server(url).expect(url);
            assert!(address.is_plain(), "{url}");
            assert_eq!(address.port, port, "{url}");
            assert_eq!(parse(url), Err(TaskError::NotFound), "{url}");
        }
        assert!(!parse_server("https://192.168.1.20").unwrap().is_plain());
        for url in [
            "http://example.com",
            "http://8.8.8.8",
            "http://192.168.1.20.example.com",
            "http://user:pass@192.168.1.20",
            "ftp://192.168.1.20",
        ] {
            assert_eq!(parse_server(url), Err(TaskError::NotFound), "{url}");
        }
    }

    /// What is checked last is the address itself: a name that says it is at
    /// home and turns out to lead somewhere else gets nothing.
    #[test]
    fn a_home_name_that_leads_outside_is_not_dialled() {
        let at = |ip: &str| SocketAddr::new(ip.parse().unwrap(), 80);
        assert_eq!(
            Reach::Home.check("books.lan", &[at("192.168.1.20")]),
            Ok(())
        );
        for found in [
            vec![at("93.184.216.34")],
            vec![at("192.168.1.20"), at("93.184.216.34")],
            vec![],
        ] {
            assert_eq!(
                Reach::Home.check("books.lan", &found),
                Err(TaskError::Denied)
            );
        }
    }

    /// A server of the plainest kind: one connection, one answer, then away.
    fn answer_once(answer: &'static [u8]) -> (String, std::thread::JoinHandle<String>) {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let at = format!("http://{}", listener.local_addr().unwrap());
        let served = std::thread::spawn(move || {
            let (mut socket, _) = listener.accept().unwrap();
            let mut asked = Vec::new();
            let mut piece = [0; 1024];
            // The whole request is read, its body too: Windows throws away an
            // answer that is followed by closing on something left unread.
            loop {
                let head = asked.windows(4).position(|end| end == b"\r\n\r\n");
                if let Some(head) = head {
                    let body = String::from_utf8_lossy(&asked[..head])
                        .to_ascii_lowercase()
                        .lines()
                        .find_map(|line| line.strip_prefix("content-length:")?.trim().parse().ok())
                        .unwrap_or(0);
                    if asked.len() >= head + 4 + body {
                        break;
                    }
                }
                let read = socket.read(&mut piece).unwrap();
                assert_ne!(read, 0, "the request ended early");
                asked.extend_from_slice(&piece[..read]);
            }
            socket.write_all(answer).unwrap();
            String::from_utf8(asked).unwrap()
        });
        (at, served)
    }

    #[test]
    fn a_signed_in_request_reaches_a_server_at_home_without_a_certificate() {
        let (at, served) = answer_once(b"HTTP/1.1 200 OK\r\nContent-Length: 5\r\n\r\nshelf");
        let body = fetch_from_with_refusals(
            &format!("{at}/opds"),
            0,
            CEILING,
            Some(("Authorization", "Basic cmVhZGVyOnRlc3Q=")),
            &[],
            RequestOptions::default(),
            &AtomicBool::new(false),
        )
        .unwrap();
        assert_eq!(body, b"shelf");
        let asked = served.join().unwrap();
        assert!(asked.starts_with("GET /opds HTTP/1.1\r\n"), "{asked}");
        assert!(asked.contains("Authorization: Basic"), "{asked}");
    }

    /// The sign-in that brings a credential carries none, and is the one other
    /// thing that may go to such a server.
    #[test]
    fn a_sign_in_reaches_a_server_at_home_and_nothing_else_does_without_a_credential() {
        let send = |url: &str, signs_in| {
            super::post_controlled(
                url,
                b"{}",
                "application/json",
                None,
                &[],
                CEILING,
                RequestOptions {
                    signs_in,
                    ..RequestOptions::default()
                },
                &AtomicBool::new(false),
            )
        };
        let (at, served) = answer_once(b"HTTP/1.1 200 OK\r\nContent-Length: 4\r\n\r\ncode");
        assert_eq!(send(&at, false), Err(TaskError::NotFound));
        assert_eq!(send(&at, true).as_deref(), Ok(b"code".as_slice()));
        assert!(served.join().unwrap().starts_with("POST "));
        // Why it was refused reaches the application; any other refusal stays one.
        let (at, _) = answer_once(
            b"HTTP/1.1 400 Bad Request\r\nContent-Length: 21\r\n\r\n{\"error\":\"slow_down\"}",
        );
        assert_eq!(
            send(&at, true).as_deref(),
            Ok(br#"{"error":"slow_down"}"#.as_slice())
        );
        let (at, _) = answer_once(b"HTTP/1.1 400 Bad Request\r\nContent-Length: 2\r\n\r\nno");
        assert_eq!(send(&at, true), Err(TaskError::NotFound));
        assert_eq!(
            send("http://example.com/api/oauth/token", true),
            Err(TaskError::NotFound)
        );
    }

    #[test]
    fn nothing_is_sent_in_the_clear_without_an_account_or_after_a_redirect() {
        let refused = |url: &str, credential| {
            fetch_from_with_refusals(
                url,
                0,
                CEILING,
                credential,
                &[],
                RequestOptions::default(),
                &AtomicBool::new(false),
            )
        };
        assert_eq!(
            refused("http://127.0.0.1:1/opds", None),
            Err(TaskError::NotFound)
        );
        let (at, served) =
            answer_once(b"HTTP/1.1 302 Found\r\nLocation: /login\r\nContent-Length: 0\r\n\r\n");
        assert_eq!(
            refused(&at, Some(("Authorization", "Bearer fixture"))),
            Err(TaskError::Denied)
        );
        served.join().unwrap();
    }

    /// Unencrypted requests are refused rather than quietly upgraded.
    #[test]
    fn plain_http_is_refused() {
        assert_eq!(parse("http://example.com"), Err(TaskError::NotFound));
        assert_eq!(parse("http://192.168.1.20:8083"), Err(TaskError::NotFound));
    }

    /// Credentials in a URL would reach the host and any log of the request.
    #[test]
    fn credentials_in_the_url_are_refused() {
        assert_eq!(
            parse("https://user:secret@example.com/"),
            Err(TaskError::NotFound)
        );
    }

    #[test]
    fn nonsense_is_refused_rather_than_guessed_at() {
        for url in [
            "",
            "example.com",
            "ftp://example.com",
            "https://",
            "https://:443/",
        ] {
            assert_eq!(parse(url), Err(TaskError::NotFound), "accepted {url}");
        }
    }

    #[test]
    fn request_line_control_characters_are_refused() {
        for url in [
            "https://example.com/x\r\nX-Stolen: yes",
            "https://example.com/x\nGET /second",
            "https://example.com/a b",
            "https://example.com/\u{7f}",
        ] {
            assert_eq!(parse(url), Err(TaskError::NotFound), "accepted {url:?}");
        }
    }

    #[test]
    fn a_non_default_port_is_present_in_the_host_header() {
        let address = parse("https://example.com:8443/path").expect("a URL");
        let request = head(
            &address,
            &Method::Get {
                offset: None,
                credential: None,
                headers: &[],
                streaming: false,
            },
            1024,
        );
        assert!(request.contains("Host: example.com:8443\r\n"), "{request}");
    }

    #[test]
    fn a_request_carries_one_name_and_an_app_s_own_comes_first() {
        let address = parse("https://example.com/feed").expect("a URL");
        let names = |headers: &[(&str, &str)]| {
            let method = Method::Get {
                offset: None,
                streaming: false,
                credential: None,
                headers,
            };
            head(&address, &method, 1024)
                .lines()
                .filter_map(|line| line.split_once(": "))
                .filter(|(name, _)| name.eq_ignore_ascii_case("user-agent"))
                .map(|(_, value)| value.to_owned())
                .collect::<Vec<_>>()
        };
        assert_eq!(names(&[]), [super::USER_AGENT]);
        let own = ("user-agent", "Cobalt Verses/0.1");
        assert_eq!(names(&[own]), ["Cobalt Verses/0.1"]);
    }

    #[test]
    fn a_body_is_separated_from_its_headers() {
        let response = b"HTTP/1.1 200 OK\r\nContent-Length: 5\r\n\r\nhello";
        assert_eq!(
            split_response(response, CEILING),
            Ok(Response::Body(Cow::Borrowed(&b"hello"[..])))
        );
    }

    #[test]
    fn a_server_refusal_is_reported_as_such() {
        let response = b"HTTP/1.1 404 Not Found\r\n\r\nmissing";
        assert_eq!(split_response(response, CEILING), Err(TaskError::NotFound));
    }

    #[test]
    fn a_broken_server_is_not_reported_as_a_host_saying_no() {
        // The poetry service answered searches with its framework's error page
        // for a while, and every 5xx arrived at the application as NotFound:
        // the poetry application told readers there were no poems matching
        // their search, which blamed them for the query. Unreachable is the
        // code that says the host did not answer usefully, and it is the one
        // worth retrying.
        for status in [
            "500 Internal Server Error",
            "502 Bad Gateway",
            "503 Service Unavailable",
        ] {
            let response = format!("HTTP/1.1 {status}\r\n\r\nbroken").into_bytes();
            assert_eq!(
                split_response(&response, CEILING),
                Err(TaskError::Unreachable),
                "{status}"
            );
        }
        // Nor is a 408, which is only about how long the request took. Read as
        // an answer, it made Digest drop a change that was waiting to be sent.
        assert_eq!(
            split_response(b"HTTP/1.1 408 Request Timeout\r\n\r\nslow", CEILING),
            Err(TaskError::TimedOut)
        );
        // A 4xx is still the host answering, and still worth telling apart.
        for status in ["400 Bad Request", "404 Not Found", "410 Gone"] {
            let response = format!("HTTP/1.1 {status}\r\n\r\ngone").into_bytes();
            assert_eq!(
                split_response(&response, CEILING),
                Err(TaskError::NotFound),
                "{status}"
            );
        }
    }

    #[test]
    fn a_403_from_a_host_that_counts_requests_is_a_wait_and_not_a_refusal() {
        for headers in [
            "X-RateLimit-Limit: 60\r\nX-RateLimit-Remaining: 0\r\n",
            "Retry-After: 60\r\n",
        ] {
            let response = format!("HTTP/1.1 403 Forbidden\r\n{headers}Content-Length: 0\r\n\r\n");
            assert_eq!(
                split_response(response.as_bytes(), CEILING),
                Err(TaskError::RateLimited(60)),
                "{headers}"
            );
        }
        for headers in ["", "X-RateLimit-Remaining: 41\r\n"] {
            let response = format!("HTTP/1.1 403 Forbidden\r\n{headers}Content-Length: 0\r\n\r\n");
            assert_eq!(
                split_response(response.as_bytes(), CEILING),
                Err(TaskError::Unauthorized),
                "{headers}"
            );
        }
    }

    #[test]
    fn rate_limit_exposes_a_bounded_retry_after_delay() {
        assert_eq!(
            split_response(
                b"HTTP/1.1 429 Too Many Requests\r\nRetry-After: 17\r\nContent-Length: 0\r\n\r\n",
                CEILING
            ),
            Err(TaskError::RateLimited(17))
        );
        let deadline = httpdate::fmt_http_date(
            std::time::SystemTime::now() + std::time::Duration::from_secs(17),
        );
        let response = format!(
            "HTTP/1.1 429 Too Many Requests\r\nRetry-After: {deadline}\r\nContent-Length: 0\r\n\r\n"
        );
        let Err(TaskError::RateLimited(delay)) = split_response(response.as_bytes(), CEILING)
        else {
            panic!("HTTP-date Retry-After was not exposed");
        };
        assert!((15..=17).contains(&delay), "unexpected delay: {delay}");
        assert_eq!(
            split_response(
                b"HTTP/1.1 429 Too Many Requests\r\nRetry-After: 99999\r\nContent-Length: 0\r\n\r\n",
                CEILING
            ),
            Err(TaskError::RateLimited(3600))
        );
        assert_eq!(
            split_response(
                b"HTTP/1.1 429 Too Many Requests\r\nRetry-After: 999999999999999999999999999999\r\nContent-Length: 0\r\n\r\n",
                CEILING
            ),
            Err(TaskError::RateLimited(3600))
        );
    }

    #[test]
    fn rate_limit_metadata_is_bounded_and_contains_no_server_body() {
        let response =
            b"HTTP/1.1 429 Too Many Requests\r\nRetry-After: 17\r\nContent-Length: 18\r\n\r\nprivate request id";
        assert_eq!(
            super::rate_limit(response),
            Ok(super::RateLimit::Limited(Some(17)))
        );
        assert_eq!(
            String::from_utf8(super::rate_limit_envelope(Some(17))).expect("envelope"),
            "COBALT-HTTP/1 429\nRetry-After: 17\n\n"
        );
        let huge =
            b"HTTP/1.1 429 Too Many Requests\r\nRetry-After: 999999\r\nContent-Length: 0\r\n\r\n";
        assert_eq!(
            super::rate_limit(huge),
            Ok(super::RateLimit::Limited(Some(
                super::MAX_RETRY_AFTER_SECONDS
            )))
        );
    }

    #[test]
    fn a_reply_that_is_not_http_is_unreachable_rather_than_parsed() {
        assert_eq!(
            split_response(b"garbage", CEILING),
            Err(TaskError::Unreachable)
        );
    }

    #[test]
    fn a_redirect_is_reported_with_its_target() {
        let response = b"HTTP/1.1 302 Found\r\nLocation: https://elsewhere.test/book.epub\r\n\r\n";
        assert_eq!(
            split_response(response, CEILING),
            Ok(Response::Redirect(
                "https://elsewhere.test/book.epub".into()
            ))
        );
    }

    /// Header names are not case sensitive and real servers vary.
    #[test]
    fn the_location_header_is_matched_whatever_its_case() {
        let response = b"HTTP/1.1 301 Moved\r\nlocation: https://a.test/x\r\n\r\n";
        assert_eq!(
            split_response(response, CEILING),
            Ok(Response::Redirect("https://a.test/x".into()))
        );
    }

    /// A redirect with nowhere to go must not be mistaken for a body.
    #[test]
    fn a_redirect_without_a_location_is_an_error() {
        assert_eq!(
            split_response(b"HTTP/1.1 302 Found\r\nX: y\r\n\r\n", CEILING),
            Err(TaskError::Unreachable)
        );
    }

    fn address(host: &str, path: &str) -> Address {
        Address {
            host: host.into(),
            port: 443,
            path: path.into(),
            authority: host.into(),
            plain: false,
        }
    }

    #[test]
    fn an_absolute_redirect_is_taken_as_given() {
        assert_eq!(
            resolve_redirect(&address("a.test", "/one"), "https://b.test/two"),
            Ok("https://b.test/two".into())
        );
    }

    #[test]
    fn a_rooted_redirect_keeps_the_original_host() {
        assert_eq!(
            resolve_redirect(&address("a.test", "/one/two"), "/three"),
            Ok("https://a.test/three".into())
        );
    }

    #[test]
    fn a_relative_redirect_resolves_against_the_current_directory() {
        assert_eq!(
            resolve_redirect(&address("a.test", "/books/index.html"), "1342.epub"),
            Ok("https://a.test/books/1342.epub".into())
        );
    }

    #[test]
    fn a_redirect_leads_where_a_browser_would_go() {
        let from = parse("https://a.test/shop/list?next=/home/x").expect("an address");
        for (location, leads_to) in [
            (
                "/login?back=https://a.test/shop",
                "https://a.test/login?back=https://a.test/shop",
            ),
            ("//b.test/x", "https://b.test/x"),
            ("/two words", "https://a.test/two%20words"),
            ("HTTPS://b.test/x", "https://b.test/x"),
            ("HTTP://b.test:80/x", "https://b.test/x"),
            ("https://b\u{fc}cher.test/", "https://xn--bcher-kva.test/"),
            ("/caf\u{e9}", "https://a.test/caf%C3%A9"),
            ("?page=2", "https://a.test/shop/list?page=2"),
            ("item", "https://a.test/shop/item"),
            ("../up", "https://a.test/up"),
            ("../../../up", "https://a.test/up"),
            ("", "https://a.test/shop/list?next=/home/x"),
        ] {
            let next = resolve_redirect(&from, location);
            assert_eq!(next.as_deref(), Ok(leads_to), "{location:?}");
            // And the next request can be made of it.
            assert!(parse(leads_to).is_ok(), "{leads_to}");
        }
        let from = parse("https://a.test:8443/one/two").expect("an address");
        let next = resolve_redirect(&from, "three");
        assert_eq!(next.as_deref(), Ok("https://a.test:8443/one/three"));
    }

    #[test]
    fn a_redirect_may_be_as_long_as_the_address_of_a_task() {
        let to = |length: usize| {
            let start = "https://a.test/";
            let location = format!("/{}", "a".repeat(length - start.len()));
            resolve_redirect(&address("a.test", "/one"), &location)
        };
        let longest = kobo_protocol::MAX_TASK_URL_LEN;
        assert_eq!(to(longest).unwrap().len(), longest);
        assert_eq!(to(longest + 1), Err(TaskError::NotFound));
    }

    #[test]
    fn a_redirect_with_a_name_or_a_password_in_it_is_refused() {
        for target in [
            "https://me:secret@b.test/x",
            "//me@b.test/x",
            "http://:secret@b.test/",
            "https:///",
            "https://b.test:99999/",
        ] {
            let next = resolve_redirect(&address("a.test", "/one"), target);
            assert_eq!(next, Err(TaskError::NotFound), "followed {target}");
        }
    }

    /// A redirect must never be able to quietly downgrade to plaintext.
    #[test]
    fn a_plaintext_redirect_is_upgraded_rather_than_followed() {
        // Project Gutenberg really does answer an https request with an http
        // Location, for the same file it also serves over TLS.
        let from = parse("https://www.gutenberg.org/ebooks/2641.txt.utf-8").expect("an address");
        assert_eq!(
            resolve_redirect(&from, "http://www.gutenberg.org/cache/epub/2641/pg2641.txt"),
            Ok("https://www.gutenberg.org/cache/epub/2641/pg2641.txt".to_string())
        );
    }

    #[test]
    fn a_redirect_cannot_downgrade_the_connection() {
        // `http` is absent deliberately: it is upgraded to TLS rather than
        // followed, which is covered by its own test. Nothing here may result
        // in a plaintext request either way.
        for target in [
            "ftp://a.test/x",
            "file:///etc/passwd",
            "data:,x",
            "about:blank",
        ] {
            assert_eq!(
                resolve_redirect(&address("a.test", "/one"), target),
                Err(TaskError::NotFound),
                "followed {target}"
            );
        }
    }

    /// The ceiling is checked before any socket is opened.
    #[test]
    fn a_refused_url_never_reaches_the_network() {
        assert_eq!(fetch("http://example.com", 10), Err(TaskError::NotFound));
    }

    /// A gzip member carrying `content`, as a server would send one.
    pub(crate) fn gzipped(content: &[u8]) -> Vec<u8> {
        let mut out = vec![0x1f, 0x8b, 8, 0, 0, 0, 0, 0, 0, 0xff];
        out.extend_from_slice(&miniz_oxide::deflate::compress_to_vec(content, 6));
        out.extend_from_slice(&[0; 8]);
        out
    }

    #[test]
    fn a_json_api_is_asked_for_its_reply_compressed() {
        let address = parse("https://feedsearch.dev/api/v1/search?url=nytimes.com").expect("a url");
        let request = head(
            &address,
            &Method::Get {
                offset: None,
                credential: None,
                headers: &[],
                streaming: false,
            },
            512 * 1024,
        );
        assert!(
            request.contains("\r\nAccept-Encoding: br, gzip\r\n"),
            "a plain fetch did not ask for it packed: {request}"
        );

        let posted = head(
            &address,
            &Method::Body {
                method: WriteMethod::Post,
                body: b"{}",
                content_type: "application/json",
                credential: None,
                headers: &[],
            },
            512 * 1024,
        );
        assert!(
            posted.contains("\r\nAccept-Encoding: br, gzip\r\n"),
            "a post did not ask for it packed: {posted}"
        );
    }

    #[test]
    fn a_piece_of_a_document_is_still_asked_for_as_it_was_written() {
        let address = parse("https://gutenberg.org/files/2701/2701-0.txt").expect("a url");
        let request = head(
            &address,
            &Method::Get {
                offset: Some(262_144),
                credential: None,
                headers: &[],
                streaming: false,
            },
            262_144,
        );
        // A range names bytes the server sends. Compressed, those bytes are a
        // window into a deflate stream, which is not a document and cannot be
        // expanded without the ones before it.
        assert!(
            request.contains("\r\nAccept-Encoding: identity\r\n"),
            "a ranged request asked for it packed: {request}"
        );
    }

    #[test]
    fn a_compressed_reply_reaches_the_caller_as_the_document_it_is() {
        let content = b"{\"feeds\":[{\"url\":\"https://rss.nytimes.com/HomePage.xml\"}]}";
        let body = gzipped(content);
        let mut response = format!(
            "HTTP/1.1 200 OK\r\nContent-Encoding: gzip\r\nContent-Length: {}\r\n\r\n",
            body.len()
        )
        .into_bytes();
        response.extend_from_slice(&body);
        assert_eq!(
            split_response(&response, CEILING),
            Ok(Response::Body(Cow::Owned(content.to_vec())))
        );
    }

    #[test]
    fn a_reply_that_is_both_chunked_and_compressed_is_unwrapped_in_that_order() {
        // What every large CDN actually sends. The chunks are how it was sent
        // and the gzip is what it is, so the framing has to come off first.
        let content = b"a body that arrived in pieces and compressed";
        let body = gzipped(content);
        let mut response =
            b"HTTP/1.1 200 OK\r\nContent-Encoding: gzip\r\nTransfer-Encoding: chunked\r\n\r\n"
                .to_vec();
        for piece in body.chunks(7) {
            response.extend_from_slice(format!("{:x}\r\n", piece.len()).as_bytes());
            response.extend_from_slice(piece);
            response.extend_from_slice(b"\r\n");
        }
        response.extend_from_slice(b"0\r\n\r\n");
        assert_eq!(
            split_response(&response, CEILING),
            Ok(Response::Body(Cow::Owned(content.to_vec())))
        );
    }

    #[test]
    fn a_reply_in_a_coding_that_was_never_asked_for_is_not_handed_on_as_a_body() {
        // Some servers send a coding whatever they were offered. One of those
        // read as text is worse than an honest failure, and so is text that
        // claims to be packed.
        for coding in ["zstd", "deflate", "br, gzip", "br"] {
            let response = format!(
                "HTTP/1.1 200 OK\r\nContent-Encoding: {coding}\r\nContent-Length: 3\r\n\r\nabc"
            );
            assert_eq!(
                split_response(response.as_bytes(), CEILING),
                Err(TaskError::Unreachable),
                "{coding}"
            );
        }
    }

    #[test]
    fn a_reply_that_says_identity_is_the_body_itself() {
        let response =
            b"HTTP/1.1 200 OK\r\nContent-Encoding: identity\r\nContent-Length: 3\r\n\r\nabc";
        assert_eq!(
            split_response(response, CEILING),
            Ok(Response::Body(Cow::Borrowed(b"abc")))
        );
    }

    #[test]
    fn a_compressed_reply_is_measured_after_it_expands_and_not_before() {
        // Two hundred kilobytes of one letter is a few hundred bytes on the
        // wire. The ceiling the task declared is about what the reader holds.
        let body = gzipped(&vec![b'a'; 200_000]);
        let mut response = format!(
            "HTTP/1.1 200 OK\r\nContent-Encoding: gzip\r\nContent-Length: {}\r\n\r\n",
            body.len()
        )
        .into_bytes();
        response.extend_from_slice(&body);
        assert!(body.len() < CEILING as usize, "the wire body was not small");
        assert_eq!(split_response(&response, CEILING), Err(TaskError::TooLarge));
    }

    #[test]
    fn a_chunked_body_is_reassembled() {
        // Exactly the framing api.openai.com uses over HTTP/1.1. Without this
        // the caller is handed `1a\r\n{"choices"...` and reports a perfectly
        // good reply as unreadable.
        let response = b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n\
            17\r\n{\"choices\":[{\"message\":\r\n\
            12\r\n{\"content\":\"h\"}}]}\r\n\
            0\r\n\r\n";
        assert_eq!(
            split_response(response, CEILING),
            Ok(Response::Body(Cow::Owned(
                br#"{"choices":[{"message":{"content":"h"}}]}"#.to_vec()
            )))
        );
    }

    #[test]
    fn a_chunk_extension_is_not_part_of_the_length() {
        let response =
            b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n5;a=b\r\nhello\r\n0\r\n\r\n";
        assert_eq!(
            split_response(response, CEILING),
            Ok(Response::Body(Cow::Owned(b"hello".to_vec())))
        );
    }

    #[test]
    fn a_body_that_ends_mid_chunk_is_a_failure_rather_than_a_short_answer() {
        // Returning what arrived would present half a book, or half a reply,
        // as the whole of it.
        let response = b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n10\r\nshort";
        assert_eq!(
            split_response(response, CEILING),
            Err(TaskError::Unreachable)
        );
    }

    #[test]
    fn a_chunked_body_requires_its_final_header_terminator() {
        let response = b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n5\r\nhello\r\n0\r\n";
        assert_eq!(
            split_response(response, CEILING),
            Err(TaskError::Unreachable)
        );
    }

    #[test]
    fn conflicting_lengths_are_refused() {
        let response = b"HTTP/1.1 200 OK\r\nContent-Length: 5\r\nContent-Length: 4\r\n\r\nhello";
        assert_eq!(
            split_response(response, CEILING),
            Err(TaskError::Unreachable)
        );
    }

    #[test]
    fn transfer_encoding_and_content_length_cannot_disagree() {
        let response = b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\nContent-Length: 5\r\n\r\n5\r\nhello\r\n0\r\n\r\n";
        assert_eq!(
            split_response(response, CEILING),
            Err(TaskError::Unreachable)
        );
    }

    #[test]
    fn a_length_framed_body_must_arrive_whole() {
        let response = b"HTTP/1.1 200 OK\r\nContent-Length: 6\r\n\r\nhello";
        assert_eq!(
            split_response(response, CEILING),
            Err(TaskError::Unreachable)
        );
    }

    #[test]
    fn a_response_taken_apart_in_place_gives_the_body_that_a_copy_of_it_gave() {
        let page = "a page of a book. ".repeat(300);
        let framed = |head: &str, body: &[u8]| {
            let mut response = format!("HTTP/1.1 {head}\r\n\r\n").into_bytes();
            response.extend_from_slice(body);
            response
        };
        let length = page.len();
        let zipped = gzipped(page.as_bytes());
        let smaller = crate::brotli::tests::packed(page.as_bytes(), 22, usize::MAX);
        let chunked = format!("{length:x}\r\n{page}\r\n0\r\n\r\n");
        let responses = [
            framed(
                &format!("200 OK\r\nContent-Length: {length}"),
                page.as_bytes(),
            ),
            framed("206 Partial Content", page.as_bytes()),
            framed("200 OK\r\nContent-Length: 0", b""),
            framed("200 OK\r\nContent-Encoding: identity", page.as_bytes()),
            framed("200 OK\r\nContent-Encoding: gzip", &zipped),
            framed("200 OK\r\nContent-Encoding: br", &smaller),
            framed("200 OK\r\nContent-Encoding: zstd", page.as_bytes()),
            framed(
                "200 OK\r\nContent-Encoding: br\r\nTransfer-Encoding: chunked",
                &[
                    format!("{:x}\r\n", smaller.len()).as_bytes(),
                    &smaller,
                    b"\r\n0\r\n\r\n",
                ]
                .concat(),
            ),
            framed("200 OK\r\nTransfer-Encoding: chunked", chunked.as_bytes()),
            framed("200 OK\r\nTransfer-Encoding: chunked", b"5\r\nshort"),
            framed("200 OK\r\nContent-Length: 9", page.as_bytes()),
            framed("416 Range Not Satisfiable", b"a page nobody asked for"),
            framed("302 Found\r\nLocation: /elsewhere", b"moved"),
            framed("302 Found", b"moved"),
            framed("404 Not Found", b"no"),
            framed("503 Unavailable", b"no"),
            b"not a response".to_vec(),
        ];
        for response in responses {
            for limit in [1 << 20, 100] {
                let copied = split_response(&response, limit).map(|found| match found {
                    Response::Body(body) => super::Taken::Body(body.to_vec()),
                    Response::Redirect(location) => super::Taken::Redirect(location),
                });
                assert_eq!(super::take_response(response.clone(), limit), copied);
            }
        }
    }

    #[test]
    fn a_length_framed_body_is_still_borrowed_rather_than_copied() {
        let response = b"HTTP/1.1 200 OK\r\nContent-Length: 5\r\n\r\nhello";
        assert!(matches!(
            split_response(response, CEILING),
            Ok(Response::Body(Cow::Borrowed(b"hello")))
        ));
    }

    #[test]
    fn a_credential_actually_reaches_the_request() {
        // This existed as `Authorization: ******`, the redaction meant for a
        // log, written into the real request. Every authenticated POST was
        // therefore sent with a placeholder where the key should have been,
        // and nothing on this side could see it: the failure appears as a 401
        // from the far end.
        let address = parse("https://api.anthropic.com/v1/messages").expect("a URL");
        let post_head = head(
            &address,
            &Method::Body {
                method: WriteMethod::Post,
                body: b"{}",
                content_type: "application/json",
                credential: Some(("x-api-key", "not-a-real-key")),
                headers: &[("anthropic-version", "2023-06-01")],
            },
            1024,
        );
        assert!(
            post_head.contains("x-api-key: not-a-real-key\r\n"),
            "{post_head}"
        );
        assert!(
            post_head.contains("anthropic-version: 2023-06-01\r\n"),
            "{post_head}"
        );
        assert!(!post_head.contains('*'), "{post_head}");
        assert!(post_head.contains("Content-Length: 2\r\n"), "{post_head}");

        let fetch_head = head(
            &address,
            &Method::Get {
                offset: None,
                credential: Some(("x-api-key", "not-a-real-key")),
                headers: &[("anthropic-version", "2023-06-01")],
                streaming: false,
            },
            1024,
        );
        assert!(
            fetch_head.contains("x-api-key: not-a-real-key\r\n"),
            "{fetch_head}"
        );
        assert!(
            fetch_head.contains("anthropic-version: 2023-06-01\r\n"),
            "{fetch_head}"
        );
    }

    #[test]
    fn a_bearer_credential_is_spelled_the_usual_way() {
        let address = parse("https://openrouter.ai/api/v1/chat").expect("a URL");
        let head = head(
            &address,
            &Method::Body {
                method: WriteMethod::Post,
                body: b"{}",
                content_type: "application/json",
                credential: Some(("Authorization", "Bearer sk-or-secret")),
                headers: &[],
            },
            1024,
        );
        assert!(
            head.contains("Authorization: Bearer sk-or-secret\r\n"),
            "{head}"
        );
    }

    #[test]
    fn a_header_that_could_forge_another_one_is_refused() {
        for headers in [
            &[("x-note", "one\r\nAuthorization: Bearer stolen")][..],
            &[("Host: attacker.invalid", "anything")][..],
            &[(" Host", "attacker.invalid")][..],
        ] {
            let refused = post(
                "https://example.invalid/",
                b"{}",
                "application/json",
                None,
                headers,
                1024,
            );
            assert_eq!(refused, Err(TaskError::Denied));
        }
    }
}

#[cfg(test)]
mod addressed_page_tests {
    use super::{addressed_page, Fetched, TaskError};

    #[test]
    fn a_response_cannot_supply_its_own_origin_or_exceed_the_cap() {
        let page = Fetched {
            address: "https://example.org/".into(),
            body: b"\0Cobalt-URL https://other.example/\ntext".to_vec(),
        };
        let framed = addressed_page(page.clone(), 100).unwrap();
        assert!(framed.starts_with(b"\0Cobalt-URL https://example.org/\n\0Cobalt-URL"));
        let cut = addressed_page(page, 48).unwrap();
        assert_eq!(cut.len(), 48);
        assert!(cut.starts_with(b"\0Cobalt-URL https://example.org/\n"));
    }

    #[test]
    fn a_page_that_filled_its_whole_range_opens_cut_short_with_its_address_in_front() {
        let limit = 2 * 1024 * 1024;
        let page = Fetched {
            address: "https://example.org/book.html".into(),
            body: vec![b'a'; limit],
        };
        let framed = addressed_page(page, u32::try_from(limit).unwrap()).unwrap();
        let prefix = b"\0Cobalt-URL https://example.org/book.html\n";
        assert_eq!(framed.len(), limit);
        assert!(framed.starts_with(prefix));
        assert!(framed[prefix.len()..].iter().all(|&byte| byte == b'a'));
    }

    #[test]
    fn a_cap_too_small_for_the_address_itself_is_still_refused() {
        let page = Fetched {
            address: "https://example.org/".into(),
            body: b"text".to_vec(),
        };
        assert_eq!(addressed_page(page, 20), Err(TaskError::TooLarge));
    }
}
