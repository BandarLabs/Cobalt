//! Requests to a real test server, each on a thread of its own, told of as
//! they go on. The server is always the one given; the test only sees the names
//! it uses.

use kobo_page::cookies::{Jar, Why};
use kobo_page::live::Options;
use kobo_page::net::{Arrival, Head, Request};
use kobo_page::url::Url;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{Shutdown, TcpStream};
use std::sync::mpsc::Sender;
use std::sync::{Arc, Mutex};

/// The connection of a request that is going on, so that it can be cut.
pub type Line = Arc<Mutex<Option<TcpStream>>>;
pub fn cut(line: &Line) {
    if let Some(c) = &*line.lock().expect("no thread panics") {
        let _ = c.shutdown(Shutdown::Both);
    }
}

pub struct Call {
    pub server: String,
    pub id: u64,
    pub request: Request,
    pub jar: Arc<Mutex<Jar>>,
    pub line: Line,
    pub out: Sender<(u64, Arrival)>,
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
    fn exchange(&mut self) -> Result<(), String> {
        let mut why = self.request.why();
        for _ in 0..20 {
            let url = Url::parse(&self.request.url, None).ok_or("not an address")?;
            let mut c = BufReader::new(self.send(&url, &why)?);
            let mut head = read_head(&mut c)?;
            while head.status < 200 {
                head = read_head(&mut c)?;
            }
            head.url = url.href();
            {
                let mut jar = self.jar.lock().expect("no thread panics");
                jar.answered(&url.href(), &head.headers, &why);
            }
            let to = head.header("location");
            let moved = matches!(head.status, 301 | 302 | 303 | 307 | 308);
            if let (true, true, Some(to)) = (self.request.follow, moved, to) {
                let r = &mut self.request;
                r.url = Url::parse(to, Some(&url)).ok_or("bad redirect")?.href();
                if head.status == 303 || (r.method == "POST" && head.status < 303) {
                    r.method = "GET".into();
                    r.body = Default::default();
                }
                why = why.through(&url.href(), &r.method);
                continue;
            }
            let none = self.request.method == "HEAD" || matches!(head.status, 204 | 304);
            self.tell(Arrival::Head(head.clone()));
            return if none { Ok(()) } else { self.body(&head, c) };
        }
        Err("too many redirects".into())
    }
    fn send(&self, url: &Url, why: &Why) -> Result<TcpStream, String> {
        let text = |e: std::io::Error| e.to_string();
        let r = &self.request;
        // The server's second port is the one after its first, as in the names.
        let mut server = self.server.clone();
        if let (Some(8001), Some((host, port))) = (url.port, self.server.rsplit_once(':')) {
            let port: u16 = port.parse().map_err(|_| "a server without a port")?;
            server = format!("{host}:{}", port + 1);
        }
        let mut c = TcpStream::connect(server).map_err(text)?;
        *self.line.lock().expect("no thread panics") = c.try_clone().ok();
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
            "{} {}{} HTTP/1.1\r\nHost: {}\r\nConnection: close\r\n",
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
        Ok(c)
    }
    fn body(&self, head: &Head, mut c: BufReader<TcpStream>) -> Result<(), String> {
        let find = |n| head.header(n).unwrap_or("").to_ascii_lowercase();
        let mut packed = Vec::new();
        let encoding = find("content-encoding");
        let mut give = |d: Vec<u8>| {
            if encoding.is_empty() || encoding == "identity" {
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
            let mut left: Option<usize> = find("content-length").trim().parse().ok();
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
            self.tell(Arrival::Data(unpack(&packed).ok_or("cannot be unpacked")?));
        }
        Ok(())
    }
}
fn read_head(c: &mut BufReader<TcpStream>) -> Result<Head, String> {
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
/// Undoes gzip or deflate, whichever it is.
fn unpack(d: &[u8]) -> Option<Vec<u8>> {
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
