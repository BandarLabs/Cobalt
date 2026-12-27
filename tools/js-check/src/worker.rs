//! Runs tests one at a time in a process that is allowed to die.
//!
//! The parent writes a mode and a path on a line and reads a verdict on a line.
//! Nothing else is agreed between them, so whatever a broken engine does to
//! this process costs one test and the time to start another.

use crate::front::{Front, Mode, Negative};
use crate::{modules, Options};
use kobo_js::{Limits, PromiseState, Throw, Value, Vm};
use std::collections::HashMap;
use std::io::{BufRead, Write};
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::time::{Duration, Instant};

pub const COMMAND: &str = "conformance-worker";

/// Marks the lines meant for the parent. An engine being worked on may print
/// to standard output, and that must not be read as a verdict.
pub const MARK: &str = "\u{1e}verdict\t";

/// The exit code of a worker whose engine panicked, chosen so the parent can
/// tell it from an ordinary end.
pub const PANICKED: i32 = 101;

struct Worker {
    harness: PathBuf,
    /// Harness files are read for nearly every test, so each is read once.
    files: HashMap<String, String>,
    limit: Duration,
    heap: usize,
}

/// Why a test did not pass.
enum Miss {
    Wrong(String),
    OutOfTime,
}

pub fn main(arguments: &[String]) -> Result<ExitCode, String> {
    let mut options = Options::new(arguments);
    let mut harness = None;
    let mut limit = 10;
    let mut heap = 512;
    while let Some(option) = options.next() {
        match option {
            "--harness" => harness = Some(PathBuf::from(options.value(option)?)),
            "--time-limit" => limit = options.number(option)?,
            "--heap-mib" => heap = options.number(option)?,
            other => return Err(format!("unknown option {other}")),
        }
    }
    let mut worker = Worker {
        harness: harness.ok_or("--harness is needed")?,
        files: HashMap::new(),
        limit: Duration::from_secs(limit as u64),
        heap: heap * 1024 * 1024,
    };

    // Leaving at once, instead of aborting, keeps the system from writing a
    // crash report for every panic. While an engine is young there are
    // thousands of them, and each report costs disk space and half a second.
    std::panic::set_hook(Box::new(|panic| {
        eprintln!("{}", panicked(panic));
        std::process::exit(PANICKED);
    }));

    for line in std::io::stdin().lock().lines() {
        let line = line.map_err(|error| error.to_string())?;
        let Some((mode, path)) = line.split_once('\t') else {
            return Err(format!("cannot read the request {line}"));
        };
        let mode = Mode::from_name(mode).ok_or(format!("unknown mode {mode}"))?;
        let verdict = match worker.test(Path::new(path), mode) {
            Ok(()) => "pass\t".to_owned(),
            Err(Miss::Wrong(message)) => format!("fail\t{}", one_line(&message)),
            Err(Miss::OutOfTime) => "timeout\tstopped at the time limit".to_owned(),
        };
        let mut out = std::io::stdout().lock();
        writeln!(out, "{MARK}{verdict}")
            .and_then(|()| out.flush())
            .map_err(|error| error.to_string())?;
    }
    Ok(ExitCode::SUCCESS)
}

/// A panic's place and message on one line, with the place first and short,
/// because that is what tells one bug in the engine from another.
pub fn panicked(panic: &std::panic::PanicHookInfo<'_>) -> String {
    let place = panic.location().map_or(String::new(), |place| {
        let file = place.file();
        let file = file.rfind("/src/").map_or(file, |at| &file[at + 1..]);
        format!("{file}:{}: ", place.line())
    });
    let message = panic.payload();
    let message = message
        .downcast_ref::<String>()
        .map(String::as_str)
        .or_else(|| message.downcast_ref::<&str>().copied())
        .unwrap_or("no message");
    one_line(&format!("{place}{message}"))
}

/// Verdicts travel on one line, and a message can quote a whole program.
fn one_line(message: &str) -> String {
    let mut line: String = message
        .chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .take(300)
        .collect();
    line.truncate(line.trim_end().len());
    line
}

/// With `COLLECT` in the environment garbage is collected so many times during
/// each test, at random moments.
fn collects() -> Option<u32> {
    let often = std::env::var("COLLECT").ok()?.parse().ok();
    often.filter(|&n| n > 0)
}

impl Worker {
    fn test(&mut self, path: &Path, mode: Mode) -> Result<(), Miss> {
        let bytes = std::fs::read(path)
            .map_err(|error| Miss::Wrong(format!("cannot read the test: {error}")))?;
        let source = String::from_utf8_lossy(&bytes);
        let front = Front::parse(&source).map_err(Miss::Wrong)?;

        let deadline = Instant::now() + self.limit;
        let mut vm = Vm::new(Limits {
            heap: self.heap,
            deadline: Some(deadline),
        });
        vm.install_test_host();
        // A page's main thread may not wait and a worker may. The test host is
        // a worker except in the few tests about the other case.
        vm.agent_can_suspend = !front.has("CanBlockIsFalse");
        modules::install(&mut vm);
        if let Some(often) = collects() {
            vm.collect_at_random = Some((source.len() as u64 | 1 << 40, often));
            // The first time is soon.
            vm.heap.poll = 0;
        }
        // Most tests are alone, and starting nothing costs least.
        let has_agents = front.includes.iter().any(|f| f == "atomicsHelper.js");
        if has_agents {
            crate::agents::install(&mut vm, self.heap, deadline);
        }
        let outcome = self.judge(&mut vm, path, &source, &front, mode);
        if has_agents {
            crate::agents::finish();
        }
        match outcome {
            Err(Miss::Wrong(_)) if Instant::now() >= deadline => Err(Miss::OutOfTime),
            outcome => outcome,
        }
    }

    fn judge(
        &mut self,
        vm: &mut Vm,
        path: &Path,
        source: &str,
        front: &Front,
        mode: Mode,
    ) -> Result<(), Miss> {
        let waits = front.has("async");
        if !front.has("raw") {
            self.harness(vm, front, waits)?;
        }

        let name = path.to_string_lossy();
        let first = match mode {
            Mode::Module => vm.eval_module(source, &name),
            Mode::Strict => vm.eval_script(&format!("\"use strict\";\n{source}"), &name),
            Mode::Sloppy | Mode::Raw => vm.eval_script(source, &name),
        };
        let thrown = match first {
            Err(throw) => Some(throw.into()),
            Ok(value) if waits || mode == Mode::Module => {
                // Nothing else holds a finished module's promise, and running
                // the jobs may collect garbage.
                let value = vm.root(value);
                if let Err(throw) = crate::run::drain(vm) {
                    return Err(Miss::Wrong(stopped(vm, &throw)));
                }
                if mode == Mode::Module {
                    match vm.promise_state(value) {
                        PromiseState::Rejected(reason) => Some(Thrown::Rejection(reason)),
                        PromiseState::Fulfilled(_) => None,
                        // An asynchronous test speaks through its output, and
                        // may be written to report before its module settles.
                        PromiseState::Pending if waits => None,
                        PromiseState::Pending => {
                            return Err(Miss::Wrong("the module never finished".into()))
                        }
                    }
                } else {
                    None
                }
            }
            Ok(_) => None,
        };

        if let Some(expected) = &front.negative {
            return expect(vm, expected, thrown);
        }
        if let Some(thrown) = thrown {
            let message = thrown.describe(vm);
            return Err(Miss::Wrong(message));
        }
        if waits {
            return finished(&vm.take_output());
        }
        Ok(())
    }

    fn harness(&mut self, vm: &mut Vm, front: &Front, waits: bool) -> Result<(), Miss> {
        let always = ["assert.js", "sta.js"].into_iter();
        let done = waits.then_some("doneprintHandle.js");
        let included = front.includes.iter().map(String::as_str);
        for name in always.chain(done).chain(included) {
            if !self.files.contains_key(name) {
                let text = std::fs::read_to_string(self.harness.join(name))
                    .map_err(|error| Miss::Wrong(format!("harness {name}: {error}")))?;
                self.files.insert(name.to_owned(), text);
            }
            if let Err(throw) = vm.eval_script(&self.files[name], name) {
                let value = throw.value();
                let message = vm.describe(value);
                return Err(Miss::Wrong(format!("harness {name}: {message}")));
            }
        }
        Ok(())
    }
}

/// A module's error can arrive either way, and both mean the same thing.
enum Thrown {
    Throw(Throw),
    Rejection(Value),
}

impl From<Throw> for Thrown {
    fn from(throw: Throw) -> Self {
        Thrown::Throw(throw)
    }
}

impl Thrown {
    fn describe(self, vm: &mut Vm) -> String {
        match self {
            Thrown::Throw(throw) if throw.is_stopped() => stopped(vm, &throw),
            Thrown::Throw(throw) => {
                let value = throw.value();
                vm.describe(value)
            }
            Thrown::Rejection(value) => vm.describe(value),
        }
    }
}

fn stopped(vm: &mut Vm, throw: &Throw) -> String {
    let value = throw.value();
    format!("stopped by a limit: {}", vm.describe(value))
}

fn expect(vm: &mut Vm, expected: &Negative, thrown: Option<Thrown>) -> Result<(), Miss> {
    let Negative { phase, name } = expected;
    let Some(thrown) = thrown else {
        return Err(Miss::Wrong(format!("expected {name} at {phase}, got none")));
    };
    let got = match &thrown {
        Thrown::Throw(throw) if throw.is_stopped() => String::new(),
        Thrown::Throw(throw) => vm.error_name(throw),
        // Only a throw can be asked for its name, so a rejection is told by
        // how it describes itself, which begins with the name.
        Thrown::Rejection(value) => {
            let text = vm.describe(*value);
            text.split(':').next().unwrap_or_default().to_owned()
        }
    };
    if got == *name {
        return Ok(());
    }
    let message = thrown.describe(vm);
    Err(Miss::Wrong(format!(
        "expected {name} at {phase}, got {message}"
    )))
}

/// Reads an asynchronous test's own verdict from what it printed.
fn finished(output: &[String]) -> Result<(), Miss> {
    let verdict = output
        .iter()
        .find_map(|line| line.trim().strip_prefix("Test262:"));
    match verdict {
        Some("AsyncTestComplete") => Ok(()),
        Some(other) => Err(Miss::Wrong(
            other
                .strip_prefix("AsyncTestFailure:")
                .unwrap_or(other)
                .to_owned(),
        )),
        None => Err(Miss::Wrong("the test never called $DONE".into())),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_asynchronous_test_that_says_nothing_has_failed() {
        assert!(finished(&[]).is_err());
        assert!(finished(&["Test262:AsyncTestFailure:TypeError: x".into()]).is_err());
        assert!(finished(&["hello".into(), "Test262:AsyncTestComplete".into()]).is_ok());
    }

    #[test]
    fn a_message_fits_on_one_line() {
        assert_eq!(one_line("a\nb\tc\n"), "a b c");
        assert_eq!(one_line(&"x".repeat(900)).len(), 300);
    }
}
