//! Times the engine beside others on suites that were written by somebody else.
//!
//! Every benchmark runs in a process of its own, in every engine, from the same
//! files. An engine takes part by being a program in the engines folder that
//! runs the scripts it is given, in order and in one realm, and prints the last
//! one's value. That is little enough that a shell for a new engine is twenty
//! lines long, and nothing about any of them is written down here.

use crate::{paths, Options};
use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode, Stdio};
use std::time::{Duration, Instant};

const PRELUDE: &str = include_str!("../driver/prelude.js");
const BEGIN: &str = include_str!("../driver/begin.js");
const END: &str = include_str!("../driver/end.js");
const REPORT: &str = include_str!("../driver/report.js");
const OCTANE: &str = include_str!("../driver/octane.js");
const ITERATE: &str = include_str!("../driver/iterate.js");

/// The name this engine has in the tables.
const OURS: &str = "kobo-js";

/// Octane's suites and the files of each, in the order its own runner loads
/// them.
const OCTANE_SUITES: &[(&str, &[&str])] = &[
    ("richards", &["richards.js"]),
    ("deltablue", &["deltablue.js"]),
    ("crypto", &["crypto.js"]),
    ("raytrace", &["raytrace.js"]),
    ("earley-boyer", &["earley-boyer.js"]),
    ("regexp", &["regexp.js"]),
    ("splay", &["splay.js"]),
    ("navier-stokes", &["navier-stokes.js"]),
    ("pdfjs", &["pdfjs.js"]),
    ("mandreel", &["mandreel.js"]),
    ("gbemu", &["gbemu-part1.js", "gbemu-part2.js"]),
    ("code-load", &["code-load.js"]),
    ("box2d", &["box2d.js"]),
    ("zlib", &["zlib.js", "zlib-data.js"]),
    (
        "typescript",
        &[
            "typescript.js",
            "typescript-input.js",
            "typescript-compiler.js",
        ],
    ),
];

/// JetStream's plain JavaScript workloads: the folder, the files, the texts
/// handed over as strings, and how often to run each. Its own counts assume
/// compiled code, so these are cut down to about a second of interpreting.
struct Workload {
    name: &'static str,
    folder: &'static str,
    files: &'static [&'static str],
    texts: &'static [(&'static str, &'static str)],
    iterations: u32,
}

const fn workload(
    name: &'static str,
    folder: &'static str,
    files: &'static [&'static str],
    iterations: u32,
) -> Workload {
    Workload {
        name,
        folder,
        files,
        texts: &[],
        iterations,
    }
}

const JETSTREAM: &[Workload] = &[
    workload(
        "Air",
        "ARES-6/Air",
        &[
            "symbols.js",
            "tmp_base.js",
            "arg.js",
            "basic_block.js",
            "code.js",
            "frequented_block.js",
            "inst.js",
            "opcode.js",
            "reg.js",
            "stack_slot.js",
            "tmp.js",
            "util.js",
            "custom.js",
            "liveness.js",
            "insertion_set.js",
            "allocate_stack.js",
            "payload-gbemu-executeIteration.js",
            "payload-imaging-gaussian-blur-gaussianBlur.js",
            "payload-airjs-ACLj8C.js",
            "payload-typescript-scanIdentifier.js",
            "benchmark.js",
        ],
        10,
    ),
    workload(
        "Basic",
        "ARES-6/Basic",
        &[
            "ast.js",
            "basic.js",
            "caseless_map.js",
            "lexer.js",
            "number.js",
            "parser.js",
            "random.js",
            "state.js",
            "benchmark.js",
        ],
        10,
    ),
    Workload {
        name: "Babylon",
        folder: "ARES-6/Babylon",
        files: &["index.js", "benchmark.js"],
        texts: &[
            ("airBlob", "air-blob.js"),
            ("basicBlob", "basic-blob.js"),
            ("inspectorBlob", "inspector-blob.js"),
            ("babylonBlob", "babylon-blob.js"),
        ],
        iterations: 10,
    },
    workload("ML", "ARES-6/ML", &["index.js", "benchmark.js"], 2),
    workload(
        "cdjs",
        "cdjs",
        &[
            "constants.js",
            "util.js",
            "red_black_tree.js",
            "call_sign.js",
            "vector_2d.js",
            "vector_3d.js",
            "motion.js",
            "reduce_collision_set.js",
            "simulator.js",
            "collision.js",
            "collision_detector.js",
            "benchmark.js",
        ],
        1,
    ),
    workload(
        "OfflineAssembler",
        "RexBench/OfflineAssembler",
        &[
            "registers.js",
            "instructions.js",
            "ast.js",
            "parser.js",
            "file.js",
            "LowLevelInterpreter.js",
            "LowLevelInterpreter32_64.js",
            "LowLevelInterpreter64.js",
            "InitBytecodes.js",
            "expected.js",
            "benchmark.js",
        ],
        4,
    ),
    workload(
        "UniPoker",
        "RexBench/UniPoker",
        &["poker.js", "expected.js", "benchmark.js"],
        10,
    ),
    workload("hash-map", "hash-map", &["hash-map.js"], 2),
    workload("js-tokens", "js-tokens", &["js-tokens.js"], 2),
    workload(
        "lazy-collections",
        "lazy-collections",
        &["lazy-collections.js"],
        2,
    ),
    workload(
        "public-class-fields",
        "raytrace-public-class-fields",
        &["raytrace-public-class-fields.js"],
        5,
    ),
    workload(
        "private-class-fields",
        "raytrace-private-class-fields",
        &["raytrace-private-class-fields.js"],
        5,
    ),
    workload(
        "proxy-mobx",
        "proxy",
        &["common.js", "mobx-bundle.js", "mobx-benchmark.js"],
        10,
    ),
    workload(
        "proxy-vue",
        "proxy",
        &["common.js", "vue-bundle.js", "vue-benchmark.js"],
        10,
    ),
    workload(
        "bigint-ed25519",
        "bigint",
        &[
            "web-crypto-sham.js",
            "noble-ed25519-bundle.js",
            "noble-benchmark.js",
        ],
        1,
    ),
    workload(
        "bigint-bigdenary",
        "bigint",
        &["bigdenary-bundle.js", "bigdenary-benchmark.js"],
        10,
    ),
    workload(
        "doxbee-promise",
        "doxbee-promise",
        &["doxbee-promise.js"],
        5,
    ),
];

/// One script handed to an engine: a file of the suite, or text of ours.
enum Script {
    File(PathBuf),
    Text(&'static str),
    Made(String),
}

struct Benchmark {
    suite: &'static str,
    name: String,
    scripts: Vec<Script>,
}

struct Engine {
    name: String,
    program: PathBuf,
    arguments: Vec<String>,
}

/// What one benchmark cost one engine.
///
/// The benchmark's own clock runs on while other programs have the processor,
/// so it is only worth reading on a quiet machine. Processor time is better,
/// cycles are better still because they do not depend on how fast the core is
/// being driven, and instructions hardly change at all from run to run. The
/// last three cover the whole process, so the cost of starting up is taken off
/// before they are compared.
#[derive(Clone)]
struct Row {
    /// Milliseconds, or Octane's score.
    value: f64,
    /// Milliseconds of processor time.
    processor: f64,
    cycles: f64,
    instructions: f64,
    /// Bytes at the highest point.
    memory: f64,
    /// Empty when the benchmark finished with the right answer.
    failure: String,
}

type Figure = fn(&Row) -> f64;

/// What the cells of a table show, by the word given to `--by`: how to read
/// it, what to call it, and how much to divide it by to get a short number.
const FIGURES: &[(&str, Figure, &str, f64)] = &[
    ("clock", |row| row.value, "milliseconds", 1.0),
    (
        "processor",
        |row| row.processor,
        "milliseconds of processor time",
        1.0,
    ),
    ("cycles", |row| row.cycles, "millions of cycles", 1e6),
    (
        "instructions",
        |row| row.instructions,
        "millions of instructions",
        1e6,
    ),
];

/// By suite, benchmark and engine.
type Rows = BTreeMap<(String, String, String), Row>;

pub fn main(arguments: &[String]) -> Result<ExitCode, String> {
    let mut options = Options::new(arguments);
    let (mut suites, mut engines) = (None, None);
    let mut only = Vec::new();
    let mut filters = Vec::new();
    let mut runs = 1;
    let mut limit = 60;
    let mut save = None;
    let mut against = Vec::new();
    let mut by = &FIGURES[0];
    let mut reference = None;
    while let Some(option) = options.next() {
        match option {
            "--suites" => suites = Some(options.value(option)?),
            "--engines" => engines = Some(options.value(option)?),
            "--only" => only.push(options.value(option)?),
            "--filter" => filters.push(options.value(option)?),
            "--runs" => runs = options.number(option)?,
            "--time-limit" => limit = options.number(option)?,
            "--by" => {
                let name = options.value(option)?;
                by = FIGURES
                    .iter()
                    .find(|(known, ..)| *known == name)
                    .ok_or("--by takes clock, processor, cycles or instructions")?;
            }
            "--reference" => reference = Some(options.value(option)?),
            "--save" => save = Some(options.value(option)?),
            "--against" => against.push(options.value(option)?),
            other => return Err(format!("unknown option {other}")),
        }
    }
    let suites = paths::folder(suites, "JS_BENCHMARKS", "js-benchmarks")?;
    let mut rows = Rows::new();
    for path in against {
        rows.extend(read_rows(path)?);
    }
    let mut benchmarks = benchmarks(&suites)?;
    benchmarks.retain(|benchmark| {
        let name = format!("{}/{}", benchmark.suite, benchmark.name);
        filters.is_empty() || filters.iter().any(|text| name.contains(text))
    });
    if benchmarks.is_empty() {
        return Err("no benchmark matches the filter".into());
    }
    let mut engines = find_engines(engines)?;
    engines.retain(|engine| only.is_empty() || only.contains(&engine.name.as_str()));
    if engines.is_empty() {
        return Err("there is no engine with that name".into());
    }

    let scratch = Scratch::new()?;
    for (at, benchmark) in benchmarks.iter().enumerate() {
        let files = scratch.write(benchmark)?;
        // The engines take turns on one benchmark, so that a slow quarter of
        // an hour on this machine is shared between them.
        for engine in &engines {
            let key = (
                benchmark.suite.to_owned(),
                benchmark.name.clone(),
                engine.name.clone(),
            );
            // Saved results stand in for engines that have not changed. This
            // one is what is being worked on, so it always runs.
            if rows.contains_key(&key) && engine.name != OURS {
                continue;
            }
            eprintln!(
                "{} of {}: {}/{} in {}",
                at + 1,
                benchmarks.len(),
                benchmark.suite,
                benchmark.name,
                engine.name
            );
            let row = best_of(engine, benchmark, &files, runs, limit)?;
            rows.insert(key, row);
            if let Some(path) = save {
                std::fs::write(path, write_rows(&rows))
                    .map_err(|error| format!("{path}: {error}"))?;
            }
        }
    }
    let reference = match reference {
        None => &engines[0],
        Some(name) => engines
            .iter()
            .find(|engine| engine.name == name)
            .ok_or("--reference names an engine that is not in the tables")?,
    };
    print_tables(&benchmarks, &engines, reference, &rows, by);
    Ok(ExitCode::SUCCESS)
}

fn benchmarks(root: &Path) -> Result<Vec<Benchmark>, String> {
    let mut out = vec![Benchmark {
        // An empty script: what starting up costs before anything is asked.
        suite: "startup",
        name: "empty".into(),
        scripts: vec![
            Script::Text(PRELUDE),
            Script::Text(BEGIN),
            Script::Text(END),
        ],
    }];
    let libraries = root.join("libraries");
    let library = |name: &str| Script::File(libraries.join(name));
    out.push(Benchmark {
        suite: "libraries",
        name: "load".into(),
        scripts: vec![
            Script::Text(PRELUDE),
            library("prelude.js"),
            Script::Text(BEGIN),
            library("lodash.min.js"),
            library("react.min.js"),
            library("react-dom.min.js"),
            library("vue.min.js"),
            Script::Text(END),
            library("libs-tail.js"),
            Script::Text(
                "if (typeof _ !== 'function' || _.chunk([1, 2, 3, 4], 2).length !== 2 ||\n    \
                 typeof React.createElement !== 'function' || typeof ReactDOM.render !== 'function' ||\n    \
                 typeof Vue.createApp !== 'function') __failure = 'a library did not start';\n",
            ),
        ],
    });
    out.push(Benchmark {
        suite: "libraries",
        name: "cpu".into(),
        scripts: vec![
            Script::Text(PRELUDE),
            Script::Text(BEGIN),
            library("cpu.js"),
            Script::Text(END),
        ],
    });

    for (suite, folder, data) in [
        ("sunspider", "kraken/tests/sunspider-0.9.1", false),
        ("kraken", "kraken/tests/kraken-1.1", true),
    ] {
        let folder = root.join(folder);
        let list = read(&folder.join("LIST"))?;
        for name in list.lines().map(str::trim).filter(|name| !name.is_empty()) {
            let mut scripts = vec![Script::Text(PRELUDE)];
            if data {
                scripts.push(Script::File(folder.join(format!("{name}-data.js"))));
            }
            scripts.push(Script::Text(BEGIN));
            scripts.push(Script::File(folder.join(format!("{name}.js"))));
            scripts.push(Script::Text(END));
            out.push(Benchmark {
                suite,
                name: name.to_owned(),
                scripts,
            });
        }
    }

    for workload in JETSTREAM {
        let folder = root.join("jetstream/workloads").join(workload.folder);
        let mut texts =
            String::from("var self = globalThis;\nvar JetStream = { preload: {}, getString: function (text) { return text; } };\n");
        for (name, file) in workload.texts {
            let text = read(&folder.join(file))?;
            let _ = writeln!(texts, "JetStream.preload.{name} = {};", literal(&text));
        }
        let mut scripts = vec![Script::Text(PRELUDE), Script::Made(texts)];
        scripts.extend(
            workload
                .files
                .iter()
                .map(|file| Script::File(folder.join(file))),
        );
        scripts.push(Script::Made(format!(
            "var __iterations = {};\n",
            workload.iterations
        )));
        scripts.push(Script::Text(ITERATE));
        out.push(Benchmark {
            suite: "jetstream",
            name: workload.name.to_owned(),
            scripts,
        });
    }

    for (name, files) in OCTANE_SUITES {
        let folder = root.join("octane");
        let mut scripts = vec![Script::Text(PRELUDE), Script::File(folder.join("base.js"))];
        scripts.extend(files.iter().map(|file| Script::File(folder.join(file))));
        scripts.push(Script::Text(OCTANE));
        out.push(Benchmark {
            suite: "octane",
            name: (*name).to_owned(),
            scripts,
        });
    }
    Ok(out)
}

fn read(path: &Path) -> Result<String, String> {
    std::fs::read_to_string(path).map_err(|error| format!("{}: {error}", path.display()))
}

/// Writes text as a string literal that any version of the language accepts.
fn literal(text: &str) -> String {
    let mut out = String::with_capacity(text.len() + 2);
    out.push('"');
    for c in text.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            c if c < ' ' || c == '\u{2028}' || c == '\u{2029}' => {
                let _ = write!(out, "\\u{:04x}", u32::from(c));
            }
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

/// A folder for the scripts written here, removed at the end.
struct Scratch(PathBuf);

impl Scratch {
    fn new() -> Result<Scratch, String> {
        let path = std::env::temp_dir().join(format!("js-check-{}", std::process::id()));
        std::fs::create_dir_all(&path).map_err(|error| format!("{}: {error}", path.display()))?;
        Ok(Scratch(path))
    }

    fn write(&self, benchmark: &Benchmark) -> Result<Vec<PathBuf>, String> {
        let report = Script::Text(REPORT);
        let mut files = Vec::new();
        for (at, script) in benchmark.scripts.iter().chain([&report]).enumerate() {
            let text = match script {
                Script::File(path) if path.is_file() => {
                    files.push(path.clone());
                    continue;
                }
                Script::File(path) => return Err(format!("{} is missing", path.display())),
                Script::Text(text) => text,
                Script::Made(text) => text.as_str(),
            };
            let path = self.0.join(format!("{at}.js"));
            std::fs::write(&path, text).map_err(|error| format!("{}: {error}", path.display()))?;
            files.push(path);
        }
        Ok(files)
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// This engine, then every program in the engines folder.
fn find_engines(option: Option<&str>) -> Result<Vec<Engine>, String> {
    let mut engines = vec![Engine {
        name: OURS.into(),
        program: paths::this_program()?,
        arguments: vec!["run".into(), "--result".into()],
    }];
    let folder = match paths::folder(option, "JS_ENGINES", "js-rivals/bin") {
        Ok(folder) => folder,
        // Having nothing to compare with is only a mistake when a folder was
        // named.
        Err(_) if option.is_none() => return Ok(engines),
        Err(error) => return Err(error),
    };
    let entries =
        std::fs::read_dir(&folder).map_err(|error| format!("{}: {error}", folder.display()))?;
    let mut others: Vec<Engine> = entries
        .filter_map(Result::ok)
        .filter(|entry| !entry.file_name().to_string_lossy().starts_with('.'))
        .map(|entry| Engine {
            name: entry.file_name().to_string_lossy().into_owned(),
            program: entry.path(),
            arguments: Vec::new(),
        })
        .collect();
    others.sort_by(|a, b| a.name.cmp(&b.name));
    engines.extend(others);
    Ok(engines)
}

/// Runs a benchmark a few times and keeps the best, since everything that
/// disturbs a run makes it slower and nothing makes it faster.
fn best_of(
    engine: &Engine,
    benchmark: &Benchmark,
    files: &[PathBuf],
    runs: usize,
    limit: usize,
) -> Result<Row, String> {
    let scored = benchmark.suite == "octane";
    let mut best: Option<Row> = None;
    for _ in 0..runs {
        let row = measure(engine, files, scored, Duration::from_secs(limit as u64))?;
        if !row.failure.is_empty() {
            return Ok(row);
        }
        best = Some(match best {
            None => row,
            Some(before) => Row {
                value: if scored {
                    before.value.max(row.value)
                } else {
                    before.value.min(row.value)
                },
                processor: before.processor.min(row.processor),
                cycles: before.cycles.min(row.cycles),
                instructions: before.instructions.min(row.instructions),
                memory: before.memory.min(row.memory),
                failure: String::new(),
            },
        });
    }
    best.ok_or("a benchmark has to run at least once".into())
}

fn measure(
    engine: &Engine,
    files: &[PathBuf],
    scored: bool,
    limit: Duration,
) -> Result<Row, String> {
    use std::os::unix::process::CommandExt;
    let flag = if cfg!(target_os = "macos") {
        "-l"
    } else {
        "-v"
    };
    let mut child = Command::new("/usr/bin/time")
        .arg(flag)
        // The limit is on processor time, so that a busy machine does not
        // turn a slow benchmark into a failed one.
        .args(["/bin/sh", "-c", "ulimit -t \"$0\"; exec \"$@\""])
        .arg(limit.as_secs().to_string())
        .arg(&engine.program)
        .args(&engine.arguments)
        .args(files)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        // A group of its own, because ending `time` alone would leave the
        // engine it started running.
        .process_group(0)
        .spawn()
        .map_err(|error| format!("cannot start /usr/bin/time: {error}"))?;
    let output = collect(child.stdout.take());
    let errors = collect(child.stderr.take());

    let started = Instant::now();
    let mut late = false;
    let status = loop {
        match child.try_wait().map_err(|error| error.to_string())? {
            Some(status) => break status,
            None if !late && started.elapsed() > limit * 20 => {
                late = true;
                let _ = Command::new("/bin/kill")
                    .args(["-9", "--", &format!("-{}", child.id())])
                    .stderr(Stdio::null())
                    .status();
            }
            None => std::thread::sleep(Duration::from_millis(2)),
        }
    };
    let output = output.join().unwrap_or_default();
    let errors = errors.join().unwrap_or_default();

    let mut row = Row {
        value: 0.0,
        processor: processor(&errors),
        cycles: figure(&errors, "cycles elapsed").unwrap_or(0.0),
        instructions: figure(&errors, "instructions retired").unwrap_or(0.0),
        memory: figure(&errors, "maximum resident set size")
            .or_else(|| figure(&errors, "Maximum resident set size (kbytes):").map(|n| n * 1024.0))
            .unwrap_or(0.0),
        failure: String::new(),
    };
    // A little under, because the count is read a moment before the end.
    if late || (!status.success() && row.processor > limit.as_millis() as f64 * 0.95) {
        row.failure = format!("over {} s", limit.as_secs());
        return Ok(row);
    }
    let result = if scored {
        score(&output)
    } else {
        output
            .lines()
            .find_map(|line| line.strip_prefix("ms "))
            .and_then(|text| text.trim().parse().ok())
    };
    match result {
        Some(value) if status.success() => row.value = value,
        _ => row.failure = complaint(&output, &errors, &status.to_string()),
    }
    Ok(row)
}

fn collect(from: Option<impl Read + Send + 'static>) -> std::thread::JoinHandle<String> {
    std::thread::spawn(move || {
        let mut bytes = Vec::new();
        if let Some(mut from) = from {
            let _ = from.read_to_end(&mut bytes);
        }
        String::from_utf8_lossy(&bytes).into_owned()
    })
}

/// Some Octane suites give two scores, one of them for the longest pause, and
/// the harness itself averages them the same way.
fn score(output: &str) -> Option<f64> {
    let scores: Vec<f64> = output
        .lines()
        .filter_map(|line| line.strip_prefix("score "))
        .filter_map(|line| line.rsplit(' ').next()?.parse().ok())
        .collect();
    (!scores.is_empty()).then(|| mean(&scores))
}

/// The number on the line of `time`'s output that has this label, which comes
/// before the label on one system and after it on the other.
fn figure(text: &str, label: &str) -> Option<f64> {
    let line = text.lines().rev().find(|line| line.contains(label))?;
    line.replace(label, " ").trim().parse().ok()
}

/// Milliseconds the processor spent, from either kind of `time`.
fn processor(text: &str) -> f64 {
    let linux = ["User time (seconds):", "System time (seconds):"]
        .iter()
        .filter_map(|label| figure(text, label))
        .sum::<f64>();
    // On the Mac all three times share a line, each before its name.
    let mac = text
        .lines()
        .rev()
        .find(|line| line.contains(" real ") && line.contains(" user "))
        .map_or(0.0, |line| {
            let words: Vec<&str> = line.split_whitespace().collect();
            words
                .windows(2)
                .filter(|pair| matches!(pair[1], "user" | "sys"))
                .filter_map(|pair| pair[0].parse::<f64>().ok())
                .sum()
        });
    (linux + mac) * 1000.0
}

/// The most telling line about why a benchmark did not finish.
fn complaint(output: &str, errors: &str, status: &str) -> String {
    let said = output
        .lines()
        .find_map(|line| line.strip_prefix("failed "))
        .or_else(|| {
            // What follows the "real" line is the measuring tool's table, not
            // anything the engine said.
            errors
                .lines()
                .take_while(|line| !line.contains(" real "))
                .find(|line| !line.trim().is_empty() && !line.contains("terminated abnormally"))
        })
        .unwrap_or(status);
    said.chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .take(160)
        .collect()
}

/// The geometric mean, which is the only one that gives the same answer
/// whichever engine the others are compared with.
fn mean(values: &[f64]) -> f64 {
    let logs: f64 = values.iter().map(|value| value.max(1e-3).ln()).sum();
    (logs / values.len() as f64).exp()
}

fn write_rows(rows: &Rows) -> String {
    let mut text = String::from("# suite\tbenchmark\tengine\tms or score\tprocessor ms\tcycles\tinstructions\tpeak bytes\tfailure\n");
    for ((suite, name, engine), row) in rows {
        let _ = writeln!(
            text,
            "{suite}\t{name}\t{engine}\t{}\t{}\t{}\t{}\t{}\t{}",
            row.value, row.processor, row.cycles, row.instructions, row.memory, row.failure
        );
    }
    text
}

fn read_rows(path: &str) -> Result<Rows, String> {
    let text = read(Path::new(path))?;
    let mut rows = Rows::new();
    for line in text.lines().filter(|line| !line.starts_with('#')) {
        let fields: Vec<&str> = line.split('\t').collect();
        let [suite, name, engine, value, processor, cycles, instructions, memory, failure] =
            fields[..]
        else {
            return Err(format!("{path}: cannot read the line {line}"));
        };
        let number = |text: &str| {
            text.parse::<f64>()
                .map_err(|_| format!("{path}: {text} is not a number"))
        };
        rows.insert(
            (suite.to_owned(), name.to_owned(), engine.to_owned()),
            Row {
                value: number(value)?,
                processor: number(processor)?,
                cycles: number(cycles)?,
                instructions: number(instructions)?,
                memory: number(memory)?,
                failure: failure.to_owned(),
            },
        );
    }
    Ok(rows)
}

fn print_tables(
    benchmarks: &[Benchmark],
    engines: &[Engine],
    first: &Engine,
    rows: &Rows,
    by: &(&str, Figure, &str, f64),
) {
    let (chosen, shown, unit, divide) = *by;
    let row = |benchmark: &Benchmark, engine: &Engine| {
        rows.get(&(
            benchmark.suite.to_owned(),
            benchmark.name.clone(),
            engine.name.clone(),
        ))
    };
    let starting = |engine: &Engine, figure: Figure| {
        rows.get(&("startup".into(), "empty".into(), engine.name.clone()))
            .filter(|row| row.failure.is_empty())
            .map_or(0.0, figure)
    };
    let mut suites: Vec<&str> = benchmarks.iter().map(|benchmark| benchmark.suite).collect();
    suites.dedup();
    for suite in suites {
        let members: Vec<&Benchmark> = benchmarks
            .iter()
            .filter(|benchmark| benchmark.suite == suite)
            .collect();
        let scored = suite == "octane";
        let unit = if scored && chosen == "clock" {
            "score, higher is better".to_owned()
        } else {
            format!("{unit}, lower is better")
        };
        println!(
            "\n### {suite} ({unit}; speed is relative to {})\n",
            first.name
        );
        head(
            &engines
                .iter()
                .map(|engine| engine.name.as_str())
                .collect::<Vec<_>>(),
        );
        for member in &members {
            let cells = engines.iter().map(|engine| match row(member, engine) {
                None => "-".into(),
                Some(row) if row.failure.starts_with("over ") => row.failure.clone(),
                Some(row) if !row.failure.is_empty() => "fails".into(),
                Some(row) => match shown(row) / divide {
                    small if small < 10.0 => format!("{small:.2}"),
                    large => format!("{large:.0}"),
                },
            });
            line(&member.name, cells);
        }

        // Only benchmarks both engines finished can be compared, so each
        // figure says how many that was. Skipping the hard ones must not look
        // like being fast.
        let compare = |engine: &Engine, figure: Figure, least: f64, scored: bool, whole: bool| {
            // A benchmark smaller than the noise in the starting cost must
            // not come out as taking no time at all.
            let cost = |engine: &Engine, row: &Row| {
                let start = if whole { starting(engine, figure) } else { 0.0 };
                (figure(row) - start).max(start / 20.0).max(least)
            };
            let pairs: Vec<f64> = members
                .iter()
                .filter_map(|member| Some((row(member, first)?, row(member, engine)?)))
                .filter(|(a, b)| a.failure.is_empty() && b.failure.is_empty())
                .map(|(a, b)| (cost(first, a), cost(engine, b)))
                .map(|(a, b)| if scored { b / a } else { a / b })
                .collect();
            if pairs.is_empty() {
                return "-".to_owned();
            }
            format!("{:.2}x ({})", mean(&pairs), pairs.len())
        };
        // Each with the smallest amount it can be trusted to tell from zero.
        let figures: [(&str, Figure, f64, bool, bool); 4] = [
            ("its own clock", |row| row.value, 0.5, scored, false),
            ("processor time", |row| row.processor, 5.0, false, true),
            ("cycles", |row| row.cycles, 1e6, false, true),
            ("instructions", |row| row.instructions, 1e6, false, true),
        ];
        for (name, figure, least, scored, whole) in figures {
            // Starting up is compared as it is, having nothing to take off.
            let whole = whole && suite != "startup";
            line(
                &format!("speed by {name}"),
                engines
                    .iter()
                    .map(|engine| compare(engine, figure, least, scored, whole)),
            );
        }
        let memory = |engine: &Engine, pick: fn(&[f64]) -> f64| {
            let used: Vec<f64> = members
                .iter()
                .filter_map(|member| row(member, engine))
                .filter(|row| row.failure.is_empty())
                .map(|row| row.memory / 1_048_576.0)
                .collect();
            if used.is_empty() {
                return "-".to_owned();
            }
            format!("{:.1} MiB", pick(&used))
        };
        line(
            "peak memory, mean",
            engines.iter().map(|engine| memory(engine, mean)),
        );
        line(
            "peak memory, most",
            engines
                .iter()
                .map(|engine| memory(engine, |used| used.iter().copied().fold(0.0, f64::max))),
        );
    }

    println!("\n### size of the program\n");
    head(
        &engines
            .iter()
            .map(|engine| engine.name.as_str())
            .collect::<Vec<_>>(),
    );
    line(
        "MiB",
        engines.iter().map(|engine| match size(&engine.program) {
            Some(bytes) => format!("{:.1}", bytes as f64 / 1_048_576.0),
            None => "-".into(),
        }),
    );

    let failed: Vec<String> = benchmarks
        .iter()
        .flat_map(|benchmark| engines.iter().map(move |engine| (benchmark, engine)))
        .filter_map(|(benchmark, engine)| Some((benchmark, engine, row(benchmark, engine)?)))
        .filter(|(_, _, row)| !row.failure.is_empty())
        .map(|(benchmark, engine, row)| {
            format!(
                "- {}: {}/{}: {}",
                engine.name, benchmark.suite, benchmark.name, row.failure
            )
        })
        .collect();
    if !failed.is_empty() {
        println!("\n### what did not finish\n");
        for failure in failed {
            println!("{failure}");
        }
    }
}

/// The size of a program, unless it is a script that only starts another one.
fn size(program: &Path) -> Option<u64> {
    let mut start = [0; 2];
    std::fs::File::open(program)
        .ok()?
        .read_exact(&mut start)
        .ok()?;
    if &start == b"#!" {
        return None;
    }
    Some(std::fs::metadata(program).ok()?.len())
}

fn head(names: &[&str]) {
    println!("| {:<24} | {} |", "", names.join(" | "));
    println!("|{:-<26}|{}", "", "---:|".repeat(names.len()));
}

fn line(name: &str, cells: impl Iterator<Item = String>) {
    println!("| {name:<24} | {} |", cells.collect::<Vec<_>>().join(" | "));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn figures_are_read_from_either_kind_of_time() {
        let mac = "  0.01 real 0.00 user\n   1048576  maximum resident set size\n  77  instructions retired\n";
        assert_eq!(figure(mac, "maximum resident set size"), Some(1_048_576.0));
        assert_eq!(figure(mac, "instructions retired"), Some(77.0));
        assert_eq!(processor("  1.00 real   0.50 user   0.25 sys\n"), 750.0);
        assert_eq!(processor(linux_times()), 750.0);
        let linux = "\tMaximum resident set size (kbytes): 2048\n";
        assert_eq!(
            figure(linux, "Maximum resident set size (kbytes):"),
            Some(2048.0)
        );
    }

    fn linux_times() -> &'static str {
        "\tUser time (seconds): 0.50\n\tSystem time (seconds): 0.25\n"
    }

    #[test]
    fn a_saved_table_reads_back_the_same() {
        let mut rows = Rows::new();
        rows.insert(
            ("kraken".into(), "fft".into(), "x".into()),
            Row {
                value: 12.5,
                processor: 20.0,
                cycles: 5e9,
                instructions: 9e9,
                memory: 4096.0,
                failure: "over 60 s".into(),
            },
        );
        let path = std::env::temp_dir().join(format!("js-check-rows-{}", std::process::id()));
        std::fs::write(&path, write_rows(&rows)).unwrap();
        let back = read_rows(path.to_str().unwrap()).unwrap();
        std::fs::remove_file(&path).unwrap();
        assert_eq!(write_rows(&back), write_rows(&rows));
    }

    #[test]
    fn a_pair_of_scores_counts_as_their_geometric_mean() {
        let both = score("ms 5\nscore Splay 100\nscore SplayLatency 400\n").unwrap();
        assert!((both - 200.0).abs() < 1e-6);
        assert_eq!(score("ms 5\n"), None);
    }

    #[test]
    fn text_survives_being_written_as_a_literal() {
        assert_eq!(literal("a\"\\\n\u{1}"), "\"a\\\"\\\\\\n\\u0001\"");
    }
}
