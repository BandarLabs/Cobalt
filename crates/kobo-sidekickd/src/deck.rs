use command_group::{CommandGroup, GroupChild};
#[cfg(unix)]
use command_group::{Signal, UnixChildExt};
use serde::Deserialize;
use sha2::{Digest, Sha256};
use std::collections::HashMap;
use std::fs;
use std::io::{self, Read};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::{Arc, Condvar, Mutex, MutexGuard};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

const CONFIG_POLL: Duration = Duration::from_secs(2);
const RESULT_LINGER: Duration = Duration::from_secs(30);
const RUN_LIMIT: Duration = Duration::from_secs(10 * 60);
const KILL_GRACE: Duration = Duration::from_secs(10);
const MAX_RUNNING: usize = 4;
const MAX_OUTPUT: usize = 2 * 1024;

#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct DeckFile {
    page: Vec<PageFile>,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct PageFile {
    name: String,
    key: Vec<KeyFile>,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct KeyFile {
    label: String,
    #[serde(default)]
    detail: String,
    #[serde(default)]
    icon: String,
    run: String,
    #[serde(default)]
    confirm: bool,
}

#[derive(Clone, Debug)]
struct Page {
    name: String,
    keys: Vec<Key>,
}

#[derive(Clone, Debug)]
struct Key {
    id: String,
    label: String,
    detail: String,
    icon: String,
    run: String,
    confirm: bool,
}

#[derive(Clone, Debug)]
struct ResultRecord {
    status: &'static str,
    exit: i32,
    tail: String,
    finished_at: u64,
    finished: Instant,
}

#[derive(Clone, Debug)]
enum RunState {
    Running,
    Finished(ResultRecord),
}

struct Inner {
    version: u64,
    source: Option<String>,
    available: bool,
    pages: Vec<Page>,
    error: Option<String>,
    runs: HashMap<String, RunState>,
    running: usize,
    last_config_check: Instant,
}

pub struct Deck {
    path: PathBuf,
    home: PathBuf,
    inner: Mutex<Inner>,
    changed: Condvar,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum PressOutcome {
    NeedsConfirm,
    Started,
    /// This key is still running.
    Busy,
    /// Other keys are using every slot, which the reader has to be told
    /// apart from this key being busy: the fix is to wait for another one.
    Full,
    Gone,
    Unavailable,
}

impl PressOutcome {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::NeedsConfirm => "needs-confirm",
            Self::Started => "started",
            Self::Busy => "busy",
            Self::Full => "full",
            Self::Gone => "gone",
            Self::Unavailable => "unavailable",
        }
    }
}

impl Deck {
    pub fn new(path: PathBuf, home: PathBuf) -> Arc<Self> {
        let now = Instant::now();
        let deck = Arc::new(Self {
            path,
            home,
            inner: Mutex::new(Inner {
                version: 0,
                source: None,
                available: false,
                pages: Vec::new(),
                error: None,
                runs: HashMap::new(),
                running: 0,
                last_config_check: now.checked_sub(CONFIG_POLL).unwrap_or(now),
            }),
            changed: Condvar::new(),
        });
        deck.refresh(true);
        deck
    }

    pub fn available(&self) -> bool {
        self.refresh(false);
        self.lock().available
    }

    pub fn snapshot(&self, known: u64, wait: Duration) -> Option<String> {
        let deadline = Instant::now() + wait;
        loop {
            self.refresh(false);
            let mut inner = self.lock();
            expire_results(&mut inner);
            if !inner.available {
                return None;
            }
            if inner.version != known || Instant::now() >= deadline {
                return Some(snapshot_json(&inner));
            }
            let until_config = inner.last_config_check + CONFIG_POLL;
            let wake = deadline.min(until_config);
            let duration = wake.saturating_duration_since(Instant::now());
            let (next, _) = self
                .changed
                .wait_timeout(inner, duration)
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            inner = next;
            drop(inner);
        }
    }

    pub fn press(
        self: &Arc<Self>,
        id: &str,
        confirmed: bool,
        limit: Duration,
        grace: Duration,
    ) -> PressOutcome {
        self.refresh(false);
        let command = {
            let mut inner = self.lock();
            if !inner.available {
                return PressOutcome::Unavailable;
            }
            let Some(key) = inner
                .pages
                .iter()
                .flat_map(|page| page.keys.iter())
                .find(|key| key.id == id)
                .cloned()
            else {
                return PressOutcome::Gone;
            };
            if key.confirm && !confirmed {
                return PressOutcome::NeedsConfirm;
            }
            if matches!(inner.runs.get(id), Some(RunState::Running)) {
                return PressOutcome::Busy;
            }
            if inner.running >= MAX_RUNNING {
                return PressOutcome::Full;
            }
            inner.runs.insert(id.to_owned(), RunState::Running);
            inner.running += 1;
            bump(&mut inner);
            key.run
        };
        self.changed.notify_all();
        let deck = Arc::clone(self);
        let id = id.to_owned();
        let home = self.home.clone();
        std::thread::spawn(move || {
            let result = run_command(&command, &home, limit, grace);
            let mut inner = deck.lock();
            inner.running = inner.running.saturating_sub(1);
            inner.runs.insert(id, RunState::Finished(result));
            bump(&mut inner);
            deck.changed.notify_all();
        });
        PressOutcome::Started
    }

    pub fn press_default(self: &Arc<Self>, id: &str, confirmed: bool) -> PressOutcome {
        self.press(id, confirmed, RUN_LIMIT, KILL_GRACE)
    }

    pub fn result(&self, id: &str) -> Option<String> {
        let mut inner = self.lock();
        expire_results(&mut inner);
        let state = inner.runs.get(id)?;
        let value = match state {
            RunState::Running => kobo_json::ObjectBuilder::new()
                .set("status", "running")
                .build(),
            RunState::Finished(result) => kobo_json::ObjectBuilder::new()
                .set("status", result.status)
                .set("exit", result.exit)
                .set("tail", result.tail.as_str())
                .set("finished_at", result.finished_at.to_string())
                .build(),
        };
        Some(value.to_json())
    }

    fn refresh(&self, force: bool) {
        let should_check = {
            let inner = self.lock();
            force || inner.last_config_check.elapsed() >= CONFIG_POLL
        };
        if !should_check {
            return;
        }
        let source = fs::read_to_string(&self.path);
        let mut inner = self.lock();
        inner.last_config_check = Instant::now();
        match source {
            Err(error) if error.kind() == io::ErrorKind::NotFound => {
                if inner.available || inner.source.is_some() {
                    inner.available = false;
                    inner.source = None;
                    inner.error = None;
                    bump(&mut inner);
                    self.changed.notify_all();
                }
            }
            Err(error) => {
                let message = format!("Can't read deck.toml: {error}");
                if inner.error.as_deref() != Some(&message) {
                    eprintln!("sidekick: {message}");
                    inner.error = Some(message);
                    bump(&mut inner);
                    self.changed.notify_all();
                }
            }
            Ok(source) => {
                inner.available = true;
                if inner.source.as_deref() == Some(&source) {
                    return;
                }
                inner.source = Some(source.clone());
                match parse_config(&source) {
                    Ok(pages) => {
                        inner.pages = pages;
                        inner.error = None;
                    }
                    Err(error) => {
                        eprintln!("sidekick: {error}");
                        inner.error = Some(error);
                    }
                }
                bump(&mut inner);
                self.changed.notify_all();
            }
        }
    }

    fn lock(&self) -> MutexGuard<'_, Inner> {
        self.inner
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }
}

fn parse_config(source: &str) -> Result<Vec<Page>, String> {
    let parsed: DeckFile = toml::from_str(source).map_err(|error: toml::de::Error| {
        let line = error
            .span()
            .map_or(1, |span| source[..span.start].lines().count().max(1));
        format!(
            "Deck file has a mistake on line {line}: {}",
            error.message()
        )
    })?;
    if !(1..=32).contains(&parsed.page.len()) {
        return Err("deck.toml needs between 1 and 32 pages".to_owned());
    }
    let mut pages = Vec::with_capacity(parsed.page.len());
    for page in parsed.page {
        let name = page.name.trim();
        if name.is_empty() || name.chars().count() > 24 {
            return Err("each page name must be 1 to 24 characters".to_owned());
        }
        if !(1..=15).contains(&page.key.len()) {
            return Err(format!("page '{name}' needs between 1 and 15 keys"));
        }
        let mut keys = Vec::with_capacity(page.key.len());
        for key in page.key {
            let label = key.label.trim();
            let detail = key.detail.trim();
            let run = key.run.trim();
            if label.is_empty() || label.chars().count() > 16 {
                return Err(format!(
                    "a key on page '{name}' has a label outside 1 to 16 characters"
                ));
            }
            if detail.chars().count() > 40 {
                return Err(format!(
                    "key '{label}' on page '{name}' has detail longer than 40 characters"
                ));
            }
            if run.is_empty() {
                return Err(format!("key '{label}' on page '{name}' has no command"));
            }
            keys.push(Key {
                id: stable_id(name, label, run),
                label: label.to_owned(),
                detail: detail.to_owned(),
                icon: if key.icon.is_empty() || key.icon.len() > 32 {
                    "default".into()
                } else {
                    key.icon.clone()
                },
                run: run.to_owned(),
                confirm: key.confirm,
            });
        }
        pages.push(Page {
            name: name.to_owned(),
            keys,
        });
    }
    Ok(pages)
}

fn stable_id(page: &str, label: &str, run: &str) -> String {
    let mut digest = Sha256::new();
    digest.update(page.as_bytes());
    digest.update([0]);
    digest.update(label.as_bytes());
    digest.update([0]);
    digest.update(run.as_bytes());
    format!("{:x}", digest.finalize())
}

fn snapshot_json(inner: &Inner) -> String {
    let pages = inner
        .pages
        .iter()
        .map(|page| {
            let keys = page
                .keys
                .iter()
                .map(|key| {
                    let state = match inner.runs.get(&key.id) {
                        Some(RunState::Running) => "running",
                        Some(RunState::Finished(result)) => result.status,
                        None => "idle",
                    };
                    kobo_json::ObjectBuilder::new()
                        .set("id", key.id.as_str())
                        .set("label", key.label.as_str())
                        .set("detail", key.detail.as_str())
                        .set("icon", key.icon.as_str())
                        .set("confirm", key.confirm)
                        .set("state", state)
                        .build()
                })
                .collect();
            kobo_json::ObjectBuilder::new()
                .set("name", page.name.as_str())
                .set("keys", kobo_json::Value::Array(keys))
                .build()
        })
        .collect();
    let mut response = kobo_json::ObjectBuilder::new()
        .set("version", inner.version.to_string())
        .set("pages", kobo_json::Value::Array(pages));
    if let Some(error) = &inner.error {
        response = response.set("error", error.as_str());
    }
    response.build().to_json()
}

fn expire_results(inner: &mut Inner) {
    let before = inner.runs.len();
    inner.runs.retain(|_, state| match state {
        RunState::Running => true,
        RunState::Finished(result) => result.finished.elapsed() < RESULT_LINGER,
    });
    if inner.runs.len() != before {
        bump(inner);
    }
}

fn bump(inner: &mut Inner) {
    inner.version = inner.version.wrapping_add(1).max(1);
}

fn run_command(command: &str, home: &Path, limit: Duration, grace: Duration) -> ResultRecord {
    // Deck commands are shell lines; the shell is the platform's stock one,
    // exactly as in kobo-shell.
    #[cfg(unix)]
    let (shell, flag) = ("/bin/sh", "-c");
    #[cfg(windows)]
    let (shell, flag) = ("cmd.exe", "/C");
    let mut process = Command::new(shell);
    process
        .args([flag, command])
        .current_dir(home)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let Ok(mut child) = process.group_spawn() else {
        return finished("failed", -1, "Could not start the command.".to_owned());
    };
    let stdout = child.inner().stdout.take().map(read_in_thread);
    let stderr = child.inner().stderr.take().map(read_in_thread);
    let deadline = Instant::now() + limit;
    let mut status = None;
    let (status, timed_out) = loop {
        if status.is_none() {
            if let Ok(value) = child.try_wait() {
                status = value;
            } else {
                terminate(&mut child, grace);
                break (None, false);
            }
        }
        if status.is_some()
            && readers_finished(stdout.as_ref(), stderr.as_ref())
            && !group_running(child.id())
        {
            break (status, false);
        }
        if Instant::now() >= deadline {
            terminate(&mut child, grace);
            break (status.or_else(|| child.wait().ok()), true);
        }
        std::thread::sleep(Duration::from_millis(10));
    };
    let mut output = Vec::new();
    if let Some(reader) = stdout {
        output.extend(reader.join().unwrap_or_default());
    }
    if let Some(reader) = stderr {
        if !output.is_empty() {
            output.push(b'\n');
        }
        output.extend(reader.join().unwrap_or_default());
    }
    let mut tail = clean_output(&output);
    if timed_out {
        if !tail.is_empty() {
            tail.push('\n');
        }
        tail.push_str("Killed after 10 minutes.");
    }
    let exit = status
        .as_ref()
        .and_then(std::process::ExitStatus::code)
        .unwrap_or(-1);
    let outcome = if !timed_out && status.is_some_and(|status| status.success()) {
        "ok"
    } else {
        "failed"
    };
    finished(outcome, exit, tail)
}

fn read_in_thread(mut reader: impl Read + Send + 'static) -> std::thread::JoinHandle<Vec<u8>> {
    std::thread::spawn(move || {
        let mut tail = Vec::new();
        let mut chunk = [0_u8; 512];
        loop {
            match reader.read(&mut chunk) {
                Ok(0) | Err(_) => break,
                Ok(read) => append_tail(&mut tail, &chunk[..read]),
            }
        }
        tail
    })
}

fn append_tail(tail: &mut Vec<u8>, bytes: &[u8]) {
    if bytes.len() >= MAX_OUTPUT {
        tail.clear();
        tail.extend_from_slice(&bytes[bytes.len() - MAX_OUTPUT..]);
        return;
    }
    let excess = tail
        .len()
        .saturating_add(bytes.len())
        .saturating_sub(MAX_OUTPUT);
    if excess > 0 {
        tail.drain(..excess);
    }
    tail.extend_from_slice(bytes);
}

fn readers_finished(
    stdout: Option<&std::thread::JoinHandle<Vec<u8>>>,
    stderr: Option<&std::thread::JoinHandle<Vec<u8>>>,
) -> bool {
    stdout.is_none_or(std::thread::JoinHandle::is_finished)
        && stderr.is_none_or(std::thread::JoinHandle::is_finished)
}

// The shell can exit and close both pipes while redirected descendants keep
// running. Probe their group independently instead of using EOF as ownership.
#[cfg(unix)]
fn group_running(id: u32) -> bool {
    let Ok(id) = i32::try_from(id) else {
        return true;
    };
    if nix::sys::signal::killpg(nix::unistd::Pid::from_raw(id), None)
        == Err(nix::errno::Errno::ESRCH)
    {
        return false;
    }
    #[cfg(target_os = "linux")]
    {
        // A zombie still answers kill(group, 0), but cannot perform work or
        // receive signals. Container PID 1 may never reap orphan zombies.
        // Fall back conservatively to the group probe if /proc is unavailable.
        let Ok(entries) = fs::read_dir("/proc") else {
            return true;
        };
        for entry in entries {
            let Ok(entry) = entry else { return true };
            if entry.file_name().to_string_lossy().parse::<u32>().is_err() {
                continue;
            }
            let stat = match fs::read_to_string(entry.path().join("stat")) {
                Ok(stat) => stat,
                Err(error) if error.kind() == io::ErrorKind::NotFound => continue,
                Err(_) => return true,
            };
            // comm may contain spaces and parentheses; fields after its final
            // ')' start with state, ppid, pgrp.
            let Some((_, fields)) = stat.rsplit_once(')') else {
                return true;
            };
            let mut fields = fields.split_whitespace();
            let state = fields.next();
            let group = fields.nth(1).and_then(|field| field.parse::<i32>().ok());
            if group == Some(id) && !matches!(state, Some("Z" | "X")) {
                return true;
            }
        }
        false
    }
    #[cfg(not(target_os = "linux"))]
    true
}

/// Windows has no process group to probe by id. `readers_finished` still waits
/// for every handle on the command's pipes, so a descendant holding them keeps
/// the command open; one that let go of them is not waited for, as nothing
/// was before the Unix probe existed.
#[cfg(not(unix))]
fn group_running(_id: u32) -> bool {
    false
}

#[cfg(unix)]
fn terminate(child: &mut GroupChild, grace: Duration) {
    // A reaped leader does not mean its descendants have exited. Give the
    // entire group its grace period, then kill it even if try_wait saw an exit.
    let _ = child.signal(Signal::SIGTERM);
    std::thread::sleep(grace);
    let _ = child.kill();
}

/// Windows has no SIGTERM; command-group's kill ends the whole job-object
/// tree, which is the same hard stop minus the graceful phase.
#[cfg(not(unix))]
fn terminate(child: &mut GroupChild, _grace: Duration) {
    let _ = child.kill();
}

fn clean_output(bytes: &[u8]) -> String {
    let text = String::from_utf8_lossy(bytes);
    let mut clean = String::new();
    let mut characters = text.chars().peekable();
    while let Some(character) = characters.next() {
        if character == '\u{1b}' {
            if characters.next_if_eq(&'[').is_some() {
                for code in characters.by_ref() {
                    if ('@'..='~').contains(&code) {
                        break;
                    }
                }
            } else {
                let _ = characters.next();
            }
        } else if character == '\n' || character == '\t' || !character.is_control() {
            clean.push(character);
        }
    }
    while clean.len() > MAX_OUTPUT {
        let first = clean
            .char_indices()
            .nth(1)
            .map_or(clean.len(), |(index, _)| index);
        clean.drain(..first);
    }
    clean
}

fn finished(status: &'static str, exit: i32, tail: String) -> ResultRecord {
    ResultRecord {
        status,
        exit,
        tail,
        finished_at: SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_secs(),
        finished: Instant::now(),
    }
}

#[cfg(test)]
mod tests {

    // Windows has no process group to probe once the shell has exited (see
    // `group_running`), so a descendant that let go of the output pipes is
    // neither waited for nor killed there. These check the Unix tracking.
    #[cfg(unix)]
    #[test]
    fn redirected_descendants_remain_subject_to_the_deadline() {
        let directory = directory();
        let started = Instant::now();
        let result = run_command(
            "(trap '' TERM; sleep 0.8; touch escaped) >/dev/null 2>&1 &",
            &directory,
            Duration::from_millis(100),
            Duration::from_millis(30),
        );
        // Wait beyond the descendant's bounded natural lifetime so this also
        // detects an incorrectly reported timeout that leaves it running.
        std::thread::sleep(Duration::from_millis(900));
        let escaped = directory.join("escaped").exists();
        fs::remove_dir_all(directory).unwrap();
        assert_eq!(result.status, "failed");
        assert!(result.tail.contains("Killed after"));
        assert!(!escaped, "redirected descendant survived the deadline");
        assert!(started.elapsed() < Duration::from_secs(3));
    }

    // Windows has no process group to probe once the shell has exited (see
    // `group_running`), so a descendant that let go of the output pipes is
    // neither waited for nor killed there. These check the Unix tracking.
    #[cfg(unix)]
    #[test]
    fn short_lived_redirected_descendants_finish_before_reporting_success() {
        let directory = directory();
        let result = run_command(
            "(sleep 0.15; touch completed) >/dev/null 2>&1 &",
            &directory,
            Duration::from_secs(2),
            Duration::from_millis(20),
        );
        let completed = directory.join("completed").exists();
        // Leave the fixture available until an escaped pre-fix child exits.
        std::thread::sleep(Duration::from_millis(200));
        fs::remove_dir_all(directory).unwrap();
        assert_eq!(result.status, "ok");
        assert_eq!(result.exit, 0);
        assert!(
            completed,
            "reported success while descendant was still running"
        );
    }

    // Windows has no process group to probe once the shell has exited (see
    // `group_running`), so a descendant that let go of the output pipes is
    // neither waited for nor killed there. These check the Unix tracking.
    #[cfg(unix)]
    #[test]
    fn descendants_ignoring_term_are_killed_after_grace() {
        let directory = directory();
        let started = Instant::now();
        let result = run_command(
            "(trap '' TERM; sleep 2) &",
            &directory,
            Duration::from_millis(100),
            Duration::from_millis(30),
        );
        assert_eq!(result.status, "failed");
        assert!(result.tail.contains("Killed after"));
        assert!(started.elapsed() < Duration::from_secs(1));
        fs::remove_dir_all(directory).unwrap();
    }

    #[test]
    fn command_results_preserve_status_and_bound_noisy_output() {
        let directory = directory();
        #[cfg(unix)]
        let cases = [
            ("printf ok", "ok", 0),
            ("printf failed >&2; exit 7", "failed", 7),
            ("yes x | head -c 100000", "ok", 0),
        ];
        // The same three in cmd: a plain success, a failure with its own exit
        // code on standard error, and far more output than the tail keeps.
        #[cfg(windows)]
        let cases = [
            ("echo ok", "ok", 0),
            ("echo failed 1>&2 & exit /b 7", "failed", 7),
            (
                "for /L %i in (1,1,300) do @echo xxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxx",
                "ok",
                0,
            ),
        ];
        for (command, expected, code) in cases {
            let result = run_command(
                command,
                &directory,
                Duration::from_secs(2),
                Duration::from_millis(20),
            );
            assert_eq!(result.status, expected);
            assert_eq!(result.exit, code);
            assert!(result.tail.len() <= super::MAX_OUTPUT);
        }
        fs::remove_dir_all(&directory).unwrap();
        let result = run_command("true", &directory, Duration::from_secs(1), Duration::ZERO);
        assert_eq!(result.status, "failed");
        assert_eq!(result.exit, -1);
        assert_eq!(result.tail, "Could not start the command.");
    }
    #[test]
    fn inherited_pipes_remain_subject_to_the_deadline() {
        let directory = directory();
        let started = Instant::now();
        let result = run_command(
            "sleep 0.6 &",
            &directory,
            Duration::from_millis(50),
            Duration::from_millis(20),
        );
        assert_eq!(result.status, "failed");
        assert!(started.elapsed() < Duration::from_millis(500));
        fs::remove_dir_all(directory).unwrap();
    }

    use std::fmt::Write as _;

    use super::{clean_output, parse_config, run_command, stable_id, Deck, PressOutcome};
    use std::fs;
    use std::path::PathBuf;
    use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

    fn directory() -> PathBuf {
        static NEXT: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
        let seq = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let path = std::env::temp_dir().join(format!(
            "cobalt-deck-{}-{}-{seq}",
            std::process::id(),
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        fs::create_dir_all(&path).unwrap();
        path
    }

    fn sample(run: &str, confirm: bool) -> String {
        format!(
            r#"[[page]]
name = "Build"
[[page.key]]
label = "Test"
detail = "cargo test"
run = "{run}"
confirm = {confirm}
"#
        )
    }

    #[test]
    fn icon_edits_change_the_snapshot_without_changing_the_command() {
        let directory = directory();
        let path = directory.join("deck.toml");
        let config = sample("private_command", true);
        fs::write(&path, &config).unwrap();
        let deck = Deck::new(path.clone(), directory.clone());
        let id = stable_id("Build", "Test", "private_command");
        let snapshot = deck.snapshot(0, Duration::ZERO).unwrap();
        assert!(snapshot.contains(&id) && snapshot.contains("default"));
        fs::write(&path, format!("{config}icon = 'test'\n")).unwrap();
        deck.refresh(true);
        let changed = deck.snapshot(0, Duration::ZERO).unwrap();
        assert!(changed.contains(&id) && changed.contains(r#""icon":"test""#));
        assert!(!changed.contains("private_command"));
        fs::remove_dir_all(directory).unwrap();
    }

    #[test]
    fn config_rejects_empty_and_oversized_decks() {
        assert!(parse_config("").is_err());
        assert!(parse_config("[[page]]\nname='x'\n").is_err());
        assert!(parse_config(&sample("true", false)).is_ok());
        assert!(parse_config(&sample("true", false).replace("Test", "12345678901234567")).is_err());
    }

    #[test]
    fn all_fifteen_pads_are_accepted_but_a_sixteenth_is_rejected() {
        let mut config = "[[page]]\nname = 'Full page'\n".to_owned();
        for pad in 1..=15 {
            let _ = write!(config, "[[page.key]]\nlabel = 'Pad {pad}'\nrun = 'true'\n");
        }
        assert!(parse_config(&config).is_ok());
        config.push_str("[[page.key]]\nlabel = 'Pad 16'\nrun = 'true'\n");
        assert!(parse_config(&config).is_err());
    }

    #[test]
    fn ids_are_stable_and_commands_are_part_of_the_identity() {
        assert_eq!(
            stable_id("Build", "Test", "true"),
            stable_id("Build", "Test", "true")
        );
        assert_ne!(
            stable_id("Build", "Test", "true"),
            stable_id("Build", "Test", "false")
        );
    }

    #[test]
    fn malformed_edits_keep_the_last_good_grid_and_surface_the_error() {
        let directory = directory();
        let path = directory.join("deck.toml");
        fs::write(&path, sample("true", false)).unwrap();
        let deck = Deck::new(path.clone(), directory.clone());
        let first = deck.snapshot(0, Duration::ZERO).unwrap();
        fs::write(&path, "not toml = [").unwrap();
        deck.refresh(true);
        let second = deck.snapshot(0, Duration::ZERO).unwrap();
        assert!(first.contains("\"label\":\"Test\""), "{first}");
        assert!(second.contains("\"label\":\"Test\""), "{second}");
        assert!(second.contains("\"error\":"), "{second}");
        let _ = fs::remove_dir_all(directory);
    }

    #[test]
    fn confirmation_busy_result_and_output_tail_are_enforced() {
        let directory = directory();
        let path = directory.join("deck.toml");
        #[cfg(unix)]
        let run = "printf secret; sleep 0.2; false";
        // The same shape in cmd: print, pause about a fifth of a second,
        // fail.
        #[cfg(windows)]
        let run = "echo secret & ping -n 2 127.0.0.1 >nul & exit /b 1";
        fs::write(&path, sample(run, true)).unwrap();
        let deck = Deck::new(path, directory.clone());
        let id = stable_id("Build", "Test", run);
        assert_eq!(
            deck.press(&id, false, Duration::from_secs(2), Duration::ZERO),
            PressOutcome::NeedsConfirm
        );
        assert_eq!(
            deck.press(&id, true, Duration::from_secs(2), Duration::ZERO),
            PressOutcome::Started
        );
        assert_eq!(
            deck.press(&id, true, Duration::from_secs(2), Duration::ZERO),
            PressOutcome::Busy
        );
        // The command sleeps for a fifth of a second; the wait is generous
        // because a machine running the whole suite at once is not idle, and a
        // test that fails when the fans are on teaches everyone to ignore it.
        let deadline = std::time::Instant::now() + Duration::from_secs(15);
        while std::time::Instant::now() < deadline {
            if let Some(result) = deck.result(&id) {
                if result.contains("\"status\":\"failed\"") {
                    assert!(result.contains("secret"), "{result}");
                    let _ = fs::remove_dir_all(directory);
                    return;
                }
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        panic!("command did not finish within fifteen seconds");
    }

    #[test]
    fn a_fifth_key_while_four_run_is_told_the_slots_are_full_not_that_it_is_busy() {
        let directory = directory();
        let path = directory.join("deck.toml");
        let mut source = String::from("[[page]]\nname = \"Build\"\n");
        for index in 0..5 {
            source.push_str(&format!(
                "[[page.key]]\nlabel = \"Wait {index}\"\nrun = \"sleep 1 # {index}\"\n"
            ));
        }
        fs::write(&path, source).unwrap();
        let deck = Deck::new(path, directory.clone());
        for index in 0..4 {
            let id = stable_id(
                "Build",
                &format!("Wait {index}"),
                &format!("sleep 1 # {index}"),
            );
            assert_eq!(
                deck.press(&id, false, Duration::from_secs(5), Duration::ZERO),
                PressOutcome::Started
            );
        }
        let fifth = stable_id("Build", "Wait 4", "sleep 1 # 4");
        assert_eq!(
            deck.press(&fifth, false, Duration::from_secs(5), Duration::ZERO),
            PressOutcome::Full
        );
        let _ = fs::remove_dir_all(directory);
    }

    #[test]
    fn terminal_escape_sequences_are_removed_from_results() {
        assert_eq!(clean_output(b"\x1b[31mred\x1b[0m\nplain"), "red\nplain");
    }

    #[test]
    fn timed_out_commands_are_killed_and_reported() {
        let directory = directory();
        let path = directory.join("deck.toml");
        #[cfg(unix)]
        let run = "sleep 5";
        #[cfg(windows)]
        let run = "ping -n 6 127.0.0.1 >nul";
        fs::write(&path, sample(run, false)).unwrap();
        let deck = Deck::new(path, directory.clone());
        let id = stable_id("Build", "Test", run);
        assert_eq!(
            deck.press(
                &id,
                false,
                Duration::from_millis(50),
                Duration::from_millis(20)
            ),
            PressOutcome::Started
        );
        for _ in 0..100 {
            if let Some(result) = deck.result(&id) {
                if result.contains("\"status\":\"failed\"") {
                    assert!(result.contains("Killed after 10 minutes."), "{result}");
                    let _ = fs::remove_dir_all(directory);
                    return;
                }
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        panic!("timed out command did not finish");
    }
}
