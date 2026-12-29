//! A small server for `WebSocket`, which answers as those of the test suite
//! do, and the connections to it.
//!
//! Both sides only do what the tests need of them, but they do it over a real
//! connection on this machine, so that either can be tried against another.

use kobo_page::ask::{Frame, Socket};
use kobo_page::cookies::{Jar, Why};
use kobo_page::digest::{digest, Sha};
use kobo_page::encoding::base64;
use kobo_page::sockets::News;
use std::collections::HashMap;
use std::io::{self, BufRead, BufReader, Read, Write};
use std::net::{Shutdown, TcpListener, TcpStream};
use std::sync::mpsc::{channel, Receiver, Sender};
use std::sync::{Arc, Mutex};
use std::time::Duration;

const TEXT: u8 = 1;
const BYTES: u8 = 2;
const CLOSE: u8 = 8;
const PING: u8 = 9;
const PONG: u8 = 10;
/// Nothing in the tests is larger.
const LARGEST: u64 = 64 << 20;
/// How long the other side may take to agree that it is over.
const PATIENCE: Duration = Duration::from_secs(5);

fn accept_of(key: &str) -> String {
    let text = format!("{key}258EAFA5-E914-47DA-95CA-C5AB0DC85B11");
    let sha = Sha::named("SHA-1").expect("it is known");
    base64(&digest(sha, text.as_bytes()))
}
fn wrong(why: &str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, why)
}

fn write_frame(
    out: &mut impl Write,
    kind: u8,
    body: &[u8],
    mask: Option<[u8; 4]>,
) -> io::Result<()> {
    let mut head = vec![128 | kind];
    let bit = if mask.is_some() { 128 } else { 0 };
    match body.len() {
        n @ 0..=125 => head.push(bit | n as u8),
        n @ 126..=0xffff => {
            head.push(bit | 126);
            head.extend((n as u16).to_be_bytes());
        }
        n => {
            head.push(bit | 127);
            head.extend((n as u64).to_be_bytes());
        }
    }
    if let Some(m) = mask {
        head.extend(m);
        head.extend(body.iter().zip(m.iter().cycle()).map(|(b, m)| b ^ m));
    } else {
        head.extend(body);
    }
    out.write_all(&head)?;
    out.flush()
}
/// The next message or control frame, put together from its parts.
struct Reader<R> {
    from: R,
    kind: u8,
    parts: Vec<u8>,
    /// Those of a client are masked, and only those.
    masked: bool,
}
impl<R: Read> Reader<R> {
    fn new(from: R, masked: bool) -> Self {
        Reader {
            from,
            kind: 0,
            parts: Vec::new(),
            masked,
        }
    }
    fn next(&mut self) -> io::Result<(u8, Vec<u8>)> {
        loop {
            let mut head = [0; 2];
            self.from.read_exact(&mut head)?;
            let (last, kind) = (head[0] & 128 != 0, head[0] & 15);
            if head[0] & 0x70 != 0 || (head[1] & 128 != 0) != self.masked {
                return Err(wrong("bits that mean nothing here"));
            }
            let mut size = u64::from(head[1] & 127);
            if size >= 126 {
                let mut more = [0; 8];
                let n = if size == 126 { 2 } else { 8 };
                self.from.read_exact(&mut more[8 - n..])?;
                size = u64::from_be_bytes(more);
            }
            if size > LARGEST || (kind >= 8 && (size > 125 || !last)) {
                return Err(wrong("too large"));
            }
            let mut mask = [0; 4];
            if self.masked {
                self.from.read_exact(&mut mask)?;
            }
            let mut body = vec![0; size as usize];
            self.from.read_exact(&mut body)?;
            for (b, m) in body.iter_mut().zip(mask.iter().cycle()) {
                *b ^= m;
            }
            match kind {
                0 if self.kind != 0 => {}
                TEXT | BYTES if self.kind == 0 => self.kind = kind,
                CLOSE | PING | PONG => return Ok((kind, body)),
                _ => return Err(wrong("a part of nothing")),
            }
            self.parts.extend(body);
            if last {
                let kind = std::mem::take(&mut self.kind);
                return Ok((kind, std::mem::take(&mut self.parts)));
            }
        }
    }
}
fn close_body(code: Option<u16>, reason: &str) -> Vec<u8> {
    let mut b = code.map_or(Vec::new(), |c| c.to_be_bytes().to_vec());
    if code.is_some() {
        b.extend(reason.as_bytes());
    }
    b
}
type Headers = HashMap<String, String>;
/// The first line and the headers of a request or an answer.
fn read_head(from: &mut impl BufRead) -> io::Result<(String, Vec<(String, String)>)> {
    let mut lines = Vec::new();
    loop {
        let mut line = Vec::new();
        if from.read_until(b'\n', &mut line)? == 0 || lines.len() > 200 {
            return Err(wrong("no end of the headers"));
        }
        let line = String::from_utf8_lossy(&line).trim_end().to_string();
        if line.is_empty() {
            break;
        }
        lines.push(line);
    }
    if lines.is_empty() {
        return Err(wrong("nothing was said"));
    }
    let first = lines.remove(0);
    let headers = lines.iter().filter_map(|l| l.split_once(':'));
    let headers = headers.map(|(k, v)| (k.trim().to_ascii_lowercase(), v.trim().into()));
    Ok((first, headers.collect()))
}

// ---- The server ----

/// Listens on a port of its own until the program ends.
pub fn serve() -> io::Result<u16> {
    let listener = TcpListener::bind("127.0.0.1:0")?;
    let port = listener.local_addr()?.port();
    std::thread::spawn(move || {
        for s in listener.incoming().flatten() {
            std::thread::spawn(move || drop(answer(s)));
        }
    });
    Ok(port)
}
fn answer(stream: TcpStream) -> io::Result<()> {
    let mut from = BufReader::new(stream.try_clone()?);
    let mut to = stream.try_clone()?;
    let (first, headers) = read_head(&mut from)?;
    let headers: Headers = headers.into_iter().collect();
    let path = first.split(' ').nth(1).unwrap_or("/").to_string();
    let (path, query) = path.split_once('?').unwrap_or((&path, ""));
    let name = path.trim_start_matches('/');
    let header = |k: &str| headers.get(k).cloned();
    let asked = header("sec-websocket-protocol").unwrap_or_default();
    let mut protocol = None;
    let mut more = String::new();
    match name {
        "echo" if asked.split(',').any(|p| p.trim() == "echo") => protocol = Some("echo"),
        "protocol" if !asked.is_empty() => protocol = Some(&*asked),
        "protocol_array" => protocol = asked.split(',').next().filter(|p| !p.is_empty()),
        "handshake_protocol" => protocol = Some("foobar"),
        "handshake_sleep_2" => std::thread::sleep(Duration::from_secs(2)),
        "sleep_10_v13" => std::thread::sleep(Duration::from_secs(10)),
        "invalid" => return to.write_all(b"FOO BAR BAZ\r\n\r\n"),
        "basic_auth" if header("authorization").as_deref() != Some("Basic Zm9vOmJhcg==") => {
            return to.write_all(b"HTTP/1.1 401 Unauthorized\r\nContent-Length: 0\r\n\r\n");
        }
        "set-cookie" => more = format!("Set-Cookie: ws_test_{query}=test; Path=/\r\n"),
        "set-cookie_http" => {
            more = format!("Set-Cookie: ws_test_{query}=test; Path=/; HttpOnly\r\n");
        }
        "simple_handshake" => more = "Set-Cookie: ws_test=test\r\n".into(),
        "echo"
        | "stash_responder"
        | "echo-cookie"
        | "echo-query"
        | "echo-query_v13"
        | "echo_close_data"
        | "echo_exit"
        | "echo_raw"
        | "empty-message"
        | "handshake_no_extensions"
        | "handshake_no_protocol"
        | "origin"
        | "passive-close-abort"
        | "delayed-passive-close"
        | "referrer"
        | "remote-close"
        | "wrong_accept_key"
        | "basic_auth"
        | "protocol"
        | "receive-many-with-backpressure" => {}
        _ => return to.write_all(b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\n\r\n"),
    }
    let accept = match name {
        "wrong_accept_key" => "thisisawrongacceptkey".into(),
        _ => accept_of(&header("sec-websocket-key").unwrap_or_default()),
    };
    if let Some(p) = protocol {
        more.push_str(&format!("Sec-WebSocket-Protocol: {p}\r\n"));
    }
    let mut head = format!(
        "HTTP/1.1 101 Switching Protocols\r\nUpgrade: websocket\r\nConnection: Upgrade\r\n\
        Sec-WebSocket-Accept: {accept}\r\n{more}\r\n"
    )
    .into_bytes();
    if name == "simple_handshake" {
        write_frame(&mut head, CLOSE, &close_body(Some(1001), "PASS"), None)?;
    }
    to.write_all(&head)?;
    let mut from = Reader::new(from, true);
    let say = |to: &mut TcpStream, t: &str| write_frame(to, TEXT, t.as_bytes(), None);
    let mut code = None;
    let mut reason = String::new();
    match name {
        "simple_handshake" => {
            from.next()?;
            return stream.shutdown(Shutdown::Both);
        }
        "echo-cookie" => say(&mut to, &header("cookie").unwrap_or("(none)".into()))?,
        "echo-query" | "echo-query_v13" => say(&mut to, query)?,
        // Whether it was asked is kept by the server of files.
        "stash_responder" => {
            while from.next()?.1 != b"echo" {}
            let mut stash = TcpStream::connect(("127.0.0.1", 8000))?;
            write!(
                stash,
                "GET /common/security-features/subresource/xhr.py?{query} HTTP/1.1\r\n\
                Host: web-platform.test:8000\r\nConnection: close\r\n\r\n"
            )?;
            std::io::copy(&mut stash, &mut std::io::sink())?;
            say(&mut to, "{\"status\": \"success\", \"result\": null}")?;
        }
        "origin" => say(&mut to, &header("origin").unwrap_or_default())?,
        "referrer" => {
            let from = header("referer").unwrap_or("MISSING AS PER FETCH".into());
            say(&mut to, &from)?;
        }
        "protocol" | "protocol_array" => say(&mut to, protocol.unwrap_or(""))?,
        "wrong_accept_key" => say(&mut to, "test")?,
        "remote-close" => {
            for (k, v) in query.split('&').filter_map(|p| p.split_once('=')) {
                match k {
                    "code" => code = v.parse().ok(),
                    "reason" => reason = v.replace('+', " "),
                    "abrupt" => {
                        write_frame(&mut to, PING, b"ping", None)?;
                        return stream.shutdown(Shutdown::Both);
                    }
                    _ => {}
                }
            }
        }
        "empty-message" => {
            let (_, m) = from.next()?;
            say(&mut to, if m.is_empty() { "pass" } else { "fail" })?;
        }
        "echo"
        | "echo_exit"
        | "echo_close_data"
        | "echo_raw"
        | "sleep_10_v13"
        | "passive-close-abort"
        | "delayed-passive-close"
        | "set-cookie"
        | "set-cookie_http"
        | "receive-many-with-backpressure" => loop {
            if name.starts_with("receive-many") {
                // Slowly enough for the other side to have to wait.
                std::thread::sleep(Duration::from_millis(100));
            }
            let (kind, m) = from.next()?;
            match kind {
                CLOSE => {
                    if name == "passive-close-abort" {
                        return stream.shutdown(Shutdown::Both);
                    }
                    if name == "delayed-passive-close" {
                        std::thread::sleep(Duration::from_secs(1));
                    }
                    // Those that say nothing of it answer with what came too.
                    write_frame(&mut to, CLOSE, &m, None)?;
                    return stream.shutdown(Shutdown::Write);
                }
                PING => write_frame(&mut to, PONG, &m, None)?,
                PONG => {}
                _ if name == "echo_raw" => {
                    if m == b"exit" {
                        break;
                    }
                    to.write_all(&m)?;
                }
                _ if name.starts_with("receive-many") => say(&mut to, &m.len().to_string())?,
                _ => {
                    if matches!(name, "echo" | "sleep_10_v13") {
                        write_frame(&mut to, kind, &m, None)?;
                    }
                    if m == b"Goodbye" || name.starts_with("set-cookie") {
                        code = (name == "echo").then_some(1000);
                        break;
                    }
                }
            }
        },
        _ => {}
    }
    let code = code.or_else(|| (name != "remote-close").then_some(1000));
    write_frame(&mut to, CLOSE, &close_body(code, &reason), None)?;
    while from.next()?.0 != CLOSE {}
    stream.shutdown(Shutdown::Both)
}

// ---- The other side ----

/// The connections of a page.
pub struct Lines {
    port: u16,
    jar: Arc<Mutex<Jar>>,
    open: HashMap<u32, Arc<Mutex<Line>>>,
    into: Sender<(u32, News)>,
    from: Receiver<(u32, News)>,
}
#[derive(Default)]
struct Line {
    stream: Option<TcpStream>,
    /// The script does not want it any more, or the end has been said.
    over: bool,
}
impl Lines {
    /// Everything goes to the server at this port, whatever its name.
    pub fn new(port: u16, jar: Arc<Mutex<Jar>>) -> Lines {
        let (into, from) = channel();
        Lines {
            port,
            jar,
            open: HashMap::new(),
            into,
            from,
        }
    }
    pub fn is_busy(&self) -> bool {
        !self.open.is_empty()
    }
    pub fn news(&mut self, wait: Duration) -> Option<(u32, News)> {
        let (id, news) = self.from.recv_timeout(wait).ok()?;
        if matches!(news, News::Closed { .. }) {
            self.open.remove(&id);
        }
        Some((id, news))
    }
    pub fn ask(&mut self, what: Socket) {
        let why = what.why().unwrap_or_default();
        match what {
            Socket::Open {
                id,
                url,
                protocols,
                origin,
                ..
            } => {
                let line: Arc<Mutex<Line>> = Arc::default();
                self.open.insert(id, line.clone());
                let (port, jar, into) = (self.port, self.jar.clone(), self.into.clone());
                std::thread::spawn(move || {
                    let call = Call {
                        url,
                        protocols,
                        origin,
                        why,
                        jar,
                        line: line.clone(),
                    };
                    let end = call.run(port, &mut |n| drop(into.send((id, n))));
                    line.lock().expect("no thread panics").over = true;
                    let end = end.unwrap_or(News::Closed {
                        clean: false,
                        code: 1006,
                        reason: String::new(),
                    });
                    drop(into.send((id, end)));
                });
            }
            Socket::Send { id, frame } => {
                let (kind, body) = match &frame {
                    Frame::Text(t) => (TEXT, t.as_bytes()),
                    Frame::Bytes(b) => (BYTES, &b[..]),
                };
                self.write(id, kind, body);
                let _ = self.into.send((id, News::Sent(frame.len())));
            }
            Socket::Close { id, code, reason } => {
                self.write(id, CLOSE, &close_body(code, &reason));
                if let Some(l) = self.open.get(&id) {
                    let mut l = l.lock().expect("no thread panics");
                    l.over = true;
                    if let Some(s) = &l.stream {
                        let _ = s.set_read_timeout(Some(PATIENCE));
                    }
                }
            }
        }
    }
    fn write(&self, id: u32, kind: u8, body: &[u8]) {
        let Some(l) = self.open.get(&id) else { return };
        let l = l.lock().expect("no thread panics");
        if let Some(s) = l.stream.as_ref().filter(|_| !l.over) {
            let _ = write_frame(&mut &*s, kind, body, Some([7, 1, 200, 31]));
        }
    }
}
struct Call {
    url: String,
    protocols: Vec<String>,
    origin: String,
    why: Why,
    jar: Arc<Mutex<Jar>>,
    line: Arc<Mutex<Line>>,
}
impl Call {
    /// Gives how it ended, or an error when it broke.
    fn run(&self, port: u16, tell: &mut dyn FnMut(News)) -> io::Result<News> {
        let after = self.url.split_once("://").ok_or(wrong("no address"))?.1;
        let at = after.find(['/', '?']).unwrap_or(after.len());
        let (host, path) = after.split_at(at);
        let path = path.split('#').next().unwrap_or("/");
        let (who, host) = host.rsplit_once('@').unwrap_or(("", host));
        if !host.contains("web-platform.test") || host.starts_with("nonexistent.") {
            return Err(wrong("no such host"));
        }
        // One after another is asked for, as those who connect should.
        static TURN: Mutex<()> = Mutex::new(());
        let turn = TURN.lock().expect("no thread panics");
        let stream = TcpStream::connect(("127.0.0.1", port))?;
        stream.set_nodelay(true)?;
        let scheme = match self.url.starts_with("wss:") {
            true => "https",
            false => "http",
        };
        let as_page = format!("{scheme}://{after}");
        let cookies = self
            .jar
            .lock()
            .expect("no thread panics")
            .for_request(&as_page, &self.why);
        let mut more = String::new();
        if !who.is_empty() {
            let who = base64(who.as_bytes());
            more.push_str(&format!("Authorization: Basic {who}\r\n"));
        }
        if !cookies.is_empty() {
            more.push_str(&format!("Cookie: {cookies}\r\n"));
        }
        if !self.protocols.is_empty() {
            let all = self.protocols.join(", ");
            more.push_str(&format!("Sec-WebSocket-Protocol: {all}\r\n"));
        }
        let key = base64(b"sixteen letters.");
        let origin = &self.origin;
        let head = format!(
            "GET {path} HTTP/1.1\r\nHost: {host}\r\nUpgrade: websocket\r\nConnection: Upgrade\r\n\
            Origin: {origin}\r\nSec-WebSocket-Key: {key}\r\nSec-WebSocket-Version: 13\r\n{more}\r\n"
        );
        (&stream).write_all(head.as_bytes())?;
        let mut from = BufReader::new(stream.try_clone()?);
        let (first, headers) = read_head(&mut from)?;
        drop(turn);
        self.jar
            .lock()
            .expect("no thread panics")
            .answered(&as_page, &headers, &self.why);
        let header = |k: &str| headers.iter().find(|h| h.0 == k).map(|h| h.1.clone());
        let status = first.split(' ').nth(1).unwrap_or("");
        let upgrade = header("upgrade").unwrap_or_default();
        if status != "101"
            || !upgrade.eq_ignore_ascii_case("websocket")
            || header("sec-websocket-accept") != Some(accept_of(&key))
        {
            return Err(wrong("the server does not want to"));
        }
        {
            let mut l = self.line.lock().expect("no thread panics");
            if l.over {
                return Err(wrong("nobody wants it any more"));
            }
            l.stream = Some(stream.try_clone()?);
        }
        tell(News::Opened {
            protocol: header("sec-websocket-protocol").unwrap_or_default(),
            extensions: String::new(),
        });
        let mut from = Reader::new(from, false);
        loop {
            let (kind, body) = from.next()?;
            match kind {
                TEXT => {
                    let t = String::from_utf8(body).map_err(|_| wrong("no text"))?;
                    tell(News::Message(Frame::Text(t)));
                }
                BYTES => tell(News::Message(Frame::Bytes(body))),
                PING => {
                    let l = self.line.lock().expect("no thread panics");
                    if !l.over {
                        write_frame(&mut &stream, PONG, &body, Some([1, 2, 3, 4]))?;
                    }
                }
                CLOSE => {
                    let code = match body.get(..2) {
                        Some(c) => u16::from_be_bytes([c[0], c[1]]),
                        None => 1005,
                    };
                    let reason = String::from_utf8(body.get(2..).unwrap_or(&[]).to_vec());
                    let reason = reason.map_err(|_| wrong("no text"))?;
                    let mut l = self.line.lock().expect("no thread panics");
                    if !std::mem::replace(&mut l.over, true) {
                        let same = &body[..body.len().min(2)];
                        let _ = write_frame(&mut &stream, CLOSE, same, Some([1, 2, 3, 4]));
                    }
                    return Ok(News::Closed {
                        clean: true,
                        code,
                        reason,
                    });
                }
                _ => {}
            }
        }
    }
}
