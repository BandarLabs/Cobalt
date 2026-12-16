//! Read-only observation of the whole reader's load.
//!
//! Like [`crate::battery`], this is not behind `device-write`. It opens no
//! device node and writes nothing: it reads the text files the kernel
//! publishes under `/proc` for exactly this purpose.
//!
//! # What is read, and what is deliberately not
//!
//! Uptime, load, memory, the use of each core, and for each process its id,
//! its state, thread count, resident memory and processor time. Never a
//! name, a command line, an environment, a working directory or an open
//! file: a command line can hold a token, and a name is chosen by the
//! process itself, so it is a way for one application to write to another.
//! The application a process belongs to comes from the runtime's own record
//! of what it started, which the caller passes in.
//!
//! # How use becomes a percentage
//!
//! The kernel counts processor time, not use. Use is the difference between
//! two counts divided by the difference in total time over the same
//! interval, so the sampler keeps the previous counts. The first reading has
//! nothing to subtract and reports zero rather than the average since boot,
//! which would look like use and is not. Dividing by the total time instead
//! of a clock rate means nothing here depends on the kernel's tick length.

use kobo_protocol::{ProcessEntry, SystemSnapshot, MAX_SYSTEM_CORES, MAX_SYSTEM_PROCESSES};
use std::collections::HashMap;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

/// Where Linux publishes process and system state.
pub const PROC: &str = "/proc";

/// Resident memory is counted in pages by the kernel. Every Kobo runs a
/// 4 KiB page.
const PAGE_KIB: u64 = 4;

/// Processor time for one core, in kernel ticks.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
struct CoreTime {
    busy: u64,
    total: u64,
}

/// Keeps the previous reading so the next one can say how much was used
/// since.
#[derive(Debug)]
pub struct Sampler {
    root: PathBuf,
    cores: Vec<CoreTime>,
    processes: HashMap<u32, u64>,
}

impl Sampler {
    /// A sampler over the live kernel.
    #[must_use]
    pub fn new() -> Self {
        Self::with_root(PROC)
    }

    /// A sampler over a directory laid out like `/proc`, for tests.
    #[must_use]
    pub fn with_root(root: impl Into<PathBuf>) -> Self {
        Self {
            root: root.into(),
            cores: Vec::new(),
            processes: HashMap::new(),
        }
    }

    /// Whether the kernel publishes what a reading needs.
    ///
    /// One read of `/proc/stat` and nothing else. Enough to refuse the
    /// capability on a reader without it, without walking every process to
    /// find out, so the runtime can ask once as it starts.
    #[must_use]
    pub fn ready(&self) -> bool {
        read(&self.root, "stat")
            .ok()
            .and_then(|stat| parse_cores(&stat))
            .is_some_and(|cores| !cores.is_empty())
    }

    /// Reads the reader as it is now, naming each process by the Cobalt
    /// application `apps` says it was started for. A process that is not in
    /// `apps` is reported with no application against it.
    ///
    /// # Errors
    ///
    /// Fails when the kernel's own summary files cannot be read or make no
    /// sense. A process that exits between listing and reading is skipped,
    /// which is ordinary and not an error.
    pub fn sample(&mut self, apps: &HashMap<u32, String>) -> io::Result<SystemSnapshot> {
        let stat = read(&self.root, "stat")?;
        let cores = parse_cores(&stat)
            .filter(|cores| !cores.is_empty() && cores.len() <= MAX_SYSTEM_CORES)
            .ok_or_else(|| invalid("no processor lines in stat"))?;
        let previous = std::mem::take(&mut self.cores);
        let measured = previous.len() == cores.len();

        let mut core_permille = Vec::with_capacity(cores.len());
        let mut total_delta = 0_u64;
        for (index, now) in cores.iter().enumerate() {
            let before = if measured { previous[index] } else { *now };
            let busy = now.busy.saturating_sub(before.busy);
            let total = now.total.saturating_sub(before.total);
            total_delta += total;
            core_permille.push(permille(busy, total).min(1000));
        }
        self.cores = cores;
        let core_count = core_permille.len() as u64;

        let memory = parse_memory(&read(&self.root, "meminfo")?);
        let load_centi = parse_load(&read(&self.root, "loadavg")?);
        let uptime_seconds = parse_uptime(&read(&self.root, "uptime")?);

        let mut seen = HashMap::new();
        let mut processes = Vec::new();
        let mut total_processes = 0_usize;
        for pid in list_pids(&self.root)? {
            let Ok(text) = fs::read_to_string(self.root.join(pid.to_string()).join("stat")) else {
                continue;
            };
            let Some(process) = parse_process(&text) else {
                continue;
            };
            total_processes += 1;
            let cpu_permille = match (measured, self.processes.get(&pid)) {
                (true, Some(before)) if total_delta > 0 => {
                    let used = process.ticks.saturating_sub(*before);
                    u16::try_from((used * 1000 * core_count / total_delta).min(1000 * core_count))
                        .unwrap_or(u16::MAX)
                }
                _ => 0,
            };
            seen.insert(pid, process.ticks);
            processes.push(ProcessEntry {
                pid,
                app: apps.get(&pid).cloned(),
                state: process.state,
                threads: process.threads,
                cpu_permille,
                rss_kib: process.rss_kib,
            });
        }
        self.processes = seen;

        processes.sort_by(|a, b| {
            b.cpu_permille
                .cmp(&a.cpu_permille)
                .then(b.rss_kib.cmp(&a.rss_kib))
                .then(a.pid.cmp(&b.pid))
        });
        processes.truncate(MAX_SYSTEM_PROCESSES);

        Ok(SystemSnapshot {
            uptime_seconds,
            core_permille,
            load_centi,
            mem_total_kib: memory.total,
            mem_available_kib: memory.available.min(memory.total),
            swap_total_kib: memory.swap_total,
            swap_free_kib: memory.swap_free.min(memory.swap_total),
            process_total: u16::try_from(total_processes).unwrap_or(u16::MAX),
            processes,
        })
    }
}

impl Default for Sampler {
    fn default() -> Self {
        Self::new()
    }
}

fn read(root: &Path, name: &str) -> io::Result<String> {
    fs::read_to_string(root.join(name))
}

fn invalid(what: &str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, what.to_owned())
}

fn permille(part: u64, whole: u64) -> u16 {
    if whole == 0 {
        0
    } else {
        u16::try_from((part * 1000 / whole).min(1000)).unwrap_or(1000)
    }
}

/// Every numeric directory under the root, in order.
fn list_pids(root: &Path) -> io::Result<Vec<u32>> {
    let mut pids: Vec<u32> = fs::read_dir(root)?
        .filter_map(Result::ok)
        .filter_map(|entry| entry.file_name().to_str()?.parse().ok())
        .collect();
    pids.sort_unstable();
    Ok(pids)
}

/// The `cpuN` lines of `/proc/stat`, one per core. The aggregate `cpu` line
/// is skipped: it is the sum of these.
fn parse_cores(stat: &str) -> Option<Vec<CoreTime>> {
    let mut cores = Vec::new();
    for line in stat.lines() {
        let mut fields = line.split_whitespace();
        let Some(label) = fields.next() else { continue };
        let Some(index) = label.strip_prefix("cpu") else {
            continue;
        };
        if index.is_empty() {
            continue;
        }
        let ticks: Vec<u64> = fields
            .map(|field| field.parse().ok())
            .collect::<Option<_>>()?;
        // user nice system idle iowait irq softirq steal, then guest columns
        // that are already counted inside user and nice.
        if ticks.len() < 4 {
            return None;
        }
        let counted = &ticks[..ticks.len().min(8)];
        let total: u64 = counted.iter().sum();
        let idle = ticks[3] + ticks.get(4).copied().unwrap_or(0);
        cores.push(CoreTime {
            busy: total.saturating_sub(idle),
            total,
        });
    }
    Some(cores)
}

#[derive(Debug, Default, Eq, PartialEq)]
struct Memory {
    total: u32,
    available: u32,
    swap_total: u32,
    swap_free: u32,
}

fn parse_memory(text: &str) -> Memory {
    let mut found: HashMap<&str, u64> = HashMap::new();
    for line in text.lines() {
        let Some((key, rest)) = line.split_once(':') else {
            continue;
        };
        if let Some(value) = rest.split_whitespace().next().and_then(|v| v.parse().ok()) {
            found.insert(key, value);
        }
    }
    let get = |key: &str| found.get(key).copied().unwrap_or(0);
    // Older kernels have no MemAvailable. Free plus the caches is the usual
    // stand-in, and an underestimate, which is the safe direction.
    let available = found
        .get("MemAvailable")
        .copied()
        .unwrap_or_else(|| get("MemFree") + get("Buffers") + get("Cached"));
    let clamp = |value: u64| u32::try_from(value).unwrap_or(u32::MAX);
    Memory {
        total: clamp(get("MemTotal")),
        available: clamp(available),
        swap_total: clamp(get("SwapTotal")),
        swap_free: clamp(get("SwapFree")),
    }
}

fn parse_load(text: &str) -> [u16; 3] {
    let mut load = [0_u16; 3];
    for (slot, field) in load.iter_mut().zip(text.split_whitespace()) {
        if let Ok(value) = field.parse::<f64>() {
            if value.is_finite() && value >= 0.0 {
                // Clamped and non-negative above, so the cast cannot wrap.
                #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
                {
                    *slot = (value * 100.0).round().min(f64::from(u16::MAX)) as u16;
                }
            }
        }
    }
    load
}

fn parse_uptime(text: &str) -> u32 {
    text.split_whitespace()
        .next()
        .and_then(|field| field.split('.').next())
        .and_then(|seconds| seconds.parse().ok())
        .unwrap_or(0)
}

#[derive(Debug, Eq, PartialEq)]
struct Process {
    state: u8,
    threads: u16,
    ticks: u64,
    rss_kib: u32,
}

/// One `/proc/<pid>/stat` line. The name sits in brackets and may itself
/// hold spaces and brackets, so the fields are counted from the last closing
/// bracket rather than split from the front. The name is then dropped: what
/// it holds is the process's own choice, and a reading carries none of it.
fn parse_process(text: &str) -> Option<Process> {
    let open = text.find('(')?;
    let close = text.rfind(')')?;
    if close < open {
        return None;
    }
    let rest: Vec<&str> = text[close + 1..].split_whitespace().collect();
    // Field 3 (state) is rest[0], utime and stime are 14 and 15, the thread
    // count is 20 and the resident set in pages is 24.
    let state = *rest.first()?.as_bytes().first()?;
    if !state.is_ascii_uppercase() {
        return None;
    }
    let number = |field: usize| -> Option<u64> { rest.get(field - 3)?.parse().ok() };
    let rss_pages = number(24)?;
    Some(Process {
        state,
        threads: u16::try_from(number(20)?).unwrap_or(u16::MAX),
        ticks: number(14)?.saturating_add(number(15)?),
        rss_kib: u32::try_from(rss_pages * PAGE_KIB).unwrap_or(u32::MAX),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const STAT_A: &str = "cpu  300 0 100 1500 100 0 0 0 0 0\ncpu0 100 0 50 700 50 0 0 0 0 0\ncpu1 200 0 50 800 50 0 0 0 0 0\nintr 1\n";
    const STAT_B: &str = "cpu  600 0 200 1700 100 0 0 0 0 0\ncpu0 200 0 100 750 50 0 0 0 0 0\ncpu1 400 0 100 950 50 0 0 0 0 0\nintr 2\n";

    fn proc_line(
        name: &str,
        state: char,
        utime: u64,
        stime: u64,
        threads: u32,
        rss: u64,
    ) -> String {
        format!(
            "1 ({name}) {state} 0 0 0 0 0 0 0 0 0 0 {utime} {stime} 0 0 20 0 {threads} 0 0 0 {rss} 0 0\n"
        )
    }

    fn write(root: &Path, file: &str, text: &str) {
        let path = root.join(file);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, text).unwrap();
    }

    fn fixture(name: &str) -> PathBuf {
        let root =
            std::env::temp_dir().join(format!("kobo-hal-system-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(&root).unwrap();
        write(&root, "meminfo", "MemTotal: 245760 kB\nMemFree: 1000 kB\nMemAvailable: 120000 kB\nSwapTotal: 0 kB\nSwapFree: 0 kB\n");
        write(&root, "loadavg", "0.48 0.61 0.57 1/90 344\n");
        write(&root, "uptime", "5025.40 9000.00\n");
        root
    }

    #[test]
    fn parses_each_core_and_skips_the_aggregate() {
        let cores = parse_cores(STAT_A).unwrap();
        assert_eq!(cores.len(), 2);
        // user+nice+system+idle+iowait = 950, idle+iowait = 750
        assert_eq!(
            cores[0],
            CoreTime {
                busy: 150,
                total: 900
            }
        );
        assert_eq!(
            cores[1],
            CoreTime {
                busy: 250,
                total: 1100
            }
        );
    }

    #[test]
    fn a_program_name_with_spaces_and_brackets_does_not_shift_the_fields() {
        let line = proc_line("kobo: reader (x)", 'S', 70, 30, 3, 250);
        let process = parse_process(&line).unwrap();
        assert_eq!(process.state, b'S');
        assert_eq!(process.threads, 3);
        assert_eq!(process.ticks, 100);
        assert_eq!(process.rss_kib, 1000);
    }

    #[test]
    fn a_missing_memavailable_falls_back_to_free_and_caches() {
        let memory =
            parse_memory("MemTotal: 1000 kB\nMemFree: 100 kB\nBuffers: 20 kB\nCached: 30 kB\n");
        assert_eq!(memory.available, 150);
    }

    #[test]
    fn load_and_uptime_are_read() {
        assert_eq!(parse_load("0.48 0.61 0.57 1/90 344"), [48, 61, 57]);
        assert_eq!(parse_uptime("5025.40 9000.00"), 5025);
        assert_eq!(parse_load("garbage"), [0, 0, 0]);
    }

    #[test]
    fn the_first_reading_reports_no_use_and_the_second_reports_the_interval() {
        let root = fixture("interval");
        write(&root, "stat", STAT_A);
        write(&root, "10/stat", &proc_line("busy", 'R', 100, 0, 2, 500));
        write(&root, "11/stat", &proc_line("idle", 'S', 10, 0, 1, 100));
        let mut sampler = Sampler::with_root(&root);

        let first = sampler.sample(&HashMap::new()).unwrap();
        assert_eq!(first.core_permille, vec![0, 0]);
        assert!(first.processes.iter().all(|p| p.cpu_permille == 0));
        assert_eq!(first.mem_total_kib, 245_760);
        assert_eq!(first.process_total, 2);

        write(&root, "stat", STAT_B);
        write(&root, "10/stat", &proc_line("busy", 'R', 250, 0, 2, 500));
        write(&root, "11/stat", &proc_line("idle", 'S', 10, 0, 1, 100));
        let second = sampler.sample(&HashMap::new()).unwrap();
        // The interval worked out from the two stat lines, so this checks the
        // reading against the arithmetic rather than against itself.
        let a = parse_cores(STAT_A).unwrap();
        let b = parse_cores(STAT_B).unwrap();
        let expected: Vec<u16> = a
            .iter()
            .zip(&b)
            .map(|(x, y)| permille(y.busy - x.busy, y.total - x.total))
            .collect();
        assert_eq!(second.core_permille, expected);
        let busy = second.processes.first().unwrap();
        assert_eq!(busy.pid, 10);
        let total_delta: u64 = a.iter().zip(&b).map(|(x, y)| y.total - x.total).sum();
        assert_eq!(u64::from(busy.cpu_permille), 150 * 1000 * 2 / total_delta);
        assert_eq!(second.processes[1].cpu_permille, 0);
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn a_process_that_vanishes_is_skipped_and_the_list_is_busiest_first() {
        let root = fixture("vanish");
        write(&root, "stat", STAT_A);
        write(&root, "5/stat", &proc_line("small", 'S', 1, 0, 1, 10));
        write(&root, "6/stat", &proc_line("big", 'S', 1, 0, 1, 900));
        fs::create_dir_all(root.join("7")).unwrap();
        fs::create_dir_all(root.join("self")).unwrap();
        let snapshot = Sampler::with_root(&root).sample(&HashMap::new()).unwrap();
        assert_eq!(snapshot.process_total, 2);
        assert_eq!(snapshot.processes[0].pid, 6);
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn an_application_is_named_by_the_id_the_runtime_started_it_for() {
        let root = fixture("apps");
        write(&root, "stat", STAT_A);
        write(
            &root,
            "10/stat",
            &proc_line("anything at all", 'R', 1, 0, 2, 500),
        );
        write(&root, "11/stat", &proc_line("monitor", 'S', 1, 0, 1, 100));
        let apps = HashMap::from([(10, "monitor".to_owned())]);
        let snapshot = Sampler::with_root(&root).sample(&apps).unwrap();
        let monitor = snapshot.processes.iter().find(|p| p.pid == 10).unwrap();
        assert_eq!(monitor.app.as_deref(), Some("monitor"));
        let other = snapshot.processes.iter().find(|p| p.pid == 11).unwrap();
        assert_eq!(other.app, None);
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn ready_needs_the_processor_lines_and_nothing_else() {
        // A directory holding only `stat`, so nothing else can be what
        // answers: the check must not depend on a file it does not read.
        let root =
            std::env::temp_dir().join(format!("kobo-hal-system-ready-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(&root).unwrap();
        let sampler = Sampler::with_root(&root);
        assert!(!sampler.ready(), "no stat is not ready");
        write(&root, "stat", "intr 1\n");
        assert!(
            !sampler.ready(),
            "a stat with no processor lines is not ready"
        );
        write(&root, "stat", STAT_A);
        assert!(sampler.ready(), "the processor lines are all it needs");
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn a_kernel_with_no_processor_lines_is_an_error() {
        let root = fixture("nocpu");
        write(&root, "stat", "intr 1\n");
        assert!(Sampler::with_root(&root).sample(&HashMap::new()).is_err());
        let _ = fs::remove_dir_all(&root);
    }
}
