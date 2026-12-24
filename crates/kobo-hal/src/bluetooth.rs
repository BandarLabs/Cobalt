//! Bluetooth control through the firmware-owned stack.
//!
//! Clara BW/Colour devices do not expose ordinary BlueZ directly. Their
//! MediaTek service owns controller bring-up and presents BlueZ-compatible
//! objects at the custom `com.kobo.mtk.bluedroid` D-Bus destination. Other
//! models may expose `org.bluez` or `bluetoothctl`, so the backend chooses
//! the strongest interface it can prove is present and never attaches HCI or
//! unloads the shared Wi-Fi/Bluetooth kernel modules itself.

use kobo_protocol::{
    BluetoothDevice, BluetoothDeviceKind, DeviceError, DeviceResult, MAX_RADIO_DEVICES,
    MAX_RADIO_NAME,
};
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

#[cfg(unix)]
mod agent;

/// A request for the owner, never sent to an application or the trace.
pub enum Pairing<'a> {
    /// Check for cancellation while waiting for the radio.
    Waiting,
    /// Type the displayed code on the accessory.
    Type(&'a str),
    /// Verify a number on a device that can show one.
    Compare(&'a str),
    /// The accessory displays a number or has a printed PIN.
    Enter {
        digits: &'a mut String,
        limit: usize,
    },
}

const MTK_BUS: &str = "com.kobo.mtk.bluedroid";
const BLUEZ_BUS: &str = "org.bluez";
const ADAPTER: &str = "/org/bluez/hci0";
const MANAGER: &str = "/";
const DBUS_TOOLS: [&str; 4] = [
    "/usr/bin/dbus-send",
    "/bin/dbus-send",
    "/usr/local/Kobo/dbus-send",
    "/sbin/dbus-send",
];
const BLUETOOTHCTL_TOOLS: [&str; 4] = [
    "/usr/bin/bluetoothctl",
    "/usr/local/Kobo/bluetoothctl",
    "/bin/bluetoothctl",
    "/sbin/bluetoothctl",
];
const MTK_MARKERS: [&str; 4] = [
    "/usr/share/dbus-1/system-services/com.kobo.mtk.bluedroid.service",
    "/usr/local/Kobo/mtkbtd-launcher.sh",
    "/usr/local/Kobo/launch-mtkbtd.sh",
    "/usr/local/Kobo/mtkbtd",
];
/// The `MediaTek` radio's Bluetooth device node, present once its driver is
/// loaded.
const MTK_RADIO_NODE: &str = "/dev/stpbt";
/// Where the `MediaTek` stack keeps its state: its pairings, and the
/// firmware configuration its first start under Nickel writes.
const MTK_STATE_DIR: &str = "/data/misc/bluedroid";
const COMMAND_TIMEOUT: Duration = Duration::from_secs(18);
/// How long the `MediaTek` radio is given to report itself powered after it
/// is asked. Measured on a Clara BW: about a second from a running service,
/// about four when the service is started fresh.
const MTK_POWER_SETTLE: Duration = Duration::from_secs(6);
/// The vendor service and its helper, by the name the kernel gives each
/// process. The helper does not stop when the service does.
const MTK_PROCESSES: [&str; 2] = ["mtkbtd", "btservice"];

/// Whether the kernel has registered `hci0`, the controller every backend
/// below talks to.
///
/// Takes the root so it can be tested without `/sys`. `/sys/class/bluetooth`
/// existing is not enough: the directory is created by the kernel's
/// Bluetooth subsystem itself, whether or not any controller ever attaches,
/// so an empty directory is the same "no radio" case as a missing one. Only
/// a successfully-read entry counts as proof -- a transient enumeration
/// error (a controller disappearing mid-`readdir`, say) must not be read as
/// an adapter being present -- and only `hci0` specifically, since every
/// D-Bus path below (`ADAPTER`) is hardcoded to it rather than discovered: a
/// system exposing only `hci1` would otherwise pass this gate and then send
/// every request to an object nothing is listening on.
fn adapter_present(root: &Path) -> bool {
    std::fs::read_dir(root).is_ok_and(|entries| {
        entries
            .filter_map(Result::ok)
            .any(|entry| entry.file_name() == "hci0")
    })
}

/// The MTK driver is not safely re-initialised by Nickel in the same boot.
///
/// Once Cobalt changes or scans the MTK stack, panel hand-back must reboot
/// cleanly instead of starting Nickel in that already-initialised driver state.
static MTK_USED: AtomicBool = AtomicBool::new(false);

#[derive(Clone, Debug)]
enum Backend {
    Dbus {
        tool: PathBuf,
        bus: &'static str,
        mtk: bool,
    },
    Bluetoothctl(PathBuf),
}

/// Whether the `MediaTek` Bluetooth service is really installed, as opposed to
/// left behind as firmware-image scaffolding.
///
/// On Clara BW/Colour the vendor service owns controller bring-up, so
/// `/sys/class/bluetooth/hci0` (often the whole class directory) only exists
/// once that service has powered the radio -- which this runtime deliberately
/// never does on its own. [`adapter_present`] therefore cannot be the proof
/// for this backend: it reads "not brought up yet" as "no radio" (#217).
///
/// The Libra H2O case the adapter gate was written for is still refused here:
/// its MTK marker paths are zero-byte stubs, whereas a real D-Bus activation
/// file or daemon binary always has content. Only a regular, non-empty file
/// counts.
fn mtk_service_installed(markers: &[&Path]) -> bool {
    markers
        .iter()
        .any(|marker| std::fs::metadata(marker).is_ok_and(|meta| meta.is_file() && meta.len() > 0))
}

/// Chooses a backend when one can be proven, and never otherwise.
///
/// Two independent proofs are accepted:
///
/// * the kernel has registered `hci0` under `sys_root` ([`adapter_present`]),
///   which is what the `BlueZ` and `bluetoothctl` backends need; or
/// * the `MediaTek` service is genuinely installed ([`mtk_service_installed`]),
///   in which case the MTK D-Bus backend is chosen even while the radio is
///   off. An unstarted service is then reported as a disabled radio by
///   [`Bluetooth::state`] (via `bus_running`), and enabling goes through the
///   vendor's own `BluedroidManager1.On`, which brings `hci0` up itself.
///
/// Both roots are parameters rather than hardcoded so tests can reproduce the
/// Libra H2O (stub markers, no adapter) and the Clara (real service, no
/// adapter yet) without a device.
fn select_backend(sys_root: &Path, mtk_markers: &[&Path]) -> Option<Backend> {
    let adapter = adapter_present(sys_root);
    let mtk_real = mtk_service_installed(mtk_markers);
    if !adapter && !mtk_real {
        return None;
    }
    let dbus = DBUS_TOOLS
        .into_iter()
        .map(Path::new)
        .find(|path| path.is_file());
    if let Some(tool) = dbus {
        // With a registered adapter, keep the previous behaviour of trusting
        // any marker to pick the MTK bus; without one, only a real service
        // got us this far.
        let mtk = mtk_real || mtk_markers.iter().any(|marker| marker.exists());
        return Some(Backend::Dbus {
            tool: tool.to_path_buf(),
            bus: if mtk { MTK_BUS } else { BLUEZ_BUS },
            mtk,
        });
    }
    if !adapter {
        // The MTK service is only reachable over D-Bus; bluetoothctl needs a
        // registered controller.
        return None;
    }
    BLUETOOTHCTL_TOOLS
        .into_iter()
        .map(Path::new)
        .find(|path| path.is_file())
        .map(|tool| Backend::Bluetoothctl(tool.to_path_buf()))
}

/// What has to be on the reader before the `MediaTek` service may be spoken
/// to at all.
///
/// Nickel loads the radio's kernel modules on the first use of either radio
/// after boot and never unloads them, and the Bluetooth device node appears
/// with them. A reader whose owner has used neither radio since switching it
/// on has no driver loaded, and the vendor service does nothing about that:
/// it starts on any D-Bus call, loads nothing itself, and powering the chip
/// through it then panics the kernel, as has been measured on a Clara BW.
/// The state directory is written by the stack's first start under Nickel;
/// without it the service's own initialisation fails and retries in a way
/// reported to corrupt the filesystem. Neither is something this runtime
/// can put right, so both are required before any request reaches the
/// service, and a reader missing one is told the radio is unreachable,
/// which it is.
#[derive(Clone, Debug)]
struct MtkPrerequisites {
    radio_node: PathBuf,
    state_dir: PathBuf,
    /// Where the running processes are listed, `/proc` on a reader.
    processes: PathBuf,
    settle: Duration,
}

impl MtkPrerequisites {
    fn firmware() -> Self {
        Self {
            radio_node: PathBuf::from(MTK_RADIO_NODE),
            state_dir: PathBuf::from(MTK_STATE_DIR),
            processes: PathBuf::from("/proc"),
            settle: MTK_POWER_SETTLE,
        }
    }

    fn met(&self) -> bool {
        self.radio_node.exists() && self.state_dir.is_dir()
    }
}

#[derive(Clone, Debug)]
pub struct Bluetooth {
    backend: Backend,
    scan_until: Arc<Mutex<Option<Instant>>>,
    mtk: MtkPrerequisites,
}

impl Bluetooth {
    /// Opens a firmware Bluetooth control surface when one can be proven.
    ///
    /// Every backend requires either [`adapter_present`] or, for the MTK
    /// backend only, [`mtk_service_installed`]. The marker
    /// files and tool binaries alone are not proof: a Libra H2O (which has no
    /// Bluetooth radio at all) was found carrying two of the four MTK marker
    /// paths as zero-byte stub files with epoch timestamps -- almost
    /// certainly generic firmware-image scaffolding rather than a real
    /// service -- which made this open the MTK D-Bus backend and then fail
    /// every request against a destination nothing was ever listening on.
    /// Those stubs are zero bytes, so a non-empty service file or daemon is
    /// accepted as proof for the MTK backend; for every other backend,
    /// `/sys/class/bluetooth/hci0` remains the kernel's own record that a
    /// controller attached.
    #[must_use]
    pub fn open() -> Option<Self> {
        let markers = MTK_MARKERS.map(Path::new);
        select_backend(Path::new("/sys/class/bluetooth"), &markers).map(|backend| Self {
            backend,
            scan_until: Arc::new(Mutex::new(None)),
            mtk: MtkPrerequisites::firmware(),
        })
    }

    /// Current controller state and remembered/discovered devices.
    #[must_use]
    pub fn state(&self) -> DeviceResult {
        match &self.backend {
            Backend::Dbus { bus, .. } if !self.bus_running(bus) => {
                bluetooth_result(false, Vec::new())
            }
            Backend::Dbus { mtk, .. } => {
                // If Nickel left the MTK stack running, merely stopping and
                // starting Nickel around this session can ask the vendor
                // driver to initialise twice. Treat observing that live stack
                // as use so hand-back takes the same safe reboot path.
                if *mtk {
                    MTK_USED.store(true, Ordering::SeqCst);
                }
                let enabled = self
                    .dbus_property(ADAPTER, "org.bluez.Adapter1", "Powered")
                    .is_ok_and(|value| value.contains("boolean true"));
                let devices = if enabled {
                    let mut devices = self.managed_devices().unwrap_or_default();
                    for device in &mut devices {
                        if *mtk && device.connected && device.kind == BluetoothDeviceKind::Keyboard
                        {
                            device.connected = crate::keys::bluetooth_keyboard(&device.address);
                        }
                    }
                    devices
                } else {
                    Vec::new()
                };
                self.stop_scan();
                bluetooth_result(enabled, devices)
            }
            Backend::Bluetoothctl(_) => {
                let show = match self.ctl(&["show"]) {
                    Ok(output) => output,
                    Err(error) => return DeviceResult::Failed(error),
                };
                let enabled = property(&show, "Powered").is_some_and(|value| value == "yes");
                let devices = self.ctl_devices();
                self.stop_scan();
                bluetooth_result(enabled, devices)
            }
        }
    }

    #[must_use]
    pub fn set_enabled(&self, enabled: bool) -> DeviceResult {
        match &self.backend {
            Backend::Dbus { mtk: true, .. } => {
                if !self.mtk.met() {
                    // Nothing may be asked of the service yet, and a radio
                    // that was never started needs no asking to be off.
                    return if enabled {
                        DeviceResult::Failed(DeviceError::Unreachable)
                    } else {
                        bluetooth_result(false, Vec::new())
                    };
                }
                MTK_USED.store(true, Ordering::SeqCst);
                let result = if enabled {
                    self.mtk_power_on()
                } else {
                    self.set_dbus_power(false).and_then(|_| {
                        self.dbus_call(MANAGER, &["com.kobo.bluetooth.BluedroidManager1.Off"])
                    })
                };
                result.map_or_else(DeviceResult::Failed, |_| self.state())
            }
            Backend::Dbus { .. } => self
                .set_dbus_power(enabled)
                .map_or_else(DeviceResult::Failed, |_| self.state()),
            Backend::Bluetoothctl(_) => self
                .ctl(&["power", if enabled { "on" } else { "off" }])
                .map_or_else(DeviceResult::Failed, |_| self.state()),
        }
    }

    /// Asks the `MediaTek` service for the radio, and starts the service
    /// afresh once if the radio does not come on.
    ///
    /// A service that died while the radio was on leaves its helper running,
    /// and from then on both requests answer success while the radio stays
    /// off, however often they are repeated. Stopping the service and the
    /// helper and asking again clears it: the request starts the service by
    /// D-Bus activation and the radio is on about four seconds later. This
    /// was measured on a Clara BW, where the state had been put down to the
    /// radio starting only once per boot. A radio that is still off after
    /// that is reported as off by the state read that follows.
    fn mtk_power_on(&self) -> Result<String, DeviceError> {
        let ask = || {
            self.dbus_call(MANAGER, &["com.kobo.bluetooth.BluedroidManager1.On"])
                .and_then(|_| self.set_dbus_power(true))
        };
        let answer = ask()?;
        if self.powered_within(self.mtk.settle) {
            return Ok(answer);
        }
        stop_processes(&self.mtk.processes, &MTK_PROCESSES);
        let answer = ask()?;
        let _ = self.powered_within(self.mtk.settle);
        Ok(answer)
    }

    fn powered_within(&self, limit: Duration) -> bool {
        let started = Instant::now();
        loop {
            if self
                .dbus_property(ADAPTER, "org.bluez.Adapter1", "Powered")
                .is_ok_and(|value| value.contains("boolean true"))
            {
                return true;
            }
            if started.elapsed() >= limit {
                return false;
            }
            thread::sleep(Duration::from_millis(250));
        }
    }

    /// Starts discovery and returns immediately. The next state read collects
    /// the discovered objects and stops the scan, so the panel loop never
    /// sleeps inside a device request.
    #[must_use]
    pub fn scan(&self) -> DeviceResult {
        let started = match &self.backend {
            Backend::Dbus { mtk, .. } => {
                if *mtk {
                    if !self.mtk.met() {
                        return DeviceResult::Failed(DeviceError::Unreachable);
                    }
                    MTK_USED.store(true, Ordering::SeqCst);
                }
                self.dbus_call(ADAPTER, &["org.bluez.Adapter1.StartDiscovery"])
            }
            Backend::Bluetoothctl(_) => self.ctl(&["scan", "on"]),
        };
        if let Err(error) = started {
            return DeviceResult::Failed(error);
        }
        // Allow one vendor discovery cycle if the app leaves without
        // collecting results. A new scan renews the deadline.
        *self.deadline() = Some(Instant::now() + Duration::from_secs(10));
        bluetooth_result(true, Vec::new())
    }

    fn deadline(&self) -> std::sync::MutexGuard<'_, Option<Instant>> {
        self.scan_until
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    /// True when the app never collected the results of its last scan.
    #[must_use]
    pub fn scan_expired(&self, now: Instant) -> bool {
        self.deadline().is_some_and(|until| now >= until)
    }

    /// Stop only discovery started by this session.
    pub fn stop_scan(&self) {
        if self.deadline().take().is_some() {
            match &self.backend {
                Backend::Dbus { bus, .. } => {
                    // The service may have exited since the request.
                    if self.bus_running(bus) {
                        let _ = self.dbus_call(ADAPTER, &["org.bluez.Adapter1.StopDiscovery"]);
                    }
                }
                Backend::Bluetoothctl(_) => {
                    let _ = self.ctl(&["scan", "off"]);
                }
            }
        }
    }

    /// Clear discovery left running by the `MediaTek` service across
    /// sessions, without starting the service or powering up the radio.
    pub fn settle_inherited_scan(&self) {
        if matches!(self.backend, Backend::Dbus { mtk: true, .. }) && self.mtk.met() {
            self.stop_live_discovery(false);
        }
    }

    /// Ends discovery before a stream starts.
    ///
    /// A scan is normally ended by the state read that follows it a few
    /// seconds later. An application that scanned and then played, or left
    /// the screen, can leave discovery running, and discovery running under
    /// an A2DP stream has been seen to starve it on the `MediaTek` stack,
    /// whose daemon scans in a loop of ten seconds on and four off until it
    /// is told to stop. A scan this backend did not start, left by whatever
    /// owned the daemon before this session, starves the stream just the
    /// same, so a running daemon is asked whether it is discovering. One
    /// that is not running is not asked, because asking would start it.
    pub fn settle_scan(&self) {
        if self.deadline().is_some() {
            self.stop_scan();
        } else {
            self.stop_live_discovery(true);
        }
    }

    fn stop_live_discovery(&self, before_stream: bool) {
        let Backend::Dbus { bus, mtk, .. } = &self.backend else {
            return;
        };
        if !self.bus_running(bus) {
            return;
        }
        let discovering = self
            .dbus_property(ADAPTER, "org.bluez.Adapter1", "Discovering")
            .is_ok_and(|value| value.contains("boolean true"));
        // Keep the existing safe hand-back for audio, but an idle service
        // observed at startup alone should not force a reboot.
        if *mtk && (before_stream || discovering) {
            MTK_USED.store(true, Ordering::SeqCst);
        }
        if discovering {
            let _ = self.dbus_call(ADAPTER, &["org.bluez.Adapter1.StopDiscovery"]);
        }
    }

    /// Pair on behalf of the foreground application. Returning false from
    /// the prompt declines the request and releases the pairing agent.
    pub fn pair(
        &self,
        address: &str,
        mut ask: impl FnMut(&str, Pairing<'_>) -> bool,
    ) -> DeviceResult {
        if !valid_address(address) {
            return DeviceResult::Failed(DeviceError::InvalidInput);
        }
        if matches!(self.backend, Backend::Dbus { mtk: true, .. }) && !self.mtk.met() {
            return DeviceResult::Failed(DeviceError::Unreachable);
        }
        self.settle_scan();
        match &self.backend {
            Backend::Dbus { mtk, .. } => {
                if *mtk {
                    MTK_USED.store(true, Ordering::SeqCst);
                }
                let path = device_path(address);
                let flag = |name| {
                    self.dbus_property(&path, "org.bluez.Device1", name)
                        .map(|s| s.contains("boolean true"))
                };
                let result = (|| {
                    if flag("Paired")? && (!mtk || flag("ServicesResolved")?) {
                        return self.set_trusted(&path, true).map(|_| ());
                    }
                    // MediaTek requires trust before pairing. Restore its
                    // previous value when pairing is declined or times out.
                    let temporary = *mtk && !flag("Trusted")?;
                    if temporary {
                        self.set_trusted(&path, true)?;
                    }
                    #[cfg(unix)]
                    let result = {
                        let name = self
                            .dbus_property(&path, "org.bluez.Device1", "Name")
                            .ok()
                            .and_then(|s| {
                                s.lines()
                                    .find_map(|line| dbus_string(line.trim()).map(str::to_owned))
                            })
                            .unwrap_or_default();
                        let name = name.split_whitespace().collect::<Vec<_>>().join(" ");
                        let label = if name.is_empty() {
                            address.to_owned()
                        } else {
                            clip(&name, 48)
                        };
                        agent::pair(*mtk, &path, |prompt| ask(&label, prompt))
                    };
                    #[cfg(not(unix))]
                    let result = Err(DeviceError::Backend);
                    if result.is_err() && temporary {
                        let _ = self.set_trusted(&path, false);
                    }
                    result?;
                    if !mtk {
                        self.set_trusted(&path, true)?;
                    }
                    Ok(())
                })();
                result.map_or_else(DeviceResult::Failed, |()| self.state())
            }
            Backend::Bluetoothctl(_) => {
                #[cfg(unix)]
                let result =
                    agent::pair(false, &device_path(address), |prompt| ask(address, prompt));
                #[cfg(not(unix))]
                let result: Result<(), DeviceError> = Err(DeviceError::Backend);
                result
                    .and_then(|()| self.ctl(&["trust", address]))
                    .map_or_else(DeviceResult::Failed, |_| self.state())
            }
        }
    }

    #[must_use]
    pub fn connect(&self, address: &str) -> DeviceResult {
        if valid_address(address) {
            // For the reason [`Bluetooth::pair`] gives.
            self.settle_scan();
        }
        self.device_action(address, "org.bluez.Device1.Connect", "connect")
    }

    #[must_use]
    pub fn disconnect(&self, address: &str) -> DeviceResult {
        self.device_action(address, "org.bluez.Device1.Disconnect", "disconnect")
    }

    #[must_use]
    pub fn forget(&self, address: &str) -> DeviceResult {
        if !valid_address(address) {
            return DeviceResult::Failed(DeviceError::InvalidInput);
        }
        match &self.backend {
            Backend::Dbus { mtk, .. } => {
                if *mtk {
                    MTK_USED.store(true, Ordering::SeqCst);
                }
                let path = device_path(address);
                let argument = format!("objpath:{path}");
                let _ = self.dbus_call(&path, &["org.bluez.Device1.Disconnect"]);
                self.dbus_call(
                    ADAPTER,
                    &["org.bluez.Adapter1.RemoveDevice", argument.as_str()],
                )
                .map_or_else(DeviceResult::Failed, |_| self.state())
            }
            Backend::Bluetoothctl(_) => self
                .ctl(&["remove", address])
                .map_or_else(DeviceResult::Failed, |_| self.state()),
        }
    }

    fn device_action(&self, address: &str, dbus_method: &str, ctl_method: &str) -> DeviceResult {
        if !valid_address(address) {
            return DeviceResult::Failed(DeviceError::InvalidInput);
        }
        match &self.backend {
            Backend::Dbus { mtk, .. } => {
                if *mtk {
                    MTK_USED.store(true, Ordering::SeqCst);
                }
                let path = device_path(address);
                let wanted_connected = ctl_method == "connect";
                let connected = || {
                    self.dbus_property(&path, "org.bluez.Device1", "Connected")
                        .is_ok_and(|value| value.contains("boolean true"))
                };
                let keyboard = *mtk
                    && wanted_connected
                    && self.managed_devices().is_ok_and(|devices| {
                        devices.iter().any(|d| {
                            d.address.eq_ignore_ascii_case(address)
                                && d.kind == BluetoothDeviceKind::Keyboard
                        })
                    });
                if connected() == wanted_connected {
                    if !keyboard || crate::keys::bluetooth_keyboard(address) {
                        return self.state();
                    }
                    // Pair leaves a temporary link for about four seconds.
                    // Connect during that window returns AlreadyConnected
                    // without ever opening the keyboard profile.
                    let until = Instant::now() + Duration::from_secs(7);
                    while Instant::now() < until && connected() {
                        if crate::keys::bluetooth_keyboard(address) {
                            return self.state();
                        }
                        thread::sleep(Duration::from_millis(250));
                    }
                }
                if let Err(error) = self.dbus_call(&path, &[dbus_method]) {
                    if !keyboard || !crate::keys::bluetooth_keyboard(address) {
                        return DeviceResult::Failed(error);
                    }
                }
                if keyboard {
                    let until = Instant::now() + Duration::from_secs(6);
                    while !crate::keys::bluetooth_keyboard(address) {
                        if Instant::now() >= until {
                            return DeviceResult::Failed(DeviceError::TimedOut);
                        }
                        thread::sleep(Duration::from_millis(100));
                    }
                }
                self.state()
            }
            Backend::Bluetoothctl(_) => self
                .ctl(&[ctl_method, address])
                .map_or_else(DeviceResult::Failed, |_| self.state()),
        }
    }

    fn set_dbus_power(&self, enabled: bool) -> Result<String, DeviceError> {
        self.dbus_call(
            ADAPTER,
            &[
                "org.freedesktop.DBus.Properties.Set",
                "string:org.bluez.Adapter1",
                "string:Powered",
                if enabled {
                    "variant:boolean:true"
                } else {
                    "variant:boolean:false"
                },
            ],
        )
    }

    fn set_trusted(&self, path: &str, trusted: bool) -> Result<String, DeviceError> {
        self.dbus_call(
            path,
            &[
                "org.freedesktop.DBus.Properties.Set",
                "string:org.bluez.Device1",
                "string:Trusted",
                if trusted {
                    "variant:boolean:true"
                } else {
                    "variant:boolean:false"
                },
            ],
        )
    }

    fn dbus_property(
        &self,
        path: &str,
        interface: &str,
        name: &str,
    ) -> Result<String, DeviceError> {
        let interface = format!("string:{interface}");
        let name = format!("string:{name}");
        self.dbus_call(
            path,
            &[
                "org.freedesktop.DBus.Properties.Get",
                interface.as_str(),
                name.as_str(),
            ],
        )
    }

    fn bus_running(&self, wanted: &str) -> bool {
        let Backend::Dbus { tool, .. } = &self.backend else {
            return false;
        };
        let name = format!("string:{wanted}");
        let mut command = Command::new(tool);
        command.args([
            "--system",
            "--print-reply",
            "--type=method_call",
            "--dest=org.freedesktop.DBus",
            "/org/freedesktop/DBus",
            "org.freedesktop.DBus.NameHasOwner",
            name.as_str(),
        ]);
        run_output(command, Duration::from_secs(3))
            .and_then(output_text)
            .is_ok_and(|output| output.contains("boolean true"))
    }

    fn dbus_call(&self, path: &str, arguments: &[&str]) -> Result<String, DeviceError> {
        let Backend::Dbus { tool, bus, .. } = &self.backend else {
            return Err(DeviceError::Backend);
        };
        let destination = format!("--dest={bus}");
        let mut command = Command::new(tool);
        command
            .args(["--system", "--print-reply", "--type=method_call"])
            .arg(destination)
            .arg(path)
            .args(arguments);
        run_output(command, COMMAND_TIMEOUT).and_then(output_text)
    }

    fn managed_devices(&self) -> Result<Vec<BluetoothDevice>, DeviceError> {
        let Backend::Dbus { tool, bus, .. } = &self.backend else {
            return Err(DeviceError::Backend);
        };
        let mut command = Command::new(tool);
        command
            .args(["--system", "--print-reply", "--type=method_call"])
            .arg(format!("--dest={bus}"))
            .arg(MANAGER)
            .arg("org.freedesktop.DBus.ObjectManager.GetManagedObjects");
        run_output(command, COMMAND_TIMEOUT)
            .and_then(|output| listing_text(&output))
            .map(|output| parse_listing(&output, *bus == MTK_BUS))
    }

    fn ctl(&self, arguments: &[&str]) -> Result<String, DeviceError> {
        let Backend::Bluetoothctl(tool) = &self.backend else {
            return Err(DeviceError::Backend);
        };
        let mut command = Command::new(tool);
        command.args(arguments);
        run_output(command, COMMAND_TIMEOUT).and_then(output_text)
    }

    /// [`Bluetooth::ctl`] for a reply that carries the names of devices,
    /// judged as [`listing_text`] judges one: by how the call ended and not
    /// by words in a name somebody else chose.
    fn ctl_listing(&self, arguments: &[&str]) -> Result<String, DeviceError> {
        let Backend::Bluetoothctl(tool) = &self.backend else {
            return Err(DeviceError::Backend);
        };
        let mut command = Command::new(tool);
        command.args(arguments);
        run_output(command, COMMAND_TIMEOUT).and_then(|output| listing_text(&output))
    }

    fn ctl_devices(&self) -> Vec<BluetoothDevice> {
        let Ok(list) = self.ctl_listing(&["devices"]) else {
            return Vec::new();
        };
        parse_ctl_devices(&list)
            .into_iter()
            .take(MAX_RADIO_DEVICES)
            .map(|(address, listed_name)| {
                let info = self.ctl_listing(&["info", &address]).unwrap_or_default();
                let name = property(&info, "Alias")
                    .or_else(|| property(&info, "Name"))
                    .unwrap_or(listed_name.as_str());
                let icon = property(&info, "Icon").unwrap_or_default();
                BluetoothDevice {
                    address,
                    name: clip(name, MAX_RADIO_NAME),
                    kind: classify(icon, name, None),
                    paired: property(&info, "Paired").is_some_and(|value| value == "yes"),
                    connected: property(&info, "Connected").is_some_and(|value| value == "yes"),
                }
            })
            .collect()
    }
}

/// The processes listed under `processes` whose kernel name is one of
/// `names`.
fn processes_named(processes: &Path, names: &[&str]) -> Vec<u32> {
    let Ok(entries) = std::fs::read_dir(processes) else {
        return Vec::new();
    };
    let mut found: Vec<u32> = entries
        .filter_map(Result::ok)
        .filter_map(|entry| entry.file_name().to_str()?.parse::<u32>().ok())
        .filter(|pid| {
            std::fs::read_to_string(processes.join(pid.to_string()).join("comm"))
                .is_ok_and(|comm| names.contains(&comm.trim_end()))
        })
        .collect();
    found.sort_unstable();
    found
}

/// Asks each process named to stop, and makes any still running after two
/// seconds stop.
fn stop_processes(processes: &Path, names: &[&str]) {
    let send = |signal: &str, pids: &[u32]| {
        if pids.is_empty() {
            return;
        }
        let mut command = Command::new("kill");
        command
            .arg(signal)
            .args(pids.iter().map(u32::to_string))
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        let _ = command.status();
    };
    send("-TERM", &processes_named(processes, names));
    let started = Instant::now();
    while started.elapsed() < Duration::from_secs(2) {
        if processes_named(processes, names).is_empty() {
            return;
        }
        thread::sleep(Duration::from_millis(100));
    }
    send("-KILL", &processes_named(processes, names));
    thread::sleep(Duration::from_millis(200));
}

/// True when safe hand-back to Nickel requires a clean reboot.
#[must_use]
pub fn requires_reboot_after_use() -> bool {
    MTK_USED.load(Ordering::SeqCst)
}

fn bluetooth_result(enabled: bool, devices: Vec<BluetoothDevice>) -> DeviceResult {
    DeviceResult::Bluetooth {
        available: true,
        enabled,
        devices,
        // Read here rather than remembered by the caller, because every path
        // that reaches this funnel has already had its chance to set the flag.
        restart_on_exit: requires_reboot_after_use(),
    }
}

fn run_output(mut command: Command, timeout: Duration) -> Result<Output, DeviceError> {
    command.stdout(Stdio::piped()).stderr(Stdio::piped());
    let mut child = command.spawn().map_err(|_| DeviceError::Backend)?;
    let mut stdout = child.stdout.take().ok_or(DeviceError::Backend)?;
    let mut stderr = child.stderr.take().ok_or(DeviceError::Backend)?;
    let stdout_reader = thread::spawn(move || {
        let mut bytes = Vec::new();
        stdout.read_to_end(&mut bytes).map(|_| bytes)
    });
    let stderr_reader = thread::spawn(move || {
        let mut bytes = Vec::new();
        stderr.read_to_end(&mut bytes).map(|_| bytes)
    });
    let started = Instant::now();
    let deadline = started + timeout;
    loop {
        match child.try_wait() {
            Ok(Some(status)) => {
                let stdout = stdout_reader
                    .join()
                    .map_err(|_| DeviceError::Backend)?
                    .map_err(|_| DeviceError::Backend)?;
                let stderr = stderr_reader
                    .join()
                    .map_err(|_| DeviceError::Backend)?
                    .map_err(|_| DeviceError::Backend)?;
                return Ok(Output {
                    status,
                    stdout,
                    stderr,
                });
            }
            // Most of these answer in a few milliseconds, and one screen asks
            // several in a row. Looked at in proportion to how long the
            // command has been going, none is waited on for much longer than
            // it takes, and a slow one is not looked at hundreds of times.
            Ok(None) if Instant::now() < deadline => thread::sleep(
                (started.elapsed() / 8).clamp(Duration::from_millis(2), Duration::from_millis(50)),
            ),
            Ok(None) => {
                let _ = child.kill();
                let _ = child.wait();
                let _ = stdout_reader.join();
                let _ = stderr_reader.join();
                return Err(DeviceError::TimedOut);
            }
            Err(_) => {
                let _ = child.kill();
                let _ = child.wait();
                let _ = stdout_reader.join();
                let _ = stderr_reader.join();
                return Err(DeviceError::Backend);
            }
        }
    }
}

fn output_text(output: Output) -> Result<String, DeviceError> {
    let Output {
        status,
        stdout,
        stderr,
    } = output;
    let stdout = String::from_utf8_lossy(&stdout).into_owned();
    let stderr = String::from_utf8_lossy(&stderr);
    let combined = format!("{stdout}\n{stderr}");
    if status.success() && !failure_text(&combined) {
        Ok(stdout)
    } else {
        Err(classify_error(&combined))
    }
}

/// The reply to a call that lists devices, which is full of names chosen by
/// whoever owns each device in range.
///
/// Judged by how the call ended and by what it said on standard error, and
/// not by its reply. [`output_text`] looks for the words of a failure in the
/// reply as well, which is right for a call that answers with a word or two
/// of its own. Here it meant a neighbour's speaker with "failed" or "not
/// available" in its name turned the whole list into an error, and the
/// reader showed no devices at all for as long as that speaker was in range.
fn listing_text(output: &Output) -> Result<String, DeviceError> {
    let stderr = String::from_utf8_lossy(&output.stderr).into_owned();
    if output.status.success() && !failure_text(&stderr) {
        Ok(String::from_utf8_lossy(&output.stdout).into_owned())
    } else {
        Err(classify_error(&stderr))
    }
}

fn failure_text(text: &str) -> bool {
    let text = text.to_ascii_lowercase();
    text.contains("error org.")
        || text.contains("failed")
        || text.contains("not available")
        || text.contains("no default controller")
}

fn classify_error(text: &str) -> DeviceError {
    let text = text.to_ascii_lowercase();
    if text.contains("authentication") || text.contains("rejected") {
        DeviceError::Authentication
    } else if text.contains("not available")
        || text.contains("not found")
        || text.contains("unknown object")
    {
        DeviceError::NotFound
    } else if text.contains("timeout") {
        DeviceError::TimedOut
    } else if text.contains("not ready") || text.contains("unreachable") {
        DeviceError::Unreachable
    } else {
        DeviceError::Backend
    }
}

#[derive(Default)]
struct ManagedDevice {
    path: String,
    address: String,
    name: String,
    alias: String,
    icon: String,
    class: Option<u32>,
    paired: bool,
    resolved: Option<bool>,
    connected: bool,
    rssi: i16,
}

#[cfg(test)]
fn parse_managed_devices(output: &str) -> Vec<BluetoothDevice> {
    parse_listing(output, false)
}

fn parse_listing(output: &str, mtk: bool) -> Vec<BluetoothDevice> {
    let mut parsed = Vec::new();
    let mut current: Option<ManagedDevice> = None;
    let mut wanted = "";
    for line in output.lines() {
        let line = line.trim();
        if let Some(path) = line
            .strip_prefix("object path \"")
            .and_then(|value| value.strip_suffix('"'))
        {
            if let Some(device) = current.take() {
                push_managed(&mut parsed, device, mtk);
            }
            current = path.contains("/dev_").then(|| ManagedDevice {
                path: path.to_owned(),
                rssi: i16::MIN,
                ..ManagedDevice::default()
            });
            wanted = "";
            continue;
        }
        let Some(device) = current.as_mut() else {
            continue;
        };
        for property_name in [
            "Address",
            "Name",
            "Alias",
            "Icon",
            "Class",
            "Paired",
            "ServicesResolved",
            "Connected",
            "RSSI",
        ] {
            if line == format!("string \"{property_name}\"") {
                wanted = property_name;
                break;
            }
        }
        if let Some(value) = dbus_string(line) {
            match wanted {
                "Address" => value.clone_into(&mut device.address),
                "Name" => value.clone_into(&mut device.name),
                "Alias" => value.clone_into(&mut device.alias),
                "Icon" => value.clone_into(&mut device.icon),
                _ => {}
            }
            wanted = "";
        } else if let Some(value) = boolean_variant(line) {
            match wanted {
                "Paired" => device.paired = value,
                "ServicesResolved" => device.resolved = Some(value),
                "Connected" => device.connected = value,
                _ => {}
            }
            wanted = "";
        } else if wanted == "Class" {
            if let Some(value) = numeric_variant(line) {
                device.class = u32::try_from(value).ok();
                wanted = "";
            }
        } else if wanted == "RSSI" {
            if let Some(value) = numeric_variant(line) {
                device.rssi = i16::try_from(value).unwrap_or(i16::MIN);
                wanted = "";
            }
        }
    }
    if let Some(device) = current {
        push_managed(&mut parsed, device, mtk);
    }
    // Connected first, then paired, then by signal: the devices the reader
    // already uses must survive the cap however crowded the room is.
    parsed.sort_by(|left, right| {
        right
            .0
            .connected
            .cmp(&left.0.connected)
            .then_with(|| right.0.paired.cmp(&left.0.paired))
            .then_with(|| right.1.cmp(&left.1))
            .then_with(|| left.0.name.cmp(&right.0.name))
    });
    parsed.truncate(MAX_RADIO_DEVICES);
    parsed.into_iter().map(|(device, _)| device).collect()
}

fn push_managed(parsed: &mut Vec<(BluetoothDevice, i16)>, mut device: ManagedDevice, mtk: bool) {
    // MediaTek announces both flags before the code is even shown.
    // Stock BlueZ also clears ServicesResolved on a disconnected bond.
    if mtk && device.connected && device.resolved == Some(false) {
        device.paired = false;
        device.connected = false;
    }
    if device.address.is_empty() {
        device.address = address_from_path(&device.path).unwrap_or_default();
    }
    if !valid_address(&device.address) {
        return;
    }
    let named = if device.alias.is_empty() || is_address_alias(&device.alias, &device.address) {
        device.name
    } else {
        device.alias
    };
    // A device that is neither paired nor connected and broadcasts no name
    // is somebody's phone, watch or tracker advertising under a rotating
    // private address. There is nothing to recognise it by and nothing the
    // reader would pair with, and a busy room holds dozens: on the Clara
    // Colour a single scan found 44 devices, four of them named, and the
    // anonymous ones pushed every named device past the list cap.
    if named.is_empty() && !device.paired && !device.connected {
        return;
    }
    let name = if named.is_empty() {
        device.address.clone()
    } else {
        named
    };
    parsed.push((
        BluetoothDevice {
            address: device.address,
            name: clip(&name, MAX_RADIO_NAME),
            kind: classify(&device.icon, &name, device.class),
            paired: device.paired,
            connected: device.connected,
        },
        plausible_rssi(device.rssi),
    ));
}

/// Signal strength in dBm is never positive. The `MediaTek` stack reports
/// values such as 81 or 119 for some devices, which sorted as the strongest
/// signals in the room; anything above zero is treated as unknown.
fn plausible_rssi(rssi: i16) -> i16 {
    if rssi > 0 {
        i16::MIN
    } else {
        rssi
    }
}

/// `BlueZ` reports the address itself, with dashes, as the alias of a device
/// whose name it has not learned. That is not a name.
fn is_address_alias(alias: &str, address: &str) -> bool {
    alias.replace('-', ":").eq_ignore_ascii_case(address)
}

/// The string inside a `variant`, however deeply `dbus-send` indented it.
///
/// The gap between `variant` and the value it contains is not fixed.
/// `dbus-send` prints a variant by printing the word and then recursing one
/// indent level deeper, so the spacing grows with nesting. This matched a
/// literal ten spaces, which is the depth a device property sits at in a
/// single-property reply and *not* the depth it sits at inside
/// `GetManagedObjects`.
///
/// The symptom on hardware was that every string property silently failed to
/// parse. `Address` fell back to the one recoverable from the object path, so
/// the list still had the right devices, and `Name` and `Alias` had no
/// fallback at all, so every pair of headphones was listed by its MAC address.
/// It looked like the reader could not resolve names. It had never read them.
///
/// `boolean_variant` splits on whitespace and was never affected, which is why
/// paired and connected were right while the names beside them were not.
fn dbus_string(line: &str) -> Option<&str> {
    let value = line
        .strip_prefix("variant")?
        .trim_start()
        .strip_prefix("string \"")?;
    value.strip_suffix('"')
}

fn numeric_variant(line: &str) -> Option<i64> {
    line.split_ascii_whitespace().last()?.parse().ok()
}

fn boolean_variant(line: &str) -> Option<bool> {
    let mut words = line.split_ascii_whitespace();
    (words.next()? == "variant" && words.next()? == "boolean")
        .then(|| words.next()?.parse().ok())
        .flatten()
}

fn parse_ctl_devices(output: &str) -> Vec<(String, String)> {
    let mut devices = Vec::new();
    for line in output.lines() {
        let line = line.trim_start_matches(|character: char| character != 'D');
        let Some(rest) = line.strip_prefix("Device ") else {
            continue;
        };
        let mut fields = rest.splitn(2, ' ');
        let Some(address) = fields.next().filter(|address| valid_address(address)) else {
            continue;
        };
        let name = fields.next().unwrap_or(address).trim();
        if !devices.iter().any(|(known, _)| known == address) {
            devices.push((address.to_owned(), clip(name, MAX_RADIO_NAME)));
        }
    }
    devices
}

fn property<'a>(output: &'a str, wanted: &str) -> Option<&'a str> {
    output.lines().find_map(|line| {
        let line = line.trim();
        let (name, value) = line.split_once(':')?;
        (name == wanted).then_some(value.trim())
    })
}

fn classify(icon: &str, name: &str, class: Option<u32>) -> BluetoothDeviceKind {
    let words = format!("{icon} {name}").to_ascii_lowercase();
    if words.contains("audio")
        || words.contains("headset")
        || words.contains("headphone")
        || words.contains("speaker")
        || class.is_some_and(|value| (value >> 8) & 0x1f == 4)
    {
        BluetoothDeviceKind::Audio
    } else if words.contains("keyboard")
        || class.is_some_and(|value| (value >> 8) & 0x1f == 5 && value & 0x40 != 0)
    {
        BluetoothDeviceKind::Keyboard
    } else if words.contains("input")
        || words.contains("mouse")
        || words.contains("remote")
        || words.contains("game")
        || class.is_some_and(|value| (value >> 8) & 0x1f == 5)
    {
        BluetoothDeviceKind::Input
    } else {
        BluetoothDeviceKind::Other
    }
}

fn device_path(address: &str) -> String {
    format!("{ADAPTER}/dev_{}", address.replace(':', "_"))
}

fn address_from_path(path: &str) -> Option<String> {
    let address = path.rsplit("/dev_").next()?.replace('_', ":");
    valid_address(&address).then_some(address)
}

fn valid_address(address: &str) -> bool {
    let fields = address.split(':').collect::<Vec<_>>();
    fields.len() == 6
        && fields
            .iter()
            .all(|field| field.len() == 2 && field.bytes().all(|byte| byte.is_ascii_hexdigit()))
}

fn clip(value: &str, bytes: usize) -> String {
    if value.len() <= bytes {
        return value.to_owned();
    }
    let mut end = bytes;
    while !value.is_char_boundary(end) {
        end -= 1;
    }
    value[..end].to_owned()
}

#[cfg(test)]
mod tests {
    use super::{
        adapter_present, classify, device_path, mtk_service_installed, parse_ctl_devices,
        parse_listing, parse_managed_devices, property, select_backend, Backend, Bluetooth,
        MtkPrerequisites, MTK_BUS,
    };
    use kobo_protocol::{BluetoothDeviceKind, DeviceError, DeviceResult};
    use std::fs;
    use std::path::{Path, PathBuf};
    use std::sync::{Arc, Mutex};
    use std::time::{Duration, Instant};

    fn root(name: &str) -> PathBuf {
        let path = std::env::temp_dir().join(format!(
            "kobo-bluetooth-adapter-{name}-{}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&path);
        fs::create_dir_all(&path).expect("a test directory");
        path
    }

    /// The `MediaTek` backend as it stands on a reader whose Nickel has not
    /// brought the radio up, with a D-Bus tool that does not exist, so that
    /// a request which does get through fails in a way a test can tell
    /// apart from a refusal.
    fn mtk_backend(root: &Path) -> Bluetooth {
        Bluetooth {
            backend: Backend::Dbus {
                tool: root.join("no-such-dbus-send"),
                bus: MTK_BUS,
                mtk: true,
            },
            scan_until: Arc::new(Mutex::new(None)),
            mtk: MtkPrerequisites {
                radio_node: root.join("stpbt"),
                state_dir: root.join("bluedroid"),
                processes: root.join("proc"),
                settle: std::time::Duration::from_millis(300),
            },
        }
    }

    /// A stand-in for the D-Bus tool, speaking for a `MediaTek` service whose
    /// radio comes on only from the second time it is asked: the service
    /// that died with its helper still running. Every request is logged.
    #[cfg(unix)]
    fn stale_service(root: &Path) -> PathBuf {
        use std::os::unix::fs::PermissionsExt;
        let tool = root.join("dbus-send");
        let script = format!(
            "#!/bin/sh\nr='{}'\necho \"$*\" >> \"$r/calls\"\ncase \"$*\" in\n*BluedroidManager1.On*) echo x >> \"$r/asked\"; [ $(wc -l < \"$r/asked\") -ge 2 ] && : > \"$r/powered\" ;;\n*Properties.Get*Powered*) if [ -e \"$r/powered\" ]; then echo 'variant boolean true'; else echo 'variant boolean false'; fi ;;\n*NameHasOwner*) echo 'boolean true' ;;\n*GetManagedObjects*) echo 'array [ ]' ;;\nesac\nexit 0\n",
            root.display()
        );
        fs::write(&tool, script).expect("the stand-in tool");
        fs::set_permissions(&tool, fs::Permissions::from_mode(0o755)).expect("executable");
        tool
    }

    #[cfg(unix)]
    #[test]
    fn discovery_stops_only_for_a_live_scan_or_one_we_started() {
        use std::os::unix::fs::PermissionsExt;
        let root = root("discovery");
        let mut bluetooth = mtk_backend(&root);
        let tool = root.join("dbus-send");
        fs::write(&tool, r#"#!/bin/sh
cd "$(dirname "$0")" || exit 1
echo "$*" >> calls
case "$*" in
  *NameHasOwner*) test -f running && echo 'boolean true' || echo 'boolean false' ;;
  *Properties.Get*Discovering*) test -f active && echo 'variant boolean true' || echo 'variant boolean false' ;;
esac
exit 0
"#).unwrap();
        fs::set_permissions(&tool, fs::Permissions::from_mode(0o755)).unwrap();
        bluetooth.backend = Backend::Dbus {
            tool,
            bus: MTK_BUS,
            mtk: true,
        };
        let calls = || fs::read_to_string(root.join("calls")).unwrap();
        bluetooth.settle_inherited_scan();
        assert!(!root.join("calls").exists());
        fs::write(root.join("stpbt"), b"").unwrap();
        fs::create_dir(root.join("bluedroid")).unwrap();
        bluetooth.settle_inherited_scan();
        assert!(calls().contains("NameHasOwner"));
        assert!(!calls().contains("Properties.Get"));
        fs::write(root.join("running"), b"").unwrap();
        bluetooth.settle_inherited_scan();
        assert!(!calls().contains("StopDiscovery"));
        fs::write(root.join("active"), b"").unwrap();
        bluetooth.settle_inherited_scan();
        assert_eq!(calls().matches("StopDiscovery").count(), 1);
        assert!(matches!(bluetooth.scan(), DeviceResult::Bluetooth { .. }));
        let now = Instant::now();
        assert!(!bluetooth.scan_expired(now));
        assert!(bluetooth.scan_expired(now + Duration::from_secs(10)));
        bluetooth.clone().stop_scan();
        assert!(!bluetooth.scan_expired(now + Duration::from_secs(11)));
        bluetooth.stop_scan();
        assert_eq!(calls().matches("StopDiscovery").count(), 2);
        let _ = bluetooth.scan();
        let _ = bluetooth.state();
        assert!(!bluetooth.scan_expired(Instant::now() + Duration::from_secs(11)));
        assert_eq!(calls().matches("StopDiscovery").count(), 3);
        let _ = bluetooth.scan();
        fs::remove_file(root.join("running")).unwrap();
        bluetooth.stop_scan();
        assert_eq!(calls().matches("StopDiscovery").count(), 3);
        fs::remove_dir_all(root).unwrap();
    }

    /// The vendor service and its helper are found by the name the kernel
    /// gives them, and nothing else is.
    #[test]
    fn the_vendor_service_and_its_helper_are_found_by_name() {
        let root = root("mtk-processes");
        for (pid, name) in [
            ("2147483001", "mtkbtd\n"),
            ("2147483002", "btservice\n"),
            ("2147483003", "nickel\n"),
            ("self", "mtkbtd\n"),
        ] {
            fs::create_dir_all(root.join(pid)).expect("a process");
            fs::write(root.join(pid).join("comm"), name).expect("its name");
        }
        assert_eq!(
            super::processes_named(&root, &super::MTK_PROCESSES),
            vec![2_147_483_001, 2_147_483_002]
        );
    }

    /// A service that answers success while its radio stays off is started
    /// afresh once, and the radio that then comes on is reported on.
    #[cfg(unix)]
    #[test]
    fn a_radio_that_does_not_come_on_is_asked_again_after_its_service_is_restarted() {
        let root = root("mtk-stale");
        fs::write(root.join("stpbt"), b"").expect("the radio node");
        fs::create_dir_all(root.join("bluedroid")).expect("the state directory");
        let mut bluetooth = mtk_backend(&root);
        bluetooth.backend = Backend::Dbus {
            tool: stale_service(&root),
            bus: MTK_BUS,
            mtk: true,
        };
        assert!(matches!(
            bluetooth.set_enabled(true),
            DeviceResult::Bluetooth { enabled: true, .. }
        ));
        let calls = fs::read_to_string(root.join("calls")).expect("the log");
        assert_eq!(calls.matches("BluedroidManager1.On").count(), 2, "{calls}");
    }

    /// Powering the `MediaTek` chip through its service before Nickel has
    /// loaded the radio driver panics the kernel, and starting the service
    /// without its state directory fails in a way reported to damage the
    /// filesystem. Both are refused before the service is spoken to, and
    /// only then.
    #[test]
    fn the_mtk_service_is_not_spoken_to_before_the_radio_and_its_state_exist() {
        let root = root("mtk-cold");
        let bluetooth = mtk_backend(&root);
        assert_eq!(
            bluetooth.set_enabled(true),
            DeviceResult::Failed(DeviceError::Unreachable)
        );
        assert_eq!(
            bluetooth.scan(),
            DeviceResult::Failed(DeviceError::Unreachable)
        );
        assert!(matches!(
            bluetooth.set_enabled(false),
            DeviceResult::Bluetooth { enabled: false, .. }
        ));

        fs::write(root.join("stpbt"), b"").expect("the radio node");
        assert_eq!(
            bluetooth.set_enabled(true),
            DeviceResult::Failed(DeviceError::Unreachable),
            "the driver alone is not enough"
        );
        fs::create_dir_all(root.join("bluedroid")).expect("the state directory");
        // With both in place the request reaches the tool, which is absent:
        // a different failure, which is the guard having stepped aside.
        assert_eq!(
            bluetooth.set_enabled(true),
            DeviceResult::Failed(DeviceError::Backend)
        );
    }

    #[test]
    fn an_empty_bluetooth_class_directory_is_no_adapter() {
        // The bug this pins: a Libra H2O has /sys/class/bluetooth (the kernel
        // creates it whether or not any controller ever attaches) but no
        // hci0 inside it, and no real Bluetooth radio. Marker files and tool
        // binaries existing elsewhere must not override this.
        let root = root("empty");
        assert!(!adapter_present(&root.join("does-not-exist")));
        assert!(!adapter_present(&root));
    }

    #[test]
    fn an_adapter_entry_is_found() {
        let root = root("with-hci0");
        fs::create_dir_all(root.join("hci0")).expect("an adapter directory");
        assert!(adapter_present(&root));
    }

    #[test]
    fn a_non_hci0_entry_is_not_proof() {
        // Every D-Bus path this module calls is hardcoded to hci0 (`ADAPTER`);
        // a system that only ever registers hci1 must not pass this gate,
        // since every request would then target an object nothing answers.
        let root = root("with-hci1-only");
        fs::create_dir_all(root.join("hci1")).expect("an adapter directory");
        assert!(!adapter_present(&root));
    }

    #[test]
    fn no_adapter_selects_no_backend_even_when_tools_and_markers_exist() {
        // Exercises the actual gate in `select_backend` (what `Bluetooth::open`
        // calls), not just `adapter_present` in isolation: a regression that
        // removed or bypassed the early return would still leave
        // `adapter_present`'s own tests green while restoring the Libra H2O
        // failure this backend selection is meant to prevent.
        let root = root("gate-empty");
        assert!(select_backend(&root, &[]).is_none());
    }

    #[test]
    fn zero_byte_mtk_stubs_are_not_a_service() {
        // Libra H2O: marker paths exist as empty scaffolding files, no radio.
        let root = root("h2o-stubs");
        let stub = root.join("com.kobo.mtk.bluedroid.service");
        let other = root.join("mtkbtd");
        fs::write(&stub, b"").expect("a stub marker");
        fs::write(&other, b"").expect("a stub marker");
        assert!(!mtk_service_installed(&[&stub, &other]));
        let sys = root.join("sys-class-bluetooth");
        assert!(select_backend(&sys, &[&stub, &other]).is_none());
    }

    #[test]
    fn a_real_mtk_service_is_proof_without_hci0() {
        // Clara BW/Colour (#217): the vendor service is installed but has not
        // brought the controller up, so /sys/class/bluetooth is missing or
        // empty. The MTK backend must still be eligible.
        let root = root("clara-mtk");
        let service = root.join("com.kobo.mtk.bluedroid.service");
        fs::write(
            &service,
            b"[D-BUS Service]\nName=com.kobo.mtk.bluedroid\nExec=/usr/local/Kobo/mtkbtd-launcher.sh\n",
        )
        .expect("a real service file");
        assert!(mtk_service_installed(&[&service]));
        assert!(!adapter_present(&root.join("no-sys-class-bluetooth")));
    }

    #[test]
    fn a_directory_is_not_a_service_file() {
        let root = root("mtk-dir");
        let dir = root.join("mtkbtd");
        fs::create_dir_all(dir.join("x")).expect("a directory");
        assert!(!mtk_service_installed(&[&dir]));
    }

    #[test]
    fn missing_markers_are_not_a_service() {
        let root = root("mtk-missing");
        assert!(!mtk_service_installed(&[&root.join("nope")]));
    }

    fn managed(address: &str, name: &str, rssi: &str, paired: bool) -> String {
        let path = address.replace(':', "_");
        format!(
            "object path \"/org/bluez/hci0/dev_{path}\"\n\
             string \"Address\"\n\
             variant string \"{address}\"\n\
             string \"Alias\"\n\
             variant string \"\"\n\
             string \"Name\"\n\
             variant string \"{name}\"\n\
             string \"Paired\"\n\
             variant boolean {paired}\n\
             string \"RSSI\"\n\
             variant int16 {rssi}\n"
        )
    }

    /// The Clara Colour scan that showed only MAC addresses: dozens of
    /// anonymous private-address advertisers with implausible positive RSSI,
    /// and a few named devices with real, weaker readings.
    #[test]
    fn named_devices_survive_a_room_full_of_anonymous_advertisers() {
        let mut output = String::new();
        for index in 0..40_u8 {
            output.push_str(&managed(
                &format!("4{}:00:00:00:00:{index:02X}", index % 10),
                "",
                "81",
                false,
            ));
        }
        output.push_str(&managed(
            "80:8A:BD:7C:B9:B2",
            "[TV] Samsung QHB Series",
            "-79",
            false,
        ));
        output.push_str(&managed(
            "51:5B:00:1F:75:1B",
            "EarFun Clip BLE",
            "21",
            false,
        ));
        output.push_str(&managed("00:11:22:33:44:55", "", "-60", true));
        let devices = parse_managed_devices(&output);
        let names = devices
            .iter()
            .map(|device| device.name.as_str())
            .collect::<Vec<_>>();
        assert_eq!(devices.len(), 3, "{names:?}");
        // Paired first even without a name, then the real signal ahead of
        // the implausible one.
        assert_eq!(
            names,
            [
                "00:11:22:33:44:55",
                "[TV] Samsung QHB Series",
                "EarFun Clip BLE"
            ]
        );
    }

    #[test]
    fn an_alias_that_is_only_the_address_is_not_a_name() {
        assert!(super::is_address_alias(
            "AA-BB-CC-DD-EE-FF",
            "AA:BB:CC:DD:EE:FF"
        ));
        assert!(!super::is_address_alias("Headphones", "AA:BB:CC:DD:EE:FF"));
        assert_eq!(super::plausible_rssi(81), i16::MIN);
        assert_eq!(super::plausible_rssi(-40), -40);
    }

    #[test]
    fn bluez_device_lines_are_deduplicated() {
        let output = "[NEW] Device AA:BB:CC:DD:EE:FF QuietComfort\n\
                      Device AA:BB:CC:DD:EE:FF QuietComfort\n\
                      Device 01:23:45:67:89:AB Keyboard";
        assert_eq!(parse_ctl_devices(output).len(), 2);
    }

    #[test]
    fn bluez_properties_ignore_indentation() {
        let output = "Controller 00:11\n\tPowered: yes\n\tDiscovering: no\n";
        assert_eq!(property(output, "Powered"), Some("yes"));
    }

    #[test]
    fn useful_device_classes_survive_the_backend() {
        assert_eq!(
            classify("audio-headphones", "", None),
            BluetoothDeviceKind::Audio
        );
        assert_eq!(
            classify("input-keyboard", "", None),
            BluetoothDeviceKind::Keyboard
        );
        assert_eq!(
            classify("input-mouse", "", None),
            BluetoothDeviceKind::Input
        );
    }

    #[test]
    fn a_temporary_mtk_link_is_not_a_bond() {
        let sample = r#"object path "/org/bluez/hci0/dev_AA_BB_CC_DD_EE_FF"
    string "Name"
    variant string "Magic Keyboard"
    string "Paired"
    variant boolean true
    string "Connected"
    variant boolean true
    string "ServicesResolved"
    variant boolean false"#;
        let mtk = &parse_listing(sample, true)[0];
        assert!(!mtk.connected && !mtk.paired);
        let bluez = &parse_listing(sample, false)[0];
        assert!(bluez.paired);
    }

    #[test]
    fn mtk_managed_objects_include_pairing_connection_and_class() {
        let output = r#"object path "/org/bluez/hci0/dev_AA_BB_CC_DD_EE_FF"
   string "org.bluez.Device1"
      string "Address"
      variant          string "AA:BB:CC:DD:EE:FF"
      string "Alias"
      variant          string "Writing Keyboard"
      string "Class"
      variant          uint32 1344
      string "Paired"
      variant          boolean true
      string "Connected"
      variant          boolean false
      string "RSSI"
      variant          int16 -41
"#;
        let devices = parse_managed_devices(output);
        assert_eq!(devices.len(), 1);
        assert_eq!(devices[0].name, "Writing Keyboard");
        assert_eq!(devices[0].kind, BluetoothDeviceKind::Keyboard);
        assert!(devices[0].paired);
        assert!(!devices[0].connected);
    }

    /// The indentation is the bug, so the fixture has to carry the real one.
    ///
    /// This is the shape `dbus-send` actually prints for
    /// `GetManagedObjects`, where a device property sits several levels deeper
    /// than in a single-property reply. Parsed with a fixed ten-space gap it
    /// yielded no name at all, and the reader listed a pair of headphones as
    /// `AA:BB:CC:DD:EE:FF`.
    #[test]
    fn a_name_survives_however_deeply_dbus_send_indented_it() {
        let output = "object path \"/org/bluez/hci0/dev_AA_BB_CC_DD_EE_FF\"\n\
            array [\n\
            dict entry(\n\
            string \"org.bluez.Device1\"\n\
            array [\n\
            dict entry(\n\
            string \"Address\"\n\
            variant                            string \"AA:BB:CC:DD:EE:FF\"\n\
            )\n\
            dict entry(\n\
            string \"Name\"\n\
            variant                            string \"AirPods Pro\"\n\
            )\n\
            dict entry(\n\
            string \"Icon\"\n\
            variant                            string \"audio-headphones\"\n\
            )\n\
            dict entry(\n\
            string \"Connected\"\n\
            variant                            boolean true\n\
            )\n";
        let devices = parse_managed_devices(output);
        assert_eq!(devices.len(), 1);
        assert_eq!(devices[0].name, "AirPods Pro", "not the MAC address");
        assert_eq!(devices[0].address, "AA:BB:CC:DD:EE:FF");
        assert_eq!(devices[0].kind, BluetoothDeviceKind::Audio);
        assert!(devices[0].connected);
    }

    #[test]
    fn addresses_become_dbus_object_paths_without_a_shell() {
        assert_eq!(
            device_path("AA:BB:CC:DD:EE:FF"),
            "/org/bluez/hci0/dev_AA_BB_CC_DD_EE_FF"
        );
    }

    #[cfg(unix)]
    #[test]
    fn the_older_tool_lists_a_device_named_like_a_failure_too() {
        // Use a read-only fixture. Creating and executing a script while
        // other tests spawn processes can race an inherited write handle.
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("fixtures");
        let bluetooth = Bluetooth {
            backend: Backend::Bluetoothctl(root.join("bluetoothctl")),
            ..mtk_backend(&root)
        };
        let devices = bluetooth.ctl_devices();
        assert_eq!(devices.len(), 2, "one name does not empty the list");
        assert_eq!(devices[0].name, "Failed Speaker (not available)");
        assert_eq!(devices[0].kind, BluetoothDeviceKind::Audio);
        assert!(devices[0].paired, "what the tool said of it is still read");
    }

    #[cfg(unix)]
    #[test]
    fn a_device_named_like_a_failure_does_not_fail_the_list() {
        use std::os::unix::process::ExitStatusExt;
        use std::process::{ExitStatus, Output};
        let reply = |code: i32, stdout: &str, stderr: &str| Output {
            status: ExitStatus::from_raw(code << 8),
            stdout: stdout.as_bytes().to_vec(),
            stderr: stderr.as_bytes().to_vec(),
        };
        let listing = "string \"Name\" variant string \"Failed Speaker (not available)\"";
        assert_eq!(
            super::listing_text(&reply(0, listing, "")).as_deref(),
            Ok(listing)
        );
        // The same words still fail a call that answers for itself.
        assert!(super::output_text(reply(0, listing, "")).is_err());
        // And a list that could not be had is still an error.
        assert_eq!(
            super::listing_text(&reply(
                1,
                "",
                "Error org.freedesktop.DBus.Error.ServiceUnknown: unknown object"
            )),
            Err(DeviceError::NotFound)
        );
        assert!(super::listing_text(&reply(0, "", "Failed to open connection")).is_err());
    }
}
