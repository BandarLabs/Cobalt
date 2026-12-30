//! What tests share that try things until something breaks.

use std::io::{stderr, Write};
use std::process::{exit, id, Command};
use std::sync::Mutex;
use std::time::Duration;

/// What is tried now, and where the last panic was.
static NOW: Mutex<String> = Mutex::new(String::new());
static WHERE: Mutex<String> = Mutex::new(String::new());

pub fn now(what: String) {
    *NOW.lock().expect("nobody else fails") = what;
}
pub fn last_place() -> String {
    WHERE.lock().expect("nobody else fails").clone()
}
/// Remembers where panics are, for whoever goes on after one.
pub fn keep_places() {
    std::panic::set_hook(Box::new(|p| {
        let place = p.location().map(ToString::to_string);
        *WHERE.lock().expect("nobody else fails") = place.unwrap_or_default();
        eprintln!("{p}");
    }));
}
/// How long the tests run that are to run for long.
pub fn long() -> Duration {
    let long = std::env::var("SECONDS").ok().and_then(|s| s.parse().ok());
    Duration::from_secs(long.unwrap_or(60))
}
/// The memory this process has, in kilobytes.
fn memory() -> Option<u64> {
    let id = id().to_string();
    let out = Command::new("ps").args(["-o", "rss=", "-p", &id]).output();
    let text = String::from_utf8(out.ok()?.stdout).ok()?;
    text.trim().parse().ok()
}
/// Ends the program when it takes more memory than anything here may take,
/// beside what other tests in the same process have already. Where the system
/// keeps what was given back, as some do unless MallocLargeCache=0 is set, that
/// counts as well.
pub fn watch_memory() {
    let most = memory().unwrap_or(0) + (400 << 10);
    std::thread::spawn(move || loop {
        if memory().is_some_and(|k| k > most) {
            let now = NOW.lock().expect("nobody else fails");
            // What tests print is kept until they are over, and this one never
            // is, so it is written past that.
            let _ = writeln!(stderr(), "more than 400 MB of memory are in use\n{now}");
            exit(1);
        }
        std::thread::sleep(Duration::from_millis(50));
    });
}
