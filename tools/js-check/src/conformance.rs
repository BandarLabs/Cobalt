//! Runs the language's own test suite and says how much of it holds.
//!
//! The engine never runs in this process. Tests are handed one at a time to
//! worker processes, and a worker that dies or stops answering is replaced, so
//! a crash is a result like any other: it names the test that caused it.

use crate::front::{Front, Mode};
use crate::report::{Case, Outcome, Report};
use crate::skips::Skips;
use crate::{paths, worker, Options};
use std::collections::BTreeMap;
use std::io::{BufRead, BufReader, IsTerminal, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, Command, ExitCode, Stdio};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc::{channel, Receiver, RecvTimeoutError};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// How much longer than its own limit a worker may take before it is ended.
/// The engine should stop itself, and reaching this means that it could not.
const GRACE: Duration = Duration::from_secs(5);

/// Tests a worker runs before it is replaced. Memory that an engine fails to
/// give back would otherwise add up over thousands of tests, and the test
/// blamed for it would be whichever came last.
const WORKER_LIFE: usize = 1000;

struct Settings {
    suite: PathBuf,
    jobs: usize,
    limit: usize,
    heap: usize,
}

struct Job {
    name: String,
    mode: Mode,
}

pub fn main(arguments: &[String]) -> Result<ExitCode, String> {
    let mut options = Options::new(arguments);
    let mut suite = None;
    let mut filters = Vec::new();
    let mut wanted = Vec::new();
    let mut list = None;
    let mut expected = None;
    let mut settings = Settings {
        suite: PathBuf::new(),
        jobs: std::thread::available_parallelism().map_or(4, |count| count.get()),
        limit: 10,
        heap: 512,
    };
    while let Some(option) = options.next() {
        match option {
            "--filter" => filters.push(options.value(option)?.to_owned()),
            "--with-feature" => wanted.push(options.value(option)?.to_owned()),
            "--suite" => suite = Some(options.value(option)?),
            "--jobs" => settings.jobs = options.number(option)?,
            "--time-limit" => settings.limit = options.number(option)?,
            "--heap-mib" => settings.heap = options.number(option)?,
            "--list-failures" => list = Some(options.value(option)?),
            "--expected" => expected = Some(options.value(option)?),
            other => return Err(format!("unknown option {other}")),
        }
    }
    settings.suite = paths::folder(suite, "TEST262", "test262/repo")?;
    // Read before the run, so that a mistyped name costs a second and not the
    // whole run.
    let expected = expected.map(read_expected).transpose()?;

    let features = std::fs::read_to_string(settings.suite.join("features.txt"))
        .map_err(|error| format!("{}/features.txt: {error}", settings.suite.display()))?;
    let skips = Skips::new(&features, wanted);

    let mut names = Vec::new();
    collect(&settings.suite, Path::new("test"), &mut names)?;
    names.retain(|name| filters.is_empty() || filters.iter().any(|text| name.contains(text)));
    names.sort();
    if names.is_empty() {
        return Err("no test matches the filter".into());
    }

    let mut report = Report::default();
    let mut jobs = Vec::new();
    for name in names {
        let bytes = std::fs::read(settings.suite.join(&name))
            .map_err(|error| format!("{name}: {error}"))?;
        let front = Front::parse(&String::from_utf8_lossy(&bytes))
            .map_err(|error| format!("{name}: {error}"))?;
        match skips.reason(&name, &front) {
            Some(reason) => report.skip(&name, &front.features, &reason),
            None => {
                report.expect(&name, &front.features);
                jobs.extend(front.modes().into_iter().map(|mode| Job {
                    name: name.clone(),
                    mode,
                }));
            }
        }
    }

    let started = Instant::now();
    let mut cases = run_all(&settings, &jobs, settings.jobs)?;
    retry_slow(&settings, &mut cases)?;
    cases.sort_by(|a, b| (&a.name, a.mode).cmp(&(&b.name, b.mode)));
    report.add(cases);
    report.print(started.elapsed());

    if let Some(path) = list {
        std::fs::write(path, report.failures()).map_err(|error| format!("{path}: {error}"))?;
    }
    if let Some(expected) = expected {
        return Ok(compare(&report, &expected));
    }
    Ok(ExitCode::SUCCESS)
}

/// Finds the tests under a folder. Files with `_FIXTURE` in the name are parts
/// of other tests and mean nothing alone.
fn collect(suite: &Path, folder: &Path, out: &mut Vec<String>) -> Result<(), String> {
    let whole = suite.join(folder);
    let entries = std::fs::read_dir(&whole)
        .map_err(|error| format!("{} is not a copy of the suite: {error}", whole.display()))?;
    for entry in entries {
        let entry = entry.map_err(|error| error.to_string())?;
        let path = folder.join(entry.file_name());
        let kind = entry.file_type().map_err(|error| error.to_string())?;
        let name = path.to_string_lossy().into_owned();
        if kind.is_dir() {
            collect(suite, &path, out)?;
        } else if name.ends_with(".js") && !name.contains("_FIXTURE") {
            out.push(name);
        }
    }
    Ok(())
}

fn run_all(settings: &Settings, jobs: &[Job], workers: usize) -> Result<Vec<Case>, String> {
    let next = AtomicUsize::new(0);
    let cases = Mutex::new(Vec::with_capacity(jobs.len()));
    let trouble = Mutex::new(None);
    std::thread::scope(|scope| {
        for _ in 0..workers.min(jobs.len()) {
            scope.spawn(|| {
                if let Err(error) = work(settings, jobs, &next, &cases) {
                    // Without a worker there is nothing to test with, so the
                    // others are told that the list is finished.
                    next.store(jobs.len(), Ordering::Relaxed);
                    *trouble.lock().unwrap() = Some(error);
                }
            });
        }
        progress(jobs.len(), &cases, &trouble);
    });
    match trouble.into_inner().unwrap() {
        Some(error) => Err(error),
        None => Ok(cases.into_inner().unwrap()),
    }
}

/// Runs the tests that ran out of time once more, alone.
///
/// The limit is measured on the wall clock, and a busy machine can use it up
/// by itself. A test that is truly slow is slow again.
fn retry_slow(settings: &Settings, cases: &mut Vec<Case>) -> Result<(), String> {
    let slow: Vec<Job> = cases
        .iter()
        .filter(|case| case.outcome == Outcome::Timeout)
        .map(|case| Job {
            name: case.name.clone(),
            mode: case.mode,
        })
        .collect();
    // More than this is an engine that hangs and not a busy machine.
    if slow.is_empty() || slow.len() > 60 {
        return Ok(());
    }
    eprintln!("running {} slow tests again", slow.len());
    let again = run_all(settings, &slow, 2)?;
    cases.retain(|case| case.outcome != Outcome::Timeout);
    cases.extend(again);
    Ok(())
}

fn progress(total: usize, cases: &Mutex<Vec<Case>>, trouble: &Mutex<Option<String>>) {
    let live = std::io::stderr().is_terminal();
    let mut shown = Instant::now();
    loop {
        std::thread::sleep(Duration::from_millis(50));
        let (done, passed) = {
            let cases = cases.lock().unwrap();
            let passed = cases.iter().filter(|case| case.outcome == Outcome::Pass);
            (cases.len(), passed.count())
        };
        if done >= total || trouble.lock().unwrap().is_some() {
            break;
        }
        // In a log each line stays, so there are fewer of them.
        let every = if live { 1 } else { 20 };
        if shown.elapsed() >= Duration::from_secs(every) {
            shown = Instant::now();
            let end = if live { "\r" } else { "\n" };
            eprint!("{done} of {total} runs done, {passed} passed{end}");
        }
    }
    if live {
        eprint!("\r\u{1b}[K");
    }
}

/// One thread's share: takes jobs until none are left, keeping a worker alive.
fn work(
    settings: &Settings,
    jobs: &[Job],
    next: &AtomicUsize,
    cases: &Mutex<Vec<Case>>,
) -> Result<(), String> {
    let mut held: Option<Process> = None;
    while let Some(job) = jobs.get(next.fetch_add(1, Ordering::Relaxed)) {
        let mut process = match held.take() {
            Some(process) if process.served < WORKER_LIFE => process,
            _ => Process::start(settings)?,
        };
        let limit = Duration::from_secs(settings.limit as u64) + GRACE;
        let path = settings.suite.join(&job.name);
        let (outcome, message) = match process.ask(job.mode, &path, limit) {
            Some(verdict) => {
                held = Some(process);
                verdict
            }
            None => process.autopsy(),
        };
        cases.lock().unwrap().push(Case {
            name: job.name.clone(),
            mode: job.mode,
            outcome,
            message,
        });
    }
    Ok(())
}

/// A worker, with threads reading what it says so that waiting can time out.
struct Process {
    child: Child,
    input: ChildStdin,
    verdicts: Receiver<String>,
    /// The latest lines of its error output, which is where a panic or an
    /// exhausted stack is explained.
    complaints: Arc<Mutex<Vec<String>>>,
    served: usize,
    hung: bool,
}

impl Process {
    fn start(settings: &Settings) -> Result<Process, String> {
        let mut child = Command::new(paths::this_program()?)
            .arg(worker::COMMAND)
            .arg("--harness")
            .arg(settings.suite.join("harness"))
            .args(["--time-limit", &settings.limit.to_string()])
            .args(["--heap-mib", &settings.heap.to_string()])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .map_err(|error| format!("cannot start a worker: {error}"))?;
        let input = child.stdin.take().ok_or("a worker has no input")?;
        let output = child.stdout.take().ok_or("a worker has no output")?;
        let errors = child.stderr.take().ok_or("a worker has no error output")?;

        let (send, verdicts) = channel();
        std::thread::spawn(move || {
            for line in lines(output) {
                if let Some((_, verdict)) = line.split_once(worker::MARK) {
                    if send.send(verdict.to_owned()).is_err() {
                        break;
                    }
                }
            }
        });
        let complaints = Arc::new(Mutex::new(Vec::new()));
        let kept = Arc::clone(&complaints);
        std::thread::spawn(move || {
            for line in lines(errors) {
                let mut kept = kept.lock().unwrap();
                if kept.len() == 8 {
                    kept.remove(0);
                }
                kept.push(line);
            }
        });
        Ok(Process {
            child,
            input,
            verdicts,
            complaints,
            served: 0,
            hung: false,
        })
    }

    /// The verdict on one test, or nothing if the worker is of no more use.
    fn ask(&mut self, mode: Mode, path: &Path, limit: Duration) -> Option<(Outcome, String)> {
        self.served += 1;
        self.complaints.lock().unwrap().clear();
        writeln!(self.input, "{}\t{}", mode.name(), path.display()).ok()?;
        match self.verdicts.recv_timeout(limit) {
            Ok(line) => {
                let (word, message) = line.split_once('\t').unwrap_or((&line, ""));
                Some((Outcome::from_name(word)?, message.to_owned()))
            }
            Err(error) => {
                self.hung = error == RecvTimeoutError::Timeout;
                None
            }
        }
    }

    /// Works out what became of a worker that did not answer.
    fn autopsy(mut self) -> (Outcome, String) {
        if self.hung {
            let _ = self.child.kill();
            let _ = self.child.wait();
            return (
                Outcome::Timeout,
                "ended from outside: the engine did not stop at its time limit".into(),
            );
        }
        let ending = match self.child.wait() {
            Ok(status) if status.code() == Some(worker::PANICKED) => "panic".to_owned(),
            Ok(status) => status.to_string(),
            Err(error) => error.to_string(),
        };
        // The thread reading its last words may be a moment behind its end.
        std::thread::sleep(Duration::from_millis(20));
        let words = self.complaints.lock().unwrap().join(" ");
        let words: String = words.replace('\t', " ").trim().chars().take(300).collect();
        (Outcome::Crash, format!("{ending}: {words}"))
    }
}

impl Drop for Process {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

/// Lines that may not be text, because a broken engine can print anything.
fn lines(from: impl std::io::Read) -> impl Iterator<Item = String> {
    let mut from = BufReader::new(from);
    std::iter::from_fn(move || {
        let mut line = Vec::new();
        match from.read_until(b'\n', &mut line) {
            Ok(0) | Err(_) => None,
            Ok(_) => Some(String::from_utf8_lossy(&line).trim_end().to_owned()),
        }
    })
}

/// Known failures by test and mode, as `--list-failures` wrote them.
type Expected = BTreeMap<(String, Mode), Outcome>;

fn read_expected(path: &str) -> Result<Expected, String> {
    let text = std::fs::read_to_string(path).map_err(|error| format!("{path}: {error}"))?;
    let mut expected = Expected::new();
    for line in text.lines() {
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let mut fields = line.split('\t');
        let entry = (|| {
            let name = fields.next()?.to_owned();
            let mode = Mode::from_name(fields.next()?)?;
            let outcome = Outcome::from_name(fields.next()?)?;
            Some(((name, mode), outcome))
        })();
        let (key, outcome) = entry.ok_or(format!("{path}: cannot read the line {line}"))?;
        expected.insert(key, outcome);
    }
    Ok(expected)
}

/// Compares with the known failures and decides the exit code.
///
/// A failure that has turned into a crash counts as new, because it is worse.
/// One that now passes is only mentioned: whoever fixed it should not be
/// stopped, but the list should shrink or it stops protecting the fix.
fn compare(report: &Report, expected: &Expected) -> ExitCode {
    let mut new = Vec::new();
    let mut fixed = Vec::new();
    for case in &report.cases {
        let known = expected.get(&(case.name.clone(), case.mode));
        match (case.outcome, known) {
            (Outcome::Pass, Some(_)) => fixed.push(case),
            (Outcome::Pass, None) => {}
            (_, None) => new.push(case),
            (Outcome::Crash, Some(before)) if *before != Outcome::Crash => new.push(case),
            _ => {}
        }
    }
    println!();
    if !fixed.is_empty() {
        println!(
            "{} listed failures now pass and can come off the list:",
            fixed.len()
        );
        for case in fixed.iter().take(20) {
            println!("  {} ({})", case.name, case.mode.name());
        }
        if fixed.len() > 20 {
            println!("  and {} more", fixed.len() - 20);
        }
    }
    if new.is_empty() {
        println!("Nothing failed that was not already on the list.");
        return ExitCode::SUCCESS;
    }
    println!("{} new failures:", new.len());
    for case in &new {
        println!("  {}", case.line());
    }
    ExitCode::FAILURE
}
