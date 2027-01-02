//! One HTTP exchange, sent as the application wrote it and handed back
//! exactly as it was.
//!
//! Every other way through the transport answers with a body alone: redirects
//! are followed, refusals become a [`TaskError`], and the response's headers
//! are gone. That is right for an application that wants a document, and
//! wrong for a browser. A sign-in is a chain of redirects that each set a
//! cookie, and a page's script is entitled to the status and the headers its
//! server sent.
//!
//! The request travels in the body of an ordinary `Post`, because the headers
//! of a task are too few and too short for one: a task carries eight of 256
//! bytes, and a single session cookie can be several thousand. So the protocol
//! is unchanged, and the method, which a task has no room for either, comes
//! along:
//!
//! ```text
//! \0Cobalt-Request GET
//! accept: text/html
//! cookie: seen=1; shade=grey
//!
//! ```
//!
//! The answer travels as ordinary task bytes:
//!
//! ```text
//! \0Cobalt-Exchange 302 https://example.org/sign-in
//! location: /home
//! set-cookie: seen=1
//! set-cookie: shade=grey
//!
//! the body
//! ```
//!
//! Every answer to a framed request is framed. A server that writes a frame
//! into its own body therefore only ever writes it behind the real one, and
//! what is read as the status, the address and the headers is always what the
//! runtime saw.
//!
//! The answer is cut where it no longer fits what the application asked for,
//! unless it said that it wants a long one whole. Then one that does not fit is
//! refused, because half a script does nothing.

//!
//! # What signs somebody in to a site
//!
//! `authorization` cannot be a header of a frame. Every key an application
//! uses is installed by the owner, bound to the hosts it is for, and put on by
//! the runtime, so an application that could write that header itself would be
//! a way around all of it. A browser needs it nevertheless. One kind of site
//! asks for a name and a password with a 401 that says `Basic`, and the
//! scripts of many others keep a token and send it with each request, which is
//! to them what a cookie is to the rest. Both are typed into or made up in the
//! browser, so they cannot be kept from it. What can be kept is where they go.
//! A frame carries them in a line of its own in front of the headers, together
//! with the one host and port that they are for:
//!
//! ```text
//! \0Cobalt-Request GET
//! x-cobalt-sign-in: example.org:443 Basic bmFtZTpwYXNz
//! accept: text/html
//!
//! ```
//!
//! The runtime sends it only there, so a browser that follows a redirect and
//! forgets to leave it out is refused instead of giving a password to somebody
//! else. It is only taken from the browser, no key that the owner has installed
//! is ever sent this way, and nothing here keeps it.
//!
//! # How a request went
//!
//! A frame may also ask when each step of the request was taken, with a line
//! `:way` in front of its headers. Then the answer has such a line too, right
//! behind the first: see [`crate::Told`]. An application asks only where the
//! runtime has said that it knows the word.

use super::{
    expanded, has_origin, unwrapped, way, Coding, TaskError, Told, Upload, MAX_HEADER_BYTES,
    MAX_RESPONSE_HEADERS,
};
use std::borrow::Cow;
use std::fmt;
use std::time::{Instant, SystemTime};

/// The `content_type` of a `Post` whose body is a framed request.
///
/// It never reaches a server: what is sent as `Content-Type` is the frame's.
/// It is fixed so that a body meant for a site can never be taken for a
/// request that nobody asked for.
pub const REQUEST_TYPE: &str = "application/x-cobalt-request";

/// The most headers a framed request may carry.
pub const MAX_REQUEST_HEADERS: usize = 64;
/// The longest the front of a framed request may be, up to its body. Servers
/// commonly refuse a longer one themselves.
pub const MAX_REQUEST_HEAD: usize = 16 * 1024;
/// The longest one value may be. A whole `Cookie` line is one value.
pub const MAX_REQUEST_VALUE: usize = 8 * 1024;

/// What stands in front of a name and password in a frame.
const SIGNED_IN: &str = "x-cobalt-sign-in: ";
/// The longest a name and a password may be together, before they are encoded.
const MAX_SIGN_IN: usize = 4 * 1024;
const _: () = assert!("Basic ".len() + MAX_SIGN_IN.div_ceil(3) * 4 <= MAX_REQUEST_VALUE);

const ASKED: &str = "\0Cobalt-Request ";
const ANSWERED: &[u8] = b"\0Cobalt-Exchange ";

/// The longest address a frame carries: the longest that can be asked for.
const MAX_ADDRESS: usize = kobo_protocol::MAX_TASK_URL_LEN;

/// Headers a framed request may not set.
///
/// The runtime writes the first group itself. The second decides, together
/// with it, where a request ends and who it is meant for: two servers behind
/// one address that read them differently can be made to see a second request
/// in the body of the first. `authorization` belongs to the runtime because
/// an application never holds a credential: see [`SignIn`] for those that
/// belong to a site in a browser.
const OWNED: &[&str] = &[
    "host",
    "connection",
    "content-length",
    "transfer-encoding",
    "accept-encoding",
    "authorization",
    "te",
    "trailer",
    "upgrade",
    "expect",
    "keep-alive",
    "http2-settings",
];

/// What a framed request may do to the address it is sent to.
///
/// `CONNECT` and `TRACE` are missing on purpose. The first asks for a tunnel,
/// and the second for a copy of the request, cookies included.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Verb {
    Get,
    Head,
    Post,
    Options,
    Put,
    Patch,
    Delete,
}

impl Verb {
    /// Reads a method spelled exactly as it is sent. Methods are case
    /// sensitive, and a server is free to treat `get` as something else.
    #[must_use]
    pub fn parse(text: &str) -> Option<Self> {
        Some(match text {
            "GET" => Self::Get,
            "HEAD" => Self::Head,
            "POST" => Self::Post,
            "OPTIONS" => Self::Options,
            "PUT" => Self::Put,
            "PATCH" => Self::Patch,
            "DELETE" => Self::Delete,
            _ => return None,
        })
    }

    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Get => "GET",
            Self::Head => "HEAD",
            Self::Post => "POST",
            Self::Options => "OPTIONS",
            Self::Put => "PUT",
            Self::Patch => "PATCH",
            Self::Delete => "DELETE",
        }
    }

    /// Whether asking twice is the same as asking once, so that a request may
    /// go out again when the kept connection it was written to turns out to
    /// have been closed. `PUT` and `DELETE` are often called repeatable too,
    /// but a second one can undo what somebody else did in between.
    #[must_use]
    pub const fn repeats(self) -> bool {
        matches!(self, Self::Get | Self::Head | Self::Options)
    }

    /// Whether a request with no body still says so. A server may refuse a
    /// `POST` that does not name its length, and be puzzled by a `GET` that
    /// does.
    pub(crate) const fn always_has_length(self) -> bool {
        matches!(self, Self::Post | Self::Put | Self::Patch)
    }
}

/// A framed request: what [`Asking::framed`] writes and [`Asking::parse`]
/// reads, with the same rules on both sides.
#[derive(Clone, Eq, PartialEq)]
pub struct Asking<'a> {
    pub verb: Verb,
    /// Names and values in the order they are sent. No name comes twice, and
    /// `Content-Type` is one of them when the body needs it.
    pub headers: Vec<(&'a str, &'a str)>,
    pub body: &'a str,
}

/// Written by hand so that a stray `{:?}` in a log, or in the message of a
/// failed assertion, cannot print somebody's session.
impl std::fmt::Debug for Asking<'_> {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("Asking")
            .field("verb", &self.verb)
            .field("headers", &self.headers.len())
            .field("body", &self.body.len())
            .finish()
    }
}

impl<'a> Asking<'a> {
    /// Reads a framed request, or `None` when anything about it is not as it
    /// must be. Nothing is mended or left out: a request that lost a header
    /// on the way fails at the far end, where nobody can tell why.
    #[must_use]
    pub fn parse(framed: &'a str) -> Option<Self> {
        let read = Exchange::parse(framed)?;
        // Whoever reads only what was asked must not lose what was signed.
        read.sign_in.is_none().then_some(read.asking)
    }

    fn read(framed: &'a str) -> Option<(Self, Option<SignedIn<'a>>, bool)> {
        let mut rest = framed.strip_prefix(ASKED)?;
        let mut next = || {
            let (line, after) = rest.split_once('\n')?;
            rest = after;
            Some(line)
        };
        let verb = Verb::parse(next()?)?;
        let mut headers = Vec::new();
        let mut line = next()?;
        let sign_in = match line.strip_prefix(SIGNED_IN) {
            Some(signed) => {
                line = next()?;
                Some(SignedIn::parse(signed)?)
            }
            None => None,
        };
        let is_timed = line == way::WANTED;
        if is_timed {
            line = next()?;
        }
        loop {
            if line.is_empty() {
                break;
            }
            if headers.len() == MAX_REQUEST_HEADERS {
                return None;
            }
            headers.push(line.split_once(": ")?);
            line = next()?;
        }
        let asking = Self {
            verb,
            headers,
            body: rest,
        };
        (framed.len() - rest.len() <= MAX_REQUEST_HEAD && asking.is_allowed())
            .then_some((asking, sign_in, is_timed))
    }

    /// Writes the body of the `Post` that asks for this, or `None` when the
    /// runtime would refuse it.
    #[must_use]
    pub fn framed(&self) -> Option<String> {
        self.written(None, false)
    }

    /// The same, with what signs its owner in to the site it goes to. The
    /// runtime takes such a frame only from the browser, and only where it has
    /// offered to.
    #[must_use]
    pub fn framed_as(&self, sign_in: &SignIn) -> Option<String> {
        self.written(Some(sign_in), false)
    }

    /// The same as either, and asks how the request went, which
    /// [`Exchanged::told`] reads from the answer. A runtime that has not
    /// offered that refuses such a frame.
    #[must_use]
    pub fn framed_with_way(&self, sign_in: Option<&SignIn>) -> Option<String> {
        self.written(sign_in, true)
    }

    fn written(&self, sign_in: Option<&SignIn>, is_timed: bool) -> Option<String> {
        if !self.is_allowed() {
            return None;
        }
        let mut framed = format!("{ASKED}{}\n", self.verb.as_str());
        if let Some(sign_in) = sign_in {
            framed.extend([SIGNED_IN, &sign_in.origin, " ", &sign_in.value, "\n"]);
        }
        if is_timed {
            framed.extend([way::WANTED, "\n"]);
        }
        for (name, value) in &self.headers {
            framed.extend([*name, ": ", *value, "\n"]);
        }
        framed.push('\n');
        if framed.len() > MAX_REQUEST_HEAD {
            return None;
        }
        framed.push_str(self.body);
        Some(framed)
    }

    /// Whether the application says itself what it is.
    pub(crate) fn names_the_client(&self) -> bool {
        self.headers
            .iter()
            .any(|(name, _)| name.eq_ignore_ascii_case("user-agent"))
    }

    /// Whether it asks for a part of a file only.
    pub(crate) fn wants_a_part(&self) -> bool {
        self.headers.iter().any(|(name, _)| is_range(name))
    }

    fn is_allowed(&self) -> bool {
        // A body behind a request that has none is how one request is made to
        // look like two.
        let bodyless = matches!(self.verb, Verb::Get | Verb::Head);
        self.headers.len() <= MAX_REQUEST_HEADERS
            && (self.body.is_empty() || !bodyless)
            && self.headers.iter().enumerate().all(|(at, (name, value))| {
                (is_theirs(name) && (!is_range(name) || self.verb == Verb::Get && is_plain(value)))
                    && value.len() <= MAX_REQUEST_VALUE
                    && value.parse::<http::HeaderValue>().is_ok()
                    // Two lines of one name are read as the first, the last or
                    // both, and not by every server alike.
                    && !self.headers[..at]
                        .iter()
                        .any(|(earlier, _)| earlier.eq_ignore_ascii_case(name))
            })
    }
}

/// What signs the owner in to one site: a name and a password that they have
/// typed for it, or a token that a page of the site has.
///
/// It belongs to one host and port from the moment it is made, and the runtime
/// sends it to no other. Whoever has it keeps it in memory for as long as the
/// owner stays there, and nowhere else.
#[derive(Clone, Eq, PartialEq)]
pub struct SignIn {
    /// Host and port, always both.
    origin: String,
    /// The whole value of `Authorization`.
    value: String,
}

impl SignIn {
    /// For a site that asks with a 401 and `WWW-Authenticate: Basic`.
    ///
    /// `None` when the address is not `https`, when the name holds a colon,
    /// which would become part of the password, when either holds a control
    /// character, or when both together are too long.
    #[must_use]
    pub fn basic(url: &str, name: &str, password: &str) -> Option<Self> {
        let is_odd = |text: &str| text.chars().any(char::is_control);
        if name.contains(':')
            || is_odd(name)
            || is_odd(password)
            || name.len() + password.len() >= MAX_SIGN_IN
        {
            return None;
        }
        let pair = base64(format!("{name}:{password}").as_bytes());
        Self::of_page(url, &format!("Basic {pair}"))
    }

    /// The `Authorization` that a page has written for this address itself.
    ///
    /// `None` when the address is not `https`, and when it could not be the
    /// value of a header.
    #[must_use]
    pub fn of_page(url: &str, value: &str) -> Option<Self> {
        let address = super::parse(url).ok()?;
        is_value(value).then(|| Self {
            origin: format!("{}:{}", address.host.to_ascii_lowercase(), address.port),
            value: value.to_owned(),
        })
    }

    /// Whether it may be sent to this address.
    #[must_use]
    pub fn is_for(&self, url: &str) -> bool {
        SignedIn {
            origin: &self.origin,
            value: &self.value,
        }
        .is_for(url)
    }
}

/// None of it is for a log.
impl fmt::Debug for SignIn {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(formatter, "SignIn({})", self.origin)
    }
}

/// [`SignIn`] as it was read from a frame.
#[derive(Clone, Copy, Eq, PartialEq)]
pub(crate) struct SignedIn<'a> {
    origin: &'a str,
    pub(crate) value: &'a str,
}

fn is_value(value: &str) -> bool {
    !value.is_empty()
        && value.trim() == value
        && value.len() <= MAX_REQUEST_VALUE
        && value.parse::<http::HeaderValue>().is_ok()
}

impl<'a> SignedIn<'a> {
    fn parse(line: &'a str) -> Option<Self> {
        let (origin, value) = line.split_once(' ')?;
        is_value(value).then_some(Self { origin, value })
    }

    fn is_for(&self, url: &str) -> bool {
        self.origin
            .rsplit_once(':')
            .and_then(|(host, port)| Some((host, port.parse().ok()?)))
            .is_some_and(|(host, port)| has_origin(url, host, port))
    }
}

/// Standard base64, for credentials and for the greeting of a WebSocket.
///
/// Written out rather than taken from a crate, as in the policy: a dependency
/// that can see secrets is a dependency worth not having.
pub(crate) fn base64(bytes: &[u8]) -> String {
    const LETTERS: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut text = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for group in bytes.chunks(3) {
        let mut four = [0; 4];
        four[1..=group.len()].copy_from_slice(group);
        let bits = u32::from_be_bytes(four);
        for at in 0..4 {
            text.push(if at <= group.len() {
                char::from(LETTERS[(bits >> (18 - 6 * at)) as usize & 63])
            } else {
                '='
            });
        }
    }
    text
}

/// What a framed request comes with that is not text in the frame.
pub(crate) enum Sending<'a> {
    /// The text behind the request in its frame.
    Text,
    Bytes(Vec<u8>),
    /// It arrives while it is sent.
    Coming(&'a Upload),
}

/// Looks at the head of an answer, as it is written in HTTP/1.1, and says
/// whether the body is wanted.
pub type Wanted = fn(head: &[u8]) -> bool;

type Listener<'a> = &'a dyn Fn(&[u8]) -> Result<(), TaskError>;

/// A framed request with everything that belongs to it.
pub struct Exchange<'a> {
    pub asking: Asking<'a>,
    pub(crate) sign_in: Option<SignedIn<'a>>,
    pub(crate) body: Sending<'a>,
    pub(crate) wanted: Option<Wanted>,
    /// Told of the answer as far as it is here, each time more of it is.
    pub(crate) hears: Option<Listener<'a>>,
    /// Where it is noted how it went, if the application has asked for that.
    pub(crate) way: Option<way::Notes>,
}

/// By hand for the same reason as that of [`Asking`].
impl fmt::Debug for Exchange<'_> {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("Exchange")
            .field("asking", &self.asking)
            .field("signs_in", &self.sign_in.is_some())
            .finish_non_exhaustive()
    }
}

impl<'a> From<Asking<'a>> for Exchange<'a> {
    fn from(asking: Asking<'a>) -> Self {
        Self {
            asking,
            sign_in: None,
            body: Sending::Text,
            wanted: None,
            hears: None,
            way: None,
        }
    }
}

impl<'a> Exchange<'a> {
    /// Reads a framed request as [`Asking::parse`] does, and also one that
    /// says who the owner is.
    #[must_use]
    pub fn parse(framed: &'a str) -> Option<Self> {
        let (asking, sign_in, is_timed) = Asking::read(framed)?;
        Some(Self {
            sign_in,
            way: is_timed.then(way::Notes::default),
            ..Self::from(asking)
        })
    }

    /// Whether it carries a name and a password.
    #[must_use]
    pub fn signs_in(&self) -> bool {
        self.sign_in.is_some()
    }

    /// Whether it may go to this address. One that signs in may only go to
    /// the site that was signed in to.
    #[must_use]
    pub fn may_go_to(&self, url: &str) -> bool {
        self.sign_in.is_none_or(|sign_in| sign_in.is_for(url))
    }

    /// Takes bytes that need not be text as the body. `None` when there is a
    /// body already, or none is allowed.
    #[must_use]
    pub fn with_bytes(self, body: Vec<u8>) -> Option<Self> {
        self.with(Sending::Bytes(body))
    }

    /// Asks `wanted` as soon as the head of the answer is there. One whose body
    /// is not is [`TaskError::TooLarge`], and nothing more of it is read.
    #[must_use]
    pub fn if_wanted(self, wanted: Wanted) -> Self {
        Self {
            wanted: Some(wanted),
            ..self
        }
    }

    /// Takes a body that arrives while it is sent, with the same rules.
    #[must_use]
    pub fn with_upload(self, body: &'a Upload) -> Option<Self> {
        self.with(Sending::Coming(body))
    }

    fn with(self, body: Sending<'a>) -> Option<Self> {
        let is_free = self.asking.body.is_empty()
            && matches!(self.body, Sending::Text)
            && !matches!(self.asking.verb, Verb::Get | Verb::Head);
        is_free.then_some(Self { body, ..self })
    }

    /// Whether this may go out a second time. A body that was sent as it came
    /// is gone.
    pub(crate) fn repeats(&self) -> bool {
        self.asking.verb.repeats() && !matches!(self.body, Sending::Coming(_))
    }

    /// The body, if all of it is here and there is one.
    pub(crate) fn bytes(&self) -> Option<&[u8]> {
        let bytes = match &self.body {
            Sending::Text => self.asking.body.as_bytes(),
            Sending::Bytes(bytes) => bytes,
            Sending::Coming(_) => &[],
        };
        Some(bytes).filter(|bytes| !bytes.is_empty())
    }

    pub(crate) fn upload(&self) -> Option<&'a Upload> {
        match self.body {
            Sending::Coming(upload) => Some(upload),
            Sending::Text | Sending::Bytes(_) => None,
        }
    }

    /// What is said of the length of the body, if anything is.
    pub(crate) fn length(&self) -> Option<usize> {
        let length = match self.upload() {
            Some(upload) => upload.length() as usize,
            None => self.bytes().map_or(0, <[u8]>::len),
        };
        (length > 0 || self.asking.verb.always_has_length()).then_some(length)
    }
}

fn is_range(name: &str) -> bool {
    name.eq_ignore_ascii_case("range")
}
/// Whether this asks for one stretch of a file: `bytes=0-99`, `bytes=100-` or
/// the last ones with `bytes=-100`. Several at once come back in a form that
/// nobody here reads.
fn is_plain(range: &str) -> bool {
    let digits = |s: &str| s.len() < 19 && s.bytes().all(|b| b.is_ascii_digit());
    let stretch = range.strip_prefix("bytes=").and_then(|r| r.split_once('-'));
    stretch.is_some_and(|(from, to)| digits(from) && digits(to) && from.len() + to.len() > 0)
}
/// Whether a framed request may set this header.
fn is_theirs(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    name.len() <= kobo_protocol::MAX_HEADER_NAME
        && name.parse::<http::HeaderName>().is_ok()
        && !lower.starts_with("proxy-")
        && !lower.starts_with("x-cobalt-")
        && !OWNED.contains(&lower.as_str())
}

/// A framed answer, read back without copying any of it.
#[derive(Clone, Eq, PartialEq)]
pub struct Exchanged<'a> {
    pub status: u16,
    /// The address that was asked. No redirect was followed to get here.
    pub address: &'a str,
    /// Names and values in the order the server sent them. A value is bytes
    /// because servers do send ones that are not UTF-8.
    ///
    /// These describe the response as it travelled. The body has already been
    /// put together and unpacked, so `content-length`, `transfer-encoding`
    /// and `content-encoding` no longer apply to it.
    pub headers: Vec<(&'a str, &'a [u8])>,
    pub body: &'a [u8],
}

/// By hand for the same reason as that of [`Asking`].
impl std::fmt::Debug for Exchanged<'_> {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("Exchanged")
            .field("status", &self.status)
            .field("headers", &self.headers.len())
            .field("body", &self.body.len())
            .finish_non_exhaustive()
    }
}

impl<'a> Exchanged<'a> {
    /// Reads a framed answer, or `None` for anything that is not a whole one.
    ///
    /// Only for the answer to a framed request. The bytes of any other answer
    /// belong to the server, which could have written a frame.
    #[must_use]
    pub fn parse(bytes: &'a [u8]) -> Option<Self> {
        let (first, rest) = line(bytes.strip_prefix(ANSWERED)?)?;
        let (_, mut rest) = way::split(rest);
        let (status, address) = std::str::from_utf8(first).ok()?.split_once(' ')?;
        if status.len() != 3 || !status.bytes().all(|byte| byte.is_ascii_digit()) {
            return None;
        }
        let status = status
            .parse()
            .ok()
            .filter(|status| is_final(*status) || *status == SWITCHED)?;
        if !is_address(address) {
            return None;
        }
        let mut headers = Vec::new();
        loop {
            let (field, after) = line(rest)?;
            rest = after;
            if field.is_empty() {
                break;
            }
            let colon = field.iter().position(|&byte| byte == b':')?;
            let name = std::str::from_utf8(&field[..colon]).ok()?;
            let value = field[colon + 1..].strip_prefix(b" ")?;
            if headers.len() == MAX_RESPONSE_HEADERS || !is_field(name, value) {
                return None;
            }
            headers.push((name, value));
        }
        Some(Self {
            status,
            address,
            headers,
            body: rest,
        })
    }

    /// How the request went whose answer this is, if it has asked for that and
    /// the runtime knows. `sent` is when it was given to the runtime: whatever
    /// seems to have happened before that is not believed.
    ///
    /// Only for the answer to a framed request, as [`Self::parse`] is.
    #[must_use]
    pub fn told(bytes: &[u8], sent: Instant) -> Option<Told> {
        let (_, rest) = line(bytes.strip_prefix(ANSWERED)?)?;
        way::read(way::split(rest).0?, sent, Instant::now(), SystemTime::now())
    }

    /// Every value sent under `name`, in order. `Set-Cookie` is the header
    /// that must be read this way: its lines cannot be joined into one.
    pub fn all<'n>(&'n self, name: &'n str) -> impl Iterator<Item = &'a [u8]> + 'n {
        self.headers
            .iter()
            .filter(move |header| header.0.eq_ignore_ascii_case(name))
            .map(|header| header.1)
    }

    /// The first value sent under `name`.
    #[must_use]
    pub fn header(&self, name: &str) -> Option<&'a [u8]> {
        self.all(name).next()
    }
}

/// Splits after the first line feed, which is not part of either side.
fn line(bytes: &[u8]) -> Option<(&[u8], &[u8])> {
    let end = bytes.iter().position(|&byte| byte == b'\n')?;
    Some((&bytes[..end], &bytes[end + 1..]))
}

/// The status of the one answer after which the connection goes on, as another
/// thing. Only a WebSocket that was opened is answered with it.
pub(crate) const SWITCHED: u16 = 101;

/// Whether a status ends an exchange. A 1xx only announces an answer.
fn is_final(status: u16) -> bool {
    (200..=599).contains(&status)
}

fn is_address(address: &str) -> bool {
    address.starts_with("https://")
        && address.len() <= MAX_ADDRESS
        && !address.bytes().any(|byte| byte.is_ascii_control())
}

/// Whether a header fits on one line of the frame and cannot start another.
fn is_field(name: &str, value: &[u8]) -> bool {
    name.parse::<http::HeaderName>().is_ok()
        && !value.iter().any(|byte| matches!(byte, b'\r' | b'\n' | 0))
}

/// Everything of a framed answer that stands before the body.
pub(crate) fn front(
    status: u16,
    address: &str,
    headers: &[httparse::Header<'_>],
) -> Result<Vec<u8>, TaskError> {
    if !is_final(status) {
        return Err(TaskError::Unreachable);
    }
    any_front(status, address, headers)
}

/// The same for the answer to a WebSocket's greeting, which has no body, and
/// which may say that the connection goes on.
pub(crate) fn greeted(
    status: u16,
    address: &str,
    headers: &[httparse::Header<'_>],
) -> Result<Vec<u8>, TaskError> {
    if status == SWITCHED {
        any_front(status, address, headers)
    } else {
        front(status, address, headers)
    }
}

fn any_front(
    status: u16,
    address: &str,
    headers: &[httparse::Header<'_>],
) -> Result<Vec<u8>, TaskError> {
    if headers.iter().any(|h| !is_field(h.name, h.value)) {
        return Err(TaskError::Unreachable);
    }
    if !is_address(address) {
        return Err(TaskError::TooLarge);
    }
    let mut front = ANSWERED.to_vec();
    front.extend_from_slice(format!("{status} {address}\n").as_bytes());
    for header in headers {
        front.extend_from_slice(header.name.as_bytes());
        front.extend_from_slice(b": ");
        front.extend_from_slice(header.value);
        front.push(b'\n');
    }
    front.push(b'\n');
    Ok(front)
}

/// Turns the raw response to `verb` into a framed answer, at most `limit`
/// bytes long.
///
/// The front takes its room from the end of the body, as the address in front
/// of a page does: a body within a front's length of the cap gives up its last
/// bytes rather than failing altogether. A front that does not fit by itself
/// is refused, because half a list of cookies is not one to act on. So is a
/// body that does not fit when all of it is wanted.
///
/// `way` is where it was noted how the request went, for one that has asked.
///
/// The body is moved inside the memory it arrived in whenever it needed no
/// unpacking, so that a picture of several megabytes is not held twice.
pub(crate) fn frame(
    mut response: Vec<u8>,
    verb: Verb,
    address: &str,
    limit: u32,
    whole: bool,
    way: Option<&way::Notes>,
) -> Result<Vec<u8>, TaskError> {
    let (mut front, head_end, unpacked) = {
        let mut headers = [httparse::EMPTY_HEADER; MAX_RESPONSE_HEADERS];
        let mut parsed = httparse::Response::new(&mut headers);
        let head_end = match parsed.parse(&response) {
            Ok(httparse::Status::Complete(end)) if end <= MAX_HEADER_BYTES => end,
            _ => return Err(TaskError::Unreachable),
        };
        let status = parsed.code.ok_or(TaskError::Unreachable)?;
        let front = front(status, address, parsed.headers)?;
        let sent = &response[head_end..];
        let body = match status {
            // None of these has a body, though they may name the length of the
            // one they stand for.
            _ if verb == Verb::Head => Cow::Owned(Vec::new()),
            204 | 304 => Cow::Owned(Vec::new()),
            // Nobody is shown what a redirect says under its address. One
            // that cannot be read is no reason to lose the way onward.
            300..=399 => unwrapped(parsed.headers, sent)
                .and_then(|sent| expanded(parsed.headers, sent, limit))
                .unwrap_or(Cow::Owned(Vec::new())),
            _ => {
                let sent = unwrapped(parsed.headers, sent)?;
                if let Some(way) = way {
                    let is_packed = Coding::of(parsed.headers)? != Coding::Identity;
                    way.note(|steps| steps.packed = is_packed.then_some(sent.len()));
                }
                expanded(parsed.headers, sent, limit)?
            }
        };
        if body.len() > limit as usize {
            return Err(TaskError::TooLarge);
        }
        let unpacked = match body {
            Cow::Owned(body) => Some(body),
            Cow::Borrowed(_) => None,
        };
        (front, head_end, unpacked)
    };
    if let Some(way) = way {
        let first = front.iter().position(|&byte| byte == b'\n');
        let at = first.map_or(front.len(), |end| end + 1);
        let told = way.line(Instant::now(), SystemTime::now());
        front.splice(at..at, told.into_bytes());
    }
    let room = (limit as usize)
        .checked_sub(front.len())
        .ok_or(TaskError::TooLarge)?;
    let (mut framed, start) = match unpacked {
        Some(body) => (body, 0),
        None => (std::mem::take(&mut response), head_end),
    };
    if whole && framed.len() > start + room {
        return Err(TaskError::TooLarge);
    }
    framed.truncate(start + room);
    framed.splice(..start, front);
    framed.shrink_to_fit();
    Ok(framed)
}

#[cfg(test)]
mod tests {
    use super::{frame, front, Asking, Exchange, Exchanged, SignIn, Verb};
    use crate::{TaskError, Upload};

    const HERE: &str = "https://example.org/sign-in";
    const LIMIT: u32 = 64 * 1024;

    fn framed(response: &[u8]) -> Result<Vec<u8>, TaskError> {
        frame(response.to_vec(), Verb::Get, HERE, LIMIT, false, None)
    }

    fn asked(rest: &str) -> String {
        format!("\0Cobalt-Request {rest}")
    }

    #[test]
    fn a_body_that_is_wanted_whole_is_refused_rather_than_cut() {
        let response = b"HTTP/1.1 200 OK\r\nContent-Length: 10\r\n\r\n0123456789".to_vec();
        let long = frame(response.clone(), Verb::Get, HERE, LIMIT, true, None).unwrap();
        let fits = u32::try_from(long.len()).unwrap();
        let framed = |limit, whole| frame(response.clone(), Verb::Get, HERE, limit, whole, None);
        assert_eq!(framed(fits, true), Ok(long));
        assert_eq!(framed(fits - 1, true), Err(TaskError::TooLarge));
        let cut = framed(fits - 1, false).unwrap();
        assert_eq!(Exchanged::parse(&cut).unwrap().body, b"012345678");
    }

    #[test]
    fn a_framed_request_reads_back_as_it_was_written() {
        let cookie = format!("session={}", "v".repeat(4000));
        for (verb, name) in [
            (Verb::Get, "GET"),
            (Verb::Head, "HEAD"),
            (Verb::Post, "POST"),
            (Verb::Options, "OPTIONS"),
            (Verb::Put, "PUT"),
            (Verb::Patch, "PATCH"),
            (Verb::Delete, "DELETE"),
        ] {
            let body = match verb {
                Verb::Get | Verb::Head => "",
                _ => "two\n\nlines: \0Cobalt-Request GET\n",
            };
            let asking = Asking {
                verb,
                headers: vec![("Cookie", &cookie), ("Origin", "https://example.org")],
                body,
            };
            let text = asking.framed().unwrap();
            assert!(text.starts_with(&asked(&format!("{name}\nCookie: session="))));
            assert!(Asking::parse(&text) == Some(asking));
        }
    }

    #[test]
    fn a_name_and_password_go_with_a_request_to_one_site_only() {
        let here = "https://Example.org/private?page=2";
        let sign_in = SignIn::basic(here, "Aladdin", "open sesame").unwrap();
        let asking = Asking {
            verb: Verb::Get,
            headers: vec![("Accept", "text/html")],
            body: "",
        };
        let framed = asking.framed_as(&sign_in).unwrap();
        assert!(
            framed
                == asked(
                    "GET\nx-cobalt-sign-in: example.org:443 Basic QWxhZGRpbjpvcGVuIHNlc2FtZQ==\nAccept: text/html\n\n"
                )
        );
        // Whoever cannot send it does not take the request for another one.
        assert!(Asking::parse(&framed).is_none());
        let read = Exchange::parse(&framed).unwrap();
        assert!(read.signs_in() && read.asking == asking);
        for (url, may) in [
            (here, true),
            ("https://example.org:443/elsewhere", true),
            ("https://example.org:8443/private", false),
            ("https://www.example.org/private", false),
            ("https://example.org.example.net/", false),
            ("http://example.org/private", false),
            ("https://example.org@evil.example/", false),
        ] {
            assert_eq!(read.may_go_to(url), may, "{url}");
            assert_eq!(sign_in.is_for(url), may, "{url}");
        }
        assert!(Exchange::parse(&asking.framed().unwrap())
            .unwrap()
            .may_go_to("https://anywhere.example/"));
        assert_eq!(
            format!("{sign_in:?} {read:?}"),
            "SignIn(example.org:443) Exchange { asking: Asking { verb: Get, headers: 1, body: 0 }, signs_in: true, .. }"
        );
    }

    #[test]
    fn a_request_that_asks_how_it_went_says_so_in_front_of_its_headers() {
        let sign_in = SignIn::of_page("https://a.example/", "Bearer abc").unwrap();
        let asking = Asking {
            verb: Verb::Get,
            headers: vec![("Accept", "*/*")],
            body: "",
        };
        for sign_in in [None, Some(&sign_in)] {
            let framed = asking.framed_with_way(sign_in).unwrap();
            assert!(framed.ends_with("\n:way\nAccept: */*\n\n"));
            let read = Exchange::parse(&framed).unwrap();
            assert!(read.way.is_some() && read.asking == asking);
            assert_eq!(read.signs_in(), sign_in.is_some());
        }
        assert!(Exchange::parse(&asking.framed().unwrap())
            .unwrap()
            .way
            .is_none());
        for bad in [
            "GET\n:way\n:way\n\n",
            "GET\nAccept: a\n:way\n\n",
            "GET\n:way 1\n\n",
        ] {
            assert!(Exchange::parse(&asked(bad)).is_none(), "{bad:?}");
        }
    }

    #[test]
    fn how_a_request_went_is_told_apart_from_all_that_a_server_says() {
        let sent = std::time::Instant::now();
        let response = b"HTTP/1.1 200 OK\r\nway: at=1\r\nContent-Length: 2\r\n\r\nhi";
        let notes = crate::way::Notes::default();
        notes.note(|steps| {
            (steps.asked, steps.speaks) = (Some(std::time::Instant::now()), Some("http/1.1"));
        });
        let timed = frame(
            response.to_vec(),
            Verb::Get,
            HERE,
            LIMIT,
            false,
            Some(&notes),
        )
        .unwrap();
        let told = Exchanged::told(&timed, sent).unwrap();
        assert!(told.asked.is_some_and(|at| at >= sent));
        assert_eq!(
            (told.speaks, told.line, told.packed),
            (Some("http/1.1"), None, None)
        );
        // Whoever reads the answer finds the same in it as without that.
        let plain = framed(response).unwrap();
        assert!(Exchanged::parse(&timed) == Exchanged::parse(&plain));
        assert!(Exchanged::parse(&timed).is_some_and(|read| read.headers.len() == 2));
        assert_eq!(Exchanged::told(&plain, sent), None);
        // And no server can say it in the place of the runtime.
        assert!(framed(b"HTTP/1.1 200 OK\r\n:way at=1: 2\r\n\r\n").is_err());
    }

    #[test]
    fn a_sign_in_that_is_not_one_value_for_one_address_is_refused() {
        for (name, password) in [
            ("a:b", "c"),
            ("a\nb", "c"),
            ("a", "b\r\nCookie: c"),
            ("a", &"b".repeat(4096)),
        ] {
            assert!(SignIn::basic("https://a.example/", name, password).is_none());
        }
        assert!(SignIn::basic("http://a.example/", "a", "b").is_none());
        assert!(SignIn::basic("https://a.example/", "", "").is_some());
        assert!(SignIn::of_page("https://a.example/", "Bearer a.b-c_d").is_some());
        for value in [
            "",
            " Bearer a",
            "Bearer a\r\nCookie: c",
            "Bearer a\nCookie: c",
        ] {
            assert!(SignIn::of_page("https://a.example/", value).is_none());
        }
        assert!(SignIn::of_page("http://a.example/", "Bearer a").is_none());
        for line in [
            "x-cobalt-sign-in: a.example:443",
            "x-cobalt-sign-in: a.example:443 ",
            "x-cobalt-sign-in: a.example:443  Bearer abc",
            "x-cobalt-sign-in: a.example:443 a\rb",
            "x-cobalt-sign-in: a.example:443 YTpi\nx-cobalt-sign-in: a.example:443 YTpi",
            "accept: a\nx-cobalt-sign-in: a.example:443 YTpi",
            "Authorization: Basic YTpi",
        ] {
            assert!(
                Exchange::parse(&asked(&format!("GET\n{line}\n\n"))).is_none(),
                "{line:?}"
            );
        }
        let odd = asked("GET\nx-cobalt-sign-in: nowhere YTpi\n\n");
        assert!(!Exchange::parse(&odd).unwrap().may_go_to("https://nowhere/"));
    }

    #[test]
    fn a_body_of_bytes_goes_only_where_a_body_may() {
        let ask = |verb, body| {
            Exchange::from(Asking {
                verb,
                headers: Vec::new(),
                body,
            })
        };
        let sent = ask(Verb::Put, "").with_bytes(vec![0, 255]).unwrap();
        assert_eq!(
            (sent.bytes(), sent.length()),
            (Some(&[0, 255][..]), Some(2))
        );
        assert!(sent.with_bytes(vec![1]).is_none());
        assert!(ask(Verb::Get, "").with_bytes(vec![1]).is_none());
        assert!(ask(Verb::Post, "text").with_bytes(vec![1]).is_none());
        assert_eq!(ask(Verb::Post, "").length(), Some(0));
        assert_eq!(ask(Verb::Delete, "").length(), None);
        let upload = Upload::new(9);
        let sent = ask(Verb::Options, "").with_upload(&upload).unwrap();
        assert_eq!((sent.bytes(), sent.length()), (None, Some(9)));
        assert!(!sent.repeats() && ask(Verb::Options, "").repeats());
    }

    #[test]
    fn a_method_outside_the_seven_or_spelled_otherwise_is_refused() {
        for verb in [
            "CONNECT", "TRACE", "TRACK", "get", "Get", "GET ", " GET", "GET /x", "PURGE", "",
            "GET\r",
        ] {
            assert!(
                Asking::parse(&asked(&format!("{verb}\n\n"))).is_none(),
                "{verb:?}"
            );
        }
    }

    #[test]
    fn a_request_head_that_is_not_exactly_one_is_refused() {
        assert!(Asking::parse(&asked("GET\n\n")).is_some());
        for bad in [
            "GET",
            "GET\n",
            "GET\na: b",
            "GET\na: b\n",
            "GET\n\nbody",
            "HEAD\n\nbody",
            "POST\na:b\n\n",
            "POST\nno colon\n\n",
            "POST\n: empty\n\n",
            "POST\na b: c\n\n",
            "POST\n a: b\n\n",
            "POST\na: b\r\n\r\n",
            "POST\na: b\rcookie: c\n\n",
            "POST\na: b\0c\n\n",
            "POST\na: b\x7f\n\n",
            "POST\n\0Cobalt-Request GET\n\n",
            "POST\nCobalt-Request GET\n\n",
        ] {
            assert!(Asking::parse(&asked(bad)).is_none(), "{bad:?}");
        }
        for bad in [
            "",
            "\0",
            "GET\n\n",
            "Cobalt-Request GET\n\n",
            "\0Cobalt-Exchange GET\n\n",
        ] {
            assert!(Asking::parse(bad).is_none(), "{bad:?}");
        }
    }

    #[test]
    fn one_stretch_of_a_file_may_be_asked_for_and_nothing_else_of_the_kind() {
        let is_let = |verb: &str, range: &str| {
            Asking::parse(&asked(&format!("{verb}\nRange: {range}\n\n"))).is_some()
        };
        assert!(is_let("GET", "bytes=0-99") && is_let("GET", "bytes=100-"));
        assert!(is_let("GET", "bytes=-5"));
        assert!(!is_let("POST", "bytes=0-99"));
        for bad in ["bytes=0-1,5-9", "bytes=-", "lines=0-1", "bytes=a-b", "1"] {
            assert!(!is_let("GET", bad), "{bad}");
        }
    }

    #[test]
    fn headers_that_move_the_end_of_a_request_or_belong_to_the_runtime_are_refused() {
        for name in [
            "Host",
            "Connection",
            "Content-Length",
            "Transfer-Encoding",
            "Accept-Encoding",
            "Authorization",
            "TE",
            "Trailer",
            "Upgrade",
            "Expect",
            "Keep-Alive",
            "HTTP2-Settings",
            "Proxy-Authorization",
            "proxy-connection",
            "X-Cobalt-Exchange",
            "x-cobalt-final-url",
        ] {
            for name in [name.to_owned(), name.to_lowercase(), name.to_uppercase()] {
                assert!(
                    Asking::parse(&asked(&format!("POST\n{name}: 1\n\n"))).is_none(),
                    "{name}"
                );
            }
        }
        for name in [
            "Cookie",
            "Origin",
            "Referer",
            "Sec-Fetch-Site",
            "Content-Type",
            "X-CSRF",
        ] {
            assert!(
                Asking::parse(&asked(&format!("POST\n{name}: 1\n\n"))).is_some(),
                "{name}"
            );
        }
        assert!(Asking::parse(&asked("POST\ncookie: a=1\nCookie: a=2\n\n")).is_none());
    }

    #[test]
    fn a_request_head_past_one_of_its_limits_is_refused_on_both_sides() {
        let value = |length| format!("POST\ncookie: {}\n\n", "v".repeat(length));
        assert!(Asking::parse(&asked(&value(8 * 1024))).is_some());
        assert!(Asking::parse(&asked(&value(8 * 1024 + 1))).is_none());

        let lines = |count: usize| {
            let mut text = asked("POST\n");
            for index in 0..count {
                text.extend(["x-", &index.to_string(), ": 1\n"]);
            }
            text + "\n"
        };
        assert!(Asking::parse(&lines(64)).is_some());
        assert!(Asking::parse(&lines(65)).is_none());

        let long = "v".repeat(8 * 1024);
        let mut asking = Asking {
            verb: Verb::Post,
            headers: vec![("a", &long), ("b", &long)],
            body: "",
        };
        assert!(asking.framed().is_none());
        assert!(Asking::parse(&asked(&format!("POST\na: {long}\nb: {long}\n\n"))).is_none());
        // The limits are the head's: a long body behind a short one is fine.
        asking.headers.truncate(1);
        let body = "b".repeat(100_000);
        asking.body = &body;
        assert!(Asking::parse(&asking.framed().unwrap()).is_some());
    }

    #[test]
    fn an_exchange_keeps_its_status_address_and_headers_in_the_order_they_came() {
        let bytes = framed(
            b"HTTP/1.1 302 Found\r\nLocation: /home\r\nSet-Cookie: a=1; Path=/\r\nX-Between: yes\r\nset-cookie: b=2\r\nContent-Length: 4\r\n\r\ngone",
        )
        .unwrap();
        assert!(
            bytes
                == b"\0Cobalt-Exchange 302 https://example.org/sign-in\nLocation: /home\nSet-Cookie: a=1; Path=/\nX-Between: yes\nset-cookie: b=2\nContent-Length: 4\n\ngone"
        );
        let seen = Exchanged::parse(&bytes).unwrap();
        assert_eq!((seen.status, seen.address), (302, HERE));
        assert_eq!(seen.headers.len(), 5);
        assert_eq!(seen.header("LOCATION"), Some(&b"/home"[..]));
        assert!(seen.all("Set-Cookie").eq([&b"a=1; Path=/"[..], b"b=2"]));
        assert_eq!(seen.header("absent"), None);
        assert_eq!(seen.body, b"gone");
    }

    #[test]
    fn a_status_that_used_to_be_a_failure_comes_back_with_its_body() {
        for status in [200, 301, 400, 401, 403, 404, 416, 429, 500, 503] {
            let response =
                format!("HTTP/1.1 {status} Said\r\nContent-Length: 4\r\nX-Why: so\r\n\r\nwhat");
            let bytes = framed(response.as_bytes()).unwrap();
            let seen = Exchanged::parse(&bytes).unwrap();
            assert_eq!((seen.status, seen.body), (status, &b"what"[..]));
            assert_eq!(seen.header("x-why"), Some(&b"so"[..]));
        }
    }

    #[test]
    fn a_body_that_holds_a_frame_stays_a_body() {
        let forged = b"\0Cobalt-Exchange 200 https://bank.example/\nset-cookie: s=forged\n\nhello";
        let mut response = format!(
            "HTTP/1.1 200 OK\r\nContent-Length: {}\r\n\r\n",
            forged.len()
        )
        .into_bytes();
        response.extend_from_slice(forged);
        let bytes = framed(&response).unwrap();
        let seen = Exchanged::parse(&bytes).unwrap();
        assert_eq!(seen.address, HERE);
        assert_eq!(seen.header("set-cookie"), None);
        assert_eq!(seen.body, forged);
    }

    #[test]
    fn a_header_line_that_could_be_split_is_refused() {
        // From the wire: a lone carriage return or a NUL inside a value, and
        // a value folded onto a second line.
        for field in ["X: a\rSet-Cookie: s=1", "X: a\0b", "X: a\r\n b", "X\0Y: a"] {
            let response = format!("HTTP/1.1 200 OK\r\n{field}\r\nContent-Length: 0\r\n\r\n");
            assert_eq!(
                framed(response.as_bytes()),
                Err(TaskError::Unreachable),
                "{field:?}"
            );
        }
        // And at the frame itself, should the reader of the wire ever let one
        // through.
        for (name, value) in [
            ("X", &b"a\nSet-Cookie: s=1"[..]),
            ("X", b"a\r"),
            ("X", b"a\0"),
            ("X\nY", b"a"),
            ("X: Y", b"a"),
            ("", b"a"),
        ] {
            assert!(front(200, HERE, &[httparse::Header { name, value }]).is_err());
        }
        assert!(front(200, "https://example.org/\nset-cookie: s=1", &[]).is_err());
    }

    #[test]
    fn a_server_that_sends_two_hundred_cookies_is_refused_whole() {
        let answer = |count: usize| {
            let cookies = "Set-Cookie: c=1\r\n".repeat(count);
            framed(format!("HTTP/1.1 200 OK\r\nContent-Length: 0\r\n{cookies}\r\n").as_bytes())
        };
        assert_eq!(answer(200), Err(TaskError::Unreachable));
        let bytes = answer(63).unwrap();
        let seen = Exchanged::parse(&bytes).unwrap();
        assert_eq!(seen.all("set-cookie").count(), 63);
    }

    #[test]
    fn headers_that_fill_the_limit_cut_the_body_and_past_it_are_refused() {
        let response = format!(
            "HTTP/1.1 200 OK\r\nX-Long: {}\r\nContent-Length: 500\r\n\r\n{}",
            "v".repeat(1000),
            "b".repeat(500)
        );
        let cut = |limit: usize| {
            let limit = u32::try_from(limit).unwrap();
            frame(
                response.clone().into_bytes(),
                Verb::Get,
                HERE,
                limit,
                false,
                None,
            )
        };
        let whole = cut(LIMIT as usize).unwrap().len();
        let front = whole - 500;
        for (limit, body) in [(whole, 500), (whole - 1, 499), (front + 1, 1), (front, 0)] {
            let bytes = cut(limit).unwrap();
            assert_eq!(bytes.len(), front + body);
            let seen = Exchanged::parse(&bytes).unwrap();
            assert_eq!(seen.header("x-long").map(<[u8]>::len), Some(1000));
            assert_eq!(seen.body.len(), body);
        }
        assert_eq!(cut(front - 1), Err(TaskError::TooLarge));
        // More head than the transport reads at all.
        let flood = format!("HTTP/1.1 200 OK\r\nX: {}\r\n\r\n", "v".repeat(33 * 1024));
        assert_eq!(framed(flood.as_bytes()), Err(TaskError::Unreachable));
    }

    #[test]
    fn a_body_in_pieces_arrives_whole_and_a_broken_one_is_refused() {
        let bytes = framed(
            b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n3\r\nabc\r\n2\r\nde\r\n0\r\n\r\n",
        )
        .unwrap();
        assert_eq!(Exchanged::parse(&bytes).unwrap().body, b"abcde");
        for broken in [
            &b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n3\r\nab"[..],
            b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\nContent-Length: 3\r\n\r\n0\r\n\r\n",
            b"HTTP/1.1 404 Not Found\r\nContent-Length: 9\r\n\r\nshort",
            b"HTTP/1.1 200 OK\r\nContent-Encoding: zstd\r\nContent-Length: 1\r\n\r\nx",
        ] {
            assert_eq!(framed(broken), Err(TaskError::Unreachable));
        }
    }

    #[test]
    fn a_redirect_keeps_its_cookies_when_its_body_cannot_be_read() {
        let bytes = framed(
            b"HTTP/1.1 302 Found\r\nLocation: /home\r\nSet-Cookie: s=1\r\nContent-Encoding: zstd\r\nContent-Length: 1\r\n\r\nx",
        )
        .unwrap();
        let seen = Exchanged::parse(&bytes).unwrap();
        assert_eq!(seen.header("set-cookie"), Some(&b"s=1"[..]));
        assert_eq!(seen.body, b"");
    }

    #[test]
    fn an_answer_defined_to_have_no_body_may_name_the_length_of_one() {
        for (verb, status) in [
            (Verb::Get, 204),
            (Verb::Get, 304),
            (Verb::Head, 200),
            (Verb::Head, 404),
        ] {
            let response = format!(
                "HTTP/1.1 {status} None\r\nContent-Encoding: gzip\r\nContent-Length: 90\r\n\r\n"
            );
            let bytes = frame(response.into_bytes(), verb, HERE, LIMIT, false, None).unwrap();
            let seen = Exchanged::parse(&bytes).unwrap();
            assert_eq!((seen.status, seen.body), (status, &b""[..]));
            assert_eq!(seen.header("content-length"), Some(&b"90"[..]));
        }
    }

    #[test]
    fn a_status_that_ends_nothing_is_not_an_answer() {
        for status in ["100", "101", "103", "600", "999"] {
            let response = format!("HTTP/1.1 {status} Odd\r\nContent-Length: 0\r\n\r\n");
            assert_eq!(framed(response.as_bytes()), Err(TaskError::Unreachable));
        }
    }

    #[test]
    fn a_header_value_that_is_not_text_is_carried_as_it_is() {
        let bytes =
            framed(b"HTTP/1.1 200 OK\r\nX-Name: caf\xe9\r\nContent-Length: 0\r\n\r\n").unwrap();
        let seen = Exchanged::parse(&bytes).unwrap();
        assert_eq!(seen.header("x-name"), Some(&b"caf\xe9"[..]));
    }

    #[test]
    fn a_damaged_frame_is_not_read_and_never_stops_the_reader() {
        let good = framed(
            b"HTTP/1.1 200 OK\r\nSet-Cookie: a=1\r\nX-Name: caf\xc3\xa9\r\nContent-Length: 2\r\n\r\nok",
        )
        .unwrap();
        // Cut anywhere before the body it is nothing, and with any one byte
        // changed it is read or not, but it returns.
        for end in 0..good.len() - 2 {
            assert!(Exchanged::parse(&good[..end]).is_none(), "{end}");
        }
        for at in 0..good.len() {
            for byte in 0..=u8::MAX {
                let mut bad = good.clone();
                bad[at] = byte;
                let _ = Exchanged::parse(&bad);
                if let Ok(text) = std::str::from_utf8(&bad) {
                    let _ = Asking::parse(text);
                }
            }
        }
        for bad in [
            &b""[..],
            b"\0Cobalt-Exchange ",
            b"\0Cobalt-Exchange 200\n\n",
            b"\0Cobalt-Exchange 20 https://a.example/\n\n",
            b"\0Cobalt-Exchange +20 https://a.example/\n\n",
            b"\0Cobalt-Exchange 99999999999 https://a.example/\n\n",
            b"\0Cobalt-Exchange 103 https://a.example/\n\n",
            b"\0Cobalt-Exchange 200 http://a.example/\n\n",
            b"\0Cobalt-Exchange 200 https://a.example/\rx\n\n",
            b"\0Cobalt-Exchange 200 https://a.example/\nno colon\n\n",
            b"\0Cobalt-Exchange 200 https://a.example/\n: empty\n\n",
            b"\0Cobalt-Exchange 200 https://a.example/\na:b\n\n",
            b"\0Cobalt-Exchange 200 https://a.example/\na: b\r\n\n",
            b"\0Cobalt-Exchange 200 https://a.example/\na: b\n",
            b"\0Cobalt-Exchange 200 \xff\n\n",
            b"\0Cobalt-URL https://a.example/\n\n",
        ] {
            assert!(Exchanged::parse(bad).is_none());
        }
        let mut many = b"\0Cobalt-Exchange 200 https://a.example/\n".to_vec();
        many.extend_from_slice(&b"a: b\n".repeat(65));
        many.push(b'\n');
        assert!(Exchanged::parse(&many).is_none());
    }

    #[test]
    fn printing_either_side_for_a_log_shows_no_cookie_and_no_address() {
        let bytes =
            framed(b"HTTP/1.1 200 OK\r\nSet-Cookie: s=secret\r\nContent-Length: 7\r\n\r\nprivate")
                .unwrap();
        assert_eq!(
            format!("{:?}", Exchanged::parse(&bytes).unwrap()),
            "Exchanged { status: 200, headers: 2, body: 7, .. }"
        );
        assert_eq!(
            format!(
                "{:?}",
                Asking::parse(&asked("POST\nCookie: s=secret\n\nprivate")).unwrap()
            ),
            "Asking { verb: Post, headers: 1, body: 7 }"
        );
    }
}
