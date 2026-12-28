//! Whether the engine's quick steps jump to one another.
//!
//! Each of them ends with a call of the next one, which the compiler turns
//! into a jump as long as nothing of the step is left on the machine stack.
//! Nothing in the language says that it has to. Where it does not, every such
//! step makes the stack higher until the engine looks at the clock, and that
//! ends a program with a small stack. No result is wrong and hardly anything
//! is slower, so it is only seen in the machine code, which this reads.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode};

const SOURCE: &str = include_str!("../../../crates/kobo-js/src/fast.rs");
const PLACE: &str = "kobo_js::fast::";
/// Steps that are not written with the macro.
const OTHERS: [&str; 3] = ["thorough", "land", "bail"];

pub fn main(rest: &[String]) -> Result<ExitCode, String> {
    if rest.is_empty() {
        return Err("steps needs programs that were built with strip = \"none\"".into());
    }
    let mut good = true;
    for program in rest {
        let wrong = look(Path::new(program))?;
        for w in &wrong {
            println!("{program}: {w}");
        }
        good &= wrong.is_empty();
    }
    Ok(ExitCode::from(u8::from(!good)))
}

fn look(program: &Path) -> Result<Vec<String>, String> {
    let out = Command::new(disassembler()?)
        .args(["-d", "--no-show-raw-insn", "--demangle"])
        .arg(program)
        .output()
        .map_err(|e| e.to_string())?;
    if !out.status.success() {
        return Err(String::from_utf8_lossy(&out.stderr).into_owned());
    }
    let (wrong, seen) = calls(&String::from_utf8_lossy(&out.stdout), &names(SOURCE));
    if seen < 100 {
        return Err(format!("only {seen} steps were found, is it stripped?"));
    }
    Ok(wrong)
}
fn disassembler() -> Result<PathBuf, String> {
    let runs = |p: &Path| Command::new(p).arg("--version").output().is_ok();
    let from_system = || {
        let out = Command::new("xcrun").args(["-f", "llvm-objdump"]).output();
        let path = String::from_utf8(out.ok()?.stdout).ok()?;
        Some(PathBuf::from(path.trim()))
    };
    let named = std::env::var_os("OBJDUMP").map(PathBuf::from);
    named
        .or_else(|| Some(PathBuf::from("llvm-objdump")).filter(|p| runs(p)))
        .or_else(|| from_system().filter(|p| runs(p)))
        .ok_or_else(|| "llvm-objdump is not there; OBJDUMP can name one".into())
}

/// The names of all steps.
fn names(source: &str) -> BTreeSet<String> {
    let of_macro = source.split("\nstep! {").skip(1).filter_map(|part| {
        let name = part.split_once("fn ")?.1;
        Some(name.split(['(', '<']).next()?.to_string())
    });
    of_macro.chain(OTHERS.map(String::from)).collect()
}

/// The steps that call where they should jump, and how many steps there are.
fn calls(code: &str, steps: &BTreeSet<String>) -> (Vec<String>, usize) {
    let mut seen = BTreeSet::new();
    let mut here = None;
    let mut unknown: BTreeMap<&str, usize> = BTreeMap::new();
    let mut wrong = BTreeSet::new();
    for line in code.lines() {
        if let Some(name) = line.strip_suffix(">:") {
            here = name.split_once('<').and_then(|n| step(n.1, steps));
            seen.extend(here);
            continue;
        }
        let Some(from) = here else { continue };
        let mut words = line.split_whitespace().skip(1);
        let (what, rest) = (words.next().unwrap_or(""), line);
        // `blx` with a place and not a register changes the kind of code.
        let to = rest.split_once('<').and_then(|n| step(n.1, steps));
        match what {
            "blr" | "blx" if !rest.contains('<') => *unknown.entry(from).or_default() += 1,
            "bl" | "blx" => {
                if let Some(to) = to {
                    wrong.insert(format!("{from} calls {to}"));
                }
            }
            _ => {}
        }
    }
    for (from, n) in unknown {
        wrong.insert(format!("{from} calls the next step in {n} places"));
    }
    (wrong.into_iter().collect(), seen.len())
}
/// Which step a place in the code belongs to.
fn step<'a>(name: &'a str, steps: &BTreeSet<String>) -> Option<&'a str> {
    let name = name.strip_prefix(PLACE)?;
    let name = name.split("::").next()?.split(['+', '>']).next()?;
    steps.contains(name).then_some(name)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_step_that_calls_the_next_one_is_found() {
        let steps = names("\nstep! {\n    #[inline(never)]\n    fn one(m) {}\n}\nstep! {\n    fn two<const W: bool>(m) {}\n}");
        assert!(steps.contains("one") && steps.contains("two") && steps.contains("land"));
        let code = "
0010 <kobo_js::fast::one::h1>:
    10:\tldr\tx1, [x0]
    14:\tbr\tx1
0020 <kobo_js::fast::two::h2>:
    20:\tbl\t0x90 <kobo_js::heap::Heap::note::h3>
    24:\tblr\tx1
    28:\tret
0030 <kobo_js::fast::thorough::h4>:
    30:\tbl\t0x10 <kobo_js::fast::one::h1>
    34:\tb\t0x20 <kobo_js::fast::two::h2>
0040 <kobo_js::fast::land::h5>:
    40:\tblx\tr3
0050 <kobo_js::fast::other::h6>:
    50:\tblx\tr3
";
        let (wrong, seen) = calls(code, &steps);
        assert_eq!(seen, 4);
        assert_eq!(
            wrong,
            [
                "land calls the next step in 1 places",
                "thorough calls one",
                "two calls the next step in 1 places",
            ]
        );
    }

    /// Builds this program as it is made for use, for this machine and for
    /// the reader, and looks at both.
    #[test]
    fn every_quick_step_jumps_to_the_next_one_and_long_rounds_come_out_right() {
        const READER: &str = "armv7-unknown-linux-musleabihf";
        let target = std::env::var_os("CARGO_TARGET_DIR").map_or_else(
            || Path::new(env!("CARGO_MANIFEST_DIR")).join("target"),
            PathBuf::from,
        );
        for machine in [None, Some(READER)] {
            let mut build = Command::new(env!("CARGO"));
            build
                .current_dir(env!("CARGO_MANIFEST_DIR"))
                .args(["build", "--release", "--offline"])
                .env("CARGO_TARGET_DIR", &target)
                .env("CARGO_PROFILE_RELEASE_STRIP", "none")
                .env(
                    "CARGO_TARGET_ARMV7_UNKNOWN_LINUX_MUSLEABIHF_LINKER",
                    "rust-lld",
                );
            build.args(machine.iter().flat_map(|m| ["--target", m]));
            assert!(build.status().expect("cargo is there").success());
            let program = target.join(machine.unwrap_or("")).join("release/js-check");
            let wrong = look(&program).expect("it can be read");
            assert!(wrong.is_empty(), "{machine:?}: {wrong:#?}");
            if machine.is_some() {
                continue;
            }
            for (times, stack) in [("100000", "512"), ("1000000", "512"), ("1000000", "8192")] {
                let long = ["long", "--times", times, "--stack-kib", stack];
                let out = Command::new(&program).args(long).output().expect("it runs");
                let said = String::from_utf8_lossy(&out.stdout);
                assert!(out.status.success(), "{long:?}: {}, {said}", out.status);
            }
        }
    }
}
