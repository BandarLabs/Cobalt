//! Finds what keeps Cobalt from starting, and puts back what it safely can.
//!
//! An owner who opens the menu and finds no Cobalt in it should not need a
//! terminal and a guess. On 2 December 2026 a reader lost its menu because
//! Cobalt was started inside NickelMenu's start window, and the only cure was
//! a rename over SSH. That rename, a missing menu entry and a launch script
//! that is missing or not the one releases expect are all things this can
//! put right. An update that stopped partway, or program files that are
//! incomplete, are reported with what fixes them, because the next start or
//! `kobo setup` already does that better than a second mechanism would.
//!
//! It looks first, says what it found in plain words and exactly what it
//! would change, asks, copies the owner's data to this computer, and only
//! then changes anything. Nothing it changes is inside the owner folders.

use std::fs;
use std::path::Path;

use crate::{backup, bootstrap, menu, setup};

/// The usage, with each choice explained.
pub const USAGE: &str = concat!(
    "usage: kobo repair [--device IP | --reader NAME | --volume PATH] [--dry-run] [--yes]\n",
    "                   [--non-interactive]\n",
    "\n",
    "Checks why Cobalt might not start from the reader's menu and fixes what it\n",
    "safely can. It says what it found and what it would change, asks first, and\n",
    "backs up your Cobalt data to this computer before changing anything. It\n",
    "never changes your apps' data.\n",
    "\n",
    "It can fix: NickelMenu having switched itself off (over Wi-Fi only), the\n",
    "Cobalt menu entry going missing, and the launch script the menu starts\n",
    "being missing or changed. It reports, and says how to fix: an update that\n",
    "stopped partway, incomplete program files, and NickelMenu not installed.\n",
    "\n",
    "  --volume PATH      A reader plugged in over USB, mounted at PATH\n",
    "  --device IP        A reader on Wi-Fi at this address, over SSH\n",
    "  --reader NAME      A reader saved on this computer, over SSH\n",
    "  --dry-run          Say what it found and would change, and change nothing\n",
    "  --yes              Answer yes to the question before changing anything\n",
    "  --non-interactive  Never ask; fail where a question would be needed\n",
    "\n",
    "With no reader named, it uses the one plugged in over USB, and otherwise the\n",
    "reader kobo setup saved."
);

/// Where the firmware keeps NickelMenu's library.
const PLUGINS: &str = "/usr/local/Kobo/imageformats";

/// How long after Nickel starts NickelMenu may still be holding its library
/// under the failsafe name. The same bound the session waits out before
/// stopping Nickel.
const NICKEL_MENU_WINDOW_SECONDS: f64 = 60.0;

/// What NickelMenu's library is called right now, seen over SSH.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Library {
    Loaded,
    Failsafe,
    Absent,
}

/// The state of the launch script the menu entry starts.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Script {
    Expected,
    Missing,
    Changed,
}

/// Everything repair looks at, gathered over USB or SSH.
#[allow(
    clippy::struct_excessive_bools,
    reason = "each flag is a separate fact read off the reader, not a state machine"
)]
#[derive(Clone, Debug, PartialEq)]
pub struct Probe {
    /// NickelMenu's library, when it can be seen: only over SSH, because USB
    /// shows the book partition and the library is on the system one.
    pub library: Option<Library>,
    /// How long Nickel has been running, when it is.
    pub nickel_age: Option<f64>,
    /// Whether NickelMenu's own marker is on the book partition.
    pub plugin_marker: bool,
    /// Whether that marker predates the last firmware update.
    pub marker_stale: bool,
    pub entry: bool,
    pub script: Script,
    pub current_exists: bool,
    pub current_complete: bool,
    pub previous_complete: bool,
    pub staging_complete: bool,
}

/// One thing found, in the order they matter.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Finding {
    NotInstalled,
    UpdateInterrupted,
    ProgramIncomplete,
    NickelMenuOff,
    NickelMenuStarting,
    NickelMenuAbsent,
    NickelMenuMaybeRemoved,
    EntryMissing,
    ScriptMissing,
    ScriptChanged,
}

impl Finding {
    /// A name for the finding that does not change with its wording, for the
    /// window, which says some of these in its own words: where the sentence
    /// here names a `kobo` command, the window points at its own button.
    #[must_use]
    pub fn kind(self) -> &'static str {
        match self {
            Self::NotInstalled => "not-installed",
            Self::UpdateInterrupted => "update-interrupted",
            Self::ProgramIncomplete => "program-incomplete",
            Self::NickelMenuOff => "nickelmenu-off",
            Self::NickelMenuStarting => "nickelmenu-starting",
            Self::NickelMenuAbsent => "nickelmenu-absent",
            Self::NickelMenuMaybeRemoved => "nickelmenu-maybe-removed",
            Self::EntryMissing => "entry-missing",
            Self::ScriptMissing => "script-missing",
            Self::ScriptChanged => "script-changed",
        }
    }

    /// What was found, as a sentence for the owner.
    #[must_use]
    pub fn describe(self) -> &'static str {
        match self {
            Self::NotInstalled => "Cobalt is not installed on this reader. kobo setup installs it.",
            Self::UpdateInterrupted => {
                "An update stopped partway. The next time Cobalt starts from the menu, it \
                 finishes the update or goes back to the version before."
            }
            Self::ProgramIncomplete => {
                "Some of Cobalt's program files are missing. Installing Cobalt again puts \
                 them back and keeps your apps and their data."
            }
            Self::NickelMenuOff => {
                "NickelMenu has switched itself off, so the Cobalt menu entry is hidden."
            }
            Self::NickelMenuStarting => {
                "NickelMenu is still starting after a restart. Check again in a minute."
            }
            Self::NickelMenuAbsent => {
                "NickelMenu is not installed, so there is no menu to start Cobalt from. \
                 kobo setup --menu installs it."
            }
            Self::NickelMenuMaybeRemoved => {
                "NickelMenu may have been removed by a firmware update. If Cobalt is not in \
                 the menu after a restart, kobo setup --menu installs it again."
            }
            Self::EntryMissing => "The Cobalt entry in NickelMenu's folder is missing.",
            Self::ScriptMissing => "The launch script the menu entry starts is missing.",
            Self::ScriptChanged => {
                "The launch script the menu entry starts is not the one Cobalt ships."
            }
        }
    }

    /// What repair would do about it, phrased as a plan step, or `None` when
    /// it is not repair's to change.
    #[must_use]
    pub fn fix(self) -> Option<&'static str> {
        match self {
            Self::NickelMenuOff => Some(
                "would give NickelMenu's library its own name back; restarting the reader \
                 then brings the menu back",
            ),
            Self::EntryMissing => Some("would write the Cobalt menu entry to .adds/nm/cobalt"),
            Self::ScriptMissing | Self::ScriptChanged => Some(
                "would put the launch script at .adds/cobalt-launch.sh back as Cobalt ships it",
            ),
            _ => None,
        }
    }
}

/// What the probe means, most important first.
///
/// Pure, so every combination can be tested without a reader. A reader with
/// no Cobalt at all has nothing else worth saying about it.
#[must_use]
pub fn findings(probe: &Probe) -> Vec<Finding> {
    let mut found = Vec::new();
    let candidate = probe.previous_complete || probe.staging_complete;
    if !probe.current_complete {
        if candidate {
            found.push(Finding::UpdateInterrupted);
        } else if probe.current_exists {
            found.push(Finding::ProgramIncomplete);
        } else {
            return vec![Finding::NotInstalled];
        }
    }
    match probe.library {
        Some(Library::Failsafe) => {
            // Inside the window NickelMenu will rename it back by itself.
            // Past it, or with Nickel stopped, the rename is not coming.
            let starting = probe
                .nickel_age
                .is_some_and(|age| age < NICKEL_MENU_WINDOW_SECONDS);
            found.push(if starting {
                Finding::NickelMenuStarting
            } else {
                Finding::NickelMenuOff
            });
        }
        Some(Library::Loaded) => {}
        Some(Library::Absent) => found.push(Finding::NickelMenuAbsent),
        // Over USB only the marker on the book partition shows.
        None => {
            if !probe.plugin_marker {
                found.push(Finding::NickelMenuAbsent);
            } else if probe.marker_stale {
                found.push(Finding::NickelMenuMaybeRemoved);
            }
        }
    }
    // The menu entry and the launch script only start a release, so with no
    // complete one to start they are not missing, they are gone with it. A
    // removal from the browser takes the program, the entry and the script
    // and leaves the owner's folders where they were, and putting the entry
    // back then would give the owner a menu item that cannot start anything.
    // Installing again writes both, as the incomplete program's line says.
    if !probe.current_complete && !candidate {
        return found;
    }
    if !probe.entry {
        found.push(Finding::EntryMissing);
    }
    match probe.script {
        Script::Expected => {}
        Script::Missing => found.push(Finding::ScriptMissing),
        Script::Changed => found.push(Finding::ScriptChanged),
    }
    found
}

/// The line the Cobalt menu entry is recognised by.
fn entry_line() -> String {
    menu::config(setup::INSTALL_FOLDER)
        .lines()
        .find(|line| line.starts_with("menu_item"))
        .unwrap_or_default()
        .to_owned()
}

fn complete(release: &Path) -> bool {
    let file = |name: &str| {
        fs::symlink_metadata(release.join(name)).is_ok_and(|meta| meta.file_type().is_file())
    };
    file("start.sh") && file("bin/kobod") && file("bin/kobo-launcher")
}

/// Looks at a reader plugged in over USB.
#[must_use]
pub fn probe_volume(volume: &Path) -> Probe {
    let adds = volume.join(".adds");
    let entry = fs::read_to_string(volume.join(menu::CONFIG))
        .is_ok_and(|text| text.lines().any(|line| line.trim() == entry_line()));
    let script = match fs::read(volume.join(bootstrap::RELATIVE_PATH)) {
        Ok(bytes) if bytes == bootstrap::content().as_bytes() => Script::Expected,
        Ok(_) => Script::Changed,
        Err(_) => Script::Missing,
    };
    Probe {
        library: None,
        nickel_age: None,
        plugin_marker: menu::installed(volume),
        marker_stale: menu::marker_stale(volume),
        entry,
        script,
        current_exists: adds.join("cobalt").exists(),
        current_complete: complete(&adds.join("cobalt")),
        previous_complete: complete(&adds.join("cobalt.prev")),
        staging_complete: complete(&adds.join("cobalt.next")),
    }
}

/// The script that reads a reader's state over SSH, one `key=value` line
/// each. Read-only.
fn probe_script() -> String {
    format!(
        "A=/mnt/onboard/.adds\n\
         P={PLUGINS}\n\
         library=absent\n\
         [ -f \"$P/libnm.so.failsafe\" ] && library=failsafe\n\
         [ -f \"$P/libnm.so\" ] && library=loaded\n\
         echo \"library=$library\"\n\
         pid=$(pidof nickel 2>/dev/null | cut -d' ' -f1)\n\
         if [ -n \"$pid\" ]; then\n\
         \x20 echo \"nickel_start=$(cut -d')' -f2- /proc/$pid/stat | awk '{{print $20}}')\"\n\
         \x20 echo \"uptime=$(cut -d' ' -f1 /proc/uptime)\"\n\
         fi\n\
         [ -e \"$A/nm/doc\" ] && echo marker=1\n\
         grep -qxF '{}' \"$A/nm/cobalt\" 2>/dev/null && echo entry=1\n\
         if [ -f \"$A/cobalt-launch.sh\" ]; then echo \"script=$(sha256sum \"$A/cobalt-launch.sh\" | cut -c1-64)\"; fi\n\
         [ -e \"$A/cobalt\" ] && echo current_exists=1\n\
         for tree in cobalt cobalt.prev cobalt.next; do\n\
         \x20 d=\"$A/$tree\"\n\
         \x20 [ -f \"$d/start.sh\" ] && [ -f \"$d/bin/kobod\" ] && [ -f \"$d/bin/kobo-launcher\" ] && echo \"complete=$tree\"\n\
         done\n\
         exit 0\n",
        entry_line()
    )
}

/// Reads [`probe_script`]'s answer.
#[must_use]
pub fn parse_probe(text: &str) -> Probe {
    let value = |key: &str| {
        text.lines()
            .find_map(|line| line.strip_prefix(key)?.strip_prefix('='))
            .map(str::trim)
    };
    let complete = |tree: &str| {
        text.lines()
            .any(|line| line.trim() == format!("complete={tree}"))
    };
    let library = match value("library") {
        Some("loaded") => Library::Loaded,
        Some("failsafe") => Library::Failsafe,
        _ => Library::Absent,
    };
    let started: Option<f64> = value("nickel_start").and_then(|ticks| ticks.parse().ok());
    let uptime: Option<f64> = value("uptime").and_then(|seconds| seconds.parse().ok());
    let nickel_age = started
        .zip(uptime)
        .map(|(ticks, up)| (up - ticks / 100.0).max(0.0));
    let script = match value("script") {
        None => Script::Missing,
        Some(digest) if digest == crate::sha256::hex_digest(bootstrap::content().as_bytes()) => {
            Script::Expected
        }
        Some(_) => Script::Changed,
    };
    Probe {
        library: Some(library),
        nickel_age,
        plugin_marker: value("marker").is_some(),
        marker_stale: false,
        entry: value("entry").is_some(),
        script,
        current_exists: value("current_exists").is_some(),
        current_complete: complete("cobalt"),
        previous_complete: complete("cobalt.prev"),
        staging_complete: complete("cobalt.next"),
    }
}

/// The steps a repair would take, as plan lines, with the backup first when
/// there is anything to back up and anything to change.
#[must_use]
pub fn plan_lines(found: &[Finding], backup_to: Option<&Path>) -> Vec<String> {
    let mut fixes: Vec<String> = Vec::new();
    for finding in found {
        if let Some(fix) = finding.fix() {
            if !fixes.iter().any(|line| line == fix) {
                fixes.push(fix.to_owned());
            }
        }
    }
    if fixes.is_empty() {
        return fixes;
    }
    if let Some(folder) = backup_to {
        fixes.insert(0, backup_line(folder));
    }
    fixes
}

/// The plan line for the backup taken before a change.
#[must_use]
pub fn backup_line(folder: &Path) -> String {
    format!(
        "would copy your Cobalt data to this computer first, into {}",
        folder.display()
    )
}

/// Puts back what [`findings`] found, on a reader plugged in over USB.
fn apply_volume(volume: &Path, found: &[Finding]) -> Result<Vec<String>, String> {
    let mut done = Vec::new();
    if found.contains(&Finding::ScriptMissing) || found.contains(&Finding::ScriptChanged) {
        bootstrap::install(volume)?;
        done.push("launch script put back".to_owned());
    }
    if found.contains(&Finding::EntryMissing) {
        menu::install(volume, None, setup::INSTALL_FOLDER, false)?;
        done.push(format!("Cobalt menu entry written to {}", menu::CONFIG));
    }
    Ok(done)
}

/// The script that makes the changes over SSH. Each change is checked as it
/// is made and none touches an owner folder.
fn apply_script(found: &[Finding]) -> Result<String, String> {
    const END: &str = "COBALT_REPAIR_END";
    let mut script = String::from("set -e\nA=/mnt/onboard/.adds\n");
    if found.contains(&Finding::NickelMenuOff) {
        script.push_str(&format!(
            "if [ -f {PLUGINS}/libnm.so.failsafe ] && [ ! -e {PLUGINS}/libnm.so ]; then\n\
             \x20 mv {PLUGINS}/libnm.so.failsafe {PLUGINS}/libnm.so\n\
             \x20 echo 'done: NickelMenu library renamed back'\n\
             fi\n"
        ));
    }
    let mut heredoc = |path: &str, content: &str, mode: &str| -> Result<(), String> {
        if content.lines().any(|line| line == END) {
            return Err("the content to write holds the script's own end marker".into());
        }
        let digest = crate::sha256::hex_digest(content.as_bytes());
        script.push_str(&format!(
            "mkdir -p \"$(dirname \"{path}\")\"\n\
             cat > \"{path}.repair\" <<'{END}'\n{content}{newline}{END}\n\
             chmod {mode} \"{path}.repair\"\n\
             [ \"$(sha256sum \"{path}.repair\" | cut -c1-64)\" = {digest} ] || {{ rm -f \"{path}.repair\"; echo 'failed: {path} did not verify' >&2; exit 5; }}\n\
             mv \"{path}.repair\" \"{path}\"\n\
             echo 'done: {path}'\n",
            newline = if content.ends_with('\n') { "" } else { "\n" },
        ));
        Ok(())
    };
    if found.contains(&Finding::ScriptMissing) || found.contains(&Finding::ScriptChanged) {
        heredoc(bootstrap::DEVICE_PATH, bootstrap::content(), "755")?;
    }
    if found.contains(&Finding::EntryMissing) {
        heredoc(
            "/mnt/onboard/.adds/nm/cobalt",
            &menu::config(setup::INSTALL_FOLDER),
            "644",
        )?;
    }
    script.push_str("sync\n");
    Ok(script)
}

/// Where a repair runs.
enum Where {
    Volume(setup::Mounted),
    Remote { address: String, serial: String },
}

/// `kobo repair`.
///
/// # Errors
///
/// For a command line it cannot read, a reader it cannot reach, a backup
/// that failed, or a change that did not take.
#[allow(clippy::too_many_lines)]
pub fn command(arguments: &[String]) -> Result<(), String> {
    if crate::wants_help(arguments) {
        return crate::print_command_help(USAGE);
    }
    let (target, rest) = crate::targets::TargetArgs::parse(arguments)?;
    let mut volume = None;
    let mut dry_run = false;
    let mut yes = false;
    let mut non_interactive = false;
    let mut words = rest.iter();
    while let Some(word) = words.next() {
        match word.as_str() {
            "--volume" if volume.is_none() => {
                volume =
                    Some(std::path::PathBuf::from(words.next().ok_or_else(|| {
                        crate::console::usage("--volume takes a path")
                    })?));
            }
            "--dry-run" => dry_run = true,
            "--yes" => yes = true,
            "--non-interactive" => non_interactive = true,
            _ => return Err(crate::console::usage(USAGE)),
        }
    }
    if non_interactive && !yes && !dry_run {
        return Err(crate::console::usage(
            "--non-interactive requires --yes for any change",
        ));
    }
    let place = match backup::reader_source(&target, volume.as_deref())? {
        backup::Source::Volume(reader) => Where::Volume(reader),
        backup::Source::Remote { address, serial } => Where::Remote { address, serial },
    };
    let (probe, serial, described) = match &place {
        Where::Volume(reader) => (
            probe_volume(&reader.volume),
            reader.serial.clone(),
            format!("the reader at {}", reader.volume.display()),
        ),
        Where::Remote { address, serial } => {
            let output = crate::run_remote_shell(
                &format!("root@{address}"),
                &probe_script(),
                PROBE_TIMEOUT,
            )?;
            if !output.status.success() {
                return Err(format!(
                    "the reader at {address} could not be checked: {}",
                    match String::from_utf8_lossy(&output.stderr).trim() {
                        "" => format!("the check stopped with {}", output.status),
                        said => said.to_owned(),
                    }
                ));
            }
            (
                parse_probe(&String::from_utf8_lossy(&output.stdout)),
                serial.clone(),
                format!("the reader at {address}"),
            )
        }
    };
    let found = findings(&probe);
    println!("Checked {described}.");
    if found.is_empty() {
        println!("Found nothing to repair. Cobalt should start from the reader's menu.");
        return Ok(());
    }
    println!("Found:");
    for finding in &found {
        println!("  · {}", finding.describe());
    }
    let has_data = match &place {
        Where::Volume(reader) => backup::volume_has_owner_data(&reader.volume),
        Where::Remote { .. } => probe.current_exists,
    };
    let folder = backup::destination(&backup::root()?, &serial, backup::now());
    let plan = plan_lines(&found, has_data.then_some(folder.as_path()));
    if plan.is_empty() {
        println!("\nNothing here is for repair to change. The lines above say what puts it right.");
        return Ok(());
    }
    println!("\nRepair {}:", if dry_run { "would" } else { "will" });
    for (index, line) in plan.iter().enumerate() {
        println!("  {}. {}", index + 1, crate::plan_step(line));
    }
    if dry_run {
        return Ok(());
    }
    if !yes {
        if non_interactive {
            return Err(crate::console::usage(
                "noninteractive repair was not explicitly confirmed with --yes",
            ));
        }
        if !crate::ask_on_terminal()? {
            println!("Declined; nothing was changed.");
            return Ok(());
        }
    }
    if has_data {
        let copied = match &place {
            Where::Volume(reader) => backup::from_volume(&reader.volume, &folder),
            Where::Remote { address, .. } => backup::over_ssh(&format!("root@{address}"), &folder),
        }
        .map_err(|error| format!("The backup did not complete, so nothing was changed: {error}"))?;
        println!("{}", copied.describe());
    }
    match &place {
        Where::Volume(reader) => {
            for done in apply_volume(&reader.volume, &found)? {
                println!("  · {done}");
            }
        }
        Where::Remote { address, .. } => {
            let output = crate::run_remote_shell(
                &format!("root@{address}"),
                &apply_script(&found)?,
                PROBE_TIMEOUT,
            )?;
            for line in String::from_utf8_lossy(&output.stdout).lines() {
                if let Some(done) = line.strip_prefix("done: ") {
                    println!("  · {done}");
                }
            }
            if !output.status.success() {
                return Err(format!(
                    "the reader did not take every change: {}",
                    String::from_utf8_lossy(&output.stderr).trim()
                ));
            }
        }
    }
    if found.contains(&Finding::NickelMenuOff) {
        println!("Restart the reader to bring NickelMenu and the Cobalt entry back.");
    }
    println!("Repaired.");
    Ok(())
}

/// How long a check or a set of changes over SSH may take.
const PROBE_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(60);

#[cfg(test)]
mod tests {
    use super::{
        apply_script, apply_volume, findings, parse_probe, plan_lines, probe_volume, Finding,
        Library, Probe, Script,
    };
    use std::fs;
    use std::path::Path;

    fn healthy() -> Probe {
        Probe {
            library: Some(Library::Loaded),
            nickel_age: Some(400.0),
            plugin_marker: true,
            marker_stale: false,
            entry: true,
            script: Script::Expected,
            current_exists: true,
            current_complete: true,
            previous_complete: true,
            staging_complete: false,
        }
    }

    /// The probe's last line is a test that fails whenever `cobalt.next` is
    /// absent, which is nearly always. Its exit status must still say the
    /// probe ran, or a healthy reader reads as one that could not be checked.
    #[cfg(unix)]
    #[test]
    fn the_probe_succeeds_on_a_reader_with_nothing_on_it() {
        let output = std::process::Command::new("sh")
            .arg("-c")
            .arg(super::probe_script())
            .output()
            .expect("sh runs");
        assert!(output.status.success(), "{output:?}");
        let text = String::from_utf8_lossy(&output.stdout);
        assert!(text.contains("library=absent"), "{text}");
        assert_eq!(parse_probe(&text).library, Some(Library::Absent));
    }
    #[test]
    fn a_healthy_reader_has_nothing_to_repair() {
        assert!(findings(&healthy()).is_empty());
    }

    #[test]
    fn a_failsafe_library_past_the_window_is_a_menu_that_switched_itself_off() {
        let mut probe = healthy();
        probe.library = Some(Library::Failsafe);
        probe.nickel_age = Some(300.0);
        assert_eq!(findings(&probe), vec![Finding::NickelMenuOff]);
        // With Nickel stopped, Cobalt is running and the rename is not coming.
        probe.nickel_age = None;
        assert_eq!(findings(&probe), vec![Finding::NickelMenuOff]);
    }

    #[test]
    fn a_failsafe_library_inside_the_window_is_only_still_starting() {
        let mut probe = healthy();
        probe.library = Some(Library::Failsafe);
        probe.nickel_age = Some(12.0);
        assert_eq!(findings(&probe), vec![Finding::NickelMenuStarting]);
        assert!(plan_lines(&findings(&probe), None).is_empty());
    }

    #[test]
    fn an_interrupted_update_is_reported_and_left_to_the_next_start() {
        let mut probe = healthy();
        probe.current_complete = false;
        assert_eq!(findings(&probe), vec![Finding::UpdateInterrupted]);
        assert!(plan_lines(&findings(&probe), Some(Path::new("/b"))).is_empty());
    }

    #[test]
    fn a_reader_without_cobalt_says_only_that() {
        let mut probe = healthy();
        probe.current_exists = false;
        probe.current_complete = false;
        probe.previous_complete = false;
        probe.entry = false;
        assert_eq!(findings(&probe), vec![Finding::NotInstalled]);
    }

    #[test]
    fn over_usb_a_missing_or_stale_marker_is_what_says_nickel_menu_may_be_gone() {
        let mut probe = healthy();
        probe.library = None;
        probe.plugin_marker = false;
        assert_eq!(findings(&probe), vec![Finding::NickelMenuAbsent]);
        probe.plugin_marker = true;
        probe.marker_stale = true;
        assert_eq!(findings(&probe), vec![Finding::NickelMenuMaybeRemoved]);
    }

    #[test]
    fn the_plan_backs_up_first_and_names_each_change_once() {
        let found = [
            Finding::ScriptMissing,
            Finding::ScriptChanged,
            Finding::EntryMissing,
        ];
        let plan = plan_lines(&found, Some(Path::new("/b/N418/x")));
        assert_eq!(plan.len(), 3);
        assert!(plan[0].starts_with("would copy your Cobalt data to this computer first"));
        assert!(plan[1].contains("launch script"));
        assert!(plan[2].contains(".adds/nm/cobalt"));
    }

    #[test]
    fn a_probe_over_ssh_reads_every_answer() {
        let digest = crate::sha256::hex_digest(crate::bootstrap::content().as_bytes());
        let text = format!(
            "library=failsafe\nnickel_start=1000\nuptime=40.5\nmarker=1\nentry=1\n\
             script={digest}\ncurrent_exists=1\ncomplete=cobalt\ncomplete=cobalt.prev\n"
        );
        let probe = parse_probe(&text);
        assert_eq!(probe.library, Some(Library::Failsafe));
        assert_eq!(probe.nickel_age, Some(30.5));
        assert!(probe.entry && probe.plugin_marker && probe.current_complete);
        assert!(probe.previous_complete && !probe.staging_complete);
        assert_eq!(probe.script, Script::Expected);
        assert_eq!(parse_probe("library=loaded\n").script, Script::Missing);
        assert_eq!(parse_probe("script=00\n").script, Script::Changed);
    }

    #[test]
    fn the_changes_over_ssh_touch_only_the_menu_the_script_and_the_library() {
        let script = apply_script(&[
            Finding::NickelMenuOff,
            Finding::ScriptChanged,
            Finding::EntryMissing,
        ])
        .expect("script");
        assert!(script.contains("mv /usr/local/Kobo/imageformats/libnm.so.failsafe"));
        assert!(script.contains("/mnt/onboard/.adds/cobalt-launch.sh.repair"));
        assert!(script.contains("/mnt/onboard/.adds/nm/cobalt.repair"));
        for owner in crate::setup::OWNER_FOLDERS {
            assert!(
                !script.contains(&format!("cobalt/{owner}")),
                "the repair script must not touch {owner}"
            );
        }
    }

    #[test]
    fn over_usb_a_missing_entry_and_script_are_put_back_and_then_found_healthy() {
        let volume = std::env::temp_dir().join(format!("kobo-repair-usb-{}", std::process::id()));
        let _ = fs::remove_dir_all(&volume);
        for tree in ["cobalt", "cobalt.prev"] {
            let release = volume.join(".adds").join(tree);
            fs::create_dir_all(release.join("bin")).expect("bin");
            for file in ["start.sh", "bin/kobod", "bin/kobo-launcher"] {
                fs::write(release.join(file), b"x").expect("file");
            }
        }
        fs::create_dir_all(volume.join(".adds/cobalt/apps/feeds")).expect("apps");
        fs::write(volume.join(".adds/cobalt/apps/feeds/state"), b"mine").expect("state");
        fs::create_dir_all(volume.join(".adds/nm")).expect("nm");
        fs::write(volume.join(".adds/nm/doc"), b"").expect("marker");
        let found = findings(&probe_volume(&volume));
        assert_eq!(found, vec![Finding::EntryMissing, Finding::ScriptMissing]);
        apply_volume(&volume, &found).expect("repaired");
        assert!(findings(&probe_volume(&volume)).is_empty());
        assert_eq!(
            fs::read(volume.join(".adds/cobalt/apps/feeds/state")).expect("state"),
            b"mine"
        );
        let _ = fs::remove_dir_all(volume);
    }

    /// What a removal from the browser leaves: the owner's folders in
    /// `.adds/cobalt`, and no program, menu entry or launch script.
    fn removed_from_the_browser(name: &str) -> std::path::PathBuf {
        let volume =
            std::env::temp_dir().join(format!("kobo-repair-removed-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&volume);
        fs::create_dir_all(volume.join(".adds/cobalt/apps/feeds")).expect("apps");
        fs::write(volume.join(".adds/cobalt/apps/feeds/state"), b"mine").expect("state");
        fs::create_dir_all(volume.join(".adds/nm")).expect("nm");
        fs::write(volume.join(".adds/nm/doc"), b"").expect("marker");
        volume
    }

    #[test]
    fn after_cobalt_was_removed_repair_puts_back_no_menu_entry_or_launch_script() {
        let volume = removed_from_the_browser("usb");
        let found = findings(&probe_volume(&volume));
        assert_eq!(found, vec![Finding::ProgramIncomplete]);
        assert!(plan_lines(&found, Some(Path::new("/b"))).is_empty());
        apply_volume(&volume, &found).expect("nothing to apply");
        assert!(!volume.join(crate::menu::CONFIG).exists());
        assert!(!volume.join(crate::bootstrap::RELATIVE_PATH).exists());
        let _ = fs::remove_dir_all(volume);
    }

    #[test]
    fn after_cobalt_was_removed_repair_over_ssh_plans_no_change_either() {
        let probe = parse_probe("library=loaded\nmarker=1\ncurrent_exists=1\n");
        let found = findings(&probe);
        assert_eq!(found, vec![Finding::ProgramIncomplete]);
        assert!(plan_lines(&found, Some(Path::new("/b"))).is_empty());
    }

    #[test]
    fn after_kobo_setup_undo_repair_finds_cobalt_not_installed_and_changes_nothing() {
        let volume = removed_from_the_browser("undo");
        let release = volume.join(".adds/cobalt");
        fs::create_dir_all(release.join("bin")).expect("bin");
        for file in ["start.sh", "bin/kobod", "bin/kobo-launcher", "VERSION"] {
            fs::write(release.join(file), b"x").expect("file");
        }
        crate::setup::remove_payload(&volume).expect("removed");
        let found = findings(&probe_volume(&volume));
        assert_eq!(found, vec![Finding::NotInstalled]);
        assert!(plan_lines(&found, Some(Path::new("/b"))).is_empty());
        let _ = fs::remove_dir_all(volume);
    }

    #[test]
    fn an_older_complete_release_is_still_one_the_menu_can_start() {
        let mut probe = healthy();
        probe.current_complete = false;
        probe.entry = false;
        probe.script = Script::Missing;
        assert_eq!(
            findings(&probe),
            vec![
                Finding::UpdateInterrupted,
                Finding::EntryMissing,
                Finding::ScriptMissing
            ]
        );
    }

    #[test]
    fn every_finding_has_its_own_kind_for_the_window() {
        let all = [
            Finding::NotInstalled,
            Finding::UpdateInterrupted,
            Finding::ProgramIncomplete,
            Finding::NickelMenuOff,
            Finding::NickelMenuStarting,
            Finding::NickelMenuAbsent,
            Finding::NickelMenuMaybeRemoved,
            Finding::EntryMissing,
            Finding::ScriptMissing,
            Finding::ScriptChanged,
        ];
        let kinds: std::collections::BTreeSet<_> =
            all.iter().map(|finding| finding.kind()).collect();
        assert_eq!(kinds.len(), all.len());
    }
}
