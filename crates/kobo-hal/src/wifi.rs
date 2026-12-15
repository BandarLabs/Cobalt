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
use std::fmt::Write as _;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::{Mutex, PoisonError};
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

/// The connection [`Wifi::settle`] last tidied up after: the supplicant's
/// number for the network and its name. Both, because the numbers are dealt
/// again whenever the supplicant starts.
static SETTLED: Mutex<Option<(u32, String)>> = Mutex::new(None);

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
        if completed {
            self.settle(&status);
        }
        DeviceResult::Wifi {
            available: true,
            enabled: interface_enabled(&link),
            connected_ssid: connected_ssid(&status),
            networks: Vec::new(),
        }
    }

    /// Tidies the saved networks once one of them has proved itself by
    /// connecting, and at no other time.
    ///
    /// Choosing a network switches the others off in the supplicant's memory,
    /// and they stay off until something switches them on again, so a reader
    /// carried out of range of the chosen one would look for nothing else.
    /// They are switched back on here, where being connected means doing so
    /// starts no search. Older entries of the connected network's name go
    /// here too: a join adds an entry and never takes one away, because until
    /// the new one connects nobody knows that its password is the right one
    /// and the older one's is not. And a file that an earlier version wrote
    /// with networks switched off is written again with them on.
    ///
    /// Done once for each network connected to, so a state that is asked for
    /// every few seconds costs one exchange and not three. A step that fails
    /// is left for the next time anyone asks.
    fn settle(&self, status: &str) {
        let Some(connected) = value(status, "id")
            .and_then(|id| id.parse::<u32>().ok())
            .zip(value(status, "ssid"))
        else {
            return;
        };
        let mut settled = SETTLED.lock().unwrap_or_else(PoisonError::into_inner);
        if settled
            .as_ref()
            .is_some_and(|(id, name)| (*id, name.as_str()) == connected)
        {
            return;
        }
        let Ok(list) = self.command(["list_networks"]) else {
            return;
        };
        let Ok(saved) = saved_networks(&list) else {
            return;
        };
        let older = superseded(&saved, connected.0);
        for id in &older {
            if self.command(["remove_network", id]).is_err() {
                return;
            }
        }
        if self.command(["enable_network", "all"]).is_err() {
            return;
        }
        let stale = !older.is_empty() || saved.iter().any(|network| network.off);
        if stale && self.command(["save_config"]).is_err() {
            return;
        }
        *settled = Some((connected.0, connected.1.to_owned()));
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
            // The scan goes the way every other scan does, so a supplicant
            // that is already scanning counts as having taken it. It answers
            // that request busy, and scanning by itself is what a supplicant
            // with no association is usually doing: read as a failure, the
            // busy answer ended the recovery before the two commands that do
            // the recovering were ever sent.
            if command == ["scan"] {
                self.request_scan()?;
            } else {
                self.command(command)?;
            }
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
            networks: parse_scan_results(&results, connected.as_deref()),
            connected_ssid: connected,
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
    /// An entry of the same name that is already saved is left alone. Every
    /// command here is answered before the network has been asked whether the
    /// password is right, so this cannot know that the new entry is the good
    /// one. [`Wifi::settle`] removes the older ones once it has connected.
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
        let saved = match self
            .command(["list_networks"])
            .and_then(|list| saved_networks(&list))
        {
            Ok(saved) => saved,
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
        match configure_join(network, ssid, password, |command| self.script(command)) {
            Ok(()) => self.state(),
            Err((error, undo)) => {
                if undo != Undo::Kept {
                    let _ = self.command(["remove_network", &network.to_string()]);
                }
                if undo == Undo::SwitchedOn {
                    for old in saved.iter().filter(|old| old.off) {
                        let _ = self.command(["disable_network", &old.id]);
                    }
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
    /// Every network may have been switched on as well, in the supplicant's
    /// memory and not in its file. The ones that were off go off again, so a
    /// join that failed has not made the reader start joining something else.
    SwitchedOn,
    /// The file is written. The network is kept and joined when it is next in
    /// range, even though this attempt to move to it now did not go through.
    Kept,
}

/// Issue one mutation per acknowledged exchange; never batch past a failure.
///
/// The order is the point. Every network is switched on before the file is
/// written, and the choice of this one, which switches the rest off in the
/// supplicant's memory, comes after the write so that it is never saved.
fn configure_join(
    network: u32,
    ssid: &str,
    password: &str,
    mut execute: impl FnMut(&str) -> Result<String, DeviceError>,
) -> Result<(), (DeviceError, Undo)> {
    let security = if password.is_empty() {
        "key_mgmt NONE".to_owned()
    } else {
        format!("psk {}", quote(password))
    };
    let commands = [
        (
            format!("set_network {network} ssid {}", name_argument(ssid)),
            Undo::Added,
        ),
        (format!("set_network {network} {security}"), Undo::Added),
        ("enable_network all".to_owned(), Undo::SwitchedOn),
        ("save_config".to_owned(), Undo::SwitchedOn),
        (format!("select_network {network}"), Undo::Kept),
    ];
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

/// One entry of the supplicant's list of saved networks.
#[derive(Clone, Debug, Eq, PartialEq)]
struct Saved {
    id: String,
    /// The name as the supplicant prints it, which is all it is compared with.
    name: String,
    /// Switched off, so never joined unasked.
    off: bool,
}

fn saved_networks(list: &str) -> Result<Vec<Saved>, DeviceError> {
    let mut lines = list
        .lines()
        .skip_while(|line| !line.starts_with("network id"));
    if lines.next().is_none() {
        return Err(DeviceError::Backend);
    }
    let mut networks = Vec::new();
    for line in lines {
        let fields = line.split('\t').collect::<Vec<_>>();
        if networks.len() >= 64 || fields.len() != 4 || fields[0].parse::<u32>().is_err() {
            return Err(DeviceError::Backend);
        }
        networks.push(Saved {
            id: fields[0].to_owned(),
            name: fields[1].to_owned(),
            off: fields[3].contains("[DISABLED]"),
        });
    }
    Ok(networks)
}

/// The other entries saved under the connected network's name. The connected
/// one has just shown that its password works, which is the only evidence
/// there is about any of them, so the rest are the ones to go.
fn superseded(saved: &[Saved], connected: u32) -> Vec<String> {
    let connected = connected.to_string();
    let Some(current) = saved.iter().find(|network| network.id == connected) else {
        return Vec::new();
    };
    saved
        .iter()
        .filter(|network| network.name == current.name && network.id != connected)
        .map(|network| network.id.clone())
        .collect()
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

/// The name of the network the supplicant has finished joining, in a form
/// the protocol will carry.
///
/// A name that is not text, which a network is allowed to have, is shown with
/// the marks text uses for bytes it cannot read, and cut to the length the
/// protocol allows. Refusing it instead would refuse the whole answer, and
/// the answer is read as Settings opens: the reader that had joined such a
/// network could no longer open Settings at all.
fn connected_ssid(status: &str) -> Option<String> {
    if value(status, "wpa_state") != Some("COMPLETED") {
        return None;
    }
    let name = String::from_utf8_lossy(&name_bytes(value(status, "ssid")?)).into_owned();
    let mut end = name.len().min(MAX_NAME);
    while !name.is_char_boundary(end) {
        end -= 1;
    }
    let name = name.get(..end)?;
    (!name.is_empty()).then(|| name.to_owned())
}

/// The longest name a network can have, in bytes.
const MAX_NAME: usize = 32;

/// The bytes of a network name, from the way the supplicant prints one.
///
/// The supplicant prints a name for a terminal: a quotation mark and a
/// backslash each get a backslash in front, and every byte outside printable
/// ASCII is written as `\xNN`. Read as it stands, a name with an apostrophe
/// from a phone's keyboard came out as twelve characters of escapes, a name
/// of three Chinese characters was longer than a name may be and was dropped
/// from the list, and joining either sent the escapes back as the name, which
/// no network answers to.
fn name_bytes(printed: &str) -> Vec<u8> {
    let mut name = Vec::with_capacity(printed.len());
    let mut rest = printed.as_bytes();
    while let Some((&byte, after)) = rest.split_first() {
        rest = after;
        if byte != b'\\' {
            name.push(byte);
            continue;
        }
        let escaped = match rest {
            [b'x', high, low, ..] => hex_digit(*high)
                .zip(hex_digit(*low))
                .map(|(high, low)| ((high << 4) | low, 3)),
            [b'\\', ..] => Some((b'\\', 1)),
            [b'"', ..] => Some((b'"', 1)),
            [b'e', ..] => Some((0x1b, 1)),
            [b'n', ..] => Some((b'\n', 1)),
            [b'r', ..] => Some((b'\r', 1)),
            [b't', ..] => Some((b'\t', 1)),
            _ => None,
        };
        match escaped {
            Some((byte, used)) => {
                name.push(byte);
                rest = rest.get(used..).unwrap_or_default();
            }
            // Not an escape the supplicant writes, so a backslash that an
            // older supplicant printed as it found it.
            None => name.push(byte),
        }
    }
    name
}

fn hex_digit(digit: u8) -> Option<u8> {
    char::from(digit)
        .to_digit(16)
        .and_then(|digit| u8::try_from(digit).ok())
}

/// A scanned name as it is listed, or `None` for one that cannot be joined
/// from here: one that is not text, or has a control character in it, which
/// [`valid_credentials`] refuses.
fn listed_name(printed: &str) -> Option<String> {
    let name = String::from_utf8(name_bytes(printed)).ok()?;
    (!name.is_empty() && name.len() <= MAX_NAME && !name.chars().any(char::is_control))
        .then_some(name)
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
        // Untrimmed: a space at either end is part of the name, and a join
        // that leaves it off asks for a network that is not there.
        let Some(ssid) = listed_name(fields[4]) else {
            continue;
        };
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
            connected: connected == Some(ssid.as_str()),
            ssid,
            signal_dbm,
            secured: !flags.contains("[ESS]") || flags.contains("WPA") || flags.contains("WEP"),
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

/// A network name as the supplicant takes one.
///
/// Between quotation marks when it is printable ASCII, which is the form
/// every join so far has used. Any other name goes as the hexadecimal of its
/// bytes, the supplicant's own form for a name that is not plain text, so
/// that nothing between here and the supplicant has to pass those bytes
/// through unchanged.
fn name_argument(ssid: &str) -> String {
    if ssid.bytes().all(|byte| (0x20..0x7f).contains(&byte)) {
        return quote(ssid);
    }
    ssid.bytes().fold(String::new(), |mut hexadecimal, byte| {
        // Writing to a `String` cannot fail.
        let _ = write!(hexadecimal, "{byte:02x}");
        hexadecimal
    })
}

#[cfg(test)]
mod tests {
    use super::{
        association_recovery_commands, parse_scan_results, quote, valid_credentials, value,
    };

    /// Runs a join whose `failing` exchange is refused, and reports what was
    /// sent and what the caller was told to undo.
    fn join_failing_at(failing: Option<usize>) -> (Vec<String>, Option<super::Undo>) {
        let mut seen = Vec::new();
        let result = super::configure_join(7, "Home", "password", |command| {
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
        let (seen, undo) = join_failing_at(None);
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
    fn a_join_stops_at_the_first_refused_step_and_says_what_to_put_back() {
        use super::Undo::{Added, Kept, SwitchedOn};
        for (failing, undo) in [
            (0, Added),
            (1, Added),
            (2, SwitchedOn),
            (3, SwitchedOn),
            (4, Kept),
        ] {
            let (seen, told) = join_failing_at(Some(failing));
            assert_eq!(seen.len(), failing + 1);
            assert_eq!(told, Some(undo), "step {failing}");
        }
    }

    #[test]
    fn a_join_never_takes_a_saved_entry_away() {
        // Not even one of the same name: its password may be the right one.
        let (seen, _) = join_failing_at(None);
        assert!(!seen
            .iter()
            .any(|command| command.contains("remove_network")));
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
            super::connected_ssid("wpa_state=COMPLETED\nssid=Home\n").as_deref(),
            Some("Home")
        );
    }

    const LIST: &str = "Selected interface 'wlan0'\n\
                        network id / ssid / bssid / flags\n\
                        0\tHome\tany\t[DISABLED]\n\
                        1\tCafe\tany\t\n\
                        2\tHome 5G\tany\t[TEMP-DISABLED]\n\
                        3\tHome\tany\t[CURRENT]\n";

    #[test]
    fn the_saved_list_is_read_with_which_entries_are_switched_off() {
        let saved = super::saved_networks(LIST).unwrap();
        let names: Vec<_> = saved.iter().map(|network| network.name.as_str()).collect();
        assert_eq!(names, ["Home", "Cafe", "Home 5G", "Home"]);
        // An entry the supplicant is resting after a failure is not one that
        // was switched off.
        let off: Vec<_> = saved.iter().map(|network| network.off).collect();
        assert_eq!(off, [true, false, false, false]);
        assert!(super::saved_networks("FAIL").is_err());
        assert!(super::saved_networks("network id\nbad row").is_err());
    }

    #[test]
    fn only_older_entries_of_the_connected_networks_name_are_superseded() {
        let saved = super::saved_networks(LIST).unwrap();
        assert_eq!(super::superseded(&saved, 3), ["0"]);
        assert_eq!(super::superseded(&saved, 0), ["3"]);
        assert!(super::superseded(&saved, 1).is_empty());
        assert!(super::superseded(&saved, 2).is_empty());
        // A connection the list does not hold says nothing about the list.
        assert!(super::superseded(&saved, 9).is_empty());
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
    fn a_scanned_name_is_read_back_from_the_escapes_the_supplicant_prints() {
        let scan = "bssid / frequency / signal level / flags / ssid\n\
                    aa\t2412\t-40\t[WPA2-PSK-CCMP][ESS]\tJohn\\xe2\\x80\\x99s iPhone\n\
                    bb\t2412\t-50\t[WPA2-PSK-CCMP][ESS]\t\\xe5\\x92\\x96\\xe5\\x95\\xa1\\xe5\\xba\\x97\n\
                    cc\t2412\t-60\t[ESS]\tThe \\\"Good\\\" Net\\\\5G\n";
        let networks = parse_scan_results(scan, Some("咖啡店"));
        let names = networks
            .iter()
            .map(|network| network.ssid.as_str())
            .collect::<Vec<_>>();
        assert_eq!(names, ["John’s iPhone", "咖啡店", "The \"Good\" Net\\5G"]);
        assert!(networks[1].connected);
        assert!(!networks[0].connected);
    }

    #[test]
    fn a_scanned_name_keeps_the_spaces_at_its_ends() {
        let scan = "bssid / frequency / signal level / flags / ssid\n\
                    aa\t2412\t-40\t[ESS]\t Guest \n";
        assert_eq!(parse_scan_results(scan, None)[0].ssid, " Guest ");
    }

    #[test]
    fn a_scanned_name_that_cannot_be_joined_is_left_out_of_the_list() {
        // Not text, a line break inside it, and longer than a name may be.
        let scan = "bssid / frequency / signal level / flags / ssid\n\
                    aa\t2412\t-40\t[ESS]\t\\xff\\xfe\n\
                    bb\t2412\t-41\t[ESS]\tTwo\\nLines\n\
                    cc\t2412\t-42\t[ESS]\tabcdefghijklmnopqrstuvwxyz0123456\n\
                    dd\t2412\t-43\t[ESS]\tabcdefghijklmnopqrstuvwxyz012345\n";
        let networks = parse_scan_results(scan, None);
        assert_eq!(networks.len(), 1);
        assert_eq!(networks[0].ssid.len(), 32);
    }

    #[test]
    fn a_backslash_that_starts_no_escape_is_part_of_the_name() {
        assert_eq!(super::name_bytes("a\\b"), b"a\\b");
        assert_eq!(super::name_bytes("end\\"), b"end\\");
        assert_eq!(super::name_bytes("\\xZZ"), b"\\xZZ");
        assert_eq!(super::name_bytes("\\x4"), b"\\x4");
    }

    #[test]
    fn the_connected_name_always_fits_what_the_protocol_carries() {
        let status = |ssid: &str| format!("ssid={ssid}\nwpa_state=COMPLETED\n");
        assert_eq!(
            super::connected_ssid(&status("Caf\\xc3\\xa9")).as_deref(),
            Some("Café")
        );
        // Thirty-two bytes that are not text become marks of three bytes
        // each, and the name is cut between two of them.
        let unreadable = super::connected_ssid(&status(&"\\xff".repeat(32))).unwrap();
        assert_eq!(unreadable, "\u{fffd}".repeat(10));
        // Connected with no name to give is connected to nothing nameable,
        // which the protocol has no way to say except as not connected.
        assert_eq!(super::connected_ssid("wpa_state=COMPLETED\n"), None);
        assert_eq!(super::connected_ssid(&status("")), None);
        assert_eq!(
            super::connected_ssid("ssid=Home\nwpa_state=SCANNING\n"),
            None
        );
    }

    #[test]
    fn a_name_outside_plain_ascii_is_sent_as_the_hexadecimal_of_its_bytes() {
        assert_eq!(super::name_argument("Home"), "\"Home\"");
        assert_eq!(super::name_argument("a \"b\" \\c"), "\"a \"b\" \\c\"");
        assert_eq!(super::name_argument("Café"), "436166c3a9");
        let mut seen = Vec::new();
        super::configure_join(3, "咖啡店", "", |command| {
            seen.push(command.to_owned());
            Ok("OK".into())
        })
        .unwrap();
        assert_eq!(seen[0], "set_network 3 ssid e59296e595a1e5ba97\nquit\n");
    }

    #[test]
    fn wifi_passwords_are_open_or_wpa_length() {
        assert!(valid_credentials("Cafe", ""));
        assert!(!valid_credentials("Home", "short"));
        assert!(valid_credentials("Home", "password"));
    }
}
