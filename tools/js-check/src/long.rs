//! Rounds that are long enough to show what grows with each of them.

use crate::Options;
use kobo_js::{Limits, Vm};
use std::process::ExitCode;

const SCRIPT: &str = include_str!("../../../crates/kobo-js/src/long.js");

pub fn main(rest: &[String]) -> Result<ExitCode, String> {
    let (mut times, mut stack) = (100_000, 8192);
    let mut options = Options::new(rest);
    while let Some(option) = options.next() {
        match option {
            "--times" => times = options.number(option)?,
            "--stack-kib" => stack = options.number(option)?,
            other => return Err(format!("long does not know {other}")),
        }
    }
    let run = move || {
        let mut vm = Vm::new(Limits {
            heap: 2 << 30,
            ..Limits::default()
        });
        let script = format!("var N = {times};{SCRIPT}");
        let last = "(unfinished() ? [...failed, 'some never ended'] : failed).join('\\n')";
        for (name, text) in [("long", &*script), ("last", last)] {
            let out = vm.eval_script(text, name).and_then(|v| {
                vm.run_jobs()?;
                Ok(vm.describe(v))
            });
            match out {
                Ok(said) if name == "last" => return said,
                Ok(_) => {}
                Err(e) => return vm.describe(e.value()),
            }
        }
        String::new()
    };
    let thread = std::thread::Builder::new().stack_size(stack << 10);
    let thread = thread.spawn(run).map_err(|e| e.to_string())?;
    let said = thread.join().map_err(|_| "it did not end")?;
    println!("{said}");
    Ok(ExitCode::from(u8::from(!said.is_empty())))
}
