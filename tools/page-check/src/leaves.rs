//! What a page leaves behind when it is closed. One program shows page after
//! page for weeks, so that a little that stays each time would fill it.

use crate::{random, site, Settings};

/// So often a page is opened before anything is compared, since fonts and
/// tables that are read once stay on purpose.
const FIRST: usize = 4;
const AFTER: usize = 12;
/// What memory a process has goes up and down by itself. Only what still goes up
/// so many times later stays.
const LATER: usize = 24;

/// Opens and closes each page many times and tells which take more memory
/// each time.
pub fn all(s: &Settings) {
    site::HURRY.store(true, std::sync::atomic::Ordering::Relaxed);
    let mut bad = 0;
    for page in &s.paths {
        let mut had = 0;
        for n in 1..=FIRST + AFTER + LATER {
            let mut l = match site::load(s, page, site::SCREEN, true) {
                Ok(l) => l,
                Err(why) => {
                    println!("{page}: {why}");
                    break;
                }
            };
            random::use_it(&mut l.p, n as u64);
            drop(l);
            if std::env::var_os("STEP").is_some() {
                // Somebody looks at the memory now, and says when to go on.
                println!("{n}");
                let _ = std::io::stdin().read_line(&mut String::new());
            }
            let has = kept() >> 10;
            if n == FIRST {
                had = has;
            } else if n == FIRST + AFTER || n == FIRST + AFTER + LATER {
                let each = has.saturating_sub(had) / (n - FIRST);
                // Pieces of memory lie differently each time.
                let is_bad = each > 64;
                if is_bad && n == FIRST + AFTER {
                    continue;
                }
                bad += usize::from(is_bad);
                let mark = if is_bad { "LEAVES" } else { "fine" };
                println!("{mark} {each} KB each time, {has} KB in all: {page}");
                break;
            }
        }
    }
    println!("{} pages, {bad} that leave something", s.paths.len());
    std::process::exit(i32::from(bad > 0));
}

/// The memory that this program still has, in bytes. What it has given back but
/// what nobody has taken away yet is not counted where the system tells.
fn kept() -> usize {
    let me = std::process::id();
    let out = std::process::Command::new("footprint")
        .args(["-f", "bytes", "-p", &me.to_string()])
        .output();
    let text = out.map(|o| String::from_utf8_lossy(&o.stdout).into_owned());
    let text = text.unwrap_or_default();
    let number = |l: &str| {
        l.split_once("phys_footprint:")?
            .1
            .split_whitespace()
            .next()?
            .parse()
            .ok()
    };
    match text.lines().find_map(number) {
        Some(n) => n,
        None => random::memory(me),
    }
}
