//! `page-check deep [--stack KB] [--levels N] [--time-limit SECONDS] [--from N] [WORD...]`:
//! everything that can stand in itself, so many levels deep, each in a process
//! of its own, as what is looked for takes the process down. With words only
//! those that have one of them in their names, and with `worst` one of each
//! kind that has ever failed. `--from` goes on where an earlier run ended.
//! There is a line for each as soon as it is
//! done, so that nothing is lost when the machine goes to sleep.
//!
//! In `deep.txt` a page follows after its name. `{{*text*}}` is there once for
//! each level, and so is `{{#text#}}`, with the number of the level and of the
//! next one in it; `{{N}}` is how many there are.

use crate::Settings;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

const PAGES: &str = include_str!("deep.txt");
/// One of each kind that has ever failed, for a slow machine: `deep worst`.
const WORST: &[&str] = &[
    "svg g",
    "svg svg",
    "svg use",
    "svg use ids",
    "svg symbol",
    "svg switch",
    "svg clipPath",
    "svg mask",
    "svg pattern",
    "svg marker",
    "svg text",
    "svg tspan",
    "svg textPath",
    "svg defs",
    "svg filter",
    "svg linearGradient",
    "html template",
    "html fieldset",
    "html marquee",
    "html ruby",
    "sheet media",
    "sheet supports",
    "sheet container",
    "sheet layer",
    "sheet scope",
    "sheet nest",
    "sheet nest &",
    "sheet starting",
    "value sheet calc",
    "value sheet paren",
    "value sheet min",
    "value sheet minus",
    "value var",
    "value sheet var",
    "value env",
    "value sheet env",
    "value mix",
    "value sheet mix",
    "value lightdark",
    "js regexp class",
    "js eval dots",
    "js eval call",
    "js eval ternary",
    "js eval assign",
    "js eval template",
    "js eval pow",
    "js eval nullish",
    "js rec json",
    "js rec focus",
    "js rec write",
    "js rec xhr",
    "js xpath",
    "js mutation",
    "more in clamp div ",
    "more in clamp span inline-block",
    "more in columns div float",
    "more in mask div inline-block",
    "bottom layout grid",
    "bottom layout columns",
    "bottom eval",
];

pub fn all(s: &Settings) {
    let words = &s.paths[..];
    let is_wanted = |name: &str| {
        let mut words = words.iter();
        s.paths.is_empty()
            || words.any(|w| name.contains(&**w) || w == "worst" && WORST.contains(&name))
    };
    let page = std::env::temp_dir().join(format!("page-check-deep-{}.html", std::process::id()));
    let screen = page.with_extension("png");
    let (mut count, mut bad) = (0, 0);
    let start = Instant::now();
    for entry in PAGES.split("== ").skip(1) {
        let (name, text) = entry.split_once('\n').unwrap_or((entry, ""));
        if !is_wanted(name) {
            continue;
        }
        count += 1;
        if count < s.from {
            continue;
        }
        let text = format!("<!doctype html>{}", filled(text.trim_end(), s.levels));
        std::fs::write(&page, text).expect("there is room for one page");
        let mut child = Command::new(std::env::current_exe().expect("this program"));
        child.arg("paint").args([&page, &screen]);
        child.args(["0", "--heap", "64", "--stack", &s.stack.to_string()]);
        if std::env::var_os("PATIENCE").is_none() {
            child.env("PATIENCE", "5");
        }
        let (said, took, most) = result(child, s.limit);
        bad += usize::from(said != "fine");
        let took = took.as_secs_f64();
        println!("{count} {name}: {said}, {took:.1} s, {most} MB");
    }
    let _ = std::fs::remove_file(&page);
    let _ = std::fs::remove_file(&screen);
    let took = start.elapsed().as_secs();
    let count = (count + 1).saturating_sub(s.from.max(1));
    println!("{count} constructs, {bad} not fine, {took} s");
}
/// How it ended, after how long, and the most memory it had.
pub fn result(mut child: Command, limit: Duration) -> (String, Duration, usize) {
    let child = child.stdout(Stdio::null()).stderr(Stdio::piped());
    let mut child = child.spawn().expect("this program starts");
    let start = Instant::now();
    let mut most = 0;
    let ended = loop {
        if let Some(status) = child.try_wait().ok().flatten() {
            break Some(status);
        }
        if start.elapsed() > limit {
            let _ = child.kill();
            let _ = child.wait();
            break None;
        }
        most = most.max(crate::random::memory(child.id()) >> 20);
        std::thread::sleep(Duration::from_millis(20));
    };
    let took = start.elapsed();
    let said = match ended {
        None => "NEVER ENDS".to_string(),
        Some(status) if status.success() => "fine".to_string(),
        Some(status) => {
            let mut text = String::new();
            if let Some(mut e) = child.stderr.take() {
                let _ = std::io::Read::read_to_string(&mut e, &mut text);
            }
            let why = text
                .lines()
                .find(|l| l.contains("overflow") || l.contains("panicked"));
            let last = text.lines().last().unwrap_or_default();
            format!("ENDED {status} {}", why.unwrap_or(last))
        }
    };
    (said, took, most)
}
fn filled(text: &str, levels: usize) -> String {
    let mut out = String::new();
    let mut rest = text;
    while let Some(at) = rest.find("{{") {
        out.push_str(&rest[..at]);
        let end = match &rest[at..at + 3] {
            "{{*" => "*}}",
            "{{#" => "#}}",
            _ => "}}",
        };
        let from = at + if end.len() == 3 { 3 } else { 2 };
        let to = rest[from..].find(end).map_or(rest.len(), |i| from + i);
        let inner = &rest[from..to];
        match end {
            "*}}" => out.push_str(&inner.repeat(levels)),
            "#}}" => (0..levels).for_each(|i| {
                let next = inner.replace("{{i+1}}", &(i + 1).to_string());
                out.push_str(&next.replace("{{i}}", &i.to_string()));
            }),
            _ => out.push_str(&levels.to_string()),
        }
        rest = rest.get(to + end.len()..).unwrap_or_default();
    }
    out + rest
}

#[cfg(test)]
mod tests {
    #[test]
    fn all_that_are_the_worst_are_there() {
        let names = super::PAGES.split("== ").filter_map(|e| e.lines().next());
        let names: Vec<&str> = names.collect();
        assert!(super::WORST.iter().all(|w| names.contains(w)));
    }
    #[test]
    fn a_page_is_filled_with_as_many_levels_as_are_wanted() {
        let page = "a{{*<g>*}}b{{#<i id=a{{i}} b=a{{i+1}}>#}}c{{N}}d";
        let filled = super::filled(page, 2);
        assert_eq!(filled, "a<g><g>b<i id=a0 b=a1><i id=a1 b=a2>c2d");
        for entry in super::PAGES.split("== ").skip(1) {
            let filled = super::filled(entry, 3);
            let is_left = ["{{*", "{{#", "{{N"].iter().any(|s| filled.contains(s));
            assert!(!is_left && filled.contains('\n'), "{entry}");
        }
    }
}
