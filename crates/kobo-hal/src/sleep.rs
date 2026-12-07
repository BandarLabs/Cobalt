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

/// Attempts before the sleep is given up. Four spans about eight seconds,
/// which outlasts the display's longest measured refusal after a refresh.
pub const ATTEMPTS: u32 = 4;

/// How long a write to the chip's power node may take. A healthy write takes
/// milliseconds. A wedged chip is reported to block it, and the session loop
/// must not block with it.
const RADIO_WRITE_LIMIT: Duration = Duration::from_secs(5);

/// How long the interface may take to go or come back once the chip is
/// told. Both were immediate when measured.
const LINK_LIMIT: Duration = Duration::from_secs(4);

#[derive(Debug)]
pub enum SleepError {
    /// The deep-sleep flag could not be set, so nothing was attempted.
    Flag(io::Error),
    /// Something wanted the reader awake before the kernel was asked.
    Interrupted,
    /// Every attempt was refused. Carries the last refusal.
    Refused(io::Error),
}

impl std::fmt::Display for SleepError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Flag(error) => write!(formatter, "the deep-sleep flag would not set: {error}"),
            Self::Interrupted => write!(formatter, "the reader was used before it slept"),
            Self::Refused(error) => write!(
                formatter,
                "the kernel refused to sleep {ATTEMPTS} times, last with: {error}"
            ),
        }
    }
}

/// The kernel's sleep, on a reader where it has been measured to work.
#[derive(Debug)]
pub struct KernelSleep {
    power: PathBuf,
    uptime: PathBuf,
}

impl KernelSleep {
    /// The kernel's sleep, if this is a `MediaTek` reader whose kernel offers
    /// it. Readers with other chips put their radios to sleep differently,
    /// and nothing here has been measured on them, so they get nothing.
    #[must_use]
    pub fn open() -> Option<Self> {
        Self::open_in(
            Path::new(POWER),
            Path::new(UPTIME),
            Path::new(crate::soc_watchdog::WDK),
        )
    }

    fn open_in(power: &Path, uptime: &Path, mediatek: &Path) -> Option<Self> {
        let offers = fs::read_to_string(power.join("state"))
            .is_ok_and(|states| states.split_whitespace().any(|state| state == "mem"));
        (offers && mediatek.exists() && power.join("state-extended").exists()).then(|| Self {
            power: power.to_path_buf(),
            uptime: uptime.to_path_buf(),
        })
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

    fn attempts(
        &self,
        wait: &mut impl FnMut(Duration),
        wanted: &mut impl FnMut() -> bool,
    ) -> Result<Duration, SleepError> {
        wait(SETTLE);
        let mut attempt = 1;
        loop {
            if wanted() {
                return Err(SleepError::Interrupted);
            }
            let since_boot = self.since_boot();
            let started = Instant::now();
            match fs::write(self.power.join("state"), "mem") {
                Ok(()) => return Ok(asleep(since_boot, self.since_boot(), started.elapsed())),
                Err(error) if attempt >= ATTEMPTS => return Err(SleepError::Refused(error)),
                Err(_) => {
                    attempt += 1;
                    wait(RETRY_AFTER);
                }
            }
        }
    }

    /// Time since boot including time asleep, which the monotonic clock
    /// leaves out. The difference between the two is the sleep.
    fn since_boot(&self) -> Option<Duration> {
        let text = fs::read_to_string(&self.uptime).ok()?;
        let seconds = text.split_whitespace().next()?.parse::<f64>().ok()?;
        Duration::try_from_secs_f64(seconds).ok()
    }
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
    /// The write to the chip did not return in time.
    Stuck,
    Io(io::Error),
    /// The chip took the write and the interface did not follow.
    LinkDidNotFollow,
}

impl std::fmt::Display for RadioError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Stuck => write!(
                formatter,
                "the radio did not answer within {RADIO_WRITE_LIMIT:?}"
            ),
            Self::Io(error) => write!(formatter, "{error}"),
            Self::LinkDidNotFollow => write!(formatter, "the interface did not follow the radio"),
        }
    }
}

/// The Wi-Fi half of the shared chip, powered on and off under a supplicant
/// that keeps running.
#[derive(Clone, Debug)]
pub struct WifiRadio {
    node: PathBuf,
    network: PathBuf,
}

impl WifiRadio {
    /// The chip's Wi-Fi power, where the driver has created it. It does not
    /// exist until something has started Wi-Fi in this boot, and then there
    /// is no radio to switch off either.
    #[must_use]
    pub fn open() -> Option<Self> {
        Self::open_in(Path::new(WIFI_RADIO), Path::new(NETWORK))
    }

    fn open_in(node: &Path, network: &Path) -> Option<Self> {
        node.exists().then(|| Self {
            node: node.to_path_buf(),
            network: network.to_path_buf(),
        })
    }

    /// Whether a wireless interface is there, which is the radio being
    /// powered, or `None` when the interfaces cannot be listed. Counted
    /// rather than named: a second interface is still a powered radio, and
    /// the lookup that names the one radio answers nothing for two.
    #[must_use]
    pub fn powered(&self) -> Option<bool> {
        let entries = fs::read_dir(&self.network).ok()?;
        let mut wireless = false;
        for entry in entries {
            wireless |= entry.ok()?.path().join("wireless").is_dir();
        }
        Some(wireless)
    }

    /// Powers the radio off and waits until the interface has gone, which is
    /// the proof the chip will not wake the kernel.
    ///
    /// # Errors
    ///
    /// [`RadioError`] when the chip does not take the write or the interface
    /// stays.
    pub fn power_down(&self) -> Result<(), RadioError> {
        self.write("0")?;
        self.until(|radio| radio.powered() == Some(false))
    }

    /// Powers the radio on and waits until the interface is back.
    ///
    /// # Errors
    ///
    /// [`RadioError`] when the chip does not take the write or the interface
    /// does not appear.
    pub fn power_up(&self) -> Result<(), RadioError> {
        self.write("1")?;
        self.until(|radio| radio.powered() == Some(true))
    }

    /// Written on a thread of its own, because a wedged chip is reported to
    /// block this write, and the caller is the loop that serves the panel.
    /// A write that never returns leaves that thread behind, which is the
    /// lesser loss.
    fn write(&self, value: &'static str) -> Result<(), RadioError> {
        let node = self.node.clone();
        let (done, outcome) = mpsc::channel();
        thread::spawn(move || {
            let _ignored = done.send(fs::write(node, value));
        });
        match outcome.recv_timeout(RADIO_WRITE_LIMIT) {
            Ok(result) => result.map_err(RadioError::Io),
            Err(_) => Err(RadioError::Stuck),
        }
    }

    fn until(&self, done: impl Fn(&Self) -> bool) -> Result<(), RadioError> {
        let deadline = Instant::now() + LINK_LIMIT;
        while !done(self) {
            if Instant::now() >= deadline {
                return Err(RadioError::LinkDidNotFollow);
            }
            thread::sleep(Duration::from_millis(50));
        }
        Ok(())
    }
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
#[must_use]
pub fn bluetooth_held() -> Option<bool> {
    bluetooth_held_in(
        Path::new(PROCESSES),
        &BLUETOOTH_RADIOS.map(Path::new),
        Path::new(BLUETOOTH_CONTROLLERS),
    )
}

fn bluetooth_held_in(processes: &Path, nodes: &[&Path], controllers: &Path) -> Option<bool> {
    if fs::read_dir(controllers).is_ok_and(|mut listed| listed.next().is_some()) {
        return Some(true);
    }
    for node in nodes {
        if node_held_in(processes, node)? {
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
        KernelSleep::open_in(&root.join("power"), &root.join("uptime"), &root.join("wdk"))
    }

    #[test]
    fn only_a_mediatek_kernel_that_offers_mem_is_put_to_sleep_here() {
        let root = root("offers");
        assert!(kernel(&root, "freeze mem\n").is_some());
        assert!(kernel(&root, "freeze\n").is_none());
        fs::remove_file(root.join("wdk")).expect("the marker goes");
        assert!(
            KernelSleep::open_in(&root.join("power"), &root.join("uptime"), &root.join("wdk"))
                .is_none()
        );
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
        assert!(matches!(outcome, Err(SleepError::Refused(_))));
        assert_eq!(asked, ATTEMPTS);
        assert_eq!(waited.len(), ATTEMPTS as usize);
        assert!(waited[1..].iter().all(|pause| *pause == RETRY_AFTER));
        assert_eq!(
            fs::read_to_string(root.join("power/state-extended")).unwrap(),
            "0"
        );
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
        let radio = WifiRadio::open_in(&root.join("radio"), &network).expect("a radio");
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
        let radio = WifiRadio::open_in(&root.join("radio"), &network).expect("a radio");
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
            bluetooth_held_in(&processes, &nodes, &controllers),
            Some(false),
            "nothing open and no controller"
        );
        std::os::unix::fs::symlink(&standard, processes.join("880/fd/4")).expect("an open node");
        assert_eq!(
            bluetooth_held_in(&processes, &nodes, &controllers),
            Some(true)
        );
        fs::remove_file(processes.join("880/fd/4")).expect("closed again");
        fs::create_dir_all(controllers.join("hci0")).expect("a controller");
        assert_eq!(
            bluetooth_held_in(&processes, &nodes, &controllers),
            Some(true)
        );
    }

    #[test]
    fn a_radio_whose_interface_never_returns_is_reported() {
        let root = root("stays");
        let network = root.join("net");
        fs::create_dir_all(&network).expect("a network directory");
        fs::write(root.join("radio"), "").expect("a radio node");
        let radio = WifiRadio::open_in(&root.join("radio"), &network).expect("a radio");
        assert!(matches!(
            radio.power_up(),
            Err(RadioError::LinkDidNotFollow)
        ));
    }
}
