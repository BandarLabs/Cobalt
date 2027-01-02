//! Tries the engine with programs nobody would write, to find what takes the
//! process down: panics, stacks that run out, and work that notices neither
//! its time limit nor its heap limit.
//!
//! Programs are made here and run in another process, which may die. What is
//! found is made as small as possible, and only that is kept.

mod make;

use crate::front::Front;
use crate::worker::{MARK, PANICKED};
use crate::Options;
use kobo_js::{Limits, Vm};
use make::Dice;
use std::collections::HashMap;
use std::io::{BufRead, BufReader, Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, Command, ExitCode, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{channel, Receiver, RecvTimeoutError};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

pub const COMMAND: &str = "fuzz-worker";

/// How long after its limit a program may still run, and how long until it is
/// taken for one that never ends.
const LATE: Duration = Duration::from_millis(1000);
const NEVER: Duration = Duration::from_secs(8);
/// What a process may take beside the heap of a script. Half of it is for the
/// bytes of buffers.
const BESIDE: usize = 60 << 20;
/// A process that takes more is ended at once.
const MOST: usize = 400 << 20;
/// Said of what did not happen again when it was tried in a process of its own.
const ONCE: &str = " once, fine alone";

// ---- The process that runs programs ----

/// Reads a kind and a length on a line and then the program, and answers with
/// a line once all of it is over, freeing the engine included.
pub fn work(arguments: &[String]) -> Result<ExitCode, String> {
    let mut options = Options::new(arguments);
    let heap = options.number("the heap limit")? << 20;
    let limit = Duration::from_millis(options.number("the time limit")? as u64);
    std::panic::set_hook(Box::new(|panic| {
        eprintln!("{}", crate::worker::panicked(panic));
        std::process::exit(PANICKED);
    }));
    let mut input = std::io::stdin().lock();
    loop {
        let mut line = String::new();
        if input.read_line(&mut line).map_err(|e| e.to_string())? == 0 {
            return Ok(ExitCode::SUCCESS);
        }
        let (kind, size) = line.trim().split_once(' ').ok_or("no length")?;
        let mut text = vec![0; size.parse().map_err(|_| "no length")?];
        input.read_exact(&mut text).map_err(|e| e.to_string())?;
        let text = String::from_utf8_lossy(&text);
        let ending = run(&text, kind == "module", heap, limit);
        println!("{MARK}{ending}");
    }
}
const COLLECTS: &str = "/*collect*/";
fn run(text: &str, module: bool, heap: usize, limit: Duration) -> &'static str {
    let mut vm = Vm::new(Limits {
        heap,
        deadline: Some(Instant::now() + limit),
    });
    vm.beside_limit = BESIDE / 2;
    vm.install_test_host();
    crate::modules::install(&mut vm);
    // Some say themselves that garbage is to be collected at random moments.
    if let Some(t) = text.strip_prefix(COLLECTS) {
        let seed = t.bytes().take(12).fold(1, |n, b| n << 8 | u64::from(b));
        vm.collect_at_random = Some((seed, 300));
        vm.heap.poll = 0;
    }
    let done = if module {
        vm.eval_module(text, "fuzz")
    } else {
        vm.eval_script(text, "fuzz")
    };
    let ending = match done {
        Ok(_) => "fine",
        Err(t) if t.is_stopped() => return "stopped",
        Err(t) => {
            // Showing an error runs code of its own.
            let _ = vm.describe(t.value());
            "threw"
        }
    };
    let jobs = vm.run_jobs();
    vm.collect_garbage();
    if jobs.is_err() {
        "stopped"
    } else {
        ending
    }
}

// ---- The one that makes them ----

#[derive(Clone)]
struct Program {
    module: bool,
    text: String,
}
struct Settings {
    heap: usize,
    limit: usize,
    save: PathBuf,
}

struct Runner {
    child: Child,
    input: ChildStdin,
    answers: Receiver<String>,
    complaints: Arc<Mutex<Vec<String>>>,
    runs: usize,
    tried: u64,
}
/// What went wrong. The first part tells one finding from another.
type Bad = (String, String);

impl Runner {
    fn new(settings: &Settings) -> Result<Runner, String> {
        let me = std::env::current_exe().map_err(|e| e.to_string())?;
        let mut child = Command::new(me)
            .arg(COMMAND)
            .arg(settings.heap.to_string())
            .arg(settings.limit.to_string())
            // The system here keeps large blocks that were given back, which
            // would look as if the engine still had them. So does that of the
            // machines that run this at night, which is told by other names.
            .env("MallocLargeCache", "0")
            .env("MALLOC_MMAP_THRESHOLD_", "65536")
            .env("MALLOC_TRIM_THRESHOLD_", "65536")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .map_err(|e| e.to_string())?;
        let input = child.stdin.take().ok_or("no input")?;
        let (send, answers) = channel();
        let output = child.stdout.take().ok_or("no output")?;
        std::thread::spawn(move || {
            for line in BufReader::new(output).split(b'\n').map_while(Result::ok) {
                let line = String::from_utf8_lossy(&line).into_owned();
                if let Some((_, answer)) = line.split_once(MARK) {
                    if send.send(answer.to_owned()).is_err() {
                        break;
                    }
                }
            }
        });
        let complaints = Arc::new(Mutex::new(Vec::new()));
        let (said, errors) = (complaints.clone(), child.stderr.take().ok_or("no errors")?);
        std::thread::spawn(move || {
            for line in BufReader::new(errors).split(b'\n').map_while(Result::ok) {
                let line = String::from_utf8_lossy(&line).into_owned();
                let mut said = said.lock().unwrap();
                if said.len() < 20 && !line.trim().is_empty() {
                    said.push(line);
                }
            }
        });
        Ok(Runner {
            child,
            input,
            answers,
            complaints,
            runs: 0,
            tried: 0,
        })
    }

    /// Runs a program and tells what was wrong, if anything was.
    fn attempt(&mut self, settings: &Settings, program: &Program) -> Result<Option<Bad>, String> {
        self.runs += 1;
        self.tried += 1;
        if self.runs > 400 {
            let tried = self.tried;
            *self = Runner::new(settings)?;
            self.tried = tried;
        }
        let kind = if program.module { "module" } else { "script" };
        let started = Instant::now();
        let head = format!("{kind} {}\n", program.text.len());
        let sent = self
            .input
            .write_all(head.as_bytes())
            .and_then(|()| self.input.write_all(program.text.as_bytes()))
            .and_then(|()| self.input.flush());
        let limit = Duration::from_millis(settings.limit as u64);
        let mut most = 0;
        // Peaks are short, and most programs are over before the first look.
        let mut waits = [8, 8, 16, 16, 32].into_iter();
        let bad = loop {
            let wait = Duration::from_millis(waits.next().unwrap_or(50));
            match self.answers.recv_timeout(wait) {
                Ok(_) => break None,
                Err(RecvTimeoutError::Disconnected) => break Some(self.last_words()),
                Err(RecvTimeoutError::Timeout) => {
                    most = most.max(self.memory());
                    if most > MOST {
                        // Other work is going on beside this.
                        break Some(("memory".into(), format!("{} MB", most >> 20)));
                    }
                    if started.elapsed() > limit + LATE + NEVER {
                        let place = self.place();
                        break Some((format!("never ends in {place}"), String::new()));
                    }
                }
            }
            if sent.is_err() && started.elapsed() > NEVER {
                break Some(self.last_words());
            }
        };
        if bad.is_some() {
            let tried = self.tried;
            *self = Runner::new(settings)?;
            self.tried = tried;
            return Ok(bad);
        }
        let took = started.elapsed();
        if self.runs % 16 == 0 {
            most = most.max(self.memory());
        }
        if most > (settings.heap << 20) + BESIDE {
            let tried = self.tried;
            *self = Runner::new(settings)?;
            self.tried = tried;
            return Ok(Some(("memory".into(), format!("{} MB", most >> 20))));
        }
        if took > limit + LATE {
            return Ok(Some(("late".into(), format!("{} ms", took.as_millis()))));
        }
        Ok(None)
    }

    fn last_words(&mut self) -> Bad {
        let status = self.child.wait().map_err(|e| e.to_string());
        std::thread::sleep(Duration::from_millis(20));
        let words = self.complaints.lock().unwrap().join(" ");
        match status {
            Ok(status) if status.code() == Some(PANICKED) => {
                // The place comes first, up to the second colon.
                let place: Vec<&str> = words.splitn(3, ':').take(2).collect();
                (format!("panic {}", place.join(":")), words)
            }
            Ok(status) if words.contains("overflowed its stack") => {
                ("stack".into(), status.to_string())
            }
            Ok(status) => (status.to_string(), words),
            Err(e) => (e, words),
        }
    }
    fn memory(&self) -> usize {
        let out = Command::new("ps")
            .args(["-o", "rss=", "-p", &self.child.id().to_string()])
            .output();
        let text = out.map(|o| String::from_utf8_lossy(&o.stdout).trim().to_owned());
        text.ok().and_then(|t| t.parse().ok()).unwrap_or(0) * 1024
    }
    /// The function of the engine a process is in, as the system's profiler
    /// sees it.
    fn place(&self) -> String {
        let out = Command::new("sample")
            .args([&self.child.id().to_string(), "1", "-mayDie"])
            .output();
        let Ok(out) = out else {
            return "?".into();
        };
        let text = String::from_utf8_lossy(&out.stdout).into_owned();
        let mut place = "?";
        let mut depth = 0;
        for line in text
            .lines()
            .skip_while(|l| !l.starts_with("Call graph"))
            .skip(1)
        {
            let here = line.len() - line.trim_start_matches([' ', '+', '!', ':', '|']).len();
            if here <= depth {
                break;
            }
            depth = here;
            if let Some(at) = line.find("kobo_js") {
                place = line[at..].split("  (in").next().unwrap_or("?");
            }
        }
        place.to_owned()
    }
}
impl Drop for Runner {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

/// Whether two endings come from the same mistake, as far as can be told.
fn same(a: &str, b: &str) -> bool {
    let late = |s: &str| s == "late" || s.starts_with("never");
    a == b || late(a) && late(b)
}

/// Takes away all that the ending does not need: lines first, then words.
fn shrink(
    runner: &mut Runner,
    settings: &Settings,
    program: &Program,
    bad: &Bad,
) -> Result<Program, String> {
    let started = Instant::now();
    let mut best = program.clone();
    // What is slow to show is slow to shrink.
    let patience = Duration::from_secs(if same(&bad.0, "late") { 90 } else { 40 });
    for by_line in [true, false, true] {
        let mut parts: Vec<String> = if by_line {
            best.text.split_inclusive('\n').map(str::to_owned).collect()
        } else {
            make::words(&best.text)
        };
        let mut size = parts.len().div_ceil(2);
        while size > 0 {
            let mut at = 0;
            let mut any = false;
            while at < parts.len() {
                if started.elapsed() > patience {
                    return Ok(best);
                }
                let mut fewer = parts.clone();
                fewer.drain(at..(at + size).min(parts.len()));
                let program = Program {
                    text: fewer.concat(),
                    ..best
                };
                let now = runner.attempt(settings, &program)?;
                if now.is_some_and(|now| same(&now.0, &bad.0)) {
                    parts = fewer;
                    best = program;
                    any = true;
                } else {
                    at += size;
                }
            }
            if !any || size > 1 {
                size /= 2;
            }
        }
    }
    Ok(best)
}

/// Everything there is to change: the tests, with what they include, and the
/// benchmarks.
struct Corpus {
    files: Vec<(PathBuf, Option<PathBuf>)>,
    included: Mutex<HashMap<PathBuf, String>>,
    functions: String,
}
impl Corpus {
    fn new(suite: Option<&Path>) -> Result<Corpus, String> {
        let mut files = Vec::new();
        if let Some(suite) = suite {
            collect(
                &suite.join("test"),
                Some(&suite.join("harness")),
                &mut files,
            );
            if files.is_empty() {
                return Err(format!("there are no tests in {}", suite.display()));
            }
            return Ok(Corpus::of(files));
        }
        let home = std::env::var("HOME").map_err(|e| e.to_string())?;
        let research = Path::new(&home).join("Downloads/cobalt-research");
        for suite in ["repo", "staging-and-harness"] {
            let root = research.join("test262").join(suite);
            collect(&root.join("test"), Some(&root.join("harness")), &mut files);
        }
        let harness = research.join("test262/repo/harness");
        collect(
            &research.join("test262/intl402"),
            Some(&harness),
            &mut files,
        );
        collect(&research.join("js-benchmarks"), None, &mut files);
        Ok(Corpus::of(files))
    }
    fn of(mut files: Vec<(PathBuf, Option<PathBuf>)>) -> Corpus {
        files.sort();
        let mut vm = Vm::new(Limits::default());
        vm.install_test_host();
        let functions = vm.eval_script(make::FUNCTIONS, "functions");
        let functions = functions.map(|v| vm.describe(v)).unwrap_or_default();
        Corpus {
            files,
            included: Mutex::default(),
            functions,
        }
    }
    fn include(&self, path: PathBuf) -> String {
        let mut included = self.included.lock().unwrap();
        let read = |path: &PathBuf| std::fs::read_to_string(path).unwrap_or_default();
        included.entry(path).or_insert_with_key(read).clone()
    }
    fn any(&self, dice: &mut Dice) -> (Program, String) {
        let (path, harness) = &self.files[dice.below(self.files.len())];
        let text = std::fs::read(path).unwrap_or_default();
        let mut text = String::from_utf8_lossy(&text).into_owned();
        let mut before = String::new();
        let mut module = false;
        match harness {
            Some(harness) => {
                let front = Front::parse(&text).unwrap_or_default();
                module = front.has("module");
                let always = ["assert.js".to_owned(), "sta.js".to_owned()];
                for name in always.iter().chain(&front.includes) {
                    before.push_str(&self.include(harness.join(name)));
                }
                if front.has("async") {
                    before.push_str(&self.include(harness.join("doneprintHandle.js")));
                }
            }
            // A part of a large file is as good and much quicker to change.
            None => {
                let from = dice.below(text.len().max(1));
                let from = text[..].floor(from);
                let from = text[from..].find('\n').map_or(0, |n| from + n + 1);
                let to = text[..].floor((from + 6000).min(text.len()));
                if text.len() > 20_000 {
                    text = text[from..to].to_owned();
                }
            }
        }
        (Program { module, text }, before)
    }
    fn program(&self, dice: &mut Dice, kind: &str) -> Program {
        let script = |text| Program {
            module: false,
            text,
        };
        match kind {
            "change" => {
                let (program, before) = self.any(dice);
                let (other, _) = self.any(dice);
                let text = make::changed(dice, &program.text, &other.text);
                Program {
                    module: program.module,
                    text: before + &text,
                }
            }
            "write" => Program {
                module: dice.below(6) == 0,
                text: make::written(dice),
            },
            "call" => {
                let functions: Vec<&str> = self.functions.lines().collect();
                script(make::calls(dice, &functions))
            }
            "read" => script(make::reading(dice)),
            "fill" => script(make::filling(dice)),
            _ => script(make::nested(dice)),
        }
    }
}
trait Floor {
    fn floor(&self, at: usize) -> usize;
}
impl Floor for str {
    fn floor(&self, mut at: usize) -> usize {
        while !self.is_char_boundary(at) {
            at -= 1;
        }
        at
    }
}
fn collect(at: &Path, harness: Option<&PathBuf>, files: &mut Vec<(PathBuf, Option<PathBuf>)>) {
    for entry in std::fs::read_dir(at).into_iter().flatten().flatten() {
        let path = entry.path();
        if path.is_dir() {
            collect(&path, harness, files);
        } else if path.extension().is_some_and(|e| e == "js") {
            files.push((path, harness.cloned()));
        }
    }
}

pub fn main(arguments: &[String]) -> Result<ExitCode, String> {
    let mut options = Options::new(arguments);
    let (mut seed, mut seconds, mut jobs) = (1, 60, 2);
    let mut kinds = Vec::new();
    let mut print = false;
    let mut files = Vec::new();
    let mut suite = None;
    let mut settings = Settings {
        heap: 64,
        limit: 1000,
        save: PathBuf::from("target/findings"),
    };
    while let Some(option) = options.next() {
        match option {
            "--seed" => seed = options.number(option)? as u64,
            "--seconds" => seconds = options.number(option)?,
            "--jobs" => jobs = options.number(option)?,
            "--kind" => kinds.push(options.value(option)?),
            "--print" => print = true,
            "--save" => settings.save = options.value(option)?.into(),
            "--suite" => suite = Some(PathBuf::from(options.value(option)?)),
            "--heap-mib" => settings.heap = options.number(option)?,
            other if other.starts_with("--") => return Err(format!("unknown option {other}")),
            file => files.push(file),
        }
    }
    if !files.is_empty() {
        return again(&settings, &files);
    }
    if kinds.is_empty() {
        kinds = vec![
            "change", "change", "write", "call", "call", "read", "nest", "fill",
        ];
    }
    let corpus = Corpus::new(suite.as_deref())?;
    let made = |seed: u64| {
        let mut dice = Dice::new(seed.wrapping_mul(0x2545_F491_4F6C_DD1D));
        let kind = dice.pick(&kinds);
        let mut program = corpus.program(&mut dice, kind);
        if seed % 3 == 0 {
            program.text = format!("{COLLECTS}/*{seed}*/{}", program.text);
        }
        (kind, program)
    };
    if print {
        println!("{}", made(seed).1.text);
        return Ok(ExitCode::SUCCESS);
    }
    std::fs::create_dir_all(&settings.save).map_err(|e| e.to_string())?;
    println!(
        "{} files and {} functions to start from",
        corpus.files.len(),
        corpus.functions.lines().count()
    );
    let until = Instant::now() + Duration::from_secs(seconds as u64);
    let next = AtomicU64::new(seed);
    let known: Mutex<HashMap<String, usize>> = Mutex::default();
    let tried = AtomicU64::new(0);
    let job = || -> Result<(), String> {
        let mut runner = Runner::new(&settings)?;
        while Instant::now() < until {
            let seed = next.fetch_add(1, Ordering::Relaxed);
            let (kind, program) = made(seed);
            tried.fetch_add(1, Ordering::Relaxed);
            let Some(bad) = runner.attempt(&settings, &program)? else {
                continue;
            };
            // A busy machine can make anything late once, and what others left
            // behind in a process may look like the memory of this one. By now
            // it is a new process.
            let vague = !bad.0.starts_with("panic");
            if vague && runner.attempt(&settings, &program)?.is_none() {
                *known
                    .lock()
                    .unwrap()
                    .entry(format!("{}{ONCE}", bad.0))
                    .or_default() += 1;
                continue;
            }
            // These have no place of their own to tell them apart by, so a
            // few of each are looked at.
            let seen = {
                let mut known = known.lock().unwrap();
                let seen = known.entry(bad.0.clone()).or_default();
                *seen += 1;
                *seen
            };
            if seen > if vague { 4 } else { 1 } {
                println!("{seed} {kind}: {} {}, one more", bad.0, bad.1);
                continue;
            }
            let small = shrink(&mut runner, &settings, &program, &bad)?;
            let file = settings.save.join(format!("{seed}.js"));
            let mut text = small.text.clone();
            if text.len() > 500_000 {
                text.truncate(text[..].floor(500_000));
            }
            let head = format!("// {kind} {}: {}\n", bad.0, bad.1.replace('\n', " "));
            std::fs::write(&file, head + &text).map_err(|e| e.to_string())?;
            println!("{seed} {kind}: {} {}", bad.0, bad.1);
        }
        Ok(())
    };
    let ends: Vec<_> = std::thread::scope(|scope| {
        let all: Vec<_> = (0..jobs.min(2)).map(|_| scope.spawn(job)).collect();
        all.into_iter().map(|t| t.join()).collect()
    });
    for end in ends {
        end.map_err(|_| "a thread of the fuzzer panicked")??;
    }
    println!("{} programs tried", tried.load(Ordering::Relaxed));
    let known = known.into_inner().map_err(|e| e.to_string())?;
    let mut known: Vec<_> = known.into_iter().collect();
    known.sort_by_key(|k| std::cmp::Reverse(k.1));
    for (bad, times) in &known {
        println!("{times:6} {bad}");
    }
    // What was fine the second time says more about the machine than about the
    // engine, and is no reason to wake anybody.
    let any = known.iter().any(|(bad, _)| !bad.ends_with(ONCE));
    Ok(ExitCode::from(u8::from(any)))
}

/// Tries findings that were kept once more.
fn again(settings: &Settings, files: &[&str]) -> Result<ExitCode, String> {
    let mut runner = Runner::new(settings)?;
    let mut any = false;
    for file in files {
        let text = std::fs::read_to_string(file).map_err(|e| format!("{file}: {e}"))?;
        for module in [false, true] {
            let program = Program {
                module,
                text: text.clone(),
            };
            let bad = runner.attempt(settings, &program)?;
            if let Some(bad) = bad {
                println!("{file}: {} {}", bad.0, bad.1);
                any = true;
                break;
            }
        }
    }
    Ok(ExitCode::from(u8::from(any)))
}
