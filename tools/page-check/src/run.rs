//! Running tests: each in a page of its own, many pages one after the other in
//! a few processes, so that one that hangs or crashes takes nothing with it.

use crate::files::{Files, ORIGIN, SAFE_ORIGIN};
use crate::sockets::Lines;
use crate::Settings;
use kobo_js::{Call, Res, Value, Vm};
use kobo_page::ask::Ask;
use kobo_page::cookies::Why;
use kobo_page::page::page as state;
use kobo_page::{LivePage, Options, Status};
use std::cell::Cell;
use std::collections::BTreeMap;
use std::io::{BufRead, BufReader, Write};
use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{mpsc, Mutex, OnceLock};
use std::time::{Duration, Instant};

thread_local! {
    /// How far the clock of the page is ahead, which its dates are to show too.
    static SKIPPED: Cell<Duration> = const { Cell::new(Duration::ZERO) };
}
const MARK: &str = "\x1dreport\x1d";
/// How long to wait for a connection before looking at the page again.
const MOMENT: Duration = Duration::from_millis(20);

/// So much sound is made at a time.
const SOUND: Duration = Duration::from_millis(10);

/// Asks a page for its sound as something that plays it would.
struct Speaker {
    /// Up to where it has asked.
    to: Instant,
    samples: Vec<f32>,
}
impl Speaker {
    const RATE: f64 = 48_000.0;
    fn new(p: &mut LivePage) -> Speaker {
        p.set_sound_means(kobo_page::audio::Means {
            rate: Self::RATE,
            channels: 2,
            delay: 0.0,
            free: true,
        });
        Speaker {
            to: p.now(),
            samples: vec![0.0; 2 * 480],
        }
    }
    /// Whether there is more to play, and whether anything was played now.
    fn play(&mut self, p: &mut LivePage) -> (bool, bool) {
        let now = p.now();
        let (mut plays, mut did) = (p.plays_sound(), false);
        while plays && self.to + SOUND <= now {
            plays = p.pull_sound(Self::RATE, 2, &mut self.samples);
            self.to += SOUND;
            did = true;
        }
        if !plays {
            self.to = now;
        }
        (plays, did)
    }
}

/// Where the server for `WebSocket` listens, which runs once in each process.
fn port() -> u16 {
    static PORT: OnceLock<u16> = OnceLock::new();
    *PORT.get_or_init(|| crate::sockets::serve().unwrap_or(0))
}

/// How a test went: the harness's own status and message, then every subtest's
/// status, name and message. Zero is a pass.
#[derive(Default, Clone)]
struct Outcome {
    status: i32,
    message: String,
    subtests: Vec<(i32, String, String)>,
}
impl Outcome {
    fn broken(status: i32, message: impl Into<String>) -> Outcome {
        Outcome {
            status,
            message: message.into(),
            subtests: Vec::new(),
        }
    }
    fn parse(text: &str) -> Outcome {
        let mut parts = text.split('\x1e');
        let mut head = parts.next().unwrap_or("").splitn(2, '\x1f');
        let status = head.next().and_then(|s| s.parse().ok()).unwrap_or(9);
        Outcome {
            status,
            message: head.next().unwrap_or("").into(),
            subtests: parts
                .map(|p| {
                    let mut f = p.splitn(3, '\x1f');
                    (
                        f.next().and_then(|s| s.parse().ok()).unwrap_or(9),
                        f.next().unwrap_or("").into(),
                        f.next().unwrap_or("").into(),
                    )
                })
                .collect(),
        }
    }
    fn write(&self) -> String {
        let mut s = format!("{}\x1f{}", self.status, self.message);
        for (n, name, message) in &self.subtests {
            s.push_str(&format!("\x1e{n}\x1f{name}\x1f{message}"));
        }
        s.replace('\\', "\\\\")
            .replace('\n', "\\n")
            .replace('\r', "\\r")
    }
    fn read(line: &str) -> Outcome {
        let mut s = String::with_capacity(line.len());
        let mut chars = line.chars();
        while let Some(c) = chars.next() {
            match c {
                '\\' => match chars.next() {
                    Some('n') => s.push('\n'),
                    Some('r') => s.push('\r'),
                    Some(c) => s.push(c),
                    None => {}
                },
                c => s.push(c),
            }
        }
        Outcome::parse(&s)
    }
    fn passed(&self) -> usize {
        self.subtests.iter().filter(|s| s.0 == 0).count()
    }
    fn total(&self) -> usize {
        self.subtests.len().max(1)
    }
    fn clean(&self) -> bool {
        self.status == 0 && self.passed() == self.subtests.len()
    }
}

fn report(vm: &mut Vm, c: &Call) -> Res<Value> {
    let v = c.arg(vm, 0);
    let text = vm.to_text(v)?;
    state(vm).console.push(format!("{MARK}{text}"));
    Ok(Value::UNDEFINED)
}

/// WPT skips waits between timers. Date, File and the other wall-clock
/// consumers must see the same skipped time as performance.now(). Keep the
/// offset local to this worker thread, where only one test runs at a time.
/// A new page always starts from its own offset. Deadlines use real time.
fn sync_wall_clock(p: &mut LivePage) {
    use std::cell::Cell;
    use std::time::{SystemTime, UNIX_EPOCH};

    thread_local! {
        static AHEAD: Cell<Duration> = const { Cell::new(Duration::ZERO) };
    }
    AHEAD.set(p.page().tasks.ahead());
    p.vm.clock = || {
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default();
        now.saturating_add(AHEAD.get()).as_millis() as f64
    };
}

fn skip_to(p: &mut LivePage, t: Instant) {
    p.page().tasks.skip_to(t);
    sync_wall_clock(p);
}

fn run_one(s: &Settings, path: &str) -> (Outcome, Vec<String>) {
    let files = Files::new(s.suite.clone(), s.server.clone());
    let (file, query) = path.split_at(path.find('?').unwrap_or(path.len()));
    let origin = if file.contains(".https.") || file.contains(".any.serviceworker") {
        SAFE_ORIGIN
    } else {
        ORIGIN
    };
    let Some((body, headers)) = files.get(origin, file, query) else {
        return (Outcome::broken(9, "no such file"), Vec::new());
    };
    let kind = headers
        .iter()
        .find(|h| h.0.eq_ignore_ascii_case("content-type"))
        .map(|h| h.1.clone());
    let (squares, book) = crate::fonts::of(&String::from_utf8_lossy(&body));
    let mut options = Options {
        // What is drawn on a canvas has the letters of real fonts, and those
        // that a page brings along are fetched.
        book: Some(book),
        width: 800,
        height: 600,
        frame: Duration::from_millis(16),
        glides: true,
        preloads: true,
        slice: s.slice,
        headers,
        fonts: Some(std::rc::Rc::new(squares)),
        zone_data: crate::zones::data,
        frames: kobo_page::live::Frames::All,
        popups: true,
        most_windows: 200,
        kept_pages: 4,
        speculation: true,
        ..Options::default()
    };
    if let Some(mib) = s.wpt_memory {
        options.heap = mib << 20;
        options.beside = mib << 20;
    }
    if let Some(n) = s.wpt_script {
        options.patience = n;
    }
    let clock = files.clock.clone();
    let jar = files.jar.clone();
    let url = format!("{origin}{path}");
    jar.lock()
        .expect("no thread panics")
        .answered(&url, &options.headers, &Why::by_hand(&url));
    let mut p = LivePage::new(&url, options, Box::new(files));
    p.set_decoder(Box::new(crate::pictures::Files));
    sync_wall_clock(&mut p);
    crate::driver::share_cookies(&mut p.vm, jar.clone());
    let mut lines = Lines::new(port(), jar);
    let global = p.vm.global;
    SKIPPED.set(Duration::ZERO);
    p.vm.clock = || kobo_js::clock::date() + SKIPPED.get().as_millis() as f64;
    p.vm.def_fn(global, "__report", 1, report);
    crate::driver::join(&mut p.vm);
    // Pages in frames and in windows that are opened have a driver too.
    state(&mut p.vm).each_window = Some(crate::driver::join);
    let tools = p.vm.new_object();
    p.vm.def_value(
        global,
        "TestUtils",
        tools.into(),
        kobo_js::shape::attr::HIDDEN,
    );
    p.vm.def_fn(tools, "gc", 0, |vm, _| {
        vm.collect_garbage();
        let done = vm.new_promise();
        vm.resolve_promise(done, Value::UNDEFINED);
        Ok(done.into())
    });
    if let Some(kind) = kind {
        p.set_type(&kind);
    }
    p.read_bytes(&body);
    p.end();
    let end = Instant::now() + s.limit;
    let mut outcome = None;
    let mut console = Vec::new();
    let mut speaker = Speaker::new(&mut p);
    while outcome.is_none() {
        clock.now.set(Some(p.now()));
        let status = p.step(Duration::from_millis(50));
        for line in std::mem::take(&mut p.page().console) {
            match line.strip_prefix(MARK) {
                Some(t) => outcome = Some(Outcome::parse(t)),
                None => console.push(line),
            }
        }
        if outcome.is_some() {
            break;
        }
        let (plays, did) = speaker.play(&mut p);
        for a in p.asks() {
            if let Ask::Socket(s) = a {
                lines.ask(s);
            }
        }
        let mut status = status;
        if lines.is_busy() {
            // The other side of a connection has a time of its own.
            let wait = match status {
                Status::Busy => Duration::ZERO,
                Status::Until(t) => t.saturating_duration_since(p.now()).min(MOMENT),
                _ => MOMENT,
            };
            if let Some((id, news)) = lines.news(wait) {
                p.act(|vm| {
                    kobo_page::sockets::tell(vm, id, news);
                    Ok(())
                });
            }
            status = Status::Busy;
        }
        if did {
            // Scripts may have run for it, and be waited for.
            status = Status::Busy;
        }
        match status {
            Status::Idle if !plays => {
                outcome = Some(Outcome::broken(
                    8,
                    format!("nothing left to do; {}", console.join(" | ")),
                ));
            }
            Status::Stopped => outcome = Some(Outcome::broken(7, console.join(" | "))),
            // Nothing but timers is left, and answers that are to come late, so
            // there is nothing to wait for.
            Status::Until(_) | Status::Waiting | Status::Idle if !clock.is_open.get() => {
                let timer = match status {
                    Status::Until(t) => Some(t),
                    _ => None,
                };
                // Sound goes on in small steps, so that scripts can have a say.
                let sound = plays.then(|| p.now() + SOUND);
                let next = [timer, clock.next.get(), sound].into_iter().flatten().min();
                if let Some(t) = next {
                    skip_to(&mut p, t);
                    SKIPPED.set(p.page().tasks.ahead());
                }
            }
            _ => {}
        }
        if outcome.is_none() && Instant::now() > end {
            outcome = Some(Outcome::broken(
                2,
                format!("ran out of time; {}", console.join(" | ")),
            ));
        }
    }
    (outcome.unwrap_or_default(), console)
}

pub fn worker(s: &Settings) {
    let stdin = std::io::stdin();
    for line in stdin.lock().lines() {
        let Ok(path) = line else { break };
        let (o, _) = run_one(s, &path);
        println!("{}", o.write());
        let _ = std::io::stdout().flush();
    }
}

struct Worker {
    child: Child,
    lines: mpsc::Receiver<String>,
}
fn spawn(s: &Settings) -> Worker {
    let mut c = Command::new(std::env::current_exe().expect("this program"));
    c.arg("worker").arg("--suite").arg(&s.suite);
    c.arg("--time-limit").arg(s.limit.as_secs().to_string());
    if let Some(mib) = s.wpt_memory {
        c.arg("--wpt-memory").arg(mib.to_string());
    }
    if let Some(n) = s.wpt_script {
        c.arg("--wpt-script-seconds").arg(n.as_secs().to_string());
    }
    if let Some(slice) = s.slice {
        c.arg("--slice").arg(slice.as_millis().to_string());
    }
    if let Some(h) = &s.server {
        c.arg("--server").arg(h);
    }
    let mut child = c
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .expect("a worker process");
    let out = child.stdout.take().expect("piped");
    let (tx, lines) = mpsc::channel();
    std::thread::spawn(move || {
        for l in BufReader::new(out).lines() {
            let Ok(l) = l else { break };
            if tx.send(l).is_err() {
                break;
            }
        }
    });
    Worker { child, lines }
}

/// Whether a file is a test that says for itself how it went.
fn is_test(suite: &Path, path: &str, workers: bool, https: bool) -> bool {
    let name = path.rsplit('/').next().unwrap_or("");
    if [
        "/resources/",
        "/support/",
        "/tools/",
        "/crashtests/",
        "/reference/",
    ]
    .iter()
    .any(|d| path.contains(d))
        || name.contains("-manual.")
        || name.contains("-ref.")
        || name.contains(".https.") != https
        || name.contains(".tentative.")
    {
        return false;
    }
    if name.ends_with(".any.js") {
        let text =
            std::fs::read_to_string(suite.join(path.trim_start_matches('/'))).unwrap_or_default();
        return !kinds(&text, workers).is_empty();
    }
    if workers {
        return name.ends_with(".worker.js");
    }
    if name.ends_with(".window.js") {
        return true;
    }
    let ends = [".html", ".htm", ".xhtml", ".xht", ".svg", ".xml"];
    if !ends.iter().any(|e| name.ends_with(e)) {
        return false;
    }
    std::fs::read(suite.join(path.trim_start_matches('/')))
        .is_ok_and(|t| t.windows(14).any(|w| w == b"testharness.js"))
}
/// How a test that is only a script can be run, by the end of the page's name.
fn kinds(text: &str, workers: bool) -> Vec<&'static str> {
    let global = text
        .lines()
        .find_map(|l| l.strip_prefix("// META: global="));
    let global: Vec<&str> = match global {
        Some(g) => g.split(',').map(str::trim).collect(),
        None => vec!["window", "dedicatedworker"],
    };
    let any = |all: &[&str]| all.iter().any(|x| global.contains(x));
    if !workers {
        return if any(&["window"]) {
            vec!["html"]
        } else {
            Vec::new()
        };
    }
    let mut out = Vec::new();
    for (end, names) in [
        ("worker.html", &["dedicatedworker", "worker"][..]),
        (
            "worker-module.html",
            &["dedicatedworker-module", "worker-module"],
        ),
        ("sharedworker.html", &["sharedworker", "worker"]),
        (
            "sharedworker-module.html",
            &["sharedworker-module", "worker-module"],
        ),
        ("serviceworker.html", &["serviceworker", "worker"]),
        (
            "serviceworker-module.html",
            &["serviceworker-module", "worker-module"],
        ),
    ] {
        if any(names) {
            out.push(end);
        }
    }
    out
}
fn collect(s: &Settings, path: &str, out: &mut Vec<String>) {
    let (suite, workers) = (&*s.suite, s.workers);
    let full = suite.join(path.trim_matches('/'));
    if full.is_dir() {
        let mut names: Vec<String> = std::fs::read_dir(&full)
            .into_iter()
            .flatten()
            .flatten()
            .map(|e| e.file_name().to_string_lossy().into_owned())
            .collect();
        names.sort();
        for n in names {
            let path = format!("/{}/{n}", path.trim_matches('/'));
            collect(s, &path, out);
        }
    } else if is_test(suite, path, workers, s.https) {
        let text = std::fs::read_to_string(&full).unwrap_or_default();
        let pages = match path.strip_suffix(".js") {
            Some(p) if p.ends_with(".any") => {
                let ends = kinds(&text, workers);
                ends.iter().map(|e| format!("{p}.{e}")).collect()
            }
            Some(p) => vec![format!("{p}.html")],
            None => vec![path.to_string()],
        };
        let variants: Vec<&str> = text
            .lines()
            .filter_map(|l| {
                l.strip_prefix("// META: variant=").or_else(|| {
                    l.trim()
                        .strip_prefix("<meta name=\"variant\" content=\"")
                        .and_then(|l| l.split('"').next())
                })
            })
            // The server here speaks neither in secret nor the newer ways.
            .filter(|v| !v.contains("wss") && !v.contains("wpt_flags="))
            .collect();
        for page in pages {
            if variants.is_empty() {
                out.push(page);
            } else {
                out.extend(variants.iter().map(|v| format!("{page}{v}")));
            }
        }
    }
}

pub fn all(s: Settings) {
    let mut tests = Vec::new();
    for p in &s.paths {
        let p = format!("/{}", p.trim_start_matches('/'));
        if p.contains(".any.") && p.contains(".html")
            || p.contains(".window.html")
            || p.contains(".worker.html")
            || p.contains('?')
        {
            tests.push(p);
        } else {
            collect(&s, &p, &mut tests);
        }
    }
    let started = Instant::now();
    let next = AtomicUsize::new(0);
    let results: Mutex<BTreeMap<String, Outcome>> = Mutex::new(BTreeMap::new());
    std::thread::scope(|scope| {
        for _ in 0..s.jobs.max(1) {
            scope.spawn(|| {
                let mut w: Option<Worker> = None;
                loop {
                    let i = next.fetch_add(1, Ordering::Relaxed);
                    let Some(path) = tests.get(i) else { break };
                    let mut worker = w.take().unwrap_or_else(|| spawn(&s));
                    let sent =
                        worker.child.stdin.as_mut().is_some_and(|i| {
                            writeln!(i, "{path}").and_then(|()| i.flush()).is_ok()
                        });
                    let got = if sent {
                        worker.lines.recv_timeout(s.limit + Duration::from_secs(15))
                    } else {
                        Err(mpsc::RecvTimeoutError::Disconnected)
                    };
                    let o = match got {
                        Ok(l) => {
                            w = Some(worker);
                            Outcome::read(&l)
                        }
                        Err(why) => {
                            let _ = worker.child.kill();
                            let how = worker
                                .child
                                .wait()
                                .map(|s| s.to_string())
                                .unwrap_or_default();
                            match why {
                                mpsc::RecvTimeoutError::Timeout => Outcome::broken(6, "hung"),
                                _ => Outcome::broken(5, format!("crashed: {how}")),
                            }
                        }
                    };
                    results
                        .lock()
                        .expect("no thread panics")
                        .insert(path.clone(), o);
                }
                if let Some(mut w) = w {
                    drop(w.child.stdin.take());
                    let _ = w.child.wait();
                }
            });
        }
    });
    let results = results.into_inner().expect("no thread panics");
    if let Some(f) = &s.all {
        let line = |(path, o): (&String, &Outcome)| format!("{path}\t{}\n", u8::from(o.clean()));
        let text: String = results.iter().map(line).collect();
        std::fs::write(f, text).expect("the list of all tests");
    }
    if let Some(path) = &s.report {
        let mut out = std::io::BufWriter::new(std::fs::File::create(path).expect("report file"));
        writeln!(out, "url\tstatus\tpassed\ttotal").expect("report header");
        for (url, o) in &results {
            // An OK harness can still contain failures or no assertions at all.
            writeln!(
                out,
                "{url}\t{}\t{}\t{}",
                status(o.status),
                o.passed(),
                o.subtests.len()
            )
            .expect("report row");
        }
        out.flush().expect("complete report");
    }
    if let Some(f) = &s.failures {
        let mut text = String::new();
        for (path, o) in &results {
            if o.clean() {
                continue;
            }
            let clip = |m: &str| m.replace('\n', " ").chars().take(240).collect::<String>();
            if o.status != 0 {
                text.push_str(&format!(
                    "{path}\t[{}]\t{}\n",
                    status(o.status),
                    clip(&o.message)
                ));
            }
            for (n, name, message) in o.subtests.iter().filter(|s| s.0 != 0) {
                text.push_str(&format!(
                    "{path}\t{} {}\t{}\n",
                    sub(*n),
                    clip(name),
                    clip(message)
                ));
            }
        }
        std::fs::write(f, text).expect("the list of failures");
    }
    let mut dirs: BTreeMap<String, [usize; 4]> = BTreeMap::new();
    for (path, o) in &results {
        let dir = path.rsplit_once('/').map_or("", |x| x.0).to_string();
        let d = dirs.entry(dir).or_default();
        d[0] += usize::from(o.clean());
        d[1] += 1;
        d[2] += o.passed();
        d[3] += o.total();
    }
    let mut sum = [0; 4];
    for (dir, d) in &dirs {
        println!(
            "{:>5}/{:<5} files {:>7}/{:<7} subtests  {dir}",
            d[0], d[1], d[2], d[3]
        );
        for i in 0..4 {
            sum[i] += d[i];
        }
    }
    println!(
        "{} of {} files pass in full ({:.1}%), {} of {} subtests ({:.1}%), in {:.0} s",
        sum[0],
        sum[1],
        100.0 * sum[0] as f64 / sum[1].max(1) as f64,
        sum[2],
        sum[3],
        100.0 * sum[2] as f64 / sum[3].max(1) as f64,
        started.elapsed().as_secs_f64()
    );
}
fn status(n: i32) -> &'static str {
    match n {
        0 => "OK",
        // TestsStatus in resources/testharness.js.
        1 => "ERROR",
        2 => "TIMEOUT",
        3 => "PRECONDITION",
        5 => "CRASH",
        6 => "HANG",
        7 => "STOPPED",
        8 => "NO REPORT",
        _ => "MISSING",
    }
}
#[test]
fn harness_errors_are_distinct_from_timeouts() {
    assert_eq!(status(1), "ERROR");
    assert_eq!(status(2), "TIMEOUT");
    assert_eq!(sub(1), "FAIL");
    assert_eq!(sub(2), "TIMEOUT");
}
fn sub(n: i32) -> &'static str {
    match n {
        0 => "PASS",
        1 => "FAIL",
        2 => "TIMEOUT",
        3 => "NOTRUN",
        _ => "PRECONDITION",
    }
}

pub fn show(s: &Settings) {
    for p in &s.paths {
        let (o, console) = run_one(s, &format!("/{}", p.trim_start_matches('/')));
        println!("{p}: {} {}", status(o.status), o.message);
        for (n, name, message) in &o.subtests {
            println!(
                "  {} {name}{}{message}",
                sub(*n),
                if message.is_empty() { "" } else { "\n      " }
            );
        }
        for l in console {
            println!("  console: {l}");
        }
    }
}

pub fn page(s: &Settings) {
    for f in &s.paths {
        let html = std::fs::read(f).expect("the page");
        let files = Files::new(s.suite.clone(), s.server.clone());
        let mut p = LivePage::new(
            &format!("{ORIGIN}/{f}"),
            Options {
                zone_data: crate::zones::data,
                width: s.width,
                height: s.height,
                scale: 2.0,
                fonts: Some(std::rc::Rc::new(crate::fonts::Squares {
                    scale: 2.0,
                    book: None,
                    is_own: false,
                })),
                ..Options::default()
            },
            Box::new(files),
        );
        p.read(&kobo_page::script::decode(&html, None));
        p.end();
        let status = p.run(s.limit);
        for l in std::mem::take(&mut p.page().console) {
            eprintln!("console: {l}");
        }
        eprintln!("{status:?}, {} bytes of heap", p.vm.heap_bytes());
        println!("{}", p.html());
    }
}

#[test]
fn wpt_skipped_time_matches_file_date_and_performance_and_resets() {
    let page = || {
        let mut p = LivePage::new(
            "https://example.org/",
            Options::default(),
            Box::new(kobo_page::net::Offline::new()),
        );
        sync_wall_clock(&mut p);
        p.read("<!doctype html><body>");
        p.end();
        p
    };
    let aligned = "(() => {
        const before = Date.now();
        const wall = performance.timeOrigin + performance.now();
        const stamp = new File([], 'clock').lastModified;
        const after = Date.now();
        return before - 2 <= wall && wall <= after + 2 &&
               before <= stamp && stamp <= after;
    })()";
    let mut p = page();
    p.eval("var start = Date.now(); 1").unwrap();
    for i in 1..=2 {
        let next = p.now() + Duration::from_secs(60);
        skip_to(&mut p, next);
        assert_eq!(p.eval(aligned).unwrap(), "true");
        let advanced = format!("Date.now() - start >= {}", i * 60_000);
        assert_eq!(p.eval(&advanced).unwrap(), "true");
    }
    drop(p);
    assert_eq!(page().eval(aligned).unwrap(), "true");
}
