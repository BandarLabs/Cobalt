//! `page-check random SEED SECONDS [DIR]`: pages whose scripts call everything
//! there is in an order a seed decides. Each is painted by a process of its own,
//! as what is looked for takes the process down: it has to come to its end, or
//! to that of its limits, in time and with a bounded amount of memory. Pages
//! that do not are kept in DIR under their seed.
//!
//! Once a page is there it is used as a reader might, and scripts are broken
//! off at moments the seed decides, as happens when the reader wants something
//! of a page that is busy. After that every box has to be where it is when the
//! page is laid out from the start.
//!
//! With `--suite` every second page is made of pieces of the test files there,
//! with some of their numbers changed for those at the ends of what there is.

use kobo_page::fill::Entry;
use kobo_page::live::{LivePage, Status};
use kobo_paint::raster::{Bands, Painter, Window};
use std::cell::Cell;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::rc::Rc;
use std::time::{Duration, Instant};

const PAGE: &str = include_str!("random.html");
/// The computer has no limit of its own on what one process may take, and a
/// reader has about this much for a page.
const MOST: usize = 160 << 20;
/// Seconds for the scripts of a page, and for the process around them.
const PATIENCE: &str = "12";
const LIMIT: Duration = Duration::from_secs(32);
/// After so long nothing more is begun with a page.
const ENOUGH: Duration = Duration::from_secs(8);

pub fn random(suite: &Path, paths: &[String]) {
    let number = |i: usize| paths.get(i).and_then(|t| t.parse::<u64>().ok());
    let (Some(first), Some(seconds)) = (number(0), number(1)) else {
        eprintln!("page-check random SEED SECONDS [DIR]");
        std::process::exit(2);
    };
    let kept = PathBuf::from(paths.get(2).map_or("random", |d| d));
    let work = std::env::temp_dir().join(format!("page-check-random-{}", std::process::id()));
    std::fs::create_dir_all(&work).expect("there is room for one page");
    let mut files = Vec::new();
    for part in ["css", "html", "dom", "svg", "mathml", "quirks"] {
        list(&suite.join(part), &mut files);
    }
    files.sort();
    let end = Instant::now() + Duration::from_secs(seconds);
    let (mut seed, mut bad) = (first, 0);
    while Instant::now() < end {
        let page = work.join("page.html");
        let text = match seed % 2 {
            1 if !files.is_empty() => pieces(&files, seed),
            _ => PAGE.replace("@SEED@", &seed.to_string()).into_bytes(),
        };
        std::fs::write(&page, text).expect("the page");
        if let Some(why) = fault(&page, &work, seed) {
            bad += 1;
            println!("{seed}: {why}");
            let to = kept.join(format!("{seed}.html"));
            let copied = std::fs::create_dir_all(&kept).and_then(|()| std::fs::copy(&page, to));
            if let Err(e) = copied {
                eprintln!("the page is not kept: {e}");
            }
        }
        seed += 1;
    }
    // What is left behind is in the system's folder for such files.
    let _ = std::fs::remove_dir_all(&work);
    println!("{} pages, {bad} with a fault", seed - first);
    std::process::exit(i32::from(bad > 0));
}

fn list(dir: &Path, files: &mut Vec<PathBuf>) {
    for e in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        let path = e.path();
        if path.is_dir() {
            list(&path, files);
        } else if path
            .extension()
            .is_some_and(|x| x == "html" || x == "xhtml" || x == "svg")
        {
            files.push(path);
        }
    }
}
/// A page of pieces of others.
fn pieces(files: &[PathBuf], seed: u64) -> Vec<u8> {
    const ENDS: [&str; 16] = [
        "0",
        "-0",
        "-1",
        "1e38",
        "-1e38",
        "1e308",
        "1e-40",
        "65536",
        "2147483647",
        "-2147483648",
        "4294967295",
        "9007199254740993",
        "33554432",
        "0.0001",
        "NaN",
        "10000",
    ];
    let mut state = seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1;
    let mut below = |n: usize| {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        (state % n.max(1) as u64) as usize
    };
    let mut page = Vec::new();
    for _ in 0..1 + below(4) {
        let text = std::fs::read(&files[below(files.len())]).unwrap_or_default();
        let text = &text[..text.len().min(40_000)];
        // Half of them whole, as a cut makes most styles worth nothing.
        let (from, to) = match below(2) {
            0 => (0, text.len()),
            _ => {
                let from = below(text.len());
                (from, from + below(text.len() - from))
            }
        };
        let often = 3 + below(60);
        let mut rest = &text[from..to];
        while let Some(at) = rest.iter().position(u8::is_ascii_digit) {
            page.extend_from_slice(&rest[..at]);
            let digits = rest[at..].iter().take_while(|b| b.is_ascii_digit()).count();
            match below(often) {
                0 => page.extend_from_slice(ENDS[below(ENDS.len())].as_bytes()),
                _ => page.extend_from_slice(&rest[at..at + digits]),
            }
            rest = &rest[at + digits..];
        }
        page.extend_from_slice(rest);
    }
    page
}
/// What is wrong with how a page ended.
fn fault(page: &Path, work: &Path, seed: u64) -> Option<String> {
    let said = work.join("said");
    let to = std::fs::File::create(&said).expect("a file for what it says");
    let mut child = Command::new(std::env::current_exe().expect("this program"))
        .arg("paint")
        .args([page, &work.join("screen")])
        .args(["0", "--heap", "64", "--break", &seed.to_string()])
        .env("PATIENCE", PATIENCE)
        .env("MallocLargeCache", "0")
        .env("MALLOC_MMAP_THRESHOLD_", "65536")
        .env("MALLOC_TRIM_THRESHOLD_", "65536")
        .stdout(Stdio::null())
        .stderr(to)
        .spawn()
        .expect("this program starts");
    let start = Instant::now();
    let (mut looked, mut was_over) = (None, false);
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) => {}
            Err(e) => return Some(e.to_string()),
        }
        // How long it takes by the clock is what else the computer has to do.
        let why = if start.elapsed() > 10 * LIMIT || time(&child) > LIMIT {
            Some("never ends".to_string())
        } else {
            let has = memory(child.id());
            // Looking closer takes as long as many pages do.
            let is_time = looked.is_none_or(|t: Instant| t.elapsed() > Duration::from_secs(1));
            let held = (has > MOST && is_time).then(|| {
                looked = Some(Instant::now());
                held(child.id()).map_or(has, |h| h + BASE)
            });
            // What it needs for a moment, as while a screen is painted, is gone
            // when somebody looks again.
            held.filter(|h| std::mem::replace(&mut was_over, *h > MOST) && *h > MOST)
                .map(|h| format!("takes {} MB", h >> 20))
        };
        if why.is_some() {
            let _ = child.kill();
            let _ = child.wait();
            return why;
        }
        std::thread::sleep(Duration::from_millis(20));
    };
    if status.success() {
        return None;
    }
    let text = std::fs::read(&said).unwrap_or_default();
    let text = String::from_utf8_lossy(&text);
    let telling = |l: &&str| {
        ["panicked", "overflow", "laid out", "too long"]
            .iter()
            .any(|w| l.contains(w))
    };
    let at = text.lines().position(|l| telling(&l)).unwrap_or(0);
    let words: Vec<&str> = text.lines().skip(at).take(2).collect();
    Some(format!("{status} {}", words.join(" ")))
}
/// Says at random that somebody wants something of the page: often on some
/// pages and hardly ever on others, and never with 0.
pub fn pulse(seed: u64) -> Rc<dyn Fn() -> bool> {
    let rare = 3 + seed % 13;
    let state = Cell::new(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1);
    Rc::new(move || {
        let x = state.get();
        let x = x ^ (x << 13);
        let x = x ^ (x >> 7);
        state.set(x ^ (x << 17));
        seed != 0 && state.get() >> (64 - rare) == 0
    })
}
/// What a page gets that asks for something: its status, its kind and itself.
pub fn answer(url: &str) -> (u16, &'static str, Vec<u8>) {
    const ALL: [(u16, &str, &str); 9] = [
        (404, "text/html", "<p>gone"),
        (
            200,
            "text/css",
            "p { float: left } @import 'more.css'; b { display: grid }",
        ),
        (
            200,
            "text/css",
            "@font-face { font-family: a; src: url(f) } * { font: 9px a }",
        ),
        (
            200,
            "text/javascript",
            "document.body?.prepend('late', new Image)",
        ),
        (
            200,
            "text/javascript",
            "export default 1; import('./' + Math.random())",
        ),
        (
            200,
            "image/svg+xml",
            "<svg xmlns='http://www.w3.org/2000/svg' viewBox='0 0 9 3'><path d='M0 0L9 9'/></svg>",
        ),
        (
            200,
            "text/html",
            "<script>parent.document.body.append('in')</script><p>frame",
        ),
        (200, "application/json", "[1, {\"a\": null}"),
        (500, "image/png", "\u{89}PNG\r\n\u{1a}\n\0\0"),
    ];
    let sum = url.bytes().fold(7u32, |sum, b| {
        sum.wrapping_mul(31).wrapping_add(u32::from(b))
    });
    let (status, kind, body) = ALL[sum as usize % ALL.len()];
    (status, kind, body.into())
}
/// Does with a page what a reader may do at any moment: taps, also on what is
/// there no more, text and choices for fields, other sizes of the window, and
/// screens painted from what was gathered before the page changed.
pub fn use_it(p: &mut LivePage, seed: u64) {
    const TEXTS: [&str; 6] = ["", "1", "a\u{301}\u{1f600}", "-1e99", "2024-02-30", "on"];
    const SIZES: [u32; 6] = [1, 60, 536, 724, 1448, 20_000];
    let mut state = seed.wrapping_mul(0xD6E8_FEB8_6659_FD93) | 1;
    let mut below = |n: u64| {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        state % n
    };
    let mut painter = Painter::with_drawings(Box::new(crate::pictures::Pens::new()));
    painter.set_paper(true);
    let mut last = None;
    // Forty things to do on a very large page may take longer than any one of
    // them should. It is a single one without an end that is looked for.
    let begin = Instant::now();
    for _ in 0..40 {
        if begin.elapsed() > ENOUGH {
            break;
        }
        let n = below(1500) as u32;
        let text = || TEXTS[(seed as usize + n as usize) % TEXTS.len()].to_string();
        match below(12) {
            0..=2 => _ = p.tap(n),
            3 => _ = p.fill(n, &Entry::Text(text())),
            4 => _ = p.fill(n, &Entry::Chosen(text())),
            5 => _ = p.fill(n, &Entry::Checked(n % 2 == 0)),
            6 => _ = p.send(n),
            7 => {
                let [w, h] = [0; 2].map(|_: u32| SIZES[below(6) as usize]);
                p.resize(w, h, [0.5, 1.0, 2.0, 3.0][below(4) as usize]);
            }
            8 => {
                let top = below(3000) as f64 - 50.0;
                kobo_page::ui::scrolled_to(&mut p.vm, 0.0, top);
            }
            9 => _ = (p.snapshot(), p.html(), p.address()),
            10 => last = p.scene(),
            _ => {
                let Some(scene) = &mut last else { continue };
                let window = Window {
                    top: below(3000) as f32 - 50.0,
                    width: 536,
                    height: 724,
                    scale: [0.5, 1.0, 2.0][below(3) as usize],
                    fixed: below(2) == 0,
                    stuck: below(2) == 0,
                    color: below(2) == 0,
                };
                p.develop(scene, window.top, window.top + 724.0);
                let fonts = p.fonts();
                painter.paint(scene, &Bands::of(scene), &fonts, window);
            }
        }
        for _ in 0..below(6) {
            if let Status::Until(t) = p.step(Duration::ZERO) {
                p.page().tasks.skip_to(t);
            }
        }
        p.asks();
    }
    p.resize(536, crate::site::SCREEN, 2.0);
}
/// The first box that is elsewhere when all are made anew.
pub fn differs(p: &mut LivePage) -> Option<String> {
    const LOOK: &str = "(() => {
        const all = [...document.querySelectorAll('*')], top = document.documentElement;
        scrollTo(0, 0);
        for (const e of all) if (e.scrollTop || e.scrollLeft) e.scrollTop = e.scrollLeft = 0;
        // What moves in a drawing is elsewhere a moment later.
        for (const e of all) if (e instanceof SVGSVGElement) e.pauseAnimations();
        const look = () => all.map(e => {
            const r = e.getBoundingClientRect();
            return [r.x, r.y, r.width, r.height].map(Math.fround);
        });
        const was = look(), style = top.getAttributeNS(null, 'style');
        top.style.setProperty('display', 'none', 'important');
        top.offsetHeight;
        style == null ? top.removeAttributeNS(null, 'style') : top.setAttributeNS(null, 'style', style);
        const now = look();
        const apart = (i, most) =>
            was[i].some((x, k) => Math.abs(x - now[i][k]) > most + Math.abs(x) / 1e4);
        // Far down there are fewer numbers, also for what is within something
        // that goes there.
        const places = new Map(all.map((e, i) => [e, was[i]]));
        const far = i => {
            let most = 0;
            for (let e = all[i]; e; e = e.parentElement)
                most = Math.max(most, ...places.get(e).map(Math.abs));
            return apart(i, 0.1 + most / 4e6);
        };
        const i = was.findIndex((_, i) => apart(i, 0.1) && far(i));
        const name = e => e ? name(e.parentElement) + ' ' + e.localName + ':' + (e.getAttributeNS(null, 'style') || '') : '';
        return i < 0 ? '' : `${was[i]} became ${now[i]} of ${name(all[i]).slice(-500)}`;
    })()";
    if p.leaves_text_out() {
        return None;
    }
    // A box that has gone where it fits is to stay there for as long as it can,
    // so one that is made anew may well stand elsewhere.
    if p.html().contains("position-try") {
        return None;
    }
    p.eval(LOOK).ok().filter(|t| !t.is_empty())
}
/// How long a process has kept the processor.
fn time(child: &Child) -> Duration {
    let out = Command::new("ps")
        .args(["-o", "time=", "-p", &child.id().to_string()])
        .output();
    let text = out.map(|o| String::from_utf8_lossy(&o.stdout).trim().to_owned());
    let parts = text.unwrap_or_default();
    let parts = parts.split(':').map(|x| x.parse::<f64>().unwrap_or(0.0));
    Duration::from_secs_f64(parts.fold(0.0, |sum, x| sum * 60.0 + x))
}
/// The program itself, and what it has that is not asked for in pieces.
const BASE: usize = 25 << 20;
/// What a process holds of the memory it has asked for, where the system can
/// tell. This computer keeps much of what was given back for a while, and that
/// is no fault of a page.
fn held(process: u32) -> Option<usize> {
    // Here that is all but the program's own file, which counts as [`BASE`].
    if let Ok(t) = std::fs::read_to_string(format!("/proc/{process}/status")) {
        let line = t.lines().find_map(|l| l.strip_prefix("RssAnon:"))?;
        let number = line.trim().trim_end_matches(" kB").parse::<usize>();
        return number.ok().map(|n| n * 1024);
    }
    let out = Command::new("vmmap")
        .args(["--summary", &process.to_string()])
        .output()
        .ok()?;
    let text = String::from_utf8_lossy(&out.stdout).into_owned();
    let all = text.lines().skip_while(|l| !l.starts_with("MALLOC ZONE"));
    let zones = all.filter(|l| l.contains("Zone_0x"));
    // Where, then what it has in four ways, how many pieces, and their bytes.
    let bytes = |l: &str| {
        let t = l.split_once("Zone_0x")?.1.split_whitespace().nth(6)?;
        let (n, unit) = t.split_at(t.len().checked_sub(1)?);
        let unit = match unit {
            "K" => 1 << 10,
            "M" => 1 << 20,
            "G" => 1 << 30,
            _ => return None,
        };
        Some((n.parse::<f64>().ok()? * f64::from(unit)) as usize)
    };
    let sum: usize = zones.filter_map(bytes).sum();
    (sum > 0).then_some(sum)
}
/// The memory a process has now, in bytes.
pub fn memory(process: u32) -> usize {
    // The reader has no `ps` that tells.
    if let Ok(t) = std::fs::read_to_string(format!("/proc/{process}/status")) {
        let line = t.lines().find_map(|l| l.strip_prefix("VmHWM:"));
        let number = line.and_then(|l| l.trim().trim_end_matches(" kB").parse::<usize>().ok());
        return number.unwrap_or(0) * 1024;
    }
    let out = Command::new("ps")
        .args(["-o", "rss=", "-p", &process.to_string()])
        .output();
    let text = out.map(|o| String::from_utf8_lossy(&o.stdout).trim().to_owned());
    text.ok().and_then(|t| t.parse().ok()).unwrap_or(0) * 1024
}
