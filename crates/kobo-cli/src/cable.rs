//! Reaching a saved reader down its USB cable.
//!
//! A reader running Cobalt offers its SSH server on a serial line whenever
//! it is plugged into a computer. Every command here already talks to a
//! reader through `ssh`, so the cable needs no second way of doing anything:
//! `ssh` is given this program to run in place of a network connection, and
//! what it carries is the same login, with the same key, to the same server,
//! held to the same host key.
//!
//! A reader on the cable is named by a host of its own, `usb-` and the
//! name it is saved under, which goes wherever an address goes and reads
//! sensibly wherever an address is printed. It is never saved: the cable is
//! found by looking, every time, and a reader is on it or it is not.
//!
//! A serial line carries one conversation. Two commands at once, which the
//! window does all day, would each read pieces of the other's answers. So
//! the commands for one reader share one SSH connection over the line, kept
//! by `ssh` itself, and each of them is a channel inside it. That also
//! spares the reader a key exchange for every command, which over this line
//! is two seconds on its one core.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

/// What the host of a reader on the cable begins with.
const HOST_PREFIX: &str = "usb-";

/// What a reader's serial number on the USB bus begins with. The reader's
/// end spells it in `kobo_abi::cable::SERIAL_PREFIX`, which is not built on
/// every system this program is, so it is spelt again here and a test holds
/// the two together.
const SERIAL_PREFIX: &str = "cobalt";

/// The command this program is run with to carry one connection. It is for
/// `ssh` and not for people, so it is in no help.
pub const CARRY: &str = "__cable-line";

/// How long the shared connection outlives the last command that used it.
///
/// Long enough that the window's next look, half a minute later, finds it
/// still there. Short enough that a reader nobody is talking to is left
/// alone soon after.
const KEPT_SECONDS: u32 = 120;

/// How often the shared connection asks the reader for a sign of life, and
/// how many silences end it. The reader's end gives up on a line that has
/// been silent for a minute and a half, so this has to speak well inside
/// that, and it is also what notices a cable pulled out.
const ALIVE_SECONDS: u32 = 15;
const ALIVE_MISSES: u32 = 3;

/// Whether `host` is spelt as a reader on the cable is.
#[must_use]
pub fn is_host(host: &str) -> bool {
    host.strip_prefix(HOST_PREFIX)
        .is_some_and(|name| !name.is_empty() && !name.contains('.') && !name.contains(':'))
}

/// A saved name as it goes into a host: its letters and digits in lower
/// case, with one hyphen wherever anything else stood.
fn spelt(nickname: &str) -> String {
    let mut word = String::new();
    for letter in nickname.chars() {
        if letter.is_ascii_alphanumeric() {
            word.push(letter.to_ascii_lowercase());
        } else if !word.is_empty() && !word.ends_with('-') {
            word.push('-');
        }
    }
    let word = word.trim_end_matches('-');
    if word.is_empty() {
        "reader".to_owned()
    } else {
        word.to_owned()
    }
}

/// The host each saved reader has on the cable, beside its serial.
///
/// Two readers whose names spell the same word are told apart by the end of
/// their serials, which is the only time any of a serial is in a host: a
/// host is printed wherever an address would be, and a serial number tells
/// its owner nothing there.
///
/// A host leads to one reader or to none. Telling two readers apart can
/// itself make a name a third already has, "clara" with a serial ending
/// 90AB beside a reader saved as "clara-90ab", and two serials can end the
/// same way. So the hosts are judged as the whole set they finally are, and
/// whichever of them is still shared takes more of its serial until none
/// is. A reader that cannot be told apart even by its whole serial has no
/// host on the cable at all: a command for it is refused before it could go
/// to another.
fn hosts(store: &crate::readers::Store) -> Vec<(String, &str)> {
    /// How much of a serial a host takes the first time it is shared, and
    /// how much more each time it still is.
    const FIRST: usize = 4;
    const MORE: usize = 2;
    let words: Vec<String> = store
        .readers
        .iter()
        .map(|reader| spelt(&reader.nickname))
        .collect();
    // A serial as it can stand in a host, which is letters and digits.
    let serials: Vec<Vec<char>> = store
        .readers
        .iter()
        .map(|reader| {
            reader
                .serial
                .chars()
                .filter(char::is_ascii_alphanumeric)
                .map(|letter| letter.to_ascii_lowercase())
                .collect()
        })
        .collect();
    let named = |shown: &[usize]| -> Vec<String> {
        words
            .iter()
            .zip(&serials)
            .zip(shown)
            .map(|((word, serial), shown)| {
                if *shown == 0 {
                    format!("{HOST_PREFIX}{word}")
                } else {
                    let end: String = serial[serial.len() - shown..].iter().collect();
                    format!("{HOST_PREFIX}{word}-{end}")
                }
            })
            .collect()
    };
    let shared =
        |hosts: &[String], host: &String| hosts.iter().filter(|other| *other == host).count() > 1;
    let mut shown = vec![0_usize; words.len()];
    let hosts = loop {
        let hosts = named(&shown);
        let mut grew = false;
        for (index, host) in hosts.iter().enumerate() {
            let whole = serials[index].len();
            if shared(&hosts, host) && shown[index] < whole {
                let more = if shown[index] == 0 { FIRST } else { MORE };
                shown[index] = (shown[index] + more).min(whole);
                grew = true;
            }
        }
        if !grew {
            break hosts;
        }
    };
    hosts
        .iter()
        .zip(&store.readers)
        .filter(|(host, _)| !shared(&hosts, host))
        .map(|(host, reader)| (host.clone(), reader.serial.as_str()))
        .collect()
}

/// The host the saved reader with `serial` is reached at on the cable.
#[must_use]
pub fn host_in(store: &crate::readers::Store, serial: &str) -> Option<String> {
    hosts(store)
        .into_iter()
        .find(|(_, of)| *of == serial)
        .map(|(host, _)| host)
}

/// The serial of the saved reader behind a cable host, or nothing for any
/// other host and for a name no reader is saved under.
#[must_use]
pub fn serial_in(store: &crate::readers::Store, host: &str) -> Option<String> {
    if !is_host(host) {
        return None;
    }
    hosts(store)
        .into_iter()
        .find(|(of, _)| of == host)
        .map(|(_, serial)| serial.to_owned())
}

/// [`serial_in`] the readers saved on this computer.
#[must_use]
pub fn serial_of(host: &str) -> Option<String> {
    if !is_host(host) {
        return None;
    }
    let store = crate::readers::Store::load(&crate::readers::store_path()).ok()?;
    serial_in(&store, host)
}

/// Where a host is, as a person is told it: "at" an address, "on the
/// cable". A cable host is a name of this program's own making and tells the
/// owner less than the words do.
#[must_use]
pub fn place(host: &str) -> String {
    if is_host(host) {
        "on the cable".to_owned()
    } else {
        format!("at {host}")
    }
}

/// One reader's serial line on this computer.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Line {
    /// The reader's serial.
    pub serial: String,
    /// The port to open.
    pub port: PathBuf,
}

/// Every reader's line on this computer now.
///
/// Asked of the system each time, and cheaply. On a Mac the port's name
/// says nothing about whose it is, because the system names it after where
/// it is plugged in whenever the serial number is long, so the registry is
/// read for the serial number above each port. Linux keeps a name for every
/// serial port that has the serial number in it.
#[must_use]
pub fn lines() -> Vec<Line> {
    if cfg!(target_os = "macos") {
        said("ioreg", &["-r", "-c", "IOUSBHostDevice", "-l", "-w", "0"])
            .map(|tree| lines_in_registry(&tree))
            .unwrap_or_default()
    } else if cfg!(target_os = "linux") {
        let folder = Path::new("/dev/serial/by-id");
        fs::read_dir(folder)
            .map(|entries| {
                entries
                    .flatten()
                    .filter_map(|entry| {
                        let serial = serial_in_name(&entry.file_name().to_string_lossy())?;
                        Some(Line {
                            serial,
                            port: entry.path(),
                        })
                    })
                    .collect()
            })
            .unwrap_or_default()
    } else {
        Vec::new()
    }
}

/// The line of the reader with `serial`, when it is plugged in.
#[must_use]
pub fn line_of(serial: &str) -> Option<Line> {
    lines().into_iter().find(|line| line.serial == serial)
}

/// The lines in the registry's USB devices, as
/// `ioreg -r -c IOUSBHostDevice -l` prints them.
///
/// Each device is printed with its properties and then everything attached
/// below it, so a port belongs to the last device named above it. A device
/// starts the count again, so a port below a device with no serial number is
/// never given the one before's.
fn lines_in_registry(tree: &str) -> Vec<Line> {
    let mut found = Vec::new();
    let mut serial: Option<String> = None;
    for line in tree.lines() {
        let text = line.trim_start_matches(['|', ' ']);
        if text.starts_with("+-o ") {
            if text.contains("<class IOUSBHostDevice,") {
                serial = None;
            }
        } else if let Some(value) = property(text, "USB Serial Number") {
            serial = value.strip_prefix(SERIAL_PREFIX).map(str::to_owned);
        } else if let Some(port) = property(text, "IOCalloutDevice") {
            if let Some(serial) = serial.clone().filter(|serial| !serial.is_empty()) {
                found.push(Line {
                    serial,
                    port: PathBuf::from(port),
                });
            }
        }
    }
    found
}

/// The text of one `"name" = "value"` line of the registry.
fn property<'a>(line: &'a str, name: &str) -> Option<&'a str> {
    line.strip_prefix('"')?
        .strip_prefix(name)?
        .strip_prefix("\" = \"")?
        .strip_suffix('"')
}

/// The serial in a Linux port name such as
/// `usb-Cobalt_Kobo_reader_cobaltN123-if00`.
fn serial_in_name(name: &str) -> Option<String> {
    let rest = name.strip_prefix("usb-")?;
    let (device, _interface) = rest.rsplit_once("-if")?;
    let (_, tagged) = device.rsplit_once('_')?;
    let serial = tagged.strip_prefix(SERIAL_PREFIX)?;
    (!serial.is_empty()).then(|| serial.to_owned())
}

/// How a connection uses the line.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Sharing {
    /// As a channel of the shared connection, which is every command.
    Shared,
    /// As the shared connection itself, which stays behind when the command
    /// that started it is done.
    Keeper,
    /// By itself, for the one login that has to be a login of its own to
    /// prove anything.
    Alone,
}

/// The `ssh` options that send a connection to `host` down `port`.
///
/// `program` is this program, which `ssh` runs to carry the connection, and
/// `socket` is where the shared connection is found.
#[must_use]
pub fn options(program: &Path, port: &Path, socket: &Path, sharing: Sharing) -> Vec<String> {
    let mut options = vec![
        "-o".to_owned(),
        format!(
            "ProxyCommand={} {CARRY} {}",
            shell_word(program),
            shell_word(port)
        ),
    ];
    options.extend(sharing_options(
        socket,
        sharing,
        (ALIVE_SECONDS, ALIVE_MISSES),
    ));
    options
}

/// The `ssh` options that make a connection a channel of the shared one
/// behind `socket`, the shared one itself, or neither.
///
/// `alive` is how often the shared connection asks whether the reader is
/// still there, in seconds, and how many silences end it. Apart from the
/// line they travel on, a shared connection over the cable and one over a
/// network are the same thing, so both are described here.
#[must_use]
pub fn sharing_options(socket: &Path, sharing: Sharing, alive: (u32, u32)) -> Vec<String> {
    let (every, misses) = alive;
    let mut options = Vec::new();
    let mut set = |option: String| {
        options.push("-o".to_owned());
        options.push(option);
    };
    match sharing {
        Sharing::Shared => {
            set(format!("ControlPath={}", option_word(socket)));
            set("ControlMaster=no".to_owned());
        }
        Sharing::Keeper => {
            set(format!("ControlPath={}", option_word(socket)));
            set("ControlMaster=yes".to_owned());
            set(format!("ControlPersist={KEPT_SECONDS}"));
            set(format!("ServerAliveInterval={every}"));
            set(format!("ServerAliveCountMax={misses}"));
        }
        Sharing::Alone => {
            set("ControlPath=none".to_owned());
            set("ControlMaster=no".to_owned());
            set(format!("ServerAliveInterval={every}"));
            set(format!("ServerAliveCountMax={misses}"));
        }
    }
    if sharing == Sharing::Keeper {
        // No command and no terminal, and into the background once the
        // login is through, so starting it returns when it is ready to use.
        options.extend(["-N".to_owned(), "-f".to_owned()]);
    }
    options
}

/// A path as one word of the command line `ssh` hands to a shell, with the
/// percent signs `ssh` would otherwise take for its own.
fn shell_word(path: &Path) -> String {
    let text = path.display().to_string().replace('%', "%%");
    format!("'{}'", text.replace('\'', "'\\''"))
}

/// A path as the value of an `ssh` option.
fn option_word(path: &Path) -> String {
    let text = path.display().to_string().replace('%', "%%");
    if text.contains(' ') {
        format!("\"{text}\"")
    } else {
        text
    }
}

/// Where the shared connection to the reader with `serial` is found.
///
/// Beside the rest of what this program keeps, unless that would be longer
/// than a socket's name may be, which is about a hundred bytes and less on
/// some systems. Then it is in the temporary folder, under a name no other
/// account's would have.
#[must_use]
pub fn socket_in(config: &Path, serial: &str) -> PathBuf {
    socket_named(config, &format!("cable-{serial}"))
}

/// Where a shared connection called `name` is found: [`socket_in`] for any
/// connection this program shares.
#[must_use]
pub fn socket_named(config: &Path, name: &str) -> PathBuf {
    const LONGEST: usize = 90;
    let beside = config.join(name);
    if beside.as_os_str().len() <= LONGEST {
        return beside;
    }
    let account = std::env::var("USER").unwrap_or_default();
    Path::new("/tmp").join(format!("kobo-{account}-{name}"))
}

/// The options for a connection to `host`, and the shared connection made
/// ready for it, when `host` is a reader on the cable. Nothing for any
/// other host, and nothing when the reader is not plugged in, which leaves
/// `ssh` to fail on a host no network has.
///
/// `keeper` builds the `ssh` command for the shared connection from the
/// options it is given: the caller knows the key and the host key to hold
/// it to, and this module knows nothing about either.
pub fn prepare(
    host: &str,
    sharing: Sharing,
    keeper: impl FnOnce(Vec<String>) -> Command,
) -> Option<Vec<String>> {
    let serial = serial_of(host)?;
    let line = line_of(&serial)?;
    let program = std::env::current_exe().ok()?;
    let socket = socket_in(&crate::clip_delivery::config_root(), &serial);
    match sharing {
        Sharing::Shared => share(host, &socket, || {
            keeper(options(&program, &line.port, &socket, Sharing::Keeper))
        }),
        Sharing::Alone => stop_sharing(host, &socket),
        Sharing::Keeper => {}
    }
    Some(options(&program, &line.port, &socket, sharing))
}

/// Ends the shared connection to the reader on the cable that `host` is
/// spelt for, for when it has stopped answering.
pub fn drop_connection(host: &str) {
    if let Some(serial) = serial_of(host) {
        stop_sharing(
            host,
            &socket_in(&crate::clip_delivery::config_root(), &serial),
        );
    }
}

/// Makes sure the shared connection is there, starting it when it is not.
///
/// Two commands starting together would both find none and both start one,
/// and the second would find the line taken. A lock beside the socket makes
/// the second wait for the first and then find its connection there. A
/// connection that could not be started is not an error here: the command
/// that wanted it goes on to make its own, and fails or succeeds with the
/// words `ssh` has for it.
pub fn share(host: &str, socket: &Path, keeper: impl FnOnce() -> Command) {
    if sharing_now(host, socket) {
        return;
    }
    if let Some(folder) = socket.parent() {
        let _ = fs::create_dir_all(folder);
    }
    let lock = fs::File::create(socket.with_extension("lock"));
    if let Ok(lock) = &lock {
        let _ = kobo_abi::lock_exclusive(lock);
    }
    if sharing_now(host, socket) {
        return;
    }
    // What a connection that died without tidying left behind. `ssh` will
    // not share through a path that is already there.
    let _ = fs::remove_file(socket);
    let _ = keeper()
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status();
}

/// Whether a shared connection to `host` is running behind `socket`.
pub fn sharing_now(host: &str, socket: &Path) -> bool {
    socket.exists() && control(host, socket, "check")
}

/// Ends the shared connection, so that a login of its own can have the line.
pub fn stop_sharing(host: &str, socket: &Path) {
    if socket.exists() {
        let _ = control(host, socket, "exit");
    }
}

fn control(host: &str, socket: &Path, order: &str) -> bool {
    Command::new("ssh")
        .args(["-o", &format!("ControlPath={}", option_word(socket))])
        .args(["-O", order, host])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .is_ok_and(|status| status.success())
}

/// Carries one connection for `ssh`: this process's input to the port and
/// the port's answers to this process's output.
///
/// # Errors
/// When the port cannot be had, in words `ssh` shows above its own.
pub fn carry(arguments: &[String]) -> Result<(), String> {
    let [port] = arguments else {
        return Err(format!("usage: kobo {CARRY} PORT"));
    };
    carry_on(Path::new(port))
}

#[cfg(unix)]
fn carry_on(port: &Path) -> Result<(), String> {
    kobo_abi::cable::carry(port).map_err(|error| error.to_string())
}

#[cfg(not(unix))]
fn carry_on(_port: &Path) -> Result<(), String> {
    Err("a reader on the cable is not reached from this system yet".to_owned())
}

fn said(program: &str, arguments: &[&str]) -> Option<String> {
    let output = Command::new(program)
        .args(arguments)
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output()
        .ok()?;
    output
        .status
        .success()
        .then(|| String::from_utf8_lossy(&output.stdout).into_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn saved(readers: &[(&str, &str)]) -> crate::readers::Store {
        crate::readers::Store {
            readers: readers
                .iter()
                .map(|(nickname, serial)| crate::readers::SavedReader {
                    nickname: (*nickname).to_owned(),
                    serial: (*serial).to_owned(),
                    addresses: Vec::new(),
                    tailscale: None,
                    paired: true,
                })
                .collect(),
        }
    }

    /// Every host leads back to the reader it was made for, and no two
    /// readers have the same one.
    fn each_host_is_one_readers(store: &crate::readers::Store) {
        let hosts = hosts(store);
        for (host, serial) in &hosts {
            assert!(is_host(host), "{host}");
            assert_eq!(serial_in(store, host).as_deref(), Some(*serial), "{host}");
            assert_eq!(
                hosts.iter().filter(|(other, _)| other == host).count(),
                1,
                "{host} is shared"
            );
        }
    }

    #[test]
    fn telling_two_readers_apart_never_makes_the_host_of_a_third() {
        // "Clara" and "clara!" spell the same word, and the end of the
        // first one's serial makes the very name the third is saved under.
        let store = saved(&[
            ("Clara", "N111111190AB"),
            ("clara!", "N2222222CDEF"),
            ("clara-90ab", "N33333334567"),
        ]);
        each_host_is_one_readers(&store);
        assert_eq!(hosts(&store).len(), 3);
        for reader in &store.readers {
            let host = host_in(&store, &reader.serial).expect("a host");
            assert_eq!(
                serial_in(&store, &host).as_deref(),
                Some(reader.serial.as_str())
            );
        }
    }

    #[test]
    fn two_readers_whose_serials_end_alike_take_more_of_them() {
        let store = saved(&[("Kobo", "N1110000AAAA90AB"), ("kobo", "N2220000BBBB90AB")]);
        each_host_is_one_readers(&store);
        assert_eq!(hosts(&store).len(), 2);
    }

    #[test]
    fn readers_that_cannot_be_told_apart_have_no_host_at_all() {
        // The same name and the same serial twice is a store somebody
        // edited by hand. Neither is guessed at.
        let store = saved(&[("Kobo", "N1"), ("kobo", "N1"), ("study", "N2")]);
        each_host_is_one_readers(&store);
        assert_eq!(hosts(&store), [("usb-study".to_owned(), "N2")]);
        assert_eq!(host_in(&store, "N1"), None);
    }

    #[test]
    fn a_serial_with_anything_but_letters_and_digits_still_makes_a_host() {
        let store = saved(&[("Kobo", "N1.2:3é4"), ("kobo", "N9.8:7é6")]);
        each_host_is_one_readers(&store);
        assert_eq!(hosts(&store).len(), 2);
    }

    #[test]
    fn a_cable_host_is_the_readers_saved_name_and_never_its_serial() {
        let store = saved(&[("Clara BW", "N1234567890AB"), ("kitchen", "N4180000000CD")]);
        assert_eq!(
            host_in(&store, "N1234567890AB").as_deref(),
            Some("usb-clara-bw")
        );
        assert_eq!(
            host_in(&store, "N4180000000CD").as_deref(),
            Some("usb-kitchen")
        );
        assert_eq!(host_in(&store, "N0000000000ZZ"), None);
        assert_eq!(
            serial_in(&store, "usb-clara-bw").as_deref(),
            Some("N1234567890AB")
        );
        assert_eq!(serial_in(&store, "usb-study"), None);
        assert_eq!(serial_in(&store, "192.168.1.23"), None);
        assert_eq!(serial_in(&store, "kitchen"), None);
        assert_eq!(place("usb-clara-bw"), "on the cable");
        assert_eq!(place("192.168.1.23"), "at 192.168.1.23");
    }

    #[cfg(unix)]
    #[test]
    fn both_ends_of_the_cable_spell_the_serial_number_the_same_way() {
        assert_eq!(SERIAL_PREFIX, kobo_abi::cable::SERIAL_PREFIX);
    }

    #[test]
    fn a_name_on_a_network_that_happens_to_begin_the_same_way_is_not_a_cable_host() {
        assert!(is_host("usb-clara-bw"));
        assert!(!is_host("usb-"));
        assert!(!is_host("usb-hub.tailnet.example"));
        assert!(!is_host("usb-1::2"));
        assert!(!is_host("clara"));
    }

    #[test]
    fn two_readers_whose_names_spell_alike_are_told_apart_and_odd_names_still_spell() {
        let store = saved(&[
            ("Clara", "N1234567890AB"),
            ("clara!", "N4180000000CD"),
            ("  ", "N5550000000EF"),
        ]);
        assert_eq!(
            host_in(&store, "N1234567890AB").as_deref(),
            Some("usb-clara-90ab")
        );
        assert_eq!(
            host_in(&store, "N4180000000CD").as_deref(),
            Some("usb-clara-00cd")
        );
        assert_eq!(
            host_in(&store, "N5550000000EF").as_deref(),
            Some("usb-reader")
        );
        assert_eq!(
            serial_in(&store, "usb-clara-00cd").as_deref(),
            Some("N4180000000CD")
        );
        assert_eq!(serial_in(&store, "usb-clara"), None);
    }

    /// The registry as a Mac prints it with one reader on the cable beside a
    /// device that has a port and no serial number, and a hub above both.
    const REGISTRY: &str = r#"
+-o USB3.0 Hub@02000000  <class IOUSBHostDevice, id 0x1000, registered, matched, active, busy 0, retain 20>
  |   "USB Serial Number" = "cobaltNOTAREADER"
  |   "idVendor" = 1507
  +-o Board@02200000  <class IOUSBHostDevice, id 0x1001, registered, matched, active, busy 0, retain 20>
  | |   "idVendor" = 9025
  | +-o CDC ACM Data@1  <class IOUSBHostInterface, id 0x1002, registered, matched, active, busy 0, retain 6>
  |   +-o IOSerialBSDClient  <class IOSerialBSDClient, id 0x1003, registered, matched, active, busy 0, retain 5>
  |         "IOCalloutDevice" = "/dev/cu.usbmodem2201"
  +-o Kobo reader@02100000  <class IOUSBHostDevice, id 0x1004, registered, matched, active, busy 0 (283 ms), retain 27>
    |   "USB Serial Number" = "cobaltN1234567890AB"
    |   "idVendor" = 7531
    +-o CDC Abstract Control Model (ACM)@0  <class IOUSBHostInterface, id 0x1005, registered, matched, active, busy 0, retain 9>
    | |   "USB Serial Number" = "cobaltN1234567890AB"
    +-o CDC ACM Data@1  <class IOUSBHostInterface, id 0x1006, registered, matched, active, busy 0, retain 6>
      |   "USB Serial Number" = "cobaltN1234567890AB"
      +-o AppleUSBACMData  <class AppleUSBACMData, id 0x1007, registered, matched, active, busy 0, retain 7>
        +-o IOSerialBSDClient  <class IOSerialBSDClient, id 0x1008, registered, matched, active, busy 0, retain 5>
              "IOTTYDevice" = "usbmodem2101"
              "IOCalloutDevice" = "/dev/cu.usbmodem2101"
"#;

    #[test]
    fn a_readers_port_is_found_by_the_serial_number_above_it_in_the_registry() {
        assert_eq!(
            lines_in_registry(REGISTRY),
            [Line {
                serial: "N1234567890AB".into(),
                port: "/dev/cu.usbmodem2101".into(),
            }]
        );
        let named = REGISTRY.replace("Kobo reader", "Cobalt on Clara BW");
        assert_eq!(lines_in_registry(&named), lines_in_registry(REGISTRY));
        assert_eq!(lines_in_registry(""), []);
    }

    #[test]
    fn a_linux_port_name_gives_its_readers_serial_and_other_ports_give_none() {
        assert_eq!(
            serial_in_name("usb-Cobalt_Kobo_reader_cobaltN1234567890AB-if00").as_deref(),
            Some("N1234567890AB")
        );
        assert_eq!(
            serial_in_name("usb-Cobalt_Cobalt_on_Clara_BW_cobaltN1234567890AB-if00").as_deref(),
            Some("N1234567890AB")
        );
        assert_eq!(serial_in_name("usb-Arduino_Uno_85735313-if00"), None);
        assert_eq!(serial_in_name("usb-Cobalt_Kobo_reader_cobalt-if00"), None);
        assert_eq!(serial_in_name("pci-0000"), None);
    }

    #[test]
    fn every_command_rides_the_shared_connection_and_only_its_keeper_stays_behind() {
        let program = Path::new("/Applications/Cobalt.app/Contents/Resources/kobo");
        let port = Path::new("/dev/cu.usbmodem2101");
        let socket = Path::new("/Users/someone/.config/kobo/cable-N1");
        let carried = "ProxyCommand='/Applications/Cobalt.app/Contents/Resources/kobo' \
                       __cable-line '/dev/cu.usbmodem2101'";
        assert_eq!(
            options(program, port, socket, Sharing::Shared),
            [
                "-o",
                carried,
                "-o",
                "ControlPath=/Users/someone/.config/kobo/cable-N1",
                "-o",
                "ControlMaster=no",
            ]
        );
        let keeper = options(program, port, socket, Sharing::Keeper);
        assert!(keeper.contains(&"ControlMaster=yes".to_owned()));
        assert!(keeper.contains(&"ControlPersist=120".to_owned()));
        assert!(keeper.contains(&"ServerAliveInterval=15".to_owned()));
        assert_eq!(keeper[keeper.len() - 2..], ["-N", "-f"]);
        let alone = options(program, port, socket, Sharing::Alone);
        assert!(alone.contains(&"ControlPath=none".to_owned()));
        assert!(!alone.contains(&"-f".to_owned()));
    }

    #[test]
    fn a_program_path_with_a_space_a_quote_or_a_percent_is_still_one_word() {
        let options = options(
            Path::new("/Users/o'neil/Application Support/100%/kobo"),
            Path::new("/dev/cu.usbmodem2101"),
            Path::new("/Users/o'neil/My Config/cable-N1"),
            Sharing::Shared,
        );
        assert_eq!(
            options[1],
            "ProxyCommand='/Users/o'\\''neil/Application Support/100%%/kobo' \
             __cable-line '/dev/cu.usbmodem2101'"
        );
        assert_eq!(
            options[3],
            "ControlPath=\"/Users/o'neil/My Config/cable-N1\""
        );
    }

    #[test]
    fn the_shared_connection_is_kept_beside_the_readers_unless_that_is_too_long_a_name() {
        assert_eq!(
            socket_in(Path::new("/Users/someone/.config/kobo"), "N1"),
            Path::new("/Users/someone/.config/kobo/cable-N1")
        );
        let deep = PathBuf::from(format!("/{}", "folder/".repeat(20)));
        let placed = socket_in(&deep, "N1");
        assert!(placed.starts_with("/tmp"), "{}", placed.display());
        assert!(placed.to_string_lossy().ends_with("cable-N1"));
    }
}
