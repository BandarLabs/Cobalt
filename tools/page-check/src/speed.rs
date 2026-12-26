//! How much processor time and memory pages take.
//!
//! Each case runs in a process of its own, several times, and the best run
//! counts, because the others were disturbed. What is measured is the time the
//! processor spent on the process, not the clock on the wall.
//!
//! The cases are scripts next to this file, cut into steps by lines that begin
//! with `//# `. Real pages and the libraries that some cases need are not kept
//! in the repository; `--data` names the folder they are in, and what is not
//! there is left out.

use kobo_page::net::Offline;
use kobo_page::{LivePage, Options};
use nix::sys::resource::{getrusage, UsageWho};
use nix::time::{clock_gettime, ClockId};
use std::path::Path;
use std::process::Command;
use std::time::Duration;

mod paint;

struct Case {
    name: &'static str,
    script: &'static str,
    /// Files to run before it.
    needs: &'static [&'static str],
}
const fn case(name: &'static str, script: &'static str) -> Case {
    Case {
        name,
        script,
        needs: &[],
    }
}
static CASES: &[Case] = &[
    case("lists", include_str!("speed/lists.js")),
    case("queries", include_str!("speed/queries.js")),
    case("events", include_str!("speed/events.js")),
    case("attributes", include_str!("speed/attributes.js")),
    case("styles", include_str!("speed/styles.js")),
    case("todo-plain", include_str!("speed/todo-plain.js")),
    Case {
        name: "todo-react",
        script: include_str!("speed/todo-react.js"),
        needs: &["react.min.js", "react-dom.min.js"],
    },
    Case {
        name: "todo-vue",
        script: include_str!("speed/todo-vue.js"),
        needs: &["vue.min.js"],
    },
];

/// How often each case is run.
const RUNS: usize = 3;

fn milliseconds() -> f64 {
    let t = clock_gettime(ClockId::CLOCK_PROCESS_CPUTIME_ID).expect("the processor's clock");
    t.tv_sec() as f64 * 1e3 + t.tv_nsec() as f64 / 1e6
}
/// The most memory the process has had so far.
fn megabytes() -> f64 {
    let most = getrusage(UsageWho::RUSAGE_SELF).map_or(0, |u| u.max_rss()) as f64;
    // This one is counted in bytes there and in kilobytes elsewhere.
    most / if cfg!(target_os = "macos") {
        1048576.0
    } else {
        1024.0
    }
}
fn blank() -> LivePage {
    LivePage::new(
        "http://speed.test/",
        Options::default(),
        Box::new(Offline::new()),
    )
}

/// Runs every case, or those named, and prints a table.
pub fn all(data: &Path, names: &[String]) {
    let mut wanted = vec!["start".to_string(), "parse".to_string()];
    wanted.extend(CASES.iter().map(|c| c.name.to_string()));
    if !names.is_empty() {
        wanted.retain(|w| names.contains(w));
    }
    let me = std::env::current_exe().expect("the path of this program");
    for name in wanted {
        let mut best: Vec<(String, f64, f64)> = Vec::new();
        for run in 0..RUNS {
            let out = Command::new(&me)
                .args(["speed-one", "--data"])
                .arg(data)
                .arg(&name)
                .output()
                .expect("this program again");
            let text = String::from_utf8_lossy(&out.stdout).into_owned();
            eprint!("{}", String::from_utf8_lossy(&out.stderr));
            let rows = text.lines().filter_map(|l| {
                let mut parts = l.split('\t');
                let step = parts.next()?.to_string();
                let time = parts.next()?.parse().ok()?;
                Some((step, time, parts.next()?.parse().ok()?))
            });
            for (i, row) in rows.enumerate() {
                match best.get_mut(i) {
                    Some(b) => {
                        b.1 = b.1.min(row.1);
                        b.2 = b.2.min(row.2);
                    }
                    None if run == 0 => best.push(row),
                    None => {}
                }
            }
        }
        for (step, time, memory) in best {
            println!("{name:<12} {step:<44} {time:>9.3} ms {memory:>8.2} MB");
        }
    }
}

/// Runs one step of a case again and again, for a profiler to look at. What
/// comes before the step runs once.
pub fn repeat(data: &Path, name: &str, step: &str, between: &str) {
    let Some(case) = CASES.iter().find(|c| c.name == name) else {
        loop {
            match name {
                // Kept for a look at what is in memory.
                "start" if step == "keep" => {
                    let all: Vec<LivePage> = (0..100).map(|_| blank()).collect();
                    std::thread::sleep(Duration::from_secs(600));
                    drop(all);
                }
                "start" => drop(blank()),
                _ => parse(data),
            }
        }
    };
    let mut p = blank();
    p.read("<!DOCTYPE html><body><div id=root></div>");
    p.end();
    p.run(Duration::from_secs(60));
    for file in case.needs {
        let source = std::fs::read_to_string(data.join(file)).unwrap_or_default();
        run(&mut p, file, &source);
    }
    for part in case.script.split("\n//# ").skip(1) {
        let (title, source) = part.split_once('\n').unwrap_or((part, ""));
        run(&mut p, title, source);
        while title.starts_with(step) {
            run(&mut p, "between", between);
            run(&mut p, title, source);
            if name.starts_with("todo") || name == "styles" {
                p.snapshot();
            }
        }
    }
}

/// Runs one case in this process, for [`all`] to read.
pub fn one(data: &Path, name: &str) {
    match name {
        "start" => return start(),
        "parse" => return parse(data),
        "paint" => return paint::all(),
        _ => {}
    }
    let case = CASES.iter().find(|c| c.name == name).expect("a case");
    let mut p = blank();
    p.read("<!DOCTYPE html><body><div id=root></div>");
    p.end();
    p.run(Duration::from_secs(60));
    let base = megabytes();
    let row = |step: &str, before: f64| {
        let time = milliseconds() - before;
        println!("{step}\t{time}\t{}", megabytes() - base);
    };
    for file in case.needs {
        let Ok(source) = std::fs::read_to_string(data.join(file)) else {
            return;
        };
        let before = milliseconds();
        run(&mut p, file, &source);
        row(file, before);
    }
    let shows = name.starts_with("todo") || name == "styles";
    for part in case.script.split("\n//# ").skip(1) {
        let (title, source) = part.split_once('\n').unwrap_or((part, ""));
        let before = milliseconds();
        run(&mut p, title, source);
        row(title, before);
        if shows {
            let before = milliseconds();
            p.snapshot();
            row(&format!("  snapshot after \"{title}\""), before);
        }
    }
}
fn run(p: &mut LivePage, step: &str, source: &str) {
    if let Err(e) = p.eval(source) {
        eprintln!("{step}: {e}");
    }
    p.run(Duration::from_secs(60));
    for line in std::mem::take(&mut p.page().console) {
        eprintln!("{step}: {line}");
    }
}

fn start() {
    // The first one pays for tables that all pages share.
    let before = milliseconds();
    let first = blank();
    println!(
        "the first page\t{}\t{}",
        milliseconds() - before,
        megabytes()
    );
    let (before, base) = (milliseconds(), megabytes());
    let all: Vec<LivePage> = (0..40).map(|_| blank()).collect();
    println!(
        "each page after it\t{}\t{}",
        (milliseconds() - before) / 40.0,
        (megabytes() - base) / 40.0
    );
    println!(
        "heap of its scripts\t0\t{}",
        first.vm.heap_bytes() as f64 / 1048576.0
    );
    drop(all);
    let before = milliseconds();
    for _ in 0..40 {
        let mut p = blank();
        p.read("<!DOCTYPE html><title>a</title><p>b");
        p.end();
        p.run(Duration::from_secs(1));
    }
    println!(
        "a page with a word in it, to its end\t{}\t0",
        (milliseconds() - before) / 40.0
    );
}

fn parse(data: &Path) {
    let Ok(dir) = std::fs::read_dir(data.join("pages")) else {
        return;
    };
    let mut files: Vec<_> = dir.flatten().map(|e| e.path()).collect();
    files.sort();
    for f in files {
        let text = std::fs::read_to_string(&f).unwrap_or_default();
        let name = f.file_stem().unwrap_or_default().to_string_lossy();
        let mut p = blank();
        let (before, base) = (milliseconds(), megabytes());
        p.read(&text);
        p.end();
        p.run(Duration::from_secs(60));
        let size = text.len() / 1024;
        println!(
            "{name}, {size} kB\t{}\t{}",
            milliseconds() - before,
            megabytes() - base
        );
        let before = milliseconds();
        p.snapshot();
        println!("  its snapshot\t{}\t0", milliseconds() - before);
    }
}
