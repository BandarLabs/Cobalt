//! Signing in, staying signed in, and those who would make use of it: a server
//! that is several sites, and a reader that goes from page to page with one jar.

use crate::remote::{Call, Line};
use kobo_page::ask::Ask;
use kobo_page::cookies::Jar;
use kobo_page::live::{LivePage, Options, Status};
use kobo_page::net::{Arrival, Net, Request};
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::mpsc::{channel, Receiver, Sender};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

const HOME: &str = "http://www.home.test";
/// Lets people in at other sites.
const DOOR: &str = "http://door.test";
const EVIL: &str = "http://evil.test";

/// What was asked for, and with which cookies: `POST www.home.test/pay sid=1`.
type Heard = Arc<Mutex<Vec<String>>>;

/// Gives the head after the first line, and the body.
fn answer(method: &str, at: &str, cookies: &str) -> (String, String) {
    let is_in = cookies.contains("sid=1");
    let html = |s: &str| {
        (
            "200 OK\r\nContent-Type: text/html".to_string(),
            s.to_string(),
        )
    };
    let to = |code: u16, url: &str, more: &str| {
        (
            format!("{code} Moved\r\nLocation: {url}{more}"),
            String::new(),
        )
    };
    match (method, at) {
        ("GET", "www.home.test/enter") => html(
            "<form method=post action=/enter><input name=who value=me></form>
            <a href=http://door.test/ask>By way of the door</a>",
        ),
        ("POST", "www.home.test/enter") => to(
            303,
            "/",
            "\r\nSet-Cookie: sid=1; HttpOnly; Path=/\r\nSet-Cookie: shy=1; SameSite=Strict; Path=/",
        ),
        // What the page looks like tells whether one is signed in.
        ("GET", "www.home.test/") => {
            let who = if is_in { "Hello me" } else { "Hello stranger" };
            html(&format!("<p>{who}</p><script src=/own.js></script><img src=/own.png>"))
        }
        ("GET", "www.home.test/leave") => to(
            302,
            "/",
            "\r\nSet-Cookie: sid=; Max-Age=0; Path=/",
        ),
        // The way through another site and back, first by a step, then by a
        // form that sends itself.
        ("GET", "door.test/ask") => to(302, "http://door.test/form", "\r\nSet-Cookie: door=1"),
        ("GET", "door.test/form") => html(
            "<form method=post action=http://www.home.test/back><input name=yes value=1></form>
            <script>document.forms[0].submit()</script>",
        ),
        ("POST", "www.home.test/back") => {
            let word = if cookies.contains("began=1") { "/enter-now" } else { "/lost" };
            to(303, word, "")
        }
        ("GET", "www.home.test/begin") => {
            to(302, "http://door.test/ask", "\r\nSet-Cookie: began=1; Path=/")
        }
        ("GET", "www.home.test/enter-now") => to(302, "/", "\r\nSet-Cookie: sid=1; Path=/"),
        // Somebody with bad intentions, who tries what a page can do.
        ("GET", "evil.test/") => html(
            "<img src=http://www.home.test/pay?img><script src=http://www.home.test/pay?js></script>
            <link rel=stylesheet href=http://www.home.test/pay?css>
            <iframe src=http://www.home.test/framed></iframe>
            <script>
                const all = { credentials: 'include' };
                fetch('http://www.home.test/', all)
                    .then(r => r.text()).then(t => document.title = t, () => 0);
                fetch('http://www.home.test/pay?blind', { mode: 'no-cors', method: 'POST', ...all });
                const x = new XMLHttpRequest;
                x.open('GET', 'http://www.home.test/pay?xhr'); x.withCredentials = true; x.send();
            </script>",
        ),
        ("GET", "evil.test/forge") => html(
            "<form method=post action=http://www.home.test/pay><input name=sum value=100></form>
            <script>document.forms[0].submit()</script>",
        ),
        // Allows anybody to read, so that only the cookies protect it.
        ("GET", "www.home.test/framed") => html(
            "<script src=/own-in-frame.js></script>
            <script>parent.postMessage('[' + document.cookie + ']', '*')</script>",
        ),
        // A page that has something of others in it.
        ("GET", "www.home.test/news") => {
            html("<img src=http://track.test/dot.png><script src=http://track.test/t.js></script>")
        }
        (_, a) if a.starts_with("track.test/") => (
            "200 OK\r\nContent-Type: text/javascript\r\nSet-Cookie: seen=1; Max-Age=9999".into(),
            String::new(),
        ),
        _ => ("200 OK\r\nContent-Type: text/plain".into(), String::new()),
    }
}
fn serve_one(c: &TcpStream, heard: &Heard) -> Option<()> {
    let mut from = BufReader::new(c);
    let mut lines = Vec::new();
    loop {
        let mut line = String::new();
        from.read_line(&mut line).ok()?;
        if line.trim().is_empty() {
            break;
        }
        lines.push(line.trim().to_string());
    }
    let header = |name: &str| {
        let mut all = lines.iter().filter_map(|l| l.split_once(": "));
        all.find(|h| h.0.eq_ignore_ascii_case(name))
            .map_or("", |h| h.1)
    };
    let mut body = vec![0; header("content-length").parse().unwrap_or(0)];
    from.read_exact(&mut body).ok()?;
    let mut words = lines.first()?.split(' ');
    let (method, path) = (words.next()?, words.next()?);
    let (at, cookies) = (format!("{}{path}", header("host")), header("cookie"));
    let said = format!("{method} {at} {cookies}");
    heard.lock().ok()?.push(said.trim_end().into());
    let (head, body) = answer(method, &at, cookies);
    let size = body.len();
    let mut to = c;
    let all =
        format!("HTTP/1.1 {head}\r\nContent-Length: {size}\r\nConnection: close\r\n\r\n{body}");
    to.write_all(all.as_bytes()).ok()
}

/// The connection of one page.
struct Wires {
    server: String,
    jar: Arc<Mutex<Jar>>,
    into: Sender<(u64, Arrival)>,
    from: Receiver<(u64, Arrival)>,
    open: usize,
}
impl Net for Wires {
    fn start(&mut self, id: u64, request: Request) {
        self.open += 1;
        let call = Call {
            server: self.server.clone(),
            id,
            request,
            jar: self.jar.clone(),
            line: Line::default(),
            out: self.into.clone(),
        };
        std::thread::spawn(|| call.run());
    }
    fn cancel(&mut self, _: u64) {}
    fn poll(&mut self, wait: Duration) -> Option<(u64, Arrival)> {
        let got = self.from.recv_timeout(wait).ok()?;
        if matches!(got.1, Arrival::Done | Arrival::Failed(_)) {
            self.open -= 1;
        }
        Some(got)
    }
    fn busy(&self) -> bool {
        self.open > 0
    }
}

struct Reader {
    server: String,
    heard: Heard,
    jar: Arc<Mutex<Jar>>,
    page: Option<LivePage>,
}
impl Reader {
    fn new() -> Reader {
        let listener = TcpListener::bind("127.0.0.1:0").expect("a port is free");
        let server = listener.local_addr().expect("it is bound").to_string();
        let heard = Heard::default();
        let to = heard.clone();
        std::thread::spawn(move || {
            for c in listener.incoming().flatten() {
                serve_one(&c, &to);
            }
        });
        Reader {
            server,
            heard,
            jar: Arc::default(),
            page: None,
        }
    }
    fn net(&self) -> Wires {
        let (into, from) = channel();
        Wires {
            server: self.server.clone(),
            jar: self.jar.clone(),
            into,
            from,
            open: 0,
        }
    }
    /// Shows a page, and those that it leads to by itself.
    fn show(&mut self, request: Request) {
        let mut next = Some(request);
        while let Some(request) = next.take() {
            let mut net = self.net();
            net.start(0, request);
            let (mut url, mut body) = (String::new(), Vec::new());
            while let Some((_, a)) = net.poll(Duration::from_secs(20)) {
                match a {
                    Arrival::Head(h) => url = h.url,
                    Arrival::Data(d) => body.extend(d),
                    Arrival::Done => break,
                    _ => {}
                }
            }
            let options = Options {
                frames: kobo_page::live::Frames::All,
                ..Options::default()
            };
            let mut p = LivePage::new(&url, options, Box::new(self.net()));
            crate::driver::share_cookies(&mut p.vm, self.jar.clone());
            p.read_bytes(&body);
            p.end();
            next = settle(&mut p);
            self.page = Some(p);
        }
    }
    fn open(&mut self, url: &str) {
        self.show(Request::by_hand(url));
    }
    fn does(&mut self, script: &str) {
        let p = self.page.as_mut().expect("a page is shown");
        p.eval(script).expect("the script runs");
        if let Some(next) = settle(p) {
            self.show(next);
        }
    }
    fn says(&mut self, script: &str) -> String {
        let p = self.page.as_mut().expect("a page is shown");
        p.eval(script).expect("the script runs")
    }
    /// What the server has heard since the last time, in order of the alphabet,
    /// as pictures and scripts come as they like.
    fn heard(&self) -> Vec<String> {
        let mut all = std::mem::take(&mut *self.heard.lock().expect("no thread panics"));
        all.sort();
        all
    }
}
/// Lets a page do what it does until nothing more happens or it leads
/// elsewhere.
fn settle(p: &mut LivePage) -> Option<Request> {
    let end = Instant::now() + Duration::from_secs(20);
    while Instant::now() < end {
        let status = p.step(Duration::from_millis(20));
        for a in p.asks() {
            if let Ask::Go(to) = a {
                return Some(to.request());
            }
        }
        if matches!(status, Status::Idle | Status::Stopped) {
            break;
        }
    }
    None
}
fn signed_in() -> Reader {
    let mut r = Reader::new();
    r.open(&format!("{HOME}/enter"));
    r.does("document.forms[0].submit()");
    assert_eq!(
        r.says("document.querySelector('p').textContent"),
        "Hello me"
    );
    r
}

#[test]
fn whoever_signs_in_stays_so_on_all_pages_of_the_site() {
    let mut r = signed_in();
    let both = "sid=1; shy=1";
    let own = [
        format!("GET www.home.test/ {both}"),
        format!("GET www.home.test/own.js {both}"),
        format!("GET www.home.test/own.png {both}"),
    ];
    let mut first = vec!["GET www.home.test/enter".to_string()];
    first.extend(own.clone());
    first.push("POST www.home.test/enter".into());
    first.sort();
    assert_eq!(r.heard(), first);
    // A script sees none that is for the server only.
    assert_eq!(r.says("document.cookie"), "shy=1");
    // After the program was ended and begun again.
    let kept = r.jar.lock().expect("no thread panics").write();
    let mut again = Reader::new();
    again.jar = Arc::new(Mutex::new(Jar::read(&kept)));
    again.open(&format!("{HOME}/"));
    assert_eq!(again.heard(), own);
    again.open(&format!("{HOME}/leave"));
    assert_eq!(
        again.says("document.querySelector('p').textContent"),
        "Hello stranger"
    );
}
#[test]
fn signing_in_by_way_of_another_site_works() {
    let mut r = Reader::new();
    r.open(&format!("{HOME}/begin"));
    assert_eq!(
        r.says("document.querySelector('p').textContent"),
        "Hello me"
    );
    let heard = r.heard();
    assert!(
        heard.contains(&"POST www.home.test/back began=1".into()),
        "{heard:?}"
    );
    assert!(
        heard.contains(&"GET door.test/form door=1".into()),
        "{heard:?}"
    );
}
#[test]
fn a_page_of_another_site_can_do_nothing_as_whoever_is_signed_in() {
    let mut r = signed_in();
    r.heard();
    r.open(&format!("{EVIL}/"));
    let heard = r.heard();
    assert!(heard.len() >= 8, "{heard:?}");
    assert!(
        !heard.iter().any(|h| h.contains("sid") || h.contains("shy")),
        "{heard:?}"
    );
    assert_eq!(r.says("document.title"), "");
}
#[test]
fn a_page_in_a_frame_of_another_site_has_no_cookies_either() {
    let mut r = signed_in();
    r.open(&format!("{EVIL}/forge-nothing"));
    r.does(
        "var got; onmessage = e => got = e.data;
        const f = document.createElement('iframe'); f.src = 'http://www.home.test/framed';
        document.documentElement.append(f)",
    );
    assert_eq!(r.says("got"), "[]");
}
#[test]
fn a_forged_form_carries_nothing_once_the_cookie_is_older_than_two_minutes() {
    let mut r = signed_in();
    // What was kept counts as older.
    let kept = r.jar.lock().expect("no thread panics").write();
    *r.jar.lock().expect("no thread panics") = Jar::read(&kept);
    r.heard();
    r.open(&format!("{EVIL}/forge"));
    assert_eq!(r.heard(), ["GET evil.test/forge", "POST www.home.test/pay"]);
}
#[test]
fn a_link_from_another_site_finds_one_signed_in_but_for_the_strict_ones() {
    let mut r = signed_in();
    r.open(&format!("{DOOR}/links"));
    r.heard();
    r.does("location = 'http://www.home.test/'");
    assert!(r.heard().contains(&"GET www.home.test/ sid=1".into()));
    assert_eq!(
        r.says("document.querySelector('p').textContent"),
        "Hello me"
    );
}
#[test]
fn whoever_counts_visitors_on_many_sites_leaves_nothing() {
    let mut r = signed_in();
    r.open(&format!("{HOME}/news"));
    r.open(&format!("{HOME}/news"));
    let heard = r.heard();
    assert!(heard.contains(&"GET track.test/t.js".into()), "{heard:?}");
    assert!(!heard.iter().any(|h| h.contains("seen")), "{heard:?}");
}
