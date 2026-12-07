//! Wi-Fi control through the firmware's running `wpa_supplicant`.
//!
//! This module never starts a second supplicant. Nickel and Cobalt would then
//! be two owners of one interface, an arrangement already proven unsafe on the
//! Clara BW. The backend exists whenever the firmware's `wpa_cli` does, and
//! the interface is resolved on every exchange rather than at open. A radio
//! whose driver the stock reader had not loaded when the session began, or
//! that comes back under another name, is then usable as soon as it appears,
//! instead of the session reporting Wi-Fi unsupported until the next one.
//! Missing or ambiguous interfaces are refused per request, never guessed.
//! All operations go through the existing firmware owner.

use kobo_protocol::{DeviceError, DeviceResult, WifiNetwork, MAX_RADIO_DEVICES};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;

/// How long one `wpa_cli` exchange may take before it counts as hung.
///
/// Requests are answered on the session loop, so this is also the longest a
/// stuck supplicant can freeze touch and drawing per command. A healthy reply
/// arrives in milliseconds.
const COMMAND_TIMEOUT: Duration = Duration::from_secs(3);

/// Where the firmware might keep `wpa_cli`. The Clara BW puts it in `/bin`;
/// the conventional places are checked too, because this list costs one
/// `stat` each and being wrong about it makes Wi-Fi report itself missing on
/// a reader that has it.
const WPA_TOOLS: [&str; 4] = [
    "/bin/wpa_cli",
    "/sbin/wpa_cli",
    "/usr/sbin/wpa_cli",
    "/usr/bin/wpa_cli",
];

#[derive(Clone, Debug)]
pub struct Wifi {
    wpa_cli: PathBuf,
}

impl Wifi {
    #[must_use]
    pub fn open() -> Option<Self> {
        WPA_TOOLS
            .into_iter()
            .map(Path::new)
            .find(|path| path.is_file())
            .map(|path| Self {
                wpa_cli: path.to_path_buf(),
            })
    }

    /// The radio's interface as it is now.
    ///
    /// `NotFound` rather than `Backend` when there is none, because that is a
    /// radio the stock reader has not brought up, not a supplicant that failed.
    fn link() -> Result<String, DeviceError> {
        discover_link(Path::new("/sys/class/net")).ok_or(DeviceError::NotFound)
    }

    #[must_use]
    pub fn state(&self) -> DeviceResult {
        // No interface is a radio that is off as far as anyone here can tell,
        // not a missing feature: reporting it as unavailable would tell
        // Settings to stop asking, and the radio can appear a moment later.
        let Ok(link) = Self::link() else {
            return DeviceResult::Wifi {
                available: true,
                enabled: false,
                connected_ssid: None,
                networks: Vec::new(),
            };
        };
        let status = match self.command(["status"]) {
            Ok(status) => status,
            Err(error) => return DeviceResult::Failed(error),
        };
        let completed = value(&status, "wpa_state").is_some_and(|state| state == "COMPLETED");
        DeviceResult::Wifi {
            available: true,
            enabled: interface_enabled(&link),
            connected_ssid: completed
                .then(|| value(&status, "ssid").unwrap_or_default().to_owned()),
            networks: Vec::new(),
        }
    }

    /// Returns whether the firmware supplicant has completed association.
    ///
    /// # Errors
    ///
    /// Returns an error when the supplicant control socket cannot be queried.
    pub fn associated(&self) -> Result<bool, DeviceError> {
        self.command(["status"])
            .map(|status| value(&status, "wpa_state").is_some_and(|state| state == "COMPLETED"))
    }

    /// Asks the existing firmware supplicant to reconnect.
    ///
    /// # Errors
    ///
    /// Returns an error when the control socket rejects or cannot receive the
    /// request.
    pub fn reconnect(&self) -> Result<(), DeviceError> {
        self.command(["reconnect"]).map(|_| ())
    }

    /// Reproduces the stock reader's network-screen recovery without changing
    /// saved networks or starting another supplicant.
    ///
    /// # Errors
    ///
    /// Returns an error when the interface cannot be raised or the existing
    /// firmware supplicant rejects one of the recovery commands.
    pub fn recover_association(&self) -> Result<(), DeviceError> {
        if !set_interface(&Self::link()?, true) {
            return Err(DeviceError::Backend);
        }
        if self.associated()? {
            return Ok(());
        }
        for command in association_recovery_commands() {
            self.command(command)?;
            if self.associated()? {
                return Ok(());
            }
        }
        Ok(())
    }

    #[must_use]
    pub fn set_enabled(&self, enabled: bool) -> DeviceResult {
        let link = match Self::link() {
            Ok(link) => link,
            Err(error) => return DeviceResult::Failed(error),
        };
        if enabled {
            if !set_interface(&link, true) {
                return DeviceResult::Failed(DeviceError::Backend);
            }
            if let Err(error) = self.command(["reconnect"]) {
                return DeviceResult::Failed(error);
            }
        } else {
            if let Err(error) = self.command(["disconnect"]) {
                return DeviceResult::Failed(error);
            }
            if !set_interface(&link, false) {
                return DeviceResult::Failed(DeviceError::Backend);
            }
        }
        self.state()
    }

    /// Starts a scan and answers with the results the supplicant already has.
    ///
    /// Does not wait for the scan it starts. Requests are answered on the
    /// session loop and a radio scan takes seconds, so waiting here would
    /// freeze touch and drawing for all of it, and Settings asks again every
    /// few seconds while the list is on screen. The scan one request starts is
    /// what the next request reports. `FAIL-BUSY` means a scan is already
    /// running, often the supplicant's own while it is not associated, and it
    /// fills the same results, so it is not a failure either.
    #[must_use]
    pub fn scan(&self) -> DeviceResult {
        let Ok(link) = Self::link() else {
            return self.state();
        };
        if !interface_enabled(&link) {
            return self.state();
        }
        if let Err(error) = self.request_scan() {
            return DeviceResult::Failed(error);
        }
        let results = match self.command(["scan_results"]) {
            Ok(results) => results,
            Err(error) => return DeviceResult::Failed(error),
        };
        let status = match self.command(["status"]) {
            Ok(status) => status,
            Err(error) => return DeviceResult::Failed(error),
        };
        let connected = connected_ssid(&status);
        DeviceResult::Wifi {
            available: true,
            enabled: interface_enabled(&link),
            connected_ssid: connected.map(str::to_owned),
            networks: parse_scan_results(&results, connected),
        }
    }

    /// Joins a network and keeps it, without costing the reader the others.
    ///
    /// The supplicant chooses a network by switching every other one off, and
    /// saving after that writes them to its file switched off, which is what
    /// this did until now: a reader that joined a network away from home came
    /// back unable to find the one at home. So the file is written first, with
    /// every network on, and the choice is made after it and never saved.
    ///
    /// A network joined twice was also kept twice, the older entry holding
    /// whatever password had been wrong the first time. The new entry now
    /// takes the place of every older one of the same name.
    #[must_use]
    pub fn join(&self, ssid: &str, password: &str) -> DeviceResult {
        if !valid_credentials(ssid, password) {
            return DeviceResult::Failed(DeviceError::InvalidInput);
        }
        let link = match Self::link() {
            Ok(link) => link,
            Err(error) => return DeviceResult::Failed(error),
        };
        if !set_interface(&link, true) {
            return DeviceResult::Failed(DeviceError::Backend);
        }
        let replaced = match self
            .command(["list_networks"])
            .and_then(|list| saved_as(&list, ssid))
        {
            Ok(replaced) => replaced,
            Err(error) => return DeviceResult::Failed(error),
        };
        let network = match self.command(["add_network"]).and_then(|output| {
            output
                .lines()
                .rev()
                .find_map(|line| line.trim().parse::<u32>().ok())
                .ok_or(DeviceError::Backend)
        }) {
            Ok(network) => network,
            Err(error) => return DeviceResult::Failed(error),
        };
        match configure_join(network, &replaced, ssid, password, |command| {
            self.script(command)
        }) {
            Ok(()) => self.state(),
            Err((error, undo)) => {
                match undo {
                    Undo::Added => {
                        let _ = self.command(["remove_network", &network.to_string()]);
                    }
                    Undo::Replaced => {
                        let _ = self.command(["reconfigure"]);
                    }
                    Undo::Kept => {}
                }
                DeviceResult::Failed(error)
            }
        }
    }

    #[must_use]
    pub fn disconnect(&self) -> DeviceResult {
        match self.command(["disconnect"]) {
            Ok(_) => self.state(),
            Err(error) => DeviceResult::Failed(error),
        }
    }

    fn command<const N: usize>(&self, arguments: [&str; N]) -> Result<String, DeviceError> {
        let link = Self::link()?;
        let mut command = Command::new(&self.wpa_cli);
        command.args(["-i", link.as_str()]).args(arguments);
        let reply = super::wifi_process::run(&mut command, b"", COMMAND_TIMEOUT)
            .map_err(|error| process_error(&error))?;
        let stdout = checked_reply(reply.text)?;
        if !reply.success {
            return Err(DeviceError::Backend);
        }
        if matches!(
            arguments.first(),
            Some(&"status" | &"scan_results" | &"list_networks" | &"add_network")
        ) || reply_ok(&stdout)
        {
            Ok(stdout)
        } else {
            Err(DeviceError::Backend)
        }
    }

    /// Credentials are delivered only through the bounded private input pipe.
    fn script(&self, commands: &str) -> Result<String, DeviceError> {
        let link = Self::link()?;
        let mut command = Command::new(&self.wpa_cli);
        command.args(["-i", link.as_str()]);
        let reply = super::wifi_process::run(&mut command, commands.as_bytes(), COMMAND_TIMEOUT)
            .map_err(|error| process_error(&error))?;
        let stdout = checked_reply(reply.text)?;
        if !reply.success {
            return Err(DeviceError::Backend);
        }
        if reply_ok(&stdout) {
            Ok(stdout)
        } else {
            Err(DeviceError::Backend)
        }
    }

    fn request_scan(&self) -> Result<(), DeviceError> {
        let link = Self::link()?;
        let mut command = Command::new(&self.wpa_cli);
        command.args(["-i", link.as_str(), "scan"]);
        let reply = super::wifi_process::run(&mut command, b"", COMMAND_TIMEOUT)
            .map_err(|error| process_error(&error))?;
        scan_accepted(&reply.text)
    }
}

/// What a join that stopped part way has to put back.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Undo {
    /// Nothing but the new entry has changed, so taking it out is enough.
    Added,
    /// Older entries have left the supplicant's memory but not its file, and
    /// reading the file again brings them back. That drops the connection for
    /// a moment, which is why it is not the answer to every failure.
    Replaced,
    /// The file is written. The network is kept and joined when it is next in
    /// range, even though this attempt to move to it now did not go through.
    Kept,
}

/// Issue one mutation per acknowledged exchange; never batch past a failure.
///
/// The order is the point. Older entries of the same name go only once the
/// new one is complete, every network is switched on before the file is
/// written, and the choice of this one, which switches the rest off in the
/// supplicant's memory, comes after the write so that it is never saved.
fn configure_join(
    network: u32,
    replaced: &[String],
    ssid: &str,
    password: &str,
    mut execute: impl FnMut(&str) -> Result<String, DeviceError>,
) -> Result<(), (DeviceError, Undo)> {
    let security = if password.is_empty() {
        "key_mgmt NONE".to_owned()
    } else {
        format!("psk {}", quote(password))
    };
    let unsaved = if replaced.is_empty() {
        Undo::Added
    } else {
        Undo::Replaced
    };
    let mut commands = vec![
        (
            format!("set_network {network} ssid {}", quote(ssid)),
            Undo::Added,
        ),
        (format!("set_network {network} {security}"), Undo::Added),
    ];
    for old in replaced {
        commands.push((format!("remove_network {old}"), Undo::Replaced));
    }
    commands.push(("enable_network all".to_owned(), unsaved));
    commands.push(("save_config".to_owned(), unsaved));
    commands.push((format!("select_network {network}"), Undo::Kept));
    for (command, undo) in commands {
        execute(&format!("{command}\nquit\n")).map_err(|error| (error, undo))?;
    }
    Ok(())
}

fn process_error(error: &std::io::Error) -> DeviceError {
    if error.kind() == std::io::ErrorKind::TimedOut {
        DeviceError::TimedOut
    } else {
        DeviceError::Backend
    }
}

/// The entries the supplicant already holds for a network of this name.
fn saved_as(list: &str, ssid: &str) -> Result<Vec<String>, DeviceError> {
    let mut lines = list
        .lines()
        .skip_while(|line| !line.starts_with("network id"));
    if lines.next().is_none() {
        return Err(DeviceError::Backend);
    }
    let wanted = listed(ssid);
    let mut same = Vec::new();
    for (row, line) in lines.enumerate() {
        let fields = line.split('\t').collect::<Vec<_>>();
        if row >= 64 || fields.len() != 4 || fields[0].parse::<u32>().is_err() {
            return Err(DeviceError::Backend);
        }
        if fields[1] == wanted {
            same.push(fields[0].to_owned());
        }
    }
    Ok(same)
}

/// A network name as the supplicant prints it in its list: the bytes that are
/// not plain printable text are written as escapes. A name that the reader's
/// supplicant prints some other way is simply not recognised as saved, and is
/// then added beside the old entry as it always was.
fn listed(ssid: &str) -> String {
    use std::fmt::Write as _;
    let mut text = String::with_capacity(ssid.len());
    for byte in ssid.bytes() {
        match byte {
            b'"' => text.push_str("\\\""),
            b'\\' => text.push_str("\\\\"),
            0x1b => text.push_str("\\e"),
            b'\n' => text.push_str("\\n"),
            b'\r' => text.push_str("\\r"),
            b'\t' => text.push_str("\\t"),
            32..=126 => text.push(char::from(byte)),
            _ => {
                let _ = write!(text, "\\x{byte:02x}");
            }
        }
    }
    text
}

fn discover_link(root: &Path) -> Option<String> {
    super::network::wireless_link_in(root)
}

fn reply_ok(output: &str) -> bool {
    output
        .lines()
        .any(|line| line.trim().trim_start_matches("> ") == "OK")
}

fn checked_reply(output: String) -> Result<String, DeviceError> {
    if output.trim().is_empty()
        || output.lines().any(|line| {
            let line = line.trim().trim_start_matches("> ");
            line.starts_with("FAIL") || line.starts_with("UNKNOWN COMMAND")
        })
    {
        // Not `Authentication`, whatever the words say. A wrong password is
        // refused by the access point during the handshake, after every
        // command here has already answered `OK`, so no command reply can
        // report one. Guessing it from words like "invalid" showed people a
        // wrong-password error for malformed commands.
        Err(DeviceError::Backend)
    } else {
        Ok(output)
    }
}

/// Whether the supplicant took the scan request, or already has one running.
///
/// Read from the reply rather than the exit status, which differs between
/// `wpa_cli` builds for `FAIL-BUSY`.
fn scan_accepted(reply: &str) -> Result<(), DeviceError> {
    match reply.lines().map(str::trim).find(|line| !line.is_empty()) {
        Some("OK" | "FAIL-BUSY") => Ok(()),
        _ => Err(DeviceError::Backend),
    }
}

fn connected_ssid(status: &str) -> Option<&str> {
    (value(status, "wpa_state") == Some("COMPLETED"))
        .then(|| value(status, "ssid"))
        .flatten()
}

fn interface_enabled(link: &str) -> bool {
    if let Ok(flags) = std::fs::read_to_string(format!("/sys/class/net/{link}/flags")) {
        return u32::from_str_radix(flags.trim().trim_start_matches("0x"), 16)
            .is_ok_and(|flags| flags & 1 != 0);
    }
    std::fs::read_to_string(format!("/sys/class/net/{link}/operstate"))
        .is_ok_and(|state| state.trim() != "down")
}

fn set_interface(link: &str, enabled: bool) -> bool {
    if discover_link(Path::new("/sys/class/net")).as_deref() != Some(link) {
        return false;
    }
    let state = if enabled { "up" } else { "down" };
    for (tool, arguments) in [
        ("/sbin/ip", vec!["link", "set", link, state]),
        ("/bin/ip", vec!["link", "set", link, state]),
        ("/sbin/ifconfig", vec![link, state]),
        ("/bin/ifconfig", vec![link, state]),
    ] {
        if Path::new(tool).is_file()
            && super::wifi_process::run(Command::new(tool).args(arguments), b"", COMMAND_TIMEOUT)
                .is_ok_and(|reply| reply.success)
        {
            return true;
        }
    }
    false
}

fn association_recovery_commands() -> [[&'static str; 1]; 3] {
    [["scan"], ["reassociate"], ["reconnect"]]
}

fn parse_scan_results(output: &str, connected: Option<&str>) -> Vec<WifiNetwork> {
    let mut networks = Vec::new();
    for line in output
        .lines()
        .skip_while(|line| !line.contains("bssid"))
        .skip(1)
    {
        let fields = line.split('\t').collect::<Vec<_>>();
        if fields.len() < 5 {
            continue;
        }
        let ssid = fields[4].trim();
        if ssid.is_empty() || ssid.len() > 32 {
            continue;
        }
        let signal_dbm = fields[2].parse::<i16>().ok().unwrap_or(-100);
        let flags = fields[3];
        if let Some(existing) = networks
            .iter_mut()
            .find(|network: &&mut WifiNetwork| network.ssid == ssid)
        {
            if signal_dbm > existing.signal_dbm {
                existing.signal_dbm = signal_dbm;
            }
            continue;
        }
        networks.push(WifiNetwork {
            ssid: ssid.to_owned(),
            signal_dbm,
            secured: !flags.contains("[ESS]") || flags.contains("WPA") || flags.contains("WEP"),
            connected: connected == Some(ssid),
        });
    }
    networks.sort_by_key(|network| std::cmp::Reverse(network.signal_dbm));
    networks.truncate(MAX_RADIO_DEVICES);
    networks
}

fn value<'a>(status: &'a str, wanted: &str) -> Option<&'a str> {
    status.lines().find_map(|line| {
        let (name, value) = line.split_once('=')?;
        (name == wanted).then_some(value)
    })
}

fn valid_credentials(ssid: &str, password: &str) -> bool {
    !ssid.is_empty()
        && ssid.len() <= 32
        && (password.is_empty() || (8..=63).contains(&password.len()))
        && ssid.chars().all(|character| !character.is_control())
        && password.chars().all(|character| !character.is_control())
}

/// A name or a password as the supplicant takes one: between quotation marks,
/// and otherwise exactly as typed. The supplicant reads to the last quotation
/// mark on the line and knows no escapes, so a mark or a backslash inside the
/// value needs nothing done to it. Putting a backslash before each, as this
/// once did, made it part of the password, and a password with either in it
/// was then refused by the network as wrong. A value cannot end the line
/// early, because [`valid_credentials`] has already refused control
/// characters.
fn quote(value: &str) -> String {
    format!("\"{value}\"")
}

#[cfg(test)]
mod tests {
    use super::{
        association_recovery_commands, parse_scan_results, quote, valid_credentials, value,
    };

    /// Runs a join whose `failing` exchange is refused, and reports what was
    /// sent and what the caller was told to undo.
    fn join_failing_at(
        replaced: &[String],
        failing: Option<usize>,
    ) -> (Vec<String>, Option<super::Undo>) {
        let mut seen = Vec::new();
        let result = super::configure_join(7, replaced, "Home", "password", |command| {
            seen.push(command.trim_end_matches("\nquit\n").to_owned());
            if Some(seen.len() - 1) == failing {
                Err(kobo_protocol::DeviceError::Backend)
            } else {
                Ok("OK".into())
            }
        });
        (seen, result.err().map(|(_, undo)| undo))
    }

    #[test]
    fn a_join_saves_every_network_switched_on_and_only_then_chooses_one() {
        let (seen, undo) = join_failing_at(&[], None);
        assert_eq!(undo, None);
        assert_eq!(
            seen,
            [
                "set_network 7 ssid \"Home\"",
                "set_network 7 psk \"password\"",
                "enable_network all",
                "save_config",
                "select_network 7",
            ]
        );
    }

    #[test]
    fn a_join_replaces_older_entries_of_the_same_name_once_the_new_one_is_complete() {
        let (seen, undo) = join_failing_at(&["2".into(), "5".into()], None);
        assert_eq!(undo, None);
        assert_eq!(
            seen,
            [
                "set_network 7 ssid \"Home\"",
                "set_network 7 psk \"password\"",
                "remove_network 2",
                "remove_network 5",
                "enable_network all",
                "save_config",
                "select_network 7",
            ]
        );
    }

    #[test]
    fn a_join_stops_at_the_first_refused_step_and_says_what_to_put_back() {
        use super::Undo::{Added, Kept, Replaced};
        for (failing, undo) in [(0, Added), (1, Added), (2, Added), (3, Added), (4, Kept)] {
            let (seen, told) = join_failing_at(&[], Some(failing));
            assert_eq!(seen.len(), failing + 1);
            assert_eq!(told, Some(undo), "step {failing}");
        }
        // Once an older entry may be gone, only the file can bring it back.
        let old = ["2".to_owned()];
        for (failing, undo) in [
            (0, Added),
            (1, Added),
            (2, Replaced),
            (3, Replaced),
            (4, Replaced),
            (5, Kept),
        ] {
            let (seen, told) = join_failing_at(&old, Some(failing));
            assert_eq!(seen.len(), failing + 1);
            assert_eq!(told, Some(undo), "step {failing}");
        }
    }

    #[test]
    fn a_failed_command_is_never_reported_as_a_wrong_password() {
        // A wrong password is refused during the handshake, after every
        // command has already said OK, so these replies cannot mean one.
        for reply in [
            "FAIL\n",
            "FAIL invalid argument\n",
            "> FAIL password too short\n",
        ] {
            assert_eq!(
                super::checked_reply(reply.to_owned()),
                Err(kobo_protocol::DeviceError::Backend),
                "{reply:?}"
            );
        }
    }

    #[test]
    fn a_scan_already_running_counts_as_accepted_and_anything_else_fails() {
        assert_eq!(super::scan_accepted("OK\n"), Ok(()));
        assert_eq!(super::scan_accepted("FAIL-BUSY\n"), Ok(()));
        assert_eq!(super::scan_accepted("\nOK\n"), Ok(()));
        for reply in ["FAIL\n", "UNKNOWN COMMAND\n", "", "OKAY\n"] {
            assert_eq!(
                super::scan_accepted(reply),
                Err(kobo_protocol::DeviceError::Backend),
                "{reply:?}"
            );
        }
    }

    #[test]
    fn only_a_completed_association_names_a_connected_network() {
        assert_eq!(
            super::connected_ssid("wpa_state=SCANNING\nssid=old\n"),
            None
        );
        assert_eq!(
            super::connected_ssid("wpa_state=COMPLETED\nssid=Home\n"),
            Some("Home")
        );
    }

    #[test]
    fn saved_entries_are_found_by_name_whether_or_not_they_are_switched_on() {
        let list = "Selected interface 'wlan0'\n\
                    network id / ssid / bssid / flags\n\
                    0\tHome\tany\t[CURRENT]\n\
                    1\tHome\tany\t[DISABLED]\n\
                    2\tCafe\tany\t\n\
                    3\tHome 5G\tany\t\n";
        assert_eq!(super::saved_as(list, "Home").unwrap(), ["0", "1"]);
        assert_eq!(super::saved_as(list, "Cafe").unwrap(), ["2"]);
        assert!(super::saved_as(list, "Elsewhere").unwrap().is_empty());
        assert!(super::saved_as("FAIL", "Home").is_err());
        assert!(super::saved_as("network id\nbad row", "Home").is_err());
    }

    #[test]
    fn a_name_is_matched_as_the_supplicant_prints_it() {
        assert_eq!(super::listed("Home 5G"), "Home 5G");
        assert_eq!(super::listed("Caf\u{e9}"), "Caf\\xc3\\xa9");
        assert_eq!(super::listed("a\"b\\c"), "a\\\"b\\\\c");
    }

    #[test]
    fn link_discovery_tracks_disappearance_and_refuses_ambiguity() {
        let root = std::env::temp_dir().join(format!("cobalt-wifi-links-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        assert_eq!(super::discover_link(&root), None);
        std::fs::create_dir_all(root.join("mlan0/wireless")).unwrap();
        assert_eq!(super::discover_link(&root), Some("mlan0".into()));
        std::fs::create_dir_all(root.join("wlan0/wireless")).unwrap();
        assert_eq!(super::discover_link(&root), None);
        std::fs::remove_dir_all(root.join("mlan0")).unwrap();
        assert_eq!(super::discover_link(&root), Some("wlan0".into()));
        std::fs::remove_dir_all(&root).unwrap();
        assert_eq!(super::discover_link(&root), None);
    }

    #[test]
    fn association_recovery_matches_the_stock_network_screen_sequence() {
        assert_eq!(
            association_recovery_commands(),
            [["scan"], ["reassociate"], ["reconnect"]]
        );
    }

    #[test]
    fn a_wpa_scan_is_sorted_and_deduplicated() {
        let scan = "bssid / frequency / signal level / flags / ssid\n\
                    aa\t2412\t-70\t[WPA2-PSK-CCMP][ESS]\tHome\n\
                    bb\t5180\t-42\t[WPA2-PSK-CCMP][ESS]\tHome\n\
                    cc\t2412\t-55\t[ESS]\tCafe\n";
        let networks = parse_scan_results(scan, Some("Home"));
        assert_eq!(networks.len(), 2);
        assert_eq!(networks[0].ssid, "Home");
        assert_eq!(networks[0].signal_dbm, -42);
        assert!(networks[0].connected);
        assert!(!networks[1].secured);
    }

    #[test]
    fn a_quotation_mark_or_a_backslash_in_a_password_is_sent_as_typed() {
        assert_eq!(quote("say \"hi\"\\now"), "\"say \"hi\"\\now\"");
        assert_eq!(quote("two  spaces"), "\"two  spaces\"");
    }

    #[test]
    fn status_values_are_exact_keys() {
        assert_eq!(value("ssid=Home\nbssid=x\n", "ssid"), Some("Home"));
    }

    #[test]
    fn wifi_passwords_are_open_or_wpa_length() {
        assert!(valid_credentials("Cafe", ""));
        assert!(!valid_credentials("Home", "short"));
        assert!(valid_credentials("Home", "password"));
    }
}
