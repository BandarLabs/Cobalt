//! Adds up verdicts and prints them.

use crate::front::Mode;
use std::collections::{BTreeMap, HashMap};
use std::fmt::Write;
use std::time::Duration;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Outcome {
    Pass,
    Fail,
    Timeout,
    Crash,
}

impl Outcome {
    pub fn name(self) -> &'static str {
        match self {
            Outcome::Pass => "pass",
            Outcome::Fail => "fail",
            Outcome::Timeout => "timeout",
            Outcome::Crash => "crash",
        }
    }

    pub fn from_name(name: &str) -> Option<Outcome> {
        [
            Outcome::Pass,
            Outcome::Fail,
            Outcome::Timeout,
            Outcome::Crash,
        ]
        .into_iter()
        .find(|outcome| outcome.name() == name)
    }
}

/// One file run one way.
#[derive(Debug)]
pub struct Case {
    pub name: String,
    pub mode: Mode,
    pub outcome: Outcome,
    pub message: String,
}

impl Case {
    pub fn line(&self) -> String {
        format!(
            "{}\t{}\t{}\t{}",
            self.name,
            self.mode.name(),
            self.outcome.name(),
            self.message
        )
    }
}

#[derive(Default, Clone, Copy)]
struct Tally {
    pass: usize,
    fail: usize,
    timeout: usize,
    crash: usize,
    skip: usize,
}

impl Tally {
    fn add(&mut self, outcome: Outcome) {
        match outcome {
            Outcome::Pass => self.pass += 1,
            Outcome::Fail => self.fail += 1,
            Outcome::Timeout => self.timeout += 1,
            Outcome::Crash => self.crash += 1,
        }
    }

    fn run(&self) -> usize {
        self.pass + self.fail + self.timeout + self.crash
    }

    fn row(&self, name: &str) -> String {
        format!(
            "{name:<44} {:>6} {:>6} {:>6} {:>8} {:>6} {:>6} {:>8}",
            self.run(),
            self.pass,
            self.fail,
            self.timeout,
            self.crash,
            self.skip,
            share(self.pass, self.run()),
        )
    }
}

/// A percentage that never rounds up to a perfect score.
fn share(part: usize, whole: usize) -> String {
    if whole == 0 {
        return "-".into();
    }
    let hundredths = part * 10_000 / whole;
    format!("{}.{:02}%", hundredths / 100, hundredths % 100)
}

const HEADINGS: &str = "   run   pass   fail  timeout  crash   skip   passed";

#[derive(Default)]
pub struct Report {
    pub cases: Vec<Case>,
    /// The features of every test that was run.
    features: HashMap<String, Vec<String>>,
    skipped: Vec<(String, Vec<String>)>,
    reasons: BTreeMap<String, usize>,
}

impl Report {
    pub fn skip(&mut self, name: &str, features: &[String], reason: &str) {
        self.skipped.push((name.to_owned(), features.to_vec()));
        *self.reasons.entry(reason.to_owned()).or_default() += 1;
    }

    pub fn expect(&mut self, name: &str, features: &[String]) {
        self.features.insert(name.to_owned(), features.to_vec());
    }

    pub fn add(&mut self, cases: Vec<Case>) {
        self.cases = cases;
    }

    /// Every run that did not pass, one on a line, in the form that
    /// `--expected` reads.
    pub fn failures(&self) -> String {
        self.cases
            .iter()
            .filter(|case| case.outcome != Outcome::Pass)
            .fold(String::new(), |mut text, case| {
                let _ = writeln!(text, "{}", case.line());
                text
            })
    }

    /// A file's verdict is the worst of its runs, so a test that only works in
    /// sloppy code has not passed.
    fn files(&self) -> BTreeMap<&str, Outcome> {
        let mut files = BTreeMap::new();
        for case in &self.cases {
            let worst = files.entry(case.name.as_str()).or_insert(Outcome::Pass);
            *worst = case.outcome.max(*worst);
        }
        files
    }

    pub fn print(&self, took: Duration) {
        let files = self.files();
        let mut total = Tally::default();
        let mut folders: BTreeMap<&str, Tally> = BTreeMap::new();
        let mut features: BTreeMap<&str, Tally> = BTreeMap::new();
        for (name, outcome) in &files {
            total.add(*outcome);
            folders.entry(folder(name)).or_default().add(*outcome);
            for feature in self.features.get(*name).into_iter().flatten() {
                features.entry(feature).or_default().add(*outcome);
            }
        }
        for (name, listed) in &self.skipped {
            total.skip += 1;
            folders.entry(folder(name)).or_default().skip += 1;
            for feature in listed {
                features.entry(feature).or_default().skip += 1;
            }
        }

        println!("{:<44} {HEADINGS}", "By folder");
        for (name, tally) in &folders {
            println!("{}", tally.row(name));
        }

        let troubled = |tally: &Tally| tally.pass < tally.run();
        println!("\n{:<44} {HEADINGS}", "By feature, where something failed");
        for (name, tally) in features.iter().filter(|(_, tally)| troubled(tally)) {
            println!("{}", tally.row(name));
        }
        let whole = features
            .values()
            .filter(|tally| tally.run() > 0 && !troubled(tally))
            .count();
        println!("{whole} other features passed every test that was run.");

        self.print_messages();
        self.print_reasons();

        println!("\n{:<44} {HEADINGS}", "Totals");
        println!("{}", total.row("tests"));
        for mode in [Mode::Sloppy, Mode::Strict, Mode::Module, Mode::Raw] {
            let mut tally = Tally::default();
            for case in self.cases.iter().filter(|case| case.mode == mode) {
                tally.add(case.outcome);
            }
            println!("{}", tally.row(&format!("runs, {}", mode.name())));
        }
        let every = total.run() + total.skip;
        println!(
            "\n{} of the {} tests that were run passed ({}). Counting the {} skipped as not passed, {} of {} did ({}). Took {} s.",
            total.pass,
            total.run(),
            share(total.pass, total.run()),
            total.skip,
            total.pass,
            every,
            share(total.pass, every),
            took.as_secs(),
        );
    }

    /// Short lists are shown whole. Long ones are grouped by message, because
    /// one missing piece of an engine shows up as hundreds of failures that
    /// say the same thing.
    fn print_messages(&self) {
        let missed: Vec<&Case> = self
            .cases
            .iter()
            .filter(|case| case.outcome != Outcome::Pass)
            .collect();
        if missed.is_empty() {
            return;
        }
        if missed.len() <= 40 {
            println!("\nWhat did not pass");
            for case in missed {
                println!(
                    "  {} ({}) {}: {}",
                    case.name,
                    case.mode.name(),
                    case.outcome.name(),
                    case.message
                );
            }
            return;
        }
        let mut groups: BTreeMap<String, (usize, &str)> = BTreeMap::new();
        for case in missed {
            // The numbers in a crash say where in the engine it happened.
            let message = match case.outcome {
                Outcome::Crash => case.message.chars().take(160).collect(),
                _ => general(&case.message),
            };
            let key = format!("{}: {message}", case.outcome.name());
            groups.entry(key).or_insert((0, &case.name)).0 += 1;
        }
        let mut groups: Vec<_> = groups.into_iter().collect();
        groups.sort_by_key(|(_, (count, _))| std::cmp::Reverse(*count));
        println!("\nMost common messages, each with one test that gave it");
        for (message, (count, example)) in groups.iter().take(25) {
            println!("{count:>6}  {message}\n        {example}");
        }
    }

    fn print_reasons(&self) {
        if self.reasons.is_empty() {
            return;
        }
        println!("\nSkipped, and not counted as passed");
        let mut reasons: Vec<_> = self.reasons.iter().collect();
        reasons.sort_by_key(|(_, count)| std::cmp::Reverse(**count));
        for (reason, count) in reasons {
            println!("{count:>6}  {reason}");
        }
    }
}

/// The first two folders of a name, below the one that holds every test.
fn folder(name: &str) -> &str {
    let name = name.strip_prefix("test/").unwrap_or(name);
    let mut slashes = name.match_indices('/').map(|(at, _)| at);
    match (slashes.next(), slashes.next()) {
        (_, Some(second)) => &name[..second],
        (Some(first), None) => &name[..first],
        (None, None) => name,
    }
}

/// A message with the parts that differ between tests taken out, and without
/// the name of the harness's own error, which nearly all of them begin with.
fn general(message: &str) -> String {
    let message = message.replace("Test262Error: ", "");
    let mut out = String::new();
    let mut quoted = false;
    for c in message.chars().take(160) {
        match c {
            '\u{ab}' => {
                quoted = true;
                out.push(c);
            }
            '\u{bb}' => {
                quoted = false;
                out.push(c);
            }
            _ if quoted => {}
            c if c.is_ascii_digit() => {
                if !out.ends_with('N') {
                    out.push('N');
                }
            }
            c => out.push(c),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_share_is_never_rounded_up() {
        assert_eq!(share(9999, 10_000), "99.99%");
        assert_eq!(share(99_999, 100_000), "99.99%");
        assert_eq!(share(3, 3), "100.00%");
        assert_eq!(share(0, 0), "-");
    }

    #[test]
    fn a_test_belongs_to_its_first_two_folders() {
        assert_eq!(folder("test/built-ins/Array/from/a.js"), "built-ins/Array");
        assert_eq!(folder("test/language/a.js"), "language");
    }

    #[test]
    fn a_file_is_as_good_as_its_worst_run() {
        let mut report = Report::default();
        let case = |mode, outcome| Case {
            name: "test/a/b/c.js".into(),
            mode,
            outcome,
            message: String::new(),
        };
        report.add(vec![
            case(Mode::Sloppy, Outcome::Pass),
            case(Mode::Strict, Outcome::Crash),
        ]);
        assert_eq!(report.files()["test/a/b/c.js"], Outcome::Crash);
    }

    #[test]
    fn messages_about_different_values_are_one_group() {
        assert_eq!(
            general("Test262Error: Expected SameValue(«1», «abc») at 12:5"),
            "Expected SameValue(«», «») at N:N"
        );
    }
}
