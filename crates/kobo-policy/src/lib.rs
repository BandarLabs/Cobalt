#![forbid(unsafe_code)]

//! What an application is allowed to ask the runtime to do.
//!
//! Applications never talk to hardware. They declare capabilities in their
//! manifest, the runtime grants a subset, and every grant is additionally
//! clamped by a system policy that the application cannot influence. An
//! application asking for something unreasonable gets a reduced grant rather
//! than the device it asked for.

pub mod audio_library;
pub mod clock;
pub mod credentials;
pub mod exports;
pub mod library;
mod persistence;
pub mod services;
pub mod shelf;
pub mod store;
pub mod sun;
pub mod tasks;
pub mod zones;

pub use persistence::WriteFault;
pub use services::{request_capability, Backends, DeviceServices, DeviceState};
pub use tasks::{Finished, RejectReason, TaskRunner, MAX_TASKS_IN_FLIGHT};

use std::collections::BTreeSet;
use std::fmt;
use std::time::Duration;

/// A single thing an application may be permitted to do.
#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub enum Capability {
    /// Reach the network while the application is in the foreground.
    Network,
    /// Reach the network from a scheduled background wake.
    BackgroundNetwork,
    /// Keep Wi-Fi associated instead of letting the system drop it.
    ///
    /// This is what an always-on dashboard needs. It is heavily clamped,
    /// because holding Wi-Fi is the single largest battery cost on this
    /// hardware.
    HoldWifi,
    /// Prevent the device suspending while the application is in the
    /// foreground.
    KeepAwake,
    /// Be woken on a schedule to refresh content.
    ScheduledWake,
    /// Read the battery percentage and charging state.
    BatteryRead,
    /// Change the front light brightness.
    FrontlightControl,
    /// Power, discover, pair and connect Bluetooth devices.
    BluetoothControl,
    /// Use the Bluetooth audio profile, for example for spoken content.
    BluetoothAudio,
    /// Power, scan and join Wi-Fi networks.
    WifiControl,
    /// Play audio through the active output.
    Audio,
    /// Draw the sleep screen.
    SleepScreen,
    /// Post notifications the reader shows.
    Notifications,
    /// Read and write files in a shared, user-visible folder.
    SharedFiles,
    /// List the documents already on the device, and read one of them.
    ///
    /// Read-only, and confined to the places books actually live: the stock
    /// reader's own folders, Cobalt's designated one, and the shelves other
    /// applications publish their downloads to. It exists because a shelf is
    /// private to the application that filled it, which is right for an
    /// application's own data and wrong for a book: a book the owner already
    /// has is theirs, not gutenbird's, and a library that cannot see it is a
    /// library that makes them download it twice.
    ///
    /// It does not grant the filesystem. The roots are fixed in the runtime,
    /// an application never names a path, and nothing here can write.
    Library,
    /// Watch the hall sensor behind the bezel: whether a magnet is near it,
    /// and when that changes.
    ///
    /// Cheap and passive, but still asked for, because a stream of edges from
    /// this sensor is a record of every time the reader opened or closed the
    /// cover. That is a use pattern, and an application should have to say it
    /// wants one.
    CoverSensor,
    /// Read how busy the reader is: uptime, memory, use of each core and,
    /// for each running process, the application it belongs to with its
    /// memory and processor use.
    ///
    /// Read-only and a snapshot. It carries no name a process chose for
    /// itself, no command line, no environment, no path and no way to signal
    /// a process, but it does say which applications are running, so it is
    /// asked for.
    SystemMonitor,
    /// Run a program on a terminal the runtime owns.
    ///
    /// This is the most dangerous capability in the system and is deliberately
    /// last. Everything else this platform does is undone by a reboot: a
    /// framebuffer write is volatile, an input grab dies with its descriptor,
    /// a setting has a pristine backup beside it. A shell is the first thing
    /// that can write the root filesystem, so it is the first thing that can
    /// produce a device no reboot repairs.
    ///
    /// It is therefore never implied by anything, never granted by default,
    /// and refused outright by any build without a terminal backend.
    Shell,
}

impl Capability {
    /// The exact manifest spelling of this capability.
    #[must_use]
    pub fn manifest_name(self) -> &'static str {
        match self {
            Self::Network => "network",
            Self::BackgroundNetwork => "background-network",
            Self::HoldWifi => "hold-wifi",
            Self::KeepAwake => "keep-awake",
            Self::ScheduledWake => "scheduled-wake",
            Self::BatteryRead => "battery-read",
            Self::FrontlightControl => "frontlight-control",
            Self::BluetoothControl => "bluetooth-control",
            Self::BluetoothAudio => "bluetooth-audio",
            Self::WifiControl => "wifi-control",
            Self::Audio => "audio",
            Self::SleepScreen => "sleep-screen",
            Self::Notifications => "notifications",
            Self::SharedFiles => "shared-files",
            Self::Library => "library",
            Self::CoverSensor => "cover-sensor",
            Self::SystemMonitor => "system-monitor",
            Self::Shell => "shell",
        }
    }

    /// What holding this capability means, said to the owner of the reader.
    ///
    /// The Store on the reader, the launcher's starting screen and `kobo apps`
    /// on the computer all describe the same grant to the same person, and
    /// they had drifted apart: the computer said "Can keep the reader awake
    /// while in use" while the reader printed `keep-awake`. One wording, kept
    /// beside the manifest spelling it explains, is what keeps a new
    /// capability from reaching an owner as a bare identifier.
    ///
    /// A phrase without a full stop, so a list can set each one on its own
    /// line and a summary can join several into sentences.
    #[must_use]
    pub const fn plain_wording(self) -> &'static str {
        match self {
            Self::Network => "Connects to online services",
            Self::BackgroundNetwork => "Can go online while you are not using it",
            Self::HoldWifi => "Can keep Wi-Fi connected while in use",
            Self::KeepAwake => "Can keep the reader awake while in use",
            Self::ScheduledWake => "Can wake the reader on a schedule",
            Self::BatteryRead => "Can read the battery level",
            Self::FrontlightControl => "Can adjust the front light",
            Self::BluetoothControl => "Can turn on Bluetooth and pair devices",
            Self::BluetoothAudio => "Can play sound through Bluetooth headphones or speakers",
            Self::WifiControl => "Can turn Wi-Fi on or off and join networks",
            Self::Audio => "Can play sound",
            Self::SleepScreen => "Can draw the sleep screen",
            Self::Notifications => "Can show notifications",
            Self::SharedFiles => "Can read and write files in a shared folder",
            Self::Library => "Can read the books already on this reader",
            Self::CoverSensor => "Can tell when the cover opens or closes",
            Self::SystemMonitor => {
                "Can see memory, processor use and which applications are running"
            }
            Self::Shell => "Can run any command on this reader, and changes can survive a restart",
        }
    }

    /// Parses the exact manifest spelling. Unknown names are rejected rather
    /// than ignored, so a typo can never silently drop a permission.
    #[must_use]
    pub fn parse(name: &str) -> Option<Self> {
        Self::ALL
            .iter()
            .copied()
            .find(|capability| capability.manifest_name() == name)
    }

    /// Every capability, in declaration order.
    pub const ALL: [Self; 18] = [
        Self::Network,
        Self::BackgroundNetwork,
        Self::HoldWifi,
        Self::KeepAwake,
        Self::ScheduledWake,
        Self::BatteryRead,
        Self::FrontlightControl,
        Self::BluetoothControl,
        Self::BluetoothAudio,
        Self::WifiControl,
        Self::Audio,
        Self::SleepScreen,
        Self::Notifications,
        Self::SharedFiles,
        Self::Library,
        Self::CoverSensor,
        Self::SystemMonitor,
        Self::Shell,
    ];

    /// Capabilities that imply another capability must also be held.
    #[must_use]
    pub fn requires(self) -> Option<Self> {
        match self {
            Self::BackgroundNetwork => Some(Self::ScheduledWake),
            Self::HoldWifi => Some(Self::Network),
            Self::BluetoothAudio => Some(Self::Audio),
            _ => None,
        }
    }
}

impl fmt::Display for Capability {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(self.manifest_name())
    }
}

/// Hard system limits. An application cannot raise these.
///
/// The values are deliberately conservative for a single-core device with a
/// small battery whose primary job is still to be an e-reader.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct PowerPolicy {
    pub minimum_wake_interval: Duration,
    pub maximum_foreground_awake: Duration,
    pub maximum_wifi_hold: Duration,
    pub low_battery_percent: u8,
    /// How many points above `low_battery_percent` a reader on its battery
    /// has to read before a hold that ended for the battery comes back.
    ///
    /// The gauge reports whole percent and moves back up a point or two when
    /// the load drops, so a hold that ended at 14 would otherwise come back
    /// at 15 and end again at 14, waking a reader that should be resting each
    /// time. A charger brings it back at any level.
    pub low_battery_margin: u8,
}

impl PowerPolicy {
    /// The default policy applied to every application.
    pub const DEFAULT: Self = Self {
        minimum_wake_interval: Duration::from_secs(15 * 60),
        maximum_foreground_awake: Duration::from_secs(60 * 60),
        maximum_wifi_hold: Duration::from_secs(10 * 60),
        low_battery_percent: 15,
        low_battery_margin: 3,
    };

    /// Returns the wake interval actually granted for a request.
    #[must_use]
    pub fn clamp_wake_interval(&self, requested: Duration) -> Duration {
        requested.max(self.minimum_wake_interval)
    }

    /// Returns how long Wi-Fi may actually be held for a request.
    #[must_use]
    pub fn clamp_wifi_hold(&self, requested: Duration) -> Duration {
        requested.min(self.maximum_wifi_hold)
    }

    /// Returns whether a capability is usable at the current battery level.
    ///
    /// Below the low battery threshold the expensive capabilities are withheld
    /// so that an application cannot flatten a device that the owner still
    /// wants to read on.
    #[must_use]
    pub fn allowed_at_battery(&self, capability: Capability, percent: u8, charging: bool) -> bool {
        if charging || percent >= self.low_battery_percent {
            return true;
        }
        !matches!(
            capability,
            Capability::BackgroundNetwork
                | Capability::HoldWifi
                | Capability::KeepAwake
                | Capability::ScheduledWake
                | Capability::BluetoothAudio
                | Capability::BluetoothControl
                | Capability::Audio
                | Capability::WifiControl
        )
    }

    /// Returns whether a hold granted earlier may stand at the current
    /// battery level, given whether it stands now.
    ///
    /// The check on a request alone let a hold granted at 23 percent run a
    /// reader flat: nothing asked again as the battery fell. So a standing
    /// hold is checked against the same floor a new request meets, and ends
    /// there. One that ended for the battery comes back on a charger, or on
    /// the battery only once it reads `low_battery_margin` points above the
    /// floor, so a gauge wobbling across the floor does not end and restore
    /// it over and over.
    #[must_use]
    pub fn hold_stands_at_battery(
        &self,
        capability: Capability,
        standing: bool,
        percent: u8,
        charging: bool,
    ) -> bool {
        let percent = if standing || charging {
            percent
        } else {
            percent.saturating_sub(self.low_battery_margin)
        };
        self.allowed_at_battery(capability, percent, charging)
    }
}

impl Default for PowerPolicy {
    fn default() -> Self {
        Self::DEFAULT
    }
}

/// The capabilities an application declared, after validation.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct Declared {
    capabilities: BTreeSet<Capability>,
}

/// Why a declaration was rejected.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum DeclarationError {
    Unknown(String),
    Missing {
        requested: Capability,
        required: Capability,
    },
}

impl fmt::Display for DeclarationError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Unknown(name) => write!(formatter, "unknown capability '{name}'"),
            Self::Missing {
                requested,
                required,
            } => write!(
                formatter,
                "capability '{requested}' also requires '{required}'"
            ),
        }
    }
}

impl std::error::Error for DeclarationError {}

impl Declared {
    /// Validates a manifest capability list.
    ///
    /// # Errors
    ///
    /// Returns an error for an unknown capability name or an unmet dependency.
    pub fn parse<'a>(names: impl IntoIterator<Item = &'a str>) -> Result<Self, DeclarationError> {
        let mut capabilities = BTreeSet::new();
        for name in names {
            let capability = Capability::parse(name)
                .ok_or_else(|| DeclarationError::Unknown(name.to_owned()))?;
            capabilities.insert(capability);
        }
        for capability in &capabilities {
            if let Some(required) = capability.requires() {
                if !capabilities.contains(&required) {
                    return Err(DeclarationError::Missing {
                        requested: *capability,
                        required,
                    });
                }
            }
        }
        Ok(Self { capabilities })
    }

    /// Every capability, for a simulator or a trusted built-in application.
    #[must_use]
    pub fn all() -> Self {
        Self {
            capabilities: Capability::ALL.into_iter().collect(),
        }
    }

    #[must_use]
    pub fn holds(&self, capability: Capability) -> bool {
        self.capabilities.contains(&capability)
    }

    pub fn iter(&self) -> impl Iterator<Item = Capability> + '_ {
        self.capabilities.iter().copied()
    }

    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.capabilities.is_empty()
    }
}

/// A capability decision made at the moment an application asks to use it.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Grant {
    Allowed,
    NotDeclared,
    WithheldForBattery,
}

/// The runtime's view of what an application may currently do.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Grants {
    declared: Declared,
    policy: PowerPolicy,
    battery_percent: u8,
    charging: bool,
}

impl Grants {
    #[must_use]
    pub fn new(declared: Declared, policy: PowerPolicy) -> Self {
        Self {
            declared,
            policy,
            battery_percent: 100,
            charging: false,
        }
    }

    pub fn observe_battery(&mut self, percent: u8, charging: bool) {
        self.battery_percent = percent.min(100);
        self.charging = charging;
    }

    /// Returns whether the application may use a capability right now.
    #[must_use]
    pub fn check(&self, capability: Capability) -> Grant {
        if !self.declared.holds(capability) {
            return Grant::NotDeclared;
        }
        if self
            .policy
            .allowed_at_battery(capability, self.battery_percent, self.charging)
        {
            Grant::Allowed
        } else {
            Grant::WithheldForBattery
        }
    }

    #[must_use]
    pub fn policy(&self) -> PowerPolicy {
        self.policy
    }
}

#[cfg(test)]
mod tests {
    use super::{Capability, DeclarationError, Declared, Grant, Grants, PowerPolicy};
    use std::time::Duration;

    #[test]
    fn every_capability_round_trips_through_its_manifest_name() {
        for capability in Capability::ALL {
            assert_eq!(
                Capability::parse(capability.manifest_name()),
                Some(capability)
            );
        }
        assert_eq!(Capability::parse("root"), None);
        assert_eq!(Capability::parse("Network"), None);
        assert_eq!(Capability::parse(""), None);
    }

    #[test]
    fn every_capability_is_described_in_plain_words_rather_than_its_identifier() {
        for capability in Capability::ALL {
            let wording = capability.plain_wording();
            // A hyphenated name is an identifier, never a word an owner uses.
            for other in Capability::ALL {
                let name = other.manifest_name();
                assert!(
                    !name.contains('-') || !wording.contains(name),
                    "{capability} is described with the identifier {name}: {wording}"
                );
            }
            assert!(
                wording.starts_with(char::is_uppercase) && !wording.ends_with('.'),
                "{capability} does not read as one phrase: {wording}"
            );
        }
        assert_eq!(
            Capability::KeepAwake.plain_wording(),
            "Can keep the reader awake while in use"
        );
    }

    #[test]
    fn unknown_capabilities_are_rejected_rather_than_ignored() {
        assert_eq!(
            Declared::parse(["network", "sudo"]),
            Err(DeclarationError::Unknown("sudo".to_owned()))
        );
    }

    #[test]
    fn dependent_capabilities_require_their_base() {
        assert_eq!(
            Declared::parse(["hold-wifi"]),
            Err(DeclarationError::Missing {
                requested: Capability::HoldWifi,
                required: Capability::Network,
            })
        );
        assert!(Declared::parse(["network", "hold-wifi"]).is_ok());
        assert_eq!(
            Declared::parse(["background-network", "scheduled-wake"]),
            Declared::parse(["scheduled-wake", "background-network"])
        );
        assert!(Declared::parse(["background-network"]).is_err());
        assert!(Declared::parse(["bluetooth-audio"]).is_err());
        assert!(Declared::parse(["audio", "bluetooth-audio"]).is_ok());
    }

    #[test]
    fn an_application_cannot_raise_the_system_power_limits() {
        let policy = PowerPolicy::DEFAULT;
        assert_eq!(
            policy.clamp_wake_interval(Duration::from_secs(5)),
            policy.minimum_wake_interval
        );
        assert_eq!(
            policy.clamp_wake_interval(Duration::from_secs(24 * 60 * 60)),
            Duration::from_secs(24 * 60 * 60)
        );
        assert_eq!(
            policy.clamp_wifi_hold(Duration::from_secs(24 * 60 * 60)),
            policy.maximum_wifi_hold
        );
        assert_eq!(
            policy.clamp_wifi_hold(Duration::from_secs(30)),
            Duration::from_secs(30)
        );
    }

    #[test]
    fn a_keep_awake_hold_granted_at_23_percent_ends_when_the_battery_falls_below_15_on_battery() {
        let policy = PowerPolicy::DEFAULT;
        let holds = |standing, percent| {
            policy.hold_stands_at_battery(Capability::KeepAwake, standing, percent, false)
        };
        assert!(holds(true, 23));
        // The floor itself is still allowed, as it is for a new request.
        assert!(holds(true, 15));
        assert!(!holds(true, 14));
        assert!(!policy.allowed_at_battery(Capability::KeepAwake, 14, false));
    }

    #[test]
    fn a_hold_ended_for_the_battery_comes_back_on_a_charger_at_any_level() {
        let policy = PowerPolicy::DEFAULT;
        assert!(policy.hold_stands_at_battery(Capability::KeepAwake, false, 3, true));
        assert!(policy.hold_stands_at_battery(Capability::KeepAwake, false, 14, true));
    }

    #[test]
    fn a_hold_ended_for_the_battery_comes_back_on_the_battery_only_three_points_above_the_floor() {
        let policy = PowerPolicy::DEFAULT;
        let restored =
            |percent| policy.hold_stands_at_battery(Capability::KeepAwake, false, percent, false);
        assert!(!restored(15));
        assert!(!restored(17));
        assert!(restored(18));
    }

    #[test]
    fn a_cheap_capability_stands_at_any_battery_level() {
        let policy = PowerPolicy::DEFAULT;
        assert!(policy.hold_stands_at_battery(Capability::BatteryRead, true, 2, false));
        assert!(policy.hold_stands_at_battery(Capability::BatteryRead, false, 2, false));
    }

    #[test]
    fn expensive_capabilities_are_withheld_on_a_low_battery() {
        let declared =
            Declared::parse(["network", "hold-wifi", "battery-read"]).expect("valid manifest");
        let mut grants = Grants::new(declared, PowerPolicy::DEFAULT);

        grants.observe_battery(80, false);
        assert_eq!(grants.check(Capability::HoldWifi), Grant::Allowed);

        grants.observe_battery(5, false);
        assert_eq!(
            grants.check(Capability::HoldWifi),
            Grant::WithheldForBattery
        );
        assert_eq!(grants.check(Capability::BatteryRead), Grant::Allowed);

        // Charging lifts the low battery restriction.
        grants.observe_battery(5, true);
        assert_eq!(grants.check(Capability::HoldWifi), Grant::Allowed);
    }

    #[test]
    fn undeclared_capabilities_are_never_granted() {
        let declared = Declared::parse(["network"]).expect("valid manifest");
        let grants = Grants::new(declared, PowerPolicy::DEFAULT);
        assert_eq!(grants.check(Capability::Network), Grant::Allowed);
        assert_eq!(grants.check(Capability::SleepScreen), Grant::NotDeclared);
        assert_eq!(grants.check(Capability::HoldWifi), Grant::NotDeclared);
    }
}
