//! The readers this computer knows by name.
//!
//! A reader's stable identity is its serial, burned in at the factory and
//! answered by the identity script. The owner nickname is what a command
//! line says. The store keeps both beside every address the reader has
//! answered from and whether pairing finished there, so a new DHCP lease is
//! a lookup and a re-identification, never a new pairing and never a silent
//! guess at the first reader on the network.
//!
//! The file is plain `key = value` blocks separated by blank lines, in the
//! same style as the identity answers the reader itself gives, so it stays
//! readable and editable without any tooling.

use std::fmt::Write as _;
use std::path::{Path, PathBuf};

/// One saved reader.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct SavedReader {
    /// The owner's name for it, as in `--reader clara`.
    pub nickname: String,
    /// The full serial, its stable identity.
    pub serial: String,
    /// Addresses it has answered from, most recently confirmed first.
    pub addresses: Vec<String>,
    /// Learned from the paired reader. Keep separate from manual addresses
    /// so switching off Tailscale also stops automatic tunnel probes.
    pub tailscale: Option<std::net::Ipv4Addr>,
    /// Whether pairing completed with this serial.
    pub paired: bool,
}

/// The whole store: every saved reader.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct Store {
    /// Saved readers, in the order they were first remembered.
    pub readers: Vec<SavedReader>,
}

impl Store {
    /// Reads a store file. Unknown lines are ignored, so the file can grow
    /// fields without stranding older builds.
    #[must_use]
    pub fn parse(text: &str) -> Self {
        let mut store = Self::default();
        let mut reader = SavedReader::empty();
        let mut started = false;
        let flush = |store: &mut Store, reader: &mut SavedReader, started: &mut bool| {
            if *started && !reader.serial.is_empty() {
                store.readers.push(reader.clone());
            }
            *reader = SavedReader::empty();
            *started = false;
        };
        for line in text.lines() {
            let line = line.trim();
            if line.is_empty() {
                flush(&mut store, &mut reader, &mut started);
                continue;
            }
            let Some((key, value)) = line.split_once('=') else {
                continue;
            };
            let (key, value) = (key.trim(), value.trim());
            if key == "reader" {
                flush(&mut store, &mut reader, &mut started);
                value.clone_into(&mut reader.nickname);
                started = true;
                continue;
            }
            if !started {
                continue;
            }
            match key {
                "serial" => value.clone_into(&mut reader.serial),
                "address" => {
                    if !value.is_empty() && !reader.addresses.iter().any(|a| a == value) {
                        reader.addresses.push(value.to_owned());
                    }
                }
                "tailscale" if kobo_stream::is_tailnet_address(value) => {
                    reader.tailscale = value.parse().ok();
                }
                "paired" => reader.paired = value == "yes",
                _ => {}
            }
        }
        flush(&mut store, &mut reader, &mut started);
        store
    }

    /// Writes the store back out, in the same shape [`Store::parse`] reads.
    #[must_use]
    pub fn render(&self) -> String {
        let mut out = String::new();
        for reader in &self.readers {
            let _ = writeln!(out, "reader = {}", reader.nickname);
            let _ = writeln!(out, "serial = {}", reader.serial);
            for address in &reader.addresses {
                let _ = writeln!(out, "address = {address}");
            }
            if let Some(ip) = reader.tailscale {
                let _ = writeln!(out, "tailscale = {ip}");
            }
            out.push_str(if reader.paired {
                "paired = yes\n"
            } else {
                "paired = no\n"
            });
            out.push('\n');
        }
        out
    }

    /// Loads the store at `path`; a missing file is an empty store.
    pub fn load(path: &Path) -> Result<Self, String> {
        match std::fs::read_to_string(path) {
            Ok(text) => Ok(Self::parse(&text)),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(Self::default()),
            Err(error) => Err(format!("{} cannot be read: {error}", path.display())),
        }
    }

    /// Saves the store at `path`, making its folder when needed.
    pub fn save(&self, path: &Path) -> Result<(), String> {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)
                .map_err(|error| format!("{} cannot be made: {error}", parent.display()))?;
        }
        std::fs::write(path, self.render())
            .map_err(|error| format!("{} cannot be written: {error}", path.display()))
    }

    /// The reader saved under `nickname`, when there is one.
    #[must_use]
    pub fn find(&self, nickname: &str) -> Option<&SavedReader> {
        self.readers
            .iter()
            .find(|reader| reader.nickname == nickname)
    }

    /// Remembers a sighting: this serial answered at this address. A serial
    /// already known keeps its nickname and pairing, gains the address, and
    /// drops the address that no longer answers; a new serial starts a
    /// record under `nickname` when one is offered.
    pub fn remember(&mut self, serial: &str, address: &str, nickname: Option<&str>) {
        if let Some(reader) = self
            .readers
            .iter_mut()
            .find(|reader| reader.serial == serial)
        {
            if reader.tunnel_at(address) && !reader.addresses.iter().any(|a| a == address) {
                return;
            }
            reader.addresses.retain(|a| a != address);
            reader.addresses.insert(0, address.to_owned());
            forget_oldest_lease(&mut reader.addresses);
            return;
        }
        let Some(nickname) = nickname else {
            return;
        };
        self.readers.push(SavedReader {
            nickname: nickname.to_owned(),
            serial: serial.to_owned(),
            addresses: vec![address.to_owned()],
            tailscale: None,
            paired: false,
        });
    }

    /// Saves this serial under `nickname`, as the owner just asked.
    ///
    /// Unlike [`Store::remember`], which records a sighting and so keeps the
    /// name a reader already has, this is the owner naming it: a reader saved
    /// as `kobo` and paired again as `study` is `study` afterwards. A name
    /// another serial already holds is refused, because `--reader kobo` finds
    /// the first reader of that name and the second would never be reached,
    /// while everything meant for it went to the first.
    pub fn name(&mut self, serial: &str, address: &str, nickname: &str) -> Result<(), String> {
        if let Some(other) = self
            .readers
            .iter()
            .find(|reader| reader.nickname == nickname && reader.serial != serial)
        {
            return Err(crate::console::usage(format!(
                "\"{nickname}\" is already the name of another reader (serial {}…). \
                 Give this one its own: kobo pair NAME",
                other.serial.get(..4).unwrap_or(&other.serial)
            )));
        }
        self.remember(serial, address, Some(nickname));
        if let Some(reader) = self
            .readers
            .iter_mut()
            .find(|reader| reader.serial == serial)
        {
            nickname.clone_into(&mut reader.nickname);
        }
        Ok(())
    }

    /// Marks this serial paired, remembering where it answered.
    pub fn record_pairing(&mut self, serial: &str, address: &str, nickname: Option<&str>) {
        self.remember(serial, address, nickname);
        if let Some(reader) = self
            .readers
            .iter_mut()
            .find(|reader| reader.serial == serial)
        {
            reader.paired = true;
        }
    }
}

/// How many addresses are kept for one reader.
const ADDRESSES_KEPT: usize = 4;

/// Cuts a reader's addresses back to [`ADDRESSES_KEPT`], oldest home lease
/// first.
///
/// The list used to be cut from the end whatever was there. That is right for
/// leases, which are worth less the older they are, and wrong for the one
/// address that is not a lease: a tailnet address or name is the same for as
/// long as the reader is on the tailnet, and it is the only way to the reader
/// from another network. Four new leases at home pushed it off the end, and
/// the reader was then unreachable from anywhere else until it was paired
/// again. So an address the home router handed out goes first, and one that
/// came from somewhere steadier is dropped only when there is nothing else.
fn forget_oldest_lease(addresses: &mut Vec<String>) {
    while addresses.len() > ADDRESSES_KEPT {
        let oldest = addresses
            .iter()
            .rposition(|address| is_home_lease(address))
            .unwrap_or(addresses.len() - 1);
        addresses.remove(oldest);
    }
}

/// Whether `address` is the kind a home router hands out and takes back: a
/// private or link-local IPv4 address. A tailnet address, any name and any
/// IPv6 address are not.
pub(crate) fn is_home_lease(address: &str) -> bool {
    address
        .parse::<std::net::Ipv4Addr>()
        .is_ok_and(|address| address.is_private() || address.is_link_local())
}

impl SavedReader {
    pub fn tunnel_at(&self, host: &str) -> bool {
        self.tailscale.is_some_and(|ip| host.parse() == Ok(ip))
    }

    /// A learned route is useful only while both the pin and the tunnel
    /// exist. Never infer a pairing from a peer name or a CGNAT address.
    pub fn tunnel(&self) -> Option<String> {
        let ip = self.tailscale?;
        crate::reader_keys::kept(&self.serial)?;
        let local = crate::tailnet::detect(&crate::tailnet::Installed)?;
        (ip.to_string() != local.address).then(|| ip.to_string())
    }

    /// Whether this reader has ever answered from the network whose first
    /// three octets are `subnet`.
    ///
    /// What something that looks for the reader unasked goes by before it
    /// sweeps: at home the reader may have taken a new address, and looking
    /// for it is the point; in a cafe it was never there, and knocking on
    /// every door of somebody else's network to make sure is not this
    /// program's business.
    #[must_use]
    pub fn seen_on(&self, subnet: &str) -> bool {
        self.addresses.iter().any(|address| {
            address
                .strip_prefix(subnet)
                .and_then(|rest| rest.strip_prefix('.'))
                .is_some_and(|host| host.parse::<u8>().is_ok())
        })
    }

    fn empty() -> Self {
        Self {
            nickname: String::new(),
            serial: String::new(),
            addresses: Vec::new(),
            tailscale: None,
            paired: false,
        }
    }
}

const USAGE: &str = "\
usage: kobo readers [list] [--json]
       kobo readers find [--json]
       kobo readers rename NAME NEW_NAME
       kobo readers forget NAME
       kobo readers eject [--volume PATH]

The readers saved on this computer, which commands reach by name with
--reader NAME, and by themselves when only one is saved.

  list     The saved readers, with the address each last answered from. This
           is what kobo readers prints with nothing after it. It asks no
           reader anything, so it shows no battery level. --json prints it
           for a program.
  find     Look for saved readers over Tailscale, Wi-Fi or USB. When your
           Kobo is awake, Cobalt shows the connection and battery level.
           Before travelling, turn on Tailscale on both devices while they
           share a Wi-Fi network. Cobalt learns your Kobo’s private address.
           --json includes \"via\" (\"wifi\", \"tailscale\" or \"cable\") and a
           battery reading like {\"percent\": 64, \"charging\": false}.
           Both are null if the reader is offline.
  rename   Give a saved reader another name. Nothing on the reader changes,
           and it does not have to be awake.
  forget   Take a reader out of the ones saved here. The reader keeps Cobalt
           and still accepts this computer's key; kobo pair saves it again.
  eject    Eject a reader plugged in over USB, so it can be unplugged. With
           more than one plugged in, --volume says which.

kobo setup saves the reader it sets up, and kobo pair saves one that is
already on Wi-Fi.";

/// `kobo readers`: the saved readers, from a terminal.
///
/// The window has always listed them, renamed them, forgotten them and
/// ejected the one plugged in, and a terminal could do none of the four: a
/// reader saved under the wrong name could only be renamed by waking it and
/// pairing again, and one given away stayed in the store until somebody
/// edited the file. These are the same functions the window calls.
pub fn command(arguments: &[String]) -> Result<(), String> {
    use crate::console;
    use crate::ui::arrival;
    if arguments
        .iter()
        .any(|argument| argument == "--help" || argument == "-h" || argument == "help")
    {
        println!("{USAGE}");
        return Ok(());
    }
    let config = crate::clip_delivery::config_root();
    let words: Vec<&str> = arguments.iter().map(String::as_str).collect();
    match words.as_slice() {
        [] | ["list"] => {
            list(false);
            Ok(())
        }
        ["--json"] | ["list", "--json"] => {
            list(true);
            Ok(())
        }
        ["find"] => {
            print_found(&find_all(), false);
            Ok(())
        }
        ["find", "--json"] => {
            print_found(&find_all(), true);
            Ok(())
        }
        ["rename", name, to] => {
            if let Some(problem) = arrival::name_problem(to) {
                return Err(console::usage(problem));
            }
            arrival::rename(&config, name, to).map_err(|why| not_saved(name, why))?;
            println!("\"{name}\" is now \"{to}\".");
            Ok(())
        }
        ["forget", name] => {
            arrival::forget(&config, name).map_err(|why| not_saved(name, why))?;
            println!("Forgot \"{name}\". Nothing on the reader changed; kobo pair saves it again.");
            Ok(())
        }
        ["eject"] => eject(None),
        ["eject", "--volume", volume] => eject(Some(Path::new(volume))),
        _ => Err(USAGE.to_owned()),
    }
}

/// The error for a name that is not saved, or the reason a change to one
/// that is saved could not be made.
fn not_saved(name: &str, why: Option<String>) -> String {
    why.unwrap_or_else(|| {
        let store = Store::load(&store_path()).unwrap_or_default();
        let known: Vec<&str> = store
            .readers
            .iter()
            .map(|reader| reader.nickname.as_str())
            .collect();
        crate::console::target(if known.is_empty() {
            format!(
                "No reader is saved as \"{name}\". {}",
                crate::targets::SAVE_A_READER
            )
        } else {
            format!(
                "No reader is saved as \"{name}\". Saved readers: {}.",
                known.join(", ")
            )
        })
    })
}

/// Where one saved reader answered, or that it did not.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Located {
    pub nickname: String,
    /// The address it answers from now; none when it was not found.
    pub address: Option<String>,
    pub via_tailscale: bool,
    /// The address it was saved at before, when it has moved.
    pub moved_from: Option<String>,
    /// Its battery, read in the login that found it. None when it was not
    /// found or reports no battery.
    pub battery: Option<crate::connect::Battery>,
}

impl Located {
    /// The answer as the window and `--json` are given it: names, addresses
    /// and the battery, never a serial.
    #[must_use]
    pub fn json(&self) -> serde_json::Value {
        serde_json::json!({
            "name": self.nickname,
            "address": self.address.as_deref().map(|address| if self.on_cable() {
                "cable"
            } else {
                address
            }),
            "via": self.address.as_ref().map(|_| if self.on_cable() { "cable" } else if self.via_tailscale { "tailscale" } else { "wifi" }),
            "moved_from": self.moved_from,
            "battery": self.battery.map(crate::connect::Battery::json),
        })
    }

    /// Whether the reader answered down its cable and not over a network.
    #[must_use]
    pub fn on_cable(&self) -> bool {
        self.address.as_deref().is_some_and(crate::cable::is_host)
    }
}

/// Looks for every saved reader on this network, saving any new address.
///
/// The same search a command makes before it acts on a reader by name: the
/// saved addresses first, then, only on a network the reader has been seen
/// on, every address that answers, matched by serial. Nothing is ever taken
/// for the reader because it is the first Kobo found.
#[must_use]
pub fn find_all() -> Vec<Located> {
    let store = Store::load(&store_path()).unwrap_or_default();
    store
        .readers
        .iter()
        .map(|reader| {
            let before = reader.addresses.first().cloned();
            let answer = crate::targets::look_now(&reader.nickname).ok();
            let battery = answer.as_ref().and_then(|answer| answer.battery);
            let address = answer.map(|answer| answer.address);
            // A reader can answer at an address saved earlier but not first,
            // and the search does not reorder those. Putting it first is what
            // makes the next search start there and stop calling it moved.
            // The cable is found by looking and never saved, so a reader on
            // it has not moved from anywhere.
            let on_cable = address.as_deref().is_some_and(crate::cable::is_host);
            if let Some(address) = address.as_ref().filter(|_| !on_cable) {
                keep_address(&store_path(), &reader.serial, address);
            }
            Located {
                nickname: reader.nickname.clone(),
                via_tailscale: address.as_deref().is_some_and(|host| {
                    reader.tunnel_at(host) || host.to_ascii_lowercase().ends_with(".ts.net")
                }),
                moved_from: before.filter(|before| {
                    !on_cable
                        && address
                            .as_ref()
                            .is_some_and(|now| now != before && !reader.tunnel_at(now))
                }),
                address,
                battery,
            }
        })
        .collect()
}

fn print_found(found: &[Located], as_json: bool) {
    if as_json {
        let readers: Vec<serde_json::Value> = found.iter().map(Located::json).collect();
        crate::console::Console::print_json("readers", &serde_json::json!({ "readers": readers }));
        return;
    }
    if found.is_empty() {
        println!("No reader is saved. {}", crate::targets::SAVE_A_READER);
        return;
    }
    for line in found_lines(found) {
        println!("{line}");
    }
}

/// One line per reader, names lined up.
fn found_lines(found: &[Located]) -> Vec<String> {
    let width = found
        .iter()
        .map(|reader| reader.nickname.chars().count())
        .max()
        .unwrap_or(0);
    found
        .iter()
        .map(|reader| {
            let name = format!("{:width$}", reader.nickname);
            let Some(address) = &reader.address else {
                return format!("{name}  offline. Wake your Kobo and check Wi-Fi or Tailscale.");
            };
            let mut line = if reader.on_cable() {
                format!("{name}  on the cable")
            } else if reader.via_tailscale {
                format!("{name}  {address} via Tailscale")
            } else {
                format!("{name}  {address}")
            };
            if let Some(before) = &reader.moved_from {
                let _ = write!(line, "  (was {before})");
            }
            if let Some(battery) = &reader.battery {
                let _ = write!(line, "  battery {}", battery.describe());
            }
            line
        })
        .collect()
}

fn list(as_json: bool) {
    let store = Store::load(&store_path()).unwrap_or_default();
    let default = match crate::targets::configured_default() {
        Some(crate::targets::DefaultReader::Nickname(name)) => Some(name),
        _ => None,
    };
    if as_json {
        // Names and addresses, and never a serial: the same answer the
        // window is given.
        let readers: Vec<serde_json::Value> = store
            .readers
            .iter()
            .map(|reader| {
                serde_json::json!({
                    "name": reader.nickname,
                    "address": reader.addresses.first(),
                    "paired": reader.paired,
                    "default": default.as_deref() == Some(reader.nickname.as_str()),
                })
            })
            .collect();
        crate::console::Console::print_json("readers", &serde_json::json!({ "readers": readers }));
        return;
    }
    if store.readers.is_empty() {
        println!("No reader is saved. {}", crate::targets::SAVE_A_READER);
        return;
    }
    let width = store
        .readers
        .iter()
        .map(|reader| reader.nickname.chars().count())
        .max()
        .unwrap_or(0);
    for reader in &store.readers {
        let address = reader
            .addresses
            .first()
            .map_or("no address yet", String::as_str);
        let chosen = if default.as_deref() == Some(reader.nickname.as_str()) {
            "  commands go here when no reader is named"
        } else {
            ""
        };
        println!("{:<width$}  {address}{chosen}", reader.nickname);
    }
}

/// Ejects the reader plugged in over USB, or the one at `volume`.
fn eject(volume: Option<&Path>) -> Result<(), String> {
    let mounted = crate::setup::mounted_readers();
    let chosen = match (volume, mounted.as_slice()) {
        (Some(volume), _) => mounted
            .iter()
            .find(|reader| reader.volume == volume)
            .ok_or_else(|| {
                crate::console::target(format!("No reader is mounted at {}.", volume.display()))
            })?,
        (None, [only]) => only,
        (None, []) => {
            return Err(crate::console::target(
                "No reader is plugged in and connected, so there is nothing to eject.",
            ))
        }
        (None, several) => {
            return Err(crate::console::usage(format!(
                "{} readers are plugged in. Say which with --volume: {}.",
                several.len(),
                several
                    .iter()
                    .map(|reader| reader.volume.display().to_string())
                    .collect::<Vec<_>>()
                    .join(", ")
            )))
        }
    };
    crate::setup::eject(&chosen.volume)?;
    println!("Ejected {}. It can be unplugged.", chosen.volume.display());
    Ok(())
}

/// Where the store lives: `$KOBO_CONFIG_DIR/readers`, else
/// `~/.config/kobo/readers`, beside the stream authority.
#[must_use]
pub fn store_path() -> PathBuf {
    if let Some(value) = std::env::var_os("KOBO_CONFIG_DIR") {
        return PathBuf::from(value).join("readers");
    }
    let home = kobo_abi::home_directory().unwrap_or_default();
    home.join(".config").join("kobo").join("readers")
}

/// Held while the saved readers are read, changed and written back as one
/// step.
///
/// The window's server answers its requests side by side, and each of
/// rename, forget and a look that found a reader at a new address is a
/// read, a change and a write. Two of them interleaved would have the
/// second write put back what the first had just changed. Another `kobo`
/// process is not held off by this, and does not need to be for the case
/// that matters: its own read and write are an instant apart, where a look
/// is seconds.
static CHANGING: std::sync::Mutex<()> = std::sync::Mutex::new(());

/// Takes [`CHANGING`] for as long as the answer is kept.
pub fn changing() -> std::sync::MutexGuard<'static, ()> {
    CHANGING
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// Keeps the address a look just found a saved reader at.
///
/// A look reads the saved readers, then waits on the network for seconds,
/// and used to write its own copy back when it was done. Whatever the owner
/// did meanwhile went with it: a reader renamed during the look had its old
/// name again, and one forgotten was saved again. So the store is read
/// afresh here and only the address is added to it, and only for a reader
/// that is still saved. Nothing is written when that changes nothing.
pub fn keep_address(path: &Path, serial: &str, address: &str) {
    let _held = changing();
    let Ok(mut latest) = Store::load(path) else {
        return;
    };
    let before = latest.render();
    // `remember` with no name adds nothing for a serial it does not know,
    // which is a reader forgotten since the look set out.
    latest.remember(serial, address, None);
    if latest.render() != before {
        // A store that cannot be written never blocks a reader that was
        // just found.
        let _ = latest.save(path);
    }
}

/// A disconnected reader may have no tunnel today. Keep the last address
/// for its next trip, replacing it only on proof from the same saved key.
pub fn learn_tunnel(config: &Path, identity: &crate::connect::Identity) {
    let (Some(ip), Some(key)) = (identity.tailscale, identity.host_key.as_deref()) else {
        return;
    };
    let _held = changing();
    let keys = crate::reader_keys::Keys::load(&crate::reader_keys::path_in(config));
    if keys.of(&identity.serial) != Some(key) {
        return;
    }
    let path = config.join("readers");
    let Ok(mut store) = Store::load(&path) else {
        return;
    };
    if let Some(reader) = store
        .readers
        .iter_mut()
        .find(|r| r.serial == identity.serial)
    {
        if reader.tailscale != Some(ip) {
            reader.tailscale = Some(ip);
            let _ = store.save(&path);
        }
    }
}

/// Resolves a saved nickname to an address that provably is that reader.
///
/// Stored addresses are tried first, but an answer is accepted only when the
/// serial behind it matches: an address is a lease, not an identity. When
/// none of them answers as this reader, the local network is swept and the
/// serial is looked up fresh, which is how a reader is found after its
/// address changed. Nothing here ever falls back to the first reader found.
///
/// While waiting for a sleeping reader, check the tunnel again as well
/// as the local network. A reader travelling abroad can wake on either.
///
/// `probe` reads the serial answering at one address; `sweep` reads every
/// serial answering on the local network beside its address.
pub fn resolve_saved(
    store: &mut Store,
    nickname: &str,
    probe: impl FnMut(&str) -> Option<String>,
    sweep: impl FnMut() -> Vec<(String, String)>,
    pause: impl FnMut() -> bool,
) -> Result<String, String> {
    resolve_with_tunnel(store, nickname, SavedReader::tunnel, probe, sweep, pause)
}

pub(crate) fn resolve_with_tunnel(
    store: &mut Store,
    nickname: &str,
    mut route: impl FnMut(&SavedReader) -> Option<String>,
    mut probe: impl FnMut(&str) -> Option<String>,
    mut sweep: impl FnMut() -> Vec<(String, String)>,
    mut pause: impl FnMut() -> bool,
) -> Result<String, String> {
    let Some(reader) = store.find(nickname) else {
        let known = store
            .readers
            .iter()
            .map(|reader| reader.nickname.as_str())
            .collect::<Vec<_>>();
        if known.is_empty() {
            return Err(crate::console::target(format!(
                "No reader is saved as \"{nickname}\". {}",
                crate::targets::SAVE_A_READER
            )));
        }
        return Err(crate::console::target(format!(
            "No reader is saved as \"{nickname}\". Saved readers: {}.",
            known.join(", ")
        )));
    };
    let serial = reader.serial.clone();
    crate::reader_keys::clear_refused(&serial);
    let tunnel = route(reader);
    for address in tunnel.iter().chain(&reader.addresses) {
        if probe(address).as_deref() == Some(serial.as_str()) {
            return Ok(address.clone());
        }
    }
    let mut waited = false;
    let seen = loop {
        let found = sweep();
        if let Some((address, _)) = found.iter().find(|(_, found)| *found == serial) {
            store.remember(&serial, address, None);
            return Ok(address.clone());
        }
        if !pause() {
            break found.len();
        }
        waited = true;
        // A Kobo waking away from home will never appear in a LAN sweep.
        if let Some(address) = route(reader) {
            if probe(&address).as_deref() == Some(serial.as_str()) {
                return Ok(address);
            }
        }
    };
    // Something said it was this reader and could not prove it. That is
    // the answer, and it is not "asleep": waking the reader changes nothing
    // about a stranger holding its address.
    if let Some(host) = crate::reader_keys::refused(&serial) {
        return Err(crate::reader_keys::refusal(&host, nickname));
    }
    let error = crate::targets::not_answering(Some(nickname), waited);
    Err(crate::console::Console::with_details(
        error,
        &format!(
            "serial {}…; tried saved addresses [{}]; the last sweep saw {seen} Kobo(s)",
            serial.get(..4).unwrap_or(&serial),
            store
                .find(nickname)
                .map(|r| r.addresses.join(", "))
                .unwrap_or_default(),
        ),
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// What `kobo readers find` prints: the address now, the one it moved
    /// from, or that it was not found, with the names lined up, and the
    /// battery of a reader that was found and reports one.
    #[test]
    fn found_readers_say_where_they_are_where_they_were_and_their_battery() {
        let found = [
            Located {
                nickname: "clara".into(),
                via_tailscale: false,
                address: Some("192.168.1.23".into()),
                moved_from: Some("192.168.1.11".into()),
                battery: Some(crate::connect::Battery {
                    percent: 64,
                    charging: true,
                }),
            },
            Located {
                nickname: "libra2".into(),
                via_tailscale: false,
                address: Some("192.168.1.40".into()),
                moved_from: None,
                battery: Some(crate::connect::Battery {
                    percent: 20,
                    charging: false,
                }),
            },
            Located {
                nickname: "forma".into(),
                via_tailscale: false,
                address: Some("192.168.1.41".into()),
                moved_from: None,
                battery: None,
            },
            Located {
                nickname: "sage".into(),
                via_tailscale: false,
                address: None,
                moved_from: None,
                battery: None,
            },
            Located {
                nickname: "nia".into(),
                via_tailscale: false,
                address: Some("usb-nia".into()),
                moved_from: None,
                battery: Some(crate::connect::Battery {
                    percent: 71,
                    charging: true,
                }),
            },
        ];
        assert_eq!(
            found_lines(&found),
            [
                "clara   192.168.1.23  (was 192.168.1.11)  battery 64%, charging",
                "libra2  192.168.1.40  battery 20%",
                "forma   192.168.1.41",
                "sage    offline. Wake your Kobo and check Wi-Fi or Tailscale.",
                "nia     on the cable  battery 71%, charging",
            ]
        );
        assert_eq!(
            found[0].json(),
            serde_json::json!({
                "name": "clara",
                "address": "192.168.1.23",
                "via": "wifi",
                "moved_from": "192.168.1.11",
                "battery": {"percent": 64, "charging": true},
            })
        );
        assert_eq!(
            found[3].json(),
            serde_json::json!({
                "name": "sage", "address": null, "via": null, "moved_from": null, "battery": null,
            })
        );
        // A reader on the cable is said to be there in words, not by the
        // host this program spells for it.
        assert_eq!(
            found[4].json(),
            serde_json::json!({
                "name": "nia",
                "address": "cable",
                "via": "cable",
                "moved_from": null,
                "battery": {"percent": 71, "charging": true},
            })
        );
    }

    #[test]
    fn the_help_says_which_verb_reads_the_battery_and_which_does_not() {
        let list =
            &USAGE[USAGE.find("\n  list ").expect("list")..USAGE.find("\n  find ").expect("find")];
        assert!(list.contains("no battery level"), "{list}");
        let find = &USAGE
            [USAGE.find("\n  find ").expect("find")..USAGE.find("\n  rename ").expect("rename")];
        assert!(find.contains("battery level"), "{find}");
        assert!(find.contains("\"charging\""), "{find}");
        assert!(find.contains("\"cable\""), "{find}");
        assert!(find.contains("\"tailscale\""), "{find}");
    }

    fn words(input: &[&str]) -> Vec<String> {
        input.iter().map(|&word| word.to_owned()).collect()
    }

    #[test]
    fn a_readers_line_that_is_not_one_of_its_four_verbs_is_a_usage_mistake() {
        for line in [
            &["rename", "kobo"][..],
            &["forget"],
            &["forget", "kobo", "study"],
            &["eject", "--volume"],
            &["list", "--all"],
            &["delete", "kobo"],
        ] {
            let error = command(&words(line)).expect_err("a mistake");
            assert_eq!(
                crate::console::category_of(&error),
                crate::console::EXIT_USAGE,
                "{line:?}: {error}"
            );
        }
    }

    #[test]
    fn a_name_that_could_be_read_as_an_option_or_an_address_is_refused_before_anything_is_changed()
    {
        for name in ["-x", "a=b", "192.168.1.20", ""] {
            let error = command(&words(&["rename", "kobo", name])).expect_err("refused");
            assert_eq!(
                crate::console::category_of(&error),
                crate::console::EXIT_USAGE,
                "{name:?}: {error}"
            );
        }
    }

    #[test]
    fn every_verb_in_the_usage_is_explained() {
        for verb in ["list", "rename", "forget", "eject"] {
            assert!(
                USAGE.contains(&format!("\n  {verb} ")),
                "{verb} is in the usage and never explained"
            );
        }
    }

    #[test]
    fn a_reader_is_known_to_have_been_on_a_network_only_by_an_address_inside_it() {
        let reader = SavedReader {
            nickname: "kobo".to_owned(),
            serial: "N111".to_owned(),
            addresses: vec!["192.168.1.20".to_owned(), "kobo.tailnet.ts.net".to_owned()],
            tailscale: None,
            paired: true,
        };
        assert!(reader.seen_on("192.168.1"));
        assert!(
            !reader.seen_on("192.168.10"),
            "a longer number is another network"
        );
        assert!(!reader.seen_on("192.168"));
        assert!(!reader.seen_on("10.0.0"));
    }

    fn store() -> Store {
        Store::parse(
            "reader = clara\nserial = N365410043013\naddress = 192.168.1.23\npaired = yes\n\n\
             reader = beckett\nserial = N418999999999\naddress = 192.168.1.40\npaired = no\n",
        )
    }

    /// The saved readers in a folder of this test's own.
    fn saved_at(name: &str) -> PathBuf {
        let folder =
            std::env::temp_dir().join(format!("kobo-readers-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&folder);
        let path = folder.join("readers");
        store().save(&path).expect("the store is saved");
        path
    }

    #[test]
    fn only_a_saved_key_can_teach_or_replace_a_tunnel() {
        let path = saved_at("tailscale");
        let config = path.parent().unwrap();
        let mut answer =
            crate::connect::Identity::parse("serial=N365410043013\ntailscale=100.87.0.7\n");
        let key = "ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIKeyOfTheClara";
        answer.host_key = Some(key.to_owned());
        learn_tunnel(config, &answer);
        assert_eq!(Store::load(&path).unwrap(), store());
        crate::reader_keys::pin_in(config, &answer.serial, Some(key)).unwrap();
        learn_tunnel(config, &answer);
        let known = Store::load(&path).unwrap();
        assert!(known.readers[0].tunnel_at("100.87.0.7"));
        assert!(known.readers[1].tailscale.is_none());
        assert_eq!(
            crate::reader_keys::pinned_in(config, "100.87.0.7"),
            Some(answer.serial.clone())
        );
        keep_address(&path, &answer.serial, "100.87.0.7");
        answer.tailscale = Some("100.87.0.8".parse().unwrap());
        answer.host_key = Some("ssh-ed25519 stranger".to_owned());
        learn_tunnel(config, &answer);
        assert_eq!(Store::load(&path).unwrap(), known);
        answer.host_key = Some(key.to_owned());
        learn_tunnel(config, &answer);
        let updated = Store::load(&path).unwrap();
        assert!(updated.readers[0].tunnel_at("100.87.0.8"));
        assert_eq!(updated.readers[0].addresses, ["192.168.1.23"]);
        assert_eq!(crate::reader_keys::pinned_in(config, "100.87.0.7"), None);
        Store::default().save(&path).unwrap();
        learn_tunnel(config, &answer);
        assert!(Store::load(&path).unwrap().readers.is_empty());
        std::fs::remove_dir_all(config).unwrap();
    }

    #[test]
    fn a_travelling_reader_can_wake_after_the_first_lookup() {
        let mut routes = [None, Some("100.88.1.4".to_owned())].into_iter();
        let mut attempts = Vec::new();
        let found = resolve_with_tunnel(
            &mut store(),
            "clara",
            |_| routes.next().unwrap(),
            |host| {
                attempts.push(host.to_owned());
                (host == "100.88.1.4").then(|| "N365410043013".to_owned())
            },
            Vec::new,
            || true,
        )
        .unwrap();
        assert_eq!(found, "100.88.1.4");
        assert_eq!(attempts, ["192.168.1.23", "100.88.1.4"]);
    }

    #[test]
    fn the_tunnel_is_first_but_must_answer_as_the_right_reader() {
        for away in [true, false] {
            let mut attempts = Vec::new();
            let found = resolve_with_tunnel(
                &mut store(),
                "clara",
                |_| Some("100.88.1.4".to_owned()),
                |host| {
                    attempts.push(host.to_owned());
                    Some(
                        if away || host == "192.168.1.23" {
                            "N365410043013"
                        } else {
                            "N418999999999"
                        }
                        .to_owned(),
                    )
                },
                || panic!("no sweep"),
                || false,
            )
            .unwrap();
            assert_eq!(attempts[0], "100.88.1.4");
            assert_eq!(found, if away { "100.88.1.4" } else { "192.168.1.23" });
            assert_eq!(attempts.len(), if away { 1 } else { 2 });
        }
    }

    #[test]
    fn a_reader_renamed_while_it_was_being_looked_for_keeps_its_new_name_and_gains_the_address() {
        let path = saved_at("renamed");
        // The look reads the store, and the owner renames the reader while
        // it is out on the network.
        let looked_in = Store::load(&path).unwrap();
        let mut renamed = Store::load(&path).unwrap();
        renamed.readers[0].nickname = "bedside".to_owned();
        renamed.save(&path).unwrap();

        let serial = &looked_in.find("clara").unwrap().serial;
        keep_address(&path, serial, "192.168.1.99");
        let now = Store::load(&path).unwrap();
        assert!(now.find("clara").is_none(), "the old name is not put back");
        assert_eq!(now.find("bedside").unwrap().addresses[0], "192.168.1.99");
        let _ = std::fs::remove_dir_all(path.parent().unwrap());
    }

    #[test]
    fn a_reader_forgotten_while_it_was_being_looked_for_is_not_saved_again() {
        let path = saved_at("forgotten");
        let looked_in = Store::load(&path).unwrap();
        let mut forgotten = Store::load(&path).unwrap();
        forgotten
            .readers
            .retain(|reader| reader.nickname != "clara");
        forgotten.save(&path).unwrap();

        let serial = &looked_in.find("clara").unwrap().serial;
        keep_address(&path, serial, "192.168.1.99");
        let now = Store::load(&path).unwrap();
        assert_eq!(now, forgotten);
        let _ = std::fs::remove_dir_all(path.parent().unwrap());
    }

    #[test]
    fn a_reader_found_where_it_already_was_writes_nothing() {
        let path = saved_at("unmoved");
        // A file that cannot be written shows whether anything tried.
        let mut locked = std::fs::metadata(&path).unwrap().permissions();
        locked.set_readonly(true);
        std::fs::set_permissions(&path, locked).unwrap();
        let before = std::fs::metadata(&path).unwrap().modified().unwrap();
        keep_address(&path, "N365410043013", "192.168.1.23");
        assert_eq!(
            std::fs::metadata(&path).unwrap().modified().unwrap(),
            before
        );
        assert_eq!(Store::load(&path).unwrap(), store());
        let _ = std::fs::remove_dir_all(path.parent().unwrap());
    }

    #[test]
    fn a_store_round_trips() {
        let parsed = store();
        assert_eq!(parsed.readers.len(), 2);
        assert_eq!(parsed.find("clara").unwrap().serial, "N365410043013");
        assert!(parsed.find("clara").unwrap().paired);
        assert_eq!(Store::parse(&parsed.render()), parsed);
    }

    #[test]
    fn remembering_moves_the_fresh_address_first_and_keeps_the_record() {
        let mut store = store();
        store.remember("N365410043013", "192.168.1.99", None);
        let clara = store.find("clara").unwrap();
        assert_eq!(clara.addresses[0], "192.168.1.99");
        assert_eq!(clara.addresses.len(), 2);
        assert!(clara.paired, "a new lease must not forget the pairing");
        assert_eq!(store.readers.len(), 2, "a new lease is not a new reader");
    }

    #[test]
    fn new_home_leases_never_push_out_a_tailnet_address_or_name() {
        let mut store = Store::default();
        store.remember("N1234", "192.168.1.20", Some("kobo"));
        // Paired over the tailnet once, by address and by name.
        store.remember("N1234", "100.64.0.7", None);
        store.remember("N1234", "kobo-cobalt.example.ts.net", None);
        // Then a month at home, with a new lease every few days.
        for last in 21..40 {
            store.remember("N1234", &format!("192.168.1.{last}"), None);
        }
        let addresses = &store.find("kobo").expect("saved").addresses;
        assert_eq!(
            addresses,
            &[
                "192.168.1.39",
                "192.168.1.38",
                "kobo-cobalt.example.ts.net",
                "100.64.0.7"
            ]
        );
        // With nothing but steady addresses, the oldest still goes.
        let mut steady = Store::default();
        for name in ["a.ts.net", "b.ts.net", "c.ts.net", "d.ts.net", "e.ts.net"] {
            steady.remember("N9", name, Some("study"));
        }
        assert_eq!(
            steady.find("study").expect("saved").addresses,
            ["e.ts.net", "d.ts.net", "c.ts.net", "b.ts.net"]
        );
    }

    #[test]
    fn only_addresses_a_home_router_hands_out_count_as_leases() {
        for lease in ["192.168.1.20", "10.0.0.5", "172.16.4.4", "169.254.3.3"] {
            assert!(is_home_lease(lease), "{lease}");
        }
        for steady in [
            "100.64.0.7",
            "100.101.102.103",
            "kobo-cobalt",
            "kobo-cobalt.example.ts.net",
            "fd7a:115c:a1e0::7",
            "203.0.113.9",
        ] {
            assert!(!is_home_lease(steady), "{steady}");
        }
    }

    #[test]
    fn a_new_serial_needs_a_nickname_to_be_remembered() {
        let mut store = Store::default();
        store.remember("N365410043013", "192.168.1.23", None);
        assert!(store.readers.is_empty());
        store.record_pairing("N365410043013", "192.168.1.23", Some("clara"));
        assert!(store.find("clara").unwrap().paired);
    }

    #[test]
    fn naming_a_reader_again_renames_it_and_keeps_its_pairing() {
        let mut store = store();
        store
            .name("N365410043013", "192.168.1.99", "study")
            .expect("its own serial may take a new name");
        assert!(store.find("clara").is_none());
        let study = store.find("study").unwrap();
        assert_eq!(study.addresses[0], "192.168.1.99");
        assert!(study.paired, "a new name must not forget the pairing");
        assert_eq!(store.readers.len(), 2);
    }

    #[test]
    fn a_name_another_reader_holds_is_refused_and_nothing_is_saved() {
        let mut store = store();
        let before = store.clone();
        let error = store
            .name("N500000000001", "192.168.1.50", "clara")
            .expect_err("clara is somebody else");
        assert_eq!(
            crate::console::category_of(&error),
            crate::console::EXIT_USAGE
        );
        assert!(error.contains("kobo pair NAME"), "{error}");
        assert_eq!(store, before);

        store
            .name("N500000000001", "192.168.1.50", "kitchen")
            .expect("a free name is taken");
        assert_eq!(store.find("kitchen").unwrap().serial, "N500000000001");
    }

    #[test]
    fn resolution_accepts_only_the_right_serial_at_a_saved_address() {
        let mut store = store();
        let wrong = resolve_saved(
            &mut store,
            "clara",
            |_| Some("N418999999999".to_owned()),
            Vec::new,
            || false,
        );
        assert!(
            wrong.is_err(),
            "somebody else's reader at the old lease is not clara"
        );
        let right = resolve_saved(
            &mut store,
            "clara",
            |a| (a == "192.168.1.23").then(|| "N365410043013".to_owned()),
            Vec::new,
            || false,
        );
        assert_eq!(right.unwrap(), "192.168.1.23");
    }

    #[test]
    fn resolution_finds_the_serial_after_its_address_changed() {
        let mut store = store();
        let found = resolve_saved(
            &mut store,
            "clara",
            |_| None,
            || {
                vec![
                    ("192.168.1.40".to_owned(), "N418999999999".to_owned()),
                    ("192.168.1.71".to_owned(), "N365410043013".to_owned()),
                ]
            },
            || false,
        );
        assert_eq!(found.unwrap(), "192.168.1.71");
        assert_eq!(store.find("clara").unwrap().addresses[0], "192.168.1.71");
    }

    #[test]
    fn an_unknown_name_is_a_target_error_that_names_the_known_readers() {
        let mut store = store();
        let error = resolve_saved(&mut store, "nobody", |_| None, Vec::new, || false).unwrap_err();
        assert!(error.starts_with("target: "), "{error}");
        assert!(error.contains("clara, beckett"), "{error}");
    }

    #[test]
    fn a_missing_reader_is_a_target_error_that_says_to_wake_it() {
        let mut store = store();
        let error = resolve_saved(&mut store, "clara", |_| None, Vec::new, || false).unwrap_err();
        assert!(error.starts_with("target: "), "{error}");
        assert!(error.contains("\"clara\" is not answering"), "{error}");
        assert!(error.contains("Wake your Kobo"), "{error}");
        assert!(error.contains("Tailscale"), "{error}");
        assert!(error.contains("USB data cable"), "{error}");
        assert!(!error.contains("router"), "{error}");
    }

    #[test]
    fn a_reader_that_wakes_during_the_wait_is_found_without_running_again() {
        let mut store = store();
        let mut sweeps = 0;
        let mut pauses = 0;
        let found = resolve_saved(
            &mut store,
            "clara",
            |_| None,
            || {
                sweeps += 1;
                if sweeps < 3 {
                    Vec::new()
                } else {
                    vec![("192.168.1.80".to_owned(), "N365410043013".to_owned())]
                }
            },
            || {
                pauses += 1;
                true
            },
        );
        assert_eq!(found.unwrap(), "192.168.1.80");
        assert_eq!(pauses, 2, "one pause between each of the three sweeps");
    }

    #[test]
    fn the_wait_ends_when_its_time_is_spent() {
        let mut store = store();
        let mut sweeps = 0;
        let mut left = 3;
        let error = resolve_saved(
            &mut store,
            "clara",
            |_| None,
            || {
                sweeps += 1;
                Vec::new()
            },
            || {
                left -= 1;
                left > 0
            },
        )
        .unwrap_err();
        assert_eq!(sweeps, 3);
        assert_eq!(
            crate::console::category_of(&error),
            crate::console::EXIT_TARGET
        );
    }

    #[test]
    fn a_name_on_a_computer_with_nothing_saved_says_how_to_save_one() {
        let mut empty = Store::default();
        let error = resolve_saved(&mut empty, "clara", |_| None, Vec::new, || false).unwrap_err();
        assert!(error.contains("\"clara\""), "{error}");
        assert!(error.contains(crate::targets::SAVE_A_READER), "{error}");
    }
}
