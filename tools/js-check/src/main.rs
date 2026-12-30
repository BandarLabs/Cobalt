//! Checks the engine from the outside: against the language's own test suite,
//! and against the clock.
//!
//! It is a separate program, and a separate workspace, because it has to
//! survive what it is testing. A bug in an engine can end the process, eat the
//! stack or never return, and a test runner linked into the same process would
//! go down with it and report nothing.

mod agents;
mod bench;
mod conformance;
mod front;
mod fuzz;
mod long;
mod modules;
mod paths;
mod report;
mod run;
mod skips;
mod steps;
mod worker;

use std::process::ExitCode;

const USAGE: &str = "\
js-check conformance [--filter TEXT]... [--jobs N] [--list-failures FILE] [--expected FILE]
                     [--suite DIR] [--time-limit SECONDS] [--heap-mib N] [--with-feature NAME]...
    Runs the language's test suite and prints what passed, by folder and by feature.
    Exits with 1 only when --expected is given and something not listed there failed.

js-check run FILE.js... [--module] [--time] [--result] [--heap-mib N] [--time-limit SECONDS]
             [--agents]
    Runs scripts, in order, in one realm. --result prints the last one's value.
    --agents lets them start others by $262.agent.

js-check bench [--suites DIR] [--engines DIR] [--only ENGINE]... [--filter TEXT]...
               [--runs N] [--time-limit SECONDS] [--save FILE] [--against FILE]...
               [--by clock|processor|cycles|instructions] [--reference ENGINE]
    Runs the standard benchmark suites in this engine and in every shell found
    in the engines folder, and prints one table for each suite. Results saved
    earlier and named by --against are used instead of running an engine again.
    On a busy machine read the cycles, not the clock.

js-check fuzz [--seed N] [--seconds N] [--jobs 1|2] [--kind change|write|call|read|nest|fill]...
              [--save DIR] [--suite DIR] [--heap-mib N] [--print] [FILE.js...]
    Tries the engine with made up programs and keeps the smallest form of each
    that takes the process down, or runs over its time or its heap. With files
    it tries just these. --print shows the program of a seed instead. --suite is
    a checkout of the language's tests to change, in place of what is kept here. The best
    build for it is the checked one.

js-check long [--times N] [--stack-kib N]
    Goes round a hundred thousand times in everything that calls back, and
    exits with 1 when something comes out other than from a plain loop. The
    build to try is the release one, whose steps jump to one another.

js-check steps PROGRAM...
    Reads the machine code of programs with the engine in them, and exits with 1
    when one of its quick steps calls the next one instead of jumping to it.
";

fn main() -> ExitCode {
    let arguments: Vec<String> = std::env::args().skip(1).collect();
    let Some((command, rest)) = arguments.split_first() else {
        eprint!("{USAGE}");
        return ExitCode::from(2);
    };
    let outcome = match command.as_str() {
        "conformance" => conformance::main(rest),
        "run" => run::main(rest),
        "bench" => bench::main(rest),
        "fuzz" => fuzz::main(rest),
        fuzz::COMMAND => fuzz::work(rest),
        worker::COMMAND => worker::main(rest),
        "long" => long::main(rest),
        "steps" => steps::main(rest),
        "help" | "--help" | "-h" => {
            print!("{USAGE}");
            return ExitCode::SUCCESS;
        }
        other => Err(format!("there is no command called {other}\n\n{USAGE}")),
    };
    match outcome {
        Ok(code) => code,
        Err(message) => {
            eprintln!("js-check: {message}");
            ExitCode::from(2)
        }
    }
}

/// Reads options of the form `--name value`, which is all any command needs.
pub struct Options<'a> {
    rest: std::slice::Iter<'a, String>,
}

impl<'a> Iterator for Options<'a> {
    type Item = &'a str;

    fn next(&mut self) -> Option<&'a str> {
        self.rest.next().map(String::as_str)
    }
}

impl<'a> Options<'a> {
    pub fn new(arguments: &'a [String]) -> Self {
        Options {
            rest: arguments.iter(),
        }
    }

    pub fn value(&mut self, option: &str) -> Result<&'a str, String> {
        self.next().ok_or(format!("{option} needs a value"))
    }

    pub fn number(&mut self, option: &str) -> Result<usize, String> {
        let text = self.value(option)?;
        match text.parse() {
            Ok(number) if number > 0 => Ok(number),
            _ => Err(format!("{option} needs a whole number, not {text}")),
        }
    }
}
