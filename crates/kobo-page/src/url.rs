//! Addresses: reading them, finding out where one leads from a page, and
//! writing them down again, as the URL standard has it. What scripts see of
//! this is in [`crate::url_class`].

use encoding_rs::{EncoderResult, Encoding, UTF_8};
use std::borrow::Cow;
use std::fmt::Write;

#[derive(Clone, PartialEq, Eq, Debug)]
pub enum Host {
    /// A name, already in ASCII.
    Domain(String),
    V4(u32),
    V6([u16; 8]),
    /// The host of a scheme the standard knows nothing about.
    Opaque(String),
    Empty,
}
impl Host {
    /// Whether this is a machine on the reader's own network. Those often trust
    /// whoever can reach them, which a page from elsewhere now could.
    pub fn is_nearby(&self) -> bool {
        match self {
            Host::V4(n) => {
                let ip = std::net::Ipv4Addr::from(*n);
                let [a, b, ..] = ip.octets();
                ip.is_private()
                    || ip.is_loopback()
                    || ip.is_link_local()
                    || ip.is_broadcast()
                    || ip.is_multicast()
                    || a == 0
                    || (a == 100 && (64..128).contains(&b))
            }
            Host::Domain(name) => {
                let name = name.trim_end_matches('.').to_ascii_lowercase();
                let ends = [
                    ".local",
                    ".lan",
                    ".home",
                    ".internal",
                    ".localhost",
                    ".home.arpa",
                ];
                !name.contains('.') || ends.iter().any(|end| name.ends_with(end))
            }
            // No site has only such an address for a name, and homes have them.
            _ => true,
        }
    }
}

#[derive(Clone, PartialEq, Eq, Debug)]
pub enum Path {
    /// What follows a scheme such as `mailto:`, kept as it is.
    Opaque(String),
    Segments(Vec<String>),
}

/// An address taken apart.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Url {
    pub scheme: String,
    pub username: String,
    pub password: String,
    pub host: Option<Host>,
    pub port: Option<u16>,
    pub path: Path,
    pub query: Option<String>,
    pub fragment: Option<String>,
    /// What a `blob:` address stood for when a script gave it to a request,
    /// which may take the address back before the request is sent.
    pub blob: Option<(crate::blob::Bytes, String)>,
}

/// An address, seen from a page at `base`. `None` when it is not one.
pub fn resolve(base: &str, address: &str) -> Option<String> {
    resolve_in(base, address, UTF_8)
}
/// The same for a page in another encoding, which its queries are sent in.
pub fn resolve_in(base: &str, address: &str, encoding: &'static Encoding) -> Option<String> {
    // Most addresses stand alone, and then the base does not matter. Reading it
    // takes as long as the address itself, and scripts ask for thousands.
    let base = match stands_alone(address) {
        true => None,
        false => Url::parse(base, None),
    };
    Url::parse_in(address, base.as_ref(), encoding).map(|u| u.href())
}
/// Whether an address says all there is to know, down to the host. One like
/// `https:a` does not: with a base of the same scheme it goes on from there.
fn stands_alone(address: &str) -> bool {
    let a = address.trim_start_matches(|c: char| c <= ' ').as_bytes();
    let begins = |with: &[u8]| {
        let head = a.get(..with.len());
        head.is_some_and(|h| h.eq_ignore_ascii_case(with))
    };
    begins(b"https://") || begins(b"http://")
}
/// Scheme, host and port, or `null` for an address without them.
pub fn origin(url: &str) -> String {
    Url::parse(url, None).map_or_else(|| "null".into(), |u| u.origin())
}
/// Whether two addresses belong to one origin.
pub fn same_origin(a: &str, b: &str) -> bool {
    let (a, b) = (origin(a), origin(b));
    a == b && a != "null"
}

/// The port of a scheme that has one, zero for `file`, and `None` for a scheme
/// without rules of its own.
fn special_port(scheme: &str) -> Option<u16> {
    Some(match scheme {
        "http" | "ws" => 80,
        "https" | "wss" => 443,
        "ftp" => 21,
        "file" => 0,
        _ => return None,
    })
}

/// Whether addresses with this scheme have a host and a path by the rules of
/// `http`.
pub fn is_special(scheme: &str) -> bool {
    special_port(scheme).is_some()
}
pub fn special_schemes() -> impl Iterator<Item = &'static str> {
    ["http", "https", "ws", "wss", "ftp", "file"].into_iter()
}

// ---- Percent signs ----

/// Which characters are written with percent signs in a part of an address.
/// Everything outside printable ASCII always is.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Keep {
    Control,
    Fragment,
    Query,
    SpecialQuery,
    Path,
    UserInfo,
    Component,
    Form,
}
impl Keep {
    fn encodes(self, b: u8) -> bool {
        if !(0x20..0x7F).contains(&b) {
            return true;
        }
        let also: &[u8] = match self {
            Keep::Control => b"",
            Keep::Fragment => b" \"<>`",
            Keep::Query => b" \"#<>",
            Keep::SpecialQuery => b" \"#<>'",
            Keep::Path => b" \"#<>?^`{}",
            Keep::UserInfo => b" \"#<>?^`{}/:;=@[\\]|",
            Keep::Component => b" \"#<>?^`{}/:;=@[\\]|$%&+,",
            Keep::Form => {
                return !(b.is_ascii_alphanumeric() || matches!(b, b'*' | b'-' | b'.' | b'_'))
            }
        };
        also.contains(&b)
    }
}
fn push_byte(out: &mut String, b: u8) {
    const HEX: &[u8; 16] = b"0123456789ABCDEF";
    out.push('%');
    out.push(char::from(HEX[usize::from(b >> 4)]));
    out.push(char::from(HEX[usize::from(b & 15)]));
}
fn push_encoded(out: &mut String, bytes: &[u8], keep: Keep) {
    for &b in bytes {
        if keep.encodes(b) {
            push_byte(out, b);
        } else {
            out.push(char::from(b));
        }
    }
}
pub fn percent_encode(s: &str, keep: Keep) -> String {
    let mut out = String::with_capacity(s.len());
    push_encoded(&mut out, s.as_bytes(), keep);
    out
}
/// What one encoding begins and ends its other letters with.
pub const SHIFTS: [char; 3] = ['\u{e}', '\u{f}', '\u{1b}'];
/// Text without those signs in that encoding: they could make what follows them
/// another text than a page wrote.
pub fn without_shifts<'a>(s: &'a str, encoding: &'static Encoding) -> Cow<'a, str> {
    if encoding == encoding_rs::ISO_2022_JP && s.contains(SHIFTS) {
        return Cow::Owned(s.replace(SHIFTS, "\u{fffd}"));
    }
    Cow::Borrowed(s)
}
/// Writes text in an encoding first. A character the encoding does not have
/// becomes its number, as it does when a form is sent.
pub fn percent_encode_in(s: &str, encoding: &'static Encoding, keep: Keep) -> String {
    let encoding = encoding.output_encoding();
    if encoding == UTF_8 {
        return percent_encode(s, keep);
    }
    let mut encoder = encoding.new_encoder();
    let mut out = String::new();
    let s = without_shifts(s, encoding);
    let mut rest = &*s;
    let mut buffer = [0; 256];
    loop {
        let (result, read, written) =
            encoder.encode_from_utf8_without_replacement(rest, &mut buffer, true);
        push_encoded(&mut out, &buffer[..written], keep);
        rest = &rest[read..];
        match result {
            EncoderResult::InputEmpty => return out,
            EncoderResult::OutputFull => {}
            EncoderResult::Unmappable(c) => {
                let _ = write!(out, "%26%23{}%3B", u32::from(c));
            }
        }
    }
}
pub fn percent_decode(s: &[u8]) -> Vec<u8> {
    let hex = |b: u8| char::from(b).to_digit(16);
    let mut out = Vec::with_capacity(s.len());
    let mut i = 0;
    while i < s.len() {
        if s[i] == b'%' && i + 2 < s.len() {
            if let (Some(a), Some(b)) = (hex(s[i + 1]), hex(s[i + 2])) {
                out.push((a * 16 + b) as u8);
                i += 3;
                continue;
            }
        }
        out.push(s[i]);
        i += 1;
    }
    out
}

// ---- Hosts ----

fn forbidden_in_host(b: u8) -> bool {
    matches!(
        b,
        0 | 9
            | 10
            | 13
            | b' '
            | b'#'
            | b'/'
            | b':'
            | b'<'
            | b'>'
            | b'?'
            | b'@'
            | b'['
            | b'\\'
            | b']'
            | b'^'
            | b'|'
    )
}
impl Host {
    pub fn parse(s: &str, special: bool) -> Option<Host> {
        if let Some(inner) = s.strip_prefix('[') {
            return parse_v6(inner.strip_suffix(']')?).map(Host::V6);
        }
        if !special {
            if s.bytes().any(forbidden_in_host) {
                return None;
            }
            return Some(Host::Opaque(percent_encode(s, Keep::Control)));
        }
        let bytes = percent_decode(s.as_bytes());
        let name = crate::idna::to_ascii(&String::from_utf8_lossy(&bytes))?;
        let refused = |b: u8| forbidden_in_host(b) || b < 0x20 || b == b'%' || b == 0x7F;
        if name.is_empty() || name.bytes().any(refused) {
            return None;
        }
        if ends_in_number(&name) {
            return parse_v4(&name).map(Host::V4);
        }
        Some(Host::Domain(name))
    }
    pub fn text(&self) -> String {
        match self {
            Host::Domain(s) | Host::Opaque(s) => s.clone(),
            Host::V4(n) => {
                let [a, b, c, d] = n.to_be_bytes();
                format!("{a}.{b}.{c}.{d}")
            }
            Host::V6(p) => format!("[{}]", write_v6(p)),
            Host::Empty => String::new(),
        }
    }
}
fn ends_in_number(name: &str) -> bool {
    let name = name.strip_suffix('.').unwrap_or(name);
    let last = name.rsplit('.').next().unwrap_or("");
    !last.is_empty() && (last.bytes().all(|b| b.is_ascii_digit()) || v4_number(last).is_some())
}
/// A number as C writes it: with `0x` in base sixteen, with a zero in base
/// eight. One too large for an address stays too large.
fn v4_number(s: &str) -> Option<u64> {
    let (digits, base) = if let Some(d) = s.strip_prefix("0x").or_else(|| s.strip_prefix("0X")) {
        (d, 16)
    } else if s.len() > 1 && s.starts_with('0') {
        (&s[1..], 8)
    } else {
        (s, 10)
    };
    if s.is_empty() {
        return None;
    }
    digits.chars().try_fold(0u64, |n, c| {
        let d = c.to_digit(base)?;
        Some(n.saturating_mul(base.into()).saturating_add(d.into()))
    })
}
fn parse_v4(name: &str) -> Option<u32> {
    let name = name.strip_suffix('.').unwrap_or(name);
    let parts: Vec<&str> = name.split('.').collect();
    if parts.len() > 4 {
        return None;
    }
    let numbers: Option<Vec<u64>> = parts.iter().map(|p| v4_number(p)).collect();
    let numbers = numbers?;
    let (&last, others) = numbers.split_last()?;
    if others.iter().any(|&n| n > 255) || last >= 256u64.pow(5 - numbers.len() as u32) {
        return None;
    }
    let high = others
        .iter()
        .enumerate()
        .map(|(i, &n)| n << (8 * (3 - i)))
        .sum::<u64>();
    u32::try_from(high + last).ok()
}
fn parse_v6(s: &str) -> Option<[u16; 8]> {
    let b = s.as_bytes();
    let at = |i: usize| b.get(i).copied();
    let mut out = [0u16; 8];
    let (mut piece, mut squeezed, mut i) = (0, None, 0);
    if at(0) == Some(b':') {
        if at(1) != Some(b':') {
            return None;
        }
        i = 2;
        piece = 1;
        squeezed = Some(1);
    }
    while i < b.len() {
        if piece == 8 {
            return None;
        }
        if b[i] == b':' {
            if squeezed.is_some() {
                return None;
            }
            i += 1;
            piece += 1;
            squeezed = Some(piece);
            continue;
        }
        let (mut value, start) = (0u16, i);
        while i < start + 4 {
            let Some(d) = at(i).and_then(|b| char::from(b).to_digit(16)) else {
                break;
            };
            value = value * 16 + d as u16;
            i += 1;
        }
        match at(i) {
            Some(b'.') => {
                if i == start || piece > 6 {
                    return None;
                }
                let mut seen = 0;
                for part in s[start..].split('.') {
                    let plain = !part.is_empty()
                        && part.len() <= 3
                        && part.bytes().all(|b| b.is_ascii_digit())
                        && (part.len() == 1 || !part.starts_with('0'));
                    if !plain || seen == 4 {
                        return None;
                    }
                    let n: u16 = part.parse().ok().filter(|&n| n < 256)?;
                    out[piece] = out[piece] * 256 + n;
                    seen += 1;
                    if seen == 2 || seen == 4 {
                        piece += 1;
                    }
                }
                if seen != 4 {
                    return None;
                }
                break;
            }
            Some(b':') => {
                i += 1;
                at(i)?;
            }
            Some(_) => return None,
            None => {}
        }
        out[piece] = value;
        piece += 1;
    }
    match squeezed {
        Some(from) => {
            let moved = piece - from;
            out.copy_within(from..piece, 8 - moved);
            out[from..8 - moved].fill(0);
        }
        None if piece != 8 => return None,
        None => {}
    }
    Some(out)
}
fn write_v6(p: &[u16; 8]) -> String {
    // The first of the longest rows of zeros is left out.
    let mut best = (0, 0);
    let mut i = 0;
    while i < 8 {
        let len = p[i..].iter().take_while(|&&x| x == 0).count();
        if len > 1 && len > best.1 {
            best = (i, len);
        }
        i += len.max(1);
    }
    let part = |p: &[u16]| {
        let v: Vec<String> = p.iter().map(|x| format!("{x:x}")).collect();
        v.join(":")
    };
    if best.1 == 0 {
        return part(p);
    }
    format!("{}::{}", part(&p[..best.0]), part(&p[best.0 + best.1..]))
}

// ---- Reading an address ----

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum State {
    SchemeStart,
    Scheme,
    NoScheme,
    SpecialRelativeOrAuthority,
    PathOrAuthority,
    Relative,
    RelativeSlash,
    SpecialAuthoritySlashes,
    SpecialAuthorityIgnoreSlashes,
    Authority,
    Host,
    Hostname,
    Port,
    File,
    FileSlash,
    FileHost,
    PathStart,
    Path,
    OpaquePath,
    Query,
    Fragment,
}

fn is_drive(s: &str) -> bool {
    matches!(s.as_bytes(), [a, b':' | b'|'] if a.is_ascii_alphabetic())
}
fn is_plain_drive(s: &str) -> bool {
    matches!(s.as_bytes(), [a, b':'] if a.is_ascii_alphabetic())
}
fn starts_with_drive(s: &str) -> bool {
    let b = s.as_bytes();
    b.len() >= 2
        && is_drive(s.get(..2).unwrap_or(""))
        && (b.len() == 2 || matches!(b[2], b'/' | b'\\' | b'?' | b'#'))
}
/// One or two dots, which may be written `%2e`.
fn dots(s: &str) -> usize {
    match s.len() {
        1 | 2 | 3 | 4 | 6 => {}
        _ => return 0,
    }
    match &*s.to_ascii_lowercase().replace("%2e", ".") {
        "." => 1,
        ".." => 2,
        _ => 0,
    }
}

impl Url {
    fn blank() -> Url {
        Url {
            scheme: String::new(),
            username: String::new(),
            password: String::new(),
            host: None,
            port: None,
            path: Path::Segments(Vec::new()),
            query: None,
            fragment: None,
            blob: None,
        }
    }
    pub fn parse(input: &str, base: Option<&Url>) -> Option<Url> {
        Url::parse_in(input, base, UTF_8)
    }
    pub fn parse_in(input: &str, base: Option<&Url>, encoding: &'static Encoding) -> Option<Url> {
        let input = input.trim_matches(|c: char| c <= ' ');
        let mut url = Url::blank();
        url.run(&unbroken(input), base, State::SchemeStart, false, encoding)?;
        Some(url)
    }
    pub fn is_special(&self) -> bool {
        special_port(&self.scheme).is_some()
    }
    pub fn has_credentials(&self) -> bool {
        !self.username.is_empty() || !self.password.is_empty()
    }
    fn segments(&mut self) -> &mut Vec<String> {
        if let Path::Opaque(_) = self.path {
            self.path = Path::Segments(Vec::new());
        }
        match &mut self.path {
            Path::Segments(s) => s,
            Path::Opaque(_) => unreachable!("just replaced"),
        }
    }
    fn shorten(&mut self) {
        let file = self.scheme == "file";
        let p = self.segments();
        if !(file && p.len() == 1 && is_plain_drive(&p[0])) {
            p.pop();
        }
    }

    /// The standard's state machine. With `only` it reads one part of an
    /// address that is there already, beginning in the state for that part.
    /// `None` is a failure, after which a part that was being set must be put
    /// back.
    fn run(
        &mut self,
        input: &str,
        base: Option<&Url>,
        start: State,
        only: bool,
        encoding: &'static Encoding,
    ) -> Option<()> {
        let mut state = start;
        let mut at = 0;
        let mut buffer = String::new();
        let mut in_brackets = false;
        loop {
            let rest = &input[at..];
            let c = rest.chars().next();
            // Where the next character begins. Past the end nothing follows.
            let next = at + c.map_or(0, char::len_utf8);
            let after = &input[next..];
            match state {
                State::SchemeStart => match c {
                    Some(c) if c.is_ascii_alphabetic() => {
                        buffer.push(c.to_ascii_lowercase());
                        state = State::Scheme;
                    }
                    _ if only => return None,
                    _ => {
                        state = State::NoScheme;
                        continue;
                    }
                },
                State::Scheme => match c {
                    Some(c) if c.is_ascii_alphanumeric() || matches!(c, '+' | '-' | '.') => {
                        buffer.push(c.to_ascii_lowercase());
                    }
                    Some(':') => {
                        if only {
                            let special = special_port(&buffer).is_some();
                            if self.is_special() != special
                                || ((self.has_credentials() || self.port.is_some())
                                    && buffer == "file")
                                || (self.scheme == "file"
                                    && matches!(self.host, None | Some(Host::Empty)))
                            {
                                return Some(());
                            }
                        }
                        self.scheme = std::mem::take(&mut buffer);
                        if only {
                            if self.port == special_port(&self.scheme) {
                                self.port = None;
                            }
                            return Some(());
                        }
                        if self.scheme == "file" {
                            state = State::File;
                        } else if self.is_special() {
                            state = if base.is_some_and(|b| b.scheme == self.scheme) {
                                State::SpecialRelativeOrAuthority
                            } else {
                                State::SpecialAuthoritySlashes
                            };
                        } else if after.starts_with('/') {
                            state = State::PathOrAuthority;
                            at = next + 1;
                            continue;
                        } else {
                            self.path = Path::Opaque(String::new());
                            state = State::OpaquePath;
                        }
                    }
                    _ if only => return None,
                    _ => {
                        buffer.clear();
                        state = State::NoScheme;
                        at = 0;
                        continue;
                    }
                },
                State::NoScheme => {
                    let base = base?;
                    if let Path::Opaque(_) = base.path {
                        if c != Some('#') {
                            return None;
                        }
                        *self = base.clone();
                        self.fragment = Some(String::new());
                        state = State::Fragment;
                    } else {
                        state = if base.scheme == "file" {
                            State::File
                        } else {
                            State::Relative
                        };
                        continue;
                    }
                }
                State::SpecialRelativeOrAuthority => {
                    if rest.starts_with("//") {
                        state = State::SpecialAuthorityIgnoreSlashes;
                        at += 2;
                    } else {
                        state = State::Relative;
                    }
                    continue;
                }
                State::PathOrAuthority => {
                    if c == Some('/') {
                        state = State::Authority;
                    } else {
                        state = State::Path;
                        continue;
                    }
                }
                State::Relative => {
                    let base = base?;
                    self.scheme.clone_from(&base.scheme);
                    if c == Some('/') || (self.is_special() && c == Some('\\')) {
                        state = State::RelativeSlash;
                    } else {
                        self.username.clone_from(&base.username);
                        self.password.clone_from(&base.password);
                        self.host.clone_from(&base.host);
                        self.port = base.port;
                        self.path = base.path.clone();
                        self.query.clone_from(&base.query);
                        match c {
                            Some('?') => {
                                self.query = Some(String::new());
                                state = State::Query;
                            }
                            Some('#') => {
                                self.fragment = Some(String::new());
                                state = State::Fragment;
                            }
                            Some(_) => {
                                self.query = None;
                                self.shorten();
                                state = State::Path;
                                continue;
                            }
                            None => {}
                        }
                    }
                }
                State::RelativeSlash => {
                    if self.is_special() && matches!(c, Some('/' | '\\')) {
                        state = State::SpecialAuthorityIgnoreSlashes;
                    } else if c == Some('/') {
                        state = State::Authority;
                    } else {
                        let base = base?;
                        self.username.clone_from(&base.username);
                        self.password.clone_from(&base.password);
                        self.host.clone_from(&base.host);
                        self.port = base.port;
                        state = State::Path;
                        continue;
                    }
                }
                State::SpecialAuthoritySlashes => {
                    state = State::SpecialAuthorityIgnoreSlashes;
                    if rest.starts_with("//") {
                        at += 2;
                    }
                    continue;
                }
                State::SpecialAuthorityIgnoreSlashes => {
                    if !matches!(c, Some('/' | '\\')) {
                        state = State::Authority;
                        continue;
                    }
                }
                State::Authority => {
                    // Everything up to the last `@` before the path is a name
                    // and password.
                    let special = self.is_special();
                    let end = rest
                        .find(|c| matches!(c, '/' | '?' | '#') || (special && c == '\\'))
                        .unwrap_or(rest.len());
                    if let Some(split) = rest[..end].rfind('@') {
                        let who = &rest[..split];
                        let (name, word) = match who.split_once(':') {
                            Some((n, w)) => (n, Some(w)),
                            None => (who, None),
                        };
                        self.username
                            .push_str(&percent_encode(name, Keep::UserInfo));
                        if let Some(w) = word {
                            self.password.push_str(&percent_encode(w, Keep::UserInfo));
                        }
                        at += split + 1;
                        if split + 1 == end {
                            return None;
                        }
                    }
                    state = State::Host;
                    continue;
                }
                State::Host | State::Hostname => {
                    if only && self.scheme == "file" {
                        state = State::FileHost;
                        continue;
                    }
                    let special = self.is_special();
                    match c {
                        Some(':') if !in_brackets => {
                            if buffer.is_empty() || (only && start == State::Hostname) {
                                return None;
                            }
                            self.host = Some(Host::parse(&buffer, special)?);
                            buffer.clear();
                            state = State::Port;
                        }
                        None | Some('/' | '?' | '#' | '\\') if c != Some('\\') || special => {
                            if special && buffer.is_empty() {
                                return None;
                            }
                            if only
                                && buffer.is_empty()
                                && (self.has_credentials() || self.port.is_some())
                            {
                                return None;
                            }
                            self.host = Some(if buffer.is_empty() {
                                Host::Empty
                            } else {
                                Host::parse(&buffer, special)?
                            });
                            buffer.clear();
                            if only {
                                return Some(());
                            }
                            state = State::PathStart;
                            continue;
                        }
                        Some(c) => {
                            in_brackets = match c {
                                '[' => true,
                                ']' => false,
                                _ => in_brackets,
                            };
                            buffer.push(c);
                        }
                        None => return None,
                    }
                }
                State::Port => match c {
                    Some(c) if c.is_ascii_digit() => buffer.push(c),
                    _ if only
                        || matches!(c, None | Some('/' | '?' | '#'))
                        || (c == Some('\\') && self.is_special()) =>
                    {
                        if !buffer.is_empty() {
                            let digits = buffer.trim_start_matches('0');
                            let n: u16 = if digits.is_empty() {
                                0
                            } else {
                                digits.parse().ok()?
                            };
                            self.port = (special_port(&self.scheme) != Some(n)).then_some(n);
                            buffer.clear();
                            if only {
                                return Some(());
                            }
                        }
                        if only {
                            return None;
                        }
                        state = State::PathStart;
                        continue;
                    }
                    _ => return None,
                },
                State::File => {
                    self.scheme = "file".into();
                    self.host = Some(Host::Empty);
                    if matches!(c, Some('/' | '\\')) {
                        state = State::FileSlash;
                    } else if let Some(base) = base.filter(|b| b.scheme == "file") {
                        self.host.clone_from(&base.host);
                        self.path = base.path.clone();
                        self.query.clone_from(&base.query);
                        match c {
                            Some('?') => {
                                self.query = Some(String::new());
                                state = State::Query;
                            }
                            Some('#') => {
                                self.fragment = Some(String::new());
                                state = State::Fragment;
                            }
                            Some(_) => {
                                self.query = None;
                                if starts_with_drive(rest) {
                                    self.path = Path::Segments(Vec::new());
                                } else {
                                    self.shorten();
                                }
                                state = State::Path;
                                continue;
                            }
                            None => {}
                        }
                    } else {
                        state = State::Path;
                        continue;
                    }
                }
                State::FileSlash => {
                    if matches!(c, Some('/' | '\\')) {
                        state = State::FileHost;
                    } else {
                        if let Some(base) = base.filter(|b| b.scheme == "file") {
                            self.host.clone_from(&base.host);
                            if let Path::Segments(p) = &base.path {
                                if let Some(d) = p.first() {
                                    if !starts_with_drive(rest) && is_plain_drive(d) {
                                        self.segments().push(d.clone());
                                    }
                                }
                            }
                        }
                        state = State::Path;
                        continue;
                    }
                }
                State::FileHost => {
                    let end = rest.find(['/', '\\', '?', '#']).unwrap_or(rest.len());
                    let name = &rest[..end];
                    if !only && is_drive(name) {
                        // A drive with a colon forgotten before it.
                        state = State::Path;
                        continue;
                    }
                    at += end;
                    let host = if name.is_empty() {
                        Host::Empty
                    } else {
                        match Host::parse(name, true)? {
                            Host::Domain(d) if d == "localhost" => Host::Empty,
                            h => h,
                        }
                    };
                    self.host = Some(host);
                    if only {
                        return Some(());
                    }
                    state = State::PathStart;
                    continue;
                }
                State::PathStart => {
                    if self.is_special() {
                        state = State::Path;
                        if !matches!(c, Some('/' | '\\')) {
                            continue;
                        }
                    } else if !only && c == Some('?') {
                        self.query = Some(String::new());
                        state = State::Query;
                    } else if !only && c == Some('#') {
                        self.fragment = Some(String::new());
                        state = State::Fragment;
                    } else if c.is_some() {
                        state = State::Path;
                        if c != Some('/') {
                            continue;
                        }
                    } else if only && self.host.is_none() {
                        self.segments().push(String::new());
                    }
                }
                State::Path => {
                    let special = self.is_special();
                    let end = rest
                        .find(|c| {
                            c == '/' || (special && c == '\\') || (!only && matches!(c, '?' | '#'))
                        })
                        .unwrap_or(rest.len());
                    let raw = &rest[..end];
                    let stop = rest[end..].chars().next();
                    let slash = matches!(stop, Some('/' | '\\'));
                    let mut segment = percent_encode(raw, Keep::Path);
                    match dots(&segment) {
                        2 => {
                            self.shorten();
                            if !slash {
                                self.segments().push(String::new());
                            }
                        }
                        1 => {
                            if !slash {
                                self.segments().push(String::new());
                            }
                        }
                        _ => {
                            let file = self.scheme == "file";
                            let list = self.segments();
                            if file && list.is_empty() && is_drive(&segment) {
                                segment.replace_range(1..2, ":");
                            }
                            list.push(segment);
                        }
                    }
                    match stop {
                        Some('?') => {
                            self.query = Some(String::new());
                            state = State::Query;
                        }
                        Some('#') => {
                            self.fragment = Some(String::new());
                            state = State::Fragment;
                        }
                        Some(_) => {}
                        None => return Some(()),
                    }
                    at += end + 1;
                    continue;
                }
                State::OpaquePath => {
                    let end = rest.find(['?', '#']).unwrap_or(rest.len());
                    let mut text = percent_encode(&rest[..end], Keep::Control);
                    // A space at the end would be lost when read again.
                    if end < rest.len() && text.ends_with(' ') {
                        text.pop();
                        text.push_str("%20");
                    }
                    self.path = Path::Opaque(text);
                    if rest[end..].starts_with('?') {
                        self.query = Some(String::new());
                        state = State::Query;
                    } else if end < rest.len() {
                        self.fragment = Some(String::new());
                        state = State::Fragment;
                    } else {
                        return Some(());
                    }
                    at += end + 1;
                    continue;
                }
                State::Query => {
                    let end = if only {
                        rest.len()
                    } else {
                        rest.find('#').unwrap_or(rest.len())
                    };
                    let encoding = if self.is_special() && !self.scheme.starts_with("ws") {
                        encoding
                    } else {
                        UTF_8
                    };
                    let keep = if self.is_special() {
                        Keep::SpecialQuery
                    } else {
                        Keep::Query
                    };
                    self.query = Some(percent_encode_in(&rest[..end], encoding, keep));
                    if end == rest.len() {
                        return Some(());
                    }
                    self.fragment = Some(String::new());
                    state = State::Fragment;
                    at += end + 1;
                    continue;
                }
                State::Fragment => {
                    self.fragment = Some(percent_encode(rest, Keep::Fragment));
                    return Some(());
                }
            }
            if c.is_none() {
                return Some(());
            }
            at = next;
        }
    }

    // ---- Writing it down ----

    pub fn pathname(&self) -> String {
        match &self.path {
            Path::Opaque(s) => s.clone(),
            Path::Segments(p) => {
                let mut out = String::new();
                for s in p {
                    out.push('/');
                    out.push_str(s);
                }
                out
            }
        }
    }
    fn write(&self, fragment: bool) -> String {
        let mut out = format!("{}:", self.scheme);
        if let Some(h) = &self.host {
            out.push_str("//");
            if self.has_credentials() {
                out.push_str(&self.username);
                if !self.password.is_empty() {
                    out.push(':');
                    out.push_str(&self.password);
                }
                out.push('@');
            }
            out.push_str(&h.text());
            if let Some(p) = self.port {
                let _ = write!(out, ":{p}");
            }
        } else if matches!(&self.path, Path::Segments(p) if p.len() > 1 && p[0].is_empty()) {
            // Without this the path would be read as a host.
            out.push_str("/.");
        }
        out.push_str(&self.pathname());
        if let Some(q) = &self.query {
            out.push('?');
            out.push_str(q);
        }
        if let Some(f) = self.fragment.as_ref().filter(|_| fragment) {
            out.push('#');
            out.push_str(f);
        }
        out
    }
    pub fn href(&self) -> String {
        self.write(true)
    }
    pub fn without_fragment(&self) -> String {
        self.write(false)
    }
    pub fn origin(&self) -> String {
        match &*self.scheme {
            "blob" => match Url::parse(&self.pathname(), None) {
                Some(u) if matches!(&*u.scheme, "http" | "https") => u.origin(),
                _ => "null".into(),
            },
            "file" => "null".into(),
            _ if self.is_special() => format!("{}://{}", self.scheme, self.host_text()),
            _ => "null".into(),
        }
    }
    pub fn hostname(&self) -> String {
        self.host.as_ref().map(Host::text).unwrap_or_default()
    }
    /// The host with its port.
    pub fn host_text(&self) -> String {
        match self.port {
            Some(p) => format!("{}:{p}", self.hostname()),
            None => self.hostname(),
        }
    }
    pub fn port_text(&self) -> String {
        self.port.map(|p| p.to_string()).unwrap_or_default()
    }
    pub fn search(&self) -> String {
        match &self.query {
            Some(q) if !q.is_empty() => format!("?{q}"),
            _ => String::new(),
        }
    }
    pub fn hash(&self) -> String {
        match &self.fragment {
            Some(f) if !f.is_empty() => format!("#{f}"),
            _ => String::new(),
        }
    }

    // ---- Changing a part ----

    fn set_part(&mut self, input: &str, state: State, encoding: &'static Encoding) {
        let mut changed = self.clone();
        if changed
            .run(&unbroken(input), None, state, true, encoding)
            .is_some()
        {
            *self = changed;
        }
    }
    pub fn set_protocol(&mut self, v: &str) {
        self.set_part(&format!("{v}:"), State::SchemeStart, UTF_8);
    }
    fn takes_credentials(&self) -> bool {
        !matches!(self.host, None | Some(Host::Empty)) && self.scheme != "file"
    }
    pub fn set_username(&mut self, v: &str) {
        if self.takes_credentials() {
            self.username = percent_encode(v, Keep::UserInfo);
        }
    }
    pub fn set_password(&mut self, v: &str) {
        if self.takes_credentials() {
            self.password = percent_encode(v, Keep::UserInfo);
        }
    }
    /// The port that an address of this kind has when it names none.
    pub fn usual_port(&self) -> Option<u16> {
        special_port(&self.scheme).filter(|&p| p > 0)
    }
    /// A host as an address with this scheme writes it, `None` when it cannot
    /// have one like that. Without a scheme it is a host on the web.
    pub fn clean_host(s: &str, scheme: &str) -> Option<String> {
        let mut u = Url::with_scheme(scheme)?;
        u.run(&unbroken(s), None, State::Hostname, true, UTF_8)?;
        Some(u.hostname())
    }
    /// The same for a port, which is empty when it is the usual one.
    pub fn clean_port(s: &str, scheme: &str) -> Option<String> {
        // Of no known kind, so that no port is the usual one.
        let mut u = Url::with_scheme(if scheme.is_empty() { "a" } else { scheme })?;
        u.run(&unbroken(s), None, State::Port, true, UTF_8)?;
        Some(u.port_text())
    }
    /// The same for a path, which may be a piece of one.
    pub fn clean_path(s: &str, has_segments: bool) -> String {
        if !has_segments {
            return percent_encode(&unbroken(s), Keep::Control);
        }
        // Something stands before a piece, so that its dots stay as they are.
        const BEFORE: &str = "/-";
        let whole = s.starts_with('/');
        let mut u = Url::with_scheme("").expect("the web has a scheme");
        u.set_pathname(&match whole {
            true => s.into(),
            false => format!("{BEFORE}{s}"),
        });
        match whole {
            true => u.pathname(),
            false => u.pathname().split_off(BEFORE.len()),
        }
    }
    fn with_scheme(scheme: &str) -> Option<Url> {
        let scheme = if scheme.is_empty() { "https" } else { scheme };
        Url::parse(&format!("{scheme}://a/"), None)
    }
    pub fn is_opaque(&self) -> bool {
        matches!(self.path, Path::Opaque(_))
    }
    pub fn set_host(&mut self, v: &str) {
        if self.is_opaque() {
            return;
        }
        // A port that is wrong does not undo the host before it.
        let v = unbroken(v);
        let mut changed = self.clone();
        let whole = changed.run(&v, None, State::Host, true, UTF_8);
        if whole.is_some() {
            *self = changed;
        } else if changed.host != self.host {
            self.host = changed.host;
        }
    }
    pub fn set_hostname(&mut self, v: &str) {
        if !self.is_opaque() {
            self.set_part(v, State::Hostname, UTF_8);
        }
    }
    pub fn set_port(&mut self, v: &str) {
        if !self.takes_credentials() {
            return;
        }
        if v.is_empty() {
            self.port = None;
        } else {
            self.set_part(v, State::Port, UTF_8);
        }
    }
    pub fn set_pathname(&mut self, v: &str) {
        if !self.is_opaque() {
            self.path = Path::Segments(Vec::new());
            self.set_part(v, State::PathStart, UTF_8);
        }
    }
    pub fn set_search(&mut self, v: &str, encoding: &'static Encoding) {
        if v.is_empty() {
            self.query = None;
            return;
        }
        self.query = Some(String::new());
        self.set_part(v.strip_prefix('?').unwrap_or(v), State::Query, encoding);
    }
    pub fn set_hash(&mut self, v: &str) {
        if v.is_empty() {
            self.fragment = None;
            return;
        }
        self.fragment = Some(String::new());
        self.set_part(v.strip_prefix('#').unwrap_or(v), State::Fragment, UTF_8);
    }
}
/// Line breaks and tabs in an address do not count.
fn unbroken(s: &str) -> std::borrow::Cow<'_, str> {
    if s.contains(['\t', '\n', '\r']) {
        s.replace(['\t', '\n', '\r'], "").into()
    } else {
        s.into()
    }
}

// ---- Names and values, as forms send them ----

pub fn parse_form(s: &[u8]) -> Vec<(String, String)> {
    let plain = |s: &[u8]| {
        let spaced: Vec<u8> = s
            .iter()
            .map(|&b| if b == b'+' { b' ' } else { b })
            .collect();
        String::from_utf8_lossy(&percent_decode(&spaced)).into_owned()
    };
    s.split(|&b| b == b'&')
        .filter(|p| !p.is_empty())
        .map(|p| {
            let cut = p.iter().position(|&b| b == b'=');
            let (name, value) = match cut {
                Some(i) => (&p[..i], &p[i + 1..]),
                None => (p, &p[..0]),
            };
            (plain(name), plain(value))
        })
        .collect()
}
pub fn write_form(list: &[(String, String)], encoding: &'static Encoding) -> String {
    let mut out = String::new();
    for (name, value) in list {
        if !out.is_empty() {
            out.push('&');
        }
        for (i, s) in [name, value].into_iter().enumerate() {
            if i == 1 {
                out.push('=');
            }
            out.push_str(&percent_encode_in(s, encoding, Keep::Form).replace("%20", "+"));
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn go(base: &str, a: &str) -> String {
        resolve(base, a).unwrap_or_else(|| "none".into())
    }

    #[test]
    fn a_page_cannot_hide_a_change_of_letters_in_what_it_sends() {
        let all = percent_encode_in("a\u{e}\u{f}\u{1b}", encoding_rs::ISO_2022_JP, Keep::Query);
        assert_eq!(all, format!("a{}", "%26%2365533%3B".repeat(3)));
    }
    #[test]
    fn only_an_address_with_a_host_is_read_without_its_base() {
        let whole = ["https://a.test", " \n HTTP://a.test/b", "https:///a.test"];
        for a in whole {
            assert!(stands_alone(a), "{a}");
            let base = Url::parse("https://b.test/c/d?e", None);
            let with = Url::parse_in(a, base.as_ref(), UTF_8).map(|u| u.href());
            assert_eq!(resolve("https://b.test/c/d?e", a), with, "{a}");
        }
        for (a, full) in [
            ("https:a", "https://b.test/c/a"),
            ("https:/a", "https://b.test/a"),
            ("//a.test/b", "https://a.test/b"),
            ("ht\ntps://a.test/b", "https://a.test/b"),
            ("http", "https://b.test/c/http"),
        ] {
            assert!(!stands_alone(a), "{a}");
            assert_eq!(go("https://b.test/c/d?e", a), full, "{a}");
        }
    }

    #[test]
    fn an_address_is_seen_from_the_page_it_is_on() {
        let base = "http://a.test/b/c/d;p?q#f";
        for (a, whole) in [
            ("g", "http://a.test/b/c/g"),
            ("../../../g", "http://a.test/g"),
            ("//h/x", "http://h/x"),
            ("?y", "http://a.test/b/c/d;p?y"),
            ("", "http://a.test/b/c/d;p?q"),
            ("#s", "http://a.test/b/c/d;p?q#s"),
            ("HTTP:g", "http://a.test/b/c/g"),
            ("mailto:me@a.test", "mailto:me@a.test"),
        ] {
            assert_eq!(go(base, a), whole, "{a}");
        }
        assert_eq!(resolve("about:blank", "x"), None);
    }

    #[test]
    fn hosts_come_out_in_their_shortest_form() {
        for (a, whole) in [
            ("http://0x7f.1/", "http://127.0.0.1/"),
            ("http://[1:0:0:2:0:0:0:3]/", "http://[1:0:0:2::3]/"),
            ("http://[::ffff:1.2.3.4]/", "http://[::ffff:102:304]/"),
            ("http://EXAMPLE.com:80", "http://example.com/"),
        ] {
            assert_eq!(go("about:blank", a), whole);
        }
        for bad in [
            "http://1.2.3.256/",
            "http://[::1::]/",
            "http://a b/",
            "http:///",
        ] {
            assert_eq!(resolve("about:blank", bad), None, "{bad}");
        }
    }

    #[test]
    fn a_wrong_port_leaves_the_host_before_it_changed() {
        let mut u = Url::parse("http://a.test:9/", None).unwrap();
        u.set_host("b.test:x");
        assert_eq!(u.href(), "http://b.test:9/");
    }

    #[test]
    fn an_origin_is_scheme_host_and_port() {
        assert_eq!(origin("https://me:pw@a.test:444/x"), "https://a.test:444");
        assert_eq!(origin("blob:http://a.test/1"), "http://a.test");
        assert_eq!(origin("data:,x"), "null");
        assert!(!same_origin("data:,x", "data:,x"));
    }
}
