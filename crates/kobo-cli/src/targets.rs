//! One answer to "act on what?": the simulator on this computer, a reader at
//! a network address, or a reader saved under a name.
//!
//! Every command that asks parses through [`TargetArgs`], so the flags,
//! their spelling and their errors stay identical no matter which verb is in
//! front of them. A command that can only work on one kind of target says so
//! through the same resolver rather than growing its own dialect.

/// What a command acts on.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Target {
    /// The simulator on this computer.
    Simulator,
    /// A reader at this network address, named for this invocation only.
    Address(String),
    /// A reader saved under this name. The name becomes an address through
    /// [`resolve_nickname`], never through a silent first-reader guess.
    Nickname(String),
}

/// The target flags found on one command line.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct TargetArgs {
    simulator: bool,
    device: Option<String>,
    reader: Option<String>,
}

/// The target flags as every usage line spells them: `--sim` for the
/// simulator, `--device IP` (or `-s IP`, the spelling adb hands already know)
/// for a reader by address, `--reader NAME` for a saved reader.
///
/// A macro rather than a constant so that companion usage lines can splice it
/// into their own `concat!`, which takes literals only. Seventeen of them used
/// to spell the flags by hand as `(--sim | --device IP)`, which read as
/// required and never mentioned the saved reader that makes them optional.
macro_rules! target_flags {
    () => {
        "--sim | --device IP | --reader NAME"
    };
}
pub(crate) use target_flags;

/// The flags as an optional choice, the way a usage line shows them.
macro_rules! target_choice {
    () => {
        concat!("[", $crate::targets::target_flags!(), "]")
    };
}
pub(crate) use target_choice;

/// The line every companion usage ends with, saying where a command with no
/// target goes. Help that shows the flags without this is help that sends
/// owners hunting for an address they no longer need.
macro_rules! saved_reader_note {
    () => {
        "With no target, it goes to the reader kobo setup saved."
    };
}
pub(crate) use saved_reader_note;

/// [`target_flags`] as a value, for errors built at run time.
pub const TARGET_FLAGS: &str = target_flags!();

/// The step that saves a reader, for every message that finds none.
pub const SAVE_A_READER: &str = "Run kobo setup with the reader plugged in, or kobo pair.";

/// What a command that needs a reader says when this computer has none.
pub const NO_READER_SAVED: &str =
    "No reader saved. Run kobo setup with the reader plugged in, or kobo pair.";

/// How long a command waits for a saved reader that is not answering.
///
/// The usual cause is a reader asleep on the desk, and pressing its power
/// button brings it back onto Wi-Fi in well under a minute. Long enough to
/// walk over and press it, short enough that a reader that is really gone
/// still gets a prompt answer.
pub const WAKE_WAIT: std::time::Duration = std::time::Duration::from_secs(60);

/// How long between looks while waiting for a reader to wake.
const WAKE_INTERVAL: std::time::Duration = std::time::Duration::from_secs(5);

/// The error for a command line that names no target when none can be
/// chosen for it: no reader saved at all, or several and none named.
#[must_use]
pub fn missing_reader(saved: &[&str]) -> String {
    match saved {
        [] => crate::console::target(NO_READER_SAVED),
        several => crate::console::target(format!(
            "{} readers are saved: {}. Name one with --reader NAME.",
            several.len(),
            several.join(", ")
        )),
    }
}

/// The one next step for a reader that does not answer.
///
/// Asleep is by far the most common reason, and the fix is on the desk, not
/// in the router: the owner presses power and the reader rejoins Wi-Fi.
#[must_use]
pub fn wake_step(name: Option<&str>) -> String {
    match name {
        Some(name) => format!("Wake \"{name}\" (press power) and check Wi-Fi in Cobalt Settings."),
        None => "Wake the reader (press power) and check Wi-Fi in Cobalt Settings.".to_owned(),
    }
}

/// What is printed once, when a wait for a sleeping reader begins.
#[must_use]
pub fn waiting_for(name: Option<&str>) -> String {
    format!(
        "{} Waiting up to {} s.",
        wake_step(name),
        WAKE_WAIT.as_secs()
    )
}

/// The error for a reader that did not answer.
///
/// `waited` says whether the minute was spent waiting for it, which only
/// happens with a person at the terminal to press the power button. A script
/// is told at once, in words that do not claim a wait that never happened.
#[must_use]
pub fn not_answering(name: Option<&str>, waited: bool) -> String {
    let seconds = WAKE_WAIT.as_secs();
    let silence = match (name, waited) {
        (Some(name), true) => format!("\"{name}\" did not answer within {seconds} s."),
        (Some(name), false) => format!("\"{name}\" is not answering."),
        (None, true) => format!("No reader answered within {seconds} s."),
        (None, false) => "No reader is answering.".to_owned(),
    };
    crate::console::target(format!(
        "{silence} Wake your Kobo. Check that both devices are on the same Wi-Fi network or connected to Tailscale. \
         You can also use a USB data cable."
    ))
}

/// A pause for a wait on a sleeping reader: says what to do the first time,
/// then waits out one interval, and answers false once [`WAKE_WAIT`] is spent.
///
/// The wait happens only with somebody there to wake the reader, which is a
/// terminal on both stdin and stderr. A script or CI job gets false at once
/// and fails fast with the same next step in its error: the quality scripts
/// run `kobo stream init` with no reader on the network, and a minute spent
/// waiting for a button nobody will press is a minute their timeout kills.
pub fn wake_pause(name: Option<&str>) -> impl FnMut() -> bool + '_ {
    wake_pause_when(
        name,
        somebody_is_there(),
        |line| eprintln!("{line}"),
        std::thread::sleep,
    )
}

/// [`wake_pause`] with the decision, the output and the clock passed in, so
/// both paths can be tested without a terminal or a minute to spare.
pub(crate) fn wake_pause_when<'a>(
    name: Option<&'a str>,
    present: bool,
    mut say: impl FnMut(String) + 'a,
    mut sleep: impl FnMut(std::time::Duration) + 'a,
) -> impl FnMut() -> bool + 'a {
    let mut deadline = None;
    move || {
        if !present {
            return false;
        }
        let deadline = *deadline.get_or_insert_with(|| {
            say(waiting_for(name));
            std::time::Instant::now() + WAKE_WAIT
        });
        if std::time::Instant::now() >= deadline {
            return false;
        }
        sleep(WAKE_INTERVAL);
        true
    }
}

impl TargetArgs {
    /// Pulls the target flags out of `arguments`, wherever they appear, and
    /// returns them beside the arguments that are left.
    ///
    /// An unknown argument is not an error here; it belongs to the command,
    /// whose own parser refuses what it does not know. A repeated flag is
    /// left in the rest as well, where the command's usage line names it as
    /// the mistake it is.
    pub fn parse(arguments: &[String]) -> Result<(Self, Vec<String>), String> {
        let mut target = Self::default();
        let mut rest = Vec::new();
        let mut arguments = arguments.iter();
        while let Some(argument) = arguments.next() {
            match argument.as_str() {
                "--sim" if !target.simulator => target.simulator = true,
                "--device" | "-s" if target.device.is_none() => {
                    let value = arguments
                        .next()
                        .ok_or_else(|| crate::console::usage("--device takes a host"))?;
                    target.device = Some(value.clone());
                }
                "--reader" if target.reader.is_none() => {
                    let value = arguments
                        .next()
                        .ok_or_else(|| crate::console::usage("--reader takes a name"))?;
                    target.reader = Some(value.clone());
                }
                _ => rest.push(argument.clone()),
            }
        }
        Ok((target, rest))
    }

    /// Whether any target flag was given at all.
    pub fn is_empty(&self) -> bool {
        !self.simulator && self.device.is_none() && self.reader.is_none()
    }

    /// The one target the flags name.
    ///
    /// None and several are both usage mistakes. Picking a reader silently
    /// is how content lands on the wrong one, and a command line that names
    /// two targets is a misunderstanding to send back, not to arbitrate.
    pub fn resolve(&self) -> Result<Target, String> {
        match (&self.simulator, &self.device, &self.reader) {
            (true, None, None) => Ok(Target::Simulator),
            (false, Some(host), None) => Ok(Target::Address(host.clone())),
            (false, None, Some(name)) => Ok(Target::Nickname(name.clone())),
            (false, None, None) => Err(crate::console::usage(format!(
                "choose a target ({TARGET_FLAGS})"
            ))),
            _ => Err(crate::console::usage(format!(
                "choose one target, not several ({TARGET_FLAGS})"
            ))),
        }
    }
}

/// A large copy over SSH plus the userspace tunnel can saturate a reader.
/// Try one known address on this LAN before normal discovery. The same
/// host key and serial checks apply even when the lease looks familiar.
pub(crate) fn resolve_backup(name: &str) -> Result<String, String> {
    let store = crate::readers::Store::load(&crate::readers::store_path())?;
    let direct = store
        .find(name)
        .filter(|reader| reader.tailscale.is_some())
        .and_then(|reader| {
            crate::reader_keys::kept(&reader.serial)?;
            backup_on_lan(reader, &crate::connect::local_subnet()?, probe_if_answering)
        });
    direct.map_or_else(|| resolve_nickname(name), Ok)
}

fn backup_on_lan(
    reader: &crate::readers::SavedReader,
    subnet: &str,
    probe: impl FnOnce(&str) -> Option<String>,
) -> Option<String> {
    let address = reader.addresses.iter().find(|host| {
        crate::readers::is_home_lease(host)
            && host.rsplit_once('.').is_some_and(|(net, _)| net == subnet)
    })?;
    (probe(address).as_deref() == Some(reader.serial.as_str())).then(|| address.clone())
}

/// Turns a saved reader's name into its network address.
///
/// Resolution goes through the saved-reader store and accepts an address
/// only when the serial behind it is the saved one: an address is a lease,
/// not an identity, and the first reader to answer is never a substitute for
/// the one that was named. A reader that does not answer is given a minute to
/// be woken, with the step that wakes it, before the miss becomes an error.
pub fn resolve_nickname(name: &str) -> Result<String, String> {
    if let Some(answer) = on_the_cable(name, Network::Ask) {
        return Ok(answer.address);
    }
    let path = crate::readers::store_path();
    let mut store = crate::readers::Store::load(&path)?;
    // Something answered at a saved address, which is why the cable was
    // not used above, and it may turn out not to be the reader: a lease
    // that has changed hands. The cable is tried again once that is known
    // and before anybody is asked to wake a reader that is plugged in.
    let on_cable = std::cell::RefCell::new(None);
    let saved = store.find(name).cloned();
    let resolved = crate::readers::resolve_saved(
        &mut store,
        name,
        probe_if_answering,
        || sweep_serials(saved.as_ref()),
        cable_before_waking(
            &on_cable,
            || on_the_cable(name, Network::Tried),
            wake_pause(Some(name)),
        ),
    );
    if let Some(answer) = on_cable.into_inner() {
        return Ok(answer.address);
    }
    let address = resolved?;
    // A re-identified address is worth keeping. It is added to the store
    // as it is now, not written back with this look's older copy of it.
    keep_found(&path, &store, name, &address);
    Ok(address)
}

/// A pause for [`crate::readers::resolve_saved`] that tries the cable once,
/// the first time the network has come up empty, and only waits for the
/// reader to be woken when it is not there either. A reader found on the
/// cable is left in `found` and ends the waiting.
fn cable_before_waking<'a>(
    found: &'a std::cell::RefCell<Option<Answer>>,
    mut cable: impl FnMut() -> Option<Answer> + 'a,
    mut wait: impl FnMut() -> bool + 'a,
) -> impl FnMut() -> bool + 'a {
    let mut tried = false;
    move || {
        if !tried {
            tried = true;
            if let Some(answer) = cable() {
                *found.borrow_mut() = Some(answer);
                return false;
            }
        }
        wait()
    }
}

/// Keeps where the reader this look knew as `name` was found, by its serial,
/// so a reader renamed while the look was out keeps both its new name and
/// its new address.
fn keep_found(
    path: &std::path::Path,
    looked_in: &crate::readers::Store,
    name: &str,
    address: &str,
) {
    if let Some(reader) = looked_in.find(name) {
        crate::readers::keep_address(path, &reader.serial, address);
    }
}

/// [`resolve_nickname`] for when nobody is there to wake the reader and
/// somebody is waiting to hear whether it is awake.
///
/// A clip sent from a browser and a book dropped on the window both end the
/// same way when the reader is asleep: the thing is kept and goes later. So
/// the question is not whether the reader can be found if it is given time,
/// but whether it is plainly awake now, and that is asked the quick way. Its
/// saved addresses are knocked on together, the network it was last on is
/// looked across once with no second look at what is silent, and nothing is
/// waited for. A reader dozing through that is taken for asleep, which costs
/// it a wait until the next look by whatever is watching the queue, where
/// the slow way cost every send to a sleeping reader half a minute.
pub fn resolve_nickname_now(name: &str) -> Result<String, String> {
    look_now(name).map(|answer| answer.address)
}

/// Where a saved reader answered, and what its battery said in the same
/// login.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Answer {
    pub address: String,
    /// None when the reader reports no battery. Never carried from one look
    /// to the next, so it is only ever as old as the address beside it.
    pub battery: Option<crate::connect::Battery>,
}

/// [`resolve_nickname_now`], keeping the battery the login that read the
/// serial also read.
pub fn look_now(name: &str) -> Result<Answer, String> {
    if let Some(answer) = on_the_cable(name, Network::Ask) {
        return Ok(answer);
    }
    // Whatever answered at its addresses was not the reader. The cable is
    // still a way to it.
    look_on_the_network(name, true).or_else(|error| on_the_cable(name, Network::Tried).ok_or(error))
}

/// Whether the network still has to be asked before the cable is used.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Network {
    Ask,
    Tried,
}

pub(crate) fn usb_only(name: &str) -> Result<String, String> {
    on_the_cable(name, Network::Tried)
        .map(|answer| answer.address)
        .ok_or_else(|| "Connect the saved reader with a USB data cable and open Cobalt.".to_owned())
}

/// A saved reader that is plugged into this computer and is not answering
/// on a network, at its host on the cable.
///
/// The network comes first for a reader that is on both. It is the way
/// every command has always gone, and an update that restarts Cobalt takes
/// the cable link down with it for a few seconds where Wi-Fi stays up. But
/// it is asked once and quickly: with a cable in there is somewhere else to
/// go, so a radio dozing through the first knock is not waited for.
///
/// The reader on the line proves itself by its kept host key, so a line
/// that is some other device, or a reader this computer has no key for, is
/// simply not an answer.
fn on_the_cable(name: &str, network: Network) -> Option<Answer> {
    let store = crate::readers::Store::load(&crate::readers::store_path()).ok()?;
    let reader = store.find(name)?;
    crate::cable::line_of(&reader.serial)?;
    if network == Network::Ask
        && !crate::connect::answering_at_once(&reader.addresses, crate::connect::PROBE_TIMEOUT)
            .is_empty()
    {
        return None;
    }
    let address = crate::cable::host_in(&store, &reader.serial)?;
    // The host was made for this reader, and what answers there has to say
    // this reader's serial. It is asked here as well as where the host is
    // read back, because this is the one place that still knows which
    // reader was named.
    let identity =
        crate::identify_device(&address).filter(|identity| identity.serial == reader.serial)?;
    Some(Answer {
        address,
        battery: identity.battery,
    })
}

/// [`look_now`] over the networks the reader has been on.
pub(crate) fn look_on_the_network(name: &str, allow_tunnel: bool) -> Result<Answer, String> {
    use crate::connect::{knock_all, local_subnet, sweep_once, PROBE_TIMEOUT};
    let path = crate::readers::store_path();
    let mut store = crate::readers::Store::load(&path)?;
    let saved = store.find(name).cloned();
    let lan = std::cell::OnceCell::new();
    let answering = || {
        lan.get_or_init(|| {
            saved.as_ref().map_or_else(Vec::new, |reader| {
                knock_all(&reader.addresses, PROBE_TIMEOUT)
            })
        })
    };
    // Every Kobo that answered during this look, by address. The serial
    // decides which is the reader; its battery comes from the same answer.
    let seen = std::cell::RefCell::new(Vec::new());
    let identify = |address: &str| {
        let identity = crate::identify_device(address).filter(crate::connect::Identity::is_kobo)?;
        let serial = identity.serial.clone();
        seen.borrow_mut().push((address.to_owned(), identity));
        Some(serial)
    };
    let address = crate::readers::resolve_with_tunnel(
        &mut store,
        name,
        |reader| if allow_tunnel { reader.tunnel() } else { None },
        |address| {
            if saved.as_ref().is_some_and(|r| r.tunnel_at(address)) {
                return crate::connect::knock(address, PROBE_TIMEOUT)
                    .then(|| identify(address))
                    .flatten();
            }
            answering()
                .iter()
                .any(|awake| awake == address)
                .then(|| identify(address))
                .flatten()
        },
        || {
            let Some(subnet) = local_subnet() else {
                return Vec::new();
            };
            // Only a network the reader has been on. Anywhere else it was
            // never there to have moved, and the answer is the same without
            // knocking on a stranger's every door.
            if !saved.as_ref().is_some_and(|reader| reader.seen_on(&subnet)) {
                return Vec::new();
            }
            sweep_once(&subnet, PROBE_TIMEOUT)
                .iter()
                .map(ToString::to_string)
                .filter(|host| !answering().contains(host))
                .filter_map(|host| identify(&host).map(|serial| (host, serial)))
                .collect()
        },
        || false,
    )?;
    keep_found(&path, &store, name, &address);
    let battery = battery_at(&seen.borrow(), &address);
    Ok(Answer { address, battery })
}

/// The battery of the Kobo that answered last at `address` in one look.
fn battery_at(
    seen: &[(String, crate::connect::Identity)],
    address: &str,
) -> Option<crate::connect::Battery> {
    seen.iter()
        .rev()
        .find(|(at, _)| at == address)
        .and_then(|(_, identity)| identity.battery)
}

/// Whether somebody is at a terminal to be asked to wake a reader: both
/// what they would read and what they would type are one.
#[must_use]
pub fn somebody_is_there() -> bool {
    use std::io::IsTerminal as _;
    std::io::stdin().is_terminal() && std::io::stderr().is_terminal()
}

/// The serial at a saved address, asked for only if the address answers a
/// knock.
///
/// Asking is a login, and a login at a silent address waits out its whole
/// connection timeout before it gives up. A reader that is asleep has two or
/// three such addresses saved, so every command to a sleeping reader spent
/// the best part of half a minute finding out what a handshake says in three
/// seconds.
fn probe_if_answering(address: &str) -> Option<String> {
    crate::connect::knock(address, crate::connect::PROBE_TIMEOUT)
        .then(|| probe_serial(address))
        .flatten()
}

/// The serial answering at one address, when a Kobo answers at all.
pub(crate) fn probe_serial(address: &str) -> Option<String> {
    crate::identify_device(address)
        .filter(crate::connect::Identity::is_kobo)
        .map(|identity| identity.serial)
}

/// Match local readers without searching unfamiliar networks for a
/// reader we already know how to reach over Tailscale.
fn sweep_serials(saved: Option<&crate::readers::SavedReader>) -> Vec<(String, String)> {
    let Some(subnet) = crate::connect::local_subnet() else {
        return Vec::new();
    };
    // Travelling with a known tunnel is no reason to search a new public LAN.
    if saved.is_some_and(|reader| reader.tailscale.is_some() && !reader.seen_on(&subnet)) {
        return Vec::new();
    }
    crate::connect::sweep(&subnet, crate::connect::PROBE_TIMEOUT)
        .iter()
        .filter_map(|address| {
            let host = address.to_string();
            probe_serial(&host).map(|serial| (host, serial))
        })
        .collect()
}

/// How a command's own parser reads the reader it is given.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Flags {
    /// Anywhere on the line, and only as `--device`, so `--reader NAME` is
    /// turned into the address that reader answers at before it arrives.
    Device,
    /// Anywhere on the line, through [`TargetArgs`], which resolves
    /// `--reader NAME` itself. The name is left as typed, because `send`
    /// keeps its target words for `--retry` and a name outlives the lease
    /// its address came from.
    Reader,
    /// Only as the first words after the command, the way `adb -s` is read.
    /// `kobo shell` passes every later word to the reader's shell, so a
    /// `-s` or `--reader` further along belongs to that command, not here.
    Leading,
}

/// One command that acts on a reader, and how it takes one.
#[derive(Clone, Copy, Debug)]
struct ReaderCommand {
    command: &'static str,
    /// The subcommands that act on a reader. Empty when the command acts on
    /// one whatever follows it.
    subcommands: &'static [&'static str],
    flags: Flags,
    /// Words that already settle where the command goes, so no reader is
    /// filled in beside them.
    settled: &'static [&'static str],
    /// Whether a line with no target goes to the default reader. Off for a
    /// command whose bare form already means something on this computer,
    /// which still takes `--reader NAME` when one is typed.
    defaults: bool,
    /// Whether the command with nothing after it prints its usage, which a
    /// filled-in reader would turn into a malformed request.
    bare_is_help: bool,
}

/// Where a result goes instead of a reader: the simulator, a reader at an
/// address, a file on this computer, or a reader mounted over USB.
const SENDS_ELSEWHERE: &[&str] = &[
    "--sim",
    "--device",
    "-s",
    "--out",
    "--volume",
    "--kobo-root",
];

/// The same, for a command that brings something home from a reader. Its
/// `--out` is where the copy lands on this computer, which says nothing
/// about the reader it comes from.
const RECEIVES_ELSEWHERE: &[&str] = &["--sim", "--device", "-s"];

/// The same, for `send`. A preview is local by definition, and a retry
/// carries the target words the failed send was given, so filling in the
/// paired reader beside either would be a second target.
const SEND_ELSEWHERE: &[&str] = &["--sim", "--device", "-s", "--preview", "--retry"];

impl ReaderCommand {
    const fn sends(command: &'static str, subcommands: &'static [&'static str]) -> Self {
        Self {
            command,
            subcommands,
            flags: Flags::Device,
            settled: SENDS_ELSEWHERE,
            defaults: true,
            bare_is_help: false,
        }
    }

    const fn receives(command: &'static str, subcommands: &'static [&'static str]) -> Self {
        Self {
            settled: RECEIVES_ELSEWHERE,
            ..Self::sends(command, subcommands)
        }
    }

    const fn leading(command: &'static str, subcommands: &'static [&'static str]) -> Self {
        Self {
            flags: Flags::Leading,
            settled: RECEIVES_ELSEWHERE,
            ..Self::sends(command, subcommands)
        }
    }

    const fn help_when_bare(self) -> Self {
        Self {
            bare_is_help: true,
            ..self
        }
    }

    /// How many words name the command, which is where a leading target goes.
    fn words(&self) -> usize {
        if self.subcommands.is_empty() {
            1
        } else {
            2
        }
    }
}

/// The commands that act on a reader, and how each takes one.
///
/// Anything not listed is left exactly as it was typed: a preview, an
/// inspection or a status check has no reader to name, `doctor` diagnoses
/// this computer when it is given no reader, and `guard-test` takes the
/// panel, so it is only ever pointed at a reader by address.
const ACTS_ON_A_READER: &[ReaderCommand] = &[
    ReaderCommand::sends("frame", &["init", "push", "plan", "restore", "ls", "rm"]),
    ReaderCommand::sends("musicstand", &["init", "push", "plan", "ls", "rm"]),
    ReaderCommand::sends(
        "wallpaper",
        &[
            "ls",
            "add",
            "choose",
            "border",
            "logo",
            "rm",
            "mode",
            "location",
            "edition",
            "agenda",
            "highlight",
        ],
    ),
    ReaderCommand::receives("wallpaper", &["get"]),
    ReaderCommand::sends("appearance", &["status", "light", "dark", "auto"]),
    ReaderCommand::sends("sleep", &["status", "stay", "after"]),
    ReaderCommand::sends(
        "updates",
        &["status", "notes", "now", "cobalt", "apps", "channel"],
    ),
    ReaderCommand::sends("timezone", &["status", "set", "clear"]),
    ReaderCommand::sends("vault", &["init", "push", "plan", "ingest", "ls", "rm"]),
    ReaderCommand::sends("stash", &["push", "sync"]),
    ReaderCommand::sends("fieldbook", &["push", "ls"]),
    ReaderCommand::receives("fieldbook", &["export"]),
    ReaderCommand::sends("flashcards", &["push"]),
    ReaderCommand::sends("needles", &["push"]),
    ReaderCommand::sends("nonograms", &["push"]),
    ReaderCommand::sends("parser", &["push"]),
    ReaderCommand::sends("panels", &["push"]),
    ReaderCommand::sends("post", &["login"]),
    ReaderCommand::sends("readlater", &["login"]),
    ReaderCommand::sends("birds", &["listen", "push"]),
    ReaderCommand::sends("feeds", &["push"]),
    ReaderCommand::receives("draft", &["sync"]),
    ReaderCommand::sends("deck", &["push"]),
    ReaderCommand::sends("clip", &["sync"]),
    ReaderCommand::sends("dict", &["install", "list", "remove"]),
    ReaderCommand::sends("secret", &["set", "list", "remove"]),
    ReaderCommand::sends("trust", &["set", "list", "remove"]),
    ReaderCommand::sends("sync", &["setup"]),
    // Over the cable by default; over Wi-Fi when a reader is named. With
    // nothing named and nothing plugged in, `kobo apps` turns to the saved
    // reader itself, because only it looks for one on the cable first.
    ReaderCommand {
        defaults: false,
        ..ReaderCommand::receives(
            "apps",
            &["installed", "available", "install", "update-all", "remove"],
        )
    },
    ReaderCommand::receives("export", &[]).help_when_bare(),
    // By name, so that a reader that does not answer is still known, and the
    // last numbers received from it can be used.
    ReaderCommand {
        flags: Flags::Reader,
        ..ReaderCommand::receives("stats", &[]).help_when_bare()
    },
    ReaderCommand {
        flags: Flags::Reader,
        settled: SEND_ELSEWHERE,
        ..ReaderCommand::sends("send", &[]).help_when_bare()
    },
    ReaderCommand {
        flags: Flags::Reader,
        ..ReaderCommand::receives("wait", &[])
    },
    ReaderCommand::receives("record", &[]),
    // Only with a verb that drives a reader. Bare, or with an address, `dev`
    // is the simulator on this computer and has no reader to name.
    ReaderCommand::receives(
        "dev",
        &["tap", "swipe", "key", "screen", "awake", "grab", "record"],
    ),
    ReaderCommand {
        defaults: false,
        ..ReaderCommand::receives("shot", &[])
    },
    ReaderCommand::leading("logs", &[]),
    ReaderCommand::leading("session", &[]),
    ReaderCommand::leading("touch-probe", &[]),
    ReaderCommand::leading("app-link", &["status", "unpair"]),
    ReaderCommand::leading("shell", &[]),
];

/// The environment variable that names the reader to use when none is given.
pub const READER_VARIABLE: &str = "KOBO_READER";

/// Where a command with no target goes, if anywhere.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum DefaultReader {
    /// `KOBO_READER` named an address.
    Address(String),
    /// `KOBO_READER` named a saved reader, or exactly one reader is saved.
    Nickname(String),
}

/// The reader a command with no target acts on.
///
/// `KOBO_READER` first, then the one reader this computer has saved. Never a
/// reader found on the network: a shared network can hold a neighbour's Kobo,
/// and content sent to the wrong one is not a mistake anyone can see. Two
/// saved readers and no variable is a question only the owner can answer.
#[must_use]
pub fn default_reader(variable: Option<&str>, saved: &[&str]) -> Option<DefaultReader> {
    if let Some(value) = variable.map(str::trim).filter(|value| !value.is_empty()) {
        return Some(if value.contains('.') || value.contains(':') {
            DefaultReader::Address(value.to_owned())
        } else {
            DefaultReader::Nickname(value.to_owned())
        });
    }
    match saved {
        [only] => Some(DefaultReader::Nickname((*only).to_owned())),
        _ => None,
    }
}

/// [`default_reader`], or the error a command with no target gives when it
/// finds none, which names the one step that fixes it.
pub fn default_or_why(variable: Option<&str>, saved: &[&str]) -> Result<DefaultReader, String> {
    default_reader(variable, saved).ok_or_else(|| missing_reader(saved))
}

/// [`default_or_why`] as this computer is set up: its environment and its
/// saved readers. A store that cannot be read saves nothing to default to.
pub fn configured() -> Result<DefaultReader, String> {
    let store = crate::readers::Store::load(&crate::readers::store_path()).unwrap_or_default();
    let names: Vec<&str> = store
        .readers
        .iter()
        .map(|reader| reader.nickname.as_str())
        .collect();
    default_or_why(std::env::var(READER_VARIABLE).ok().as_deref(), &names)
}

/// [`configured`] without the reason, for a caller that has its own answer
/// to there being no default.
#[must_use]
pub fn configured_default() -> Option<DefaultReader> {
    configured().ok()
}

/// The entry this command line falls under, when it acts on a reader.
fn reader_command(arguments: &[String]) -> Option<&'static ReaderCommand> {
    let command = arguments.first()?;
    ACTS_ON_A_READER.iter().find(|entry| {
        entry.command == command
            && (entry.subcommands.is_empty()
                || arguments
                    .get(1)
                    .is_some_and(|sub| entry.subcommands.contains(&sub.as_str())))
    })
}

/// Whether this line asks for the command's usage rather than for it to run.
///
/// Answered before any reader is looked for, because help that waits on a
/// network probe, or fails when the paired reader is asleep, is help that
/// is not there when it is wanted.
fn asks_for_help(entry: &ReaderCommand, after: &[String]) -> bool {
    let is_help = |word: &String| word == "--help" || word == "-h";
    match entry.flags {
        Flags::Leading => after.first().is_some_and(is_help),
        Flags::Device | Flags::Reader => {
            (entry.bare_is_help && after.is_empty()) || after.iter().any(is_help)
        }
    }
}

/// The command line with its reader filled in, so every companion command
/// accepts `--reader NAME` and needs no target at all once a reader is saved.
///
/// Apps used to tell their owners to run `kobo frame push PHOTOS --device IP`
/// and nothing on the reader says what its IP is. With a reader saved by
/// `kobo pair`, the same push is `kobo frame push PHOTOS`. A command that
/// names a target keeps it; `--reader NAME` becomes the address that reader
/// answers at for a command that only reads `--device`.
///
/// `default` is the reader to fill in, or the error to give in its place:
/// with nothing saved, a command used to fall through to its own parser and
/// print a usage line demanding `--device IP`, which sent the owner looking
/// for an address instead of to the one command that saves the reader.
/// `resolve` turns a saved name into an address; `said` reports what was
/// chosen, so the owner always sees which reader a command went to.
pub fn with_reader(
    arguments: &[String],
    default: Result<DefaultReader, String>,
    mut resolve: impl FnMut(&str) -> Result<String, String>,
    mut said: impl FnMut(String),
) -> Result<Vec<String>, String> {
    let Some(entry) = reader_command(arguments) else {
        return Ok(arguments.to_vec());
    };
    let (head, after) = arguments.split_at(entry.words());
    if asks_for_help(entry, after) {
        return Ok(arguments.to_vec());
    }
    // A leading target is only ever read where the command reads it. Further
    // along, the same words are somebody else's.
    let considered = match entry.flags {
        Flags::Leading => &after[..after.len().min(1)],
        Flags::Device | Flags::Reader => after,
    };
    if let Some(position) = considered.iter().position(|word| word == "--reader") {
        if entry.flags == Flags::Reader {
            return Ok(arguments.to_vec());
        }
        one_target(considered)?;
        let Some(name) = after.get(position + 1) else {
            return Err(crate::console::usage("--reader takes a name"));
        };
        let address = resolve(name)?;
        let mut rest = after.to_vec();
        rest.drain(position..=position + 1);
        return Ok(placed(entry, head, rest, ["--device".to_owned(), address]));
    }
    if considered
        .iter()
        .any(|word| entry.settled.contains(&word.as_str()))
        || !entry.defaults
    {
        return Ok(arguments.to_vec());
    }
    let target = match (default?, entry.flags) {
        (DefaultReader::Address(address), _) => {
            said(format!(
                "Using the reader at {address} ({READER_VARIABLE})."
            ));
            ["--device".to_owned(), address]
        }
        (DefaultReader::Nickname(name), Flags::Reader) => {
            said(format!("Using your saved reader \"{name}\"."));
            ["--reader".to_owned(), name]
        }
        (DefaultReader::Nickname(name), Flags::Device | Flags::Leading) => {
            let address = resolve(&name)?;
            said(format!(
                "Using your saved reader \"{name}\" {}.",
                crate::cable::place(&address)
            ));
            ["--device".to_owned(), address]
        }
    };
    Ok(placed(entry, head, after.to_vec(), target))
}

/// Words that each choose, on their own, where a command goes.
const CHOOSES_A_TARGET: &[&str] = &[
    "--reader",
    "--device",
    "-s",
    "--sim",
    "--volume",
    "--kobo-root",
];

/// Refuses a line that names where it goes more than once.
///
/// `--reader NAME` is turned into `--device ADDRESS` and added to the line,
/// and parsers differ in which of two `--device` flags they keep: one asks
/// the first, another the last. A command that checks one reader and then
/// acts on another is worse than one that refuses, so two targets, the same
/// or different, are refused before anything is asked of either.
fn one_target(words: &[String]) -> Result<(), String> {
    let chosen: Vec<&str> = words
        .iter()
        .map(String::as_str)
        .filter(|word| CHOOSES_A_TARGET.contains(word))
        .collect();
    if chosen.len() > 1 {
        return Err(crate::console::usage(format!(
            "{} each say where this goes. Name one reader.",
            chosen.join(" and ")
        )));
    }
    Ok(())
}

/// The command words, the rest and the target, in the order the command's
/// parser reads them: the target first for a leading parser, last otherwise.
fn placed(
    entry: &ReaderCommand,
    head: &[String],
    rest: Vec<String>,
    target: [String; 2],
) -> Vec<String> {
    let mut line = head.to_vec();
    if entry.flags == Flags::Leading {
        line.extend(target);
        line.extend(rest);
    } else {
        line.extend(rest);
        line.extend(target);
    }
    line
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::console;

    fn args(words: &[&str]) -> Vec<String> {
        words.iter().map(|word| (*word).to_owned()).collect()
    }

    fn one_saved_reader() -> crate::readers::Store {
        crate::readers::Store {
            readers: vec![crate::readers::SavedReader {
                nickname: "clara".to_owned(),
                serial: "N418000000001".to_owned(),
                addresses: vec!["192.168.1.23".to_owned()],
                tailscale: None,
                paired: true,
            }],
        }
    }

    #[test]
    fn backup_only_uses_a_verified_saved_address_on_this_lan() {
        let mut reader = one_saved_reader().readers.remove(0);
        reader.addresses.insert(0, "192.168.10.9".into());
        let local = backup_on_lan(&reader, "192.168.1", |host| {
            assert_eq!(host, "192.168.1.23");
            Some(reader.serial.clone())
        });
        assert_eq!(local.as_deref(), Some("192.168.1.23"));
        assert_eq!(
            backup_on_lan(&reader, "192.168.1", |_| Some("other".into())),
            None
        );
        assert_eq!(backup_on_lan(&reader, "192.168.1", |_| None), None);
        assert_eq!(backup_on_lan(&reader, "10.0.0", |_| panic!("away")), None);
    }

    #[test]
    fn a_reader_whose_lease_went_to_a_stranger_is_reached_on_the_cable_before_anyone_is_asked_to_wake_it(
    ) {
        let mut store = one_saved_reader();
        let on_cable = std::cell::RefCell::new(None);
        let waits = std::cell::Cell::new(0);
        let resolved = crate::readers::resolve_saved(
            &mut store,
            "clara",
            // Something answers at the saved address and is another reader.
            |_| Some("N999999999999".to_owned()),
            Vec::new,
            cable_before_waking(
                &on_cable,
                || {
                    Some(Answer {
                        address: "usb-clara".to_owned(),
                        battery: None,
                    })
                },
                || {
                    waits.set(waits.get() + 1);
                    true
                },
            ),
        );
        assert!(resolved.is_err(), "the network had no such reader");
        assert_eq!(
            on_cable
                .into_inner()
                .map(|answer| answer.address)
                .as_deref(),
            Some("usb-clara")
        );
        assert_eq!(
            waits.get(),
            0,
            "nobody was asked to wake a plugged-in reader"
        );
    }

    #[test]
    fn a_reader_that_is_not_on_the_cable_either_is_waited_for_and_the_cable_is_asked_once() {
        let mut store = one_saved_reader();
        let on_cable = std::cell::RefCell::new(None);
        let (asked, waits) = (std::cell::Cell::new(0), std::cell::Cell::new(0));
        let resolved = crate::readers::resolve_saved(
            &mut store,
            "clara",
            |_| None,
            Vec::new,
            cable_before_waking(
                &on_cable,
                || {
                    asked.set(asked.get() + 1);
                    None
                },
                || {
                    waits.set(waits.get() + 1);
                    waits.get() < 3
                },
            ),
        );
        assert!(resolved.is_err());
        assert!(on_cable.into_inner().is_none());
        assert_eq!((asked.get(), waits.get()), (1, 3));
    }

    #[test]
    fn every_verb_of_kobo_updates_takes_a_saved_reader_by_name() {
        // A verb left off the list still runs by address and with nothing
        // saved, so only the name fails, and it fails as a usage message.
        for verb in ["status", "notes", "now", "cobalt", "apps", "channel"] {
            let line = [String::from("updates"), verb.to_owned()];
            assert!(reader_command(&line).is_some(), "kobo updates {verb}");
        }
    }

    #[test]
    fn target_flags_parse_wherever_they_appear() {
        let (target, rest) = TargetArgs::parse(&args(&["push", "--sim", "--fit", "pad"])).unwrap();
        assert_eq!(target.resolve().unwrap(), Target::Simulator);
        assert_eq!(rest, args(&["push", "--fit", "pad"]));

        let (target, rest) =
            TargetArgs::parse(&args(&["--device", "192.0.2.10", "--timeout", "5"])).unwrap();
        assert_eq!(
            target.resolve().unwrap(),
            Target::Address("192.0.2.10".into())
        );
        assert_eq!(rest, args(&["--timeout", "5"]));

        let (target, rest) = TargetArgs::parse(&args(&["-s", "192.0.2.11"])).unwrap();
        assert_eq!(
            target.resolve().unwrap(),
            Target::Address("192.0.2.11".into())
        );
        assert!(rest.is_empty());

        let (target, _) = TargetArgs::parse(&args(&["--reader", "clara"])).unwrap();
        assert_eq!(target.resolve().unwrap(), Target::Nickname("clara".into()));
    }

    #[test]
    fn missing_values_and_conflicts_are_usage_mistakes() {
        let error = TargetArgs::parse(&args(&["--device"])).expect_err("refused");
        assert_eq!(console::category_of(&error), console::EXIT_USAGE);
        let error = TargetArgs::parse(&args(&["--reader"])).expect_err("refused");
        assert_eq!(console::category_of(&error), console::EXIT_USAGE);

        let (empty, _) = TargetArgs::parse(&args(&[])).unwrap();
        assert!(empty.is_empty());
        let error = empty.resolve().expect_err("refused");
        assert_eq!(console::category_of(&error), console::EXIT_USAGE);
        assert!(console::display(&error).contains(TARGET_FLAGS), "{error}");

        for words in [
            &["--sim", "--device", "192.0.2.10"][..],
            &["--device", "192.0.2.10", "--reader", "clara"][..],
            &["--sim", "--reader", "clara"][..],
        ] {
            let (target, _) = TargetArgs::parse(&args(words)).unwrap();
            let error = target.resolve().expect_err("refused");
            assert_eq!(
                console::category_of(&error),
                console::EXIT_USAGE,
                "{words:?}"
            );
            assert!(console::display(&error).contains("one target"), "{error}");
        }
    }

    #[test]
    fn a_nickname_never_becomes_a_guess() {
        let mut empty = crate::readers::Store::default();
        let error = crate::readers::resolve_saved(
            &mut empty,
            "clara",
            |_| Some("N365410043013".to_owned()),
            || vec![("192.0.2.4".to_owned(), "N365410043013".to_owned())],
            || false,
        )
        .expect_err("nothing is saved, so nothing that answers is clara");
        assert_eq!(console::category_of(&error), console::EXIT_TARGET);
        assert!(console::display(&error).contains("\"clara\""), "{error}");
        assert!(console::display(&error).ends_with(SAVE_A_READER), "{error}");
        assert!(NO_READER_SAVED.ends_with(SAVE_A_READER));
    }

    #[test]
    fn a_command_with_no_target_and_nothing_saved_names_the_step_that_saves_one() {
        for line in [
            "frame ls",
            "frame push photos",
            "vault plan notes",
            "logs -f",
            "wait",
        ] {
            let error = with_reader(
                &words(line),
                default_or_why(None, &[]),
                |_| Err("nothing to look up".to_owned()),
                |_| {},
            )
            .expect_err(line);
            assert_eq!(console::category_of(&error), console::EXIT_TARGET, "{line}");
            assert_eq!(console::display(&error), NO_READER_SAVED, "{line}");
        }
    }

    #[test]
    fn two_saved_readers_and_no_target_ask_which_one_by_name() {
        let error = with_reader(
            &words("frame ls"),
            default_or_why(None, &["clara", "libra"]),
            |_| Err("nothing to look up".to_owned()),
            |_| {},
        )
        .expect_err("two readers and no name");
        assert_eq!(console::category_of(&error), console::EXIT_TARGET);
        assert!(error.contains("clara, libra"), "{error}");
        assert!(error.contains("--reader NAME"), "{error}");
    }

    #[test]
    fn a_line_that_already_settles_its_target_needs_nothing_saved() {
        for line in [
            "frame ls --sim",
            "frame push p --device 10.0.0.2",
            "nonograms push i --out d",
            "frame push --help",
        ] {
            let kept = with_reader(
                &words(line),
                default_or_why(None, &[]),
                |_| Err("nothing to look up".to_owned()),
                |_| {},
            );
            assert_eq!(kept.unwrap(), words(line), "{line}");
        }
    }

    #[test]
    fn a_saved_name_beside_another_target_is_refused_before_it_is_looked_up() {
        for line in [
            "dev grab --device 192.0.2.1 --reader study",
            "dev record --reader study --device 192.0.2.1",
            "frame push p --reader study --sim",
            "frame push p --reader study --reader clara",
        ] {
            let looked_up = std::cell::Cell::new(false);
            let error = with_reader(
                &words(line),
                default_or_why(None, &["study"]),
                |_| {
                    looked_up.set(true);
                    Ok("192.0.2.2".to_owned())
                },
                |_| {},
            )
            .expect_err(line);
            assert_eq!(console::category_of(&error), console::EXIT_USAGE, "{line}");
            assert!(
                console::display(&error).contains("Name one reader."),
                "{error}"
            );
            assert!(!looked_up.get(), "{line}");
        }
    }

    #[test]
    fn frame_plan_and_restore_go_to_the_saved_reader_like_push_does() {
        let (plan, _) = filled("frame plan photos");
        assert_eq!(
            plan.unwrap(),
            words("frame plan photos --device addr-of-clara")
        );
        let (restore, _) = filled("frame restore");
        assert_eq!(
            restore.unwrap(),
            words("frame restore --device addr-of-clara")
        );
    }

    #[test]
    fn newspaper_edition_uses_the_saved_reader() {
        let (command, _) = filled("wallpaper edition IN:top,science");
        assert_eq!(
            command.unwrap(),
            words("wallpaper edition IN:top,science --device addr-of-clara")
        );
    }

    #[test]
    fn dev_goes_to_the_saved_reader_only_with_a_verb_that_drives_one() {
        for (line, sent) in [
            ("dev tap 536,724", "dev tap 536,724 --device addr-of-clara"),
            (
                "dev key h i enter",
                "dev key h i enter --device addr-of-clara",
            ),
            ("dev screen", "dev screen --device addr-of-clara"),
            // Where the picture is saved says nothing about which reader.
            (
                "dev grab --out about.png",
                "dev grab --out about.png --device addr-of-clara",
            ),
            (
                "dev record --seconds 10",
                "dev record --seconds 10 --device addr-of-clara",
            ),
        ] {
            let (line, _) = filled(line);
            assert_eq!(line.unwrap(), words(sent));
        }
        // The simulator's forms have no reader to name, and one that is
        // named or asked about is left as it was typed.
        for line in [
            "dev",
            "dev 127.0.0.1:8790",
            "dev --builtin",
            "dev --runtime --apps todo",
            "dev tap 536,724 --device 10.0.0.2",
            "dev tap --help",
        ] {
            let kept = with_reader(
                &words(line),
                default_or_why(None, &[]),
                |_| Err("nothing to look up".to_owned()),
                |_| {},
            );
            assert_eq!(kept.unwrap(), words(line), "{line}");
        }
    }

    #[test]
    fn the_usage_line_shows_the_target_as_optional_and_says_where_it_goes_without_one() {
        let choice = target_choice!();
        assert!(choice.starts_with('[') && choice.ends_with(']'), "{choice}");
        assert!(choice.contains("--reader NAME"), "{choice}");
        assert!(choice.contains("--device IP"), "{choice}");
        assert!(saved_reader_note!().contains("kobo setup"));
        assert_eq!(TARGET_FLAGS, target_flags!());
    }

    #[test]
    fn a_reader_that_does_not_answer_is_told_to_wake_not_sent_to_the_router() {
        let waiting = waiting_for(Some("study"));
        assert!(
            waiting.starts_with("Wake \"study\" (press power) and check Wi-Fi in Cobalt Settings."),
            "{waiting}"
        );
        assert!(waiting.contains("60 s"), "{waiting}");
        let unnamed = waiting_for(None);
        assert!(
            unnamed.starts_with("Wake the reader (press power)"),
            "{unnamed}"
        );
        let error = not_answering(Some("study"), true);
        assert_eq!(console::category_of(&error), console::EXIT_TARGET);
        assert!(error.contains("did not answer within 60 s"), "{error}");
        assert!(error.contains("Wake your Kobo"), "{error}");
        assert!(!error.contains("router"), "{error}");
        let quick = not_answering(Some("study"), false);
        assert!(quick.contains("\"study\" is not answering."), "{quick}");
        assert!(
            !quick.contains("60 s"),
            "a script was not made to wait: {quick}"
        );
    }

    #[test]
    fn a_script_with_nobody_to_press_power_is_not_made_to_wait() {
        let mut said = Vec::new();
        let mut slept = 0;
        let mut pause =
            wake_pause_when(Some("kobo"), false, |line| said.push(line), |_| slept += 1);
        assert!(!pause(), "no person, no wait");
        assert!(!pause());
        drop(pause);
        assert!(said.is_empty(), "the error says what to do, once: {said:?}");
        assert_eq!(slept, 0);
    }

    #[test]
    fn a_person_at_the_terminal_is_told_to_wake_the_reader_once_and_waited_for() {
        let mut said = Vec::new();
        let mut slept = 0;
        let mut pause = wake_pause_when(Some("kobo"), true, |line| said.push(line), |_| slept += 1);
        assert!(pause());
        assert!(pause());
        drop(pause);
        assert_eq!(said.len(), 1, "{said:?}");
        assert!(
            said[0].starts_with("Wake \"kobo\" (press power)"),
            "{said:?}"
        );
        assert_eq!(slept, 2);
    }

    fn words(text: &str) -> Vec<String> {
        text.split_whitespace().map(str::to_owned).collect()
    }

    #[test]
    fn a_companion_command_with_no_target_goes_to_the_saved_reader() {
        let mut said = Vec::new();
        let filled = with_reader(
            &words("frame push photos"),
            default_or_why(None, &["clara"]),
            |name| Ok(format!("addr-of-{name}")),
            |line| said.push(line),
        )
        .unwrap();
        assert_eq!(filled, words("frame push photos --device addr-of-clara"));
        assert!(said[0].contains("\"clara\""));
    }

    #[test]
    fn a_named_reader_becomes_its_address_and_a_target_given_is_kept() {
        let resolve = |name: &str| Ok(format!("addr-of-{name}"));
        assert_eq!(
            with_reader(
                &words("vault push notes --reader study"),
                default_or_why(None, &[]),
                resolve,
                |_| {}
            )
            .unwrap(),
            words("vault push notes --device addr-of-study")
        );
        assert_eq!(
            with_reader(
                &words("stash push clips --reader study"),
                default_or_why(None, &[]),
                resolve,
                |_| {}
            )
            .unwrap(),
            words("stash push clips --device addr-of-study")
        );
        assert_eq!(
            with_reader(
                &words("stash sync clips --dry-run"),
                default_or_why(None, &["study"]),
                resolve,
                |_| {}
            )
            .unwrap(),
            words("stash sync clips --dry-run --device addr-of-study")
        );
        for kept in [
            "frame push p --sim",
            "frame push p --device 10.0.0.2",
            "nonograms push i --out d",
        ] {
            assert_eq!(
                with_reader(
                    &words(kept),
                    default_or_why(None, &["clara"]),
                    resolve,
                    |_| {}
                )
                .unwrap(),
                words(kept)
            );
        }
    }

    #[test]
    fn previews_and_two_saved_readers_are_left_alone() {
        let resolve = |name: &str| Ok(format!("addr-of-{name}"));
        assert_eq!(
            with_reader(
                &words("vault preview a.md"),
                default_or_why(None, &["clara"]),
                resolve,
                |_| {}
            )
            .unwrap(),
            words("vault preview a.md")
        );
        assert_eq!(default_reader(None, &["clara", "libra"]), None);
        assert_eq!(
            default_reader(Some("192.168.1.9"), &["clara", "libra"]),
            Some(DefaultReader::Address("192.168.1.9".into()))
        );
        assert_eq!(
            default_reader(Some("libra"), &["clara", "libra"]),
            Some(DefaultReader::Nickname("libra".into()))
        );
    }

    /// Fills in the saved reader "clara" the way `run` does, recording every
    /// name that had to be looked up.
    fn filled(line: &str) -> (Result<Vec<String>, String>, Vec<String>) {
        let mut looked_up = Vec::new();
        let filled = with_reader(
            &words(line),
            default_or_why(None, &["clara"]),
            |name| {
                looked_up.push(name.to_owned());
                Ok(format!("addr-of-{name}"))
            },
            |_| {},
        );
        (filled, looked_up)
    }

    #[test]
    fn send_and_wait_go_to_the_saved_reader_by_name() {
        assert_eq!(
            filled("send photo.jpg").0.unwrap(),
            words("send photo.jpg --reader clara")
        );
        assert_eq!(filled("wait").0.unwrap(), words("wait --reader clara"));
        let (kept, looked_up) = filled("send photo.jpg --reader study");
        assert_eq!(kept.unwrap(), words("send photo.jpg --reader study"));
        assert!(
            looked_up.is_empty(),
            "send resolves its own names, so a retry keeps the name"
        );
    }

    #[test]
    fn a_preview_a_retry_and_a_bare_send_are_not_given_a_reader() {
        for line in [
            "send --preview photo.jpg --out preview",
            "send --retry",
            "send",
        ] {
            let (kept, looked_up) = filled(line);
            assert_eq!(kept.unwrap(), words(line), "{line}");
            assert!(looked_up.is_empty(), "{line}");
        }
    }

    #[test]
    fn help_is_answered_without_looking_for_a_reader() {
        for line in [
            "frame push --help",
            "export --help",
            "export",
            "stats",
            "stats --help",
            "fieldbook export -h",
            "logs --help",
            "shell -h",
        ] {
            let (kept, looked_up) = filled(line);
            assert_eq!(kept.unwrap(), words(line), "{line}");
            assert!(looked_up.is_empty(), "{line} probed for a reader");
        }
    }

    #[test]
    fn a_copy_received_into_a_folder_still_comes_from_the_saved_reader() {
        assert_eq!(
            filled("export --app verses --out copies").0.unwrap(),
            words("export --app verses --out copies --device addr-of-clara")
        );
        assert_eq!(
            filled("fieldbook export --out outings.csv").0.unwrap(),
            words("fieldbook export --out outings.csv --device addr-of-clara")
        );
        assert_eq!(
            filled("record --seconds 5 --out film").0.unwrap(),
            words("record --seconds 5 --out film --device addr-of-clara")
        );
    }

    #[test]
    fn a_leading_target_goes_first_and_only_the_first_words_are_read_as_one() {
        assert_eq!(
            filled("logs -f").0.unwrap(),
            words("logs --device addr-of-clara -f")
        );
        assert_eq!(
            filled("logs --reader study -f").0.unwrap(),
            words("logs --device addr-of-study -f")
        );
        assert_eq!(
            filled("app-link status").0.unwrap(),
            words("app-link status --device addr-of-clara")
        );
        // Everything after the target is the reader's own shell command, so
        // its -s and --reader are left for that command to read.
        assert_eq!(
            filled("shell grep -s --reader x /etc/hosts").0.unwrap(),
            words("shell --device addr-of-clara grep -s --reader x /etc/hosts")
        );
        assert_eq!(
            filled("shell --reader study uptime").0.unwrap(),
            words("shell --device addr-of-study uptime")
        );
        assert_eq!(
            filled("shell --device 10.0.0.2 uptime").0.unwrap(),
            words("shell --device 10.0.0.2 uptime")
        );
    }

    #[test]
    fn a_command_with_a_local_default_keeps_it_but_takes_a_named_reader() {
        let (kept, looked_up) = filled("shot --out panel.png");
        assert_eq!(kept.unwrap(), words("shot --out panel.png"));
        assert!(looked_up.is_empty());
        assert_eq!(
            filled("shot --reader study").0.unwrap(),
            words("shot --device addr-of-study")
        );
        assert_eq!(filled("doctor --json").0.unwrap(), words("doctor --json"));
    }

    #[test]
    fn the_battery_reported_is_the_one_read_at_the_address_the_reader_answered_from() {
        let kobo = |serial: &str, percent: u8| crate::connect::Identity {
            serial: serial.to_owned(),
            battery: Some(crate::connect::Battery {
                percent,
                charging: false,
            }),
            ..crate::connect::Identity::default()
        };
        // A neighbour's reader answered first, then ours twice at its new
        // address, the second time a little lower.
        let seen = vec![
            ("192.0.2.4".to_owned(), kobo("N418999999999", 90)),
            ("192.0.2.9".to_owned(), kobo("N365410043013", 41)),
            ("192.0.2.9".to_owned(), kobo("N365410043013", 40)),
        ];
        assert_eq!(battery_at(&seen, "192.0.2.9").map(|b| b.percent), Some(40));
        assert_eq!(battery_at(&seen, "192.0.2.7"), None);
        let silent = vec![(
            "192.0.2.9".to_owned(),
            crate::connect::Identity {
                serial: "N365410043013".to_owned(),
                ..crate::connect::Identity::default()
            },
        )];
        assert_eq!(
            battery_at(&silent, "192.0.2.9"),
            None,
            "a reader that reports no battery has none"
        );
    }

    #[test]
    fn a_reader_named_by_address_in_the_environment_is_used_as_given() {
        let filled = with_reader(
            &words("send photo.jpg"),
            default_or_why(Some("192.168.1.9"), &["clara"]),
            |_| Err("nothing is looked up".to_owned()),
            |_| {},
        )
        .unwrap();
        assert_eq!(filled, words("send photo.jpg --device 192.168.1.9"));
    }
}
