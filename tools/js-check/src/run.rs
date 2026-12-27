//! Runs a script from the command line.

use crate::{modules, paths, Options};
use kobo_js::{Limits, PromiseState, Throw, Vm};
use std::path::Path;
use std::process::ExitCode;
use std::time::{Duration, Instant};

pub fn main(arguments: &[String]) -> Result<ExitCode, String> {
    let mut options = Options::new(arguments);
    let mut files = Vec::new();
    let (mut module, mut time, mut result, mut agents) = (false, false, false, false);
    let mut heap = 2048;
    let mut limit = None;
    while let Some(option) = options.next() {
        match option {
            "--module" => module = true,
            "--agents" => agents = true,
            "--time" => time = true,
            "--result" => result = true,
            "--heap-mib" => heap = options.number(option)?,
            "--time-limit" => limit = Some(options.number(option)?),
            other if other.starts_with("--") => return Err(format!("unknown option {other}")),
            file => files.push(file),
        }
    }
    if files.is_empty() {
        return Err("name a file to run".into());
    }

    let started = Instant::now();
    let mut vm = Vm::new(Limits {
        heap: heap.saturating_mul(1024 * 1024),
        deadline: limit.map(|seconds| started + Duration::from_secs(seconds as u64)),
    });
    // What a page may have besides.
    vm.beside_limit = 60 << 20;
    vm.install_test_host();
    modules::install(&mut vm);
    if agents {
        let end = started + Duration::from_secs(limit.unwrap_or(3600) as u64);
        crate::agents::install(&mut vm, 512 << 20, end);
    }
    if time {
        eprintln!("start: {:.3} ms", milliseconds(started));
    }

    let here = std::env::current_dir().map_err(|error| error.to_string())?;
    let mut last = None;
    for file in files {
        let bytes = std::fs::read(file).map_err(|error| format!("{file}: {error}"))?;
        let source = String::from_utf8_lossy(&bytes);
        let path = paths::tidy(&here.join(Path::new(file)));
        let name = path.to_string_lossy();

        let started = Instant::now();
        let outcome = if module {
            vm.eval_module(&source, &name)
        } else {
            vm.eval_script(&source, &name)
        }
        .map(|value| vm.root(value))
        .and_then(|value| drain(&mut vm).map(|()| value));
        let took = milliseconds(started);

        // What the script printed comes first even when it then failed, since
        // it is usually how the failure is found.
        for line in vm.take_output() {
            println!("{line}");
        }
        let failure = match outcome {
            Err(throw) if throw.is_stopped() => Some("stopped by the time or heap limit".into()),
            Err(throw) => Some(shown(&mut vm, throw.value())),
            Ok(value) => {
                last = Some(value);
                if module {
                    match vm.promise_state(value) {
                        PromiseState::Fulfilled(_) => None,
                        PromiseState::Rejected(reason) => Some(shown(&mut vm, reason)),
                        PromiseState::Pending => Some("the module never finished".into()),
                    }
                } else {
                    None
                }
            }
        };
        if time {
            eprintln!("{file}: {took:.3} ms, heap {} KiB", vm.heap_bytes() / 1024);
        }
        if let Some(message) = failure {
            eprintln!("{file}: {message}");
            return Ok(ExitCode::FAILURE);
        }
    }
    if let (true, Some(value)) = (result, last) {
        println!("{}", vm.describe(value));
    }
    Ok(ExitCode::SUCCESS)
}

fn milliseconds(since: Instant) -> f64 {
    since.elapsed().as_secs_f64() * 1000.0
}

/// Runs what the script left to be done, waiting for `Atomics.waitAsync` where
/// it gave a time or another agent can wake it. The engine never sleeps by
/// itself: that is the host's part.
pub fn drain(vm: &mut Vm) -> Result<(), Throw> {
    let started = Instant::now();
    loop {
        vm.run_jobs()?;
        let next = vm.expire_waits();
        vm.run_jobs()?;
        match next {
            Some(wait) if started.elapsed() < Duration::from_secs(10) => {
                let wait = wait.min(Duration::from_millis(100));
                match crate::agents::others_live() {
                    true => vm.take_turns(Some(Instant::now() + wait))?,
                    false => std::thread::sleep(wait),
                }
            }
            _ if vm.has_waits() && crate::agents::others_live() => {
                vm.take_turns(Some(Instant::now() + Duration::from_millis(1)))?;
                if vm.is_over_time() {
                    return Ok(());
                }
            }
            _ => return Ok(()),
        }
    }
}

/// An error with the place it came from.
fn shown(vm: &mut Vm, error: kobo_js::Value) -> String {
    let text = vm.describe(error);
    match vm.place_of(error) {
        Some(p) => format!("{text} ({}:{}:{})", p.name, p.line, p.column),
        None => text,
    }
}
