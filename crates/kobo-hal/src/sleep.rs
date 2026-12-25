//! Putting the kernel to sleep while the session keeps the panel.
//!
//! Until this existed, a reader that went to sleep under Cobalt was handed
//! back to the stock software to do it, and on a Clara BW handing back means
//! a reboot. This is the other way: the session stays, the kernel sleeps
//! under it, and the same screen is there when the owner wakes it.
//!
//! Everything here was measured on a Clara BW (`MediaTek`, kernel 4.9) before
//! it was written, because the failure modes are not in any documentation:
//!
//! - The shared Wi-Fi and Bluetooth chip wakes the kernel within milliseconds
//!   while either half is on. The kernel log says `wake up by
//!   R12_CONN2AP_WAKEUP_B` and the write to `/sys/power/state` returns as if
//!   it had slept. With Wi-Fi off and Bluetooth still on it did exactly that,
//!   so both halves have to be off, not only Wi-Fi.
//! - With both off, `mem` slept for the full thirty seconds of a clock alarm
//!   and the kernel said `wake up by R12_EINT_EVENT_B`. The wall clock moved
//!   on by itself, so nothing here sets it from the clock chip afterwards.
//! - The chip's Wi-Fi half is powered through `/dev/wmtWifi`. Writing `0`
//!   removes the interface, and the firmware's supplicant and DHCP client
//!   both survive that, the supplicant reporting `INTERFACE_DISABLED`.
//!   Writing `1` brings the interface back at once, and after the interface
//!   is raised and the supplicant told to reconnect, the reader had its
//!   address again about two seconds later, with the same two processes.
//! - `state-extended` is a flag the drivers read as they suspend. At `1` only
//!   the power key, the cover sensor, the clock alarm and the charger wake
//!   the kernel, and touch does not, which is what a reader in a bag needs.
//!
//! The display and charger drivers refuse to suspend for a while after the
//! screen changes or a cable moves, and the refusal reaches userspace as
//! "Operation not permitted". A refused attempt is retried a few times, never
//! sooner than [`RETRY_AFTER`], because the charger driver also refuses an
//! attempt made within a second of the last resume and can stay refusing.
//!
//! The i.MX readers (Clara HD, Clara 2E, Libra H2O, Libra 2, Nia) are written
//! from the kernel sources Kobo publishes for them and have not been run.
//! What differs there:
//!
//! - Their Wi-Fi chip has no power node. Its driver is a module, and a
//!   loaded driver either refuses the suspend or keeps the chip powered and
//!   able to wake the reader, so the driver is unloaded and the chip's supply
//!   cut, then both are put back afterwards with the settings the driver had.
//! - Their display refuses deep sleep until eight or nine seconds after the
//!   panel's supply went off, set per panel in the driver, so the kernel is
//!   asked for longer before the sleep is given up.
//! - A Bluetooth chip there is attached by a program the runtime does not
//!   run, so it could not be brought back; a reader with Bluetooth on is
//!   handed back to sleep instead.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::mpsc;
use std::thread;
use std::time::{Duration, Instant};

const POWER: &str = "/sys/power";
const UPTIME: &str = "/proc/uptime";
const NETWORK: &str = "/sys/class/net";
const WIFI_RADIO: &str = "/dev/wmtWifi";
const DEVICE_TREE: &str = "/proc/device-tree/compatible";
const MODULES: &str = "/proc/modules";
const SYSTEM_MODULES: &str = "/sys/module";
/// Where the firmware keeps each board's driver modules, one folder per
/// platform.
const DRIVERS: &str = "/drivers";
/// The chip's Bluetooth node under the vendor service, then the one the same
/// chip has on firmware that runs the standard Linux Bluetooth stack instead.
const BLUETOOTH_RADIOS: [&str; 2] = ["/dev/stpbt", "/dev/wmtBluetooth"];
/// Where the standard stack lists a controller it has attached.
const BLUETOOTH_CONTROLLERS: &str = "/sys/class/bluetooth";
const PROCESSES: &str = "/proc";

/// How long the deep-sleep flag is set before `mem` is written. The flag is a
/// plain variable, so the wait is for the display and touch work that setting
/// it lets drain, not for the flag.
pub const SETTLE: Duration = Duration::from_secs(2);

/// Between refused attempts. Comfortably past the second within which the
/// charger driver refuses any attempt after a resume, and a refused attempt
/// counts as one.
pub const RETRY_AFTER: Duration = Duration::from_secs(2);

/// The Clara BW display controller can still have its power-off timer
/// pending on the fourth attempt after a wallpaper refresh. Allow two more
/// attempts, checking for input and due alarms before each one.
pub const ATTEMPTS: u32 = 6;

/// Attempts on an i.MX reader. Its display driver refuses deep sleep until a
/// fixed interval after the panel's supply went off, and the driver sets that
/// interval from the panel: eight seconds on the six-inch boards, nine on the
/// seven-inch ones. Seven attempts reach fourteen seconds, which outlasts
/// both with the settle before them.
pub const IMX_ATTEMPTS: u32 = 7;

/// How long a write to the chip's power node may take. A healthy write takes
/// milliseconds. A wedged chip is reported to block it, and the session loop
/// must not block with it.
const RADIO_WRITE_LIMIT: Duration = Duration::from_secs(5);

/// How long loading or unloading one driver module may take. Loading one
/// starts the chip's firmware, which takes a second or two.
const MODULE_LIMIT: Duration = Duration::from_secs(10);

/// How long the interface may take to go or come back once the chip is
/// told. Both were immediate when measured on the `MediaTek` chip.
const LINK_LIMIT: Duration = Duration::from_secs(4);

/// How long the interface may take to appear after its driver module is
/// loaded, which the firmware's own scripts give about two seconds.
const MODULE_LINK_LIMIT: Duration = Duration::from_secs(8);

/// The pause the firmware's own scripts leave between taking an interface
/// down, unloading its driver and cutting the chip's supply, and between the
/// supply and the driver on the way back.
const MODULE_PAUSE: Duration = Duration::from_millis(250);

/// The Wi-Fi drivers Kobo's i.MX readers load, in the order they load: the
/// NXP chip's support module comes before the driver that uses it, and is
/// unloaded after it.
const WIFI_DRIVERS: [&str; 8] = [
    "mlan", "moal", "8189fs", "8192es", "8821cs", "8723ds", "bcmdhd", "dhd",
];

/// The module whose loading switches the Wi-Fi chip's supply on and whose
/// unloading switches it off, on the boards that have one.
const WIFI_SUPPLY: &str = "sdio_wifi_pwr";

/// The module that powers the Bluetooth half of a combined chip on i.MX.
const BLUETOOTH_SUPPLY: &str = "sdio_bt_pwr";

/// The programs that attach a Bluetooth chip to the standard stack over a
/// serial line on i.MX. Running, they hold the chip on.
const BLUETOOTH_ATTACHERS: [&str; 2] = ["hciattach", "rtk_hciattach"];

/// Driver settings worth carrying from one load to the next: the country the
/// radio may transmit for, and the NXP chip's configuration file.
const DRIVER_SETTINGS: [&str; 3] = ["rtw_country_code", "reg_alpha2", "mod_para"];

/// The NXP chip's configuration as the firmware loads it, for when the loaded
/// driver does not say.
const NXP_CONFIGURATION: &str = "mod_para=nxp/wifi_mod_para_sd8987.conf";

/// The shortest time asleep that counts as having slept.
///
/// The kernel takes the request, starts to suspend and can be woken again
/// before it has finished: by a radio that was not as far down as it read,
/// most of all, which wakes this chip within milliseconds. The write then
/// returns as if the reader had slept. Taken at its word, that put the
/// session's screen back up with the light on, waited a quarter of a minute
/// for an owner who was not there, and went through the whole of going to
/// sleep again, twenty times over before the session gave up. A sleep this
/// short is nobody waking the reader: an owner's press is found waiting in
/// the queue before the next attempt and ends the sleep there.
pub const SHORTEST_SLEEP: Duration = Duration::from_secs(1);

#[derive(Debug)]
pub enum SleepError {
    /// The deep-sleep flag could not be set, so nothing was attempted.
    Flag(io::Error),
    /// Something wanted the reader awake before the kernel was asked.
    Interrupted,
    /// Every attempt was refused. Carries how many and the last refusal.
    Refused { attempts: u32, last: io::Error },
    /// The kernel took every attempt and each time was awake again at once.
    Bounced { attempts: u32 },
}

impl std::fmt::Display for SleepError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Flag(error) => write!(formatter, "the deep-sleep flag would not set: {error}"),
            Self::Interrupted => write!(formatter, "the reader was used before it slept"),
            Self::Refused { attempts, last } => write!(
                formatter,
                "the kernel refused to sleep {attempts} times, last with: {last}"
            ),
            Self::Bounced { attempts } => write!(
                formatter,
                "the kernel woke at once {attempts} times{}",
                last_wake_reason().map_or_else(String::new, |reason| format!(" ({reason})"))
            ),
        }
    }
}

/// Which kind of reader this is, as far as sleeping goes: the two differ in
/// how their radios are powered and how long their displays refuse.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Family {
    /// The `MediaTek` readers: Clara BW, Clara Colour, Libra Colour and
    /// Elipsa 2E. Measured on a Clara BW.
    MediaTek,
    /// The i.MX readers: Clara HD, Clara 2E, Libra H2O, Libra 2 and Nia.
    /// Written from the kernel sources Kobo publishes for them and not yet
    /// run on one. `platform` names the firmware's folder of driver modules.
    Imx { platform: &'static str },
}

impl Family {
    /// How many times the kernel is asked before the sleep is given up.
    #[must_use]
    pub const fn attempts(self) -> u32 {
        match self {
            Self::MediaTek => ATTEMPTS,
            Self::Imx { .. } => IMX_ATTEMPTS,
        }
    }

    /// The family of this reader, if it is one sleep in place knows.
    ///
    /// The `MediaTek` watchdog's node is looked for first, because that is
    /// the test the measured path was written against. Otherwise the device
    /// tree says which chip this is; the 6SLL and 6ULL are the i.MX chips
    /// Kobo's supported readers use.
    fn of(compatible: &Path, mediatek: &Path) -> Option<Self> {
        if mediatek.exists() {
            return Some(Self::MediaTek);
        }
        let names = fs::read(compatible).ok()?;
        names.split(|byte| *byte == 0).find_map(|name| match name {
            b"fsl,imx6sll" => Some(Self::Imx {
                platform: "mx6sll-ntx",
            }),
            b"fsl,imx6ull" => Some(Self::Imx {
                platform: "mx6ull-ntx",
            }),
            _ => None,
        })
    }
}

/// The kernel's sleep, on a reader whose family is known.
#[derive(Debug)]
pub struct KernelSleep {
    power: PathBuf,
    uptime: PathBuf,
    family: Family,
}

impl KernelSleep {
    /// The kernel's sleep, if this reader is one of a family whose radios
    /// this knows how to put down and whose kernel offers it. Other readers
    /// get nothing and hand back to sleep as they always did.
    #[must_use]
    pub fn open() -> Option<Self> {
        Self::open_in(
            Path::new(POWER),
            Path::new(UPTIME),
            Path::new(DEVICE_TREE),
            Path::new(crate::soc_watchdog::WDK),
        )
    }

    fn open_in(power: &Path, uptime: &Path, compatible: &Path, mediatek: &Path) -> Option<Self> {
        let offers = fs::read_to_string(power.join("state"))
            .is_ok_and(|states| states.split_whitespace().any(|state| state == "mem"));
        if !offers || !power.join("state-extended").exists() {
            return None;
        }
        Some(Self {
            power: power.to_path_buf(),
            uptime: uptime.to_path_buf(),
            family: Family::of(compatible, mediatek)?,
        })
    }

    #[must_use]
    pub const fn family(&self) -> Family {
        self.family
    }

    /// The Wi-Fi radio as it is now, ready to be put down and brought back.
    ///
    /// Read just before each sleep rather than once, because on i.MX it
    /// records which driver is loaded and with what settings, and that is
    /// whatever the stock reader last chose. `None` where there is no radio
    /// to switch: a `MediaTek` chip whose Wi-Fi was never started this boot.
    #[must_use]
    pub fn wifi_radio(&self) -> Option<WifiRadio> {
        let network = PathBuf::from(NETWORK);
        match self.family {
            Family::MediaTek => WifiRadio::chip_in(Path::new(WIFI_RADIO), &network),
            Family::Imx { platform } => Some(WifiRadio {
                supply: Supply::Modules(DriverModules::read_in(
                    Path::new(MODULES),
                    Path::new(SYSTEM_MODULES),
                    &Path::new(DRIVERS).join(platform),
                    Path::new(kobo_abi::ntx_io::PATH),
                )?),
                network,
            }),
        }
    }

    /// Sleeps, and returns how long the kernel was asleep once it wakes.
    ///
    /// `wait` is given every pause, so the caller can keep its heartbeat
    /// going through them. `wanted` is asked before every attempt whether
    /// someone has used the reader since the sleep began; if so the sleep is
    /// abandoned rather than ignoring them. The flag goes back to `0` on every
    /// path out, because at `1` a touch no longer wakes the reader.
    ///
    /// The kernel syncs the filesystems itself as it suspends (the log says
    /// so), so nothing is synced here.
    ///
    /// # Errors
    ///
    /// [`SleepError`] when the flag cannot be set, the reader was wanted, or
    /// every attempt was refused.
    pub fn enter(
        &self,
        mut wait: impl FnMut(Duration),
        mut wanted: impl FnMut() -> bool,
    ) -> Result<Duration, SleepError> {
        fs::write(self.power.join("state-extended"), "1").map_err(SleepError::Flag)?;
        let result = self.attempts(&mut wait, &mut wanted);
        let _ignored = fs::write(self.power.join("state-extended"), "0");
        result
    }

    /// Any refusal is retried, whatever it says. The display drivers return
    /// small raw negatives that reach userspace as unrelated errors: "not
    /// permitted" on both families, and on i.MX also "no such file" while its
    /// panel supply settles.
    fn attempts(
        &self,
        wait: &mut impl FnMut(Duration),
        wanted: &mut impl FnMut() -> bool,
    ) -> Result<Duration, SleepError> {
        wait(SETTLE);
        let attempts = self.family.attempts();
        let mut attempt = 1;
        loop {
            if wanted() {
                return Err(SleepError::Interrupted);
            }
            let since_boot = self.since_boot();
            let started = Instant::now();
            match fs::write(self.power.join("state"), "mem") {
                Ok(()) => {
                    let woke = self.since_boot();
                    let asleep = asleep(since_boot, woke, started.elapsed());
                    // Only where the boot clock was read both times: without
                    // it the sleep's length is not known, and an unknown
                    // length is taken as a sleep.
                    let bounced = since_boot.is_some() && woke.is_some() && asleep < SHORTEST_SLEEP;
                    if !bounced {
                        return Ok(asleep);
                    }
                    if attempt >= attempts {
                        return Err(SleepError::Bounced { attempts });
                    }
                }
                Err(last) if attempt >= attempts => {
                    return Err(SleepError::Refused { attempts, last })
                }
                Err(_) => {}
            }
            // After a bounce as after a refusal: the charger driver refuses
            // an attempt made within a second of the last resume, and a
            // bounce is a resume.
            attempt += 1;
            wait(RETRY_AFTER);
        }
    }

    /// Time since boot including time asleep, which the monotonic clock
    /// leaves out. The difference between the two is the sleep.
    fn since_boot(&self) -> Option<Duration> {
        since_boot_in(&self.uptime)
    }
}

/// How long ago the reader started, counting the time it has slept since.
#[must_use]
pub fn since_boot() -> Option<Duration> {
    since_boot_in(Path::new(UPTIME))
}

fn since_boot_in(uptime: &Path) -> Option<Duration> {
    let text = fs::read_to_string(uptime).ok()?;
    let seconds = text.split_whitespace().next()?.parse::<f64>().ok()?;
    Duration::try_from_secs_f64(seconds).ok()
}

/// Where the kernel's own log is read, one record to a read.
const KERNEL_LOG: &str = "/dev/kmsg";

/// How long reading the kernel's log for its last wake may take. The log is
/// a ring of a few thousand records and reading it takes milliseconds; the
/// limit is for a log something else is writing as fast as it is read.
const KERNEL_LOG_LIMIT: Duration = Duration::from_millis(250);

/// What the kernel says woke it last, in its own words, or `None` where it
/// does not say or its log cannot be read.
///
/// The `MediaTek` kernel writes one line after every resume, "wake up by"
/// and a name: the power key and cover share one, the radio chip has
/// another, the charger and the clock theirs. It is the only place the
/// reason is recorded, and it is what tells a reader woken by its owner from
/// one woken by a radio that was never quite off. Read only to be written
/// into the session's log, so nothing depends on its wording.
#[must_use]
pub fn last_wake_reason() -> Option<String> {
    use std::io::Read as _;
    let mut log = fs::File::open(KERNEL_LOG).ok()?;
    // Without this a read at the end of the log waits for the next record.
    kobo_abi::set_nonblocking(&log).ok()?;
    let started = Instant::now();
    let mut record = [0_u8; 8192];
    let mut last = None;
    while started.elapsed() < KERNEL_LOG_LIMIT {
        match log.read(&mut record) {
            Ok(0) => break,
            Ok(read) => {
                if let Some(reason) = wake_reason_in(&String::from_utf8_lossy(&record[..read])) {
                    last = Some(reason);
                }
            }
            Err(error) if error.kind() == io::ErrorKind::WouldBlock => break,
            // A record overwritten while it was being read: the next read
            // starts from the oldest one still there.
            Err(error) if error.kind() == io::ErrorKind::BrokenPipe => {}
            Err(_) => break,
        }
    }
    last
}

/// The wake the kernel names in one record of its log, if it names one. A
/// record is its priority, sequence and time, a semicolon, then the text.
fn wake_reason_in(record: &str) -> Option<String> {
    let text = record.split_once(';').map_or(record, |(_, text)| text);
    let line = text.lines().next()?;
    let at = line.find("wake up by")?;
    Some(line[at..].trim().to_owned())
}

/// How long the kernel slept: the boot clock's advance less the monotonic
/// clock's. Zero where the boot clock cannot be read.
fn asleep(before: Option<Duration>, after: Option<Duration>, awake: Duration) -> Duration {
    match (before, after) {
        (Some(before), Some(after)) => after.saturating_sub(before).saturating_sub(awake),
        _ => Duration::ZERO,
    }
}

#[derive(Debug)]
pub enum RadioError {
    /// The write to the chip, or a module load, did not return in time.
    Stuck,
    Io(io::Error),
    /// The chip took the write and the interface did not follow.
    LinkDidNotFollow,
    /// Something needed to bring the radio back is missing, so it was not
    /// put down: a loaded driver whose file cannot be found, or a board with
    /// no way to switch the chip's supply.
    CannotReturn(String),
    /// A module tool ran and said no.
    Refused(String),
}

impl std::fmt::Display for RadioError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Stuck => write!(formatter, "the radio did not answer in time"),
            Self::Io(error) => write!(formatter, "{error}"),
            Self::LinkDidNotFollow => write!(formatter, "the interface did not follow the radio"),
            Self::CannotReturn(why) => write!(formatter, "it could not be brought back: {why}"),
            Self::Refused(what) => write!(formatter, "{what} failed"),
        }
    }
}

/// The Wi-Fi radio, powered off and on under a supplicant that keeps
/// running.
#[derive(Clone, Debug)]
pub struct WifiRadio {
    supply: Supply,
    network: PathBuf,
}

/// How the radio's power is switched.
#[derive(Clone, Debug)]
enum Supply {
    /// The `MediaTek` chip's own power node, written `0` and `1`.
    Chip(PathBuf),
    /// The i.MX boards: the driver modules come out and the supply is cut.
    Modules(DriverModules),
}

impl WifiRadio {
    /// The `MediaTek` chip's Wi-Fi power, where the driver has created the
    /// node. It does not exist until something has started Wi-Fi in this
    /// boot, and then there is no radio to switch off either.
    fn chip_in(node: &Path, network: &Path) -> Option<Self> {
        node.exists().then(|| Self {
            supply: Supply::Chip(node.to_path_buf()),
            network: network.to_path_buf(),
        })
    }

    /// Whether the radio is powered, or `None` when that cannot be read.
    ///
    /// A wireless interface is a powered radio on every family. On i.MX a
    /// loaded driver or supply module is too, even before or after its
    /// interface, and that is read from the kernel each time rather than from
    /// what was loaded when the radio was read.
    #[must_use]
    pub fn powered(&self) -> Option<bool> {
        let interfaces = !wireless_interfaces(&self.network)?.is_empty();
        Some(match &self.supply {
            Supply::Chip(_) => interfaces,
            Supply::Modules(modules) => interfaces || !modules.unloaded(),
        })
    }

    /// Powers the radio off and waits until it has gone, which is the proof
    /// it will not wake the kernel.
    ///
    /// # Errors
    ///
    /// [`RadioError`] when the chip does not take it or the interface stays.
    /// On i.MX, also when something needed to bring the radio back is
    /// missing, in which case nothing was switched.
    pub fn power_down(&self) -> Result<(), RadioError> {
        match &self.supply {
            Supply::Chip(node) => {
                write_bounded(node, "0")?;
                self.until(LINK_LIMIT, |radio| radio.powered() == Some(false))
            }
            Supply::Modules(modules) => {
                let interfaces = wireless_interfaces(&self.network).unwrap_or_default();
                for step in modules.going_down(&interfaces)? {
                    step.run()?;
                }
                self.until(LINK_LIMIT, |radio| radio.powered() == Some(false))
            }
        }
    }

    /// Powers the radio on and waits until the interface is back.
    ///
    /// # Errors
    ///
    /// [`RadioError`] when the chip does not take it or the interface does
    /// not appear.
    pub fn power_up(&self) -> Result<(), RadioError> {
        match &self.supply {
            Supply::Chip(node) => {
                write_bounded(node, "1")?;
                self.until(LINK_LIMIT, |radio| radio.powered() == Some(true))
            }
            Supply::Modules(modules) => {
                for step in modules.coming_up() {
                    step.run()?;
                }
                self.until(MODULE_LINK_LIMIT, |radio| {
                    wireless_interfaces(&radio.network).is_some_and(|found| !found.is_empty())
                })
            }
        }
    }

    fn until(&self, limit: Duration, done: impl Fn(&Self) -> bool) -> Result<(), RadioError> {
        let deadline = Instant::now() + limit;
        while !done(self) {
            if Instant::now() >= deadline {
                return Err(RadioError::LinkDidNotFollow);
            }
            thread::sleep(Duration::from_millis(50));
        }
        Ok(())
    }
}

/// The wireless interfaces there are now, or `None` when they cannot be
/// listed. Every one counts: a second interface is still a powered radio.
fn wireless_interfaces(network: &Path) -> Option<Vec<String>> {
    let mut found = Vec::new();
    for entry in fs::read_dir(network).ok()? {
        let entry = entry.ok()?;
        if entry.path().join("wireless").is_dir() {
            found.push(entry.file_name().to_string_lossy().into_owned());
        }
    }
    Some(found)
}

/// Written on a thread of its own, because a wedged chip is reported to
/// block this write, and the caller is the loop that serves the panel. A
/// write that never returns leaves that thread behind, which is the lesser
/// loss.
fn write_bounded(node: &Path, value: &'static str) -> Result<(), RadioError> {
    let node = node.to_path_buf();
    bounded(RADIO_WRITE_LIMIT, move || {
        fs::write(node, value).map_err(RadioError::Io)
    })
}

fn bounded(
    limit: Duration,
    work: impl FnOnce() -> Result<(), RadioError> + Send + 'static,
) -> Result<(), RadioError> {
    let (done, outcome) = mpsc::channel();
    thread::spawn(move || {
        let _ignored = done.send(work());
    });
    outcome
        .recv_timeout(limit)
        .unwrap_or(Err(RadioError::Stuck))
}

/// What an i.MX reader's Wi-Fi is made of at the moment it is read: the
/// driver modules loaded, each with its file and settings so it can be loaded
/// again as it was, and how the chip's supply is switched.
#[derive(Clone, Debug)]
struct DriverModules {
    modules: PathBuf,
    drivers: Vec<Driver>,
    supply: SupplySwitch,
}

#[derive(Clone, Debug, Eq, PartialEq)]
struct Driver {
    name: &'static str,
    file: Option<PathBuf>,
    settings: Vec<String>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
enum SupplySwitch {
    /// Unloading this module cuts the supply and loading it restores it.
    /// `None` when it is loaded but its file cannot be found.
    Module(Option<PathBuf>),
    /// The board-control device switches it.
    Device(PathBuf),
    /// Neither: the supply cannot be switched from here.
    Missing,
}

/// One thing done to the radio.
#[derive(Clone, Debug, Eq, PartialEq)]
enum Step {
    /// An interface taken down.
    Interface {
        name: String,
    },
    Pause,
    Unload(&'static str),
    Load {
        file: PathBuf,
        settings: Vec<String>,
    },
    Supply {
        device: PathBuf,
        on: bool,
    },
}

impl DriverModules {
    /// Reads which Wi-Fi drivers are loaded, from the kernel's module list,
    /// their settings from `system`, and where their files are under
    /// `drivers`, the firmware's folder for this board. `None` when the
    /// module list cannot be read.
    fn read_in(modules: &Path, system: &Path, drivers: &Path, device: &Path) -> Option<Self> {
        let loaded = loaded_modules(modules)?;
        let file = |name: &str| {
            [
                drivers.join("wifi").join(format!("{name}.ko")),
                drivers.join(format!("{name}.ko")),
            ]
            .into_iter()
            .find(|path| path.is_file())
        };
        let drivers_loaded = WIFI_DRIVERS
            .into_iter()
            .filter(|name| loaded.iter().any(|loaded| loaded == name))
            .map(|name| Driver {
                name,
                file: file(name),
                settings: settings_of(&system.join(name), name),
            })
            .collect();
        let supply = if loaded.iter().any(|name| name == WIFI_SUPPLY) {
            SupplySwitch::Module(file(WIFI_SUPPLY))
        } else if device.exists() {
            SupplySwitch::Device(device.to_path_buf())
        } else {
            SupplySwitch::Missing
        };
        Some(Self {
            modules: modules.to_path_buf(),
            drivers: drivers_loaded,
            supply,
        })
    }

    /// The steps that put the radio down, in the firmware's own order:
    /// interfaces down, drivers out in reverse of loading, then the supply.
    /// Refused before anything is done if the radio could not be brought
    /// back afterwards.
    fn going_down(&self, interfaces: &[String]) -> Result<Vec<Step>, RadioError> {
        if let Some(driver) = self.drivers.iter().find(|driver| driver.file.is_none()) {
            return Err(RadioError::CannotReturn(format!(
                "the file for {} was not found",
                driver.name
            )));
        }
        let cut = match &self.supply {
            SupplySwitch::Module(Some(_)) => Step::Unload(WIFI_SUPPLY),
            SupplySwitch::Module(None) => {
                return Err(RadioError::CannotReturn(format!(
                    "the file for {WIFI_SUPPLY} was not found"
                )))
            }
            SupplySwitch::Device(device) => Step::Supply {
                device: device.clone(),
                on: false,
            },
            SupplySwitch::Missing => {
                return Err(RadioError::CannotReturn(
                    "this board has no way to switch the chip's supply".to_owned(),
                ))
            }
        };
        let mut steps: Vec<Step> = interfaces
            .iter()
            .map(|name| Step::Interface { name: name.clone() })
            .collect();
        steps.push(Step::Pause);
        steps.extend(
            self.drivers
                .iter()
                .rev()
                .map(|driver| Step::Unload(driver.name)),
        );
        steps.push(Step::Pause);
        steps.push(cut);
        Ok(steps)
    }

    /// The steps that bring the radio back: the supply, then the drivers in
    /// the order they were loaded, each with the settings it had.
    fn coming_up(&self) -> Vec<Step> {
        let mut steps = Vec::new();
        match &self.supply {
            SupplySwitch::Module(Some(file)) => steps.push(Step::Load {
                file: file.clone(),
                settings: Vec::new(),
            }),
            SupplySwitch::Device(device) => steps.push(Step::Supply {
                device: device.clone(),
                on: true,
            }),
            SupplySwitch::Module(None) | SupplySwitch::Missing => {}
        }
        steps.push(Step::Pause);
        steps.extend(self.drivers.iter().filter_map(|driver| {
            driver.file.clone().map(|file| Step::Load {
                file,
                settings: driver.settings.clone(),
            })
        }));
        steps
    }

    /// Whether every driver and the supply module have gone. `false` when
    /// the module list cannot be read, so an unreadable list is a radio on.
    fn unloaded(&self) -> bool {
        loaded_modules(&self.modules).is_some_and(|loaded| {
            loaded.iter().all(|name| {
                name != WIFI_SUPPLY && !self.drivers.iter().any(|driver| driver.name == name)
            })
        })
    }
}

impl Step {
    fn run(&self) -> Result<(), RadioError> {
        match self {
            Self::Interface { name } => run_tool("ifconfig", &[name.as_str(), "down"]),
            Self::Pause => {
                thread::sleep(MODULE_PAUSE);
                Ok(())
            }
            Self::Unload(name) => run_tool("rmmod", &[name]),
            Self::Load { file, settings } => {
                let mut arguments = vec![file.to_string_lossy().into_owned()];
                arguments.extend(settings.iter().cloned());
                let arguments: Vec<&str> = arguments.iter().map(String::as_str).collect();
                run_tool("insmod", &arguments)
            }
            Self::Supply { device, on } => {
                let device = device.clone();
                let on = *on;
                bounded(RADIO_WRITE_LIMIT, move || {
                    let file = fs::OpenOptions::new()
                        .write(true)
                        .open(device)
                        .map_err(RadioError::Io)?;
                    kobo_abi::ntx_io::set_wifi_power(&file, on).map_err(RadioError::Io)
                })
            }
        }
    }
}

/// Runs one of the firmware's tools, bounded like the chip's own writes.
fn run_tool(tool: &str, arguments: &[&str]) -> Result<(), RadioError> {
    let program = ["/sbin", "/bin", "/usr/sbin", "/usr/bin"]
        .iter()
        .map(|folder| Path::new(folder).join(tool))
        .find(|path| path.is_file())
        .unwrap_or_else(|| PathBuf::from(tool));
    let described = format!("{tool} {}", arguments.join(" "));
    let arguments: Vec<String> = arguments
        .iter()
        .map(|argument| (*argument).to_owned())
        .collect();
    bounded(MODULE_LIMIT, move || {
        let status = std::process::Command::new(program)
            .args(&arguments)
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .status()
            .map_err(RadioError::Io)?;
        if status.success() {
            Ok(())
        } else {
            Err(RadioError::Refused(described))
        }
    })
}

/// The names of the loaded modules, from the kernel's list.
fn loaded_modules(modules: &Path) -> Option<Vec<String>> {
    let text = fs::read_to_string(modules).ok()?;
    Some(
        text.lines()
            .filter_map(|line| line.split_whitespace().next())
            .map(str::to_owned)
            .collect(),
    )
}

/// The settings a loaded driver was given that are worth giving it again,
/// as `name=value`. The NXP driver gets the firmware's configuration file
/// when it does not say which it was loaded with.
fn settings_of(module: &Path, name: &str) -> Vec<String> {
    let mut settings: Vec<String> = DRIVER_SETTINGS
        .into_iter()
        .filter_map(|setting| {
            let value = fs::read_to_string(module.join("parameters").join(setting)).ok()?;
            let value = value.trim();
            (!value.is_empty() && value != "(null)").then(|| format!("{setting}={value}"))
        })
        .collect();
    if name == "moal"
        && !settings
            .iter()
            .any(|setting| setting.starts_with("mod_para="))
    {
        settings.push(NXP_CONFIGURATION.to_owned());
    }
    settings
}

/// Whether any process holds the chip's Bluetooth node open, which it does
/// exactly while Bluetooth is powered: switched off through the vendor
/// service, the node was measured closed by everyone. This is read from the
/// kernel rather than asked of the service, whose answer cannot tell "off"
/// from "did not answer". `None` when the processes cannot be listed.
///
/// Either node counts, because some firmware for the same chip runs the
/// standard Linux Bluetooth stack on a node of another name, and watching only
/// the first would read "off" there whatever the radio was doing. A controller
/// that stack has attached counts as held too: whether it is powered is not
/// something this can read, and a reader that stays awake because of it hands
/// back to sleep as it always did, where one that guessed wrong would wake the
/// moment it slept.
///
/// On i.MX the chip is held on by the module that powers its Bluetooth half
/// and by the program that attaches it over a serial line, so either of those
/// counts as well.
#[must_use]
pub fn bluetooth_held() -> Option<bool> {
    bluetooth_held_in(
        Path::new(PROCESSES),
        &BLUETOOTH_RADIOS.map(Path::new),
        Path::new(BLUETOOTH_CONTROLLERS),
        Path::new(MODULES),
    )
}

fn bluetooth_held_in(
    processes: &Path,
    nodes: &[&Path],
    controllers: &Path,
    modules: &Path,
) -> Option<bool> {
    if fs::read_dir(controllers).is_ok_and(|mut listed| listed.next().is_some()) {
        return Some(true);
    }
    // A reader with no module list loads no modules, so there is nothing
    // to find in one, which is not the same as not being able to look.
    if modules.exists()
        && loaded_modules(modules)?
            .iter()
            .any(|name| name == BLUETOOTH_SUPPLY)
    {
        return Some(true);
    }
    if attacher_running(processes)? {
        return Some(true);
    }
    for node in nodes {
        if node_held_in(processes, node)? {
            return Some(true);
        }
    }
    Some(false)
}

/// Whether a program that attaches a Bluetooth chip is running.
fn attacher_running(processes: &Path) -> Option<bool> {
    for process in fs::read_dir(processes).ok()?.filter_map(Result::ok) {
        // A process that ends while it is being read is not running.
        let Ok(name) = fs::read_to_string(process.path().join("comm")) else {
            continue;
        };
        if BLUETOOTH_ATTACHERS.contains(&name.trim()) {
            return Some(true);
        }
    }
    Some(false)
}

fn node_held_in(processes: &Path, node: &Path) -> Option<bool> {
    if !node.exists() {
        return Some(false);
    }
    for process in fs::read_dir(processes).ok()?.filter_map(Result::ok) {
        let name = process.file_name();
        if !name
            .to_string_lossy()
            .bytes()
            .all(|byte| byte.is_ascii_digit())
        {
            continue;
        }
        // A process that ends while it is being read holds nothing.
        let Ok(descriptors) = fs::read_dir(process.path().join("fd")) else {
            continue;
        };
        for descriptor in descriptors.filter_map(Result::ok) {
            if fs::read_link(descriptor.path()).is_ok_and(|target| target == node) {
                return Some(true);
            }
        }
    }
    Some(false)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn root(name: &str) -> PathBuf {
        let path = std::env::temp_dir().join(format!("kobo-sleep-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&path);
        fs::create_dir_all(path.join("power")).expect("a test directory");
        path
    }

    fn kernel(root: &Path, states: &str) -> Option<KernelSleep> {
        fs::write(root.join("power/state"), states).expect("a state file");
        fs::write(root.join("power/state-extended"), "0").expect("a flag file");
        fs::write(root.join("wdk"), "enabled timeout\n0 31\n").expect("a chip marker");
        KernelSleep::open_in(
            &root.join("power"),
            &root.join("uptime"),
            &root.join("compatible"),
            &root.join("wdk"),
        )
    }

    #[test]
    fn only_a_known_kernel_that_offers_mem_is_put_to_sleep_here() {
        let root = root("offers");
        assert!(kernel(&root, "freeze mem\n").is_some());
        assert!(kernel(&root, "freeze\n").is_none());
        fs::remove_file(root.join("wdk")).expect("the marker goes");
        assert!(KernelSleep::open_in(
            &root.join("power"),
            &root.join("uptime"),
            &root.join("compatible"),
            &root.join("wdk"),
        )
        .is_none());
    }

    #[test]
    fn a_sleep_asks_for_mem_and_leaves_the_flag_down_afterwards() {
        let root = root("enter");
        let sleep = kernel(&root, "freeze mem").expect("a kernel");
        let mut waited = Vec::new();
        let slept = sleep.enter(|pause| waited.push(pause), || false);
        assert!(slept.is_ok());
        assert_eq!(fs::read_to_string(root.join("power/state")).unwrap(), "mem");
        assert_eq!(
            fs::read_to_string(root.join("power/state-extended")).unwrap(),
            "0"
        );
        assert_eq!(waited, vec![SETTLE]);
    }

    #[test]
    fn a_reader_picked_up_before_the_kernel_is_asked_is_not_put_to_sleep() {
        let root = root("wanted");
        let sleep = kernel(&root, "freeze mem").expect("a kernel");
        let outcome = sleep.enter(|_| {}, || true);
        assert!(matches!(outcome, Err(SleepError::Interrupted)));
        assert_eq!(
            fs::read_to_string(root.join("power/state")).unwrap(),
            "freeze mem"
        );
        assert_eq!(
            fs::read_to_string(root.join("power/state-extended")).unwrap(),
            "0"
        );
    }

    #[test]
    fn a_clara_can_sleep_after_four_display_timer_refusals() {
        let root = root("display-timer");
        let sleep = kernel(&root, "freeze mem").expect("a kernel");
        let state = root.join("power/state");
        fs::remove_file(&state).unwrap();
        fs::create_dir(&state).unwrap();
        let mut waits = 0;
        let result = sleep.enter(
            |_| {
                waits += 1;
                if waits == 5 {
                    fs::remove_dir(&state).unwrap();
                }
            },
            || false,
        );
        assert!(result.is_ok());
        assert_eq!(waits, 5);
        assert_eq!(fs::read_to_string(state).unwrap(), "mem");
        assert_eq!(
            fs::read_to_string(root.join("power/state-extended")).unwrap(),
            "0"
        );
    }

    #[test]
    fn a_refusing_kernel_is_asked_a_bounded_number_of_times_with_pauses_between() {
        let root = root("refused");
        let sleep = kernel(&root, "freeze mem").expect("a kernel");
        // A directory where the state file was makes every write fail, as a
        // refusal does.
        fs::remove_file(root.join("power/state")).expect("the file goes");
        fs::create_dir(root.join("power/state")).expect("a directory in its place");
        let mut waited = Vec::new();
        let mut asked = 0;
        let outcome = sleep.enter(
            |pause| waited.push(pause),
            || {
                asked += 1;
                false
            },
        );
        assert!(matches!(outcome, Err(SleepError::Refused { .. })));
        assert_eq!(asked, ATTEMPTS);
        assert_eq!(waited.len(), ATTEMPTS as usize);
        assert!(waited[1..].iter().all(|pause| *pause == RETRY_AFTER));
        assert_eq!(
            fs::read_to_string(root.join("power/state-extended")).unwrap(),
            "0"
        );
    }

    #[test]
    fn a_kernel_that_wakes_at_once_is_asked_again_and_then_given_up_as_bounced() {
        let root = root("bounced");
        let sleep = kernel(&root, "freeze mem").expect("a kernel");
        // A boot clock that does not move across the write is a sleep of no
        // length at all.
        fs::write(root.join("uptime"), "400.00 12.00\n").expect("a boot clock");
        let mut waited = Vec::new();
        let mut asked = 0;
        let outcome = sleep.enter(
            |pause| waited.push(pause),
            || {
                asked += 1;
                false
            },
        );
        assert!(matches!(
            outcome,
            Err(SleepError::Bounced { attempts: ATTEMPTS })
        ));
        assert_eq!(asked, ATTEMPTS);
        assert!(waited[1..].iter().all(|pause| *pause == RETRY_AFTER));
        assert_eq!(
            fs::read_to_string(root.join("power/state-extended")).unwrap(),
            "0"
        );
    }

    #[test]
    fn the_kernels_wake_is_read_from_one_record_of_its_log() {
        assert_eq!(
            wake_reason_in("6,2417,88123456,-;[SPM] wake up by R12_EINT_EVENT_B, timer_out = 12\n")
                .as_deref(),
            Some("wake up by R12_EINT_EVENT_B, timer_out = 12")
        );
        assert_eq!(
            wake_reason_in("6,2418,88123999,-;PM: resume of devices complete\n SUBSYSTEM=x\n"),
            None
        );
        assert_eq!(wake_reason_in(""), None);
    }

    #[test]
    fn the_time_asleep_is_what_the_boot_clock_gained_over_the_monotonic_one() {
        let before = Some(Duration::from_secs(400));
        let after = Some(Duration::from_secs(431));
        assert_eq!(
            asleep(before, after, Duration::from_secs(1)),
            Duration::from_secs(30)
        );
        assert_eq!(asleep(None, after, Duration::from_secs(1)), Duration::ZERO);
    }

    #[test]
    fn the_radio_is_down_only_once_its_interface_has_gone() {
        let root = root("radio");
        let network = root.join("net");
        fs::create_dir_all(network.join("wlan0/wireless")).expect("an interface");
        fs::write(root.join("radio"), "").expect("a radio node");
        let radio = WifiRadio::chip_in(&root.join("radio"), &network).expect("a radio");
        assert_eq!(radio.powered(), Some(true));
        let mover = {
            let network = network.clone();
            thread::spawn(move || {
                thread::sleep(Duration::from_millis(120));
                fs::remove_dir_all(network.join("wlan0")).expect("the interface goes");
            })
        };
        assert!(radio.power_down().is_ok());
        mover.join().expect("the mover finishes");
        assert_eq!(fs::read_to_string(root.join("radio")).unwrap(), "0");
        assert_eq!(radio.powered(), Some(false));
    }

    #[test]
    fn two_wireless_interfaces_are_a_powered_radio_and_an_unlistable_folder_is_unknown() {
        let root = root("two");
        let network = root.join("net");
        fs::create_dir_all(network.join("wlan0/wireless")).expect("an interface");
        fs::create_dir_all(network.join("p2p0/wireless")).expect("another");
        fs::write(root.join("radio"), "").expect("a radio node");
        let radio = WifiRadio::chip_in(&root.join("radio"), &network).expect("a radio");
        assert_eq!(radio.powered(), Some(true));
        fs::remove_dir_all(&network).expect("the folder goes");
        assert_eq!(radio.powered(), None);
    }

    #[cfg(unix)]
    #[test]
    fn bluetooth_is_held_only_while_some_process_has_its_node_open() {
        let root = root("held");
        let node = root.join("stpbt");
        let processes = root.join("proc");
        fs::create_dir_all(processes.join("1052/fd")).expect("a process");
        fs::create_dir_all(processes.join("self/fd")).expect("a link that is not a process");
        assert_eq!(
            node_held_in(&processes, &node),
            Some(false),
            "no node, nothing held"
        );
        fs::write(&node, "").expect("the node");
        assert_eq!(node_held_in(&processes, &node), Some(false));
        std::os::unix::fs::symlink(&node, processes.join("1052/fd/7")).expect("an open node");
        assert_eq!(node_held_in(&processes, &node), Some(true));
        assert_eq!(node_held_in(&root.join("missing"), &node), None);
    }

    #[cfg(unix)]
    #[test]
    fn bluetooth_is_held_through_the_other_stacks_node_or_an_attached_controller() {
        let root = root("stacks");
        let vendor = root.join("stpbt");
        let standard = root.join("wmtBluetooth");
        let controllers = root.join("bluetooth");
        let processes = root.join("proc");
        fs::create_dir_all(processes.join("880/fd")).expect("a process");
        fs::write(&standard, "").expect("the node");
        let nodes = [vendor.as_path(), standard.as_path()];
        assert_eq!(
            bluetooth_held_in(&processes, &nodes, &controllers, &root.join("modules")),
            Some(false),
            "nothing open and no controller"
        );
        std::os::unix::fs::symlink(&standard, processes.join("880/fd/4")).expect("an open node");
        assert_eq!(
            bluetooth_held_in(&processes, &nodes, &controllers, &root.join("modules")),
            Some(true)
        );
        fs::remove_file(processes.join("880/fd/4")).expect("closed again");
        fs::create_dir_all(controllers.join("hci0")).expect("a controller");
        assert_eq!(
            bluetooth_held_in(&processes, &nodes, &controllers, &root.join("modules")),
            Some(true)
        );
    }

    #[test]
    fn a_radio_whose_interface_never_returns_is_reported() {
        let root = root("stays");
        let network = root.join("net");
        fs::create_dir_all(&network).expect("a network directory");
        fs::write(root.join("radio"), "").expect("a radio node");
        let radio = WifiRadio::chip_in(&root.join("radio"), &network).expect("a radio");
        assert!(matches!(
            radio.power_up(),
            Err(RadioError::LinkDidNotFollow)
        ));
    }
    #[test]
    fn the_family_comes_from_the_mediatek_watchdog_first_and_then_the_device_tree() {
        let root = root("family");
        let compatible = root.join("compatible");
        let watchdog = root.join("wdk");
        assert_eq!(Family::of(&compatible, &watchdog), None, "nothing to go on");
        fs::write(&compatible, b"kobo,e60k02\0fsl,imx6sll\0").expect("a device tree");
        assert_eq!(
            Family::of(&compatible, &watchdog),
            Some(Family::Imx {
                platform: "mx6sll-ntx"
            })
        );
        fs::write(&compatible, b"fsl,imx6ull-14x14\0fsl,imx6ull\0").expect("a Nia");
        assert_eq!(
            Family::of(&compatible, &watchdog),
            Some(Family::Imx {
                platform: "mx6ull-ntx"
            })
        );
        fs::write(&compatible, b"allwinner,sun8iw15p1\0").expect("an unknown chip");
        assert_eq!(Family::of(&compatible, &watchdog), None);
        fs::write(&watchdog, "enabled timeout\n").expect("the watchdog");
        assert_eq!(Family::of(&compatible, &watchdog), Some(Family::MediaTek));
    }

    #[test]
    fn an_imx_kernel_is_asked_for_long_enough_to_outlast_its_display() {
        let root = root("imx-refused");
        fs::write(root.join("power/state"), "freeze standby mem").expect("a state file");
        fs::write(root.join("power/state-extended"), "0").expect("a flag file");
        fs::write(root.join("compatible"), b"fsl,imx6sll\0").expect("a device tree");
        let sleep = KernelSleep::open_in(
            &root.join("power"),
            &root.join("uptime"),
            &root.join("compatible"),
            &root.join("wdk"),
        )
        .expect("an i.MX kernel");
        fs::remove_file(root.join("power/state")).expect("the file goes");
        fs::create_dir(root.join("power/state")).expect("a directory in its place");
        let mut waited = Duration::ZERO;
        let mut asked = 0;
        let outcome = sleep.enter(
            |pause| waited += pause,
            || {
                asked += 1;
                false
            },
        );
        assert!(
            matches!(outcome, Err(SleepError::Refused { attempts, .. }) if attempts == IMX_ATTEMPTS)
        );
        assert_eq!(asked, IMX_ATTEMPTS);
        // The nine-second refusal of the seven-inch panels, with room over.
        assert!(waited >= Duration::from_secs(12));
    }

    /// A board as the NXP chip's Clara 2E has it: the support module, the
    /// driver and the supply module loaded, their files in the firmware's
    /// folder, and the driver's country recorded.
    fn nxp_board(root: &Path) -> DriverModules {
        fs::write(
            root.join("modules"),
            "moal 516096 0 - Live 0x7f0e5000 (O)\nmlan 581632 1 moal, Live 0x7f04d000 (O)\nsdio_wifi_pwr 1145 0 - Live 0x7f048000\n",
        )
        .expect("a module list");
        for file in ["wifi/moal.ko", "wifi/mlan.ko", "sdio_wifi_pwr.ko"] {
            let path = root.join("drivers").join(file);
            fs::create_dir_all(path.parent().expect("a folder")).expect("the folder");
            fs::write(path, "").expect("a module file");
        }
        fs::create_dir_all(root.join("system/moal/parameters")).expect("its settings");
        fs::write(root.join("system/moal/parameters/reg_alpha2"), "DE\n").expect("a country");
        DriverModules::read_in(
            &root.join("modules"),
            &root.join("system"),
            &root.join("drivers"),
            &root.join("ntx_io"),
        )
        .expect("a module list")
    }

    #[test]
    fn an_nxp_radio_goes_down_in_the_firmwares_order_and_returns_as_it_was_loaded() {
        let root = root("nxp");
        let modules = nxp_board(&root);
        assert_eq!(
            modules
                .going_down(&["mlan0".to_owned()])
                .expect("a way down"),
            vec![
                Step::Interface {
                    name: "mlan0".to_owned()
                },
                Step::Pause,
                Step::Unload("moal"),
                Step::Unload("mlan"),
                Step::Pause,
                Step::Unload(WIFI_SUPPLY),
            ]
        );
        assert_eq!(
            modules.coming_up(),
            vec![
                Step::Load {
                    file: root.join("drivers/sdio_wifi_pwr.ko"),
                    settings: Vec::new(),
                },
                Step::Pause,
                Step::Load {
                    file: root.join("drivers/wifi/mlan.ko"),
                    settings: Vec::new(),
                },
                Step::Load {
                    file: root.join("drivers/wifi/moal.ko"),
                    settings: vec!["reg_alpha2=DE".to_owned(), NXP_CONFIGURATION.to_owned()],
                },
            ]
        );
    }

    #[test]
    fn a_board_without_a_supply_module_switches_the_supply_through_its_control_device() {
        let root = root("realtek");
        fs::write(root.join("modules"), "8189fs 1024 0 - Live 0x0\n").expect("a module list");
        fs::create_dir_all(root.join("drivers/wifi")).expect("the folder");
        fs::write(root.join("drivers/wifi/8189fs.ko"), "").expect("a module file");
        fs::write(root.join("ntx_io"), "").expect("the control device");
        let modules = DriverModules::read_in(
            &root.join("modules"),
            &root.join("system"),
            &root.join("drivers"),
            &root.join("ntx_io"),
        )
        .expect("a module list");
        let down = modules.going_down(&[]).expect("a way down");
        assert_eq!(
            down.last(),
            Some(&Step::Supply {
                device: root.join("ntx_io"),
                on: false
            })
        );
        assert_eq!(
            modules.coming_up().first(),
            Some(&Step::Supply {
                device: root.join("ntx_io"),
                on: true
            })
        );
    }

    #[test]
    fn a_radio_that_could_not_be_brought_back_is_not_put_down() {
        let root = root("stranded");
        let modules = nxp_board(&root);
        fs::remove_file(root.join("drivers/wifi/moal.ko")).expect("a missing driver");
        let modules = DriverModules::read_in(
            &modules.modules,
            &root.join("system"),
            &root.join("drivers"),
            &root.join("ntx_io"),
        )
        .expect("a module list");
        assert!(matches!(
            modules.going_down(&[]),
            Err(RadioError::CannotReturn(_))
        ));
        fs::write(root.join("modules"), "8189fs 1024 0 - Live 0x0\n").expect("no supply module");
        fs::write(root.join("drivers/wifi/8189fs.ko"), "").expect("a module file");
        let modules = DriverModules::read_in(
            &root.join("modules"),
            &root.join("system"),
            &root.join("drivers"),
            &root.join("ntx_io"),
        )
        .expect("a module list");
        assert!(matches!(
            modules.going_down(&[]),
            Err(RadioError::CannotReturn(_))
        ));
    }

    #[test]
    fn an_imx_radio_is_powered_while_any_of_its_modules_is_loaded_even_with_no_interface() {
        let root = root("imx-powered");
        let network = root.join("net");
        fs::create_dir_all(&network).expect("no interfaces");
        let radio = WifiRadio {
            supply: Supply::Modules(nxp_board(&root)),
            network,
        };
        assert_eq!(radio.powered(), Some(true));
        fs::write(root.join("modules"), "sdio_wifi_pwr 1145 0 - Live 0x0\n")
            .expect("the drivers out");
        assert_eq!(radio.powered(), Some(true), "the supply is still on");
        fs::write(root.join("modules"), "").expect("everything out");
        assert_eq!(radio.powered(), Some(false));
    }

    #[cfg(unix)]
    #[test]
    fn bluetooth_on_imx_is_held_by_its_supply_module_or_a_running_attacher() {
        let root = root("imx-bluetooth");
        let processes = root.join("proc");
        let modules = root.join("modules");
        fs::create_dir_all(processes.join("412")).expect("a process");
        fs::write(processes.join("412/comm"), "bluetoothd\n").expect("a daemon");
        fs::write(&modules, "8723ds 1 0 - Live 0x0\n").expect("a module list");
        let held = || bluetooth_held_in(&processes, &[], &root.join("bluetooth"), &modules);
        assert_eq!(held(), Some(false));
        fs::write(&modules, "sdio_bt_pwr 1 0 - Live 0x0\n").expect("the supply module");
        assert_eq!(held(), Some(true));
        fs::write(&modules, "").expect("no modules");
        fs::write(processes.join("412/comm"), "rtk_hciattach\n").expect("an attacher");
        assert_eq!(held(), Some(true));
    }
}
