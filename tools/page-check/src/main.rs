//! Checks the page engine against the web-platform-tests.
//!
//! ```text
//! page-check wpt [--suite DIR] [--jobs N] [--time-limit SECONDS]
//!                [--wpt-memory MIB] [--wpt-script-seconds N] [--report FILE] [--list-failures FILE] [--list-all FILE] [--server HOST:PORT] [--workers] [--https] PATH...
//!                                         with --workers only what runs in one
//! page-check show [--suite DIR] [--wpt-memory MIB] [--wpt-script-seconds N] PATH      one test with every subtest
//!   --wpt-script-seconds overrides the script watchdog up to --time-limit.
//!   --wpt-memory runs a diagnostic with MIB each for scripts and page data
//!   in each worker. Keep these results apart from the default reader budgets.
//! page-check page [--width PIXELS] FILE   a page of your own: console and HTML
//! page-check site [--html] [--first] [--eval CODE] [--most KB] [--keep DIR] URL...
//!                                         live pages, as Browse would load them;
//!                                         what is kept is not asked for again
//! page-check paint URL|FILE OUT.png [TOP...]
//! page-check paint --saved DIR OUT [TOP...]
//!                                         screens of a page as grey pictures
//! page-check pace [TIMES] --saved DIR
//!                                         a page as on a device so many times slower:
//!                                         its long steps and when it comes to rest
//!                                         With LINE=SECONDS also what its first
//!                                         screens lack after each so much work, and
//!                                         when Browse would let it rest; LEFT_OUT is
//!                                         a list of what Browse leaves out
//! page-check use --saved DIR OUT STEPS PAGE.js
//!                                         a page after each of a list of steps
//! page-check pieces MILLISECONDS [--saved DIR | FILE...]
//!                                         pages laid out in steps, how long the
//!                                         longest takes, and whether all comes
//!                                         out as in one go
//! page-check random [--suite DIR] SEED SECONDS [DIR]
//!                                         pages that call everything there is, or
//!                                         are made of pieces of the test files;
//!                                         those with a fault are kept in DIR
//! page-check texts [WORD...]              the most memory that pages of nothing but
//!                                         text take, each way it may be laid out
//! page-check leaves FILE...               what stays in memory of a page that is closed
//! page-check deep [--stack KB] [--levels N] [--time-limit SECONDS] [--from N] [worst|WORD...]
//!                                         everything that can stand in itself,
//!                                         a line for each
//! page-check speed [--data DIR] [CASE...] processor time and memory of pages
//! page-check speed-repeat [--data DIR] CASE STEP    one step for ever, to profile
//! ```

#[cfg(target_env = "musl")]
#[global_allocator]
static MEMORY: dlmalloc::GlobalDlmalloc = dlmalloc::GlobalDlmalloc;

mod deep;
mod driver;
/// What the browsers of this engine keep of the files of a site.
#[path = "../../../apps/browser/src/fresh.rs"]
#[allow(dead_code)]
mod fresh;
/// What [`fresh`] keeps.
mod jar {
    #[derive(Clone)]
    pub(crate) struct Answer {
        pub(crate) status: u16,
        pub(crate) url: String,
        pub(crate) headers: Vec<(String, String)>,
        pub(crate) body: Vec<u8>,
    }
}
mod files;
mod fonts;
mod leaves;
mod pace;
mod pictures;
mod pieces;
mod random;
mod remote;
mod run;
#[cfg(test)]
mod signin;
mod site;
mod sockets;
mod speed;
mod steps;
mod texts;
mod words;
mod zones;
#[path = "../../../crates/kobo-net/src/zstd.rs"]
mod zstd;

use std::path::PathBuf;
use std::time::Duration;

pub struct Settings {
    pub suite: PathBuf,
    pub jobs: usize,
    pub wpt_memory: Option<usize>,
    pub wpt_script: Option<Duration>,
    pub limit: Duration,
    /// One row per test URL, including passing files and incomplete runs.
    pub report: Option<PathBuf>,
    pub failures: Option<PathBuf>,
    /// Where to write each test that was run, and whether all of it passed.
    pub all: Option<PathBuf>,
    pub server: Option<String>,
    /// Run the tests in workers that can be, and no others.
    pub workers: bool,
    /// Run the tests that ask for a safe address, and no others.
    pub https: bool,
    /// Where answers of live sites are kept.
    pub kept: Option<PathBuf>,
    /// One page that was saved with all it loads.
    pub saved: Option<PathBuf>,
    pub html: bool,
    /// Run in a live page once it rests.
    pub eval: Option<String>,
    /// Scripts are broken off at moments that hang on this.
    pub breaks: Option<u64>,
    /// Turns are put aside after so many milliseconds.
    pub slice: Option<Duration>,
    /// Tell when the text can first be read.
    pub first: bool,
    /// The largest answer a live site may give, in bytes.
    pub most: usize,
    /// Bytes for the scripts of a painted page.
    pub heap: usize,
    /// The page is told of a small screen, as in Browse.
    pub phone: bool,
    /// How wide the window of a page is.
    pub width: u32,
    pub height: u32,
    /// Kilobytes of the stack a painted page has. With 0 it is that of the
    /// process.
    pub stack: usize,
    /// How deep the pages of `deep` are.
    pub levels: usize,
    /// The first of them that is wanted.
    pub from: usize,
    pub paths: Vec<String>,
    /// Pages and libraries for `speed`.
    pub data: PathBuf,
}

fn main() {
    let mut args = std::env::args().skip(1);
    let command = args.next().unwrap_or_default();
    let mut s = Settings {
        suite: PathBuf::from(std::env::var("WPT_SUITE").unwrap_or_else(|_| "wpt".into())),
        jobs: 4,
        wpt_memory: None,
        wpt_script: None,
        limit: Duration::from_secs(20),
        report: None,
        failures: None,
        all: None,
        server: None,
        workers: false,
        https: false,
        kept: None,
        saved: None,
        html: false,
        eval: None,
        breaks: None,
        slice: None,
        first: false,
        most: 4 << 20,
        heap: site::HEAP,
        phone: false,
        width: 536,
        height: 724,
        stack: 0,
        levels: 12_000,
        from: 0,
        paths: Vec::new(),
        data: "speed".into(),
    };
    while let Some(a) = args.next() {
        let mut value = || {
            args.next().unwrap_or_else(|| {
                eprintln!("{a} needs a value");
                std::process::exit(2)
            })
        };
        match a.as_str() {
            "--suite" => s.suite = value().into(),
            "--wpt-script-seconds" => match value().parse::<u64>() {
                Ok(n @ 1..=3600) => s.wpt_script = Some(Duration::from_secs(n)),
                _ => {
                    eprintln!("--wpt-script-seconds needs a number from 1 to 3600");
                    std::process::exit(2);
                }
            },
            "--wpt-memory" => match value().parse::<usize>() {
                Ok(mib @ 1..=1024) => s.wpt_memory = Some(mib),
                _ => {
                    eprintln!("--wpt-memory needs a number from 1 to 1024 MiB");
                    std::process::exit(2);
                }
            },
            "--jobs" => s.jobs = value().parse().unwrap_or(1),
            "--time-limit" => s.limit = Duration::from_secs(value().parse().unwrap_or(20)),
            "--report" => s.report = Some(value().into()),
            "--list-failures" => s.failures = Some(value().into()),
            "--list-all" => s.all = Some(value().into()),
            "--keep" => s.kept = Some(value().into()),
            "--saved" => s.saved = Some(value().into()),
            "--most" => s.most = value().parse().unwrap_or(2048) << 10,
            "--heap" => s.heap = value().parse().unwrap_or(128) << 20,
            "--eval" => s.eval = Some(value()),
            "--break" => s.breaks = value().parse().ok(),
            "--phone" => s.phone = true,
            "--slice" => s.slice = value().parse().ok().map(Duration::from_millis),
            "--first" => s.first = true,
            "--width" => s.width = value().parse().unwrap_or(536),
            "--height" => s.height = value().parse().unwrap_or(724),
            "--html" => s.html = true,
            "--workers" => s.workers = true,
            "--https" => s.https = true,
            "--data" => s.data = value().into(),
            "--stack" => s.stack = value().parse().unwrap_or(0),
            "--from" => s.from = value().parse().unwrap_or(0),
            "--levels" => s.levels = value().parse().unwrap_or(12_000),
            "--server" => s.server = Some(value()),
            _ => s.paths.push(a),
        }
    }
    if s.wpt_memory.is_some() || s.wpt_script.is_some() {
        if !matches!(command.as_str(), "wpt" | "show" | "worker") {
            eprintln!("WPT budget overrides apply only to wpt and show");
            std::process::exit(2);
        }
        if s.wpt_script.is_some_and(|n| n > s.limit) {
            eprintln!("--wpt-script-seconds must not exceed --time-limit");
            std::process::exit(2);
        }
        if command != "worker" {
            if let Some(mib) = s.wpt_memory {
                eprintln!(
                    "Diagnostic WPT run with {mib} MiB each for scripts and page data per worker"
                );
            }
            if let Some(n) = s.wpt_script {
                eprintln!("Diagnostic WPT run with a {n:?} script watchdog");
            }
        }
    }
    match command.as_str() {
        "wpt" => run::all(s),
        "worker" => run::worker(&s),
        "show" => run::show(&s),
        "page" => run::page(&s),
        "site" => site::visit(&s),
        "paint" if s.stack > 0 => {
            let thread = std::thread::Builder::new().stack_size(s.stack << 10);
            let page = thread.spawn(move || site::paint(&s));
            if page.expect("a thread").join().is_err() {
                std::process::exit(101);
            }
        }
        "paint" => site::paint(&s),
        "deep" => {
            let own = std::env::args().any(|a| a == "--time-limit");
            s.limit = if own {
                s.limit
            } else {
                Duration::from_secs(60)
            };
            deep::all(&s);
        }
        "pace" => pace::pace(&s),
        "leaves" => leaves::all(&s),
        "texts" => texts::all(&s),
        "random" => random::random(&s.suite, &s.paths),
        "use" => steps::take(&s),
        "pieces" => pieces::pieces(&s),
        "speed" => speed::all(&s.data, &s.paths),
        "speed-repeat" => {
            let word = |i| s.paths.get(i).map_or("", String::as_str);
            speed::repeat(&s.data, word(0), word(1), word(2));
        }
        "speed-one" => speed::one(&s.data, &s.paths[0]),
        _ => {
            eprintln!(
                "usage: page-check wpt|show|page|site|paint|pace|use|pieces|random|deep|speed|leaves|texts [options] PATH..."
            );
            std::process::exit(2);
        }
    }
}
