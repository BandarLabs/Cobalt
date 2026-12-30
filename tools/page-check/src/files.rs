//! The test server's files, straight from the checkout.
//!
//! Most tests only need files. Doing without a server for those makes a run
//! quicker and leaves nothing to start first. What a handler has to answer is
//! passed on to a real test server when one is given.

use crate::fresh::Fresh;
use crate::remote::{self, Call, Line, Way};
use kobo_page::cookies::Jar;
use kobo_page::net::{Arrival, Head, Net, Passed, Request};
use kobo_page::url::Url;
use std::cell::{Cell, RefCell};
use std::collections::{HashMap, VecDeque};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{channel, Receiver, Sender};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

pub const ORIGIN: &str = "http://web-platform.test:8000";
/// Where tests are that have to be on a safe address. What is asked for there
/// goes to the server's first port, as nobody can listen on the way to it.
pub const SAFE_ORIGIN: &str = "https://web-platform.test:8443";

/// What the tests of names and roles bring in.
const NAMES: &str = "/wai-aria/scripts/aria-utils.js";
/// What the tests' driver asks for in any window to have all cookies forgotten.
const FORGET: &str = "/resources/testdriver-vendor.js?forget";

/// Names and values that go before a body.
type Heads = Vec<(String, String)>;
pub struct Files {
    pub suite: PathBuf,
    pub server: Option<String>,
    ready: VecDeque<(u64, Arrival)>,
    /// What the server is asked for now.
    open: HashMap<u64, Line>,
    pub jar: Arc<Mutex<Jar>>,
    kept: Arc<Mutex<Fresh>>,
    into: Sender<(u64, Arrival)>,
    from: Receiver<(u64, Arrival)>,
    way: Way,
    /// Answers a test wants to come late, and when each does by the page's
    /// clock, which jumps ahead when nothing else is left to do.
    late: Vec<(Instant, u64, Arrival)>,
    pub clock: Rc<Clock>,
    /// What pages have left for each other at the dispatcher, by its number.
    mail: RefCell<HashMap<String, VecDeque<Vec<u8>>>>,
}
#[derive(Default)]
pub struct Clock {
    pub now: Cell<Option<Instant>>,
    /// When the next late answer comes.
    pub next: Cell<Option<Instant>>,
    /// The real server is being asked.
    pub is_open: Cell<bool>,
}

/// What a test asks the server to do to a file, after `pipe=`.
#[derive(Default)]
struct Pipe {
    /// Seconds before the answer.
    delay: f64,
    status: Option<u16>,
    /// The last says that one stands beside others of its name.
    headers: Vec<(String, String, bool)>,
}
/// `None` when it asks for something only the real server does.
fn pipe(query: &str) -> Option<Pipe> {
    let mut all = Pipe::default();
    let steps = query
        .trim_start_matches('?')
        .split('&')
        .find_map(|p| p.strip_prefix("pipe="));
    let Some(steps) = steps else {
        return Some(all);
    };
    for step in decode(steps).split('|') {
        let (name, rest) = step.split_once('(').unwrap_or((step, ")"));
        let args = rest.trim_end().strip_suffix(')')?;
        match name.trim() {
            "sub" => {}
            "trickle" => {
                let waits = args.split(':').filter_map(|a| a.strip_prefix('d'));
                all.delay += waits.filter_map(|d| d.parse::<f64>().ok()).sum::<f64>();
            }
            "status" => all.status = Some(args.parse().ok()?),
            "header" => {
                let (k, v) = args.split_once(',')?;
                let words = [",True", ",true", ",1"];
                let more = words.iter().find_map(|w| v.trim().strip_suffix(w));
                let value = more.unwrap_or(v).trim();
                // The server takes what is after another comma for the third of
                // its words, and falls over it.
                let mut parts = value.split(',').rev().skip(1);
                if parts.any(|before| !before.ends_with('\\')) {
                    return None;
                }
                all.headers
                    .push((k.trim().into(), value.into(), more.is_some()));
            }
            _ => return None,
        }
    }
    Some(all)
}

/// The scripts that a test asks to have before it, and what else its page has
/// in its head.
fn around(text: &str) -> (Vec<String>, String) {
    let (mut scripts, mut head) = (Vec::new(), String::new());
    for line in text.lines().filter_map(|l| l.strip_prefix("// META: ")) {
        if let Some(s) = line.strip_prefix("script=") {
            scripts.push(s.to_string());
        } else if let Some(t) = line.strip_prefix("title=") {
            head.push_str(&format!("<title>{t}</title>\n"));
        } else if line == "timeout=long" {
            head.push_str("<meta name=\"timeout\" content=\"long\">\n");
        }
    }
    (scripts, head)
}

/// testharness.js reads timeout metadata as it loads. Support scripts run
/// after the harness has been installed.
fn window_head(text: &str, harness: &str) -> String {
    let (scripts, mut head) = around(text);
    head.push_str(harness);
    for s in scripts {
        head.push_str(&format!("<script src=\"{s}\"></script>\n"));
    }
    head
}

#[test]
fn generated_pages_declare_timeouts_before_loading_the_harness() {
    let head = window_head(
        "// META: script=helper.js\n// META: timeout=long",
        "HARNESS",
    );
    assert_eq!(
        head,
        "<meta name=\"timeout\" content=\"long\">\nHARNESS<script src=\"helper.js\"></script>\n"
    );
}

const REPORT: &str = r#"
setup({ output: false });
add_completion_callback(function (tests, status) {
  var out = [status.status + "\x1f" + (status.message || "")];
  for (var i = 0; i < tests.length; i++) {
    out.push(tests[i].status + "\x1f" + tests[i].name + "\x1f" + (tests[i].message || ""));
  }
  __report(out.join("\x1e"));
});
"#;

impl Files {
    pub fn new(suite: PathBuf, server: Option<String>) -> Files {
        let (into, from) = channel();
        Files {
            suite,
            server,
            ready: VecDeque::new(),
            open: HashMap::new(),
            jar: Arc::default(),
            kept: Arc::default(),
            into,
            from,
            way: Way::default(),
            late: Vec::new(),
            clock: Rc::default(),
            mail: RefCell::default(),
        }
    }
    fn note_next(&self) {
        self.clock.next.set(self.late.first().map(|x| x.0));
    }
    /// The body of a file with its headers, or a page made for a script.
    pub fn get(&self, origin: &str, path: &str, query: &str) -> Option<(Vec<u8>, Heads)> {
        let kind = |t: &str| vec![("Content-Type".to_string(), t.to_string())];
        if path == "/resources/testharnessreport.js" {
            return Some((REPORT.into(), kind("text/javascript")));
        }
        if path == "/resources/testdriver-vendor.js" {
            return Some((crate::driver::SCRIPT.into(), kind("text/javascript")));
        }
        // Not every copy of the suite has it, and the tests of names need it.
        if path == NAMES && !self.suite.join(&path[1..]).exists() {
            return Some((include_str!("aloud.js").into(), kind("text/javascript")));
        }
        // The suite's own server gives this file under a shorter name.
        let path = if path == "/resources/WebIDLParser.js" {
            "/resources/webidl2/lib/webidl2.js"
        } else {
            path
        };
        if let Some((page, is_script)) = self.made(path, query) {
            let kind = kind(if is_script {
                "text/javascript"
            } else {
                "text/html;charset=utf-8"
            });
            // A page that is made around a script has the headers of that script.
            let script = [".any", ".window", ".worker"].iter().find_map(|kind| {
                let (base, _) = path.rsplit_once(&format!("{kind}."))?;
                Some(self.file(&format!("{base}{kind}.js")))
            });
            let headers = match script {
                Some(js) => self.own_headers(&js, kind, (origin, path, query)),
                None => kind,
            };
            return Some((page.into(), headers));
        }
        let file = self.file(path);
        let mut body = std::fs::read(&file).ok()?;
        let name = file.file_name()?.to_string_lossy().into_owned();
        let mut headers = kind(match name.rsplit('.').next().unwrap_or("") {
            "html" | "htm" => "text/html",
            "xhtml" | "xht" => "application/xhtml+xml",
            "xml" => "application/xml",
            "js" | "mjs" => "text/javascript",
            "css" => "text/css",
            "json" => "application/json",
            "svg" => "image/svg+xml",
            "png" => "image/png",
            "jpg" | "jpeg" => "image/jpeg",
            "gif" => "image/gif",
            "bmp" => "image/bmp",
            "avif" => "image/avif",
            "wasm" => "application/wasm",
            "txt" | "md" => "text/plain",
            "vtt" => "text/vtt",
            "mp3" => "audio/mpeg",
            "m4a" => "audio/mp4",
            "oga" => "audio/ogg",
            "weba" => "audio/webm",
            "wav" => "audio/x-wav",
            "mp4" | "m4v" => "video/mp4",
            "webm" => "video/webm",
            _ => "application/octet-stream",
        });
        headers = self.own_headers(&file, headers, (origin, path, query));
        if name.contains(".sub.") || query.contains("pipe=sub") {
            let text = String::from_utf8_lossy(&body);
            body = substitute(&text, origin, path, query, is_text(&name, query)).into();
        }
        let mut packed = headers.iter();
        if let Some(h) = packed.find(|h| h.0.eq_ignore_ascii_case("content-encoding")) {
            body = remote::unpack(&h.1, &body).unwrap_or(body);
        }
        Some((body, headers))
    }
    /// The headers that are written down for a file, with those of its folder and
    /// of `usual` that it does not name itself. One that is written twice is
    /// sent twice.
    fn own_headers(
        &self,
        file: &Path,
        usual: Heads,
        (o, path, query): (&str, &str, &str),
    ) -> Heads {
        let folder = file.with_file_name("__dir__");
        [&*folder, file].into_iter().fold(usual, |usual, file| {
            let mut own = Heads::new();
            for end in [".headers", ".sub.headers"] {
                let mut name = file.as_os_str().to_owned();
                name.push(end);
                let Ok(mut text) = std::fs::read_to_string(name) else {
                    continue;
                };
                if end == ".sub.headers" {
                    text = substitute(&text, o, path, query, false);
                }
                let lines = text.lines().filter_map(|l| l.split_once(':'));
                own.extend(lines.map(|(k, v)| (k.trim().into(), v.trim().into())));
            }
            let is_named = |k: &str| own.iter().any(|h| h.0.eq_ignore_ascii_case(k));
            let mut all: Heads = usual.into_iter().filter(|h| !is_named(&h.0)).collect();
            all.append(&mut own);
            all
        })
    }
    /// What the suite's server makes around a test that is only a script: a
    /// page, or a script for a worker. The second says which.
    fn made(&self, path: &str, query: &str) -> Option<(String, bool)> {
        const HARNESS: &str = "<script src=\"/resources/testharness.js\"></script>\n\
            <script src=\"/resources/testharnessreport.js\"></script>\n";
        let read = |js: &str| std::fs::read_to_string(self.file(js)).ok();
        let is_there = |js: &str| self.file(js).is_file();
        for (end, make) in [
            (".any.worker.html", "new Worker(\"JS\")"),
            (
                ".any.worker-module.html",
                "new Worker(\"JS\", {type: \"module\"})",
            ),
            (".any.sharedworker.html", "new SharedWorker(\"JS\")"),
            (
                ".any.sharedworker-module.html",
                "new SharedWorker(\"JS\", {type: \"module\"})",
            ),
            (".any.serviceworker.html", "REGISTER"),
            (".any.serviceworker-module.html", "REGISTER"),
            (".worker.html", "new Worker(\"JS\")"),
        ] {
            let Some(base) = path.strip_suffix(end) else {
                continue;
            };
            let js = match end {
                ".worker.html" => format!("{base}.worker.js"),
                e if e.contains("module") => format!("{base}.any.worker-module.js"),
                _ => format!("{base}.any.worker.js"),
            };
            let own = if end == ".worker.html" {
                &js
            } else {
                &format!("{base}.any.js")
            };
            let (_, long) = around(&read(own)?);
            const REGISTER: &str = "await (async () => {\n\
                const scope = \"does/not/exist\", at = navigator.serviceWorker;\n\
                const old = await at.getRegistration(scope);\n\
                if (old) await old.unregister();\n\
                const type = \"TYPE\";\n\
                return (await at.register(\"JS\", {scope, type})).installing;\n})()";
            let kind = ["classic", "module"][usize::from(end.contains("module"))];
            let make = make.replace("REGISTER", REGISTER).replace("TYPE", kind);
            let make = make.replace("JS", &format!("{js}{query}"));
            let page = format!(
                "<!doctype html>\n<meta charset=utf-8>\n{long}{HARNESS}<div id=log></div>\n\
                <script>\n(async () => fetch_tests_from_worker({make}))();\n</script>\n"
            );
            return Some((page, false));
        }
        const GLOBAL: &str = "self.GLOBAL = { isWindow: function() { return WINDOW; }, isWorker: \
            function() { return !WINDOW; }, isShadowRealm: function() { return false; } };\n";
        let module = path.strip_suffix(".any.worker-module.js");
        if let Some(base) = module.or(path.strip_suffix(".any.worker.js")) {
            let js = format!("{base}.any.js");
            let (scripts, _) = around(&read(&js)?);
            let mut out = GLOBAL.replace("WINDOW", "false");
            let load = |s: &str| match module {
                Some(_) => format!("import \"{s}\";\n"),
                None => format!("importScripts(\"{s}\");\n"),
            };
            let harness = "/resources/testharness.js".to_string();
            for s in [harness].iter().chain(&scripts).chain([&js]) {
                out.push_str(&load(s));
            }
            out.push_str("done();\n");
            return Some((out, true));
        }
        for (end, source) in [(".any.html", ".any.js"), (".window.html", ".window.js")] {
            let Some(base) = path.strip_suffix(end) else {
                continue;
            };
            let js = format!("{base}{source}");
            if !is_there(&js) {
                continue;
            }
            let head = window_head(&read(&js)?, HARNESS);
            let global = GLOBAL.replace("WINDOW", "true");
            let page = format!(
                "<!doctype html>\n<meta charset=utf-8>\n<script>\n{global}</script>\n\
                {head}<div id=log></div>\n<script src=\"{js}{query}\"></script>\n"
            );
            return Some((page, false));
        }
        None
    }
    fn file(&self, path: &str) -> PathBuf {
        let path = decode(path);
        let path = path.trim_start_matches('/');
        // WebIDL files and the like live beside the tests.
        self.suite.join(path)
    }
    /// Keeps a message for another page, or hands out the oldest one.
    fn dispatch(&self, r: &Request, path: &str, query: &str) -> Option<(&'static str, Vec<u8>)> {
        if !path.ends_with("/common/dispatcher/dispatcher.py") {
            return None;
        }
        let mut words = query.trim_start_matches('?').split('&');
        let to = words.find_map(|w| w.strip_prefix("uuid="))?;
        let mut mail = self.mail.borrow_mut();
        let all = mail.entry(to.into()).or_default();
        let body = if r.method == "POST" {
            all.push_back(r.body.to_vec());
            b"done".to_vec()
        } else {
            all.pop_front().unwrap_or_else(|| b"not ready".to_vec())
        };
        Some(("text/plain", body))
    }
    /// The answer after all steps to other addresses, unless whoever asks wants
    /// to be told of them.
    fn follow(&self, id: u64, r: &Request) -> Result<(Head, Vec<u8>), String> {
        let mut r = r.clone();
        let pass = |what| {
            let mut way = self.way.lock().expect("no thread panics");
            way.push((id, what));
        };
        for _ in 0..20 {
            // It answers in place of the server, and speaks as that does.
            let now = kobo_js::clock::now();
            pass(Passed::Line {
                from: now,
                safe: r.url.starts_with("https:").then_some(now),
                to: now,
                speaks: "http/1.1".into(),
            });
            let (head, body) = self.answer(&r)?;
            let to = head.header("location").filter(|_| r.follow);
            let Some(to) = to.filter(|_| matches!(head.status, 301..=303 | 307 | 308)) else {
                return Ok((head, body));
            };
            let from = Url::parse(&r.url, None);
            r.url = Url::parse(to, from.as_ref()).ok_or("bad redirect")?.href();
            pass(Passed::LedOn {
                at: now,
                to: r.url.clone(),
                head,
            });
        }
        Err("too many redirects".into())
    }
    fn answer(&self, r: &Request) -> Result<(Head, Vec<u8>), String> {
        let after = r.url.split_once("://").ok_or("not an address")?.1;
        let (host, path) = after.split_at(after.find('/').unwrap_or(after.len()));
        if !is_there(&r.url) {
            return Err("nobody is there".into());
        }
        let path = path.split('#').next().unwrap_or("/");
        let (path, query) = path.split_at(path.find('?').unwrap_or(path.len()));
        if let Some(headers) = elsewhere(r, path, query) {
            let status = field(query, "status").and_then(|s| s.parse().ok());
            let head = Head {
                status: status.unwrap_or(302),
                reason: String::new(),
                url: r.url.clone(),
                headers,
            };
            return Ok((head, Vec::new()));
        }
        if needs_server(r, path, query) {
            let sent = || self.dispatch(r, path, query);
            let (kind, body) = echo(r, path, query)
                .or_else(sent)
                .ok_or("this needs the test server")?;
            let head = Head {
                status: 200,
                reason: "OK".into(),
                url: r.url.clone(),
                headers: vec![
                    ("Content-Type".into(), kind.into()),
                    ("Access-Control-Allow-Origin".into(), "*".into()),
                ],
            };
            return Ok((head, body));
        }
        let found = self.get(
            &r.url[..r.url.len() - after.len() + host.len()],
            path,
            query,
        );
        let (mut status, reason) = if found.is_some() {
            (200, "OK")
        } else {
            (404, "Not Found")
        };
        let (mut body, mut headers) = found.unwrap_or_default();
        const REFERER: &str = "{{headers[referer]}}";
        if body.windows(REFERER.len()).any(|w| w == REFERER.as_bytes()) {
            let mut sent = r.headers.iter();
            let from = sent.find(|h| h.0.eq_ignore_ascii_case("referer"));
            let from = from.map_or("", |h| &h.1);
            body = String::from_utf8_lossy(&body).replace(REFERER, from).into();
        }
        let pipe = pipe(query).unwrap_or_default();
        status = pipe.status.unwrap_or(status);
        for (k, v, is_more) in pipe.headers {
            headers.retain(|h| is_more || !h.0.eq_ignore_ascii_case(&k));
            headers.push((k, v));
        }
        let head = Head {
            status,
            reason: reason.into(),
            url: r.url.clone(),
            headers,
        };
        Ok((head, if r.method == "HEAD" { Vec::new() } else { body }))
    }
}

/// Whether the test server is at an address: its name, and a port that speaks
/// the way the address says.
fn is_there(url: &str) -> bool {
    let Some(url) = Url::parse(url, None) else {
        return false;
    };
    let host = url.hostname();
    let is_known = host.trim_end_matches('.').ends_with("web-platform.test");
    is_known
        && !host.starts_with("nonexistent.")
        && remote::is_safe_port(url.port) == Some(url.scheme == "https")
}
fn field(query: &str, name: &str) -> Option<String> {
    let mut all = query.trim_start_matches('?').split('&');
    let of = |w: &str| Some(decode(w.strip_prefix(name)?.strip_prefix('=')?));
    all.find_map(of)
}
/// What the handler says that only sends whoever asks to another address.
fn elsewhere(r: &Request, path: &str, query: &str) -> Option<Vec<(String, String)>> {
    let known = ["/common/redirect.py", "/dynamic-import/beta/redirect.py"];
    if r.method != "GET" || !known.iter().any(|k| path.ends_with(k)) {
        return None;
    }
    let mut all = vec![("Location".to_string(), field(query, "location")?)];
    let from = r.headers.iter();
    let from = from.filter(|h| h.0.eq_ignore_ascii_case("origin")).last();
    if let (Some(from), true) = (from, query.contains("enable-cors")) {
        all.push(("Access-Control-Allow-Origin".into(), from.1.clone()));
        all.push(("Access-Control-Allow-Credentials".into(), "true".into()));
    }
    Some(all)
}

/// What the handlers that only say back what they were sent would answer. The
/// tests of forms need no more of a server than that.
fn echo(r: &Request, path: &str, query: &str) -> Option<(&'static str, Vec<u8>)> {
    let sent = r.body.as_slice();
    Some(match path.rsplit('/').next()? {
        "echo-content-escaped.py" => {
            let mut out = Vec::new();
            for &b in sent {
                match b {
                    b'\\' => out.extend(b"\\\\"),
                    0..=0x1F | 0x7F.. => out.extend(format!("\\x{b:02x}").bytes()),
                    _ => out.push(b),
                }
            }
            let text = String::from_utf8(out).ok()?;
            let text = text.replace("\\x0d\\x0a", "\r\n");
            ("text/plain; charset=UTF-8", text.into())
        }
        "encoding.py" => {
            let label = decode(query.strip_prefix("?label=")?);
            let label = label.replace('"', "&quot;");
            let text = format!("<!doctype html><meta charset=\"{label}\">");
            ("text/html", text.into())
        }
        "echo-content.py" => ("text/plain", sent.into()),
        // It only takes its time.
        "slow.py" => ("text/plain", Vec::new()),
        "form-echo.py" => {
            let all: Vec<String> = sent.iter().map(|b| format!("{b:02x}")).collect();
            ("text/plain", all.join(" ").into())
        }
        "form-submission.py" => {
            let query = query.trim_start_matches('?');
            let mut sent_with = r.headers.iter();
            let kind = sent_with.find(|h| h.0.eq_ignore_ascii_case("content-type"));
            let kind = kind.map_or("", |h| &h.1);
            let good = match query.strip_prefix("expected_body=") {
                Some(want) => decode(want).as_bytes() == sent,
                None if kind == "application/x-www-form-urlencoded" => sent == b"foo=bara",
                None if kind == "text/plain" => sent == b"qux=baz\r\n",
                None => {
                    let sent = String::from_utf8_lossy(sent);
                    sent.contains("name=\"foo\"\r\n\r\nbar\r\n")
                }
            };
            ("text/plain", if good { "OK" } else { "FAIL" }.into())
        }
        _ => return None,
    })
}

/// Whether a handler or the server itself has to answer.
fn needs_server(r: &Request, path: &str, query: &str) -> bool {
    !matches!(&*r.method, "GET" | "HEAD")
        || path.ends_with(".py")
        || path.contains(".py/")
        || path.ends_with(".asis")
        || pipe(query).is_none()
        // The jar only hears of what comes over a wire, and the server knows
        // best which commas and slashes belong to a value.
        || query.contains("pipe=")
            && ["Set-Cookie", "\\", "%5C"].iter().any(|s| query.contains(s))
}

impl Net for Files {
    fn start(&mut self, id: u64, request: Request) {
        if request.url.ends_with(FORGET) {
            self.jar.lock().expect("no thread panics").clear();
        }
        if let (Some(server), Some(after)) = (&self.server, request.url.split("://").nth(1)) {
            let (host, path) = after.split_at(after.find('/').unwrap_or(after.len()));
            let (path, query) = path.split('#').next().map_or(("/", ""), |path| {
                path.split_at(path.find('?').unwrap_or(path.len()))
            });
            let origin = &request.url[..request.url.len() - after.len() + host.len()];
            // What stands in the file for something only the server knows. It has
            // no ports but those that are filled in here, and fails for others.
            let is_sub = path.contains(".sub.") || query.contains("pipe=sub");
            let is_left = |b: &[u8]| {
                let mut all = b.windows(2).enumerate().filter(|w| w.1 == b"{{");
                is_sub && all.any(|(i, _)| !b[i + 2..].starts_with(b"ports["))
            };
            let here = || {
                self.get(origin, path, query)
                    .is_some_and(|b| !is_left(&b.0))
            };
            if is_there(&request.url) && (needs_server(&request, path, query) || !here()) {
                let line = Line::default();
                self.open.insert(id, line.clone());
                self.clock.is_open.set(true);
                let call = Call {
                    server: server.clone(),
                    suite: Some(self.suite.clone()),
                    id,
                    request,
                    jar: self.jar.clone(),
                    kept: self.kept.clone(),
                    line,
                    out: self.into.clone(),
                    way: self.way.clone(),
                };
                std::thread::spawn(|| call.run());
                return;
            }
        }
        let query = request.url.split('#').next().unwrap_or("");
        let query = query.split_once('?').map_or("", |q| q.1);
        let mut delay = pipe(query).map_or(0.0, |p| p.delay);
        if request.url.contains("/slow.py") {
            let mut words = query.split('&');
            let said = words.find_map(|w| w.strip_prefix("delay=")?.parse::<f64>().ok());
            delay = said.unwrap_or(2000.0) / 1000.0;
        }
        let mut all = Vec::new();
        match self.follow(id, &request) {
            Ok((head, body)) => {
                all.push(Arrival::Head(head));
                if !body.is_empty() {
                    all.push(Arrival::Data(body));
                }
                all.push(Arrival::Done);
            }
            Err(why) => all.push(Arrival::Failed(why)),
        }
        if delay == 0.0 {
            self.ready.extend(all.into_iter().map(|a| (id, a)));
            return;
        }
        let now = self.clock.now.get().unwrap_or_else(Instant::now);
        let at = now + Duration::from_secs_f64(delay);
        self.late.extend(all.into_iter().map(|a| (at, id, a)));
        self.late.sort_by_key(|x| x.0);
        self.note_next();
    }
    fn cancel(&mut self, id: u64) {
        self.late.retain(|x| x.1 != id);
        self.note_next();
        self.ready.retain(|x| x.0 != id);
        if let Some(line) = self.open.remove(&id) {
            remote::cut(&line);
        }
        self.clock.is_open.set(!self.open.is_empty());
    }
    fn poll(&mut self, wait: Duration) -> Option<(u64, Arrival)> {
        if let Some(x) = self.ready.pop_front() {
            return Some(x);
        }
        let now = self.clock.now.get().unwrap_or_else(Instant::now);
        // Whoever waits for so long has the time go by at once.
        let due = self.late.first().map(|x| x.0);
        if due.is_some_and(|t| t <= now + wait) {
            if self.clock.now.get().is_some() {
                self.clock.now.set(due.max(Some(now)));
            } else if let Some(left) = due.and_then(|t| t.checked_duration_since(now)) {
                std::thread::sleep(left);
            }
            let (_, id, what) = self.late.remove(0);
            self.note_next();
            return Some((id, what));
        }
        if self.open.is_empty() {
            return None;
        }
        let (id, what) = self.from.recv_timeout(wait).ok()?;
        if !self.open.contains_key(&id) {
            return None;
        }
        if matches!(what, Arrival::Done | Arrival::Failed(_)) {
            self.open.remove(&id);
            self.clock.is_open.set(!self.open.is_empty());
        }
        Some((id, what))
    }
    fn passed(&mut self) -> Vec<(u64, Passed)> {
        std::mem::take(&mut *self.way.lock().expect("no thread panics"))
    }
    fn busy(&self) -> bool {
        !self.ready.is_empty() || !self.open.is_empty() || !self.late.is_empty()
    }
    fn can_wait(&self) -> bool {
        true
    }
}

fn decode_bytes(s: &str) -> Vec<u8> {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        let hex = (b[i] == b'%')
            .then(|| b.get(i + 1..i + 3))
            .flatten()
            .and_then(|h| std::str::from_utf8(h).ok())
            .and_then(|h| u8::from_str_radix(h, 16).ok());
        match hex {
            Some(x) => {
                out.push(x);
                i += 3;
            }
            None => {
                out.push(b[i]);
                i += 1;
            }
        }
    }
    out
}
fn decode(s: &str) -> String {
    String::from_utf8_lossy(&decode_bytes(s)).into_owned()
}
/// Whether what came with the address goes into a file as text. Markup asks for
/// that by its name, and an address may ask for it or say that it wants none.
fn is_text(name: &str, query: &str) -> bool {
    if !name.contains(".sub.") {
        return !decode(query).contains("pipe=sub(none");
    }
    let is_markup = [".html", ".htm", ".xht", ".xhtml", ".xml", ".svg"];
    is_markup.iter().any(|e| name.ends_with(e))
}
/// What came with the address without anything that would end a text or an
/// attribute.
fn as_text(given: &str) -> String {
    let given = given.replace('&', "&amp;").replace('<', "&lt;");
    let given = given.replace('>', "&gt;").replace('"', "&quot;");
    given.replace('\'', "&#x27;")
}
/// Fills in what the server knows, such as `{{host}}`.
fn substitute(text: &str, origin: &str, path: &str, query: &str, is_text: bool) -> String {
    let (scheme, host) = origin.split_once("://").unwrap_or(("http", origin));
    let (hostname, port) = host.rsplit_once(':').unwrap_or((host, ""));
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(i) = rest.find("{{") {
        out.push_str(&rest[..i]);
        let Some(j) = rest[i..].find("}}") else { break };
        let name = &rest[i + 2..i + j];
        let value = match name.trim() {
            "host" | "domains[]" | "hosts[][]" => "web-platform.test".to_string(),
            "hosts[alt][]" => "not-web-platform.test".into(),
            n if n.starts_with("hosts[alt][") => {
                format!("{}.not-web-platform.test", &n[11..n.len() - 1])
            }
            "ports[http][0]" => "8000".into(),
            "location[port]" => port.into(),
            // Another one wherever it stands.
            "uuid()" => {
                static COUNT: AtomicU64 = AtomicU64::new(0);
                let n = COUNT.fetch_add(1, Ordering::Relaxed);
                let time = SystemTime::now().duration_since(UNIX_EPOCH);
                let time = time.map_or(0, |t| t.as_nanos() as u64);
                let who = ((u64::from(std::process::id()) & 0xffff) << 32) | n;
                format!(
                    "{:08x}-{:04x}-4000-8000-{who:012x}",
                    time as u32,
                    (time >> 32) & 0xffff
                )
            }
            "ports[http][1]" => "8001".into(),
            "ports[https][0]" => "8443".into(),
            "ports[https][1]" => "8444".into(),
            // Nobody listens there, and the server itself has no such port.
            "ports[https-public][0]" => "8445".into(),
            "ports[ws][0]" => "8888".into(),
            "ports[wss][0]" => "8889".into(),
            "location[server]" => origin.into(),
            "location[scheme]" => scheme.into(),
            "location[host]" => host.into(),
            "location[hostname]" => hostname.into(),
            "location[pathname]" => path.into(),
            "location[path]" => format!("{path}{query}"),
            "location[query]" => query.into(),
            // The same name as addresses have it.
            "domains[天気の良い日]" => "xn--n8j6ds53lwwkrqhv28a.web-platform.test".into(),
            n if n.starts_with("domains[") => {
                format!("{}.web-platform.test", &n[8..n.len() - 1])
            }
            n if n.starts_with("hosts[][") => format!("{}.web-platform.test", &n[8..n.len() - 1]),
            n if n.starts_with("GET[") => {
                let key = &n[4..n.len() - 1];
                query
                    .trim_start_matches('?')
                    .split('&')
                    .filter_map(|p| p.split_once('='))
                    .find(|p| p.0 == key)
                    .map(|p| decode(p.1))
                    .map_or(String::new(), |v| if is_text { as_text(&v) } else { v })
            }
            n => format!("{{{{{n}}}}}"),
        };
        out.push_str(&value);
        rest = &rest[i + j + 2..];
    }
    out.push_str(rest);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn filled(name: &str, query: &str) -> String {
        let is_text = is_text(name, query);
        substitute("{{GET[code]}}", "http://a.test", name, query, is_text)
    }

    #[test]
    fn what_an_address_says_goes_into_markup_as_text() {
        assert_eq!(filled("a.sub.html", "?code=%3Cb%3E"), "&lt;b&gt;");
        assert_eq!(filled("a.html", "?pipe=sub&code=%22"), "&quot;");
        assert_eq!(filled("a.sub.js", "?code=%22"), "\"");
    }
    #[test]
    fn an_address_that_wants_its_words_as_they_are_gets_them() {
        let query = "?1&pipe=sub(none)&code=say(%22loaded%22)";
        assert_eq!(filled("a.html", query), "say(\"loaded\")");
    }
}
