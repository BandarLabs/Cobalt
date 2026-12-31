//! Requests to a real test server, each on a thread of its own, told of as
//! they go on. The server is always the one given; the test only sees the names
//! it uses.

use crate::fresh::{Fresh, Key};
use crate::jar::Answer;
use kobo_js::clock;
use kobo_page::cookies::{Jar, Why};
use kobo_page::live::Options;
use kobo_page::net::{Arrival, Head, Passed, Rank, Request, Step};
use kobo_page::url::Url;
use rustls::pki_types::{pem::PemObject, CertificateDer, ServerName};
use rustls::{ClientConfig, ClientConnection, RootCertStore, StreamOwned};
use std::io::{self, BufRead, BufReader, Read, Write};
use std::net::{Shutdown, TcpStream};
use std::path::{Path, PathBuf};
use std::sync::mpsc::Sender;
use std::sync::{Arc, Mutex, OnceLock};

/// The connection of a request that is going on, so that it can be cut.
pub type Line = Arc<Mutex<Option<TcpStream>>>;
/// What has happened to requests on their way and was not asked for yet.
pub type Way = Arc<Mutex<Vec<(u64, Passed)>>>;
pub fn cut(line: &Line) {
    if let Some(c) = &*line.lock().expect("no thread panics") {
        let _ = c.shutdown(Shutdown::Both);
    }
}

/// Whether somebody listens at this port of the test server, and whether it is
/// one of its safe ones.
pub fn is_safe_port(port: Option<u16>) -> Option<bool> {
    match port? {
        8000 | 8001 => Some(false),
        8443 | 8444 => Some(true),
        _ => None,
    }
}
/// Whom to believe that they are the test server: whoever the suite vouches for.
fn trust(suite: &Path) -> Result<Arc<ClientConfig>, String> {
    static ALL: OnceLock<Result<Arc<ClientConfig>, String>> = OnceLock::new();
    let read = || {
        let of = suite.join("tools/certs/cacert.pem");
        let own = CertificateDer::from_pem_file(of).map_err(|e| e.to_string())?;
        let mut roots = RootCertStore::empty();
        roots.add(own).map_err(|e| e.to_string())?;
        let all = ClientConfig::builder().with_root_certificates(roots);
        Ok(Arc::new(all.with_no_client_auth()))
    };
    ALL.get_or_init(read).clone()
}
/// A connection as the address wants it.
enum Stream {
    Open(TcpStream),
    Safe(Box<StreamOwned<ClientConnection, TcpStream>>),
}
impl Read for Stream {
    fn read(&mut self, to: &mut [u8]) -> io::Result<usize> {
        match self {
            Stream::Open(s) => s.read(to),
            // The server hangs up without a word when it is done.
            Stream::Safe(s) => match s.read(to) {
                Err(e) if e.kind() == io::ErrorKind::UnexpectedEof => Ok(0),
                other => other,
            },
        }
    }
}
impl Write for Stream {
    fn write(&mut self, from: &[u8]) -> io::Result<usize> {
        match self {
            Stream::Open(s) => s.write(from),
            Stream::Safe(s) => s.write(from),
        }
    }
    fn flush(&mut self) -> io::Result<()> {
        match self {
            Stream::Open(s) => s.flush(),
            Stream::Safe(s) => s.flush(),
        }
    }
}

pub struct Call {
    pub server: String,
    /// Where the public checks are. Without them the server is one that answers
    /// for all addresses itself.
    pub suite: Option<PathBuf>,
    pub id: u64,
    pub request: Request,
    pub jar: Arc<Mutex<Jar>>,
    /// What has come before and may be used again.
    pub kept: Arc<Mutex<Fresh>>,
    pub line: Line,
    pub out: Sender<(u64, Arrival)>,
    /// What happens on the way, told before what arrives after it.
    pub way: Way,
}
impl Call {
    pub fn run(mut self) {
        let end = match self.exchange() {
            Ok(()) => Arrival::Done,
            Err(why) => Arrival::Failed(why),
        };
        let _ = self.out.send((self.id, end));
    }
    fn tell(&self, what: Arrival) {
        let _ = self.out.send((self.id, what));
    }
    fn pass(&self, what: Passed) {
        let mut way = self.way.lock().expect("no thread panics");
        way.push((self.id, what));
    }
    /// Tells what is kept, or asks the server and keeps what it lets one keep.
    fn exchange(&mut self) -> Result<(), String> {
        let key = Key::of(&self.request.front, &self.request);
        let Some(key) = key.filter(|_| self.request.step == Step::No) else {
            return self.ask(None);
        };
        let kept = || self.kept.lock().expect("no thread panics");
        if let Some(a) = kept().find(&key) {
            self.pass(Passed::Kept { asked: false });
            self.tell_kept(a);
            return Ok(());
        }
        for (name, mark) in kept().questions(&key) {
            self.request.headers.push((name.into(), mark));
        }
        self.ask(Some(key))
    }
    fn tell_kept(&self, a: Answer) {
        self.tell(Arrival::Head(Head {
            status: a.status,
            url: a.url,
            headers: a.headers,
            ..Head::default()
        }));
        self.tell(Arrival::Data(a.body));
    }
    fn ask(&mut self, mut key: Option<Key>) -> Result<(), String> {
        let mut why = self.request.why();
        let mut url = Url::parse(&self.request.url, None).ok_or("not an address")?;
        let mut is_again = false;
        for _ in 0..20 {
            let mut c = BufReader::new(self.send(&url, &why)?);
            let mut head = read_head(&mut c)?;
            while head.status < 200 {
                self.pass(Passed::Early(clock::now()));
                head = read_head(&mut c)?;
            }
            // This server is not the one for it, but the next line may lead to
            // the one that is. It is tried once.
            if head.status == 421 && !is_again {
                is_again = true;
                continue;
            }
            head.url = url.href();
            {
                let mut jar = self.jar.lock().expect("no thread panics");
                jar.answered(&url.href(), &head.headers, &why);
            }
            if let Some(key) = key.as_ref().filter(|_| head.status == 304) {
                let said = answer(&head, Vec::new());
                let mut kept = self.kept.lock().expect("no thread panics");
                if let Some(same) = kept.is_the_same(key, &said) {
                    drop(kept);
                    self.pass(Passed::Kept { asked: true });
                    self.tell_kept(same);
                    return Ok(());
                }
            }
            let to = head.header("location");
            let moved = matches!(head.status, 301 | 302 | 303 | 307 | 308);
            if let (true, true, Some(to)) = (self.request.follow, moved, to) {
                // Where a server leads on may be somewhere else the next time.
                key = None;
                let r = &mut self.request;
                if let Some(why) = r.refuses(&head) {
                    return Err(why.into());
                }
                let mut next = Url::parse(to, Some(&url)).ok_or("bad redirect")?;
                if next.fragment.is_none() {
                    next.fragment.clone_from(&url.fragment);
                }
                let next = r.led_to(next);
                if let Some(head) = r.is_stopped_at(&next) {
                    self.tell(Arrival::Head(head));
                    return Ok(());
                }
                r.is_sent_on(&head, &url, &next);
                why = why.through(&url.href(), &r.method);
                url = next;
                self.pass(Passed::LedOn {
                    at: clock::now(),
                    head,
                    to: url.href(),
                });
                continue;
            }
            let none = self.request.method == "HEAD" || matches!(head.status, 204 | 304);
            self.tell(Arrival::Head(head.clone()));
            let body = if none {
                Vec::new()
            } else {
                self.body(&head, c)?
            };
            if let Some(key) = key {
                let is_picture = self.request.rank == Rank::Picture;
                let mut kept = self.kept.lock().expect("no thread panics");
                kept.keep(key, &answer(&head, body), is_picture, self.request.rank);
            }
            return Ok(());
        }
        Err("too many redirects".into())
    }
    fn connect(&self, url: &Url) -> Result<Stream, String> {
        let Some(suite) = &self.suite else {
            let c = TcpStream::connect(&self.server).map_err(|e| e.to_string())?;
            *self.line.lock().expect("no thread panics") = c.try_clone().ok();
            return Ok(Stream::Open(c));
        };
        let is_safe = is_safe_port(url.port).ok_or("nobody listens there")?;
        if is_safe != (url.scheme == "https") {
            return Err("the server speaks otherwise at this port".into());
        }
        let host = self.server.rsplit_once(':').map_or(&*self.server, |s| s.0);
        let c = TcpStream::connect((host, url.port.unwrap_or(0))).map_err(|e| e.to_string())?;
        *self.line.lock().expect("no thread panics") = c.try_clone().ok();
        if !is_safe {
            return Ok(Stream::Open(c));
        }
        let name = url.hostname().trim_end_matches('.').to_string();
        let name = ServerName::try_from(name).map_err(|e| e.to_string())?;
        let safe = ClientConnection::new(trust(suite)?, name).map_err(|e| e.to_string())?;
        Ok(Stream::Safe(Box::new(StreamOwned::new(safe, c))))
    }
    fn send(&self, url: &Url, why: &Why) -> Result<Stream, String> {
        let text = |e: std::io::Error| e.to_string();
        let r = &self.request;
        let from = clock::now();
        let mut c = self.connect(url)?;
        let to = clock::now();
        self.pass(Passed::Line {
            from,
            safe: matches!(c, Stream::Safe(_)).then_some(to),
            to,
            speaks: "http/1.1".into(),
        });
        let mut list = r.headers.clone();
        let mut add = |k: &str, v: String| {
            if !list.iter().any(|h| h.0.eq_ignore_ascii_case(k)) {
                list.push((k.into(), v));
            }
        };
        add("User-Agent", Options::default().user_agent);
        add("Accept-Language", "en-US,en;q=0.5".into());
        add("Accept-Encoding", "gzip, deflate".into());
        if !r.body.is_empty() || matches!(&*r.method, "POST" | "PUT") {
            add("Content-Length", r.body.len().to_string());
        }
        let all = {
            let mut jar = self.jar.lock().expect("no thread panics");
            jar.for_request(&url.href(), why)
        };
        if !all.is_empty() {
            add("Cookie", all);
        }
        let mut head = format!(
            "{} {}{} HTTP/1.1\r\nHost: {}\r\nConnection: keep-alive\r\n",
            r.method,
            url.pathname(),
            url.search(),
            url.host_text()
        );
        for (k, v) in &list {
            head.push_str(&format!("{k}: {v}\r\n"));
        }
        head.push_str("\r\n");
        // A character of a header stands for a byte.
        let head: Vec<u8> = head.chars().map(|c| c as u8).collect();
        self.pass(Passed::Asked(clock::now()));
        c.write_all(&head).map_err(text)?;
        let mut sent = 0;
        for part in r.body.chunks(1 << 16) {
            if c.write_all(part).is_err() {
                // The server may have answered without reading on.
                break;
            }
            sent += part.len();
            self.tell(Arrival::Sent(sent));
        }
        let _ = c.flush();
        // Nothing more is asked over this line, which the server would wait for
        // and keep it open.
        if let Stream::Open(line) = &c {
            let _ = line.shutdown(std::net::Shutdown::Write);
        }
        Ok(c)
    }
    /// Tells the body as it comes, and gives it as a whole.
    fn body(&self, head: &Head, mut c: BufReader<Stream>) -> Result<Vec<u8>, String> {
        let find = |n| head.header(n).unwrap_or("").to_ascii_lowercase();
        let (mut packed, mut whole) = (Vec::new(), Vec::new());
        let encoding = find("content-encoding");
        let compressed = needs_unpacking(&encoding);
        let mut give = |d: Vec<u8>| {
            if !compressed {
                whole.extend_from_slice(&d);
                self.tell(Arrival::Data(d));
            } else {
                packed.extend(d);
            }
        };
        if find("transfer-encoding").contains("chunked") {
            loop {
                let mut line = String::new();
                c.read_line(&mut line).map_err(|e| e.to_string())?;
                let size = line.trim().split(';').next().unwrap_or("");
                let size = usize::from_str_radix(size, 16).map_err(|_| "a broken chunk")?;
                if size == 0 {
                    break;
                }
                let mut part = vec![0; size + 2];
                c.read_exact(&mut part).map_err(|e| e.to_string())?;
                part.truncate(size);
                give(part);
            }
        } else {
            let mut left = length(head)?;
            let mut part = vec![0; 1 << 16];
            while left != Some(0) {
                let most = left.unwrap_or(part.len()).min(part.len());
                let n = c.read(&mut part[..most]).map_err(|e| e.to_string())?;
                if n == 0 {
                    if left.is_some() {
                        return Err("the answer ended early".into());
                    }
                    break;
                }
                give(part[..n].to_vec());
                left = left.map(|l| l - n);
            }
        }
        if !packed.is_empty() {
            self.pass(Passed::Packed(packed.len()));
            whole = unpack(&encoding, &packed).ok_or("cannot be unpacked")?;
            self.tell(Arrival::Data(whole.clone()));
        }
        Ok(whole)
    }
}
/// How long an answer says that it is. A server that says it more than once has
/// to mean the same each time, and what is no number counts for nothing.
fn length(head: &Head) -> Result<Option<usize>, String> {
    let own = { &head.headers }.iter();
    let own = own.filter(|h| h.0.eq_ignore_ascii_case("content-length"));
    let mut all = own.flat_map(|h| h.1.split(',')).map(str::trim);
    let Some(first) = all.next() else {
        return Ok(None);
    };
    if all.any(|other| other != first) {
        return Err("two lengths for one answer".into());
    }
    let is_number = first.bytes().all(|b| b.is_ascii_digit());
    Ok(first.parse().ok().filter(|_| is_number))
}
fn answer(head: &Head, body: Vec<u8>) -> Answer {
    Answer {
        status: head.status,
        url: head.url.clone(),
        headers: head.headers.clone(),
        body,
    }
}
fn read_head(c: &mut BufReader<Stream>) -> Result<Head, String> {
    let mut lines = Vec::new();
    loop {
        let mut line = Vec::new();
        let n = c.read_until(b'\n', &mut line).map_err(|e| e.to_string())?;
        if n == 0 {
            break;
        }
        while matches!(line.last(), Some(b'\n' | b'\r')) {
            line.pop();
        }
        if line.is_empty() {
            break;
        }
        let line: String = line.iter().map(|&b| char::from(b)).collect();
        // A line that begins with a space goes on with the one before it.
        match lines.last_mut() {
            Some(last) if line.starts_with([' ', '\t']) => {
                let last: &mut String = last;
                last.push(' ');
                last.push_str(line.trim_start());
            }
            _ => lines.push(line),
        }
    }
    let mut lines = lines.into_iter();
    let first = lines.next().ok_or("no answer")?;
    let mut words = first.splitn(3, ' ').skip(1);
    let status = words.next().and_then(|s| s.parse().ok());
    Ok(Head {
        status: status.ok_or("a broken answer")?,
        reason: words.next().unwrap_or("").into(),
        url: String::new(),
        headers: lines
            .filter_map(|l| {
                let (k, v) = l.split_once(':')?;
                Some((k.to_string(), v.trim_matches([' ', '\t']).to_string()))
            })
            .collect(),
    })
}
/// More than this no body unpacks to.
const UNPACKED: usize = 256 << 20;
fn unpack_brotli(mut d: &[u8]) -> Option<Vec<u8>> {
    use kobo_page::streams::compress::{Decompressor, Format};
    let (mut with, mut all) = (Decompressor::new(Format::Brotli), Vec::new());
    while !with.is_done() {
        let mut out = Vec::new();
        let more = with.push(&mut d, &mut out).ok()?;
        all.append(&mut out);
        if !more {
            return None;
        }
    }
    Some(all)
}
/// Keep compressed data out of the stream until decoding succeeds.
/// The response headers have already been delivered at this point.
fn needs_unpacking(encoding: &str) -> bool {
    matches!(encoding, "gzip" | "x-gzip" | "deflate" | "br") || crate::zstd::is_zstd(encoding)
}
/// Undoes what a server has packed with. Of gzip and deflate it looks which it
/// is.
pub fn unpack(encoding: &str, d: &[u8]) -> Option<Vec<u8>> {
    if encoding == "br" {
        return unpack_brotli(d);
    }
    if crate::zstd::is_zstd(encoding) {
        return crate::zstd::expand(d, UNPACKED).ok();
    }
    use miniz_oxide::inflate::{decompress_to_vec, decompress_to_vec_zlib};
    if !d.starts_with(&[0x1f, 0x8b]) {
        return decompress_to_vec_zlib(d)
            .or_else(|_| decompress_to_vec(d))
            .ok();
    }
    let flags = *d.get(3)?;
    let mut at = 10;
    if flags & 4 != 0 {
        at += 2 + usize::from(*d.get(at)?) + (usize::from(*d.get(at + 1)?) << 8);
    }
    for bit in [8, 16] {
        if flags & bit != 0 {
            at += d.get(at..)?.iter().position(|&b| b == 0)? + 1;
        }
    }
    if flags & 2 != 0 {
        at += 2;
    }
    decompress_to_vec(d.get(at..)?).ok()
}

#[cfg(test)]
mod tests {
    #[test]
    fn zstd_responses_wait_for_decoding_before_delivering_data() {
        for encoding in ["gzip", "x-gzip", "deflate", "br", "zstd", " ZSTD "] {
            assert!(super::needs_unpacking(encoding), "{encoding}");
        }
        for encoding in ["", "identity", "unknown"] {
            assert!(!super::needs_unpacking(encoding), "{encoding}");
        }
        assert!(super::unpack("zstd", b"not a zstd response").is_none());
        let body = [0x28, 0xb5, 0x2f, 0xfd, 0x20, 2, 0x11, 0, 0, b'o', b'k'];
        assert_eq!(super::unpack("zstd", &body).unwrap(), b"ok");
    }
}
