//! Keeping Sync on the reader answered: the helper running, and the reader's
//! pairing naming where this computer is.
//!
//! Sync on the reader's Articles shelf asks the Sidekick helper on this
//! computer, and only `kobo sidekick run` ever started it. Nothing started it
//! again after a restart or a login, and nothing in the window started it at
//! all, so Sync said the computer was not answering every time it was
//! pressed. When it was running, the reader still dialled the address this
//! computer had when it was paired, which the router had long since given to
//! something else.
//!
//! So something keeps it: the window while it is open, or `kobo sidekick
//! keep` in a terminal, the same code either way. Every minute it looks. A
//! helper that is not running is started through the installer's launcher,
//! so it is always the selected release's helper and one left running from
//! before an update is started again from the new one. A helper somebody
//! runs in a terminal is never started twice or stopped, and one the owner
//! stopped by name is left stopped.
//!
//! When the address the reader was given is no longer this computer's, the
//! reader that `kobo sidekick init` paired is paired again at the new one,
//! as `init` would, keeping the Tailscale name beside it. Only that reader,
//! found by its serial on the network this computer is on and proved by the
//! key it was saved with, is written to: a pairing holds this computer's
//! codes, and a Kobo that has merely taken the old reader's address is not
//! given them.
//!
//! What it did is said once, in one factual line, to whoever is keeping it.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::Mutex;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

/// How often the helper and the pairing are looked at.
const LOOK_EVERY: Duration = Duration::from_secs(60);

/// How long a reader that was not found waits before it is looked for again
/// to be paired. Each look knocks across the network, which is not worth
/// doing every minute for a reader that is asleep.
const REPAIR_EVERY: Duration = Duration::from_secs(300);

/// Written when the owner stops the helper by name, removed when they start
/// it by name.
const HOLD: &str = "held";

/// The helper program `kobo sidekick run` started, so an update can be seen
/// to have left it behind.
const HELPER_RECORD: &str = "companion.helper";

/// The serial of the reader `kobo sidekick init` paired.
const READER_RECORD: &str = "reader";

/// Who is keeping the helper now, so a window and a terminal do not both.
const KEEPER_RECORD: &str = "keeper";

/// Notes that the owner stopped the helper, so it stays stopped.
pub(crate) fn hold() {
    if let Ok(directory) = super::config() {
        let _ = fs::create_dir_all(&directory);
        let _ = fs::write(directory.join(HOLD), b"stopped with kobo sidekick stop\n");
    }
}

/// Lifts [`hold`], as starting the helper by name does.
pub(crate) fn release_hold() {
    if let Ok(directory) = super::config() {
        let _ = fs::remove_file(directory.join(HOLD));
    }
}

/// Whether the owner stopped the helper and has not started it since.
pub(crate) fn held() -> bool {
    super::config().is_ok_and(|directory| directory.join(HOLD).is_file())
}

/// Notes which helper program was started.
pub(crate) fn remember_helper(helper: &Path) {
    if let Ok(directory) = super::config() {
        let _ = fs::write(
            directory.join(HELPER_RECORD),
            helper.to_string_lossy().as_bytes(),
        );
    }
}

/// Notes which saved reader holds this computer's pairing: the one named,
/// or the saved reader that answers at `host`.
pub(crate) fn remember_paired_reader(host: &str, name: Option<&str>) {
    let store = crate::readers::Store::load(&crate::readers::store_path()).unwrap_or_default();
    let reader = match name {
        Some(name) => store.find(name),
        None => store
            .readers
            .iter()
            .find(|reader| reader.addresses.iter().any(|address| address == host)),
    };
    if let (Some(reader), Ok(directory)) = (reader, super::config()) {
        let _ = fs::write(directory.join(READER_RECORD), reader.serial.as_bytes());
    }
}

/// The saved reader that holds this computer's pairing. A pairing made
/// before this was noted belongs to the only reader saved, when there is
/// only one; with several there is no knowing, and none is paired again.
fn paired_reader() -> Option<crate::readers::SavedReader> {
    let store = crate::readers::Store::load(&crate::readers::store_path()).unwrap_or_default();
    let serial = super::config()
        .ok()
        .and_then(|directory| fs::read_to_string(directory.join(READER_RECORD)).ok())
        .map(|text| text.trim().to_owned())
        .filter(|serial| !serial.is_empty());
    match serial {
        Some(serial) => store
            .readers
            .into_iter()
            .find(|reader| reader.serial == serial),
        None if store.readers.len() == 1 => store.readers.into_iter().next(),
        None => None,
    }
}

/// Whether the helper is the keeper's to keep.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
enum Setup {
    /// `kobo sidekick init` was never run here, so there is no helper.
    #[default]
    Missing,
    /// Set up, and the helper is to be kept running.
    Kept,
    /// Set up, and the owner stopped the helper by name.
    Held,
}

/// What answers where the helper listens.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
enum Helper {
    /// Nothing.
    #[default]
    Stopped,
    /// A helper `kobo sidekick run` started, which left its number behind.
    Ours,
    /// A helper run some other way, such as in a terminal in the
    /// foreground, which belongs to whoever started it.
    Theirs,
}

/// What one look at this computer found.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
struct Facts {
    /// Whether there is anything to keep, and whether to keep it running.
    setup: Setup,
    /// What answers where the helper listens.
    helper: Helper,
    /// The helper program that is running, when it is known.
    running: Option<PathBuf>,
    /// The helper program of the release the installer selected.
    newest: Option<PathBuf>,
    /// The hosts the helper's certificate was last made for.
    leaf: Vec<String>,
    /// Whether that certificate was made after the running helper started,
    /// which it does not read again until it is started again.
    leaf_newer: bool,
    /// This computer's address on the network it is on.
    local: Option<String>,
    /// The hosts the reader was given for this computer.
    paired: Vec<String>,
}

impl Facts {
    fn here() -> Self {
        let Ok(directory) = super::config() else {
            return Self::default();
        };
        let pid = super::read_pid();
        let listening = super::listening();
        let recorded = fs::read_to_string(directory.join(HELPER_RECORD))
            .ok()
            .map(|text| PathBuf::from(text.trim()))
            .filter(|path| !path.as_os_str().is_empty());
        let modified = |name: &str| {
            fs::metadata(directory.join(name))
                .and_then(|metadata| metadata.modified())
                .ok()
        };
        let set_up = directory.join("ca-cert.pem").is_file() && directory.join("pairing").is_file();
        Self {
            setup: match (set_up, directory.join(HOLD).is_file()) {
                (false, _) => Setup::Missing,
                (true, false) => Setup::Kept,
                (true, true) => Setup::Held,
            },
            helper: match (listening, pid.is_some()) {
                (false, _) => Helper::Stopped,
                (true, true) => Helper::Ours,
                (true, false) => Helper::Theirs,
            },
            running: pid.and_then(running_program).or(recorded),
            newest: crate::selected_release()
                .map(|release| release.join(super::helper_name()))
                .filter(|helper| helper.is_file()),
            leaf: fs::read_to_string(directory.join("leaf-hosts"))
                .unwrap_or_default()
                .lines()
                .map(str::trim)
                .filter(|host| !host.is_empty())
                .map(str::to_owned)
                .collect(),
            leaf_newer: matches!(
                (modified("leaf-hosts"), modified("companion.pid")),
                (Some(leaf), Some(started)) if leaf > started
            ),
            local: crate::connect::local_address(),
            paired: kobo_stream::pairing_state()
                .map(|state| state.paired)
                .unwrap_or_default(),
        }
    }
}

/// The program running as `pid`, asked of the system.
#[cfg(target_os = "linux")]
fn running_program(pid: u32) -> Option<PathBuf> {
    fs::read_link(format!("/proc/{pid}/exe")).ok()
}

/// The program running as `pid`, asked of the system. `ps` gives the whole
/// path a program was started by on a Mac.
#[cfg(target_os = "macos")]
fn running_program(pid: u32) -> Option<PathBuf> {
    let output = Command::new("ps")
        .args(["-o", "comm=", "-p", &pid.to_string()])
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output()
        .ok()?;
    let path = String::from_utf8_lossy(&output.stdout).trim().to_owned();
    (output.status.success() && path.starts_with('/')).then(|| PathBuf::from(path))
}

/// Elsewhere only the record `kobo sidekick run` left is known.
#[cfg(not(any(target_os = "linux", target_os = "macos")))]
fn running_program(_pid: u32) -> Option<PathBuf> {
    None
}

/// Why a running helper is started again.
#[derive(Clone, Debug, Eq, PartialEq)]
enum Reason {
    /// It is an older release's helper than the one selected.
    Updated,
    /// This computer is at an address its certificate does not name.
    Moved(String),
    /// Its certificate was made again after it started.
    Renewed,
}

/// One thing to do.
#[derive(Clone, Debug, Eq, PartialEq)]
enum Step {
    /// Start the helper. `again` when this keeper had seen it running.
    Start { again: bool },
    /// Stop the helper and start it again.
    Restart(Reason),
    /// Pair the reader again at this address.
    Repair { at: String },
}

/// What this keeper remembers from one look to the next.
#[derive(Debug, Default)]
pub(crate) struct Memory {
    /// It has seen the helper running.
    seen_running: bool,
    /// What it last restarted the helper for, so a reason that does not go
    /// away is acted on once and not every minute.
    restarted_for: Option<Reason>,
    /// When a reader that was not found may next be looked for.
    next_repair: Option<Instant>,
    /// The last trouble it said, so it is said once.
    said_trouble: Option<String>,
}

/// The address this computer moved to, when the reader was given one the
/// router handed out and this computer is no longer at it.
///
/// A reader given only a tailnet name reaches this computer wherever it is,
/// and is left alone. So is a computer whose own address is not one a
/// router handed out: one on a tailnet exit node would otherwise give the
/// reader its tailnet address as if it were the one at home.
fn moved_to(paired: &[String], local: Option<&str>) -> Option<String> {
    let local = local.filter(|local| crate::readers::is_home_lease(local))?;
    let given_a_lease = paired
        .iter()
        .any(|host| crate::readers::is_home_lease(host));
    let still_here = paired.iter().any(|host| host.eq_ignore_ascii_case(local));
    (given_a_lease && !still_here).then(|| local.to_owned())
}

/// The hosts the reader is given when it is paired again at `at`: that
/// first, then whatever it was given that does not change with the network,
/// such as this computer's Tailscale name.
fn repaired_hosts(paired: &[String], at: &str) -> Vec<String> {
    let mut hosts = vec![at.to_owned()];
    for host in paired {
        if !crate::readers::is_home_lease(host) && !hosts.iter().any(|kept| kept == host) {
            hosts.push(host.clone());
        }
    }
    hosts
}

/// What to do about what one look found.
fn decide(facts: &Facts, memory: &Memory, now: Instant) -> Vec<Step> {
    let mut steps = Vec::new();
    if facts.setup == Setup::Missing {
        return steps;
    }
    let repairing = moved_to(&facts.paired, facts.local.as_deref())
        .filter(|_| memory.next_repair.is_none_or(|next| now >= next));
    if let Some(at) = &repairing {
        steps.push(Step::Repair { at: at.clone() });
    }
    if facts.setup == Setup::Held {
        return steps;
    }
    if facts.helper == Helper::Stopped {
        steps.push(Step::Start {
            again: memory.seen_running,
        });
        return steps;
    }
    // A helper started by hand in a terminal belongs to whoever is watching
    // it there; it is never stopped from here. A pairing done again restarts
    // the helper itself.
    if facts.helper != Helper::Ours || repairing.is_some() {
        return steps;
    }
    let updated = matches!(
        (&facts.running, &facts.newest),
        (Some(running), Some(newest)) if !same_program(running, newest)
    );
    let reason = if updated {
        Some(Reason::Updated)
    } else if let Some(local) = facts
        .local
        .as_ref()
        .filter(|local| facts.paired.iter().any(|host| host == *local))
        .filter(|local| !facts.leaf.iter().any(|host| host == *local))
    {
        Some(Reason::Moved(local.clone()))
    } else if facts.leaf_newer {
        Some(Reason::Renewed)
    } else {
        None
    };
    if let Some(reason) = reason.filter(|reason| memory.restarted_for.as_ref() != Some(reason)) {
        steps.push(Step::Restart(reason));
    }
    steps
}

/// Whether two paths name one program, however they were spelt.
fn same_program(one: &Path, other: &Path) -> bool {
    let real = |path: &Path| fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
    real(one) == real(other)
}

/// "this Mac" on a Mac, where the window says it, and "this computer"
/// anywhere else.
fn this_computer() -> &'static str {
    if cfg!(target_os = "macos") {
        "this Mac"
    } else {
        "this computer"
    }
}

/// One thing said about what was done.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct Said {
    pub text: String,
    /// Something went wrong, rather than something was done.
    pub trouble: bool,
}

impl Said {
    fn done(text: String) -> Self {
        Self {
            text,
            trouble: false,
        }
    }

    fn trouble(text: String) -> Self {
        Self {
            text,
            trouble: true,
        }
    }
}

/// What is said after the reader was paired again.
fn repaired(at: &str) -> String {
    format!(
        "Updated the reader's pairing: {} is now at {at}.",
        this_computer()
    )
}

/// What is said after the helper was started again.
fn restarted(reason: Option<&Reason>) -> String {
    match reason {
        None => "Restarted the Sync helper: it had stopped.".to_owned(),
        Some(Reason::Updated) => "Restarted the Sync helper: Cobalt was updated.".to_owned(),
        Some(Reason::Moved(at)) => format!(
            "Restarted the Sync helper: {} is now at {at}.",
            this_computer()
        ),
        Some(Reason::Renewed) => {
            "Restarted the Sync helper: its certificate was renewed.".to_owned()
        }
    }
}

/// One look, and what was done about it.
fn look(memory: &mut Memory) -> Vec<Said> {
    let facts = Facts::here();
    let mut said = Vec::new();
    let mut trouble = Vec::new();
    for step in decide(&facts, memory, Instant::now()) {
        match step {
            Step::Repair { at } => match repair(&at, &facts) {
                Ok(true) => {
                    memory.next_repair = None;
                    said.push(Said::done(repaired(&at)));
                    if facts.helper == Helper::Ours && facts.setup == Setup::Kept {
                        if let Err(why) = restart() {
                            trouble.push(format!("The Sync helper did not start again: {why}"));
                        }
                    }
                }
                Ok(false) => memory.next_repair = Some(Instant::now() + REPAIR_EVERY),
                Err(why) => {
                    memory.next_repair = Some(Instant::now() + REPAIR_EVERY);
                    trouble.push(format!("The reader's pairing could not be updated: {why}"));
                }
            },
            Step::Start { again } => match start() {
                Ok(()) => {
                    if again {
                        said.push(Said::done(restarted(None)));
                    }
                }
                Err(why) => trouble.push(format!("The Sync helper did not start: {why}")),
            },
            Step::Restart(reason) => {
                let outcome = restart();
                memory.restarted_for = Some(reason.clone());
                match outcome {
                    Ok(()) => said.push(Said::done(restarted(Some(&reason)))),
                    Err(why) => trouble.push(format!("The Sync helper did not start again: {why}")),
                }
            }
        }
    }
    if super::listening() {
        memory.seen_running = true;
    }
    // Trouble that does not change is said once, and said again only after
    // it went away or became other trouble.
    let now_trouble = trouble.first().cloned();
    if now_trouble != memory.said_trouble {
        if let Some(text) = &now_trouble {
            said.push(Said::trouble(text.clone()));
        }
        memory.said_trouble = now_trouble;
    }
    said
}

/// Starts the helper through the installer's launcher, which runs the
/// selected release, as `kobo sidekick run` from a terminal would.
fn start() -> Result<(), String> {
    let kobo = std::env::current_exe()
        .and_then(fs::canonicalize)
        .map_or_else(
            |_| PathBuf::from("kobo"),
            |exe| crate::clip_install::lasting_command(&exe),
        );
    let output = Command::new(&kobo)
        .args(["sidekick", "run"])
        .stdin(Stdio::null())
        .output()
        .map_err(|error| format!("{} could not be run: {error}", kobo.display()))?;
    if output.status.success() {
        return Ok(());
    }
    let words = [&output.stderr, &output.stdout]
        .iter()
        .flat_map(|bytes| {
            String::from_utf8_lossy(bytes)
                .lines()
                .map(str::trim)
                .filter(|line| !line.is_empty())
                .map(|line| line.strip_prefix("kobo: ").unwrap_or(line).to_owned())
                .collect::<Vec<_>>()
        })
        .next()
        .unwrap_or_else(|| format!("kobo sidekick run ended with {}", output.status));
    Err(words)
}

/// Stops the helper `kobo sidekick run` started, and starts it again.
fn restart() -> Result<(), String> {
    if let Some(pid) = super::read_pid() {
        if super::listening() {
            super::halt(pid)?;
        }
    }
    start()
}

/// Pairs the reader again with this computer at `at`.
///
/// `Ok(false)` when the reader is not where it can be paired now: not
/// known, not found, or found only from another network, where the address
/// it would be given would be no use to it.
fn repair(at: &str, facts: &Facts) -> Result<bool, String> {
    let Some(reader) = paired_reader() else {
        return Ok(false);
    };
    // Found by its serial and held to its key, so the pairing goes to that
    // reader and to no other Kobo on the network.
    let Ok(answer) = crate::targets::look_now(&reader.nickname) else {
        return Ok(false);
    };
    let on_this_network = crate::connect::local_subnet()
        .is_some_and(|subnet| answer.address.starts_with(&format!("{subnet}.")));
    if !on_this_network {
        return Ok(false);
    }
    let written = repaired_hosts(&facts.paired, at);
    let mut certificate = written.clone();
    if let Some(tailnet) = crate::tailnet::detect(&crate::tailnet::Installed) {
        for host in tailnet.hosts() {
            if !certificate.contains(&host) {
                certificate.push(host);
            }
        }
    }
    let plan = crate::tailnet::Plan {
        certificate,
        written,
        named: None,
        reach: None,
    };
    let helper = super::locate()?;
    let minted = super::mint_planned(&helper, plan, Some(at), false)?;
    let pairing = super::Pairing::gather(&minted.computers)?;
    super::deliver(&answer.address, &pairing.roots, &pairing.apps)
        .map_err(|error| crate::console::display(&error).to_owned())?;
    let _ = kobo_stream::record_paired_hosts(&minted.computers);
    remember_paired_reader(&answer.address, Some(&reader.nickname));
    Ok(true)
}

/// Whether another keeper is at work, judged by the note it leaves at
/// every look. A note older than a few looks is one left by a keeper that
/// has gone.
fn another_is_keeping(me: u32) -> bool {
    let Ok(directory) = super::config() else {
        return false;
    };
    let Ok(text) = fs::read_to_string(directory.join(KEEPER_RECORD)) else {
        return false;
    };
    let mut fields = text.split_whitespace();
    let (Some(pid), Some(at)) = (
        fields.next().and_then(|pid| pid.parse::<u32>().ok()),
        fields.next().and_then(|at| at.parse::<u64>().ok()),
    ) else {
        return false;
    };
    pid != me && seconds_now().saturating_sub(at) < LOOK_EVERY.as_secs() * 3
}

/// Leaves the note that says this keeper is at work.
fn note_keeping(me: u32) {
    if let Ok(directory) = super::config() {
        let _ = fs::create_dir_all(&directory);
        let _ = fs::write(
            directory.join(KEEPER_RECORD),
            format!("{me} {}\n", seconds_now()),
        );
    }
}

fn seconds_now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |since| since.as_secs())
}

/// Keeps the helper and the pairing until `stopped` says to stop, saying
/// what it did to `say`. With `once`, it looks once.
///
/// A window and a terminal can both be keeping. Whichever looked last
/// leaves a note, and the other stands aside while the note is fresh, so
/// the helper is never started twice or the reader paired twice over.
pub(crate) fn keep_until(
    mut stopped: impl FnMut() -> bool,
    mut say: impl FnMut(&Said),
    once: bool,
) {
    let me = std::process::id();
    let mut memory = Memory::default();
    loop {
        if !another_is_keeping(me) {
            note_keeping(me);
            for said in look(&mut memory) {
                say(&said);
            }
            note_keeping(me);
        }
        if once {
            return;
        }
        let woken = Instant::now() + LOOK_EVERY;
        while Instant::now() < woken {
            if stopped() {
                return;
            }
            std::thread::sleep(Duration::from_secs(1));
        }
    }
}

/// `kobo sidekick keep`.
pub(crate) fn command(once: bool) {
    let mut any = false;
    keep_until(
        || false,
        |said| {
            any = true;
            println!("{}", said.text);
        },
        once,
    );
    if once && !any {
        println!("{}", summary(&Facts::here()));
    }
}

/// What `keep --once` says when it did nothing.
fn summary(facts: &Facts) -> String {
    if facts.setup == Setup::Missing {
        return "Sidekick is not set up on this computer, so there is nothing to keep. Run kobo \
                sidekick init first."
            .to_owned();
    }
    if facts.setup == Setup::Held {
        return "The helper was stopped with kobo sidekick stop, so it is left stopped. Run kobo \
                sidekick run to start it."
            .to_owned();
    }
    if let Some(at) = moved_to(&facts.paired, facts.local.as_deref()) {
        return format!(
            "The reader was given {}, and {} is now at {at}. It is paired again once it is \
             found on this network.",
            facts.paired.join(" and "),
            this_computer()
        );
    }
    if facts.helper == Helper::Stopped {
        "The Sync helper is not running.".to_owned()
    } else {
        "The Sync helper is running, and the reader's pairing names where this computer is."
            .to_owned()
    }
}

/// The last thing the keeper in this process said, numbered, for the
/// window to show once.
static HEARD: Mutex<Option<(u64, Said)>> = Mutex::new(None);

/// Keeps what the keeper said for the window.
pub(crate) fn heard(said: &Said) {
    if let Ok(mut heard) = HEARD.lock() {
        let number = heard.as_ref().map_or(1, |(number, _)| number + 1);
        *heard = Some((number, said.clone()));
    }
}

/// What the window is given: the last thing said and its number, or null.
#[must_use]
pub(crate) fn heard_json() -> serde_json::Value {
    HEARD.lock().ok().and_then(|heard| heard.clone()).map_or(
        serde_json::Value::Null,
        |(number, said)| {
            serde_json::json!({
                "id": number,
                "said": said.text,
                "trouble": said.trouble,
            })
        },
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn words(items: &[&str]) -> Vec<String> {
        items.iter().map(|item| (*item).to_owned()).collect()
    }

    fn kept(local: &str) -> Facts {
        Facts {
            setup: Setup::Kept,
            helper: Helper::Ours,
            running: Some(PathBuf::from("/opt/kobo/hosts/0.3.69/kobo-sidekickd")),
            newest: Some(PathBuf::from("/opt/kobo/hosts/0.3.69/kobo-sidekickd")),
            leaf: words(&["127.0.0.1", local, "studio.example.ts.net"]),
            local: Some(local.to_owned()),
            paired: words(&[local, "studio.example.ts.net"]),
            ..Facts::default()
        }
    }

    #[test]
    fn a_helper_that_is_running_where_the_reader_looks_is_left_alone() {
        let facts = kept("192.168.1.40");
        assert_eq!(
            decide(&facts, &Memory::default(), Instant::now()),
            Vec::new()
        );
    }

    #[test]
    fn nothing_is_kept_on_a_computer_where_sidekick_was_never_set_up() {
        let facts = Facts {
            setup: Setup::Missing,
            ..kept("192.168.1.40")
        };
        let stopped = Facts {
            helper: Helper::Stopped,
            ..facts
        };
        assert_eq!(
            decide(&stopped, &Memory::default(), Instant::now()),
            Vec::new()
        );
    }

    #[test]
    fn a_helper_that_is_not_running_is_started_and_said_to_have_been_only_if_it_had_been_seen() {
        let facts = Facts {
            helper: Helper::Stopped,
            ..kept("192.168.1.40")
        };
        assert_eq!(
            decide(&facts, &Memory::default(), Instant::now()),
            vec![Step::Start { again: false }]
        );
        let memory = Memory {
            seen_running: true,
            ..Memory::default()
        };
        assert_eq!(
            decide(&facts, &memory, Instant::now()),
            vec![Step::Start { again: true }]
        );
    }

    #[test]
    fn a_helper_the_owner_stopped_by_name_is_left_stopped() {
        let facts = Facts {
            helper: Helper::Stopped,
            setup: Setup::Held,
            ..kept("192.168.1.40")
        };
        assert_eq!(
            decide(&facts, &Memory::default(), Instant::now()),
            Vec::new()
        );
    }

    #[test]
    fn a_helper_run_by_hand_in_a_terminal_is_never_started_twice_or_stopped() {
        let facts = Facts {
            helper: Helper::Theirs,
            running: Some(PathBuf::from("/opt/kobo/hosts/0.3.68/kobo-sidekickd")),
            ..kept("192.168.1.40")
        };
        assert_eq!(
            decide(&facts, &Memory::default(), Instant::now()),
            Vec::new()
        );
    }

    #[test]
    fn a_helper_left_from_before_an_update_is_started_again_from_the_new_release_once() {
        let facts = Facts {
            running: Some(PathBuf::from("/opt/kobo/hosts/0.3.68/kobo-sidekickd")),
            ..kept("192.168.1.40")
        };
        assert_eq!(
            decide(&facts, &Memory::default(), Instant::now()),
            vec![Step::Restart(Reason::Updated)]
        );
        let memory = Memory {
            restarted_for: Some(Reason::Updated),
            ..Memory::default()
        };
        assert_eq!(decide(&facts, &memory, Instant::now()), Vec::new());
    }

    #[test]
    fn a_helper_whose_certificate_does_not_name_the_address_the_reader_dials_is_restarted() {
        let mut facts = kept("192.168.1.40");
        facts.leaf = words(&["127.0.0.1", "192.168.1.12", "studio.example.ts.net"]);
        assert_eq!(
            decide(&facts, &Memory::default(), Instant::now()),
            vec![Step::Restart(Reason::Moved("192.168.1.40".to_owned()))]
        );
        let renewed = Facts {
            leaf_newer: true,
            ..kept("192.168.1.40")
        };
        assert_eq!(
            decide(&renewed, &Memory::default(), Instant::now()),
            vec![Step::Restart(Reason::Renewed)]
        );
    }

    #[test]
    fn a_computer_that_moved_from_the_address_the_reader_was_given_pairs_it_again() {
        let mut facts = kept("192.168.1.40");
        facts.paired = words(&["192.168.1.12", "studio.example.ts.net"]);
        let now = Instant::now();
        assert_eq!(
            decide(&facts, &Memory::default(), now),
            vec![Step::Repair {
                at: "192.168.1.40".to_owned()
            }],
            "the pairing restarts the helper itself, so nothing else is asked for"
        );
        // A reader that was not found is looked for again after a while,
        // not every minute.
        let waiting = Memory {
            next_repair: Some(now + REPAIR_EVERY),
            ..Memory::default()
        };
        assert_eq!(decide(&facts, &waiting, now), Vec::new());
        assert_eq!(
            decide(&facts, &waiting, now + REPAIR_EVERY),
            vec![Step::Repair {
                at: "192.168.1.40".to_owned()
            }]
        );
    }

    #[test]
    fn a_reader_given_only_a_tailnet_name_is_never_paired_again() {
        assert_eq!(
            moved_to(&words(&["studio.example.ts.net"]), Some("192.168.1.40")),
            None
        );
        assert_eq!(moved_to(&words(&["100.67.5.89"]), Some("10.0.0.4")), None);
    }

    #[test]
    fn a_computer_reaching_out_through_its_tailnet_does_not_give_the_reader_that_address() {
        assert_eq!(
            moved_to(&words(&["192.168.1.12"]), Some("100.67.5.89")),
            None
        );
        assert_eq!(
            moved_to(&words(&["192.168.1.12"]), Some("192.168.1.40")).as_deref(),
            Some("192.168.1.40")
        );
        assert_eq!(
            moved_to(&words(&["192.168.1.40"]), Some("192.168.1.40")),
            None
        );
        assert_eq!(moved_to(&words(&["192.168.1.12"]), None), None);
    }

    #[test]
    fn pairing_again_gives_the_new_address_first_and_keeps_the_tailscale_name() {
        assert_eq!(
            repaired_hosts(
                &words(&["192.168.1.12", "studio.example.ts.net"]),
                "192.168.1.40"
            ),
            words(&["192.168.1.40", "studio.example.ts.net"])
        );
        assert_eq!(
            repaired_hosts(&words(&["192.168.1.12"]), "192.168.1.40"),
            words(&["192.168.1.40"])
        );
    }

    #[test]
    fn what_is_said_is_one_plain_line_of_fact() {
        let place = this_computer();
        assert_eq!(
            repaired("192.168.1.40"),
            format!("Updated the reader's pairing: {place} is now at 192.168.1.40.")
        );
        assert_eq!(
            restarted(None),
            "Restarted the Sync helper: it had stopped."
        );
        assert_eq!(
            restarted(Some(&Reason::Updated)),
            "Restarted the Sync helper: Cobalt was updated."
        );
        for line in [
            repaired("192.168.1.40"),
            restarted(None),
            restarted(Some(&Reason::Updated)),
            restarted(Some(&Reason::Moved("192.168.1.40".to_owned()))),
            restarted(Some(&Reason::Renewed)),
        ] {
            assert!(!line.contains('\n') && !line.contains('\u{2014}'), "{line}");
        }
    }

    #[test]
    fn the_window_is_given_the_last_thing_said_with_a_number_that_only_goes_up() {
        heard(&Said::done(
            "Restarted the Sync helper: it had stopped.".to_owned(),
        ));
        let first = heard_json();
        heard(&Said::trouble(
            "The Sync helper did not start: no helper.".to_owned(),
        ));
        let second = heard_json();
        assert!(second["id"].as_u64() > first["id"].as_u64());
        assert_eq!(second["said"], "The Sync helper did not start: no helper.");
        assert_eq!(second["trouble"], true);
    }
}
