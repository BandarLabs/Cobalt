//! Radio settings implemented entirely through the public SDK.

use kobo_app_store::published::{self, Published};
use kobo_json::Value;
use kobo_policy::zones::{Zone, REGIONS, ZONES};
use kobo_sdk::keyboard::{Keyboard, Pressed};
use kobo_sdk::{
    action_id, ActionId, BandAlign, BannerLevel, BatteryDetail, BluetoothDevice, Context,
    DenyReason, DeviceError, DeviceIdentity, DeviceRequest, DeviceResult, FieldKind, Glyph,
    Heartbeat, KoboApp, Place, RowLead, Screen, ScreenBuilder, SlotWidth, StoreResult, Task,
    TaskError, TaskId, TaskOutcome, UpdateChannel, WifiNetwork,
};
use std::process::ExitCode;

mod awake_apps;
mod release_notes;
mod sleep_picture;
mod storage;
mod transfer;

use release_notes::Note;

const BLUETOOTH: &str = "bluetooth";
const WIFI: &str = "wifi";
use kobo_sdk::places::{LIBRARY_SEND_GUIDE, SEND_GUIDE};
const BATTERY: &str = "battery";
const LIGHT: &str = "light";
/// The two ends of the brightness control.
const DIMMER: &str = "light-dimmer";
const BRIGHTER: &str = "light-brighter";
/// The two ends of the warmth control.
const COOLER: &str = "light-cooler";
const WARMER: &str = "light-warmer";
const ABOUT: &str = "about";
const UPDATE: &str = "update";
/// The way out of Cobalt, which is nowhere else on the bar.
const LEAVE: &str = "return-to-reader";
const CHECK: &str = "check";
const INSTALL: &str = "install";
const CLOSE: &str = "close";
const TOGGLE: &str = "toggle";
const AUTO_COBALT: &str = "auto-cobalt";
const AUTO_APPS: &str = "auto-apps";
/// The sleep switch on the Battery page, and the key its choice is kept
/// under in Settings' own saved state. The runtime reads that key at each
/// sleep, so the switch needs no request of its own.
const SLEEP_IN_PLACE: &str = "sleep-in-place";
/// What the reader does when the owner has not chosen, kept beside the
/// choice by the runtime: `on` where sleeping in place is proven on this kind
/// of reader, `off` where it is not. Settings cannot tell the kinds apart
/// itself, and the switch has to show what the reader will really do.
const SLEEP_IN_PLACE_DEFAULT: &str = "sleep-in-place-default";
/// The developer mode switch on the About page, and the key its choice is
/// kept under in Settings' own saved state. The runtime reads that key for
/// every command a computer sends, so the switch needs no request of its
/// own and turning it off counts at once.
const DEVELOPER_MODE: &str = "developer-mode";
const LIVE: &str = "live-tools";
const PREVIEW_WELCOME: &str = "preview-welcome";
/// The two answers to the question turning developer mode on asks first.
const CONFIRM_DEVELOPER: &str = "confirm-developer";
const CANCEL_DEVELOPER: &str = "cancel-developer";
/// How many minutes an untouched reader waits before it sleeps in place,
/// kept beside the sleep switch. The runtime reads it again every few
/// seconds, so a choice counts in the session it was made in.
const SLEEP_AFTER: &str = "sleep-after";
/// The Battery row that opens the choice of sleeping picture.
const SLEEP_PICTURE: &str = "sleep-picture-open";
/// What the runtime waits when nothing is kept. Sleeping in place wakes on
/// the same page, so a short wait costs the owner nothing.
const SLEEP_AFTER_DEFAULT: u16 = 15;
/// The waits Settings offers, each its own action. Four, so every one is in
/// view at once on the narrowest panel.
const SLEEP_AFTER_CHOICES: [(&str, u16, &str); 4] = [
    ("sleep-after-5", 5, "5 min"),
    ("sleep-after-15", 15, "15 min"),
    ("sleep-after-30", 30, "30 min"),
    ("sleep-after-60", 60, "1 hour"),
];
/// How screens are shown, kept in Settings' own saved state. The runtime
/// reads the word back when the owner next opens a screen, so the choice
/// needs no request of its own.
const APPEARANCE: &str = "appearance";
/// The three ways, each its own action, with the word kept for it. Light is
/// first because a reader that was never asked is light.
const APPEARANCE_CHOICES: [(&str, &str, &str); 3] = [
    ("appearance-light", "light", "Light"),
    ("appearance-dark", "dark", "Dark"),
    ("appearance-auto", "auto", "Auto"),
];
/// Which of [`APPEARANCE_CHOICES`] follows the sun.
const APPEARANCE_AUTO: usize = 2;
/// The two answers of the update channel list. Choosing the one that is not
/// current asks for confirmation first; choosing the current one does nothing.
const CHANNEL_STABLE: &str = "channel-stable";
const CHANNEL_BETA: &str = "channel-beta";
/// The channel list's pager. Two answers always fit one page, so neither is
/// drawn, but an option list names them all the same.
const CHANNEL_PREVIOUS: &str = "channel-previous";
const CHANNEL_NEXT: &str = "channel-next";
/// The Wi-Fi password field. Tapping it does nothing: the keys are already
/// under it.
const PASSWORD_FIELD: &str = "wifi-password";
/// Opens the update channel and the automatic-update switches from the
/// update screen.
const UPDATE_OPTIONS: &str = "update-options";
const CONFIRM_CHANNEL: &str = "confirm-channel";
const CANCEL_CHANNEL: &str = "cancel-channel";
const RESCAN: &str = "rescan";
const MORE: &str = "more";
const PREVIOUS: &str = "previous";
/// Opens the Wi-Fi page from the update check that found no network.
///
/// Not the SDK's own join control: that one starts Settings, which is this
/// application, so here it would do nothing at all.
const JOIN_WIFI: &str = "join-wifi";
const TIME_ZONE: &str = "time-zone";
const ZONE_PREVIOUS: &str = "zone-previous";
const ZONE_NEXT: &str = "zone-next";
const SUGGESTED_ZONE: &str = "zone-suggested";

/// Asked for the zone this reader's network is in, to put one city at the
/// top of the list. Asked only when the owner opens the list with no zone
/// chosen, never on its own. The answer is a zone name and nothing else, and
/// anything else, a refusal for want of quota included, is no suggestion.
const ZONE_LOOKUP: &str = "https://ipinfo.io/timezone";

/// Enough for any zone name and a line ending; a longer answer is not one.
const ZONE_LOOKUP_BYTES: u32 = 128;

/// Where the runtime puts this reader's address on the local network.
///
/// The protocol has no field for it, and adding one is a platform change, so
/// the address travels the way the reader's time zone does: in the
/// environment the runtime builds for each application it starts. Settings
/// shows it when it is there and explains the computer side when it is not.
const READER_ADDRESS_VARIABLE: &str = "KOBO_READER_ADDRESS";

/// The version this binary was compiled as, which is the version installed:
/// the binaries and the installer travel together.
const VERSION: &str = env!("CARGO_PKG_VERSION");

/// The page that holds the battery and every choice about sleep. One name
/// for both, because on a reader the two are one question: how long the
/// charge lasts depends on how soon it sleeps.
const POWER_AND_BATTERY: &str = "Battery & sleep";
/// The listing of releases, asked when the addresses in
/// [`kobo_app_store::published`] did not lead to one. That module says why it
/// is not the first place to look. The runtime's own background check looks
/// in the same two places in the same order.
const RELEASES: &str = "https://api.github.com/repos/BandarLabs/Cobalt/releases/latest";
/// Only the newest few releases, because a hundred of them is a megabyte and
/// a half of assets a reader downloads over their own Wi-Fi to learn one
/// version number, and because that is how the feed outgrew its window.
/// Betas and stables alternate, so fifteen always holds several betas.
const BETA_RELEASES: &str = "https://api.github.com/repos/BandarLabs/Cobalt/releases?per_page=15";

/// How much of a release feed this reader will take.
///
/// A fetch carries a byte range, and GitHub honours it: a feed longer than
/// its window comes back as a 206 holding the first window of it, which is
/// valid JSON up to the point it stops being any JSON at all. Nothing in the
/// transport can tell that from a whole document, so the only defence is a
/// window the feed cannot outgrow, and a sentence for the day it does.
const fn release_window(channel: UpdateChannel) -> u32 {
    match channel {
        UpdateChannel::Stable => 256 * 1024,
        UpdateChannel::Beta => 4 * 1024 * 1024,
    }
}

/// How one change in a release is set on the update screen: the same way
/// the launcher's What's new sheet sets the changes it shows after the
/// update, so the list read before installing and the one read after it
/// look like one list. Lines after the first stand in from the margin, so
/// the bold leads run down the edge by themselves and the eye finds where
/// each change starts without a dash or a dot in front of it, and a quarter
/// of a line after each keeps two changes from reading as one.
const CHANGE: kobo_sdk::ParagraphPresentation = kobo_sdk::ParagraphPresentation {
    start_indent_em: 100,
    first_line_indent_em: -100,
    margin_after_em: 25,
    ..kobo_sdk::ParagraphPresentation::PLAIN
};

/// The lines under the two automatic-update switches: what happens now with
/// each one as it is, rather than what tapping it would do.
const fn auto_update_summaries(cobalt: bool, apps: bool) -> (&'static str, &'static str) {
    (
        if cobalt {
            "New versions install automatically"
        } else {
            "New versions install when you ask"
        },
        if apps {
            "Apps update automatically"
        } else {
            "Apps update when you ask"
        },
    )
}

/// The line under the sleep switch: what happens now with it as it is, as
/// the automatic-update switches say.
/// The switch that shows the reader as a printer on the network. Kept in
/// this application's saved state, where the runtime reads it.
const PRINTER: &str = kobo_sdk::printed::SWITCH;
/// The printer switch's name, the one the owner gave the feature.
const PRINTER_LABEL: &str = "Print to Kobo";
/// What the printer switch says under its name.
const PRINTER_SUMMARY: &str = "Use a trusted Wi-Fi network. Pages arrive in Library under Printed.";

const fn sleep_summary(on: bool) -> &'static str {
    if on {
        "Wakes on the same screen"
    } else {
        "Goes back to the Kobo reader to sleep"
    }
}

/// Reads a kept wait the way the runtime does: a whole number of minutes
/// from one to two hours, with space around it. Anything else, nothing kept
/// included, is the runtime's own wait.
fn sleep_after_kept(kept: Option<&[u8]>) -> u16 {
    kept.and_then(|kept| String::from_utf8_lossy(kept).trim().parse::<u16>().ok())
        .filter(|minutes| (1..=120).contains(minutes))
        .unwrap_or(SLEEP_AFTER_DEFAULT)
}

/// Reads a kept word the way the runtime does: `on` or `off` in any case,
/// with space around it. Anything else, nothing kept included, is no choice,
/// and the reader's default stands.
fn sleep_kept(kept: Option<&[u8]>) -> Option<bool> {
    let text = String::from_utf8_lossy(kept?);
    let word = text.trim();
    if word.eq_ignore_ascii_case("on") {
        Some(true)
    } else if word.eq_ignore_ascii_case("off") {
        Some(false)
    } else {
        None
    }
}

const fn channel_name(channel: UpdateChannel) -> &'static str {
    match channel {
        UpdateChannel::Stable => "Stable",
        UpdateChannel::Beta => "Beta",
    }
}

/// The answer in the update channel list that stands for `channel`.
const fn channel_action(channel: UpdateChannel) -> &'static str {
    match channel {
        UpdateChannel::Stable => CHANNEL_STABLE,
        UpdateChannel::Beta => CHANNEL_BETA,
    }
}

const fn opposite_channel(channel: UpdateChannel) -> UpdateChannel {
    match channel {
        UpdateChannel::Stable => UpdateChannel::Beta,
        UpdateChannel::Beta => UpdateChannel::Stable,
    }
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
enum View {
    #[default]
    Home,
    Storage,
    Bluetooth,
    Wifi,
    Transfer,
    WifiPassword,
    Battery,
    Light,
    About,
    Update,
    /// The standing update choices: the channel and the two switches.
    UpdateOptions,
    UpdateChannelConfirm,
    /// The way into the time zones: a suggestion, then the regions.
    TimeZone,
    /// One region's cities, by its place in `REGIONS`.
    TimeZoneCities(usize),
    /// The pictures a sleeping reader may show, under Battery.
    SleepPicture,
    /// The applications let keep the reader awake, under Battery.
    AwakeApps,
    /// Going back to the Kobo reader.
    Leaving,
}

/// What the owner's kept word for sleeping in place says.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum SleepChoice {
    /// They chose, on or off.
    Chosen(bool),
    /// They have not, so the reader's default stands.
    Unchosen,
}

/// Where the last tap on the sleep switch stands.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
enum SleepSave {
    #[default]
    Settled,
    /// Its save has not been answered. Further taps wait for it, so a
    /// refusal can only ever undo one tap.
    Saving,
    /// The save was refused and the switch went back.
    Refused,
}

/// Where the developer mode switch stands between taps.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
enum DeveloperStep {
    #[default]
    Settled,
    /// The question that turning it on asks is up, and nothing is kept yet.
    Asking,
    /// Its save has not been answered. Further taps wait for it, so a
    /// refusal can only ever undo one tap.
    Saving,
    /// The save was refused and the switch went back.
    Refused,
}

/// What Settings knows of the owner's time zone.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
enum ZoneChoice {
    /// The runtime has not answered, or keeps no zone: no row is drawn.
    #[default]
    Unread,
    /// The runtime keeps a zone and none has been picked.
    Unset,
    City(&'static Zone),
}

impl ZoneChoice {
    const fn city(self) -> Option<&'static Zone> {
        match self {
            Self::City(zone) => Some(zone),
            Self::Unread | Self::Unset => None,
        }
    }
}

/// `Unavailable` is a confirmed hardware fact: it is only ever produced by
/// `new`, from a successful device reply reporting `available: false`. It
/// must never be assumed from the absence of an answer -- `Unknown`, the
/// default, is what every radio starts as before its first read replies,
/// precisely so a pending or backend-failed read can never be mistaken for a
/// device that has no radio at all.
///
/// `Unsupported` is the second settled answer, and it is a fact about this
/// runtime rather than about the hardware: the reading was refused with
/// `DenyReason::Unsupported`, which the protocol defines as this runtime not
/// being able to do it on this hardware *yet*. That is not the same claim as
/// a missing radio, and the two must not be collapsed: a reader whose
/// Bluetooth the runtime has not brought up has the hardware, and telling
/// them it does not exist is a worse answer than the "Checking..." this
/// replaced. Anything that is neither a reading nor a refusal still leaves
/// the radio `Unknown`.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
enum RadioState {
    #[default]
    Unknown,
    Unavailable,
    Unsupported,
    Off,
    On,
}

impl RadioState {
    fn new(available: bool, enabled: bool) -> Self {
        match (available, enabled) {
            (false, _) => Self::Unavailable,
            (true, false) => Self::Off,
            (true, true) => Self::On,
        }
    }

    fn enabled(self) -> bool {
        self == Self::On
    }
}

/// What Settings knows of the front light.
///
/// `Unsupported` is settled the way an unsupported radio is: the runtime
/// answered that it cannot drive a light on this reader, which no later
/// reading will change, so the row says so and the page draws no control.
/// Any other refusal or failure leaves the level where it was, because the
/// next request may be answered.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
enum LightState {
    /// The runtime has not answered yet.
    #[default]
    Unread,
    /// The level the runtime last answered, 0 to 100.
    Level(u8),
    Unsupported,
}

/// What Settings knows of the warmth of the light.
///
/// Apart from the brightness because a reader can have one without the
/// other: the runtime sets the brightness of every light it can open, and
/// the warmth only where it knows which way that reader's control runs.
/// `Unsupported` is that settled answer, and the page then says so in the
/// place the control would have been.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
enum WarmthState {
    /// The runtime has not answered yet.
    #[default]
    Unread,
    Level(WarmthLevel),
    Unsupported,
}

/// Where the warmth stands, counted in the lamp's own settings.
///
/// The runtime answers in percent and says how many settings the lamp has,
/// eleven on every reader known. The page counts in those settings, because
/// a tap that moved the lamp half a setting would be a tap that sometimes
/// did nothing.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
struct WarmthLevel {
    /// The setting the lamp is at, from 0 at the coolest.
    step: u8,
    /// The warmest setting, which is one less than how many there are.
    last: u8,
}

impl WarmthLevel {
    /// The setting a reading of `percent` is, on a lamp with `steps` of them.
    fn new(percent: u8, steps: u8) -> Self {
        let last = steps.saturating_sub(1).max(1);
        let step = (u16::from(percent.min(100)) * u16::from(last) + 50) / 100;
        Self {
            step: u8::try_from(step).unwrap_or(last).min(last),
            last,
        }
    }

    /// The percentage that asks the runtime for exactly this setting.
    fn percent(self) -> u8 {
        let percent =
            (u16::from(self.step) * 100 + u16::from(self.last) / 2) / u16::from(self.last);
        u8::try_from(percent).unwrap_or(100)
    }

    /// The setting as the control says it: a name at each end, where there
    /// is nowhere further to go, and its place on the scale between them.
    fn words(self) -> String {
        if self.step == 0 {
            "Coolest".to_owned()
        } else if self.step >= self.last {
            "Warmest".to_owned()
        } else {
            format!("{} of {}", self.step, self.last)
        }
    }

    /// The setting as the home row says it, after the brightness. The ends
    /// name themselves; a place on the scale needs to say what it is of.
    fn summary(self) -> String {
        if self.step == 0 || self.step >= self.last {
            self.words()
        } else {
            format!("Warmth {}", self.words())
        }
    }
}

/// How much of the light page one screen carries.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum LightPart {
    /// Every section, which is every panel and text size with room.
    Whole,
    /// The first page of this many: the brightness.
    Brightness(usize),
    /// The second of this many: the warmth, or the sentence in its place.
    Warmth(usize),
}

/// A step the light was asked to take and has not yet shown on a reading:
/// of its brightness, in percent, or of its warmth, in settings.
///
/// A runtime from before the warmth control answered a set with the level
/// it was asked for whether or not the reader took it, and a lamp can accept
/// a value and stay where it is. Only a reading afterwards says where the
/// light is, so each step is remembered until that reading comes back, and
/// a light still at `from` is a step that was not taken.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
struct LightStep {
    from: u8,
    to: u8,
    /// Whether the set has been answered. A reading asked for before the
    /// tap can come back after it, and says nothing about the step.
    answered: bool,
}

/// Said when a reading after a step finds the light where it was.
const LIGHT_DID_NOT_CHANGE: &str = "The light did not change. Try again.";
/// The same, for a step of the warmth.
const WARMTH_DID_NOT_CHANGE: &str = "The warmth did not change. Try again.";

/// Under the last control on the light page: how long what is set there
/// lasts. The runtime puts the light back as it found it when the session
/// ends, so a level chosen here is not the reader's for good, and the page
/// says so before somebody wonders why the Kobo reader came back brighter.
const BRIGHTNESS_LASTS: &str = "Lasts until Cobalt closes. The Kobo reader keeps its own level.";
/// The same where there are two controls above it, and it is true of both.
const BOTH_LAST: &str = "Brightness and warmth reset when you close Cobalt.";
/// In place of the warmth control on a reader whose warmth the runtime
/// cannot set.
const WARMTH_UNSUPPORTED: &str = "This version of Cobalt cannot set the warmth on this reader.";

/// The light one step brighter, stopping at full.
///
/// The reading screen steps in tens, which suits a nudge while a page
/// waits. Here the owner is choosing the level to read by, and the dim end
/// is where a ten is too much: in a dark room 10% is already bright, and one
/// step of ten down from it is off. So the lowest ten go by ones and the
/// rest by fives. A step lands on a five, so a level the Kobo reader left at
/// 37% is one tap from 40% and the top is always exactly 100%.
const fn brighter(level: u8) -> u8 {
    if level < 10 {
        level + 1
    } else if level >= 100 {
        100
    } else {
        (level / 5 + 1) * 5
    }
}

/// The light one step dimmer, stopping at off.
const fn dimmer(level: u8) -> u8 {
    if level <= 10 {
        level.saturating_sub(1)
    } else {
        (level - 1) / 5 * 5
    }
}

/// The longest summary the home row for the light shows.
const LIGHT_ROW_WIDEST: &str = "Not available in this version of Cobalt";

/// A level as the row and the control both say it.
fn light_words(level: u8) -> String {
    if level == 0 {
        "Off".to_owned()
    } else {
        format!("{level}%")
    }
}

/// What the Wi-Fi radio was last asked to do and has not yet shown on a
/// reading. The radio answers a join or a switch some seconds after the
/// request, and until then the page says what it is doing rather than
/// showing the state from before the tap.
#[derive(Clone, Debug, Eq, PartialEq)]
enum WifiBusy {
    Switching(bool),
    Joining { ssid: String, secured: bool },
    Disconnecting(String),
}

/// How long a join may take to show as connected before the page says it
/// did not work. A wrong password never associates, and the radio has no
/// answer that says so, only readings that never name the network.
const JOIN_PATIENCE_SECONDS: u64 = 20;

#[derive(Clone, Debug)]
enum Pending {
    BluetoothRefresh,
    WifiRefresh,
    ConnectAfterPair(String),
}

/// Where the software update stands. One journey, told left to right:
/// nothing asked, asking GitHub, verifying signed metadata, ready to install,
/// installing, installed, or stopped with a reason.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
enum UpdateFlow {
    #[default]
    Idle,
    Checking {
        channel: UpdateChannel,
    },
    UpToDate {
        latest: String,
    },
    Ahead {
        latest: String,
    },
    /// The release is newer; its signed canonical manifest is being fetched.
    Manifest {
        release: Release,
    },
    /// The manifest bytes are held while their detached signature is fetched.
    ManifestSignature {
        release: Release,
        manifest: Vec<u8>,
    },
    /// The release is newer and verified, and what it changes is being
    /// fetched. A stable release found by its own address comes without that.
    Describing {
        version: String,
        url: String,
        sha256: String,
    },
    Ready {
        version: String,
        url: String,
        sha256: String,
        /// What the release's description says is new, shown above the
        /// button that installs it. Empty when it says nothing readable.
        notes: Vec<Note>,
    },
    Installing {
        version: String,
    },
    Installed {
        version: String,
    },
    /// The check found no network at all. Separate from a failure because it
    /// is the one the owner can fix from here, so it gets the way to do it.
    Offline,
    Failed(String),
}

/// Where a check looks for the newest release, in the order they are tried.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
enum UpdateSource {
    /// The pages releases are downloaded from.
    #[default]
    Downloads,
    /// The JSON listing of releases.
    Listing,
}

/// Which row a failure belongs to.
///
/// One shared trouble string was the bug: a Wi-Fi read that failed raised a
/// banner on every screen, so "not supported by this runtime on this hardware"
/// appeared under the Battery row, and any later successful read cleared it.
/// A failure is now shown by the thing that failed and by nothing else.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Topic {
    Bluetooth,
    Wifi,
    Battery,
    Light,
    /// The warmth of the light. On the same page as its brightness and a
    /// topic of its own, so that a brightness that was read does not clear
    /// what was said about a warmth that could not be set.
    Warmth,
    About,
}

impl Topic {
    fn of(request: &DeviceRequest) -> Option<Self> {
        match request {
            DeviceRequest::ReadBluetooth
            | DeviceRequest::SetBluetooth { .. }
            | DeviceRequest::ScanBluetooth
            | DeviceRequest::PairBluetooth { .. }
            | DeviceRequest::ConnectBluetooth { .. }
            | DeviceRequest::DisconnectBluetooth { .. }
            | DeviceRequest::ForgetBluetooth { .. } => Some(Self::Bluetooth),
            DeviceRequest::ReadWifi
            | DeviceRequest::SetWifi { .. }
            | DeviceRequest::ScanWifi
            | DeviceRequest::JoinWifi { .. }
            | DeviceRequest::DisconnectWifi => Some(Self::Wifi),
            DeviceRequest::ReadBattery | DeviceRequest::ReadBatteryDetail => Some(Self::Battery),
            DeviceRequest::ReadFrontlight | DeviceRequest::SetFrontlight { .. } => {
                Some(Self::Light)
            }
            DeviceRequest::ReadWarmth | DeviceRequest::SetWarmth { .. } => Some(Self::Warmth),
            DeviceRequest::ReadIdentity => Some(Self::About),
            _ => None,
        }
    }
}

/// Whether trouble with this request belongs on the Update screen.
///
/// The automatic-update switches are reached from the update screen, so a
/// runtime that cannot read or keep those choices reports it there, as well
/// as over the choices themselves.
fn update_screen_owns(request: &DeviceRequest) -> bool {
    matches!(request, DeviceRequest::Update { .. }) || is_standing_choice(request)
}

/// Whether this request reads or keeps one of the standing update choices,
/// whose trouble is also shown over the choices themselves.
fn is_standing_choice(request: &DeviceRequest) -> bool {
    matches!(
        request,
        DeviceRequest::ReadAutoUpdate
            | DeviceRequest::SetAutoUpdate { .. }
            | DeviceRequest::ReadUpdateChannel
            | DeviceRequest::SetUpdateChannel { .. }
    )
}

/// One part of the About page, kept whole on whichever page it lands.
enum AboutPart {
    Facts(&'static str, Vec<(String, String)>),
    Text(&'static str, &'static str),
    /// The developer mode switch: its summary and whether it is on.
    DeveloperMode(&'static str, bool),
    Live(bool),
    PreviewWelcome,
}

/// Whether the reader is in use, or getting ready to sleep or asleep.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
enum Power {
    #[default]
    Awake,
    Resting,
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
enum Detail {
    #[default]
    Overview,
    Battery,
    Appearance,
}

// Each says one thing about one page, and none of them rule each other out.
#[allow(clippy::struct_excessive_bools)]
#[derive(Default)]
struct Settings {
    browse_prompt: kobo_sdk::places::BrowsePrompt,
    storage: storage::Storage,
    view: View,
    sleep_picture: sleep_picture::Picker,
    awake_apps: awake_apps::AwakeApps,
    home_page: usize,
    bluetooth_state: RadioState,
    devices: Vec<BluetoothDevice>,
    bluetooth_page: usize,
    restart_on_exit: bool,
    wifi_state: RadioState,
    connected_ssid: Option<String>,
    networks: Vec<WifiNetwork>,
    wifi_page: usize,
    /// Ticks while the Wi-Fi screen is open, and each tick asks for another
    /// scan. A list of networks goes stale the moment the reader carries the
    /// device into another room, and asking them to press a button to find
    /// that out is asking them to do the radio's job.
    scan_clock: Heartbeat,
    /// Scans answered since the list was opened. The radio's first answer
    /// is what it had before, which can be nothing, so an empty list is
    /// only reported once a second scan has also come back empty.
    scans_heard: u8,
    wifi_busy: Option<WifiBusy>,
    /// Ticks while a join waits to show on a reading, and reads the radio.
    join_clock: Heartbeat,
    /// The network a join gave up on, with whether it asked for a password.
    /// Said over the list until the owner taps something else.
    join_failed: Option<(String, bool)>,
    /// Where Back on the Wi-Fi page goes: home, or the update check that
    /// sent the owner to join a network.
    wifi_back: View,
    /// The state the Bluetooth switch was tapped towards, until the radio
    /// says it got there. Bringing it up can take tens of seconds.
    bluetooth_switching: Option<bool>,
    /// The device a pair, connect or disconnect is under way for, and the
    /// word its row shows meanwhile.
    bluetooth_busy: Option<(String, &'static str)>,
    /// Reads the battery again while its page is open, so plugging in shows
    /// there as it does in the status bar.
    battery_clock: Heartbeat,
    /// Whether the reader is getting ready to sleep, or asleep.
    ///
    /// The clocks stay stopped meanwhile. The runtime refuses every timer
    /// once it starts preparing, and the Wi-Fi page answered each refusal
    /// with another scan, whose answer redrew the page, which started the
    /// timer again and asked for another scan. One was always waiting for an
    /// answer, so Settings never said it was ready and the power button did
    /// nothing on that page.
    power: Power,
    selected_ssid: Option<String>,
    password: Keyboard,
    battery: Option<BatteryDetail>,
    /// Whether the reader sleeps under Cobalt. `None` until the saved state
    /// has answered, so the switch is drawn from what is kept rather than a
    /// guess a tap would then contradict.
    sleep_in_place: Option<bool>,
    /// The owner's own choice as last read. `None` until the saved state
    /// has answered.
    sleep_choice: Option<SleepChoice>,
    /// What the reader does without a choice, once the runtime's note of it
    /// has been read. A note that is missing or unreadable is off, which is
    /// what every reader did before there was a note.
    sleep_default: Option<bool>,
    sleep_save: SleepSave,
    /// Whether the reader is offered to the network as a printer, once the
    /// kept choice has been read. No switch is drawn before that.
    printer: Option<bool>,
    printer_save: SleepSave,
    /// How long an untouched reader waits before it sleeps in place, in
    /// minutes. `None` until the saved state has answered, for the same
    /// reason as the switch.
    sleep_after: Option<u16>,
    /// The wait that was kept before the last tap, so a refused save can
    /// put the control back.
    sleep_after_kept: Option<u16>,
    sleep_after_save: SleepSave,
    /// Which of [`APPEARANCE_CHOICES`] is kept. `None` until the saved state
    /// has answered, so the control is never drawn on Light for a moment on
    /// a reader that is set to Dark.
    appearance: Option<usize>,
    /// The choice kept before the last tap, so a refused save can put the
    /// control back.
    appearance_kept: Option<usize>,
    /// Where the last tap on the control stands, as for the sleep switch:
    /// further taps wait for a save in flight, so a refusal undoes one tap.
    appearance_save: SleepSave,
    light: LightState,
    light_step: Option<LightStep>,
    warmth: WarmthState,
    warmth_step: Option<LightStep>,
    /// Whether Settings has set a warmth in this run: by a tap on the
    /// warmth control, or by the one it sends ahead of the first brightness
    /// step to keep the warmth the owner already had.
    warmth_set: bool,
    /// A brightness step waiting for that warmth to be answered, as the
    /// level it is headed for.
    held_level: Option<u8>,
    /// Which of its two pages the light page is on, where the panel is too
    /// short for both controls at once. Follows the control last tapped.
    light_page: usize,
    detail: Detail,
    identity: Option<DeviceIdentity>,
    about_page: usize,
    transfer_page: usize,
    transfer_icons: [bool; 3],
    /// Whether developer mode is on. `None` until the saved state has
    /// answered, so the switch is drawn from what is kept, as the sleep
    /// switch is.
    developer_mode: Option<bool>,
    live: Option<bool>,
    preview: Option<Box<kobo_bundles::welcome::Welcome>>,
    /// Where the last tap on the developer mode switch stands.
    developer_step: DeveloperStep,
    /// This reader's address on the local network, when the runtime said.
    address: Option<String>,
    update: UpdateFlow,
    update_task: Option<TaskId>,
    /// Where the check under way is looking. See [`Settings::check_failed`].
    update_source: UpdateSource,
    /// What the runtime updates on its own, once it has answered. `None`
    /// until the first reply, so the switches are drawn from a real answer
    /// rather than a guess that a tap would then contradict.
    auto_update: Option<(bool, bool)>,
    update_channel: Option<UpdateChannel>,
    /// Where Back leads after a direct link to an update or transfer help.
    return_to: Option<Place>,
    /// The update is to be looked for once the channel is known.
    check_when_known: bool,
    /// Why the runtime would not read or keep a standing update choice,
    /// shown over the choices. The update screen hears it too, as it always
    /// has.
    choice_trouble: Option<String>,
    pending: Option<Pending>,
    delayed: Option<TaskId>,
    trouble: Option<(Topic, String)>,
    /// The time zone the owner picked: `None` until the runtime answers,
    /// then its answer, which may be that none has been picked. A runtime
    /// that keeps no zone never answers, and the row is not drawn.
    time_zone: ZoneChoice,
    /// The page of cities on the panel.
    zone_page: u16,
    /// The city the network suggests, put first while none is chosen.
    suggested: Option<&'static Zone>,
    suggestion_task: Option<TaskId>,
    /// Whether the network was asked already: once a visit to Settings.
    suggestion_asked: bool,
    /// Why a city tapped was not kept.
    zone_trouble: Option<String>,
}

/// `screen` with what is new in `version` under one heading, each change
/// set as the launcher's What's new sheet sets it, or untouched when there
/// is nothing to list.
fn changes(mut screen: ScreenBuilder, version: &str, notes: &[Note]) -> ScreenBuilder {
    if notes.is_empty() {
        return screen;
    }
    screen = screen.section(format!("What's new in {version}"));
    for note in notes {
        let (text, lead) = note.set();
        let lead = kobo_sdk::RichTextSpan {
            start: 0,
            end: lead,
            presentation: kobo_sdk::TextPresentation {
                strong: true,
                ..kobo_sdk::TextPresentation::default()
            },
        };
        screen = screen.rich_text(text, vec![lead], CHANGE);
    }
    screen
}

/// When there is no reading to display, the status owns the page.
/// If a previous reading is still usable, keep its controls and banner.
fn reading_status(
    screen: ScreenBuilder,
    glyph: Glyph,
    waiting: &str,
    failed: &str,
    trouble: Option<String>,
) -> ScreenBuilder {
    if let Some(reason) = trouble {
        screen
            .splash(Some(glyph), failed, reason)
            .primary_button(RESCAN, "Read again")
    } else {
        screen.splash(Some(glyph), waiting, "")
    }
}

impl Settings {
    fn show(&mut self, context: &mut Context) {
        if let Some(welcome) = &mut self.preview {
            let screen = welcome.screen(context);
            context.set_screen(screen);
            return;
        }
        self.keep_clocks(context);
        self.clamp_page(context);
        let screen = match self.view {
            View::Home => self.home_for(context),
            View::Storage => self.storage.screen(context),
            View::Bluetooth => self.bluetooth_for(context),
            View::Wifi => self.wifi_for(context),
            View::Transfer => self.transfer(context),
            View::WifiPassword => self.wifi_password(),
            View::Battery => self.battery_for(context),
            View::Light => self.light_for(context),
            View::About => self.about_for(context),
            View::Update => self.update_for(context),
            View::UpdateOptions => self.update_options_for(context),
            View::UpdateChannelConfirm => self.update_channel_confirmation_for(context),
            View::TimeZone => self.time_zones(),
            View::TimeZoneCities(region) => self.region_screen(context, region),
            View::SleepPicture => self.sleep_picture.screen(),
            View::AwakeApps => self.awake_apps.screen(context),
            View::Leaving => Self::leaving(),
        };
        let passing = self.return_to == Some(Place::Home)
            && matches!(self.view, View::Update | View::Transfer);
        context.set_screen(self.browse_prompt.over(if passing {
            screen.with_own_back(false)
        } else {
            screen
        }));
    }

    fn leaving() -> Screen {
        ScreenBuilder::new("settings-leaving")
            .top_bar("Returning")
            .splash(
                Some(Glyph::Reader),
                "Returning to the Kobo reader",
                "The reader takes about a minute to start and rescan.",
            )
            .build()
    }

    fn clamp_page(&mut self, context: &Context) {
        match self.view {
            View::Home => {
                self.home_page = self
                    .home_page
                    .min(self.home_pages(context).len().saturating_sub(1));
            }
            View::Bluetooth => {
                self.bluetooth_page = self
                    .bluetooth_page
                    .min(self.bluetooth_pages(context).len().saturating_sub(1));
            }
            View::About => {
                self.about_page = self
                    .about_page
                    .min(self.about_pages(context).len().saturating_sub(1));
            }
            View::Wifi => {
                self.wifi_page = self
                    .wifi_page
                    .min(self.wifi_pages(context).len().saturating_sub(1));
            }
            View::Light => {
                self.light_page = self
                    .light_page
                    .min(self.light_pages(context).saturating_sub(1));
            }
            _ => {}
        }
    }

    /// Keeps the radio looking for as long as the Wi-Fi list is the thing on
    /// the panel, and no longer.
    ///
    /// Every screen is drawn through `show`, so this is the one place that
    /// knows what the reader is looking at now rather than what they tapped a
    /// moment ago. A scan costs a repaint only when the answer differs: the
    /// frame planner declines an identical frame, so a still list is free.
    fn keep_scanning(&mut self, context: &mut Context) {
        if self.view == View::Wifi && self.wifi_state.enabled() && self.power == Power::Awake {
            if !self.scan_clock.is_running() {
                self.scan_clock.start(context);
                self.scans_heard = 0;
                context.device().scan_wifi();
            }
        } else {
            self.scan_clock.stop(context);
        }
    }

    /// Runs the clocks the page on the panel needs, and stops the rest.
    fn keep_clocks(&mut self, context: &mut Context) {
        self.keep_scanning(context);
        if self.view == View::Battery && self.power == Power::Awake {
            self.battery_clock.start(context);
        } else {
            self.battery_clock.stop(context);
        }
    }

    fn home_rows(&self) -> Vec<SettingsRow> {
        let bluetooth = match self.bluetooth_state {
            RadioState::Unknown => "Checking…".to_owned(),
            RadioState::Unavailable => "Not available on this device".to_owned(),
            RadioState::Unsupported => "Unavailable".to_owned(),
            RadioState::Off => "Off".to_owned(),
            RadioState::On => {
                let connected = self
                    .devices
                    .iter()
                    .filter(|device| device.connected)
                    .count();
                format!("On · {connected} connected")
            }
        };
        let wifi = match (&self.wifi_busy, self.wifi_state, &self.connected_ssid) {
            (Some(WifiBusy::Joining { ssid, .. }), ..) => format!("Joining {ssid}…"),
            (_, RadioState::Unknown, _) => "Checking…".to_owned(),
            (_, RadioState::Unavailable, _) => "Not available on this device".to_owned(),
            (_, RadioState::Unsupported, _) => "Not available in this version of Cobalt".to_owned(),
            (_, RadioState::On, Some(ssid)) => format!("Connected to {ssid}"),
            (_, RadioState::On, None) => "On · Not connected".to_owned(),
            (_, RadioState::Off, _) => "Off".to_owned(),
        };
        // Each row is measured as the longest line it can show, so a summary
        // that grows or shrinks never moves a row to another page.
        //
        // About lives in the title bar to keep Storage on the first page.
        let mut rows = vec![
            SettingsRow::new(Some("Connections"), WIFI, "Wi-Fi", wifi, Glyph::Wifi)
                .measured_as("Not available in this version of Cobalt"),
            SettingsRow::new(
                Some("Connections"),
                BLUETOOTH,
                "Bluetooth",
                bluetooth,
                Glyph::Bluetooth,
            )
            .measured_as("Not available in this version of Cobalt"),
            // The longest thing this row says, longer than any level with
            // any warmth after it.
            SettingsRow::new(
                Some("Reader"),
                LIGHT,
                "Display & light",
                self.light_summary(),
                Glyph::Light,
            )
            .measured_as(LIGHT_ROW_WIDEST),
            SettingsRow::new(
                Some("Reader"),
                BATTERY,
                POWER_AND_BATTERY,
                self.battery_summary(),
                Glyph::Battery,
            )
            .measured_as("100% · Not charging"),
            SettingsRow::new(
                Some("System"),
                UPDATE,
                "Software update",
                self.update_summary(),
                Glyph::Download,
            )
            .measured_as("Stable · Automatic updates for Cobalt and apps"),
            SettingsRow::new(
                Some("System"),
                storage::OPEN,
                "Storage",
                self.storage.summary(),
                Glyph::Folder,
            ),
            SettingsRow::new(
                Some("System"),
                LEAVE,
                "Return to the Kobo reader",
                "",
                Glyph::Reader,
            ),
        ];
        // After Battery & sleep, once the runtime has said it keeps a zone.
        if self.time_zone != ZoneChoice::Unread {
            let chosen = self.time_zone.city();
            rows.insert(
                4,
                SettingsRow::new(
                    Some("Reader"),
                    TIME_ZONE,
                    "Time zone",
                    chosen.map_or("Not set", |zone| zone.city),
                    Glyph::Clock,
                )
                .measured_as("Ho Chi Minh City"),
            );
        }
        rows
    }

    /// The cities of one region, by name, each with the action that picks
    /// it.
    fn region_cities(region: usize) -> Vec<(String, &'static str)> {
        ZONES
            .iter()
            .enumerate()
            .filter(|(_, zone)| kobo_policy::zones::region_of(zone) == region)
            .map(|(index, zone)| (format!("zone-{index}"), zone.city))
            .collect()
    }

    /// Where the chosen city sits in its region's list, if it is in this one.
    fn chosen_in(&self, region: usize) -> Option<usize> {
        let chosen = self.time_zone.city()?;
        ZONES
            .iter()
            .filter(|zone| kobo_policy::zones::region_of(zone) == region)
            .position(|zone| zone.id == chosen.id)
    }

    fn zone_pages(context: &Context, region: usize) -> u16 {
        let count = Self::region_cities(region).len();
        let pages = kobo_sdk::options_pages(count, &context.metrics(), false);
        u16::try_from(pages).unwrap_or(u16::MAX)
    }

    /// The way in: the network's suggestion while nothing is chosen, then
    /// the regions, the chosen city named under its own.
    fn time_zones(&self) -> Screen {
        let mut screen = ScreenBuilder::new("settings-time-zone")
            .top_bar("Time zone")
            .owns_back(true);
        if let Some(trouble) = &self.zone_trouble {
            screen = screen.banner(BannerLevel::Error, trouble.clone());
        }
        if let (ZoneChoice::Unset, Some(suggested)) = (self.time_zone, self.suggested) {
            screen = screen
                .section("Suggested")
                .rows([(SUGGESTED_ZONE, suggested.city, "", Glyph::Clock)])
                .section("All cities");
        }
        let chosen = self.time_zone.city();
        screen
            .rows(REGIONS.iter().enumerate().map(|(region, name)| {
                let here = chosen
                    .filter(|zone| kobo_policy::zones::region_of(zone) == region)
                    .map_or("", |zone| zone.city);
                (format!("zone-region-{region}"), *name, here, Glyph::Globe)
            }))
            .build()
    }

    /// One region's cities. Only the cities: a city is what the owner
    /// knows, and the rule behind it is the runtime's business.
    fn region_screen(&self, context: &Context, region: usize) -> Screen {
        let mut screen = ScreenBuilder::new("settings-time-zone-cities")
            .top_bar(REGIONS.get(region).copied().unwrap_or("Time zone"))
            .owns_back(true);
        if let Some(trouble) = &self.zone_trouble {
            screen = screen.banner(BannerLevel::Error, trouble.clone());
        }
        let page = self
            .zone_page
            .min(Self::zone_pages(context, region).saturating_sub(1));
        let cities = Self::region_cities(region);
        let mut screen = screen.option_list(
            "",
            page,
            ZONE_PREVIOUS,
            ZONE_NEXT,
            cities.iter().map(|(name, city)| (name.as_str(), *city, "")),
        );
        if let Some(index) = self.chosen_in(region) {
            screen = screen.chosen(index);
        }
        screen.build()
    }

    /// Opens the way in, and asks the network for a suggestion if there is
    /// no choice to show.
    fn open_time_zones(&mut self, context: &mut Context) {
        self.view = View::TimeZone;
        self.zone_trouble = None;
        if self.time_zone == ZoneChoice::Unset && !self.suggestion_asked {
            self.suggestion_asked = true;
            self.suggestion_task = context.spawn(Task::Fetch {
                url: ZONE_LOOKUP.to_owned(),
                offset: 0,
                max_bytes: ZONE_LOOKUP_BYTES,
                credential: None,
                headers: Vec::new(),
            });
        }
        self.show(context);
    }

    /// Opens a region on the page that holds the chosen city.
    fn open_region(&mut self, context: &mut Context, region: usize) {
        self.view = View::TimeZoneCities(region);
        self.zone_trouble = None;
        let per_page = kobo_sdk::options_per_page(&context.metrics(), false).max(1);
        self.zone_page = self
            .chosen_in(region)
            .and_then(|index| u16::try_from(index / per_page).ok())
            .unwrap_or(0);
        self.show(context);
    }

    /// The time zone screens' own taps. Returns whether `action` was one.
    fn time_zone_action(&mut self, context: &mut Context, action: ActionId) -> bool {
        if action == action_id(TIME_ZONE) {
            self.open_time_zones(context);
            return true;
        }
        if action == ActionId::BACK {
            if let View::TimeZoneCities(_) = self.view {
                self.view = View::TimeZone;
                self.zone_trouble = None;
                self.show(context);
                return true;
            }
            return false;
        }
        let picked = match self.view {
            View::TimeZone => {
                if let Some(region) = (0..REGIONS.len())
                    .find(|region| action == action_id(&format!("zone-region-{region}")))
                {
                    self.open_region(context, region);
                    return true;
                }
                self.suggested
                    .filter(|_| action == action_id(SUGGESTED_ZONE))
            }
            View::TimeZoneCities(region) => {
                if action == action_id(ZONE_PREVIOUS) || action == action_id(ZONE_NEXT) {
                    let last = Self::zone_pages(context, region).saturating_sub(1);
                    self.zone_page = if action == action_id(ZONE_NEXT) {
                        self.zone_page.saturating_add(1).min(last)
                    } else {
                        self.zone_page.saturating_sub(1)
                    };
                    self.show(context);
                    return true;
                }
                ZONES
                    .iter()
                    .enumerate()
                    .find(|(index, _)| action == action_id(&format!("zone-{index}")))
                    .map(|(_, zone)| zone)
            }
            _ => return false,
        };
        let Some(picked) = picked else {
            return false;
        };
        self.zone_trouble = None;
        context.device().set_time_zone(picked.id);
        true
    }

    /// What the runtime said about the zone, read or just kept.
    ///
    /// A runtime that keeps no zone refuses the reading, and the row stays
    /// away. One that would not keep a city says so over the list.
    fn took_time_zone(&mut self, request: &DeviceRequest, result: DeviceResult) {
        let setting = matches!(request, DeviceRequest::SetTimeZone { .. });
        match result {
            DeviceResult::TimeZone { zone, .. } => {
                self.time_zone = zone
                    .as_deref()
                    .and_then(kobo_policy::zones::find)
                    .map_or(ZoneChoice::Unset, ZoneChoice::City);
                if setting && matches!(self.view, View::TimeZone | View::TimeZoneCities(_)) {
                    self.view = View::Home;
                }
            }
            _ if setting => {
                self.zone_trouble =
                    Some("That time zone could not be saved. Try again.".to_owned());
            }
            _ => {}
        }
    }

    /// The network's answer: a zone name, which is a suggestion only if it
    /// names a city on the list.
    fn took_suggestion(&mut self, bytes: &[u8]) {
        self.suggested = std::str::from_utf8(bytes)
            .ok()
            .and_then(kobo_policy::zones::find);
    }

    /// The home rows of each page.
    ///
    /// The list is laid out a page at a time by what fits, and that alone
    /// once left About by itself overleaf: six rows fitted a six inch panel,
    /// a seventh did not, and the page turn fell inside the last group. A
    /// group cut in two by a turn is moved whole to the later page when it
    /// fits there and leaves something behind, so the two rows about Cobalt
    /// itself travel together and the first page ends at the end of a group.
    /// The home rows, page by page. One page on every panel held upright at
    /// the default text size or smaller, which a test holds it to. Larger
    /// text and a panel held sideways still turn to a second page rather
    /// than cut the rows' states short.
    fn home_pages(&self, context: &Context) -> Vec<Vec<usize>> {
        let rows = self.home_rows();
        // A short trailing value sits on the label's baseline. Measure the
        // complete page before reserving space for a pager it may never need.
        if context.metrics().text_scale.percent() <= 100
            && context.metrics().height > context.metrics().width
        {
            let indices = (0..rows.len()).collect::<Vec<_>>();
            // Without the names of the groups before a second page: what is
            // overleaf is found by few, and the way out is the last row.
            for groups in [true, false] {
                let page = self.home_list(context, &rows, &indices, groups).build();
                if !page
                    .diagnostics(&context.metrics(), &kobo_sdk::Chrome::measuring(true))
                    .has_errors()
                {
                    return vec![indices];
                }
            }
        }
        let measured: Vec<_> = rows
            .iter()
            .map(|row| (None, row.title.as_str(), row.measure.as_str()))
            .collect();
        let around = ScreenBuilder::new("settings")
            .top_bar("Settings")
            .places(Place::Settings)
            .build();
        context.paginate_rows_in_sections_under(
            &measured,
            true,
            kobo_sdk::Position::AtTheFoot,
            &around,
        )
    }

    fn home_for(&self, context: &Context) -> Screen {
        let rows = self.home_rows();
        let pages = self.home_pages(context);
        let page = self.home_page.min(pages.len().saturating_sub(1));
        let grouped = self.home_list(context, &rows, &pages[page], true);
        let screen = page_controls(grouped, page, pages.len()).build();
        if !screen
            .diagnostics(&context.metrics(), &kobo_sdk::Chrome::measuring(true))
            .has_errors()
        {
            return screen;
        }
        let compact = self.home_list(context, &rows, &pages[page], false);
        page_controls(compact, page, pages.len()).build()
    }

    fn home_list(
        &self,
        context: &Context,
        rows: &[SettingsRow],
        indices: &[usize],
        groups: bool,
    ) -> ScreenBuilder {
        let mut screen = ScreenBuilder::new("settings")
            .top_bar("Settings")
            .top_bar_action(ABOUT, "About")
            .places(Place::Settings);
        let mut pending = indices;
        while let Some(&first) = pending.first() {
            let group = rows[first].section;
            let count = if groups {
                pending
                    .iter()
                    .take_while(|&&i| rows[i].section == group)
                    .count()
            } else {
                pending.len()
            };
            let (indices, rest) = pending.split_at(count);
            pending = rest;
            if let Some(title) = group.filter(|_| groups) {
                screen = screen.section(title);
            }
            screen = screen.rows_with_trailing(indices.iter().map(|&index| {
                let (action, title, summary, lead) = rows[index].as_row();
                let value = match action {
                    LIGHT => self.light_summary(),
                    BATTERY => self.battery_summary(),
                    BLUETOOTH
                        if self.bluetooth_state == RadioState::On
                            && !self.devices.iter().any(|d| d.connected) =>
                    {
                        "On".to_owned()
                    }
                    UPDATE
                        if matches!(self.update, UpdateFlow::Idle)
                            && self.update_channel.is_some() =>
                    {
                        self.update_channel
                            .map(channel_name)
                            .unwrap_or_default()
                            .to_owned()
                    }
                    WIFI if self.wifi_busy.is_none() && self.wifi_state == RadioState::On => self
                        .connected_ssid
                        .clone()
                        .unwrap_or_else(|| "Not connected".into()),
                    _ => summary.to_owned(),
                };
                let label = title;
                if context.metrics().text_scale.percent() > 100 || value.chars().count() > 25 {
                    (action, label, value, lead, String::new())
                } else {
                    (action, label, String::new(), lead, value)
                }
            }));
        }
        screen
    }

    #[cfg(test)]
    fn home(&self) -> Screen {
        self.home_for(&Context::default())
    }

    /// One line for the home row: where the update journey stands, or an
    /// invitation to start it.
    fn update_summary(&self) -> String {
        match &self.update {
            // The installed version is on the update page itself, so before
            // a check this row says how updates arrive.
            UpdateFlow::Idle => self
                .update_options_summary()
                .unwrap_or_else(|| "Not checked yet".to_owned()),
            UpdateFlow::Checking { .. }
            | UpdateFlow::Manifest { .. }
            | UpdateFlow::ManifestSignature { .. }
            | UpdateFlow::Describing { .. } => "Checking".to_owned(),
            UpdateFlow::UpToDate { .. } => "Up to date".to_owned(),
            UpdateFlow::Ahead { .. } => "Newer than this channel".to_owned(),
            UpdateFlow::Ready { version, .. } => format!("{version} available"),
            UpdateFlow::Installing { .. } => "Installing".to_owned(),
            UpdateFlow::Installed { version } => format!("{version} ready"),
            UpdateFlow::Offline => "Not on Wi-Fi".to_owned(),
            UpdateFlow::Failed(_) => "Update failed".to_owned(),
        }
    }

    /// Keep as many whole release notes as fit above Install. If even the
    /// first would crowd out the button, use the short version summary.
    fn update_for(&self, context: &Context) -> Screen {
        let metrics = context.metrics();
        let written = match &self.update {
            UpdateFlow::Ready { notes, .. } => notes.len(),
            _ => 0,
        };
        (1..=written)
            .rev()
            .map(|shown| self.update_shaped(shown))
            .find(|screen| {
                !screen
                    .diagnostics(&metrics, &kobo_sdk::Chrome::measuring(true))
                    .has_errors()
            })
            .unwrap_or_else(|| self.update_shaped(0))
    }

    #[cfg(test)]
    fn update(&self) -> Screen {
        self.update_for(&Context::default())
    }

    /// The update screen with the first `shown` of a ready release's
    /// changes, and none of the rest.
    fn update_shaped(&self, shown: usize) -> Screen {
        let mut screen = ScreenBuilder::new("settings-update")
            .top_bar("Software update")
            .owns_back(true);
        // A standing choice the runtime would not read or keep is said here
        // too, but it is not a failed check: the check stays on offer, and
        // the banner goes as soon as a later choice is kept.
        if let (Some(trouble), false) = (
            &self.choice_trouble,
            matches!(self.update, UpdateFlow::Failed(_)),
        ) {
            screen = screen.banner(BannerLevel::Error, trouble.clone());
            if self.auto_update.is_none() || self.update_channel.is_none() {
                screen = screen.banner_action(RESCAN, "Read again");
            }
        }
        // A short status occupies the space above its actions. Only release
        // notes need a reading column, with Install below the final change.
        let (action, label) = match &self.update {
            UpdateFlow::Idle => {
                screen = screen.splash(
                    Some(Glyph::Download),
                    format!("Cobalt {VERSION}"),
                    "Installed on this reader",
                );
                (CHECK, "Check now")
            }
            UpdateFlow::Checking { .. }
            | UpdateFlow::Manifest { .. }
            | UpdateFlow::ManifestSignature { .. }
            | UpdateFlow::Describing { .. } => {
                return screen
                    .splash(
                        Some(Glyph::Refresh),
                        "Checking for updates",
                        format!("Installed version · {VERSION}"),
                    )
                    .build();
            }
            UpdateFlow::UpToDate { latest } => {
                screen =
                    screen.splash(Some(Glyph::Check), "Up to date", format!("Cobalt {latest}"));
                (CHECK, "Check again")
            }
            UpdateFlow::Ahead { latest } => {
                screen = screen.splash(
                    Some(Glyph::Check),
                    format!("Cobalt {VERSION}"),
                    format!("Newer than {latest} on this channel"),
                );
                (CHECK, "Check again")
            }
            UpdateFlow::Ready { version, notes, .. } => {
                let notes = &notes[..shown.min(notes.len())];
                screen = if notes.is_empty() {
                    screen.splash(
                        Some(Glyph::Download),
                        format!("Cobalt {version} available"),
                        format!("Cobalt verifies the download and keeps {VERSION} for recovery."),
                    )
                } else {
                    let header = screen
                            .heading_at_level(2, format!("Cobalt {version} is available."))
                            .secondary(format!("Installed version · {VERSION}"))
                            .text("Cobalt verifies the download and keeps your current version for recovery.");
                    changes(header, version, notes).fill()
                };
                return screen.primary_button(INSTALL, "Install update").build();
            }
            UpdateFlow::Installing { version } => {
                return screen
                    .splash(
                        Some(Glyph::Download),
                        format!("Installing Cobalt {version}"),
                        "Keep the reader awake until the update is ready.",
                    )
                    .build();
            }
            // The staged release only takes over at the next start.
            UpdateFlow::Installed { version } => {
                let instructions = format!(
                    "Restart Cobalt, then reopen it from the menu to switch from {VERSION} to {version}."
                );
                return screen
                    .splash(Some(Glyph::Check), "Update ready", instructions)
                    .primary_button(CLOSE, "Restart Cobalt")
                    .build();
            }
            UpdateFlow::Offline => {
                screen = screen.top_bar_action(CHECK, "Check again").splash(
                    Some(Glyph::Wifi),
                    "Wi-Fi required",
                    "This reader is not on Wi-Fi. Join a network, then check again.",
                );
                (JOIN_WIFI, "Join Wi-Fi")
            }
            UpdateFlow::Failed(reason) => {
                screen = screen.splash(Some(Glyph::Refresh), "Update failed", reason.clone());
                (CHECK, "Try again")
            }
        };
        // Only offer the settings once the runtime has supplied both choices.
        if let Some(summary) = self.update_options_summary() {
            screen = screen.rows([(UPDATE_OPTIONS, "Update options", summary, Glyph::Settings)]);
        }
        screen.primary_button(action, label).build()
    }

    /// One line for the row that opens the standing choices: the channel,
    /// and what updates without being asked.
    fn update_options_summary(&self) -> Option<String> {
        let (Some((cobalt, apps)), Some(channel)) = (self.auto_update, self.update_channel) else {
            return None;
        };
        let automatic = match (cobalt, apps) {
            (true, true) => "Automatic updates for Cobalt and apps",
            (true, false) => "Cobalt updates automatically",
            (false, true) => "Apps update automatically",
            (false, false) => "Updates only when you ask",
        };
        Some(format!("{} · {automatic}", channel_name(channel)))
    }

    /// The standing choices on a screen of their own.
    ///
    /// They shared the update screen until they became runtime controls,
    /// and with the release status, a banner and its action above them the
    /// screen ran off the foot of the panel at the default size held
    /// sideways, and at the largest size either way.
    ///
    /// The sentence under the channels and the line under each channel say
    /// nothing the confirmation does not say again, so where the panel
    /// cannot hold them at this size they go, the sentence first, rather
    /// than a switch going under the foot of the panel.
    fn update_options_for(&self, context: &Context) -> Screen {
        let metrics = context.metrics();
        // Each step gives up one more thing, least needed first: the
        // switches' own lines, which restate what the switch shows; the
        // heading over the switches, whose names already say what they are;
        // the sentence that warns about Beta; the channels' lines; and last
        // the channels' heading, only where a refusal over the choices would
        // otherwise push a switch off a panel held sideways.
        let mut screen = self.update_options_shaped(0);
        for given_up in 0..=5 {
            screen = self.update_options_shaped(given_up);
            if !screen
                .diagnostics(&metrics, &kobo_sdk::Chrome::measuring(true))
                .has_errors()
            {
                break;
            }
        }
        screen
    }

    #[cfg(test)]
    fn update_options(&self) -> Screen {
        self.update_options_for(&Context::default())
    }

    /// The update options with the first `given_up` of the things
    /// [`Self::update_options_for`] can do without left out.
    fn update_options_shaped(&self, given_up: usize) -> Screen {
        let switch_lines = given_up < 1;
        let switches_header = given_up < 2;
        let explain = given_up < 3;
        let summaries = given_up < 4;
        let channel_header = given_up < 5;
        let mut screen = ScreenBuilder::new("settings-update-options")
            .top_bar("Update options")
            .owns_back(true);
        if let Some(trouble) = &self.choice_trouble {
            screen = screen.banner(BannerLevel::Error, trouble.clone());
        }
        let (Some((cobalt, apps)), Some(channel)) = (self.auto_update, self.update_channel) else {
            return screen
                .splash(Some(Glyph::Settings), "Loading update options.", "")
                .build();
        };
        let summary = |words: &'static str| if summaries { words } else { "" };
        // Headed like every other group of choices in Settings. The list's
        // own prompt is drawn as body text, which read as a stray sentence.
        if channel_header {
            screen = screen.section("Update channel");
        }
        screen = screen
            .option_list(
                "",
                0,
                CHANNEL_PREVIOUS,
                CHANNEL_NEXT,
                [
                    (CHANNEL_STABLE, "Stable", summary("Tested versions")),
                    (CHANNEL_BETA, "Beta", summary("New versions sooner")),
                ],
            )
            .chosen(match channel {
                UpdateChannel::Stable => 0,
                UpdateChannel::Beta => 1,
            });
        if explain {
            screen =
                screen.secondary("Beta may have bugs. Switching back keeps your apps and data.");
        }
        // Each switch's line says what happens now with it as it is, as the
        // Wi-Fi and Bluetooth switches do. They are the first thing to go
        // where the panel cannot hold everything.
        let (cobalt_now, apps_now) = if switch_lines {
            auto_update_summaries(cobalt, apps)
        } else {
            ("", "")
        };
        if switches_header {
            screen = screen.section("Automatic updates");
        }
        screen
            .toggle(
                AUTO_COBALT,
                "Update Cobalt automatically",
                cobalt_now,
                cobalt,
            )
            .toggle(AUTO_APPS, "Update apps automatically", apps_now, apps)
            .build()
    }

    #[cfg(test)]
    fn update_channel_confirmation(&self) -> Screen {
        self.update_channel_confirmation_for(&Context::default())
    }

    /// The confirmation, with its two answers stacked where the panel has
    /// the height for them and side by side where it does not, which is a
    /// panel held sideways at the largest sizes.
    fn update_channel_confirmation_for(&self, context: &Context) -> Screen {
        let stacked = self.update_channel_confirmation_shaped(false);
        if stacked
            .diagnostics(&context.metrics(), &kobo_sdk::Chrome::measuring(true))
            .has_errors()
        {
            self.update_channel_confirmation_shaped(true)
        } else {
            stacked
        }
    }

    fn update_channel_confirmation_shaped(&self, side_by_side: bool) -> Screen {
        let current = self.update_channel.unwrap_or_default();
        let chosen = opposite_channel(current);
        let explanation = match chosen {
            UpdateChannel::Beta => {
                "Cobalt and its Store will offer Beta versions, which come sooner and may have more problems. Your apps, their data and your saved keys are kept."
            }
            UpdateChannel::Stable => {
                "Cobalt and its Store will offer Stable versions from now on. Nothing is downgraded, and your apps, their data and your saved keys are kept."
            }
        };
        let confirm = format!("Use {} updates", channel_name(chosen));
        let screen = ScreenBuilder::new("settings-update-channel-confirm")
            .top_bar("Confirm update channel")
            .owns_back(true)
            .facts([
                ("Installed", format!("Cobalt {VERSION}")),
                ("Current channel", channel_name(current).to_owned()),
                ("New channel", channel_name(chosen).to_owned()),
            ])
            .text(explanation)
            .fill();
        if side_by_side {
            return screen
                .band(
                    BandAlign::Top,
                    [
                        (
                            SlotWidth::Fill,
                            Box::new(move |slot: ScreenBuilder| {
                                slot.primary_button(CONFIRM_CHANNEL, confirm)
                            })
                                as Box<dyn FnOnce(ScreenBuilder) -> ScreenBuilder>,
                        ),
                        (
                            SlotWidth::Fill,
                            Box::new(|slot: ScreenBuilder| {
                                slot.outlined_button(CANCEL_CHANNEL, "Cancel")
                            }),
                        ),
                    ],
                )
                .build();
        }
        screen
            .primary_button(CONFIRM_CHANNEL, confirm)
            .outlined_button(CANCEL_CHANNEL, "Cancel")
            .build()
    }

    fn bluetooth_prefix(&self) -> ScreenBuilder {
        let summary = match (self.bluetooth_switching, self.bluetooth_state) {
            (Some(true), _) => "Turning on. This can take up to a minute.".to_owned(),
            (Some(false), _) => "Turning off…".to_owned(),
            (None, RadioState::Unknown) => "Checking…".to_owned(),
            (None, RadioState::On) => match self
                .devices
                .iter()
                .filter(|device| device.connected)
                .count()
            {
                0 => "Nothing connected".to_owned(),
                connected => format!("{connected} connected"),
            },
            // Already used since the reader was turned on, so it will not
            // start again until a restart; said before the owner waits on it.
            (None, RadioState::Off) if self.restart_on_exit => {
                "Restart the reader to turn it on again".to_owned()
            }
            _ => "Turn on to find devices".to_owned(),
        };
        // The switch moves on the tap, so the press is answered at once even
        // when the radio takes half a minute to come up.
        let on = self
            .bluetooth_switching
            .unwrap_or_else(|| self.bluetooth_state.enabled());
        let mut screen = ScreenBuilder::new("settings-bluetooth")
            .top_bar("Bluetooth")
            .owns_back(true)
            .toggle(TOGGLE, "Bluetooth", summary, on);
        if let Some(trouble) = self.banner_for(Topic::Bluetooth) {
            screen = screen.banner(BannerLevel::Error, trouble);
        } else if self.restart_on_exit {
            screen = screen.banner(
                BannerLevel::Info,
                "After Bluetooth use, returning to the Kobo reader requires a restart.",
            );
        }
        screen
    }

    fn bluetooth_rows(&self, context: &Context) -> Vec<SettingsRow> {
        self.devices
            .iter()
            .map(|device| {
                SettingsRow::new(
                    None,
                    bluetooth_action(&device.address),
                    context.clamped_row(&device.name, 2, true),
                    if let Some((_, words)) = self
                        .bluetooth_busy
                        .as_ref()
                        .filter(|(address, _)| *address == device.address)
                    {
                        words
                    } else if device.connected {
                        "Connected · Tap to disconnect"
                    } else if device.paired {
                        "Paired · Tap to connect"
                    } else {
                        "Available · Tap to pair"
                    },
                    if device.connected {
                        Glyph::Check
                    } else {
                        Glyph::Circle
                    },
                )
            })
            .collect()
    }

    fn bluetooth_pages(&self, context: &Context) -> Vec<Vec<usize>> {
        list_pages(
            context,
            &self.bluetooth_rows(context),
            true,
            self.bluetooth_prefix().section("Devices"),
        )
    }

    fn bluetooth_for(&self, context: &Context) -> Screen {
        if matches!(
            self.bluetooth_state,
            RadioState::Unavailable | RadioState::Unsupported
        ) {
            return ScreenBuilder::new("settings-bluetooth")
                .top_bar("Bluetooth")
                .owns_back(true)
                .splash(
                    Some(Glyph::Bluetooth),
                    "Bluetooth unavailable",
                    if self.bluetooth_state == RadioState::Unavailable {
                        "This reader has no Bluetooth."
                    } else {
                        "This version of Cobalt cannot use Bluetooth on this reader."
                    },
                )
                .build();
        }
        let mut screen = self.bluetooth_prefix();
        if self.bluetooth_state.enabled() {
            if self.devices.is_empty() {
                screen = screen.splash(
                    Some(Glyph::Bluetooth),
                    "No devices found",
                    "Put headphones or a keyboard in pairing mode, then rescan.",
                );
            } else {
                let rows = self.bluetooth_rows(context);
                let pages = self.bluetooth_pages(context);
                let page = self.bluetooth_page.min(pages.len().saturating_sub(1));
                screen = screen
                    .section("Devices")
                    .rows(pages[page].iter().map(|&index| rows[index].as_row()));
                screen = page_controls(screen, page, pages.len());
            }
            screen = screen.top_bar_action(RESCAN, "Rescan").top_bar_glyph(
                RESCAN,
                "Rescan",
                Glyph::Refresh,
            );
        }
        screen.build()
    }

    #[cfg(test)]
    fn bluetooth(&self) -> Screen {
        self.bluetooth_for(&Context::default())
    }

    fn wifi_prefix(&self) -> ScreenBuilder {
        // The network joined is said under the switch, where the "Connected"
        // fact under the heading used to be. Its row in the list below has
        // the whole name if a long one is cut short here.
        let summary = match (&self.wifi_busy, self.wifi_state, &self.connected_ssid) {
            (Some(WifiBusy::Switching(true)), ..) => "Turning on…".to_owned(),
            (Some(WifiBusy::Switching(false)), ..) => "Turning off…".to_owned(),
            (Some(WifiBusy::Joining { ssid, .. }), ..) => format!("Joining {ssid}…"),
            (Some(WifiBusy::Disconnecting(ssid)), ..) => format!("Disconnecting from {ssid}…"),
            (None, RadioState::Unknown, _) => "Checking…".to_owned(),
            (None, RadioState::On, Some(ssid)) => format!("Connected to {ssid}"),
            (None, RadioState::On, None) => "Not connected".to_owned(),
            _ => "Turn on to see networks".to_owned(),
        };
        let on = match self.wifi_busy {
            Some(WifiBusy::Switching(target)) => target,
            _ => self.wifi_state.enabled(),
        };
        let mut screen = ScreenBuilder::new("settings-wifi")
            .top_bar("Wi-Fi")
            .owns_back(true)
            .toggle(TOGGLE, "Wi-Fi", summary, on);
        if let Some(trouble) = self.banner_for(Topic::Wifi) {
            screen = screen.banner(BannerLevel::Error, trouble);
        } else if let Some((ssid, secured)) = &self.join_failed {
            screen = screen.banner(
                BannerLevel::Error,
                if *secured {
                    format!("Could not join {ssid}. Check the password, then try again.")
                } else {
                    format!("Could not join {ssid}. Move closer to it, then try again.")
                },
            );
        }
        if self.wifi_back != View::Transfer {
            screen = screen.top_bar_action(SEND_GUIDE, "Send & print");
        }
        // Under the Wi-Fi switch because it is the network the printer is
        // on, and above the list so it does not move as networks come and
        // go. It keeps its place with Wi-Fi off: the choice stands, and the
        // printer is back when the network is.
        if let Some(on) = self.printer {
            let summary = if self.printer_save == SleepSave::Refused {
                "Could not be saved"
            } else {
                PRINTER_SUMMARY
            };
            screen = screen.toggle(PRINTER, PRINTER_LABEL, summary, on);
        }
        screen
    }

    /// Turns the printer switch and keeps the new choice, the way the sleep
    /// switch does: it moves on the tap and goes back if the save is
    /// refused.
    fn flip_printer(&mut self, context: &mut Context) {
        let Some(on) = self.printer else {
            return;
        };
        if self.printer_save == SleepSave::Saving {
            return;
        }
        self.printer = Some(!on);
        self.printer_save = SleepSave::Saving;
        context.store().save(PRINTER, if on { "off" } else { "on" });
        self.show(context);
    }

    /// Whether the reader is on `ssid` now. Read from the radio's own
    /// answer rather than the list, which is only as fresh as the last scan.
    fn joined(&self, ssid: &str) -> bool {
        self.connected_ssid.as_deref() == Some(ssid)
    }

    fn wifi_rows(&self, context: &Context) -> Vec<SettingsRow> {
        self.networks
            .iter()
            .map(|network| {
                let security = if network.secured {
                    "Password"
                } else {
                    "No password"
                };
                let signal = signal_words(network.signal_dbm);
                let summary = match &self.wifi_busy {
                    Some(WifiBusy::Joining { ssid, .. }) if *ssid == network.ssid => {
                        "Joining…".to_owned()
                    }
                    Some(WifiBusy::Disconnecting(ssid)) if *ssid == network.ssid => {
                        "Disconnecting…".to_owned()
                    }
                    _ if self.joined(&network.ssid) => {
                        format!("Connected · {signal} · Tap to disconnect")
                    }
                    _ => format!("{security} · {signal}"),
                };
                SettingsRow::new(
                    None,
                    network_action(&network.ssid),
                    context.clamped_row(&network.ssid, 2, false),
                    summary,
                    Glyph::Wifi,
                )
            })
            .collect()
    }

    fn wifi_pages(&self, context: &Context) -> Vec<Vec<usize>> {
        list_pages(
            context,
            &self.wifi_rows(context),
            false,
            self.wifi_prefix().section("Networks"),
        )
    }

    fn wifi_for(&self, context: &Context) -> Screen {
        if matches!(
            self.wifi_state,
            RadioState::Unavailable | RadioState::Unsupported
        ) {
            return ScreenBuilder::new("settings-wifi")
                .top_bar("Wi-Fi")
                .owns_back(true)
                .splash(
                    Some(Glyph::Wifi),
                    "Wi-Fi unavailable",
                    if self.wifi_state == RadioState::Unavailable {
                        "This reader has no Wi-Fi."
                    } else {
                        "This version of Cobalt cannot use Wi-Fi on this reader."
                    },
                )
                .build();
        }
        let mut screen = self.wifi_prefix();
        if self.wifi_state.enabled() {
            if self.networks.is_empty() {
                screen = if self.scans_heard < 2 {
                    screen.splash(Some(Glyph::Wifi), "Looking for networks…", "")
                } else {
                    screen.splash(
                        Some(Glyph::Wifi),
                        "No networks found yet",
                        "Settings keeps looking while this page is open.",
                    )
                };
            } else {
                let rows = self.wifi_rows(context);
                let pages = self.wifi_pages(context);
                let page = self.wifi_page.min(pages.len().saturating_sub(1));
                screen = screen
                    .section("Networks")
                    .rows(pages[page].iter().map(|&index| rows[index].as_row()));
                screen = page_controls(screen, page, pages.len());
            }
        }
        screen.build()
    }

    #[cfg(test)]
    fn wifi(&self) -> Screen {
        self.wifi_for(&Context::default())
    }

    /// The password for a secured network, typed on keys this application
    /// draws.
    ///
    /// Not the runtime's text field: a secret typed there is saved by the
    /// runtime and never handed back, and `JoinWifi` needs the password
    /// itself. The runtime field has no mode that masks a secret and still
    /// returns it, so this one stays app-drawn until it does.
    ///
    /// The field is a secret field, so the runtime draws a dot per
    /// character. It is sent a mask of the same length rather than the
    /// password, so the password is in no frame the runtime keeps.
    fn wifi_password(&self) -> Screen {
        let typed = "x".repeat(self.password.text().chars().count());
        let network = self.selected_ssid.as_deref().unwrap_or("this network");
        let mut screen = ScreenBuilder::new("settings-wifi-password")
            .top_bar("Join Wi-Fi")
            .owns_back(true)
            .field(PASSWORD_FIELD, typed, "Type the network password")
            .field_label(format!("Password for {network}"))
            .field_hint("8 to 63 characters")
            .field_kind(FieldKind::Secret);
        if let Some(trouble) = self.banner_for(Topic::Wifi) {
            screen = screen.field_error(trouble);
        }
        screen.keyboard(&self.password, "Join").build()
    }

    /// The banner for one topic, and nothing when the trouble belongs to
    /// another row.
    fn banner_for(&self, topic: Topic) -> Option<String> {
        self.trouble
            .as_ref()
            .filter(|(owner, _)| *owner == topic)
            .map(|(_, message)| message.clone())
    }

    fn battery_summary(&self) -> String {
        let Some(detail) = &self.battery else {
            return "Reading".to_owned();
        };
        let charge = detail
            .percent
            .map_or_else(|| "Unknown".to_owned(), |percent| format!("{percent}%"));
        detail.status.as_ref().map_or(charge.clone(), |status| {
            if detail.percent.is_some() {
                format!("{charge} · {status}")
            } else {
                status.clone()
            }
        })
    }

    /// Keep the switch reachable even when a warning takes up the first lines.
    fn battery_for(&self, context: &Context) -> Screen {
        let screen = self.battery_shaped(false);
        if screen
            .diagnostics(&context.metrics(), &kobo_sdk::Chrome::measuring(true))
            .has_errors()
        {
            self.battery_shaped(true)
        } else {
            screen
        }
    }

    #[cfg(test)]
    fn battery(&self) -> Screen {
        self.battery_for(&Context::default())
    }

    fn battery_shaped(&self, compact: bool) -> Screen {
        let sleep_header = !compact;
        // No refresh mark in the bar. The gauge is read when this screen
        // opens and again whenever Settings comes back to the front, so a
        // mark that read it a third time only asked the owner to do the
        // reader's job. A reading that failed carries the way to read again
        // on its banner, where the failure is.
        let mut screen = ScreenBuilder::new("settings-battery")
            .top_bar(POWER_AND_BATTERY)
            .owns_back(true);
        let trouble = self.banner_for(Topic::Battery);
        if self.battery.is_none() && self.sleep_in_place.is_none() {
            return reading_status(
                screen,
                Glyph::Battery,
                "Checking the battery.",
                "Battery details unavailable",
                trouble,
            )
            .build();
        }
        if let Some(trouble) = &trouble {
            screen = screen
                .banner(BannerLevel::Error, trouble.clone())
                .banner_action(RESCAN, "Read again");
        }
        // Under a refusal nothing is being read, so the page does not say so.
        let Some(detail) = &self.battery else {
            if trouble.is_some() {
                return self.sleep_switch(screen, sleep_header).build();
            }
            return self
                .sleep_switch(screen.text("Checking the battery."), sleep_header)
                .build();
        };
        if let Some(percent) = detail.percent {
            screen = screen
                .section_with_value("Charge", format!("{percent}%"))
                .progress(percent);
        }
        let mut facts: Vec<(String, String)> = Vec::new();
        let mut fact = |name: &str, value: Option<String>| {
            if let Some(value) = value {
                facts.push((name.to_owned(), value));
            }
        };
        fact("Health", detail.health.clone());
        fact(
            "Capacity",
            detail
                .health_percent()
                .map(|percent| format!("{percent}% of new")),
        );
        fact("Chemistry", detail.technology.clone());
        fact("Temperature", detail.decidegrees.map(format_temperature));
        fact("Voltage", detail.microvolts.map(format_volts));
        fact("Current", detail.microamps.map(format_amps));
        fact("Charge held", detail.charge_now.map(format_charge));
        fact("Charge when full", detail.charge_full.map(format_charge));
        fact(
            "Charge when new",
            detail.charge_full_design.map(format_charge),
        );
        if !facts.is_empty() {
            if self.detail == Detail::Battery {
                return ScreenBuilder::new("settings-battery-details")
                    .top_bar("Battery details")
                    .owns_back(true)
                    .facts(facts)
                    .build();
            }
            screen = screen.top_bar_action("battery-details", "Details");
        }
        let mut summary = Vec::new();
        if let Some(status) = &detail.status {
            summary.push(("Status", status.clone()));
        }
        if let Some(minutes) = detail.minutes_remaining().filter(|_| !compact) {
            summary.push(("Time remaining", format_minutes(minutes)));
        }
        if summary.is_empty() && facts.is_empty() {
            screen = screen.text("This reader publishes nothing else about its battery.");
        } else if !summary.is_empty() {
            screen = screen.facts(summary);
        }
        self.sleep_switch(screen, sleep_header).build()
    }

    /// The sleep switch under a heading of its own, as the automatic-update
    /// switches have. Drawn whether or not the gauge answered, because the
    /// choice does not depend on it.
    fn sleep_switch(&self, mut screen: ScreenBuilder, header: bool) -> ScreenBuilder {
        let Some(on) = self.sleep_in_place else {
            return screen;
        };
        let summary = if self.sleep_save == SleepSave::Refused
            || self.sleep_after_save == SleepSave::Refused
        {
            "Could not be saved"
        } else {
            sleep_summary(on)
        };
        if header {
            screen = screen.section("Sleep");
        }
        screen = screen.toggle(SLEEP_IN_PLACE, "Stay in Cobalt when asleep", summary, on);
        // Only while sleeping in place: a reader that goes back to the Kobo
        // reader to sleep waits the hour leaving Cobalt deserves, and a
        // choice that changed nothing would mislead.
        // An application that keeps the reader awake does so either way.
        let Some(minutes) = self.sleep_after.filter(|_| on) else {
            return self.awake_apps.row(screen);
        };
        if header {
            screen = screen.section("Sleep after");
        }
        // A wait set some other way than these four fills no segment rather
        // than pretending to be the nearest.
        let chosen = SLEEP_AFTER_CHOICES
            .iter()
            .position(|(_, choice, _)| *choice == minutes)
            .unwrap_or(usize::MAX);
        screen = screen.segmented(
            chosen,
            SLEEP_AFTER_CHOICES.map(|(name, _, label)| (name, label)),
        );
        // Only while sleeping in place too: a reader that goes back to the
        // Kobo reader to sleep shows the Kobo reader's own picture.
        self.awake_apps.row(screen.rows([(
            SLEEP_PICTURE,
            "Sleep wallpaper",
            self.sleep_picture.summary(),
            RowLead::Icon(Glyph::Photo),
        )]))
    }

    /// Keeps a new wait before sleeping. The segment moves on the tap and
    /// goes back if the save is refused, as the switch above it does.
    fn choose_sleep_after(&mut self, context: &mut Context, minutes: u16) {
        if self.sleep_after.is_none()
            || self.sleep_after == Some(minutes)
            || self.sleep_after_save == SleepSave::Saving
        {
            return;
        }
        self.sleep_after_kept = self.sleep_after;
        self.sleep_after = Some(minutes);
        self.sleep_after_save = SleepSave::Saving;
        context.store().save(SLEEP_AFTER, minutes.to_string());
        self.show(context);
    }

    /// Turns the sleep switch and keeps the new choice. The switch moves on
    /// the tap, as the radio switches do, and goes back if the save is
    /// refused.
    fn flip_sleep_in_place(&mut self, context: &mut Context) {
        let Some(on) = self.sleep_in_place else {
            return;
        };
        if self.sleep_save == SleepSave::Saving {
            return;
        }
        let target = !on;
        self.sleep_in_place = Some(target);
        self.sleep_save = SleepSave::Saving;
        context
            .store()
            .save(SLEEP_IN_PLACE, if target { "on" } else { "off" });
        self.show(context);
    }

    /// One line for the home row: the level and the warmth, or why there
    /// is none.
    ///
    /// The warmth follows the level only where there is one to say: a reader
    /// whose warmth cannot be set gets the level alone, and so does a light
    /// that is off, which has no warmth to see.
    fn light_summary(&self) -> String {
        match self.light {
            LightState::Level(level) => match self.warmth {
                WarmthState::Level(warmth) if level > 0 => {
                    format!("{} · {}", light_words(level), warmth.summary())
                }
                _ => light_words(level),
            },
            LightState::Unsupported => "Not available in this version of Cobalt".to_owned(),
            // A reading that was refused is not still on its way.
            LightState::Unread if self.banner_for(Topic::Light).is_some() => {
                "Could not be read".to_owned()
            }
            LightState::Unread => "Reading".to_owned(),
        }
    }

    /// The front light: its brightness, its warmth, and how long what is
    /// set here will last.
    ///
    /// Two sections, each one control of the same shape, so the pair reads
    /// as a pair: minus and plus at the ends, the reading between them and
    /// its place on the scale under it. Plus is brighter on the first and
    /// warmer on the second.
    ///
    /// A control is drawn only from a reading the runtime has answered. A
    /// reader whose light the runtime cannot drive gets the sentence the
    /// Bluetooth page gives an unsupported radio. One whose brightness it
    /// can set and whose warmth it cannot keeps the first control and gets
    /// a sentence where the second would be. A reading that was refused
    /// gets its banner and the way to read again. None of them gets a
    /// control that would do nothing.
    ///
    /// The line about how long a setting lasts is said once, under the last
    /// control on the page, in words that are true of every control above
    /// it.
    ///
    /// Both sections fit one page at every text size on every panel. The
    /// one thing that can push the second off the foot is a banner over them
    /// at the largest sizes with the reader held sideways, and there the
    /// page turns between the two sections, never through the middle of
    /// one, and opens on the control that was last tapped.
    fn light_for(&self, context: &Context) -> Screen {
        let parts = self.light_parts(context);
        let part = parts[self.light_page.min(parts.len() - 1)];
        let screen = self.light_screen(part);
        if self.appearance.is_some()
            && self.detail != Detail::Appearance
            && screen
                .diagnostics(&context.metrics(), &kobo_sdk::Chrome::measuring(true))
                .has_errors()
        {
            return self.light_layout(part, true);
        }
        screen
    }

    #[cfg(test)]
    fn light(&self) -> Screen {
        self.light_for(&Context::default())
    }

    /// How many pages the light page takes.
    fn light_pages(&self, context: &Context) -> usize {
        self.light_parts(context).len()
    }

    /// Keep the two lamp controls together unless a larger font needs a second page.
    fn light_parts(&self, context: &Context) -> Vec<LightPart> {
        if self.detail == Detail::Appearance
            || !matches!(self.light, LightState::Level(_))
            || self.warmth == WarmthState::Unread
            || !self
                .light_screen(LightPart::Whole)
                .diagnostics(&context.metrics(), &kobo_sdk::Chrome::measuring(true))
                .has_errors()
        {
            vec![LightPart::Whole]
        } else {
            vec![LightPart::Brightness(2), LightPart::Warmth(2)]
        }
    }

    fn light_screen(&self, part: LightPart) -> Screen {
        self.light_layout(part, false)
    }

    fn light_layout(&self, part: LightPart, compact: bool) -> Screen {
        let mut screen = ScreenBuilder::new("settings-light")
            .top_bar("Display & light")
            .owns_back(true);
        if compact {
            screen = screen.top_bar_action("display-mode", "Appearance");
        } else if self.appearance.is_some() {
            screen = screen.tabs(
                usize::from(self.detail == Detail::Appearance),
                [
                    ("front-light", "Front light"),
                    ("display-mode", "Appearance"),
                ],
            );
            if self.detail == Detail::Appearance {
                return self.appearance_section(screen).build();
            }
        }
        let level = match self.light {
            LightState::Unsupported => {
                return screen
                    .splash(
                        Some(Glyph::Light),
                        "Front light unavailable",
                        "This version of Cobalt cannot set the light on this reader.",
                    )
                    .build();
            }
            LightState::Level(level) => Some(level),
            LightState::Unread => None,
        };
        let warmth_trouble = self.banner_for(Topic::Warmth);
        // A warmth that could not be read has no control either.
        let warmth_unread = self.warmth == WarmthState::Unread && warmth_trouble.is_some();
        let trouble = self.banner_for(Topic::Light).or(warmth_trouble);
        let Some(level) = level else {
            return reading_status(
                screen,
                Glyph::Light,
                "Checking the front light.",
                "Front light unavailable",
                trouble,
            )
            .build();
        };
        if let Some(trouble) = trouble {
            screen = screen.banner(BannerLevel::Error, trouble);
            if warmth_unread {
                screen = screen.banner_action(RESCAN, "Read again");
            }
        }
        let brightness = |screen: ScreenBuilder| {
            screen
                .section("Brightness")
                .stepper(
                    light_words(level),
                    DIMMER,
                    Glyph::Minus,
                    BRIGHTER,
                    Glyph::Plus,
                )
                .stepper_ends(level > 0, level < 100)
                .stepper_track(level)
        };
        // The second section: the control and the line that speaks for
        // both, or the sentence that stands where the control would be.
        let second = |screen: ScreenBuilder| match self.warmth {
            WarmthState::Level(warmth) => screen
                .section("Warmth")
                .stepper(warmth.words(), COOLER, Glyph::Minus, WARMER, Glyph::Plus)
                .stepper_ends(warmth.step > 0, warmth.step < warmth.last)
                .stepper_track(warmth.percent())
                .secondary(BOTH_LAST),
            WarmthState::Unsupported => screen.section("Warmth").text(WARMTH_UNSUPPORTED),
            // Not answered yet, or refused under the banner above.
            WarmthState::Unread => screen,
        };
        // The first section carries the line itself wherever the brightness
        // is the last control there is.
        let first = |screen: ScreenBuilder| {
            if matches!(self.warmth, WarmthState::Level(_)) {
                brightness(screen)
            } else {
                brightness(screen).secondary(BRIGHTNESS_LASTS)
            }
        };
        match part {
            // Room between the two, so each track reads as the foot of the
            // control above it and not as a second rule over the section
            // below. Only where a second section follows.
            LightPart::Whole if self.warmth != WarmthState::Unread => {
                second(first(screen).spacer(kobo_sdk::Space::Medium))
            }
            LightPart::Whole => first(screen),
            LightPart::Brightness(of) => page_controls(first(screen), 0, of),
            LightPart::Warmth(of) => page_controls(second(screen), 1, of),
        }
        .build()
    }

    /// The persistent page colours are independent of the two lamp settings.
    fn appearance_section(&self, screen: ScreenBuilder) -> ScreenBuilder {
        let Some(chosen) = self.appearance else {
            return screen;
        };
        let screen = screen.section("Page colours").segmented(
            chosen,
            APPEARANCE_CHOICES.map(|(name, _, label)| (name, label)),
        );
        if self.appearance_save == SleepSave::Refused {
            return screen.secondary("Could not be saved");
        }
        if chosen != APPEARANCE_AUTO {
            return screen.secondary(if chosen == 0 {
                "Black text on a white page."
            } else {
                "White text on a black page."
            });
        }
        match self.time_zone.city() {
            Some(zone) => {
                screen.secondary(format!("Dark from sunset to sunrise in {}.", zone.city))
            }
            None => screen.secondary(format!(
                "Dark from {}:00 to 0{}:00. Set a time zone to follow the sun.",
                kobo_policy::sun::EVENING_HOUR,
                kobo_policy::sun::MORNING_HOUR
            )),
        }
    }

    /// Keeps a new choice of light or dark. The segment moves on the tap and
    /// goes back if the save is refused, as the wait before sleeping does.
    fn choose_appearance(&mut self, context: &mut Context, choice: usize) {
        if self.appearance.is_none()
            || self.appearance == Some(choice)
            || self.appearance_save == SleepSave::Saving
        {
            return;
        }
        self.appearance_kept = self.appearance;
        self.appearance = Some(choice);
        self.appearance_save = SleepSave::Saving;
        context
            .store()
            .save(APPEARANCE, APPEARANCE_CHOICES[choice].1);
        self.show(context);
    }

    /// Reads both settings of the light, as its page does when it opens,
    /// when Settings comes back to the front and when a reading is asked
    /// for again.
    ///
    /// The warmth is not asked for again once the runtime has said it
    /// cannot set it on this reader: that answer does not change.
    fn read_light(&self, context: &mut Context) {
        context.store().load(APPEARANCE);
        context.device().read_frontlight();
        if self.warmth != WarmthState::Unsupported {
            context.device().read_warmth();
        }
    }

    /// Asks for the light one step up or down from where it stands.
    ///
    /// Nothing is drawn on the tap. The page shows the level the runtime
    /// answers, so a step the reader did not take is never shown as taken.
    ///
    /// A second tap can arrive before the first is answered, and stepping
    /// both from the level on the panel would ask for the same level twice.
    /// The second steps on from where the first was headed.
    ///
    /// The first step of a run is held back for one request. Until a warmth
    /// has been set, the runtime reads the top of the brightness range as a
    /// request for every lamp and moves the balance between them to get it,
    /// which on this page would be the Warmth reading jumping because the
    /// owner touched Brightness. So before the first step Settings sets the
    /// warmth to the value it just read. Nothing moves, the runtime now
    /// holds that warmth as chosen, and the step goes out when that is
    /// answered, whatever the answer. Once a run, and only with a warmth
    /// that has been read: a reader with none steps as it always has.
    fn step_light(&mut self, context: &mut Context, up: bool) {
        let LightState::Level(level) = self.light else {
            return;
        };
        let standing = self.light_step.map_or(level, |step| step.to);
        let to = if up {
            brighter(standing)
        } else {
            dimmer(standing)
        };
        if to == standing {
            return;
        }
        self.light_step = Some(LightStep {
            from: self.light_step.map_or(level, |step| step.from),
            to,
            answered: false,
        });
        // Should the answer put a banner up and split the page, it stays on
        // the control that was tapped.
        self.light_page = 0;
        if self.held_level.is_some() {
            // Still waiting on the warmth: the step that goes out is the
            // latest one asked for.
            self.held_level = Some(to);
            return;
        }
        match self.warmth {
            WarmthState::Level(warmth) if !self.warmth_set => {
                self.warmth_set = true;
                self.held_level = Some(to);
                context.device().set_warmth(warmth.percent());
            }
            _ => context.device().set_frontlight(to),
        }
    }

    /// Sends the brightness step that was waiting for the warmth to be
    /// kept, now that the runtime has answered. The step is taken whether
    /// the warmth was kept or not: a refusal is said over the page, and the
    /// owner still asked for the light to change.
    fn release_held_level(&mut self, context: &mut Context) {
        if let Some(level) = self.held_level.take() {
            context.device().set_frontlight(level);
        }
    }

    /// Takes a level the runtime answered, and checks a step against it.
    ///
    /// The answer to a set is followed by a reading, because the reading is
    /// the one that comes from the light itself. When that reading finds the
    /// light where it was before the tap, the step was not taken, and the
    /// page says so over a control that shows the level the light is at.
    fn took_light_level(&mut self, context: &mut Context, request: &DeviceRequest, level: u8) {
        self.light = LightState::Level(level.min(100));
        self.settled(Topic::Light);
        match request {
            DeviceRequest::SetFrontlight { .. } => {
                if let Some(step) = &mut self.light_step {
                    step.answered = true;
                }
                context.device().read_frontlight();
                // Keeping the warmth ahead of the first step can be
                // refused, and then the top of the brightness range still
                // moves it. The page shows the warmth the light is at. Not
                // while that refusal is on the page, though: this reading
                // would clear words the owner has had no time to read.
                if matches!(self.warmth, WarmthState::Level(_))
                    && self.banner_for(Topic::Warmth).is_none()
                {
                    context.device().read_warmth();
                }
            }
            DeviceRequest::ReadFrontlight => {
                if let Some(step) = self.light_step.filter(|step| step.answered) {
                    self.light_step = None;
                    if level == step.from {
                        self.fail(Topic::Light, LIGHT_DID_NOT_CHANGE);
                    }
                }
            }
            _ => {}
        }
    }

    /// Asks for the warmth one setting up or down from where it stands.
    ///
    /// As [`Self::step_light`]: nothing is drawn on the tap, and a second
    /// tap before the first is answered steps on from where the first was
    /// headed. One tap is one setting of the lamp, however many it has.
    fn step_warmth(&mut self, context: &mut Context, warmer: bool) {
        let WarmthState::Level(warmth) = self.warmth else {
            return;
        };
        let standing = self.warmth_step.map_or(warmth.step, |step| step.to);
        let to = if warmer {
            standing.saturating_add(1).min(warmth.last)
        } else {
            standing.saturating_sub(1)
        };
        if to == standing {
            return;
        }
        self.warmth_step = Some(LightStep {
            from: self.warmth_step.map_or(warmth.step, |step| step.from),
            to,
            answered: false,
        });
        // A warmth the owner chose is the one the runtime keeps, so there
        // is nothing for a later brightness step to keep first.
        self.warmth_set = true;
        self.light_page = 1;
        context.device().set_warmth(
            WarmthLevel {
                step: to,
                last: warmth.last,
            }
            .percent(),
        );
    }

    /// Takes a warmth the runtime answered, and checks a step against it,
    /// the way [`Self::took_light_level`] does for the brightness.
    fn took_warmth(
        &mut self,
        context: &mut Context,
        request: &DeviceRequest,
        percent: u8,
        steps: u8,
    ) {
        let warmth = WarmthLevel::new(percent, steps);
        self.warmth = WarmthState::Level(warmth);
        self.settled(Topic::Warmth);
        match request {
            DeviceRequest::SetWarmth { .. } => {
                if let Some(step) = &mut self.warmth_step {
                    step.answered = true;
                }
                context.device().read_warmth();
            }
            DeviceRequest::ReadWarmth => {
                if let Some(step) = self.warmth_step.filter(|step| step.answered) {
                    self.warmth_step = None;
                    if warmth.step == step.from {
                        self.fail(Topic::Warmth, WARMTH_DID_NOT_CHANGE);
                    }
                }
            }
            _ => {}
        }
    }

    #[cfg(test)]
    fn about(&self) -> Screen {
        self.about_for(&Context::default())
    }

    /// The parts of the About page, in reading order, each kept whole on
    /// whichever page it lands: the reader itself, how a computer finds it,
    /// and the details support asks for. Empty until the runtime has said
    /// who this reader is.
    fn about_parts(&self) -> Vec<AboutPart> {
        let Some(identity) = &self.identity else {
            return Vec::new();
        };
        let mut facts: Vec<(String, String)> = vec![
            ("Model".to_owned(), identity.model.clone()),
            ("Cobalt".to_owned(), identity.runtime_version.clone()),
        ];
        if !identity.firmware.is_empty() {
            facts.push(("Kobo software".to_owned(), identity.firmware.clone()));
        }
        if let Some(address) = &self.address {
            facts.push(("Wi-Fi address".to_owned(), address.clone()));
        }
        // The runtime's own name for the hardware profile is left off. It
        // is a developer's identifier ("SIMULATOR:clara-bw-391" in the
        // simulator) that says nothing the model and device code do not.
        let mut support: Vec<(String, String)> = vec![(
            "Screen".to_owned(),
            format!(
                "{} × {} pixels",
                identity.panel_width, identity.panel_height
            ),
        )];
        if identity.device_code != 0 {
            support.push(("Device code".to_owned(), identity.device_code.to_string()));
        }
        if !identity.kernel.is_empty() {
            support.push(("Kernel".to_owned(), identity.kernel.clone()));
        }
        let computer = if self.address.is_some() {
            "Open Cobalt on a computer on the same Wi-Fi network."
        } else {
            "Connect this reader to your computer by USB to set it up."
        };
        let mut parts = vec![
            AboutPart::Facts("This reader", facts),
            AboutPart::Text("From your computer", computer),
            AboutPart::Facts("For support", support),
        ];
        // Last, under everything an owner comes to this page to read: it is
        // a switch almost nobody turns.
        if let Some(on) = self.live {
            parts.push(AboutPart::Live(on));
        }
        if let Some(on) = self.developer_mode {
            let summary = if self.developer_step == DeveloperStep::Refused {
                "Could not be saved"
            } else if on {
                "On. A computer signed in over SSH can tap and read this screen."
            } else {
                "Lets a computer drive this reader over SSH."
            };
            parts.push(AboutPart::DeveloperMode(summary, on));
            if on && self.developer_step != DeveloperStep::Refused {
                parts.push(AboutPart::PreviewWelcome);
            }
        }
        parts
    }

    /// Which parts go on which page. One page wherever the whole of About
    /// fits, which is every size but the largest few; there, each part moves
    /// to the next page rather than running off the foot of this one, so the
    /// owner who needs big type turns a page instead of losing a fact.
    fn about_pages(&self, context: &Context) -> Vec<Vec<usize>> {
        Self::fitting_parts(context, self.about_parts().len(), |parts, page, pages| {
            self.about_page_screen(parts, page, pages)
        })
    }

    fn can_print(&self) -> bool {
        self.printer.is_some()
            && !matches!(
                self.wifi_state,
                RadioState::Unsupported | RadioState::Unavailable
            )
    }

    fn fitting_parts(
        context: &Context,
        count: usize,
        build: impl Fn(&[usize], usize, usize) -> Screen,
    ) -> Vec<Vec<usize>> {
        let all = (0..count).collect::<Vec<_>>();
        let metrics = context.metrics();
        // Measured as the last page, the one that also carries Read again,
        // so a page that fits here fits wherever it lands.
        let fits = |parts: &[usize], pages: usize| {
            !build(parts, pages - 1, pages)
                .diagnostics(&metrics, &kobo_sdk::Chrome::measuring(true))
                .has_errors()
        };
        if count == 0 || fits(&all, 1) {
            return vec![all];
        }
        let mut pages: Vec<Vec<usize>> = Vec::new();
        for part in all {
            match pages.last_mut() {
                Some(page) if fits(&[page.as_slice(), &[part]].concat(), 2) => page.push(part),
                _ => pages.push(vec![part]),
            }
        }
        pages
    }

    /// Everything on this page names the reader it is drawn on: the matched
    /// profile, the firmware and kernel read from the hardware when the page
    /// asks, and the version this runtime was compiled as. A photograph of
    /// this page doubles as evidence that a build ran on real hardware, but
    /// the page itself stays a plain product page: the reader who opens it
    /// is a customer looking at their device, not a contributor.
    fn about_for(&self, context: &Context) -> Screen {
        let pages = self.about_pages(context);
        let page = self.about_page.min(pages.len().saturating_sub(1));
        let screen = self.about_page_builder(&pages[page], page, pages.len());
        // Asked over the page the switch is on, whichever that is, so
        // Cancel leaves the owner where they were.
        if self.developer_step == DeveloperStep::Asking {
            return screen
                .confirm(
                    "Turn on developer mode?",
                    "A computer signed in to this reader over SSH will be able to tap, type and read what is on the screen.",
                    (CONFIRM_DEVELOPER, "Turn on"),
                    (CANCEL_DEVELOPER, "Cancel"),
                )
                .build();
        }
        screen.build()
    }

    fn about_page_screen(&self, parts: &[usize], page: usize, pages: usize) -> Screen {
        self.about_page_builder(parts, page, pages).build()
    }

    fn about_page_builder(&self, parts: &[usize], page: usize, pages: usize) -> ScreenBuilder {
        let mut screen = ScreenBuilder::new("settings-about")
            .top_bar("About")
            .owns_back(true);
        let trouble = self.banner_for(Topic::About);
        if self.identity.is_none() {
            return reading_status(
                screen,
                Glyph::Reader,
                "Loading reader details.",
                "Reader details unavailable",
                trouble,
            );
        }
        if let Some(trouble) = trouble {
            screen = screen
                .banner(BannerLevel::Error, trouble)
                .banner_action(RESCAN, "Read again");
        }

        let all = self.about_parts();
        for part in parts.iter().filter_map(|&index| all.get(index)) {
            screen = match part {
                AboutPart::Facts(title, facts) => screen.section(*title).facts(facts.clone()),
                AboutPart::Text(title, text) => screen.section(*title).text(*text),
                AboutPart::Live(on) => screen.toggle(
                    LIVE,
                    "Live tools",
                    "File transfer, USB keyboard and MIDI.",
                    *on,
                ),
                AboutPart::PreviewWelcome => {
                    screen.outlined_button(PREVIEW_WELCOME, "Preview onboarding")
                }
                AboutPart::DeveloperMode(summary, on) => {
                    screen.toggle(DEVELOPER_MODE, "Developer mode", *summary, *on)
                }
            };
        }
        page_controls(screen, page, pages)
    }

    /// Takes a tap on the developer mode switch. Turning it off is done on
    /// the tap, as the sleep switch is. Turning it on asks first, because
    /// it lets something other than the owner's hand work the reader.
    fn tap_developer_mode(&mut self, context: &mut Context) {
        let Some(on) = self.developer_mode else {
            return;
        };
        if self.developer_step == DeveloperStep::Saving {
            return;
        }
        if on {
            self.keep_developer_mode(context, false);
        } else {
            self.developer_step = DeveloperStep::Asking;
            self.show(context);
        }
    }

    /// Answers the question about turning developer mode on. Only its own
    /// yes turns the mode on. Cancel and the way back put the question away
    /// and leave the switch off, and nothing else is heard while it is up.
    fn answer_developer_question(&mut self, context: &mut Context, action: ActionId) {
        if action == action_id(CONFIRM_DEVELOPER) {
            self.keep_developer_mode(context, true);
        } else if action == action_id(CANCEL_DEVELOPER) || action == ActionId::BACK {
            self.developer_step = DeveloperStep::Settled;
            self.show(context);
        }
    }

    /// Moves the developer mode switch and keeps the new choice. The switch
    /// goes back if the save is refused.
    fn keep_developer_mode(&mut self, context: &mut Context, on: bool) {
        self.developer_mode = Some(on);
        self.developer_step = DeveloperStep::Saving;
        context
            .store()
            .save(DEVELOPER_MODE, if on { "on" } else { "off" });
        self.show(context);
    }

    fn refresh(context: &mut Context) {
        context.device().read_bluetooth();
        context.device().read_wifi();
        context.device().read_battery_detail();
        context.device().read_auto_update();
        context.device().read_update_channel();
        context.device().read_time_zone();
        context.device().read_frontlight();
        context.device().read_warmth();
    }

    /// Finds out what the newest published release is. Nothing is downloaded
    /// beyond the release description until the reader chooses to install.
    fn check_for_update(&mut self, context: &mut Context) {
        self.update_source = UpdateSource::Downloads;
        self.look_for_release(context);
    }

    /// Asks the place `update_source` names what the newest release is.
    fn look_for_release(&mut self, context: &mut Context) {
        let Some(channel) = self.update_channel else {
            self.update =
                UpdateFlow::Failed("Update preferences are still loading. Try again.".to_owned());
            return;
        };
        let (url, max_bytes) = match (self.update_source, channel) {
            (UpdateSource::Downloads, UpdateChannel::Stable) => {
                (published::NEWEST_STABLE_MANIFEST, 64 * 1024)
            }
            (UpdateSource::Downloads, UpdateChannel::Beta) => {
                (published::RELEASE_FEED, published::RELEASE_FEED_LIMIT)
            }
            (UpdateSource::Listing, UpdateChannel::Stable) => (RELEASES, release_window(channel)),
            (UpdateSource::Listing, UpdateChannel::Beta) => {
                (BETA_RELEASES, release_window(channel))
            }
        };
        self.fetch_for_update(context, url, max_bytes, UpdateFlow::Checking { channel });
    }

    /// Starts one fetch of the check, which is then at `next`.
    fn fetch_for_update(
        &mut self,
        context: &mut Context,
        url: &str,
        max_bytes: u32,
        next: UpdateFlow,
    ) {
        self.update_task = context.spawn(Task::Fetch {
            url: url.to_owned(),
            offset: 0,
            max_bytes,
            credential: None,
            headers: Vec::new(),
        });
        self.update = if self.update_task.is_none() {
            UpdateFlow::Failed(NO_NETWORK_ALLOWED.to_owned())
        } else {
            next
        };
    }

    /// Takes a step of the check that did not work out. The first time, the
    /// whole check is made again from the listing. Only the second time is
    /// the owner told, and then with `failure`.
    ///
    /// Without Wi-Fi there is nothing to try a second time. A verified
    /// release that only lacks its description is offered without one.
    fn check_failed(&mut self, context: &mut Context, failure: UpdateFlow) {
        if let UpdateFlow::Describing {
            version,
            url,
            sha256,
        } = self.update.clone()
        {
            self.update = UpdateFlow::Ready {
                version,
                url,
                sha256,
                notes: Vec::new(),
            };
        } else if self.update_source == UpdateSource::Listing || failure == UpdateFlow::Offline {
            self.update = failure;
        } else {
            self.update_source = UpdateSource::Listing;
            self.look_for_release(context);
        }
    }

    /// Turns one of the two standing update switches while restating the
    /// other, so the runtime always hears a complete choice. Nothing happens
    /// until the runtime has answered the first read: a switch drawn from a
    /// guess must not be flippable into recording the opposite of what it
    /// showed.
    fn flip_auto_update(&self, context: &mut Context, choice: &str) {
        if let Some((cobalt, apps)) = self.auto_update {
            match choice {
                AUTO_COBALT => context.device().set_auto_update(!cobalt, apps),
                AUTO_APPS => context.device().set_auto_update(cobalt, !apps),
                _ => {}
            }
        }
    }

    fn update_channel_action(&mut self, context: &mut Context, action: ActionId) -> bool {
        if action == action_id(CHANNEL_STABLE) || action == action_id(CHANNEL_BETA) {
            // Only the answer that is not current asks anything; the current
            // one is already chosen.
            if let Some(channel) = self.update_channel {
                if action == action_id(channel_action(opposite_channel(channel))) {
                    self.view = View::UpdateChannelConfirm;
                    self.show(context);
                }
            }
            return true;
        }
        if action == action_id(CHANNEL_PREVIOUS) || action == action_id(CHANNEL_NEXT) {
            return true;
        }
        if action == action_id(CONFIRM_CHANNEL) && self.view == View::UpdateChannelConfirm {
            if let Some(channel) = self.update_channel {
                self.view = View::UpdateOptions;
                context
                    .device()
                    .set_update_channel(opposite_channel(channel));
                self.show(context);
            }
            return true;
        }
        if action == action_id(CANCEL_CHANNEL) && self.view == View::UpdateChannelConfirm {
            self.view = View::UpdateOptions;
            self.show(context);
            return true;
        }
        false
    }

    fn install_update(&mut self, context: &mut Context) {
        let UpdateFlow::Ready {
            version,
            url,
            sha256,
            ..
        } = self.update.clone()
        else {
            return;
        };
        // The progress screen is queued ahead of the request, so the panel
        // shows it while the runtime blocks on the download and the swap.
        self.update = UpdateFlow::Installing { version };
        self.show(context);
        if !context.device().update(url, sha256) {
            // Nothing was queued, so no reply will ever arrive to move the
            // screen on; the refusal is reported here instead.
            self.update = UpdateFlow::Failed(
                "The update's download link could not be used. Try again later.".to_owned(),
            );
            self.show(context);
        }
    }

    /// Takes the reply to whichever update fetch was in flight: the release
    /// description, signed manifest, then detached signature.
    fn took_update_reply(&mut self, context: &mut Context, bytes: &[u8]) {
        let body = String::from_utf8_lossy(bytes);
        match self.update.clone() {
            UpdateFlow::Checking { channel } => {
                let found = match self.update_source {
                    UpdateSource::Downloads => published_release(&body, channel),
                    UpdateSource::Listing => latest_release(&body, channel),
                };
                match found {
                    Err(reason) => self.check_failed(context, UpdateFlow::Failed(reason)),
                    Ok(release) if release.newer_than(VERSION) => {
                        let url = release.manifest.clone();
                        self.fetch_for_update(
                            context,
                            &url,
                            64 * 1024,
                            UpdateFlow::Manifest { release },
                        );
                    }
                    Ok(release) if release.older_than(VERSION) => {
                        self.update = UpdateFlow::Ahead {
                            latest: release.version,
                        };
                    }
                    Ok(release) => {
                        self.update = UpdateFlow::UpToDate {
                            latest: release.version,
                        };
                    }
                }
            }
            UpdateFlow::Manifest { release } => {
                let url = release.signature.clone();
                self.fetch_for_update(
                    context,
                    &url,
                    1024,
                    UpdateFlow::ManifestSignature {
                        release,
                        manifest: bytes.to_vec(),
                    },
                );
            }
            UpdateFlow::ManifestSignature { release, manifest } => {
                match verified_device_digest(&release, &manifest, &body) {
                    Some(sha256) => self.offer(context, release, sha256),
                    None => self.check_failed(
                        context,
                        UpdateFlow::Failed(
                            "The update could not be verified, so it was not installed. Try again later."
                                .to_owned(),
                        ),
                    ),
                }
            }
            UpdateFlow::Describing {
                version,
                url,
                sha256,
            } => {
                let notes = published::stable_description(&body, &version)
                    .map(|description| release_notes::parse(&description))
                    .unwrap_or_default();
                self.update = UpdateFlow::Ready {
                    version,
                    url,
                    sha256,
                    notes,
                };
            }
            _ => {}
        }
    }

    /// Offers a verified release, after fetching what it changes if the way
    /// it was found did not bring that along.
    fn offer(&mut self, context: &mut Context, release: Release, sha256: String) {
        let Release {
            version,
            archive: url,
            notes,
            ..
        } = release;
        if self.update_source == UpdateSource::Downloads
            && self.update_channel == Some(UpdateChannel::Stable)
        {
            self.fetch_for_update(
                context,
                published::RELEASE_FEED,
                published::RELEASE_FEED_LIMIT,
                UpdateFlow::Describing {
                    version,
                    url,
                    sha256,
                },
            );
        } else {
            self.update = UpdateFlow::Ready {
                version,
                url,
                sha256,
                notes,
            };
        }
    }

    fn delay_refresh(&mut self, context: &mut Context, pending: Pending) {
        self.pending = Some(pending);
        self.delayed = context.spawn(Task::Sleep { seconds: 3 });
    }

    /// Says so when the switch was turned on and the radio came back off.
    ///
    /// Saying nothing left the switch where it started, under a note about
    /// restarting, and nothing on the screen said the tap had failed.
    ///
    /// `started_before` is whether the runtime had already said Bluetooth
    /// was used since the reader was turned on. On the readers that share
    /// one chip with Wi-Fi it starts once per boot, so a second start fails
    /// for that reason and nothing the owner does now will change it.
    fn check_bluetooth_started(
        &mut self,
        request: &DeviceRequest,
        available: bool,
        enabled: bool,
        started_before: bool,
    ) {
        if matches!(request, DeviceRequest::SetBluetooth { enabled: true }) && available && !enabled
        {
            self.fail(
                Topic::Bluetooth,
                if started_before {
                    "Bluetooth can start once each time the reader is turned on. Restart the reader to use it again."
                } else {
                    "Bluetooth did not start. Restart the reader, then turn it on again."
                },
            );
        }
    }

    /// Records a failure against the row that caused it, so it is reported
    /// once, where the reader was looking when they asked for it.
    fn fail(&mut self, topic: Topic, error: impl Into<String>) {
        self.pending = None;
        self.trouble = Some((topic, error.into()));
    }

    /// Answers a radio row that this runtime can never read.
    ///
    /// Only the success arm ever moved a radio off `Unknown`, and `Unknown`
    /// is drawn as "Checking…". A reader whose Bluetooth the runtime cannot
    /// drive therefore sat on "Checking…" for the rest of the session while
    /// the banner directly under it already said the reading would never
    /// come: one row promising a result, one banner saying there would not be
    /// one. `Unsupported` is a settled answer, so the row gives it.
    ///
    /// Only `Unsupported` settles anything. Every other failure is a reading
    /// that may yet succeed, and claiming the radio is absent because one
    /// read failed would be a worse lie than the one this fixes.
    fn settle_unreadable_radio(&mut self, topic: Topic, reason: DenyReason) {
        if reason != DenyReason::Unsupported {
            return;
        }
        match topic {
            Topic::Bluetooth => self.bluetooth_state = RadioState::Unsupported,
            Topic::Wifi => self.wifi_state = RadioState::Unsupported,
            // Not a radio, but the same settled answer: a light the runtime
            // cannot drive on this reader will not be driven later either.
            Topic::Light => self.light = LightState::Unsupported,
            Topic::Warmth => self.warmth = WarmthState::Unsupported,
            Topic::Battery | Topic::About => {}
        }
    }

    /// The address the runtime gave this application, if it is one.
    ///
    /// Checked rather than shown as given, because whatever is on this page
    /// is what the owner will type into a command on their computer.
    fn read_address() -> Option<String> {
        std::env::var(READER_ADDRESS_VARIABLE)
            .ok()
            .and_then(|value| value.trim().parse::<std::net::IpAddr>().ok())
            .map(|address| address.to_string())
    }

    fn reader_answer(&mut self, context: &mut Context, key: &str, result: StoreResult) {
        if key == kobo_policy::services::READER_ADDRESS {
            let address = match result {
                StoreResult::Loaded {
                    value: Some(bytes), ..
                } => std::str::from_utf8(&bytes)
                    .ok()
                    .and_then(|s| s.parse::<std::net::IpAddr>().ok())
                    .map(|ip| ip.to_string()),
                _ => None,
            };
            if self.address != address {
                self.address = address;
                if self.view == View::About {
                    self.show(context);
                }
            }
        } else {
            self.storage.receive(result);
            if self.view == View::Storage || self.view == View::Home {
                self.show(context);
            }
        }
    }

    /// Clears a failure once the same row answers successfully. A Wi-Fi
    /// success must not silence a Bluetooth failure.
    fn settled(&mut self, topic: Topic) {
        if self
            .trouble
            .as_ref()
            .is_some_and(|(owner, _)| *owner == topic)
        {
            self.trouble = None;
        }
    }

    /// Moves the list on the panel one page, clamped at both ends.
    fn turn_page(&mut self, context: &Context, forward: bool) {
        let pages = match self.view {
            View::Home => self.home_pages(context).len(),
            View::Bluetooth => self.bluetooth_pages(context).len(),
            View::Wifi => self.wifi_pages(context).len(),
            View::About => self.about_pages(context).len(),
            View::Transfer => self.transfer_pages(context).len(),
            View::Light => self.light_pages(context),
            _ => return,
        };
        let page = match self.view {
            View::Home => &mut self.home_page,
            View::Bluetooth => &mut self.bluetooth_page,
            View::Wifi => &mut self.wifi_page,
            View::About => &mut self.about_page,
            View::Transfer => &mut self.transfer_page,
            View::Light => &mut self.light_page,
            _ => return,
        };
        let last = pages.saturating_sub(1);
        *page = if forward {
            (page.saturating_add(1)).min(last)
        } else {
            (*page).min(last).saturating_sub(1)
        };
    }

    fn choose_bluetooth(&mut self, context: &mut Context, index: usize) {
        // One request per device at a time: a second tap while the first is
        // under way would undo it or ask twice.
        if self.bluetooth_busy.is_some() {
            return;
        }
        let Some(device) = self.devices.get(index).cloned() else {
            return;
        };
        self.settled(Topic::Bluetooth);
        if device.connected {
            context
                .device()
                .disconnect_bluetooth(device.address.clone());
            self.bluetooth_busy = Some((device.address, "Disconnecting…"));
        } else if device.paired {
            context.device().connect_bluetooth(device.address.clone());
            self.bluetooth_busy = Some((device.address, "Connecting…"));
        } else if context.device().pair_bluetooth(device.address.clone()) {
            self.pending = Some(Pending::ConnectAfterPair(device.address.clone()));
            self.bluetooth_busy = Some((device.address, "Pairing…"));
        }
        self.show(context);
    }

    /// Lets go of the switch or the device row once a Bluetooth reading
    /// shows the request was answered.
    fn took_bluetooth_reading(&mut self, request: &DeviceRequest) {
        if matches!(request, DeviceRequest::SetBluetooth { .. })
            || self.bluetooth_switching == Some(self.bluetooth_state.enabled())
        {
            self.bluetooth_switching = None;
        }
        // A pair that goes on to connect keeps its row busy until the
        // connect answers.
        let pairing_on = matches!(request, DeviceRequest::PairBluetooth { .. })
            && matches!(self.pending, Some(Pending::ConnectAfterPair(_)));
        if pairing_on {
            if let Some(busy) = &mut self.bluetooth_busy {
                busy.1 = "Connecting…";
            }
        } else if !matches!(
            request,
            DeviceRequest::ScanBluetooth | DeviceRequest::SetBluetooth { .. }
        ) {
            self.bluetooth_busy = None;
        }
    }

    fn choose_network(&mut self, context: &mut Context, index: usize) {
        // A tap while the radio is still doing the last one would ask it to
        // leave or join twice.
        if self.wifi_busy.is_some() {
            return;
        }
        let Some(network) = self.networks.get(index).cloned() else {
            return;
        };
        self.settled(Topic::Wifi);
        self.join_failed = None;
        if self.joined(&network.ssid) {
            context.device().disconnect_wifi();
            self.wifi_busy = Some(WifiBusy::Disconnecting(network.ssid));
        } else if network.secured {
            self.selected_ssid = Some(network.ssid);
            self.password.clear();
            self.view = View::WifiPassword;
        } else {
            context.device().join_wifi(network.ssid.clone(), "");
            self.start_join(context, network.ssid, false);
        }
        self.show(context);
    }

    /// Says the join is under way and starts timing it. The radio answers a
    /// join before it has associated, so success is a later reading that
    /// names the network, and failure is none doing so in time.
    fn start_join(&mut self, context: &mut Context, ssid: String, secured: bool) {
        self.wifi_busy = Some(WifiBusy::Joining { ssid, secured });
        self.join_clock.stop(context);
        self.join_clock.start(context);
    }

    /// Lets go of whatever the Wi-Fi page was waiting on once a reading
    /// shows it happened.
    fn took_wifi_reading(&mut self, context: &mut Context, request: &DeviceRequest) {
        let done = match &self.wifi_busy {
            None => false,
            Some(WifiBusy::Switching(target)) => {
                matches!(request, DeviceRequest::SetWifi { .. })
                    || self.wifi_state.enabled() == *target
            }
            Some(WifiBusy::Joining { ssid, .. }) => {
                self.joined(ssid) || self.wifi_state != RadioState::On
            }
            Some(WifiBusy::Disconnecting(ssid)) => !self.joined(ssid),
        };
        if done {
            self.wifi_busy = None;
            self.join_clock.stop(context);
        }
    }

    /// A join tick: read the radio again, or give up and say so.
    fn join_tick(&mut self, context: &mut Context) {
        let Some(WifiBusy::Joining { ssid, secured }) = self.wifi_busy.clone() else {
            self.join_clock.stop(context);
            return;
        };
        if self.join_clock.waited().as_secs() >= JOIN_PATIENCE_SECONDS {
            self.join_clock.stop(context);
            self.wifi_busy = None;
            self.join_failed = Some((ssid, secured));
            self.show(context);
        } else {
            context.device().read_wifi();
        }
    }
    /// Keystrokes for the Wi-Fi password screen, which owns every action
    /// while it is up: letters go to the keyboard, and the only ways off the
    /// screen are submitting a password or going back.
    fn password_action(&mut self, context: &mut Context, action: ActionId) {
        if action == ActionId::BACK {
            self.view = View::Wifi;
            self.password.clear();
            self.show(context);
            return;
        }
        if let Some(pressed) = self.password.press(action) {
            if pressed == Pressed::Submitted {
                if (8..=63).contains(&self.password.text().len()) {
                    let password = self.password.take();
                    if let Some(ssid) = self.selected_ssid.take() {
                        context.device().join_wifi(ssid.clone(), password);
                        self.start_join(context, ssid, true);
                    }
                    self.settled(Topic::Wifi);
                    self.view = View::Wifi;
                } else {
                    self.trouble = Some((
                        Topic::Wifi,
                        "A Wi-Fi password has 8 to 63 characters.".to_owned(),
                    ));
                }
            } else {
                self.settled(Topic::Wifi);
            }
            self.show(context);
        }
    }

    /// Files a failure or a refusal under whatever was asked for.
    ///
    /// When the request is not one of the rows, the standing update choices
    /// or the update screen, there is nowhere honest to show it, so it is
    /// dropped rather than shown under an unrelated heading. A refusal of a
    /// radio reading may also settle that radio; see
    /// [`Self::settle_unreadable_radio`].
    fn took_trouble(&mut self, request: &DeviceRequest, words: &str, refused: Option<DenyReason>) {
        // A refused choice is not a failed check, so it does not take the
        // check's place; the update screen says it over the check instead.
        if is_standing_choice(request) {
            self.choice_trouble = Some(words.to_owned());
        } else if update_screen_owns(request) {
            self.update = UpdateFlow::Failed(words.to_owned());
        } else if let Some(topic) = Topic::of(request) {
            if let Some(reason) = refused {
                self.settle_unreadable_radio(topic, reason);
            }
            // A warmth this reader does not have is not trouble. The page
            // says so once, where the control would be, and a banner over
            // a brightness control that works would say it went wrong.
            if !(topic == Topic::Warmth && refused == Some(DenyReason::Unsupported)) {
                self.fail(topic, words);
            }
            self.drop_busy(request);
        }
    }

    /// Forgets the progress a failed request was showing, so the failure is
    /// said instead of a wait that will never end.
    fn drop_busy(&mut self, request: &DeviceRequest) {
        let wifi = matches!(
            (&self.wifi_busy, request),
            (Some(WifiBusy::Switching(_)), DeviceRequest::SetWifi { .. })
                | (
                    Some(WifiBusy::Joining { .. }),
                    DeviceRequest::JoinWifi { .. }
                )
                | (
                    Some(WifiBusy::Disconnecting(_)),
                    DeviceRequest::DisconnectWifi
                )
        );
        if wifi {
            self.wifi_busy = None;
        }
        match request {
            DeviceRequest::SetBluetooth { .. } => self.bluetooth_switching = None,
            DeviceRequest::SetFrontlight { .. } | DeviceRequest::ReadFrontlight => {
                self.light_step = None;
            }
            DeviceRequest::SetWarmth { .. } | DeviceRequest::ReadWarmth => {
                self.warmth_step = None;
            }
            DeviceRequest::PairBluetooth { .. }
            | DeviceRequest::ConnectBluetooth { .. }
            | DeviceRequest::DisconnectBluetooth { .. } => self.bluetooth_busy = None,
            _ => {}
        }
    }

    fn took_update_channel(&mut self, request: &DeviceRequest, channel: UpdateChannel) {
        self.update_channel = Some(channel);
        if matches!(request, DeviceRequest::SetUpdateChannel { .. }) {
            self.update = UpdateFlow::Idle;
            self.update_task = None;
        }
    }
}

impl KoboApp for Settings {
    /// The platform's own blue: this screen is Cobalt itself rather than an
    /// application running on it, and it wears the colour of the logo.
    fn accent(&self) -> Option<kobo_sdk::Accent> {
        Some(kobo_sdk::Accent::Cobalt)
    }

    /// The battery screen reads the gauge again whenever Settings comes
    /// back to the front or the reader wakes, which is what its refresh mark
    /// used to be pressed for.
    ///
    /// The light page does the same, for both of its settings. Books has a
    /// light control of its own and the Kobo reader is still running
    /// underneath, so either may have moved while Settings was away.
    /// A direct link should not change where the Settings tab opens.
    fn on_background(&mut self, context: &mut Context) {
        if self.return_to.take().is_some()
            && (matches!(self.view, View::Update | View::Transfer)
                || (self.view == View::Wifi && self.wifi_back == View::Transfer))
        {
            self.view = View::Home;
            self.show(context);
        }
    }

    /// Open the requested settings page without changing any switches.
    fn on_open_place(&mut self, context: &mut Context, place: &str) {
        if self.browse_prompt.ask(place) {
            self.show(context);
            return;
        }
        if matches!(place, SEND_GUIDE | LIBRARY_SEND_GUIDE) && self.preview.is_none() {
            self.view = View::Transfer;
            self.return_to = Some(if place == LIBRARY_SEND_GUIDE {
                Place::Library
            } else {
                Place::Home
            });
            self.transfer_page = 0;
            context.store().load(PRINTER);
            self.show(context);
            return;
        }
        if place != UPDATE || self.preview.is_some() {
            return;
        }
        self.view = View::Update;
        self.return_to = Some(Place::Home);
        if self.update_channel.is_some() {
            self.check_for_update(context);
        } else {
            self.check_when_known = true;
        }
        self.show(context);
    }

    fn on_foreground(&mut self, context: &mut Context) {
        // The launch environment cannot change while Settings is retained.
        context.store().load(kobo_policy::services::READER_ADDRESS);
        context.device().read_wifi();
        context.device().read_bluetooth();
        match self.view {
            View::Storage => self.storage.open(context),
            View::Battery => {
                context.device().read_battery_detail();
                awake_apps::AwakeApps::load(context);
            }
            // An app may have gained permission or been removed while
            // Settings was away. The next switch saves the whole list.
            View::AwakeApps => awake_apps::AwakeApps::load(context),
            View::Light => self.read_light(context),
            _ => {}
        }
    }

    fn on_suspend(&mut self, context: &mut Context) {
        self.power = Power::Resting;
        self.keep_clocks(context);
    }

    fn on_resume(&mut self, context: &mut Context) {
        self.power = Power::Awake;
        self.keep_clocks(context);
        self.on_foreground(context);
    }

    fn on_start(&mut self, context: &mut Context) {
        self.address = Self::read_address();
        Self::refresh(context);
        self.show(context);
    }

    fn on_page_turn(&mut self, context: &mut Context, forward: bool) {
        if self.view == View::Storage {
            self.storage
                .action(context, action_id(if forward { MORE } else { PREVIOUS }));
            self.show(context);
        } else if matches!(
            self.view,
            View::Home | View::Bluetooth | View::Wifi | View::Transfer
        ) {
            self.turn_page(context, forward);
            self.show(context);
        }
    }

    #[allow(
        clippy::too_many_lines,
        reason = "one explicit dispatch table for every screen"
    )]
    fn on_action(&mut self, context: &mut Context, action: ActionId) {
        if let Some(get) = self.browse_prompt.answer(action) {
            self.show(context);
            if get {
                context.launch_at("store", kobo_sdk::places::GET_BROWSER);
            }
            return;
        }
        if let Some(welcome) = &mut self.preview {
            use kobo_bundles::welcome::Outcome;
            match welcome.act(context, action) {
                Outcome::Stay => return,
                Outcome::Show => {}
                Outcome::Finished(_) | Outcome::Settings => self.preview = None,
            }
            self.show(context);
            return;
        }
        if action == action_id(PREVIEW_WELCOME)
            && self.view == View::About
            && self.developer_mode == Some(true)
            && self.developer_step != DeveloperStep::Refused
            && self.developer_step != DeveloperStep::Asking
        {
            self.preview = Some(Box::new(kobo_bundles::welcome::Welcome::preview()));
            self.show(context);
            return;
        }
        if self.view == View::Home {
            if let Some(place) = Place::tapped(action) {
                if place == Place::Settings {
                    self.home_page = 0;
                    self.show(context);
                } else {
                    place.open(context);
                }
                return;
            }
            if action == action_id(LEAVE) {
                self.view = View::Leaving;
                // Shown before the session ends, so the panel explains the
                // wait: it holds this until the Kobo reader has started.
                self.show(context);
                context.device().return_to_reader();
                return;
            }
        }
        if self.view == View::Storage {
            if !self.storage.action(context, action) {
                self.view = View::Home;
            }
            self.show(context);
            return;
        }
        if action == action_id(storage::OPEN) && self.view == View::Home {
            self.view = View::Storage;
            self.storage.open(context);
            self.show(context);
            return;
        }
        if self.view == View::WifiPassword {
            self.password_action(context, action);
            return;
        }
        if self.view == View::About && self.developer_step == DeveloperStep::Asking {
            self.answer_developer_question(context, action);
            return;
        }
        if self.update_channel_action(context, action) {
            return;
        }
        if self.time_zone_action(context, action) {
            return;
        }
        if action == ActionId::BACK
            && self.view == View::SleepPicture
            && self.sleep_picture.close_edition()
        {
            self.show(context);
            return;
        }
        if action == ActionId::BACK && self.view == View::Battery && self.detail == Detail::Battery
        {
            self.detail = Detail::Overview;
            self.show(context);
        } else if action == action_id("battery-details") && self.view == View::Battery {
            self.detail = Detail::Battery;
            self.show(context);
        } else if action == ActionId::BACK {
            self.view = match self.view {
                View::UpdateChannelConfirm => View::UpdateOptions,
                View::UpdateOptions => View::Update,
                View::Wifi => self.wifi_back,
                View::Transfer if self.return_to == Some(Place::Library) => {
                    Place::Library.open(context);
                    return;
                }
                View::Transfer => View::Wifi,
                View::SleepPicture | View::AwakeApps => View::Battery,
                _ => View::Home,
            };
            self.show(context);
        } else if action == action_id(BLUETOOTH) {
            self.view = View::Bluetooth;
            context.device().read_bluetooth();
            self.show(context);
        } else if action == action_id(SEND_GUIDE) && self.view == View::Wifi {
            self.transfer_page = 0;
            self.view = View::Transfer;
            self.show(context);
        } else if action == action_id(WIFI) {
            if self.view != View::Transfer {
                self.wifi_back = View::Home;
            } else if self.return_to.is_some() {
                self.wifi_back = View::Transfer;
            }
            self.view = View::Wifi;
            context.device().read_wifi();
            context.store().load(PRINTER);
            self.show(context);
        } else if action == action_id(BATTERY) {
            self.view = View::Battery;
            self.detail = Detail::Overview;
            context.device().read_battery_detail();
            context.store().load(SLEEP_IN_PLACE_DEFAULT);
            context.store().load(SLEEP_IN_PLACE);
            context.store().load(SLEEP_AFTER);
            context.store().load(sleep_picture::CHOICE);
            // For the name of one an application added.
            context.store().load(kobo_sdk::OfferedWallpaper::KEY);
            awake_apps::AwakeApps::load(context);
            self.show(context);
        } else if action == action_id(SLEEP_PICTURE) && self.view == View::Battery {
            self.view = View::SleepPicture;
            self.sleep_picture.open(context);
            // For whether the picture is prepared in colour.
            if self.identity.is_none() {
                context.device().read_identity();
            }
            self.show(context);
        } else if self.view == View::SleepPicture && self.sleep_picture.on_action(context, action) {
            self.show(context);
        } else if action == action_id(awake_apps::OPEN) && self.view == View::Battery {
            self.view = View::AwakeApps;
            self.awake_apps.open(context);
            self.show(context);
        } else if self.view == View::AwakeApps && self.awake_apps.on_action(context, action) {
            self.show(context);
        } else if action == action_id(LIGHT) {
            self.view = View::Light;
            self.detail = Detail::Overview;
            self.light_page = 0;
            self.read_light(context);
            self.show(context);
        } else if self.view == View::Light
            && self.appearance.is_some()
            && [action_id("front-light"), action_id("display-mode")].contains(&action)
        {
            self.detail = if action == action_id("display-mode") {
                Detail::Appearance
            } else {
                Detail::Overview
            };
            self.light_page = 0;
            self.show(context);
        } else if action == action_id(DIMMER) {
            self.step_light(context, false);
        } else if action == action_id(BRIGHTER) {
            self.step_light(context, true);
        } else if action == action_id(COOLER) {
            self.step_warmth(context, false);
        } else if action == action_id(WARMER) {
            self.step_warmth(context, true);
        } else if action == action_id(ABOUT) {
            self.view = View::About;
            self.about_page = 0;
            context.device().read_identity();
            context.store().load(LIVE);
            context.store().load(DEVELOPER_MODE);
            self.show(context);
        } else if action == action_id(UPDATE) {
            self.view = View::Update;
            self.show(context);
        } else if action == action_id(UPDATE_OPTIONS) {
            self.view = View::UpdateOptions;
            self.show(context);
        } else if action == action_id(JOIN_WIFI) {
            // Back from here returns to the check that sent the owner, which
            // is where they will want to check again.
            self.view = View::Wifi;
            self.wifi_back = View::Update;
            context.device().read_wifi();
            context.store().load(PRINTER);
            self.show(context);
        } else if action == action_id(CHECK) {
            self.check_for_update(context);
            self.show(context);
        } else if action == action_id(INSTALL) {
            self.install_update(context);
        } else if action == action_id(AUTO_COBALT) {
            self.flip_auto_update(context, AUTO_COBALT);
        } else if action == action_id(AUTO_APPS) {
            self.flip_auto_update(context, AUTO_APPS);
        } else if action == action_id(SLEEP_IN_PLACE) && self.view == View::Battery {
            self.flip_sleep_in_place(context);
        } else if action == action_id(LIVE) && self.view == View::About {
            if let Some(on) = self.live.take() {
                context.store().save(LIVE, if on { "off" } else { "on" });
            }
        } else if action == action_id(DEVELOPER_MODE) && self.view == View::About {
            self.tap_developer_mode(context);
        } else if action == action_id(PRINTER) && self.view == View::Wifi {
            self.flip_printer(context);
        } else if let Some(minutes) = SLEEP_AFTER_CHOICES
            .iter()
            .find(|(name, _, _)| action == action_id(name))
            .map(|(_, minutes, _)| *minutes)
            .filter(|_| self.view == View::Battery)
        {
            self.choose_sleep_after(context, minutes);
        } else if let Some(choice) = APPEARANCE_CHOICES
            .iter()
            .position(|(name, _, _)| action == action_id(name))
            .filter(|_| self.view == View::Light)
        {
            self.choose_appearance(context, choice);
        } else if action == action_id(CLOSE) && matches!(self.update, UpdateFlow::Installed { .. })
        {
            // Closing only Settings would land the owner on the Apps tab,
            // still inside the Cobalt the staged release is waiting to replace.
            context.device().return_to_reader();
        } else if action == action_id(TOGGLE) {
            match self.view {
                View::Bluetooth if self.bluetooth_switching.is_none() => {
                    let target = !self.bluetooth_state.enabled();
                    context.device().set_bluetooth(target);
                    self.bluetooth_switching = Some(target);
                    self.show(context);
                }
                View::Wifi if self.wifi_busy.is_none() => {
                    let target = !self.wifi_state.enabled();
                    context.device().set_wifi(target);
                    self.wifi_busy = Some(WifiBusy::Switching(target));
                    self.join_failed = None;
                    self.show(context);
                }
                View::Bluetooth
                | View::Wifi
                | View::Home
                | View::Transfer
                | View::WifiPassword
                | View::Battery
                | View::Light
                | View::About
                | View::Update
                | View::UpdateOptions
                | View::UpdateChannelConfirm
                | View::TimeZone
                | View::TimeZoneCities(_)
                | View::Storage
                | View::SleepPicture
                | View::AwakeApps
                | View::Leaving => {}
            }
        } else if action == action_id(RESCAN) {
            match self.view {
                View::Bluetooth => {
                    self.bluetooth_page = 0;
                    context.device().scan_bluetooth();
                    self.delay_refresh(context, Pending::BluetoothRefresh);
                }
                View::Wifi => {
                    self.wifi_page = 0;
                    context.device().scan_wifi();
                    self.delay_refresh(context, Pending::WifiRefresh);
                }
                View::Battery => context.device().read_battery_detail(),
                View::Light => self.read_light(context),
                View::About => context.device().read_identity(),
                View::Update => {
                    context.device().read_auto_update();
                    context.device().read_update_channel();
                }
                View::Home
                | View::Transfer
                | View::WifiPassword
                | View::UpdateOptions
                | View::UpdateChannelConfirm
                | View::TimeZone
                | View::TimeZoneCities(_)
                | View::Storage
                | View::SleepPicture
                | View::AwakeApps
                | View::Leaving => {}
            }
            self.show(context);
        } else if action == action_id(MORE) {
            self.turn_page(context, true);
            self.show(context);
        } else if action == action_id(PREVIOUS) {
            self.turn_page(context, false);
            self.show(context);
        } else if self.view == View::Bluetooth {
            if let Some(index) = self
                .devices
                .iter()
                .position(|device| action == action_id(&bluetooth_action(&device.address)))
            {
                self.choose_bluetooth(context, index);
            }
        } else if self.view == View::Wifi {
            if let Some(index) = self
                .networks
                .iter()
                .position(|network| action == action_id(&network_action(&network.ssid)))
            {
                self.choose_network(context, index);
            }
        }
    }

    #[allow(
        clippy::too_many_lines,
        reason = "one explicit dispatch table for every reading"
    )]
    fn on_device_result(
        &mut self,
        context: &mut Context,
        request: DeviceRequest,
        result: DeviceResult,
    ) {
        // The runtime ends the session rather than answer this, so an answer
        // is a host that refused or has no Kobo reader to go back to. Closing
        // Settings is as much of the button's promise as is left to keep.
        if matches!(request, DeviceRequest::ReturnToReader) {
            context.exit();
            return;
        }
        if matches!(
            request,
            DeviceRequest::ReadTimeZone | DeviceRequest::SetTimeZone { .. }
        ) {
            self.took_time_zone(&request, result);
            self.show(context);
            return;
        }
        // Any answer to a warmth that was set lets a waiting brightness
        // step go. Answers come back in the order they were asked for, so
        // the first is the one the step was waiting on.
        if matches!(request, DeviceRequest::SetWarmth { .. }) {
            self.release_held_level(context);
        }
        match result {
            DeviceResult::Bluetooth {
                available,
                enabled,
                devices,
                restart_on_exit,
            } => {
                self.bluetooth_state = RadioState::new(available, enabled);
                self.devices = devices;
                self.took_bluetooth_reading(&request);
                // Latched, so a later reading cannot withdraw a warning the
                // reader has already been shown.
                let started_before = self.restart_on_exit;
                self.restart_on_exit |= restart_on_exit;
                self.settled(Topic::Bluetooth);
                self.check_bluetooth_started(&request, available, enabled, started_before);
                if matches!(request, DeviceRequest::PairBluetooth { .. }) {
                    if let Some(Pending::ConnectAfterPair(address)) = self.pending.take() {
                        context.device().connect_bluetooth(address);
                    }
                }
            }
            DeviceResult::Wifi {
                available,
                enabled,
                connected_ssid,
                networks,
            } => {
                self.wifi_state = RadioState::new(available, enabled);
                self.connected_ssid = connected_ssid;
                if !networks.is_empty() || matches!(request, DeviceRequest::ScanWifi) {
                    self.networks = networks;
                }
                if matches!(request, DeviceRequest::ScanWifi) {
                    self.scans_heard = self.scans_heard.saturating_add(1);
                }
                if self.connected_ssid.is_some() {
                    self.join_failed = None;
                }
                self.settled(Topic::Wifi);
                self.took_wifi_reading(context, &request);
            }
            DeviceResult::BatteryDetail(detail) => {
                self.battery = Some(detail);
                self.settled(Topic::Battery);
            }
            DeviceResult::Frontlight { percent } => {
                self.took_light_level(context, &request, percent);
            }
            DeviceResult::Warmth { percent, steps } => {
                self.took_warmth(context, &request, percent, steps);
            }
            DeviceResult::AutoUpdate { cobalt, apps } => {
                self.auto_update = Some((cobalt, apps));
                self.choice_trouble = None;
            }
            DeviceResult::UpdateChannel(channel) => {
                self.took_update_channel(&request, channel);
                if std::mem::take(&mut self.check_when_known) {
                    self.check_for_update(context);
                }
                self.choice_trouble = None;
            }
            DeviceResult::Identity(identity) => {
                self.sleep_picture.colour = identity.colour_panel();
                self.identity = Some(identity);
                self.settled(Topic::About);
            }
            // A failure belongs to whatever was asked for.
            DeviceResult::Failed(error) => {
                self.took_trouble(&request, failure_words(error), None);
            }
            DeviceResult::Denied(reason) => {
                self.took_trouble(&request, refusal_words(reason), Some(reason));
            }
            DeviceResult::Done => match request {
                DeviceRequest::ReadBluetooth
                | DeviceRequest::SetBluetooth { .. }
                | DeviceRequest::ScanBluetooth
                | DeviceRequest::PairBluetooth { .. }
                | DeviceRequest::ConnectBluetooth { .. }
                | DeviceRequest::DisconnectBluetooth { .. }
                | DeviceRequest::ForgetBluetooth { .. } => context.device().read_bluetooth(),
                DeviceRequest::ReadWifi
                | DeviceRequest::SetWifi { .. }
                | DeviceRequest::ScanWifi
                | DeviceRequest::JoinWifi { .. }
                | DeviceRequest::DisconnectWifi => context.device().read_wifi(),
                DeviceRequest::Update { .. } => {
                    if let UpdateFlow::Installing { version } = self.update.clone() {
                        self.update = UpdateFlow::Installed { version };
                    }
                }
                _ => {}
            },
            DeviceResult::Granted { .. }
            | DeviceResult::Battery { .. }
            | DeviceResult::Cover { .. }
            | DeviceResult::Audio { .. }
            | DeviceResult::Dictionary { .. }
            | DeviceResult::Apps { .. }
            | DeviceResult::AppInstall { .. }
            | DeviceResult::AppLink(_)
            | DeviceResult::RemoteInstall(_)
            | DeviceResult::Library { .. }
            | DeviceResult::LibraryDocument { .. }
            | DeviceResult::LibraryRange { .. }
            | DeviceResult::AudioLibrary { .. }
            | DeviceResult::AudioDetail(_)
            | DeviceResult::Secrets { .. }
            // Answered above, before anything else looks at it.
            | DeviceResult::TimeZone { .. }
            | DeviceResult::Text(_) => {}
        }
        self.show(context);
    }

    /// A choice that cannot be read draws no switch, as an update choice the
    /// runtime would not read draws none.
    ///
    /// The switch is drawn once both the choice and the reader's default
    /// have answered, so a reader that sleeps in place by default never
    /// shows off for a moment and then on.
    fn on_load(&mut self, context: &mut Context, key: &str, result: StoreResult) {
        if matches!(
            key,
            kobo_policy::services::READER_ADDRESS | kobo_policy::storage::KEY
        ) {
            self.reader_answer(context, key, result);
            return;
        }
        if self.sleep_picture.on_load(key, &result) || self.awake_apps.on_load(key, &result) {
            self.show(context);
            return;
        }
        match (key, result) {
            (PRINTER, result) => {
                // Off unless the kept word is the one the runtime takes for
                // on. A read that was refused draws no switch: the runtime
                // reads the same file, and a switch here that could not say
                // what it reads would be a guess.
                self.printer = match result {
                    StoreResult::Loaded { value, .. } => Some(
                        value.is_some_and(|word| String::from_utf8_lossy(&word).trim() == "on"),
                    ),
                    _ => None,
                };
                if self.printer_save == SleepSave::Refused {
                    self.printer_save = SleepSave::Settled;
                }
                if matches!(self.view, View::Wifi | View::Transfer) {
                    self.show(context);
                }
                return;
            }
            (APPEARANCE, result) => {
                // A refused read, nothing kept, and a word nobody offered
                // are all a reader that is light, as the runtime reads them.
                let kept = match result {
                    StoreResult::Loaded { value, .. } => value,
                    _ => None,
                };
                let word = kept
                    .as_deref()
                    .map(String::from_utf8_lossy)
                    .unwrap_or_default();
                self.appearance = Some(
                    APPEARANCE_CHOICES
                        .iter()
                        .position(|(_, kept, _)| *kept == word.trim())
                        .unwrap_or(0),
                );
                if self.view == View::Light {
                    self.show(context);
                }
                return;
            }
            (SLEEP_AFTER, result) => {
                // A refused read is the runtime's own wait too: the runtime
                // reads the same file and falls back the same way.
                self.sleep_after = Some(match result {
                    StoreResult::Loaded { value, .. } => sleep_after_kept(value.as_deref()),
                    _ => SLEEP_AFTER_DEFAULT,
                });
                if self.sleep_after_save == SleepSave::Refused {
                    self.sleep_after_save = SleepSave::Settled;
                }
                if self.sleep_in_place.is_some() {
                    self.show(context);
                }
                return;
            }
            // Only the word the runtime takes for on is on, and a choice
            // that could not be read draws no switch, so the switch never
            // says anything the reader would not do.
            (LIVE | DEVELOPER_MODE, StoreResult::Loaded { value, .. }) => {
                let on =
                    Some(value.is_some_and(|word| String::from_utf8_lossy(&word).trim() == "on"));
                if key == LIVE {
                    self.live = on;
                } else {
                    self.developer_mode = on;
                    if self.developer_step == DeveloperStep::Refused {
                        self.developer_step = DeveloperStep::Settled;
                    }
                }
                if self.view == View::About {
                    self.show(context);
                }
                return;
            }
            (SLEEP_IN_PLACE, StoreResult::Loaded { value, .. }) => {
                self.sleep_choice = Some(
                    sleep_kept(value.as_deref()).map_or(SleepChoice::Unchosen, SleepChoice::Chosen),
                );
                if self.sleep_save == SleepSave::Refused {
                    self.sleep_save = SleepSave::Settled;
                }
            }
            (SLEEP_IN_PLACE_DEFAULT, result) => {
                self.sleep_default = Some(matches!(
                    result,
                    StoreResult::Loaded { value, .. } if sleep_kept(value.as_deref()) == Some(true)
                ));
            }
            _ => return,
        }
        if let (Some(choice), Some(default)) = (self.sleep_choice, self.sleep_default) {
            self.sleep_in_place = Some(match choice {
                SleepChoice::Chosen(on) => on,
                SleepChoice::Unchosen => default,
            });
            self.show(context);
        }
    }

    /// Shelf answers are all the sleeping picture's: Settings keeps nothing
    /// else on its shelf.
    fn on_shelf(&mut self, context: &mut Context, _name: &str, result: StoreResult) {
        if self.sleep_picture.on_shelf(context, &result) && self.view == View::SleepPicture {
            self.show(context);
        }
    }

    /// The shelf's list, the one store answer that carries no name.
    fn on_store(&mut self, context: &mut Context, result: StoreResult) {
        if self.sleep_picture.on_shelf(context, &result) && self.view == View::SleepPicture {
            self.show(context);
        }
    }

    fn on_save(&mut self, context: &mut Context, key: &str, result: StoreResult) {
        if key == sleep_picture::CHOICE {
            return;
        }
        if key == kobo_policy::awake::KEY {
            self.awake_apps.saved(&result);
            self.show(context);
            return;
        }
        if key == APPEARANCE {
            if matches!(result, StoreResult::Saved { .. }) {
                self.appearance_save = SleepSave::Settled;
            } else {
                self.appearance = self.appearance_kept;
                self.appearance_save = SleepSave::Refused;
            }
            self.show(context);
            return;
        }
        if key == SLEEP_AFTER {
            if matches!(result, StoreResult::Saved { .. }) {
                self.sleep_after_save = SleepSave::Settled;
            } else {
                self.sleep_after = self.sleep_after_kept;
                self.sleep_after_save = SleepSave::Refused;
            }
            self.show(context);
            return;
        }
        if key == LIVE {
            context.store().load(LIVE);
            return;
        }
        if key == DEVELOPER_MODE {
            if matches!(result, StoreResult::Saved { .. }) {
                self.developer_step = DeveloperStep::Settled;
            } else {
                self.developer_mode = self.developer_mode.map(|on| !on);
                self.developer_step = DeveloperStep::Refused;
            }
            self.show(context);
            return;
        }
        if key == PRINTER {
            if matches!(result, StoreResult::Saved { .. }) {
                self.printer_save = SleepSave::Settled;
            } else {
                self.printer = self.printer.map(|on| !on);
                self.printer_save = SleepSave::Refused;
            }
            self.show(context);
            return;
        }
        if key != SLEEP_IN_PLACE {
            return;
        }
        if matches!(result, StoreResult::Saved { .. }) {
            self.sleep_save = SleepSave::Settled;
        } else {
            self.sleep_in_place = self.sleep_in_place.map(|on| !on);
            self.sleep_save = SleepSave::Refused;
        }
        self.show(context);
    }

    fn on_task(&mut self, context: &mut Context, task: TaskId, outcome: TaskOutcome) {
        // A tick is not an answer to anything the application asked for, so it
        // is taken before the pending request is consulted.
        if self.view == View::SleepPicture && self.sleep_picture.resume(context, task) {
            self.show(context);
            return;
        }
        if self.scan_clock.on_task(context, task, &outcome) {
            if self.view == View::Wifi && self.wifi_state.enabled() {
                context.device().scan_wifi();
            }
            return;
        }
        if self.join_clock.on_task(context, task, &outcome) {
            if !matches!(outcome, TaskOutcome::Cancelled) {
                self.join_tick(context);
            }
            return;
        }
        if self.battery_clock.on_task(context, task, &outcome) {
            if self.view == View::Battery && !matches!(outcome, TaskOutcome::Cancelled) {
                context.device().read_battery_detail();
            }
            return;
        }

        if self.suggestion_task == Some(task) {
            self.suggestion_task = None;
            if let TaskOutcome::Completed(bytes) = outcome {
                self.took_suggestion(&bytes);
                if self.view == View::TimeZone {
                    self.show(context);
                }
            }
            return;
        }
        if self.update_task == Some(task) {
            self.update_task = None;
            match outcome {
                TaskOutcome::Completed(bytes) => self.took_update_reply(context, &bytes),
                TaskOutcome::Failed(TaskError::Offline) => {
                    self.check_failed(context, UpdateFlow::Offline);
                }
                TaskOutcome::Failed(error) => self.check_failed(
                    context,
                    UpdateFlow::Failed(check_failure_words(error).to_owned()),
                ),
                TaskOutcome::Cancelled => self.update = UpdateFlow::Idle,
            }
            self.show(context);
            return;
        }
        if self.delayed != Some(task) {
            return;
        }
        self.delayed = None;
        match outcome {
            TaskOutcome::Completed(_) => match self.pending.take() {
                Some(Pending::BluetoothRefresh) => context.device().read_bluetooth(),
                Some(Pending::WifiRefresh) => context.device().scan_wifi(),
                Some(Pending::ConnectAfterPair(_)) | None => {}
            },
            TaskOutcome::Failed(_) => {
                let topic = match self.pending {
                    Some(Pending::WifiRefresh) => Topic::Wifi,
                    _ => Topic::Bluetooth,
                };
                self.fail(topic, "The scan could not finish. Try again.");
            }
            TaskOutcome::Cancelled => {}
        }
        self.show(context);
    }
}

/// What Settings says when it was not allowed the network at all.
const NO_NETWORK_ALLOWED: &str =
    "Settings is not allowed to use the network in this version of Cobalt.";

/// A signal strength in the words a phone uses, not in decibel-milliwatts.
fn signal_words(dbm: i16) -> &'static str {
    match dbm {
        -60.. => "Strong signal",
        -70..=-61 => "Good signal",
        _ => "Weak signal",
    }
}

/// What a refused request means to the person holding the reader.
///
/// The protocol's own wording is written for whoever is debugging the
/// runtime ("not supported by this runtime on this hardware") and was shown
/// here as it came.
const fn refusal_words(reason: DenyReason) -> &'static str {
    match reason {
        DenyReason::NotDeclared | DenyReason::PolicyRejected => {
            "Cobalt did not allow Settings to do that."
        }
        DenyReason::WithheldForBattery => {
            "The battery is too low for that. Charge the reader, then try again."
        }
        DenyReason::Unsupported => "This version of Cobalt cannot do that on this reader.",
        DenyReason::Busy => "Something else is using that right now. Try again in a moment.",
    }
}

/// What a failed request means to the person holding the reader.
const fn failure_words(error: DeviceError) -> &'static str {
    match error {
        DeviceError::NotFound => {
            "That network or device was not found. Check that it is in range, then try again."
        }
        DeviceError::Authentication => {
            "The password or pairing was not accepted. Check it, then try again."
        }
        DeviceError::TimedOut => "That took too long. Try again.",
        DeviceError::Unreachable => "That could not be reached. Check Wi-Fi, then try again.",
        DeviceError::InvalidInput => "The answer could not be read. Try again later.",
        DeviceError::Backend => "The reader could not finish that. Try again.",
        DeviceError::Integrity => {
            "The download did not match what was published, so it was not used. Try again later."
        }
    }
}

/// Why asking for the newest release failed, with what to do.
const fn check_failure_words(error: TaskError) -> &'static str {
    match error {
        TaskError::Offline => "This reader is not on Wi-Fi. Join a network, then check again.",
        TaskError::Unreachable | TaskError::TimedOut => {
            "The update server did not answer. Check that Wi-Fi reaches the internet, then try again."
        }
        TaskError::RateLimited(_) => {
            "The update server asked this reader to wait. Try again in an hour."
        }
        // Cobalt itself refused the request. A server that refuses it says
        // Unauthorized, and is not Settings being kept off the network.
        TaskError::Denied => NO_NETWORK_ALLOWED,
        TaskError::NoCredential | TaskError::Unauthorized => {
            "The update server refused to answer. Try again later."
        }
        TaskError::NotFound | TaskError::TooLarge => {
            "The list of updates could not be read. Try again later."
        }
    }
}

// A scanner can reorder rows between a drawn tap and its callback. Bind each
// action to the identity the user saw, rather than its old list position.
fn bluetooth_action(address: &str) -> String {
    format!("bt-device-{address}")
}
fn network_action(ssid: &str) -> String {
    format!("wifi-network-{ssid}")
}

struct SettingsRow {
    section: Option<&'static str>,
    action: String,
    title: String,
    summary: String,
    /// The summary as pagination measures it.
    measure: String,
    lead: RowLead,
}

impl SettingsRow {
    fn new(
        section: Option<&'static str>,
        action: impl Into<String>,
        title: impl Into<String>,
        summary: impl Into<String>,
        glyph: Glyph,
    ) -> Self {
        let summary = summary.into();
        Self {
            section,
            action: action.into(),
            title: title.into(),
            measure: summary.clone(),
            summary,
            lead: glyph.into(),
        }
    }

    /// Measures the row as `widest` when that is longer than what it says
    /// now, which keeps every row on its page as the summary changes.
    fn measured_as(mut self, widest: &str) -> Self {
        if widest.chars().count() > self.measure.chars().count() {
            widest.clone_into(&mut self.measure);
        }
        self
    }

    fn as_row(&self) -> (&str, &str, &str, RowLead) {
        (&self.action, &self.title, &self.summary, self.lead)
    }
}

fn list_pages(
    context: &Context,
    rows: &[SettingsRow],
    nav_bar: bool,
    prefix: ScreenBuilder,
) -> Vec<Vec<usize>> {
    let measured: Vec<_> = rows
        .iter()
        .map(|row| (row.title.as_str(), row.summary.as_str()))
        .collect();
    context.paginate_rows_under(
        &measured,
        nav_bar,
        kobo_sdk::Position::AtTheFoot,
        &prefix.build(),
    )
}

fn page_controls(screen: ScreenBuilder, page: usize, pages: usize) -> ScreenBuilder {
    if pages > 1 {
        screen.page_turns(PREVIOUS, MORE).page_position(
            u16::try_from(page + 1).unwrap_or(u16::MAX),
            u16::try_from(pages).unwrap_or(u16::MAX),
        )
    } else {
        screen
    }
}

/// The newest published release, as its assets name this device's download.
#[derive(Clone, Debug, Eq, PartialEq)]
struct Release {
    version: String,
    /// Where the installable archive is.
    archive: String,
    /// Where the signed canonical release manifest is.
    manifest: String,
    /// Where the manifest's raw detached Ed25519 signature is.
    signature: String,
    /// What the release's description says it changes. Nothing here is
    /// signed or checked, and nothing depends on it: it is words for the
    /// owner to read before choosing, and an empty list changes nothing.
    notes: Vec<Note>,
}

impl Release {
    /// The release with the changes its description lists, read from the
    /// feed entry it came from.
    fn described_by(self, value: &Value) -> Self {
        Self {
            notes: value
                .get("body")
                .and_then(Value::as_str)
                .map(release_notes::parse)
                .unwrap_or_default(),
            ..self
        }
    }

    /// Strictly newer, so the same version and anything unparseable both
    /// answer no and nothing is offered.
    fn newer_than(&self, installed: &str) -> bool {
        match (numbers(&self.version), numbers(installed)) {
            (Some(latest), Some(installed)) => latest > installed,
            _ => false,
        }
    }

    fn older_than(&self, installed: &str) -> bool {
        match (numbers(&self.version), numbers(installed)) {
            (Some(latest), Some(installed)) => latest < installed,
            _ => false,
        }
    }
}

fn numbers(version: &str) -> Option<(u64, u64, u64)> {
    let mut parts = version.split('.').map(str::parse::<u64>);
    match (parts.next(), parts.next(), parts.next(), parts.next()) {
        (Some(Ok(major)), Some(Ok(minor)), Some(Ok(patch)), None) => Some((major, minor, patch)),
        _ => None,
    }
}

fn archive_name(version: &str) -> String {
    format!("cobalt-{version}-KoboRoot.tgz")
}

/// Reads the newest release from what the first way of looking brings: the
/// signed manifest of the newest stable release, or the feed of releases.
///
/// The manifest is read here for its version alone. It is fetched again from
/// the release's own folder and checked there with its signature.
fn published_release(body: &str, channel: UpdateChannel) -> Result<Release, String> {
    let (found, description) = match channel {
        UpdateChannel::Stable => kobo_app_store::ReleaseManifest::parse(body.as_bytes())
            .ok()
            .and_then(|manifest| Published::at(published::STABLE_TAG, &manifest.version))
            .map(|found| (found, String::new())),
        UpdateChannel::Beta => published::newest_beta(body),
    }
    .ok_or_else(|| "The update server sent something that is not an update.".to_owned())?;
    Ok(Release {
        version: found.version,
        archive: found.archive,
        manifest: found.manifest,
        signature: found.signature,
        notes: release_notes::parse(&description),
    })
}

/// Reads the selected GitHub release feed down to the two URLs this device
/// needs. Beta selection is by numeric version rather than response order.
fn latest_release(body: &str, channel: UpdateChannel) -> Result<Release, String> {
    // A reply that filled its window and then failed to parse is a window
    // into a longer feed, not a broken one, and telling the reader their
    // release list is unreadable rubbish sends them looking for a fault at
    // GitHub that is not there.
    let value = kobo_json::parse(body).map_err(|_| {
        if body.len() >= release_window(channel) as usize {
            "The list of updates is longer than this reader can read.".to_owned()
        } else {
            "The update server sent something that is not an update.".to_owned()
        }
    })?;
    match channel {
        UpdateChannel::Stable => stable_release(&value),
        // The notes are those of the one release that would be installed,
        // read after it is chosen. A reader several betas behind is offered
        // the newest, and the page says what is new in that version only:
        // the changes of the betas it skips were each written against the
        // one before, and laid end to end they would describe features
        // twice, half finished and then finished, under a version number
        // that is not the one in any of them.
        UpdateChannel::Beta => value
            .as_array()
            .and_then(|releases| {
                releases
                    .iter()
                    .filter_map(|entry| {
                        release_value(entry, "beta-v", true).map(|release| (release, entry))
                    })
                    .max_by_key(|(release, _)| numbers(&release.version))
            })
            .map(|(release, entry)| release.described_by(entry))
            .ok_or_else(|| "There is no beta update for this reader yet.".to_owned()),
    }
}

fn stable_release(value: &Value) -> Result<Release, String> {
    let tag = value
        .get("tag_name")
        .and_then(Value::as_str)
        .ok_or_else(|| "The newest release does not name a version.".to_owned())?;
    let version = tag
        .strip_prefix('v')
        .filter(|version| numbers(version).is_some())
        .ok_or_else(|| "The newest release does not name a valid version.".to_owned())?
        .to_owned();
    let empty = [];
    let assets = value
        .get("assets")
        .and_then(Value::as_array)
        .unwrap_or(&empty);
    let url_of = |name: &str| {
        assets
            .iter()
            .find(|asset| asset.get("name").and_then(Value::as_str) == Some(name))
            .and_then(|asset| asset.get("browser_download_url"))
            .and_then(Value::as_str)
            .filter(|url| valid_release_url(url))
            .map(str::to_owned)
    };
    let archive = url_of(&archive_name(&version))
        .ok_or_else(|| "The newest release has no download for this reader.".to_owned())?;
    let manifest = url_of("cobalt-host-manifest.txt")
        .ok_or_else(|| "The newest release publishes no signed metadata.".to_owned())?;
    let signature = url_of("cobalt-host-manifest.txt.sig")
        .ok_or_else(|| "The newest release publishes no metadata signature.".to_owned())?;
    Ok(Release {
        version,
        archive,
        manifest,
        signature,
        notes: Vec::new(),
    }
    .described_by(value))
}

fn release_value(value: &Value, tag_prefix: &str, prerelease: bool) -> Option<Release> {
    if value.get("draft").and_then(Value::as_bool).unwrap_or(false)
        || value
            .get("prerelease")
            .and_then(Value::as_bool)
            .unwrap_or(false)
            != prerelease
    {
        return None;
    }
    let version = value
        .get("tag_name")
        .and_then(Value::as_str)?
        .strip_prefix(tag_prefix)?
        .to_owned();
    numbers(&version)?;
    let assets = value.get("assets").and_then(Value::as_array)?;
    let url_of = |name: &str| {
        assets
            .iter()
            .find(|asset| asset.get("name").and_then(Value::as_str) == Some(name))
            .and_then(|asset| asset.get("browser_download_url"))
            .and_then(Value::as_str)
            .filter(|url| valid_release_url(url))
            .map(str::to_owned)
    };
    Some(Release {
        archive: url_of(&archive_name(&version))?,
        manifest: url_of("cobalt-host-manifest.txt")?,
        signature: url_of("cobalt-host-manifest.txt.sig")?,
        version,
        notes: Vec::new(),
    })
}

fn valid_release_url(url: &str) -> bool {
    url.starts_with("https://") && url.len() <= kobo_sdk::MAX_URL_LEN
}

fn verified_device_digest(release: &Release, manifest: &[u8], signature: &str) -> Option<String> {
    let manifest = kobo_app_store::verify_release_manifest(manifest, signature).ok()?;
    device_digest_from_manifest(release, &manifest)
}

fn device_digest_from_manifest(
    release: &Release,
    manifest: &kobo_app_store::ReleaseManifest,
) -> Option<String> {
    if manifest.version != release.version {
        return None;
    }
    let device = manifest.device()?;
    (device.name == archive_name(&release.version)).then(|| device.sha256.clone())
}

/// Hours and minutes, because "412 minutes" is arithmetic a reader should not
/// have to do standing up.
fn format_minutes(minutes: u32) -> String {
    let (hours, rest) = (minutes / 60, minutes % 60);
    match (hours, rest) {
        (0, rest) => format!("{rest} min"),
        (hours, 0) => format!("{hours} h"),
        (hours, rest) => format!("{hours} h {rest} min"),
    }
}

/// Tenths of a degree to one decimal place, without floating point: this
/// codebase has none and a division plus a remainder says the same thing.
fn format_temperature(decidegrees: i32) -> String {
    format!("{}.{} °C", decidegrees / 10, (decidegrees % 10).abs())
}

fn format_volts(microvolts: i32) -> String {
    let millivolts = microvolts / 1000;
    format!(
        "{}.{:02} V",
        millivolts / 1000,
        (millivolts % 1000).abs() / 10
    )
}

/// Signed, because the sign is the reading: a negative current is the pack
/// being drained and a positive one is it being filled.
fn format_amps(microamps: i32) -> String {
    format!("{} mA", microamps / 1000)
}

fn format_charge(microamp_hours: i32) -> String {
    format!("{} mAh", microamp_hours / 1000)
}

fn main() -> ExitCode {
    match kobo_sdk::run("settings", Settings::default()) {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("settings: {error}");
            ExitCode::FAILURE
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{
        LightState, RadioState, Settings, Topic, View, WarmthLevel, WarmthState, ZoneChoice,
        AUTO_APPS, AUTO_COBALT, CANCEL_CHANNEL, CHANNEL_BETA, CHANNEL_STABLE, CONFIRM_CHANNEL,
        MORE, PREVIOUS, RESCAN, TOGGLE, VERSION,
    };
    use kobo_sdk::{
        action_id, BannerLevel, BatteryDetail, BluetoothDevice, BluetoothDeviceKind, Chrome,
        ControlState, DenyReason, DeviceIdentity, DeviceRequest, DeviceResult, Emphasis, Node,
        UpdateChannel, WifiNetwork, CLARA_BW_METRICS,
    };

    fn bluetooth_device(index: usize) -> BluetoothDevice {
        BluetoothDevice {
            address: format!("AA:BB:CC:DD:EE:{index:02X}"),
            name: format!("Device {index}"),
            kind: BluetoothDeviceKind::Audio,
            paired: index % 2 == 0,
            connected: index == 0,
        }
    }

    /// The rows of the time zone list: what each is labelled, which is
    /// chosen, and which page is showing.
    fn zone_rows(screen: &kobo_sdk::Screen) -> (Vec<String>, Option<u16>, u16) {
        screen
            .nodes
            .iter()
            .find_map(|node| match node {
                Node::Options {
                    options,
                    selected,
                    page,
                    ..
                } => Some((
                    options.iter().map(|option| option.label.clone()).collect(),
                    *selected,
                    *page,
                )),
                _ => None,
            })
            .expect("the list of cities")
    }

    #[test]
    fn the_time_zone_row_waits_for_a_runtime_that_keeps_one() {
        let home = |time_zone| {
            format!(
                "{:?}",
                Settings {
                    time_zone,
                    ..Settings::default()
                }
                .home()
            )
        };
        assert!(!home(ZoneChoice::Unread).contains("Time zone"));
        assert!(home(ZoneChoice::Unset).contains("Not set"));
        let kolkata = kobo_policy::zones::find("Asia/Kolkata").expect("on the list");
        assert!(home(ZoneChoice::City(kolkata)).contains("Kolkata"));
    }

    fn lays_out_action(screen: &kobo_sdk::Screen, name: &str) -> bool {
        screen
            .layout_with(&CLARA_BW_METRICS, &Chrome::with_back(true))
            .rect_of_action(action_id(name))
            .is_some()
    }

    #[test]
    fn a_region_shows_only_its_cities_and_opens_on_the_page_of_the_chosen_one() {
        use kobo_sdk::AppRunner;
        let london = kobo_policy::zones::find("Europe/London").expect("on the list");
        let mut runner = AppRunner::new(Settings {
            time_zone: ZoneChoice::City(london),
            ..Settings::default()
        });
        let commands = runner.action(action_id(super::TIME_ZONE));
        assert!(
            !commands
                .iter()
                .any(|command| matches!(command, kobo_sdk::Command::Spawn { .. })),
            "the network is asked only when no zone is chosen"
        );
        let regions = runner.app().time_zones();
        assert!(regions.validate(&CLARA_BW_METRICS).is_empty());
        assert!(
            format!("{regions:?}").contains("London"),
            "the region names the city chosen in it"
        );
        assert!(!lays_out_action(&regions, super::SUGGESTED_ZONE));
        runner.action(action_id("zone-region-4"));
        assert_eq!(runner.app().view, View::TimeZoneCities(4));
        let screen = runner.app().region_screen(&kobo_sdk::Context::default(), 4);
        let issues = screen.validate(&CLARA_BW_METRICS);
        assert!(issues.is_empty(), "{issues:?}");
        let (labels, selected, page) = zone_rows(&screen);
        assert!(labels.contains(&"Reykjavík".to_owned()));
        assert!(!labels.contains(&"Kolkata".to_owned()));
        assert!(labels
            .iter()
            .all(|label| !label.contains('/') && !label.contains("UTC") && !label.contains('+')));
        let at = labels
            .iter()
            .position(|label| label == "London")
            .expect("London");
        assert_eq!(selected.map(usize::from), Some(at));
        let per_page = kobo_sdk::options_per_page(&CLARA_BW_METRICS, false);
        assert_eq!(usize::from(page), at / per_page);
        runner.action(kobo_sdk::ActionId::BACK);
        assert_eq!(runner.app().view, View::TimeZone);
        runner.action(kobo_sdk::ActionId::BACK);
        assert_eq!(runner.app().view, View::Home);
    }

    #[test]
    fn every_region_fits_the_panel_page_by_page() {
        let settings = Settings {
            time_zone: ZoneChoice::Unset,
            ..Settings::default()
        };
        for (region, name) in kobo_policy::zones::REGIONS.iter().enumerate() {
            let pages = Settings::zone_pages(&kobo_sdk::Context::default(), region);
            assert!(pages <= 8, "{name} has {pages} pages");
            let screen = settings.region_screen(&kobo_sdk::Context::default(), region);
            assert!(screen.validate(&CLARA_BW_METRICS).is_empty());
        }
    }

    #[test]
    fn the_network_suggests_a_city_first_and_one_tap_keeps_it() {
        use kobo_sdk::{AppRunner, Command, TaskOutcome};
        let mut runner = AppRunner::new(Settings {
            time_zone: ZoneChoice::Unset,
            ..Settings::default()
        });
        let commands = runner.action(action_id(super::TIME_ZONE));
        let task = commands
            .iter()
            .find_map(|command| match command {
                Command::Spawn { task, .. } => Some(*task),
                _ => None,
            })
            .expect("the network is asked");
        runner.task_outcome(task, TaskOutcome::Completed(b"Asia/Kolkata\n".to_vec()));
        let screen = runner.app().time_zones();
        assert!(screen.validate(&CLARA_BW_METRICS).is_empty());
        assert!(lays_out_action(&screen, super::SUGGESTED_ZONE));
        assert!(format!("{screen:?}").contains("Kolkata"));
        let kept = runner.action(action_id(super::SUGGESTED_ZONE));
        assert!(kept.iter().any(|command| matches!(
            command,
            Command::Device(DeviceRequest::SetTimeZone { zone }) if zone == "Asia/Kolkata"
        )));
        runner.device_result(DeviceResult::TimeZone {
            zone: Some("Asia/Kolkata".to_owned()),
            offset_minutes: 330,
        });
        assert_eq!(runner.app().view, View::Home);
        assert_eq!(
            runner.app().time_zone.city().map(|zone| zone.city),
            Some("Kolkata")
        );
    }

    #[test]
    fn a_lookup_that_fails_or_names_no_city_leaves_the_plain_list() {
        use kobo_sdk::{AppRunner, Command, TaskError, TaskOutcome};
        for outcome in [
            TaskOutcome::Failed(TaskError::RateLimited(60)),
            TaskOutcome::Completed(br#"{"error": "quota"}"#.to_vec()),
            TaskOutcome::Completed(b"Mars/Olympus_Mons".to_vec()),
        ] {
            let mut runner = AppRunner::new(Settings {
                time_zone: ZoneChoice::Unset,
                ..Settings::default()
            });
            let task = runner
                .action(action_id(super::TIME_ZONE))
                .iter()
                .find_map(|command| match command {
                    Command::Spawn { task, .. } => Some(*task),
                    _ => None,
                })
                .expect("the network is asked");
            runner.task_outcome(task, outcome);
            let screen = runner.app().time_zones();
            assert!(!lays_out_action(&screen, super::SUGGESTED_ZONE));
            assert!(lays_out_action(&screen, "zone-region-0"));
            assert!(
                !drawn_words(&screen).contains("could not"),
                "nothing is said about it"
            );
        }
    }

    #[test]
    fn a_city_the_runtime_would_not_keep_is_said_over_the_list() {
        use kobo_sdk::AppRunner;
        let mut runner = AppRunner::new(Settings {
            time_zone: ZoneChoice::Unset,
            suggestion_asked: true,
            ..Settings::default()
        });
        runner.action(action_id(super::TIME_ZONE));
        runner.action(action_id("zone-region-0"));
        runner.action(action_id("zone-0"));
        runner.device_result(DeviceResult::Failed(kobo_sdk::DeviceError::Backend));
        assert_eq!(runner.app().view, View::TimeZoneCities(0));
        let screen = runner.app().region_screen(&kobo_sdk::Context::default(), 0);
        assert!(screen.nodes.iter().any(|node| matches!(
            node,
            Node::Banner { level: BannerLevel::Error, text, .. } if text.contains("could not be saved")
        )));
    }

    #[test]
    fn the_home_page_names_the_channel_and_links_to_about() {
        let settings = Settings {
            auto_update: Some((true, true)),
            update_channel: Some(UpdateChannel::Beta),
            ..Settings::default()
        };
        let rendered = format!("{:?}", settings.home());
        assert!(rendered.contains("About"), "{rendered}");
        assert!(rendered.contains("Beta") && rendered.contains("Storage"));
        assert_eq!(Settings::default().update_summary(), "Not checked yet");
    }

    #[test]
    fn the_update_screen_leads_to_the_channel_and_both_automatic_update_switches() {
        let settings = Settings {
            view: View::UpdateOptions,
            auto_update: Some((true, false)),
            update_channel: Some(UpdateChannel::Beta),
            ..Settings::default()
        };
        let row = settings
            .update()
            .layout_with(&CLARA_BW_METRICS, &Chrome::with_back(true))
            .rect_of_action(action_id(super::UPDATE_OPTIONS));
        assert!(row.is_some());
        assert_eq!(
            settings.update_options_summary().as_deref(),
            Some("Beta · Cobalt updates automatically")
        );
        let screen = settings.update_options();
        let issues = screen.validate(&CLARA_BW_METRICS);
        assert!(issues.is_empty(), "{issues:?}");
        let layout = screen.layout_with(&CLARA_BW_METRICS, &Chrome::with_back(true));
        assert!(layout.rect_of_action(action_id(AUTO_COBALT)).is_some());
        assert!(layout.rect_of_action(action_id(AUTO_APPS)).is_some());
        assert!(layout.rect_of_action(action_id(CHANNEL_STABLE)).is_some());
        assert!(layout.rect_of_action(action_id(CHANNEL_BETA)).is_some());
        // Each switch is drawn by the runtime from the runtime's own answer.
        let switches: Vec<_> = screen
            .nodes
            .iter()
            .filter_map(|node| match node {
                Node::Toggle { label, on, .. } => Some((label.as_str(), *on)),
                _ => None,
            })
            .collect();
        assert_eq!(
            switches,
            [
                ("Update Cobalt automatically", true),
                ("Update apps automatically", false)
            ]
        );
        assert!(screen.nodes.iter().any(|node| matches!(
            node,
            Node::Options {
                selected: Some(1),
                ..
            }
        )));
        // The channels and the switches are each headed as a section, as
        // every other group in Settings is.
        let sections: Vec<_> = screen
            .nodes
            .iter()
            .filter_map(|node| match node {
                Node::Section { title, .. } => Some(title.as_str()),
                _ => None,
            })
            .collect();
        assert_eq!(sections, ["Update channel", "Automatic updates"]);
        let text = drawn_words(&screen);

        assert!(text.contains("Switching back"), "{text}");
        assert!(text.contains("keeps your apps and data"), "{text}");
        assert!(!text.contains("state, and secrets"), "{text}");
    }

    #[test]
    fn changing_update_channels_has_an_explicit_confirmation_screen() {
        for (current, chosen) in [
            (UpdateChannel::Stable, "Beta"),
            (UpdateChannel::Beta, "Stable"),
        ] {
            let settings = Settings {
                view: View::UpdateChannelConfirm,
                update_channel: Some(current),
                ..Settings::default()
            };
            let screen = settings.update_channel_confirmation();
            let issues = screen.validate(&CLARA_BW_METRICS);
            assert!(issues.is_empty(), "{issues:?}");
            let layout = screen.layout_with(&CLARA_BW_METRICS, &Chrome::with_back(true));
            assert!(layout.rect_of_action(action_id(CONFIRM_CHANNEL)).is_some());
            assert!(layout.rect_of_action(action_id(CANCEL_CHANNEL)).is_some());
            let text = text_of(&screen);
            assert!(facts_of(&screen).contains(&format!("Cobalt {VERSION}")));
            assert!(text.contains(chosen), "{text}");
            assert!(text.contains("are kept"), "{text}");
            assert!(!text.contains("metadata"), "{text}");
        }
    }

    #[test]
    fn the_switches_wait_for_the_runtime_to_answer_before_being_drawn() {
        let settings = Settings {
            view: View::Update,
            ..Settings::default()
        };
        let update = settings
            .update()
            .layout_with(&CLARA_BW_METRICS, &Chrome::with_back(true));
        assert!(update
            .rect_of_action(action_id(super::UPDATE_OPTIONS))
            .is_none());
        let layout = settings
            .update_options()
            .layout_with(&CLARA_BW_METRICS, &Chrome::with_back(true));
        assert!(layout.rect_of_action(action_id(AUTO_COBALT)).is_none());
        assert!(layout.rect_of_action(action_id(AUTO_APPS)).is_none());
        assert!(layout.rect_of_action(action_id(CHANNEL_BETA)).is_none());
    }

    #[test]
    fn an_installed_beta_ahead_of_stable_is_not_reported_as_the_stable_version() {
        let settings = Settings {
            view: View::Update,
            update: super::UpdateFlow::Ahead {
                latest: "0.3.1".to_owned(),
            },
            ..Settings::default()
        };
        let text = drawn_words(&settings.update());
        assert!(text.contains("Newer than 0.3.1"));
        assert!(text.contains("on this channel"));
        assert!(!text.contains("it is what this reader is running"));
    }

    #[test]
    fn changing_channels_clears_only_status_from_the_previous_channel() {
        let mut settings = Settings {
            update: super::UpdateFlow::Ahead {
                latest: "0.3.1".to_owned(),
            },
            ..Settings::default()
        };
        settings.took_update_channel(&DeviceRequest::ReadUpdateChannel, UpdateChannel::Stable);
        assert!(matches!(settings.update, super::UpdateFlow::Ahead { .. }));

        settings.took_update_channel(
            &DeviceRequest::SetUpdateChannel {
                channel: UpdateChannel::Beta,
            },
            UpdateChannel::Beta,
        );
        assert_eq!(settings.update_channel, Some(UpdateChannel::Beta));
        assert_eq!(settings.update, super::UpdateFlow::Idle);
    }

    #[test]
    fn a_radio_the_runtime_cannot_read_stops_saying_it_is_being_checked() {
        // The bug this pins: only a successful reading moved a radio off
        // Unknown, and Unknown draws as "Checking...". On hardware whose
        // Bluetooth this runtime cannot drive, the home row promised a
        // reading for the rest of the session while the banner under it
        // already said the reading would never come.
        let mut settings = Settings::default();
        assert_eq!(settings.bluetooth_state, RadioState::Unknown);
        let before = format!("{:?}", settings.home());
        assert!(before.contains("Checking"), "{before}");

        settings.settle_unreadable_radio(Topic::Bluetooth, DenyReason::Unsupported);

        assert_eq!(settings.bluetooth_state, RadioState::Unsupported);
        let after = format!("{:?}", settings.home());
        assert!(after.contains("Unavailable"), "{after}");
    }

    #[test]
    fn a_refused_bluetooth_reading_settles_the_row_through_the_runtime() {
        // Driven through on_device_result rather than the helper, because the
        // helper passing proves only that the helper works: the defect was
        // that the refusal never reached a state change at all, and a test
        // that calls the transition directly would pass with the call site
        // deleted.
        use kobo_sdk::AppRunner;
        let mut runner = AppRunner::new(Settings::default());
        runner.start();
        assert_eq!(runner.app().bluetooth_state, RadioState::Unknown);

        // read_bluetooth is the first reading refresh asks for, so the first
        // answer delivered is the one it is matched to.
        runner.device_result(DeviceResult::Denied(DenyReason::Unsupported));

        assert_eq!(runner.app().bluetooth_state, RadioState::Unsupported);
        let home = format!("{:?}", runner.app().home());
        assert!(home.contains("Unavailable"), "{home}");
        // The refusal is about the runtime, so the screen must not go on to
        // claim the hardware is missing: this reader may well have a radio
        // the runtime has simply not brought up.
        let screen = drawn_words(&runner.app().bluetooth());
        assert!(
            screen.contains("This version of Cobalt cannot use Bluetooth on this reader."),
            "{screen}"
        );
        assert!(!screen.contains("has no Bluetooth"), "{screen}");
    }

    #[test]
    fn a_radio_that_merely_failed_once_is_still_worth_reading_again() {
        // The narrower half of the same fix: a refusal for any other reason
        // may yet be followed by a reading that succeeds, so the row must not
        // claim the hardware is absent on the strength of one refusal.
        let mut settings = Settings::default();

        settings.settle_unreadable_radio(Topic::Bluetooth, DenyReason::Busy);

        assert_eq!(settings.bluetooth_state, RadioState::Unknown);
    }

    #[test]
    fn a_reader_with_no_bluetooth_hardware_is_told_so_without_a_dead_end_toggle() {
        // The bug this pins: a toggle drawn regardless of hardware invited
        // the one action that could never succeed, and only failed once
        // tapped, on a Libra H2O with no Bluetooth radio at all.
        let settings = Settings {
            bluetooth_state: RadioState::Unavailable,
            ..Settings::default()
        };
        let screen = settings.bluetooth();
        let issues = screen.validate(&CLARA_BW_METRICS);
        assert!(issues.is_empty(), "{issues:?}");
        assert!(drawn_words(&screen).contains("This reader has no Bluetooth."));
        let layout = screen.layout_with(&CLARA_BW_METRICS, &Chrome::with_back(true));
        assert!(layout.rect_of_action(action_id(TOGGLE)).is_none());
    }

    #[test]
    fn a_reader_with_no_wifi_hardware_is_told_so_without_a_dead_end_toggle() {
        let settings = Settings {
            wifi_state: RadioState::Unavailable,
            ..Settings::default()
        };
        let screen = settings.wifi();
        let issues = screen.validate(&CLARA_BW_METRICS);
        assert!(issues.is_empty(), "{issues:?}");
        assert!(drawn_words(&screen).contains("This reader has no Wi-Fi."));
        let layout = screen.layout_with(&CLARA_BW_METRICS, &Chrome::with_back(true));
        assert!(layout.rect_of_action(action_id(TOGGLE)).is_none());
    }

    /// The bug this pins: `RadioState::Unavailable` is also the enum's
    /// default before the first `read_bluetooth`/`read_wifi` reply, and what
    /// a denied or failed read leaves it as. Before `Unknown` existed as a
    /// separate state, both screens above claimed the reader's hardware
    /// outright had no radio during that window -- true only once a
    /// successful reply has actually said so.
    #[test]
    fn a_radio_with_no_answer_yet_is_not_claimed_absent() {
        let settings = Settings::default();
        assert_eq!(settings.bluetooth_state, RadioState::Unknown);
        assert_eq!(settings.wifi_state, RadioState::Unknown);
        let bluetooth = settings.bluetooth();
        assert!(!text_of(&bluetooth).contains("no Bluetooth hardware"));
        let wifi = settings.wifi();
        assert!(!text_of(&wifi).contains("no Wi-Fi hardware"));
    }

    #[test]
    fn a_failed_bluetooth_read_leaves_hardware_state_unknown_not_absent() {
        let mut settings = Settings::default();
        settings.fail(super::Topic::Bluetooth, "backend unavailable");
        assert_eq!(settings.bluetooth_state, RadioState::Unknown);
        assert!(!text_of(&settings.bluetooth()).contains("no Bluetooth hardware"));
    }

    #[test]
    fn a_full_bluetooth_scan_keeps_every_drawn_action_on_the_panel() {
        let settings = Settings {
            bluetooth_state: RadioState::On,
            devices: (0..10).map(bluetooth_device).collect(),
            ..Settings::default()
        };
        let screen = settings.bluetooth();
        let issues = screen.validate(&CLARA_BW_METRICS);
        assert!(issues.is_empty(), "{issues:?}");
        let layout = screen.layout_with(&CLARA_BW_METRICS, &Chrome::with_back(true));
        assert!(layout.rect_of_action(action_id(RESCAN)).is_some());
        assert!(layout.rect_of_action(action_id(MORE)).is_some());
    }

    #[test]
    fn a_full_wifi_scan_keeps_every_drawn_action_on_the_panel() {
        let settings = Settings {
            wifi_state: RadioState::On,
            connected_ssid: Some("Network 0".to_owned()),
            networks: (0..10)
                .map(|index| WifiNetwork {
                    ssid: format!("Network {index}"),
                    signal_dbm: -40 - i16::try_from(index).unwrap_or_default(),
                    secured: true,
                    connected: index == 0,
                })
                .collect(),
            ..Settings::default()
        };
        let screen = settings.wifi();
        let issues = screen.validate(&CLARA_BW_METRICS);
        assert!(issues.is_empty(), "{issues:?}");
        let layout = screen.layout_with(&CLARA_BW_METRICS, &Chrome::with_back(true));
        assert!(layout.rect_of_action(action_id(MORE)).is_some());
        assert!(layout.rect_of_action(action_id(PREVIOUS)).is_none());
    }

    /// The bug this pins: the way on wrapped, so the last page of networks
    /// offered a page that was not there and called going back to the first
    /// one "More".
    #[test]
    fn the_last_page_of_networks_offers_only_the_way_back() {
        let mut settings = Settings {
            wifi_state: RadioState::On,
            networks: (0..10)
                .map(|index| WifiNetwork {
                    ssid: format!("Network {index}"),
                    signal_dbm: -40,
                    secured: true,
                    connected: false,
                })
                .collect(),
            ..Settings::default()
        };
        settings.wifi_page = settings.wifi_pages(&kobo_sdk::Context::default()).len() - 1;
        let layout = settings
            .wifi()
            .layout_with(&CLARA_BW_METRICS, &Chrome::with_back(true));
        assert!(layout.rect_of_action(action_id(PREVIOUS)).is_some());
        assert!(layout.rect_of_action(action_id(MORE)).is_none());
    }

    /// The bug this pins: an empty list said "No networks found yet" the
    /// instant the screen opened, before the radio had been asked anything.
    /// The screen scans on its own now, so it has to say which of the two
    /// situations it is in.
    #[test]
    fn an_empty_wifi_list_says_whether_it_is_still_looking() {
        let looking = Settings {
            wifi_state: RadioState::On,
            scans_heard: 0,
            ..Settings::default()
        };
        // The first answer reports the scan before it, which can be empty,
        // so one empty answer is still looking.
        let once = Settings {
            wifi_state: RadioState::On,
            scans_heard: 1,
            ..Settings::default()
        };
        let settled = Settings {
            wifi_state: RadioState::On,
            scans_heard: 2,
            ..Settings::default()
        };
        assert!(drawn_words(&looking.wifi()).contains("Looking for networks"));
        assert!(drawn_words(&once.wifi()).contains("Looking for networks"));
        assert!(drawn_words(&settled.wifi()).contains("No networks found yet"));

        // And neither offers a Scan button, because pressing one would ask
        // for what is already happening every five seconds.
        let layout = looking
            .wifi()
            .layout_with(&CLARA_BW_METRICS, &Chrome::with_back(true));
        assert!(layout.rect_of_action(action_id(RESCAN)).is_none());
    }

    /// Every word the panel draws for a screen, banners and rows included.
    fn drawn_words(screen: &kobo_sdk::Screen) -> String {
        screen
            .layout_with(&CLARA_BW_METRICS, &Chrome::with_back(true))
            .nodes
            .iter()
            .flat_map(|node| node.text_lines.clone())
            .collect::<Vec<_>>()
            .join(" ")
    }

    fn text_of(screen: &kobo_sdk::Screen) -> String {
        screen
            .nodes
            .iter()
            .filter_map(|node| match node {
                kobo_sdk::Node::Text { text, .. } => Some(text.clone()),
                _ => None,
            })
            .collect::<Vec<_>>()
            .join(" ")
    }

    fn facts_of(screen: &kobo_sdk::Screen) -> String {
        screen
            .nodes
            .iter()
            .filter_map(|node| match node {
                kobo_sdk::Node::Facts { entries, .. } => Some(
                    entries
                        .iter()
                        .flat_map(|(label, value)| [label.as_str(), value.as_str()])
                        .collect::<Vec<_>>()
                        .join(" "),
                ),
                kobo_sdk::Node::Section { title, value, .. } => Some(format!(
                    "{} {}",
                    title,
                    value.as_deref().unwrap_or_default()
                )),
                _ => None,
            })
            .collect::<Vec<_>>()
            .join(" ")
    }

    /// The About page names the reader it is drawn on, so everything that
    /// identifies the reader must actually be on it, nothing on it may name
    /// the reader's owner, and none of the contributor's reasons for the
    /// page may leak into what a customer sees.
    #[test]
    fn the_about_page_names_the_reader_it_is_drawn_on() {
        let mut settings = Settings::default();
        assert!(drawn_words(&settings.about()).contains("Loading reader details."));
        settings.identity = Some(DeviceIdentity {
            profile_id: "CLARA_BW_391".to_owned(),
            model: "Kobo Clara BW".to_owned(),
            device_code: 391,
            firmware: "4.41.23145".to_owned(),
            kernel: "5.10.117".to_owned(),
            runtime_version: "0.3.0".to_owned(),
            panel_width: 1072,
            panel_height: 1448,
        });
        let screen = settings.about();
        let issues = screen.validate(&CLARA_BW_METRICS);
        assert!(issues.is_empty(), "{issues:?}");
        let drawn = format!("{:?}", screen.nodes);
        for needle in [
            "Kobo Clara BW",
            "391",
            "4.41.23145",
            "5.10.117",
            "1072 × 1448",
            "0.3.0",
            "by USB",
        ] {
            assert!(drawn.contains(needle), "the page never draws {needle}");
        }
        for stray in ["photograph", "pull request"] {
            assert!(!drawn.contains(stray), "the page still talks shop: {stray}");
        }
    }

    #[test]
    fn the_password_keyboard_and_validation_message_fit_the_panel() {
        let settings = Settings {
            view: super::View::WifiPassword,
            selected_ssid: Some("A secured wireless network".to_owned()),
            trouble: Some((
                super::Topic::Wifi,
                "A Wi-Fi password has 8 to 63 characters.".to_owned(),
            )),
            ..Settings::default()
        };
        let issues = settings.wifi_password().validate(&CLARA_BW_METRICS);
        assert!(issues.is_empty(), "{issues:?}");
    }

    #[test]
    fn a_gauge_that_publishes_everything_still_fits_the_panel() {
        let settings = Settings {
            view: super::View::Battery,
            battery: Some(BatteryDetail {
                percent: Some(28),
                status: Some("Discharging".to_owned()),
                health: Some("Good".to_owned()),
                technology: Some("Li-ion".to_owned()),
                decidegrees: Some(290),
                microvolts: Some(3_720_000),
                microamps: Some(-180_000),
                charge_now: Some(420_000),
                charge_full: Some(1_480_000),
                charge_full_design: Some(1_500_000),
            }),
            ..Settings::default()
        };
        let screen = settings.battery();
        let issues = screen.validate(&CLARA_BW_METRICS);
        assert!(issues.is_empty(), "{issues:?}");
        let layout = screen.layout_with(&CLARA_BW_METRICS, &Chrome::with_back(true));
        assert!(
            layout.rect_of_action(action_id(RESCAN)).is_none(),
            "the battery is read on opening, not from a mark in the bar"
        );
    }

    /// A reader whose driver publishes almost nothing gets a short screen
    /// rather than a column of dashes.
    #[test]
    fn a_gauge_that_publishes_almost_nothing_says_so_rather_than_showing_zeroes() {
        let settings = Settings {
            view: super::View::Battery,
            battery: Some(BatteryDetail {
                percent: Some(64),
                ..BatteryDetail::default()
            }),
            ..Settings::default()
        };
        let screen = settings.battery();
        let issues = screen.validate(&CLARA_BW_METRICS);
        assert!(issues.is_empty(), "{issues:?}");
        let layout = screen.layout_with(&CLARA_BW_METRICS, &Chrome::with_back(true));
        assert!(
            layout.rect_of_action(action_id(RESCAN)).is_none(),
            "the battery is read on opening, not from a mark in the bar"
        );
    }

    #[test]
    fn the_battery_is_read_again_when_settings_comes_back_to_the_front() {
        use kobo_sdk::KoboApp;
        let mut settings = Settings {
            view: super::View::Battery,
            ..Settings::default()
        };
        let mut context = kobo_sdk::Context::default();
        settings.on_foreground(&mut context);
        assert!(context.take_commands().iter().any(|command| matches!(
            command,
            kobo_sdk::Command::Device(kobo_sdk::DeviceRequest::ReadBatteryDetail)
        )));
        settings.view = super::View::Home;
        settings.on_foreground(&mut context);
        assert!(
            !context.take_commands().contains(&kobo_sdk::Command::Device(
                kobo_sdk::DeviceRequest::ReadBatteryDetail
            ))
        );
    }

    #[test]
    fn about_names_the_reader_without_the_runtime_profile_or_a_refresh_mark() {
        let settings = Settings {
            identity: Some(DeviceIdentity {
                profile_id: "SIMULATOR:clara-bw-391".to_owned(),
                model: "Kobo Clara BW".to_owned(),
                device_code: 391,
                firmware: "4.41.23145".to_owned(),
                kernel: "5.10.117".to_owned(),
                runtime_version: "0.3.0".to_owned(),
                panel_width: 1072,
                panel_height: 1448,
            }),
            ..Settings::default()
        };
        let screen = settings.about();
        let drawn = format!("{screen:?}");
        assert!(!drawn.contains("SIMULATOR"), "{drawn}");
        assert!(!drawn.contains("\"Profile\""), "{drawn}");
        assert!(screen
            .top_bar
            .as_ref()
            .is_some_and(|bar| bar.actions.is_empty()));
    }

    #[test]
    fn readings_are_formatted_the_way_somebody_standing_up_would_read_them() {
        assert_eq!(super::format_minutes(412), "6 h 52 min");
        assert_eq!(super::format_minutes(45), "45 min");
        assert_eq!(super::format_minutes(120), "2 h");
        assert_eq!(super::format_temperature(290), "29.0 °C");
        assert_eq!(super::format_volts(3_720_000), "3.72 V");
        assert_eq!(super::format_amps(-180_000), "-180 mA");
        assert_eq!(super::format_charge(1_480_000), "1480 mAh");
    }

    /// Wear is the whole point of the screen, so the arithmetic behind it gets
    /// its own test rather than being trusted because it looks right.
    #[test]
    fn wear_and_time_remaining_come_from_the_readings_and_not_from_guesses() {
        let detail = BatteryDetail {
            microamps: Some(-180_000),
            charge_now: Some(420_000),
            charge_full: Some(1_200_000),
            charge_full_design: Some(1_500_000),
            ..BatteryDetail::default()
        };
        assert_eq!(detail.health_percent(), Some(80));
        assert_eq!(detail.minutes_remaining(), Some(140));
        let idle = BatteryDetail {
            microamps: Some(0),
            charge_now: Some(420_000),
            ..BatteryDetail::default()
        };
        assert_eq!(idle.minutes_remaining(), None);
        assert_eq!(BatteryDetail::default().health_percent(), None);
    }

    /// The bug this pins: a Wi-Fi failure used to raise a banner on every
    /// screen, so "not supported by this runtime on this hardware" appeared
    /// under the Battery row, and any later successful read cleared it.
    #[test]
    fn a_failure_is_reported_by_the_row_that_caused_it_and_by_nothing_else() {
        let mut settings = Settings::default();
        settings.fail(super::Topic::Wifi, "not supported on this hardware");
        assert!(settings.banner_for(super::Topic::Wifi).is_some());
        assert!(settings.banner_for(super::Topic::Battery).is_none());
        assert!(settings.banner_for(super::Topic::Bluetooth).is_none());

        settings.settled(super::Topic::Battery);
        assert!(
            settings.banner_for(super::Topic::Wifi).is_some(),
            "a battery read succeeding must not silence a Wi-Fi failure"
        );
        settings.settled(super::Topic::Wifi);
        assert!(settings.banner_for(super::Topic::Wifi).is_none());
    }

    #[test]
    fn a_failure_is_filed_under_the_request_that_produced_it() {
        use kobo_sdk::DeviceRequest;
        assert_eq!(
            super::Topic::of(&DeviceRequest::ReadBatteryDetail),
            Some(super::Topic::Battery)
        );
        assert_eq!(
            super::Topic::of(&DeviceRequest::ScanWifi),
            Some(super::Topic::Wifi)
        );
        assert_eq!(
            super::Topic::of(&DeviceRequest::ScanBluetooth),
            Some(super::Topic::Bluetooth)
        );
        // The light has a page now. Before it did, a refused reading of it
        // had nowhere honest to be said and was dropped.
        assert_eq!(
            super::Topic::of(&DeviceRequest::ReadFrontlight),
            Some(super::Topic::Light)
        );
        assert_eq!(
            super::Topic::of(&DeviceRequest::SetFrontlight { percent: 40 }),
            Some(super::Topic::Light)
        );
        // Its warmth is said on the same page and kept apart from it.
        assert_eq!(
            super::Topic::of(&DeviceRequest::ReadWarmth),
            Some(super::Topic::Warmth)
        );
        assert_eq!(
            super::Topic::of(&DeviceRequest::SetWarmth { percent: 40 }),
            Some(super::Topic::Warmth)
        );
        assert_eq!(super::Topic::of(&DeviceRequest::ReadCover), None);
    }

    #[test]
    fn auto_update_trouble_belongs_to_the_update_screen() {
        use kobo_sdk::DeviceRequest;
        assert!(super::update_screen_owns(&DeviceRequest::ReadAutoUpdate));
        assert!(super::update_screen_owns(&DeviceRequest::SetAutoUpdate {
            cobalt: true,
            apps: false,
        }));
        assert!(super::update_screen_owns(&DeviceRequest::ReadUpdateChannel));
        assert!(super::update_screen_owns(
            &DeviceRequest::SetUpdateChannel {
                channel: UpdateChannel::Beta,
            }
        ));
        assert!(
            super::Topic::of(&DeviceRequest::ReadAutoUpdate).is_none(),
            "auto-update trouble may not appear under an unrelated row"
        );
        assert!(
            !super::update_screen_owns(&DeviceRequest::ReadBatteryDetail),
            "a battery failure is not the update screen's to report"
        );
    }

    fn release_json(version: &str, with_metadata: bool) -> String {
        let archive = format!(
            r#"{{"name":"cobalt-{version}-KoboRoot.tgz","browser_download_url":"https://example.test/{version}/KoboRoot.tgz"}}"#
        );
        let metadata = if with_metadata {
            format!(
                r#",{{"name":"cobalt-host-manifest.txt","browser_download_url":"https://example.test/{version}/manifest"}},{{"name":"cobalt-host-manifest.txt.sig","browser_download_url":"https://example.test/{version}/manifest.sig"}}"#
            )
        } else {
            String::new()
        };
        format!(r#"{{"tag_name":"v{version}","assets":[{archive}{metadata}]}}"#)
    }

    #[test]
    fn a_release_is_read_down_to_the_signed_metadata_urls_this_reader_needs() {
        let release = super::latest_release(&release_json("9.9.9", true), UpdateChannel::Stable)
            .expect("a full release");
        assert_eq!(release.version, "9.9.9");
        assert_eq!(release.archive, "https://example.test/9.9.9/KoboRoot.tgz");
        assert_eq!(release.manifest, "https://example.test/9.9.9/manifest");
        assert_eq!(release.signature, "https://example.test/9.9.9/manifest.sig");
        assert!(release.newer_than(super::VERSION));
    }

    #[test]
    fn the_release_archive_name_is_device_neutral() {
        assert_eq!(super::archive_name("9.9.9"), "cobalt-9.9.9-KoboRoot.tgz");
    }

    /// Settings on the update screen of a reader on `channel`.
    fn ready_to_check(channel: UpdateChannel) -> kobo_sdk::AppRunner<Settings> {
        kobo_sdk::AppRunner::new(Settings {
            view: View::Update,
            auto_update: Some((true, true)),
            update_channel: Some(channel),
            ..Settings::default()
        })
    }

    /// The one fetch among `commands`, and the address it asks.
    fn asked(commands: &[kobo_sdk::Command]) -> (kobo_sdk::TaskId, String) {
        commands
            .iter()
            .find_map(|command| match command {
                kobo_sdk::Command::Spawn {
                    task,
                    work: super::Task::Fetch { url, .. },
                } => Some((*task, url.clone())),
                _ => None,
            })
            .expect("a fetch")
    }

    fn feed_naming(tag: &str) -> Vec<u8> {
        format!(
            "<feed><entry><id>tag:github.com,2008:Repository/1/{tag}</id>\
             <content type=\"html\">&lt;ul&gt;&lt;li&gt;&lt;strong&gt;Light.&lt;/strong&gt; \
             It isn&amp;#39;t lost.&lt;/li&gt;&lt;/ul&gt;</content></entry></feed>"
        )
        .into_bytes()
    }

    #[test]
    fn a_check_looks_where_downloads_are_and_reads_the_listing_only_when_that_fails() {
        use kobo_sdk::{TaskError, TaskOutcome};
        for (channel, first, second) in [
            (
                UpdateChannel::Stable,
                super::published::NEWEST_STABLE_MANIFEST,
                super::RELEASES,
            ),
            (
                UpdateChannel::Beta,
                super::published::RELEASE_FEED,
                super::BETA_RELEASES,
            ),
        ] {
            for failure in [
                TaskOutcome::Failed(TaskError::Unreachable),
                TaskOutcome::Failed(TaskError::RateLimited(3600)),
                TaskOutcome::Completed(b"<html>Sign in to Hotel Wi-Fi</html>".to_vec()),
            ] {
                let mut runner = ready_to_check(channel);
                let (task, url) = asked(&runner.action(action_id(super::CHECK)));
                assert_eq!(url, first);
                let (task, url) = asked(&runner.task_outcome(task, failure.clone()));
                assert_eq!(url, second, "{failure:?}");
                assert_eq!(
                    runner.app().update,
                    super::UpdateFlow::Checking { channel },
                    "the owner is not told while there is a way left"
                );
                runner.task_outcome(task, TaskOutcome::Failed(TaskError::Unreachable));
                assert!(
                    matches!(runner.app().update, super::UpdateFlow::Failed(_)),
                    "{:?}",
                    runner.app().update
                );
                // Checking again starts from the first place again.
                let (_, url) = asked(&runner.action(action_id(super::CHECK)));
                assert_eq!(url, first);
            }
        }
    }

    #[test]
    fn a_release_that_cannot_be_verified_is_looked_for_once_more_and_never_offered() {
        use kobo_sdk::TaskOutcome;
        let folder = "https://github.com/BandarLabs/Cobalt/releases/download/beta-v99.0.0";
        let mut runner = ready_to_check(UpdateChannel::Beta);
        let (task, _) = asked(&runner.action(action_id(super::CHECK)));
        let (task, url) =
            asked(&runner.task_outcome(task, TaskOutcome::Completed(feed_naming("beta-v99.0.0"))));
        assert_eq!(url, format!("{folder}/cobalt-host-manifest.txt"));
        let (task, url) =
            asked(&runner.task_outcome(task, TaskOutcome::Completed(b"manifest".to_vec())));
        assert_eq!(url, format!("{folder}/cobalt-host-manifest.txt.sig"));
        let (task, url) =
            asked(&runner.task_outcome(task, TaskOutcome::Completed(b"signature".to_vec())));
        assert_eq!(url, super::BETA_RELEASES);
        let listing = format!(
            "[{}]",
            release_json("99.0.0", true).replace(
                r#""tag_name":"v"#,
                r#""prerelease":true,"tag_name":"beta-v"#
            )
        );
        let (task, _) =
            asked(&runner.task_outcome(task, TaskOutcome::Completed(listing.into_bytes())));
        let (task, _) =
            asked(&runner.task_outcome(task, TaskOutcome::Completed(b"manifest".to_vec())));
        runner.task_outcome(task, TaskOutcome::Completed(b"signature".to_vec()));
        let super::UpdateFlow::Failed(said) = &runner.app().update else {
            panic!("{:?}", runner.app().update);
        };
        assert!(said.contains("could not be verified"), "{said}");
    }

    #[test]
    fn without_wifi_a_check_stops_at_once_and_says_so() {
        use kobo_sdk::{TaskError, TaskOutcome};
        let mut runner = ready_to_check(UpdateChannel::Beta);
        let (task, _) = asked(&runner.action(action_id(super::CHECK)));
        runner.task_outcome(task, TaskOutcome::Failed(TaskError::Offline));
        assert_eq!(runner.app().update, super::UpdateFlow::Offline);
    }

    #[test]
    fn a_verified_stable_release_is_offered_with_or_without_its_description() {
        use kobo_sdk::{TaskError, TaskOutcome};
        let release = || super::Release {
            version: "99.0.0".to_owned(),
            archive: "https://example.test/KoboRoot.tgz".to_owned(),
            manifest: String::new(),
            signature: String::new(),
            notes: Vec::new(),
        };
        for (reply, changes) in [
            (TaskOutcome::Completed(feed_naming("v99.0.0")), 1),
            (TaskOutcome::Completed(feed_naming("v98.0.0")), 0),
            (TaskOutcome::Failed(TaskError::Unreachable), 0),
            (TaskOutcome::Failed(TaskError::Offline), 0),
        ] {
            let mut context = kobo_sdk::Context::default();
            let mut settings = Settings {
                update_channel: Some(UpdateChannel::Stable),
                ..Settings::default()
            };
            settings.offer(&mut context, release(), "a".repeat(64));
            let (task, url) = asked(context.commands());
            assert_eq!(url, super::published::RELEASE_FEED);
            kobo_sdk::KoboApp::on_task(&mut settings, &mut context, task, reply.clone());
            let super::UpdateFlow::Ready { version, notes, .. } = &settings.update else {
                panic!("{reply:?} left {:?}", settings.update);
            };
            assert_eq!(version, "99.0.0");
            assert_eq!(notes.len(), changes, "{reply:?}");
            if let Some(note) = notes.first() {
                assert_eq!(note.lead, "Light");
                assert_eq!(note.detail, "It isn't lost.");
            }
        }
    }

    #[test]
    fn a_server_that_refuses_is_not_called_settings_being_kept_off_the_network() {
        use super::{check_failure_words, TaskError, NO_NETWORK_ALLOWED};
        assert_eq!(check_failure_words(TaskError::Denied), NO_NETWORK_ALLOWED);
        for error in [
            TaskError::Unauthorized,
            TaskError::NoCredential,
            TaskError::RateLimited(3600),
            TaskError::NotFound,
        ] {
            let said = check_failure_words(error);
            assert_ne!(said, NO_NETWORK_ALLOWED, "{error:?}");
            assert!(said.contains("Try again"), "{said}");
        }
    }

    #[test]
    fn a_release_without_signed_metadata_is_not_offered() {
        assert!(
            super::latest_release(&release_json("9.9.9", false), UpdateChannel::Stable)
                .expect_err("no signed metadata, no offer")
                .contains("signed metadata")
        );
    }

    #[test]
    fn update_copy_says_what_happens_without_naming_where_releases_are_kept() {
        for error in [
            super::TaskError::Unreachable,
            super::TaskError::RateLimited(60),
            super::TaskError::NotFound,
        ] {
            let failure = super::check_failure_words(error);
            assert!(!failure.contains("GitHub"), "{failure}");
        }
        let failure = super::latest_release("<html>", UpdateChannel::Beta).expect_err("not a feed");
        assert!(!failure.contains("GitHub"), "{failure}");
    }

    #[test]
    fn a_feed_cut_off_at_its_window_is_reported_as_too_long_not_as_nonsense() {
        let window = super::release_window(UpdateChannel::Beta) as usize;
        let cut_off = r#"[{"tag_name":"beta-v9.8.0","draft":false,"prerelease":true,"assets":[{"#
            .to_owned()
            + &" ".repeat(window);
        assert!(
            super::latest_release(&cut_off, UpdateChannel::Beta)
                .expect_err("a window into a feed is not a feed")
                .contains("longer than this reader can read"),
            "a reply that filled its window names the length as the fault"
        );
        assert!(
            super::latest_release("<html>", UpdateChannel::Beta)
                .expect_err("not a feed at all")
                .contains("not an update"),
            "a short reply that is not a feed keeps its own sentence"
        );
    }

    #[test]
    fn the_beta_feed_asks_for_few_enough_releases_to_stay_inside_its_window() {
        assert!(
            super::BETA_RELEASES.ends_with("per_page=15"),
            "the whole list outgrew the window once and must not be asked for again"
        );
        assert!(
            super::release_window(UpdateChannel::Beta)
                > 8 * super::release_window(UpdateChannel::Stable),
            "the beta feed is the long one and needs room to grow"
        );
    }

    #[test]
    fn beta_release_selection_orders_versions_and_excludes_other_releases() {
        let body = r#"[
          {"tag_name":"beta-v9.8.0","draft":false,"prerelease":true,"assets":[
            {"name":"cobalt-9.8.0-KoboRoot.tgz","browser_download_url":"https://example.test/9.8.0.tgz"},
            {"name":"cobalt-host-manifest.txt","browser_download_url":"https://example.test/9.8.0.manifest"},
            {"name":"cobalt-host-manifest.txt.sig","browser_download_url":"https://example.test/9.8.0.sig"}]},
          {"tag_name":"beta-v9.9.0","draft":true,"prerelease":true,"assets":[
            {"name":"cobalt-9.9.0-KoboRoot.tgz","browser_download_url":"https://example.test/draft.tgz"},
            {"name":"cobalt-host-manifest.txt","browser_download_url":"https://example.test/draft.manifest"},
            {"name":"cobalt-host-manifest.txt.sig","browser_download_url":"https://example.test/draft.sig"}]},
          {"tag_name":"v10.0.0","draft":false,"prerelease":false,"assets":[]},
          {"tag_name":"beta-v9.7.0","draft":false,"prerelease":true,"assets":[
            {"name":"wrong.tgz","browser_download_url":"https://example.test/wrong.tgz"},
            {"name":"cobalt-host-manifest.txt","browser_download_url":"https://example.test/9.7.0.manifest"},
            {"name":"cobalt-host-manifest.txt.sig","browser_download_url":"https://example.test/9.7.0.sig"}]}
        ]"#;
        let release = super::latest_release(body, UpdateChannel::Beta).expect("highest valid beta");
        assert_eq!(release.version, "9.8.0");
        assert_eq!(release.archive, "https://example.test/9.8.0.tgz");
        assert!(super::latest_release("[]", UpdateChannel::Beta).is_err());
    }

    #[test]
    fn the_installed_release_and_an_unreadable_tag_are_both_not_newer() {
        let same =
            super::latest_release(&release_json(super::VERSION, true), UpdateChannel::Stable)
                .expect("release");
        assert!(!same.newer_than(super::VERSION));
        let strange = super::Release {
            version: "nightly".to_owned(),
            archive: String::new(),
            manifest: String::new(),
            signature: String::new(),
            notes: Vec::new(),
        };
        assert!(
            !strange.newer_than(super::VERSION),
            "a version that cannot be compared must not be offered as an upgrade"
        );
        let older = super::Release {
            version: "0.1.0".to_owned(),
            archive: String::new(),
            manifest: String::new(),
            signature: String::new(),
            notes: Vec::new(),
        };
        assert!(older.older_than(super::VERSION));
    }

    #[test]
    fn verified_metadata_binds_the_version_and_device_archive_digest() {
        let release = super::latest_release(&release_json("9.9.9", true), UpdateChannel::Stable)
            .expect("release");
        let manifest = kobo_app_store::ReleaseManifest {
            version: "9.9.9".to_owned(),
            channels: vec!["stable".to_owned(), "beta".to_owned()],
            source: "0123456789abcdef0123456789abcdef01234567".to_owned(),
            assets: vec![kobo_app_store::ReleaseAsset {
                kind: "device".to_owned(),
                platform: None,
                name: "cobalt-9.9.9-KoboRoot.tgz".to_owned(),
                bytes: 123,
                sha256: "a".repeat(64),
            }],
        };
        assert_eq!(
            super::device_digest_from_manifest(&release, &manifest),
            Some("a".repeat(64))
        );
        let mut wrong = manifest;
        wrong.version = "9.9.8".to_owned();
        assert_eq!(super::device_digest_from_manifest(&release, &wrong), None);
        assert!(
            super::verified_device_digest(&release, b"not a manifest", &"0".repeat(128)).is_none()
        );
    }

    // Fitting without clipping is not enough. A heading and compact button
    // in the top corner also fit, but leave most of the display empty.
    fn centred_status(screen: &kobo_sdk::Screen, metrics: kobo_sdk::DisplayMetrics) {
        let id = screen
            .nodes
            .iter()
            .find_map(|node| match node {
                Node::Splash { id, .. } => Some(*id),
                _ => None,
            })
            .expect("a short status needs a centred message");
        let layout = screen.layout_with(&metrics, &Chrome::measuring(true));
        let message = layout.nodes.iter().filter(|node| node.id == id);
        assert!(message.clone().next().is_some());
        for node in message {
            let r = node.rect;
            assert!((2 * r.x + r.width - metrics.width).abs() <= 2, "{node:?}");
            if metrics.height > metrics.width && metrics.text_scale == CLARA_BW_METRICS.text_scale {
                assert!(r.y >= metrics.height / 5, "{node:?}");
            }
        }
        if let Some(Node::Button { action, .. }) = screen.nodes.last() {
            let button = layout.rect_of_action(*action).expect("visible action");
            assert_eq!(button.width, metrics.control_width());
            assert!((2 * button.x + button.width - metrics.width).abs() <= 1);
            let below = metrics.height - button.y - button.height;
            assert!(
                (0..=metrics.screen_margin()).contains(&below),
                "{button:?} on {metrics:?}"
            );
        }
    }

    #[test]
    fn empty_settings_pages_centre_the_message_above_any_recovery_action() {
        let metrics = CLARA_BW_METRICS;
        let context = kobo_sdk::AppRunner::with_metrics(Settings::default(), metrics).context();
        let settings = Settings {
            wifi_state: RadioState::On,
            bluetooth_state: RadioState::On,
            ..Settings::default()
        };
        centred_status(&settings.wifi_for(&context), metrics);
        centred_status(&settings.bluetooth_for(&context), metrics);
        centred_status(
            &super::storage::Storage::default().screen(&context),
            metrics,
        );
    }

    #[test]
    fn every_stop_on_the_update_journey_fits_the_panel() {
        let flows = [
            super::UpdateFlow::Idle,
            super::UpdateFlow::Checking {
                channel: UpdateChannel::Stable,
            },
            super::UpdateFlow::Manifest {
                release: super::latest_release(&release_json("9.9.9", true), UpdateChannel::Stable)
                    .expect("release"),
            },
            super::UpdateFlow::ManifestSignature {
                release: super::latest_release(&release_json("9.9.9", true), UpdateChannel::Stable)
                    .expect("release"),
                manifest: b"manifest".to_vec(),
            },
            super::UpdateFlow::UpToDate {
                latest: "0.1.0".to_owned(),
            },
            super::UpdateFlow::Ahead {
                latest: "0.1.0".to_owned(),
            },
            super::UpdateFlow::Ready {
                version: "9.9.9".to_owned(),
                url: "https://example.test/KoboRoot.tgz".to_owned(),
                sha256: "a".repeat(64),
                notes: Vec::new(),
            },
            super::UpdateFlow::Installing {
                version: "9.9.9".to_owned(),
            },
            super::UpdateFlow::Installed {
                version: "9.9.9".to_owned(),
            },
            super::UpdateFlow::Failed("The download did not match its digest.".to_owned()),
            super::UpdateFlow::Failed(
                "The list of updates is longer than this reader can read.".to_owned(),
            ),
        ];
        for flow in flows {
            let settings = Settings {
                view: super::View::Update,
                update: flow.clone(),
                ..Settings::default()
            };
            let issues = settings.update().validate(&CLARA_BW_METRICS);
            assert!(issues.is_empty(), "{flow:?}: {issues:?}");
        }
    }

    #[test]
    fn only_a_release_that_is_ready_offers_the_install_button() {
        let ready = Settings {
            view: super::View::Update,
            update: super::UpdateFlow::Ready {
                version: "9.9.9".to_owned(),
                url: "https://example.test/KoboRoot.tgz".to_owned(),
                sha256: "a".repeat(64),
                notes: Vec::new(),
            },
            ..Settings::default()
        };
        let layout = ready
            .update()
            .layout_with(&CLARA_BW_METRICS, &Chrome::with_back(true));
        assert!(layout.rect_of_action(action_id(super::INSTALL)).is_some());

        let checking = Settings {
            view: super::View::Update,
            update: super::UpdateFlow::Checking {
                channel: UpdateChannel::Stable,
            },
            ..Settings::default()
        };
        let layout = checking
            .update()
            .layout_with(&CLARA_BW_METRICS, &Chrome::with_back(true));
        assert!(
            layout.rect_of_action(action_id(super::INSTALL)).is_none(),
            "nothing may be installed before it is verified"
        );
        assert!(
            layout.rect_of_action(action_id(super::CHECK)).is_none(),
            "a check that is already running must not be restartable"
        );
    }

    #[test]
    fn an_available_update_has_a_clear_status_versions_and_primary_action() {
        let screen = Settings {
            view: super::View::Update,
            update: super::UpdateFlow::Ready {
                version: "9.9.9".to_owned(),
                url: "https://example.test/KoboRoot.tgz".to_owned(),
                sha256: "a".repeat(64),
                notes: Vec::new(),
            },
            ..Settings::default()
        }
        .update();

        assert!(screen.nodes.iter().any(|node| matches!(
            node,
            Node::Splash { title, summary, .. } if title == "Cobalt 9.9.9 available"
                && summary.contains(&format!("keeps {} for recovery", super::VERSION))
        )));
        assert!(screen.nodes.iter().any(|node| matches!(
            node,
            Node::Button {
                action,
                label,
                emphasis: Emphasis::Primary,
                ..
            } if *action == action_id(super::INSTALL) && label == "Install update"
        )));
    }

    /// Settings with a verified release ready to install, whose description
    /// listed `notes`.
    fn ready_with(notes: Vec<super::Note>) -> Settings {
        Settings {
            view: View::Update,
            update: super::UpdateFlow::Ready {
                version: "9.9.9".to_owned(),
                url: "https://example.test/KoboRoot.tgz".to_owned(),
                sha256: "a".repeat(64),
                notes,
            },
            ..Settings::default()
        }
    }

    fn notes_0_3_41() -> Vec<super::Note> {
        super::release_notes::parse(super::release_notes::RELEASE_0_3_41)
    }

    /// The changes a screen sets, in order, as their text.
    fn changes_on(screen: &kobo_sdk::Screen) -> Vec<String> {
        screen
            .nodes
            .iter()
            .filter_map(|node| match node {
                Node::RichText { text, .. } => Some(text.clone()),
                _ => None,
            })
            .collect()
    }

    /// Whether every change on the screen is drawn to its last letter.
    /// Letters, not lines: a line the renderer set is trimmed of the space
    /// it broke at, and the bold lead is a run of its own.
    fn changes_drawn_whole(screen: &kobo_sdk::Screen, metrics: &kobo_sdk::DisplayMetrics) -> bool {
        let layout = screen.layout_with(metrics, &Chrome::measuring(true));
        let letters = |text: &str| {
            text.chars()
                .filter(|letter| !letter.is_whitespace())
                .count()
        };
        screen.nodes.iter().all(|node| match node {
            Node::RichText { id, text, .. } => {
                let drawn: usize = layout
                    .nodes
                    .iter()
                    .filter(|placed| placed.id == *id)
                    .flat_map(|placed| &placed.text_lines)
                    .map(|line| letters(line))
                    .sum();
                drawn == letters(text)
            }
            _ => true,
        })
    }

    #[test]
    fn an_update_with_notes_lists_them_under_one_heading_above_the_install_button() {
        let notes = notes_0_3_41();
        let screen = ready_with(notes.clone()).update();
        let changes = changes_on(&screen);
        assert!(
            !changes.is_empty(),
            "the default size has room for a change"
        );
        // The first ones, in the order the release lists them.
        for (change, note) in changes.iter().zip(&notes) {
            assert_eq!(*change, note.set().0);
        }
        // One heading, naming the version, after the facts and the sentence
        // about the download, and the button last.
        let sections: Vec<&str> = screen
            .nodes
            .iter()
            .filter_map(|node| match node {
                Node::Section { title, .. } => Some(title.as_str()),
                _ => None,
            })
            .collect();
        assert_eq!(sections, ["What's new in 9.9.9"]);
        let heading = screen
            .nodes
            .iter()
            .position(|node| matches!(node, Node::Section { .. }))
            .expect("a heading");
        assert!(matches!(screen.nodes[heading - 1], Node::Text { .. }));
        assert!(matches!(screen.nodes[heading - 2], Node::Secondary { .. }));
        assert!(matches!(
            screen.nodes.last(),
            Some(Node::Button {
                action,
                emphasis: Emphasis::Primary,
                ..
            }) if *action == action_id(super::INSTALL)
        ));
        // Each lead is bold, full stop included, and nothing else is.
        for node in &screen.nodes {
            if let Node::RichText { text, spans, .. } = node {
                assert_eq!(spans.len(), 1, "{text}");
                assert!(spans[0].presentation.strong);
                assert_eq!(spans[0].start, 0);
                assert!(text[..spans[0].end].ends_with('.'), "{text}");
                assert!(!text[..spans[0].end - 1].contains('.'), "{text}");
            }
        }
        assert!(changes_drawn_whole(&screen, &CLARA_BW_METRICS));
    }

    /// Five changes short enough that a six inch panel at the largest text
    /// has room for some of them and not all.
    fn short_notes() -> Vec<super::Note> {
        super::release_notes::parse(
            "- **Light in Settings.** Set the front light from the Light row under Battery.
- **A calmer top bar.** The bar is paper on every reader.
- **Larger readers.** Everything is a little bigger on 7 inch and 10 inch readers.
- **What's new.** Cobalt shows these changes once after an update.
- **Tailscale traffic.** The Tailscale screen says how much data was sent.
",
        )
    }

    /// Lays out the ready screen for a release listing `notes`, checks what
    /// every size and panel must hold to, and says how many changes it kept.
    ///
    /// Install is drawn. The changes kept are the first ones, in order, and
    /// each is drawn to its last letter. A screen that kept any fits the
    /// panel. If no notes fit, the short status still shows the versions
    /// and the recovery promise above Install.
    fn ready_page_holds(notes: &[super::Note], metrics: kobo_sdk::DisplayMetrics) -> usize {
        let runner = kobo_sdk::AppRunner::with_metrics(Settings::default(), metrics);
        let screen = ready_with(notes.to_vec()).update_for(&runner.context());
        let layout = screen.layout_with(&metrics, &Chrome::measuring(true));
        assert!(
            layout.rect_of_action(action_id(super::INSTALL)).is_some(),
            "Install is drawn on {metrics:?}"
        );
        let changes = changes_on(&screen);
        let first: Vec<String> = notes
            .iter()
            .take(changes.len())
            .map(|note| note.set().0)
            .collect();
        assert_eq!(changes, first, "the first ones are kept on {metrics:?}");
        if changes.is_empty() {
            assert_eq!(
                screen,
                ready_with(Vec::new()).update_for(&runner.context()),
                "{metrics:?}"
            );
            fits(&screen, metrics, "ready without notes");
        } else {
            fits(&screen, metrics, "ready with notes");
            assert!(changes_drawn_whole(&screen, &metrics), "{metrics:?}");
        }
        changes.len()
    }

    #[test]
    fn at_the_largest_text_on_the_smallest_panels_install_stays_and_changes_go_from_the_last() {
        let mut largest = CLARA_BW_METRICS;
        while let Some(larger) = largest.text_scale.larger() {
            largest.text_scale = larger;
        }
        let nia = kobo_sdk::DisplayMetrics {
            width: 758,
            height: 1024,
            pixels_per_inch: 212,
            ..largest
        };
        let (written, short) = (notes_0_3_41(), short_notes());
        assert_eq!(short.len(), 5);
        let mut kept_some_of_the_short_ones = false;
        for upright in [largest, nia] {
            let turned = kobo_sdk::DisplayMetrics {
                width: upright.height,
                height: upright.width,
                ..upright
            };
            for metrics in [upright, turned] {
                assert!(
                    ready_page_holds(&written, metrics) < written.len(),
                    "the largest text gives changes up on {metrics:?}"
                );
                let kept = ready_page_holds(&short, metrics);
                assert!(kept < short.len(), "{metrics:?}");
                kept_some_of_the_short_ones |= kept > 0;
            }
        }
        // Giving up is from the end and stops where the panel has room, so
        // somewhere among these the screen holds a change and a button.
        assert!(kept_some_of_the_short_ones);
    }

    #[test]
    fn at_every_size_on_every_panel_install_is_drawn_and_every_change_shown_is_whole() {
        let (written, short) = (notes_0_3_41(), short_notes());
        let mut smallest = CLARA_BW_METRICS.text_scale;
        while let Some(smaller) = smallest.smaller() {
            smallest = smaller;
        }
        let panels = [(1072, 1448, 300), (758, 1024, 212), (1404, 1872, 227)];
        for text_scale in std::iter::successors(Some(smallest), |scale| scale.larger()) {
            for (width, height, pixels_per_inch) in panels {
                for (width, height) in [(width, height), (height, width)] {
                    let metrics = kobo_sdk::DisplayMetrics {
                        width,
                        height,
                        pixels_per_inch,
                        text_scale,
                    };
                    ready_page_holds(&written, metrics);
                    ready_page_holds(&short, metrics);
                }
            }
        }
    }

    /// A feed entry for a beta whose description lists one change.
    fn beta_entry(version: &str, change: &str) -> String {
        format!(
            r#"{{"tag_name":"beta-v{version}","draft":false,"prerelease":true,
              "body":"- **{change}.** It changed in {version}.\n\nBuilt from `beta`.",
              "assets":[
                {{"name":"cobalt-{version}-KoboRoot.tgz","browser_download_url":"https://example.test/{version}.tgz"}},
                {{"name":"cobalt-host-manifest.txt","browser_download_url":"https://example.test/{version}.manifest"}},
                {{"name":"cobalt-host-manifest.txt.sig","browser_download_url":"https://example.test/{version}.sig"}}]}}"#
        )
    }

    #[test]
    fn a_reader_several_betas_behind_is_shown_what_is_new_in_the_one_it_would_install() {
        let feed = format!(
            "[{},{},{}]",
            beta_entry("9.8.0", "Older"),
            beta_entry("9.9.0", "Newest"),
            beta_entry("9.7.0", "Oldest"),
        );
        let release = super::latest_release(&feed, UpdateChannel::Beta).expect("a beta");
        assert_eq!(release.version, "9.9.0");
        assert_eq!(
            release.notes,
            [super::Note {
                lead: "Newest".to_owned(),
                detail: "It changed in 9.9.0.".to_owned(),
            }]
        );
    }

    #[test]
    fn a_stable_release_carries_its_changes_and_boilerplate_carries_none() {
        let with_body = |body: &str| {
            let release = release_json("9.9.9", true);
            let described = format!(r#"{{"body":{body},{}"#, &release[1..]);
            super::latest_release(&described, UpdateChannel::Stable)
                .expect("a release")
                .notes
        };
        assert_eq!(
            with_body(r#""- **Light.** It is brighter.""#),
            [super::Note {
                lead: "Light".to_owned(),
                detail: "It is brighter.".to_owned(),
            }]
        );
        assert_eq!(
            with_body(r#""Promoted verified artifacts from tested beta-v9.9.9.""#),
            []
        );
        assert_eq!(with_body("null"), []);
        assert!(
            super::latest_release(&release_json("9.9.9", true), UpdateChannel::Stable)
                .expect("a release with no body at all")
                .notes
                .is_empty()
        );
    }

    #[test]
    fn a_staged_update_names_the_next_step_and_offers_to_close_at_the_foot() {
        let screen = Settings {
            view: super::View::Update,
            update: super::UpdateFlow::Installed {
                version: "9.9.9".to_owned(),
            },
            ..Settings::default()
        }
        .update();

        // The new release waits for the next start, so the page must not
        // already call it installed: until then this build is what runs.
        assert!(screen.nodes.iter().any(|node| matches!(
            node,
            Node::Splash { glyph: Some(kobo_sdk::Glyph::Check), summary, .. }
                if summary.contains(&format!("from {} to 9.9.9", super::VERSION))
        )));
        let words = drawn_words(&screen);
        assert!(
            words.contains("Update ready") && words.contains("Restart Cobalt, then reopen it"),
            "{words}"
        );
        assert!(screen.nodes.iter().any(|node| matches!(
            node,
            Node::Button {
                action,
                label,
                emphasis: Emphasis::Primary,
                ..
            } if *action == action_id(super::CLOSE) && label == "Restart Cobalt"
        )));
    }

    /// The button says Restart Cobalt, the word its owner has for it, and the
    /// line above says that Cobalt is opened again from the menu. The staged
    /// release only takes over once Cobalt is gone, so the button asks the
    /// runtime to end the session. Closing only Settings, as it once did,
    /// left the owner on the Apps tab.
    #[test]
    fn closing_under_a_staged_update_asks_to_return_to_the_reader_and_closes_settings_if_refused() {
        use kobo_sdk::{AppRunner, Command, DenyReason, DeviceRequest, DeviceResult};
        let mut runner = AppRunner::new(Settings {
            view: super::View::Update,
            update: super::UpdateFlow::Installed {
                version: "9.9.9".to_owned(),
            },
            ..Settings::default()
        });
        let closing = runner.action(action_id(super::CLOSE));
        assert!(closing
            .iter()
            .any(|command| matches!(command, Command::Device(DeviceRequest::ReturnToReader))));
        assert!(!closing
            .iter()
            .any(|command| matches!(command, Command::Exit)));

        // A host that answers instead of ending the session has no Kobo
        // reader to go back to, so Settings closes itself as the next best.
        let refused = runner.device_result(DeviceResult::Denied(DenyReason::Unsupported));
        assert!(refused
            .iter()
            .any(|command| matches!(command, Command::Exit)));
    }

    #[test]
    fn an_update_check_with_no_network_offers_to_join_wifi() {
        use super::{CHECK, JOIN_WIFI, UPDATE};
        use kobo_sdk::{AppRunner, Command, TaskError, TaskOutcome};
        let mut runner = AppRunner::new(Settings::default());
        runner.start();
        runner.app_mut().update_channel = Some(UpdateChannel::Stable);
        runner.action(action_id(UPDATE));
        let commands = runner.action(action_id(CHECK));
        let task = commands
            .iter()
            .find_map(|command| match command {
                Command::Spawn { task, .. } => Some(*task),
                _ => None,
            })
            .expect("checking asks GitHub");
        runner.task_outcome(task, TaskOutcome::Failed(TaskError::Offline));
        let screen = runner.app().update();
        let text = drawn_words(&screen);
        assert!(text.contains("This reader is not on Wi-Fi."), "{text}");
        assert!(!text.contains("this reader is not on a network"), "{text}");
        let layout = screen.layout_with(&CLARA_BW_METRICS, &Chrome::with_back(true));
        assert!(layout.rect_of_action(action_id(JOIN_WIFI)).is_some());
        assert!(layout.rect_of_action(action_id(CHECK)).is_some());
        assert!(matches!(screen.nodes.last(), Some(Node::Button {
            action, emphasis: Emphasis::Primary, ..
        }) if *action == action_id(JOIN_WIFI)));
        runner.action(action_id(JOIN_WIFI));
        assert_eq!(runner.app().view, View::Wifi);
    }

    #[test]
    fn a_failed_update_check_says_what_to_do_in_plain_words() {
        use super::{check_failure_words, refusal_words};
        use kobo_sdk::TaskError;
        for error in [
            super::TaskError::Unreachable,
            TaskError::TimedOut,
            TaskError::RateLimited(60),
            TaskError::Denied,
            super::TaskError::NotFound,
        ] {
            let words = check_failure_words(error);
            assert!(words.starts_with(char::is_uppercase), "{words}");
            assert!(words.ends_with('.'), "{words}");
            assert!(!words.contains("task"), "{words}");
        }
        for reason in [
            DenyReason::NotDeclared,
            DenyReason::WithheldForBattery,
            DenyReason::Unsupported,
            DenyReason::PolicyRejected,
            DenyReason::Busy,
        ] {
            assert!(!refusal_words(reason).contains("runtime"));
        }
    }

    #[test]
    fn the_about_page_shows_the_wifi_address_when_the_runtime_gives_one() {
        let mut settings = Settings {
            identity: Some(DeviceIdentity {
                profile_id: "CLARA_BW_391".to_owned(),
                model: "Kobo Clara BW".to_owned(),
                device_code: 391,
                firmware: "4.41.23145".to_owned(),
                kernel: "5.10.117".to_owned(),
                runtime_version: "0.3.0".to_owned(),
                panel_width: 1072,
                panel_height: 1448,
            }),
            ..Settings::default()
        };
        let without = facts_of(&settings.about());
        assert!(!without.contains("Wi-Fi address"), "{without}");
        settings.address = Some("192.168.1.23".to_owned());
        let screen = settings.about();
        assert!(screen.validate(&CLARA_BW_METRICS).is_empty());
        let with = facts_of(&screen);
        assert!(with.contains("192.168.1.23"), "{with}");
        assert!(text_of(&screen).contains("same Wi-Fi network"));
    }

    #[test]
    fn the_about_page_turns_rather_than_running_off_the_panel_and_keeps_every_fact() {
        for metrics in every_size_and_pose() {
            let mut runner = kobo_sdk::AppRunner::with_metrics(Settings::default(), metrics);
            runner.start();
            runner.app_mut().identity = Some(DeviceIdentity {
                profile_id: "CLARA_BW_391".to_owned(),
                model: "Kobo Clara BW".to_owned(),
                device_code: 391,
                firmware: "4.41.23145".to_owned(),
                kernel: "5.10.117".to_owned(),
                runtime_version: "0.3.0".to_owned(),
                panel_width: 1072,
                panel_height: 1448,
            });
            runner.app_mut().address = Some("192.168.1.23".to_owned());
            runner.action(action_id(super::ABOUT));
            // On, which is the longer of the switch's two summaries.
            runner.app_mut().developer_mode = Some(true);
            let pages = runner.app().about_pages(&runner.context()).len();
            if metrics.text_scale.larger().is_some() && metrics.height > metrics.width {
                assert_eq!(pages, 1, "About is one page where it fits");
            }
            let mut seen = String::new();
            let mut rescans = 0;
            let mut switches = 0;
            for page in 0..pages {
                let screen = runner.app().about_for(&runner.context());
                fits(&screen, metrics, &format!("About page {page}"));
                let layout = screen.layout_with(&metrics, &Chrome::measuring(true));
                rescans += usize::from(layout.rect_of_action(action_id(RESCAN)).is_some());
                switches += usize::from(
                    layout
                        .rect_of_action(action_id(super::DEVELOPER_MODE))
                        .is_some(),
                );
                seen.push_str(&facts_of(&screen));
                seen.push_str(&text_of(&screen));
                if page + 1 < pages {
                    assert!(layout.rect_of_action(action_id(MORE)).is_some());
                    runner.action(action_id(MORE));
                }
            }
            assert_eq!(rescans, 0, "{metrics:?}: no refresh mark on About");
            assert_eq!(
                switches, 1,
                "{metrics:?}: the developer mode switch is on one page, whole"
            );
            for fact in [
                "Kobo Clara BW",
                "0.3.0",
                "4.41.23145",
                "192.168.1.23",
                "1072 × 1448 pixels",
                "391",
                "5.10.117",
                "same Wi-Fi network",
            ] {
                assert!(seen.contains(fact), "{metrics:?}: {fact} is on no page");
            }
            runner.action(kobo_sdk::ActionId::BACK);
            runner.action(action_id(super::ABOUT));
            assert_eq!(runner.app().about_page, 0, "About opens on its first page");
        }
    }

    /// About with the reader known and the developer mode choice read as
    /// `kept`, the way opening the page leaves it.
    fn about_with_developer_mode(kept: Option<&str>) -> (Settings, kobo_sdk::Context) {
        use kobo_sdk::KoboApp;
        let mut settings = Settings {
            identity: Some(DeviceIdentity {
                profile_id: "CLARA_BW_391".to_owned(),
                model: "Kobo Clara BW".to_owned(),
                device_code: 391,
                firmware: "4.41.23145".to_owned(),
                kernel: "5.10.117".to_owned(),
                runtime_version: "0.3.0".to_owned(),
                panel_width: 1072,
                panel_height: 1448,
            }),
            ..Settings::default()
        };
        let mut context = kobo_sdk::Context::default();
        settings.on_action(&mut context, action_id(super::ABOUT));
        let loads = context
            .take_commands()
            .into_iter()
            .filter(|command| {
                matches!(
                    command,
                    kobo_sdk::Command::Store(kobo_sdk::StoreRequest::Load { key })
                        if key == super::DEVELOPER_MODE
                )
            })
            .count();
        assert_eq!(loads, 1, "opening About reads the kept choice once");
        settings.on_load(
            &mut context,
            super::DEVELOPER_MODE,
            kobo_sdk::StoreResult::Loaded {
                key: super::DEVELOPER_MODE.to_owned(),
                value: kept.map(|word| word.as_bytes().to_vec()),
            },
        );
        let _ = context.take_commands();
        (settings, context)
    }

    /// The developer mode switch as a screen draws it: its label, its
    /// summary and whether it is on.
    fn developer_switch(screen: &kobo_sdk::Screen) -> Option<(String, String, bool)> {
        screen.nodes.iter().find_map(|node| match node {
            Node::Toggle {
                action,
                label,
                summary,
                on,
                ..
            } if *action == action_id(super::DEVELOPER_MODE) => {
                Some((label.clone(), summary.clone(), *on))
            }
            _ => None,
        })
    }

    /// The question turning developer mode on asks, as its title and
    /// everything written in it, or `None` when it is not up.
    fn developer_question(screen: &kobo_sdk::Screen) -> Option<(String, String)> {
        let overlay = screen.overlay.as_ref()?;
        let words = overlay
            .nodes
            .iter()
            .filter_map(|node| match node {
                Node::Text { text, .. } => Some(text.clone()),
                _ => None,
            })
            .collect::<Vec<_>>()
            .join(" ");
        Some((overlay.title.clone(), words))
    }

    fn developer_saved() -> kobo_sdk::StoreResult {
        kobo_sdk::StoreResult::Saved {
            key: super::DEVELOPER_MODE.to_owned(),
        }
    }

    #[test]
    fn developer_mode_is_off_until_the_kept_choice_says_on_and_is_not_drawn_before_it_is_read() {
        use kobo_sdk::KoboApp;
        let mut unread = Settings {
            identity: about_with_developer_mode(None).0.identity,
            view: View::About,
            ..Settings::default()
        };
        let mut context = kobo_sdk::Context::default();
        assert_eq!(developer_switch(&unread.about()), None);
        // A tap that reached a switch not yet drawn asks nothing and keeps
        // nothing.
        unread.on_action(&mut context, action_id(super::DEVELOPER_MODE));
        assert_eq!(developer_question(&unread.about()), None);
        assert!(saved(&mut context).is_empty());
        // Nor does a choice that could not be read draw one.
        unread.on_load(
            &mut context,
            super::DEVELOPER_MODE,
            kobo_sdk::StoreResult::Denied(kobo_sdk::StoreError::Unwritable),
        );
        assert_eq!(developer_switch(&unread.about()), None);

        for (kept, on) in [
            (None, false),
            (Some("off"), false),
            (Some(""), false),
            (Some("ON"), false),
            (Some("yes"), false),
            (Some("on"), true),
            (Some("on\n"), true),
        ] {
            let (settings, _context) = about_with_developer_mode(kept);
            let summary = if on {
                "On. A computer signed in over SSH can tap and read this screen."
            } else {
                "Lets a computer drive this reader over SSH."
            };
            assert_eq!(
                developer_switch(&settings.about()),
                Some(("Developer mode".to_owned(), summary.to_owned(), on)),
                "{kept:?}"
            );
        }
    }

    #[test]
    fn preview_requires_developer_mode_and_can_only_draw() {
        use kobo_bundles::welcome::{APPS, BACK, BOOKS, DONE, INSTALL, NEXT, SAMPLE, SKIP};
        use kobo_sdk::{Command, KoboApp};
        for kept in [None, Some("off")] {
            let (mut settings, mut context) = about_with_developer_mode(kept);
            settings.on_action(&mut context, action_id(super::PREVIEW_WELCOME));
            assert!(settings.preview.is_none());
        }
        let (mut settings, mut context) = about_with_developer_mode(Some("on"));
        for path in [
            &[SKIP][..],
            &[NEXT, BOOKS, SKIP],
            &[NEXT, SAMPLE, NEXT, INSTALL],
            &[
                NEXT,
                APPS,
                "welcome-bundle-puzzles",
                NEXT,
                "welcome-app-sudoku",
                DONE,
            ],
            &[NEXT, APPS, "welcome-bundle-news", NEXT, BACK, BACK, SKIP],
        ] {
            for name in std::iter::once(super::PREVIEW_WELCOME).chain(path.iter().copied()) {
                settings.on_action(&mut context, action_id(name));
                let commands = context.take_commands();
                assert!(
                    commands.iter().any(|c| matches!(c, Command::SetScreen(_))),
                    "{name}"
                );
                assert!(
                    commands
                        .iter()
                        .all(|c| matches!(c, Command::SetScreen(_) | Command::PutPicture { .. })),
                    "unexpected side effect from {name}"
                );
            }
            assert!(settings.preview.is_none());
            assert!(settings.view == super::View::About);
            assert_eq!(settings.developer_mode, Some(true));
        }
    }

    #[test]
    fn the_developer_mode_switch_is_last_when_preview_is_disabled() {
        let (settings, _context) = about_with_developer_mode(None);
        let screen = settings.about();
        assert!(matches!(
            screen.nodes.last(),
            Some(Node::Toggle { action, .. }) if *action == action_id(super::DEVELOPER_MODE)
        ));
        assert!(screen.validate(&CLARA_BW_METRICS).is_empty());
    }

    #[test]
    fn turning_developer_mode_on_asks_first_and_keeps_nothing_until_the_owner_says_yes() {
        use kobo_sdk::KoboApp;
        let (mut settings, mut context) = about_with_developer_mode(None);
        assert_eq!(developer_question(&settings.about()), None);
        settings.on_action(&mut context, action_id(super::DEVELOPER_MODE));
        assert!(
            saved(&mut context).is_empty(),
            "the tap alone kept a choice"
        );
        let asked = settings.about();
        assert_eq!(
            developer_question(&asked),
            Some((
                "Turn on developer mode?".to_owned(),
                "A computer signed in to this reader over SSH will be able to tap, type and read what is on the screen.".to_owned()
            ))
        );
        // The switch under the question has not moved.
        assert_eq!(developer_switch(&asked).map(|switch| switch.2), Some(false));
        // Its two answers, the way out first, as every question sets them.
        let answers = asked
            .overlay
            .iter()
            .flat_map(|overlay| &overlay.nodes)
            .flat_map(|node| match node {
                Node::Band { slots, .. } => slots.iter().flat_map(|slot| &slot.nodes).collect(),
                other => vec![other],
            })
            .filter_map(|node| match node {
                Node::Button { action, label, .. } => Some((*action, label.as_str())),
                _ => None,
            })
            .collect::<Vec<_>>();
        assert_eq!(
            answers,
            [
                (action_id(super::CANCEL_DEVELOPER), "Cancel"),
                (action_id(super::CONFIRM_DEVELOPER), "Turn on"),
            ]
        );

        settings.on_action(&mut context, action_id(super::CONFIRM_DEVELOPER));
        assert_eq!(
            saved(&mut context),
            [("developer-mode".to_owned(), "on".to_owned())]
        );
        settings.on_save(&mut context, super::DEVELOPER_MODE, developer_saved());
        let on = settings.about();
        assert_eq!(developer_question(&on), None);
        assert_eq!(
            developer_switch(&on).map(|switch| (switch.1, switch.2)),
            Some((
                "On. A computer signed in over SSH can tap and read this screen.".to_owned(),
                true
            ))
        );
    }

    #[test]
    fn cancel_and_the_way_back_put_the_developer_question_away_and_leave_the_mode_off() {
        use kobo_sdk::KoboApp;
        for way_out in [action_id(super::CANCEL_DEVELOPER), kobo_sdk::ActionId::BACK] {
            let (mut settings, mut context) = about_with_developer_mode(Some("off"));
            settings.on_action(&mut context, action_id(super::DEVELOPER_MODE));
            assert!(developer_question(&settings.about()).is_some());
            // Nothing else is heard while the question is up: not a second
            // tap on the switch under it, and not a turn of the page.
            settings.on_action(&mut context, action_id(super::DEVELOPER_MODE));
            settings.on_action(&mut context, action_id(MORE));
            assert!(developer_question(&settings.about()).is_some());
            settings.on_action(&mut context, way_out);
            assert_eq!(settings.view, View::About, "the owner is still on About");
            assert_eq!(developer_question(&settings.about()), None);
            assert_eq!(
                developer_switch(&settings.about()).map(|switch| switch.2),
                Some(false)
            );
            assert!(saved(&mut context).is_empty(), "something was kept");
        }
    }

    #[test]
    fn turning_developer_mode_off_asks_nothing_and_is_kept_on_the_tap() {
        use kobo_sdk::KoboApp;
        let (mut settings, mut context) = about_with_developer_mode(Some("on"));
        settings.on_action(&mut context, action_id(super::DEVELOPER_MODE));
        assert_eq!(developer_question(&settings.about()), None);
        assert_eq!(
            saved(&mut context),
            [("developer-mode".to_owned(), "off".to_owned())]
        );
        // A second tap waits for the first one's save, so a refusal can
        // only ever undo one tap.
        settings.on_action(&mut context, action_id(super::DEVELOPER_MODE));
        assert_eq!(developer_question(&settings.about()), None);
        assert!(saved(&mut context).is_empty());
        settings.on_save(&mut context, super::DEVELOPER_MODE, developer_saved());
        assert_eq!(
            developer_switch(&settings.about()).map(|switch| (switch.1, switch.2)),
            Some((
                "Lets a computer drive this reader over SSH.".to_owned(),
                false
            ))
        );
    }

    #[test]
    fn a_developer_mode_save_that_is_refused_puts_the_switch_back_and_says_so() {
        use kobo_sdk::KoboApp;
        let refused = || kobo_sdk::StoreResult::Denied(kobo_sdk::StoreError::Unwritable);
        let (mut settings, mut context) = about_with_developer_mode(None);
        settings.on_action(&mut context, action_id(super::DEVELOPER_MODE));
        settings.on_action(&mut context, action_id(super::CONFIRM_DEVELOPER));
        settings.on_save(&mut context, super::DEVELOPER_MODE, refused());
        assert_eq!(
            developer_switch(&settings.about()).map(|switch| (switch.1, switch.2)),
            Some(("Could not be saved".to_owned(), false))
        );
        // And the other way: a reader that could not be turned off still
        // shows on, because on is what it is.
        let (mut settings, mut context) = about_with_developer_mode(Some("on"));
        settings.on_action(&mut context, action_id(super::DEVELOPER_MODE));
        settings.on_save(&mut context, super::DEVELOPER_MODE, refused());
        assert_eq!(
            developer_switch(&settings.about()).map(|switch| (switch.1, switch.2)),
            Some(("Could not be saved".to_owned(), true))
        );
        // Reading the choice again clears the complaint.
        settings.on_load(
            &mut context,
            super::DEVELOPER_MODE,
            kobo_sdk::StoreResult::Loaded {
                key: super::DEVELOPER_MODE.to_owned(),
                value: Some(b"on".to_vec()),
            },
        );
        assert_eq!(
            developer_switch(&settings.about()).map(|switch| switch.1),
            Some("On. A computer signed in over SSH can tap and read this screen.".to_owned())
        );
    }

    #[test]
    fn the_developer_question_fits_the_panel_at_every_size_held_either_way() {
        for metrics in every_size_and_pose() {
            let mut runner = kobo_sdk::AppRunner::with_metrics(Settings::default(), metrics);
            runner.start();
            runner.app_mut().identity = about_with_developer_mode(None).0.identity;
            runner.action(action_id(super::ABOUT));
            runner.app_mut().developer_mode = Some(false);
            // Asked from whichever page the switch landed on.
            let pages = runner.app().about_pages(&runner.context()).len();
            for _ in 1..pages {
                runner.action(action_id(MORE));
            }
            runner.action(action_id(super::DEVELOPER_MODE));
            let screen = runner.app().about_for(&runner.context());
            assert!(developer_question(&screen).is_some(), "{metrics:?}");
            fits(&screen, metrics, "The developer mode question");
            let layout = screen.layout_with(&metrics, &Chrome::measuring(true));
            for answer in [super::CONFIRM_DEVELOPER, super::CANCEL_DEVELOPER] {
                assert!(
                    layout.rect_of_action(action_id(answer)).is_some(),
                    "{metrics:?}: {answer} cannot be reached"
                );
            }
        }
    }

    /// Every screen this file changes, at the default and the largest text
    /// size, held either way, measured through a runner so the faces are the
    /// ones the runtime measures with.
    fn every_size_and_pose() -> Vec<kobo_sdk::DisplayMetrics> {
        let mut largest = CLARA_BW_METRICS;
        while let Some(larger) = largest.text_scale.larger() {
            largest.text_scale = larger;
        }
        [CLARA_BW_METRICS, largest]
            .into_iter()
            .flat_map(|metrics| {
                [
                    metrics,
                    kobo_sdk::DisplayMetrics {
                        width: metrics.height,
                        height: metrics.width,
                        ..metrics
                    },
                ]
            })
            .collect()
    }

    /// Names the panel a test process was started to check.
    const PANEL: &str = "KOBO_SETTINGS_TEST_PANEL";

    /// The panels Cobalt supports, by the geometry that decides what fits:
    /// the Claras, the 7 inch Libras, the Elipsa 2E and the Nia.
    const PANELS: [(&str, i32, i32, i32); 4] = [
        ("clara", 1072, 1448, 300),
        ("libra", 1264, 1680, 300),
        ("elipsa", 1404, 1872, 227),
        ("nia", 758, 1024, 212),
    ];

    /// Runs the ignored test `test` once for every panel in `PANELS`, each
    /// in a process of its own.
    ///
    /// Type is sized once for a whole process, for the first panel a runner
    /// is made for, so a loop over panels in one process measures all of
    /// them in a Clara's type. On a Nia that is two fifths too large, and the
    /// question here is whether words fit.
    fn on_every_panel_in_a_process_of_its_own(test: &str) {
        let tests = std::env::current_exe().expect("the test binary has a path");
        for (panel, ..) in PANELS {
            let output = std::process::Command::new(&tests)
                .args([&format!("tests::{test}"), "--exact", "--ignored"])
                .env(PANEL, panel)
                .output()
                .expect("the test binary runs");
            let said = String::from_utf8_lossy(&output.stdout);
            // A name that matches nothing runs nothing and succeeds.
            assert!(
                output.status.success() && said.contains("1 passed"),
                "{panel}:\n{said}"
            );
        }
    }

    /// The panel this process was started for, upright and sideways, at
    /// every text size: the Clara when it was started for none.
    fn this_panel_at_every_size() -> Vec<kobo_sdk::DisplayMetrics> {
        let wanted = std::env::var(PANEL).unwrap_or_else(|_| "clara".to_owned());
        let (_, width, height, density) = PANELS
            .into_iter()
            .find(|(name, ..)| *name == wanted)
            .expect("the panel is one of PANELS");
        let mut scale = CLARA_BW_METRICS.text_scale;
        while let Some(smaller) = scale.smaller() {
            scale = smaller;
        }
        let mut every = Vec::new();
        loop {
            let upright = kobo_sdk::DisplayMetrics::for_panel(width, height, density, scale);
            every.push(upright);
            every.push(upright.oriented(kobo_sdk::Orientation::Landscape));
            match scale.larger() {
                Some(larger) => scale = larger,
                None => return every,
            }
        }
    }

    #[test]
    fn incomplete_storage_keeps_capacity_without_guessing_the_remainder() {
        use kobo_sdk::{AppRunner, StoreResult};
        for metrics in every_size_and_pose() {
            let context = AppRunner::with_metrics(Settings::default(), metrics).context();
            for (rows, message) in [("", "scan limit"), ("30 20 0 Books", "Some apps omitted")] {
                let mut storage = super::storage::Storage::default();
                storage.receive(StoreResult::Loaded {
                    key: kobo_policy::storage::KEY.into(),
                    value: Some(format!("13394984960 12553781248 partial\n{rows}").into_bytes()),
                });
                let screen = storage.screen(&context);
                fits(&screen, metrics, "partial storage");
                let text = drawn_words(&screen);
                assert!(text.contains(message) && !text.contains("Other files"));
            }
        }
    }

    #[test]
    fn storage_pages_and_details_fit_and_return_to_the_same_rank() {
        use kobo_sdk::{AppRunner, StoreResult};
        for metrics in every_size_and_pose() {
            let mut context = AppRunner::with_metrics(Settings::default(), metrics).context();
            let mut storage = super::storage::Storage::default();
            let mut report = String::from("13394984960 12553781248\n");
            for i in 0..52 {
                report.push_str(&format!("688128 15485 8192 Example {i}\n"));
            }
            storage.open(&mut context);
            assert!(drawn_words(&storage.screen(&context)).contains("Measuring"));
            storage.receive(StoreResult::Loaded {
                key: kobo_policy::storage::KEY.into(),
                value: Some(report.into_bytes()),
            });
            let first = storage.screen(&context);
            fits(&first, metrics, "storage");
            assert!(drawn_words(&first).contains("Example 0"));
            storage.action(&mut context, action_id(super::MORE));
            let second = storage.screen(&context);
            fits(&second, metrics, "storage page two");
            let layout = second.layout_with(&metrics, &Chrome::measuring(true));
            let action = (1..52)
                .map(|i| action_id(&format!("usage-{i}")))
                .find(|id| layout.rect_of_action(*id).is_some())
                .expect("app on the second page");
            storage.action(&mut context, action);
            let details = storage.screen(&context);
            fits(&details, metrics, "storage details");
            assert!(drawn_words(&details).contains("Documents and data"));
            assert!(storage.action(&mut context, kobo_sdk::ActionId::BACK));
            assert_eq!(storage.screen(&context), second);
            assert!(!storage.action(&mut context, kobo_sdk::ActionId::BACK));
        }
    }

    #[test]
    fn the_apps_that_stay_awake_are_in_reach_on_every_panel_at_every_text_size() {
        on_every_panel_in_a_process_of_its_own(
            "the_apps_that_stay_awake_are_in_reach_on_this_panel_at_every_text_size",
        );
    }

    #[test]
    #[ignore = "started once for each panel by the test above"]
    fn the_apps_that_stay_awake_are_in_reach_on_this_panel_at_every_text_size() {
        for metrics in this_panel_at_every_size() {
            crate::awake_apps_tests::everything_is_in_reach(metrics);
        }
    }

    #[test]
    fn every_update_screen_fits_every_panel_at_every_text_size() {
        on_every_panel_in_a_process_of_its_own(
            "every_update_screen_fits_this_panel_at_every_text_size",
        );
    }

    #[test]
    #[ignore = "run once for each panel, in a process of its own, by the test above"]
    fn every_update_screen_fits_this_panel_at_every_text_size() {
        let notes = super::release_notes::parse(super::release_notes::RELEASE_0_3_41);
        let flows = [
            super::UpdateFlow::Idle,
            super::UpdateFlow::Checking {
                channel: UpdateChannel::Stable,
            },
            super::UpdateFlow::UpToDate {
                latest: "0.3.41".to_owned(),
            },
            super::UpdateFlow::Ahead {
                latest: "0.3.40".to_owned(),
            },
            super::UpdateFlow::Ready {
                version: "0.3.42".to_owned(),
                url: "https://example.test/KoboRoot.tgz".to_owned(),
                sha256: "a".repeat(64),
                notes: Vec::new(),
            },
            super::UpdateFlow::Ready {
                version: "0.3.42".to_owned(),
                url: "https://example.test/KoboRoot.tgz".to_owned(),
                sha256: "a".repeat(64),
                notes,
            },
            super::UpdateFlow::Installing {
                version: "0.3.42".to_owned(),
            },
            super::UpdateFlow::Installed {
                version: "0.3.42".to_owned(),
            },
            super::UpdateFlow::Offline,
            super::UpdateFlow::Failed("The download did not match its digest.".to_owned()),
        ];
        for metrics in this_panel_at_every_size() {
            let context = kobo_sdk::AppRunner::with_metrics(Settings::default(), metrics).context();
            for update in flows.clone() {
                let what = format!("{update:?}");
                let settings = Settings {
                    update,
                    auto_update: Some((true, true)),
                    update_channel: Some(UpdateChannel::Stable),
                    ..Settings::default()
                };
                let screen = settings.update_for(&context);
                fits(&screen, metrics, &what);
                if changes_on(&screen).is_empty() {
                    centred_status(&screen, metrics);
                }
            }
        }
    }

    fn fits(screen: &kobo_sdk::Screen, metrics: kobo_sdk::DisplayMetrics, what: &str) {
        let report = screen.diagnostics(&metrics, &Chrome::measuring(true));
        assert!(
            !report.has_errors(),
            "{what} on {metrics:?}: {:?}",
            report.issues
        );
    }

    #[test]
    fn the_automatic_update_switches_say_what_is_true_now_and_read_whole_at_every_size() {
        for (cobalt, apps) in [(true, true), (true, false), (false, true), (false, false)] {
            let (cobalt_now, apps_now) = super::auto_update_summaries(cobalt, apps);
            // Every step, smallest to largest. Settings reaches the scale
            // through the SDK's metrics, which name no list of steps.
            let mut smallest = CLARA_BW_METRICS.text_scale;
            while let Some(smaller) = smallest.smaller() {
                smallest = smaller;
            }
            let steps = std::iter::successors(Some(smallest), |scale| scale.larger());
            for text_scale in steps {
                for (width, height) in [(1072, 1448), (1448, 1072)] {
                    let metrics = kobo_sdk::DisplayMetrics {
                        text_scale,
                        width,
                        height,
                        ..CLARA_BW_METRICS
                    };
                    let runner = kobo_sdk::AppRunner::with_metrics(Settings::default(), metrics);
                    let settings = Settings {
                        view: View::UpdateOptions,
                        auto_update: Some((cobalt, apps)),
                        update_channel: Some(UpdateChannel::Stable),
                        ..Settings::default()
                    };
                    let screen = settings.update_options_for(&runner.context());
                    let summaries: Vec<(String, bool)> = screen
                        .nodes
                        .iter()
                        .filter_map(|node| match node {
                            Node::Toggle { summary, on, .. } => Some((summary.clone(), *on)),
                            _ => None,
                        })
                        .collect();
                    let said = |now: &str, on: bool| {
                        // Where the panel holds it, the line is there and says
                        // what is true now; where it does not, it goes whole.
                        if text_scale == CLARA_BW_METRICS.text_scale && width < height {
                            (now.to_owned(), on)
                        } else if summaries.iter().all(|(summary, _)| summary.is_empty()) {
                            (String::new(), on)
                        } else {
                            (now.to_owned(), on)
                        }
                    };
                    assert_eq!(
                        summaries,
                        [said(cobalt_now, cobalt), said(apps_now, apps)],
                        "{text_scale:?} {width}x{height}"
                    );
                    // They restate the switch, so they go before the
                    // sentence that warns about Beta.
                    if summaries.iter().any(|(summary, _)| !summary.is_empty()) {
                        assert!(
                            format!("{screen:?}").contains("Beta may have bugs"),
                            "{text_scale:?} {width}x{height}"
                        );
                    }
                    let layout = screen.layout_with(&metrics, &Chrome::measuring(true));
                    for (summary, _) in summaries.iter().filter(|(summary, _)| !summary.is_empty())
                    {
                        assert!(
                            layout
                                .nodes
                                .iter()
                                .any(|node| node.text_lines.iter().any(|line| line == summary)),
                            "{summary:?} is cut at {text_scale:?} {width}x{height}"
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn every_update_screen_and_the_update_options_fit_at_every_size() {
        let flows = [
            super::UpdateFlow::Idle,
            super::UpdateFlow::UpToDate {
                latest: "0.1.0".to_owned(),
            },
            super::UpdateFlow::Ahead {
                latest: "0.1.0".to_owned(),
            },
            super::UpdateFlow::Offline,
            super::UpdateFlow::Failed(
                "The update server did not answer. Check that Wi-Fi reaches the internet, then try again."
                    .to_owned(),
            ),
        ];
        for metrics in every_size_and_pose() {
            let runner = kobo_sdk::AppRunner::with_metrics(Settings::default(), metrics);
            let context = runner.context();
            for flow in &flows {
                let settings = Settings {
                    view: View::Update,
                    update: flow.clone(),
                    auto_update: Some((true, false)),
                    update_channel: Some(UpdateChannel::Stable),
                    ..Settings::default()
                };
                fits(&settings.update(), metrics, &format!("{flow:?}"));
            }
            for (cobalt, apps) in [(true, true), (false, false)] {
                let mut settings = Settings {
                    view: View::UpdateOptions,
                    auto_update: Some((cobalt, apps)),
                    update_channel: Some(UpdateChannel::Beta),
                    ..Settings::default()
                };
                fits(&settings.update_options_for(&context), metrics, "options");
                let confirm = settings.update_channel_confirmation_for(&context);
                fits(&confirm, metrics, "confirm");
                let layout = confirm.layout_with(&metrics, &Chrome::measuring(true));
                for answer in [CONFIRM_CHANNEL, CANCEL_CHANNEL] {
                    assert!(
                        layout.rect_of_action(action_id(answer)).is_some(),
                        "{answer}"
                    );
                }
                settings.choice_trouble =
                    Some("Something else is using that right now. Try again in a moment.".into());
                let options = settings.update_options_for(&context);
                fits(&options, metrics, "options with trouble");
                let layout = options.layout_with(&metrics, &Chrome::measuring(true));
                for choice in [CHANNEL_STABLE, CHANNEL_BETA, AUTO_COBALT, AUTO_APPS] {
                    assert!(
                        layout.rect_of_action(action_id(choice)).is_some(),
                        "{choice}"
                    );
                }
            }
        }
    }

    #[test]
    fn choosing_the_other_channel_asks_first_and_choosing_the_current_one_does_nothing() {
        use kobo_sdk::{AppRunner, Command};
        let mut runner = AppRunner::new(Settings::default());
        runner.start();
        runner.app_mut().update_channel = Some(UpdateChannel::Stable);
        runner.app_mut().auto_update = Some((false, false));
        runner.action(action_id(super::UPDATE));
        runner.action(action_id(super::UPDATE_OPTIONS));
        let commands = runner.action(action_id(CHANNEL_STABLE));
        assert_eq!(runner.app().view, View::UpdateOptions);
        assert!(!commands
            .iter()
            .any(|command| matches!(command, Command::Device(_))));
        runner.action(action_id(CHANNEL_BETA));
        assert_eq!(runner.app().view, View::UpdateChannelConfirm);
        let commands = runner.action(action_id(CONFIRM_CHANNEL));
        assert!(commands.iter().any(|command| matches!(
            command,
            Command::Device(DeviceRequest::SetUpdateChannel {
                channel: UpdateChannel::Beta
            })
        )));
        assert_eq!(runner.app().view, View::UpdateOptions);
        runner.action(kobo_sdk::ActionId::BACK);
        assert_eq!(runner.app().view, View::Update);
    }

    #[test]
    fn a_choice_the_runtime_would_not_keep_is_said_over_the_choices() {
        let mut settings = Settings {
            view: View::UpdateOptions,
            auto_update: Some((false, false)),
            update_channel: Some(UpdateChannel::Stable),
            ..Settings::default()
        };
        let mut context = kobo_sdk::Context::default();
        kobo_sdk::KoboApp::on_device_result(
            &mut settings,
            &mut context,
            DeviceRequest::SetAutoUpdate {
                cobalt: true,
                apps: false,
            },
            DeviceResult::Denied(DenyReason::Busy),
        );
        assert!(settings.update_options().nodes.iter().any(|node| matches!(
            node,
            Node::Banner { level: BannerLevel::Error, text, .. } if text.contains("Try again")
        )));
        kobo_sdk::KoboApp::on_device_result(
            &mut settings,
            &mut context,
            DeviceRequest::ReadAutoUpdate,
            DeviceResult::AutoUpdate {
                cobalt: false,
                apps: false,
            },
        );
        assert!(!settings
            .update_options()
            .nodes
            .iter()
            .any(|node| matches!(node, Node::Banner { .. })));
    }

    #[test]
    fn an_automatic_update_switch_applies_on_the_tap() {
        use kobo_sdk::{AppRunner, Command};
        let mut runner = AppRunner::new(Settings::default());
        runner.start();
        runner.app_mut().update_channel = Some(UpdateChannel::Stable);
        runner.app_mut().auto_update = Some((true, false));
        runner.action(action_id(super::UPDATE));
        let commands = runner.action(action_id(AUTO_APPS));
        assert!(commands.iter().any(|command| matches!(
            command,
            Command::Device(DeviceRequest::SetAutoUpdate {
                cobalt: true,
                apps: true
            })
        )));
    }

    #[test]
    fn a_failed_check_offers_one_retry_below_the_reason() {
        let screen = Settings {
            view: View::Update,
            update: super::UpdateFlow::Failed("That took too long. Try again.".to_owned()),
            ..Settings::default()
        }
        .update();
        assert!(drawn_words(&screen).contains("That took too long. Try again."));
        assert!(matches!(screen.nodes.last(), Some(Node::Button {
            action, label, emphasis: Emphasis::Primary, ..
        }) if *action == action_id(super::CHECK) && label == "Try again"));
    }

    #[test]
    fn each_radio_is_a_switch_showing_its_state_and_a_tap_flips_it() {
        use kobo_sdk::{AppRunner, Command};
        for (view, open) in [
            (View::Wifi, super::WIFI),
            (View::Bluetooth, super::BLUETOOTH),
        ] {
            let mut runner = AppRunner::new(Settings::default());
            runner.start();
            runner.action(action_id(open));
            runner.app_mut().wifi_state = RadioState::On;
            runner.app_mut().bluetooth_state = RadioState::Off;
            let screen = match view {
                View::Wifi => runner.app().wifi(),
                _ => runner.app().bluetooth(),
            };
            let on = screen.nodes.iter().find_map(|node| match node {
                Node::Toggle { action, on, .. } if *action == action_id(TOGGLE) => Some(*on),
                _ => None,
            });
            assert_eq!(on, Some(view == View::Wifi), "{view:?}");
            let commands = runner.action(action_id(TOGGLE));
            assert!(
                commands.iter().any(|command| matches!(
                    command,
                    Command::Device(
                        DeviceRequest::SetWifi { enabled: false }
                            | DeviceRequest::SetBluetooth { enabled: true }
                    )
                )),
                "{view:?}: {commands:?}"
            );
        }
    }

    #[test]
    fn bluetooth_that_comes_back_off_after_being_turned_on_says_it_did_not_start() {
        let mut settings = Settings {
            view: View::Bluetooth,
            bluetooth_state: RadioState::Off,
            ..Settings::default()
        };
        let mut context = kobo_sdk::Context::default();
        kobo_sdk::KoboApp::on_device_result(
            &mut settings,
            &mut context,
            DeviceRequest::SetBluetooth { enabled: true },
            DeviceResult::Bluetooth {
                available: true,
                enabled: false,
                devices: Vec::new(),
                restart_on_exit: true,
            },
        );
        let screen = format!("{:?}", settings.bluetooth());
        assert!(screen.contains("Bluetooth did not start"), "{screen}");
        // Turning it off and getting off back is what was asked for.
        let mut settings = Settings {
            view: View::Bluetooth,
            bluetooth_state: RadioState::On,
            ..Settings::default()
        };
        kobo_sdk::KoboApp::on_device_result(
            &mut settings,
            &mut context,
            DeviceRequest::SetBluetooth { enabled: false },
            DeviceResult::Bluetooth {
                available: true,
                enabled: false,
                devices: Vec::new(),
                restart_on_exit: true,
            },
        );
        assert!(!format!("{:?}", settings.bluetooth()).contains("did not start"));
    }

    #[test]
    fn the_wifi_switch_says_which_network_is_joined() {
        let settings = Settings {
            wifi_state: RadioState::On,
            connected_ssid: Some("Library".to_owned()),
            ..Settings::default()
        };
        assert!(settings.wifi().nodes.iter().any(|node| matches!(
            node,
            Node::Toggle { summary, on: true, .. } if summary == "Connected to Library"
        )));
    }

    /// The password goes to the runtime as a mask of its length, because the
    /// runtime draws a secret field as dots anyway and keeps every frame it is
    /// sent until the next one arrives.
    #[test]
    fn the_wifi_password_field_is_a_secret_that_never_carries_the_password() {
        let mut settings = Settings {
            view: View::WifiPassword,
            selected_ssid: Some("Library".to_owned()),
            ..Settings::default()
        };
        for character in "hunter22".chars() {
            let column = "qwertyuiop".find(character);
            if let Some(column) = column {
                settings
                    .password
                    .press(action_id(&format!("kb.r0c{column}")));
            }
        }
        let typed = settings.password.text().to_owned();
        assert!(!typed.is_empty());
        let screen = settings.wifi_password();
        let field = screen
            .nodes
            .iter()
            .find_map(|node| match node {
                Node::Field {
                    value,
                    label,
                    hint,
                    kind,
                    ..
                } => Some((value.clone(), label.clone(), hint.clone(), *kind)),
                _ => None,
            })
            .expect("a password field");
        assert_eq!(field.0.chars().count(), typed.chars().count());
        assert!(!format!("{:?}", screen.nodes).contains(&typed));
        assert_eq!(field.1.as_deref(), Some("Password for Library"));
        assert_eq!(field.2.as_deref(), Some("8 to 63 characters"));
        assert_eq!(field.3, kobo_sdk::FieldKind::Secret);
    }

    #[test]
    fn a_refused_wifi_password_is_said_under_the_field_at_every_size() {
        for metrics in every_size_and_pose() {
            let _runner = kobo_sdk::AppRunner::with_metrics(Settings::default(), metrics);
            let settings = Settings {
                view: View::WifiPassword,
                selected_ssid: Some("A secured wireless network with a long name".to_owned()),
                trouble: Some((
                    Topic::Wifi,
                    "A Wi-Fi password has 8 to 63 characters.".to_owned(),
                )),
                ..Settings::default()
            };
            let screen = settings.wifi_password();
            assert!(screen.nodes.iter().any(|node| matches!(
                node,
                Node::Field { error: Some(error), .. } if error.contains("8 to 63")
            )));
            assert!(!screen
                .nodes
                .iter()
                .any(|node| matches!(node, Node::Banner { .. } | Node::Heading { .. })));
            fits(&screen, metrics, "Wi-Fi password");
        }
    }

    #[test]
    fn a_failed_reading_offers_to_read_again_from_its_banner_at_every_size() {
        for metrics in every_size_and_pose() {
            let context = kobo_sdk::AppRunner::with_metrics(Settings::default(), metrics).context();
            let mut settings = Settings {
                battery: Some(BatteryDetail {
                    percent: Some(28),
                    status: Some("Discharging".to_owned()),
                    health: Some("Good".to_owned()),
                    technology: Some("Li-ion".to_owned()),
                    decidegrees: Some(290),
                    microvolts: Some(3_720_000),
                    microamps: Some(-180_000),
                    charge_now: Some(420_000),
                    charge_full: Some(1_480_000),
                    charge_full_design: Some(1_500_000),
                }),
                identity: Some(DeviceIdentity {
                    profile_id: "CLARA_BW_391".to_owned(),
                    model: "Kobo Clara BW".to_owned(),
                    device_code: 391,
                    firmware: "4.41.23145".to_owned(),
                    kernel: "5.10.117".to_owned(),
                    runtime_version: "0.3.0".to_owned(),
                    panel_width: 1072,
                    panel_height: 1448,
                }),
                ..Settings::default()
            };
            for topic in [Topic::Battery, Topic::About] {
                settings.trouble = Some((
                    topic,
                    "Something else is using that right now. Try again in a moment.".to_owned(),
                ));
                let screens = if topic == Topic::Battery {
                    vec![settings.battery()]
                } else {
                    (0..settings.about_pages(&context).len())
                        .map(|page| {
                            settings.about_page = page;
                            settings.about_for(&context)
                        })
                        .collect()
                };
                for screen in screens {
                    let rescans = screen
                        .nodes
                        .iter()
                        .filter(|node| match node {
                            Node::Banner {
                                action: Some(action),
                                ..
                            } => action.action == action_id(RESCAN),
                            Node::Button { action, .. } => *action == action_id(RESCAN),
                            _ => false,
                        })
                        .count();
                    assert_eq!(rescans, 1, "{topic:?}: one way to read again");
                    fits(&screen, metrics, &format!("{topic:?}"));
                }
            }
        }
    }

    fn wifi_reading(connected: Option<&str>, networks: Vec<WifiNetwork>) -> DeviceResult {
        DeviceResult::Wifi {
            available: true,
            enabled: true,
            connected_ssid: connected.map(str::to_owned),
            networks,
        }
    }

    fn network(ssid: &str, secured: bool, connected: bool) -> WifiNetwork {
        WifiNetwork {
            ssid: ssid.to_owned(),
            signal_dbm: -65,
            secured,
            connected,
        }
    }

    #[test]
    fn a_refused_update_choice_leaves_the_check_on_offer_and_goes_once_a_choice_is_kept() {
        let mut settings = Settings {
            view: View::UpdateOptions,
            auto_update: Some((true, true)),
            update_channel: Some(UpdateChannel::Beta),
            ..Settings::default()
        };
        let mut context = kobo_sdk::Context::default();
        kobo_sdk::KoboApp::on_device_result(
            &mut settings,
            &mut context,
            DeviceRequest::SetAutoUpdate {
                cobalt: true,
                apps: false,
            },
            DeviceResult::Denied(DenyReason::PolicyRejected),
        );
        assert_eq!(settings.update, super::UpdateFlow::Idle);
        let update = drawn_words(&settings.update());
        assert!(update.contains("Cobalt did not allow Settings"), "{update}");
        assert!(update.contains("Check now"), "{update}");
        kobo_sdk::KoboApp::on_device_result(
            &mut settings,
            &mut context,
            DeviceRequest::SetAutoUpdate {
                cobalt: true,
                apps: false,
            },
            DeviceResult::AutoUpdate {
                cobalt: true,
                apps: false,
            },
        );
        let update = drawn_words(&settings.update());
        assert!(!update.contains("did not allow"), "{update}");
        assert!(update.contains("Check now"), "{update}");
    }

    #[test]
    fn leaving_a_network_shows_on_its_row_at_once_and_a_second_tap_asks_nothing() {
        use kobo_sdk::{AppRunner, Command};
        let mut runner = AppRunner::new(Settings::default());
        runner.start();
        runner.action(action_id(super::WIFI));
        runner.app_mut().wifi_state = RadioState::On;
        runner.app_mut().connected_ssid = Some("Library".to_owned());
        runner.app_mut().networks = vec![network("Library", false, true)];
        let tap = action_id(&super::network_action("Library"));
        let commands = runner.action(tap);
        assert!(commands
            .iter()
            .any(|command| matches!(command, Command::Device(DeviceRequest::DisconnectWifi))));
        let words = drawn_words(&runner.app().wifi());
        assert!(words.contains("Disconnecting from Library"), "{words}");
        assert!(!words.contains("Tap to disconnect"), "{words}");
        let again = runner.action(tap);
        assert!(!again
            .iter()
            .any(|command| matches!(command, Command::Device(_))));
        // The list still says connected from the last scan; the radio's
        // own answer is what counts.
        let mut context = kobo_sdk::Context::default();
        kobo_sdk::KoboApp::on_device_result(
            runner.app_mut(),
            &mut context,
            DeviceRequest::ReadWifi,
            wifi_reading(None, Vec::new()),
        );
        let words = drawn_words(&runner.app().wifi());
        assert!(words.contains("Not connected"), "{words}");
        assert!(!words.contains("Tap to disconnect"), "{words}");
        assert!(!words.contains("Disconnecting"), "{words}");
    }

    #[test]
    fn a_join_says_it_is_joining_and_says_so_when_the_network_never_comes() {
        use kobo_sdk::{AppRunner, Command};
        let mut runner = AppRunner::new(Settings::default());
        runner.start();
        runner.action(action_id(super::WIFI));
        runner.app_mut().wifi_state = RadioState::On;
        runner.app_mut().networks = vec![network("Library", false, false)];
        let commands = runner.action(action_id(&super::network_action("Library")));
        assert!(commands.iter().any(|command| matches!(
            command,
            Command::Device(DeviceRequest::JoinWifi { ssid, .. }) if ssid == "Library"
        )));
        let words = drawn_words(&runner.app().wifi());
        assert!(words.contains("Joining Library"), "{words}");
        // Readings that do not name the network keep it joining.
        let mut context = kobo_sdk::Context::default();
        let app = runner.app_mut();
        kobo_sdk::KoboApp::on_device_result(
            app,
            &mut context,
            DeviceRequest::ReadWifi,
            wifi_reading(None, Vec::new()),
        );
        assert!(drawn_words(&app.wifi()).contains("Joining Library"));
        // Out of patience, it says the join did not work.
        app.wifi_busy = None;
        app.join_failed = Some(("Upstairs".to_owned(), true));
        let words = drawn_words(&app.wifi());
        assert!(
            words.contains("Could not join Upstairs. Check the password"),
            "{words}"
        );
        // A reading that names a network takes the complaint away.
        kobo_sdk::KoboApp::on_device_result(
            app,
            &mut context,
            DeviceRequest::ReadWifi,
            wifi_reading(Some("Library"), Vec::new()),
        );
        assert!(!drawn_words(&app.wifi()).contains("Could not join"));
    }

    #[test]
    fn a_join_that_never_shows_on_a_reading_gives_up_after_its_patience() {
        let mut settings = Settings {
            view: View::Wifi,
            wifi_state: RadioState::On,
            ..Settings::default()
        };
        let mut context = kobo_sdk::Context::default();
        settings.start_join(&mut context, "Upstairs".to_owned(), true);
        for _ in 0..super::JOIN_PATIENCE_SECONDS / 5 {
            let task = context
                .take_commands()
                .into_iter()
                .find_map(|command| match command {
                    kobo_sdk::Command::Spawn { task, .. } => Some(task),
                    _ => None,
                })
                .expect("the join clock is armed");
            kobo_sdk::KoboApp::on_task(
                &mut settings,
                &mut context,
                task,
                kobo_sdk::TaskOutcome::Completed(Vec::new()),
            );
        }
        assert!(settings.wifi_busy.is_none());
        assert_eq!(settings.join_failed, Some(("Upstairs".to_owned(), true)));
    }

    #[test]
    fn the_wifi_switch_answers_the_tap_before_the_radio_does() {
        use kobo_sdk::AppRunner;
        let mut runner = AppRunner::new(Settings::default());
        runner.start();
        runner.action(action_id(super::WIFI));
        runner.app_mut().wifi_state = RadioState::Off;
        runner.action(action_id(TOGGLE));
        let screen = runner.app().wifi();
        assert!(screen.nodes.iter().any(|node| matches!(
            node,
            Node::Toggle { on: true, summary, .. } if summary == "Turning on…"
        )));
    }

    #[test]
    fn the_bluetooth_switch_says_it_is_turning_on_while_the_radio_comes_up() {
        use kobo_sdk::{AppRunner, Command};
        let mut runner = AppRunner::new(Settings::default());
        runner.start();
        runner.action(action_id(super::BLUETOOTH));
        runner.app_mut().bluetooth_state = RadioState::Off;
        runner.action(action_id(TOGGLE));
        let words = drawn_words(&runner.app().bluetooth());
        assert!(words.contains("Turning on"), "{words}");
        // A second tap while it comes up asks nothing more of the radio.
        let again = runner.action(action_id(TOGGLE));
        assert!(!again
            .iter()
            .any(|command| matches!(command, Command::Device(_))));
        let mut context = kobo_sdk::Context::default();
        kobo_sdk::KoboApp::on_device_result(
            runner.app_mut(),
            &mut context,
            DeviceRequest::SetBluetooth { enabled: true },
            DeviceResult::Bluetooth {
                available: true,
                enabled: true,
                devices: Vec::new(),
                restart_on_exit: false,
            },
        );
        assert!(!drawn_words(&runner.app().bluetooth()).contains("Turning on"));
    }

    #[test]
    fn a_second_start_in_one_boot_says_bluetooth_starts_once_per_boot() {
        let off = DeviceResult::Bluetooth {
            available: true,
            enabled: false,
            devices: Vec::new(),
            restart_on_exit: true,
        };
        let mut settings = Settings {
            view: View::Bluetooth,
            bluetooth_state: RadioState::Off,
            restart_on_exit: true,
            ..Settings::default()
        };
        let words = drawn_words(&settings.bluetooth());
        assert!(
            words.contains("Restart the reader to turn it on again"),
            "{words}"
        );
        let mut context = kobo_sdk::Context::default();
        kobo_sdk::KoboApp::on_device_result(
            &mut settings,
            &mut context,
            DeviceRequest::SetBluetooth { enabled: true },
            off.clone(),
        );
        let words = drawn_words(&settings.bluetooth());
        assert!(
            words.contains("once each time the reader is turned on"),
            "{words}"
        );
        // The first start of a boot that fails is a different failure.
        let mut first = Settings {
            view: View::Bluetooth,
            bluetooth_state: RadioState::Off,
            ..Settings::default()
        };
        kobo_sdk::KoboApp::on_device_result(
            &mut first,
            &mut context,
            DeviceRequest::SetBluetooth { enabled: true },
            off,
        );
        assert!(drawn_words(&first.bluetooth()).contains("Bluetooth did not start"));
    }

    #[test]
    fn a_connected_bluetooth_device_says_a_tap_disconnects_it() {
        let settings = Settings {
            bluetooth_state: RadioState::On,
            devices: vec![bluetooth_device(0)],
            ..Settings::default()
        };
        let words = drawn_words(&settings.bluetooth());
        assert!(words.contains("Connected · Tap to disconnect"), "{words}");
    }

    #[test]
    fn the_battery_page_reads_the_gauge_again_while_it_is_open() {
        let mut settings = Settings::default();
        let mut context = kobo_sdk::Context::default();
        kobo_sdk::KoboApp::on_action(&mut settings, &mut context, action_id(super::BATTERY));
        let task = context
            .take_commands()
            .into_iter()
            .find_map(|command| match command {
                kobo_sdk::Command::Spawn { task, .. } => Some(task),
                _ => None,
            })
            .expect("the battery clock is armed");
        kobo_sdk::KoboApp::on_task(
            &mut settings,
            &mut context,
            task,
            kobo_sdk::TaskOutcome::Completed(Vec::new()),
        );
        assert!(context.take_commands().iter().any(|command| matches!(
            command,
            kobo_sdk::Command::Device(DeviceRequest::ReadBatteryDetail)
        )));
    }

    #[test]
    fn a_refused_reading_does_not_also_say_it_is_still_reading() {
        let settings = Settings {
            trouble: Some((
                Topic::About,
                "Cobalt did not allow Settings to do that.".to_owned(),
            )),
            ..Settings::default()
        };
        centred_status(&settings.about(), CLARA_BW_METRICS);
        assert!(!drawn_words(&settings.about()).contains("Reading this reader"));
        let settings = Settings {
            trouble: Some((
                Topic::Battery,
                "Cobalt did not allow Settings to do that.".to_owned(),
            )),
            ..Settings::default()
        };
        centred_status(&settings.battery(), CLARA_BW_METRICS);
        assert!(!drawn_words(&settings.battery()).contains("Reading the battery"));
    }

    #[test]
    fn back_from_wifi_opened_by_the_update_check_returns_to_the_check() {
        let mut settings = Settings {
            view: View::Update,
            update: super::UpdateFlow::Offline,
            ..Settings::default()
        };
        let mut context = kobo_sdk::Context::default();
        kobo_sdk::KoboApp::on_action(&mut settings, &mut context, action_id(super::JOIN_WIFI));
        assert_eq!(settings.view, View::Wifi);
        kobo_sdk::KoboApp::on_action(&mut settings, &mut context, kobo_sdk::ActionId::BACK);
        assert_eq!(settings.view, View::Update);
        kobo_sdk::KoboApp::on_action(&mut settings, &mut context, kobo_sdk::ActionId::BACK);
        kobo_sdk::KoboApp::on_action(&mut settings, &mut context, action_id(super::WIFI));
        kobo_sdk::KoboApp::on_action(&mut settings, &mut context, kobo_sdk::ActionId::BACK);
        assert_eq!(settings.view, View::Home);
    }

    #[test]
    fn the_home_rows_keep_their_pages_whatever_the_update_row_says() {
        for metrics in every_size_and_pose() {
            let context = kobo_sdk::AppRunner::with_metrics(Settings::default(), metrics).context();

            let pages = |update: super::UpdateFlow| {
                Settings {
                    auto_update: Some((true, true)),
                    update_channel: Some(UpdateChannel::Stable),
                    update,
                    ..Settings::default()
                }
                .home_pages(&context)
            };
            let idle = pages(super::UpdateFlow::Idle);
            assert_eq!(idle, pages(super::UpdateFlow::Offline), "{metrics:?}");
            assert_eq!(
                idle,
                pages(super::UpdateFlow::Failed("x".to_owned())),
                "{metrics:?}"
            );
        }
    }

    #[test]
    fn the_first_level_is_one_page_on_every_panel() {
        on_every_panel_in_a_process_of_its_own("the_first_level_is_one_page_on_this_panel");
    }

    #[test]
    #[ignore = "run once for each panel, in a process of its own, by the test above"]
    fn the_first_level_is_one_page_on_this_panel() {
        let settings = Settings {
            time_zone: super::ZoneChoice::Unset,
            ..Settings::default()
        };
        // The default text size and every smaller one.
        let mut sizes = vec![CLARA_BW_METRICS.text_scale];
        while let Some(smaller) = sizes[sizes.len() - 1].smaller() {
            sizes.push(smaller);
        }
        for metrics in this_panel_at_every_size() {
            let upright = metrics.height > metrics.width;
            if !upright || !sizes.contains(&metrics.text_scale) {
                continue;
            }
            let context = kobo_sdk::AppRunner::with_metrics(Settings::default(), metrics).context();
            let pages = settings.home_pages(&context);
            assert_eq!(pages.len(), 1, "{metrics:?}");
            assert_eq!(pages[0].len(), settings.home_rows().len(), "{metrics:?}");
        }
    }

    #[test]
    fn wifi_signal_is_described_in_words() {
        use super::signal_words;
        assert_eq!(signal_words(-50), "Strong signal");
        assert_eq!(signal_words(-65), "Good signal");
        assert_eq!(signal_words(-80), "Weak signal");
        let settings = Settings {
            wifi_state: RadioState::On,
            networks: vec![WifiNetwork {
                ssid: "Home".to_owned(),
                signal_dbm: -55,
                secured: true,
                connected: false,
            }],
            ..Settings::default()
        };
        let text = drawn_words(&settings.wifi());
        assert!(!text.contains("dBm"), "{text}");
        assert!(text.contains("Strong signal"), "{text}");
    }

    /// The brightness control as a screen declares it: its reading, whether
    /// the minus and the plus still answer, and how far the track is filled.
    fn brightness(screen: &kobo_sdk::Screen) -> Option<(String, bool, bool, Option<u8>)> {
        screen.nodes.iter().find_map(|node| match node {
            Node::Stepper {
                label,
                less_state,
                more_state,
                fill,
                ..
            } => Some((
                label.clone(),
                *less_state == ControlState::Enabled,
                *more_state == ControlState::Enabled,
                *fill,
            )),
            _ => None,
        })
    }

    /// The levels the light was asked for since the commands were last taken.
    fn levels_asked(context: &mut kobo_sdk::Context) -> Vec<u8> {
        context
            .take_commands()
            .into_iter()
            .filter_map(|command| match command {
                kobo_sdk::Command::Device(DeviceRequest::SetFrontlight { percent }) => {
                    Some(percent)
                }
                _ => None,
            })
            .collect()
    }

    /// Settings on its light page with the light read at `level`.
    fn light_at(level: u8) -> Settings {
        Settings {
            view: View::Light,
            light: LightState::Level(level),
            ..Settings::default()
        }
    }

    fn summary_of_the_light_row(settings: &Settings) -> String {
        settings
            .home_rows()
            .into_iter()
            .find(|row| row.action == super::LIGHT)
            .expect("the light row")
            .summary
    }

    #[test]
    fn the_light_goes_by_ones_at_the_dim_end_and_by_fives_above_it() {
        use super::{brighter, dimmer};
        let mut up = vec![0];
        while *up.last().unwrap() < 100 {
            up.push(brighter(*up.last().unwrap()));
        }
        assert_eq!(
            up,
            [
                0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 15, 20, 25, 30, 35, 40, 45, 50, 55, 60, 65, 70,
                75, 80, 85, 90, 95, 100
            ]
        );
        // The way down passes through the same levels, so a step too far is
        // undone by one tap on the other end.
        let mut down = vec![100];
        while *down.last().unwrap() > 0 {
            down.push(dimmer(*down.last().unwrap()));
        }
        down.reverse();
        assert_eq!(down, up);
        assert_eq!(brighter(100), 100);
        assert_eq!(dimmer(0), 0);
        // A level the Kobo reader left between two fives joins them on the
        // first tap either way.
        assert_eq!((dimmer(37), brighter(37)), (35, 40));
        assert_eq!((dimmer(11), brighter(11)), (10, 15));
        assert_eq!((dimmer(99), brighter(99)), (95, 100));
    }

    #[test]
    fn the_light_row_says_the_level_and_says_off_at_nothing() {
        let mut settings = Settings::default();
        assert_eq!(summary_of_the_light_row(&settings), "Reading");
        settings.light = LightState::Level(40);
        assert_eq!(summary_of_the_light_row(&settings), "40%");
        settings.light = LightState::Level(0);
        assert_eq!(summary_of_the_light_row(&settings), "Off");
        // Just above Battery & sleep.
        let titles: Vec<_> = settings
            .home_rows()
            .into_iter()
            .map(|row| row.title)
            .collect();
        let light = titles
            .iter()
            .position(|title| title == "Display & light")
            .expect("the light row");
        assert_eq!(titles[light + 1], super::POWER_AND_BATTERY);
    }

    #[test]
    fn the_light_is_read_when_settings_opens_and_when_its_page_does() {
        use kobo_sdk::KoboApp;
        let reads = |context: &mut kobo_sdk::Context| {
            context
                .take_commands()
                .iter()
                .filter(|command| {
                    matches!(
                        command,
                        kobo_sdk::Command::Device(DeviceRequest::ReadFrontlight)
                    )
                })
                .count()
        };
        let mut settings = Settings::default();
        let mut context = kobo_sdk::Context::default();
        settings.on_start(&mut context);
        assert_eq!(reads(&mut context), 1, "the home row needs a level to say");
        settings.on_action(&mut context, action_id(super::LIGHT));
        assert_eq!(settings.view, View::Light);
        assert_eq!(reads(&mut context), 1);
        // Books has a light control too, so the level may have moved while
        // Settings was behind it.
        settings.on_foreground(&mut context);
        assert_eq!(reads(&mut context), 1);
        settings.on_action(&mut context, kobo_sdk::ActionId::BACK);
        assert_eq!(settings.view, View::Home);
        settings.on_foreground(&mut context);
        assert_eq!(reads(&mut context), 0);
    }

    #[test]
    fn a_tap_asks_for_the_next_level_and_the_page_shows_what_the_runtime_answers() {
        use kobo_sdk::KoboApp;
        let mut settings = light_at(20);
        let mut context = kobo_sdk::Context::default();
        assert_eq!(
            brightness(&settings.light()),
            Some(("20%".to_owned(), true, true, Some(20)))
        );
        settings.on_action(&mut context, action_id(super::BRIGHTER));
        assert_eq!(levels_asked(&mut context), [25]);
        // Asked for, not answered: the page still says where the light is.
        assert_eq!(settings.light, LightState::Level(20));

        settings.on_device_result(
            &mut context,
            DeviceRequest::SetFrontlight { percent: 25 },
            DeviceResult::Frontlight { percent: 25 },
        );
        assert_eq!(
            brightness(&settings.light()),
            Some(("25%".to_owned(), true, true, Some(25)))
        );
        // The answer to a set is what was asked for. The reading after it is
        // what the light is at.
        assert!(context.take_commands().iter().any(|command| matches!(
            command,
            kobo_sdk::Command::Device(DeviceRequest::ReadFrontlight)
        )));
        settings.on_device_result(
            &mut context,
            DeviceRequest::ReadFrontlight,
            DeviceResult::Frontlight { percent: 25 },
        );
        assert_eq!(settings.light, LightState::Level(25));
        assert!(settings.banner_for(Topic::Light).is_none());
        assert_eq!(summary_of_the_light_row(&settings), "25%");

        settings.on_action(&mut context, action_id(super::DIMMER));
        assert_eq!(levels_asked(&mut context), [20]);
    }

    /// An earlier runtime answered a set with the level asked for even when
    /// the reader did not take it, and a lamp can accept a level and stay
    /// where it is, so the answer alone could leave the page showing a
    /// brightness the panel is not at.
    #[test]
    fn a_step_the_reader_did_not_take_is_said_over_the_level_the_light_is_at() {
        use kobo_sdk::KoboApp;
        let mut settings = light_at(40);
        let mut context = kobo_sdk::Context::default();
        settings.on_action(&mut context, action_id(super::BRIGHTER));
        settings.on_device_result(
            &mut context,
            DeviceRequest::SetFrontlight { percent: 45 },
            DeviceResult::Frontlight { percent: 45 },
        );
        settings.on_device_result(
            &mut context,
            DeviceRequest::ReadFrontlight,
            DeviceResult::Frontlight { percent: 40 },
        );
        let screen = settings.light();
        assert_eq!(
            brightness(&screen),
            Some(("40%".to_owned(), true, true, Some(40)))
        );
        assert!(screen.nodes.iter().any(|node| matches!(
            node,
            Node::Banner { level: BannerLevel::Error, text, action: None, .. }
                if text == "The light did not change. Try again."
        )));
        assert!(settings.banner_for(Topic::Battery).is_none());

        // Trying again is a tap on the control, and a step that is taken
        // clears the words.
        let _ = context.take_commands();
        settings.on_action(&mut context, action_id(super::BRIGHTER));
        assert_eq!(levels_asked(&mut context), [45]);
        settings.on_device_result(
            &mut context,
            DeviceRequest::SetFrontlight { percent: 45 },
            DeviceResult::Frontlight { percent: 45 },
        );
        settings.on_device_result(
            &mut context,
            DeviceRequest::ReadFrontlight,
            DeviceResult::Frontlight { percent: 45 },
        );
        assert!(settings.banner_for(Topic::Light).is_none());
        assert_eq!(settings.light, LightState::Level(45));
    }

    #[test]
    fn a_reading_asked_for_before_the_tap_is_not_taken_as_the_step_failing() {
        use kobo_sdk::KoboApp;
        let mut settings = Settings {
            light: LightState::Level(40),
            ..Settings::default()
        };
        let mut context = kobo_sdk::Context::default();
        // Opening the page reads the light, and the owner taps before that
        // reading is back. It says 40% because it was taken before the step.
        settings.on_action(&mut context, action_id(super::LIGHT));
        settings.on_action(&mut context, action_id(super::BRIGHTER));
        settings.on_device_result(
            &mut context,
            DeviceRequest::ReadFrontlight,
            DeviceResult::Frontlight { percent: 40 },
        );
        assert!(settings.banner_for(Topic::Light).is_none());
        settings.on_device_result(
            &mut context,
            DeviceRequest::SetFrontlight { percent: 45 },
            DeviceResult::Frontlight { percent: 45 },
        );
        settings.on_device_result(
            &mut context,
            DeviceRequest::ReadFrontlight,
            DeviceResult::Frontlight { percent: 45 },
        );
        assert!(settings.banner_for(Topic::Light).is_none());
        assert_eq!(settings.light, LightState::Level(45));
    }

    #[test]
    fn a_second_tap_before_the_first_is_answered_steps_on_from_the_first() {
        use kobo_sdk::KoboApp;
        let mut settings = light_at(8);
        let mut context = kobo_sdk::Context::default();
        settings.on_action(&mut context, action_id(super::BRIGHTER));
        settings.on_action(&mut context, action_id(super::BRIGHTER));
        settings.on_action(&mut context, action_id(super::BRIGHTER));
        assert_eq!(levels_asked(&mut context), [9, 10, 15]);
    }

    #[test]
    fn each_end_of_the_range_stops_answering_at_its_stop() {
        use kobo_sdk::KoboApp;
        let mut context = kobo_sdk::Context::default();

        let mut off = light_at(0);
        assert_eq!(
            brightness(&off.light()),
            Some(("Off".to_owned(), false, true, Some(0)))
        );
        off.on_action(&mut context, action_id(super::DIMMER));
        assert!(levels_asked(&mut context).is_empty());
        off.on_action(&mut context, action_id(super::BRIGHTER));
        assert_eq!(levels_asked(&mut context), [1]);

        let mut full = light_at(100);
        assert_eq!(
            brightness(&full.light()),
            Some(("100%".to_owned(), true, false, Some(100)))
        );
        full.on_action(&mut context, action_id(super::BRIGHTER));
        assert!(levels_asked(&mut context).is_empty());
        full.on_action(&mut context, action_id(super::DIMMER));
        assert_eq!(levels_asked(&mut context), [95]);
    }

    #[test]
    fn a_reader_whose_light_cobalt_cannot_drive_gets_a_sentence_and_no_control() {
        use kobo_sdk::KoboApp;
        let mut settings = Settings::default();
        let mut context = kobo_sdk::Context::default();
        settings.on_action(&mut context, action_id(super::LIGHT));
        settings.on_device_result(
            &mut context,
            DeviceRequest::ReadFrontlight,
            DeviceResult::Denied(DenyReason::Unsupported),
        );
        assert_eq!(settings.light, LightState::Unsupported);
        let screen = settings.light();
        assert_eq!(brightness(&screen), None);
        assert!(drawn_words(&screen)
            .contains("This version of Cobalt cannot set the light on this reader."));
        assert_eq!(
            summary_of_the_light_row(&settings),
            "Not available in this version of Cobalt"
        );
        // Nothing on the page asks for a light that is not there.
        let _ = context.take_commands();
        settings.on_action(&mut context, action_id(super::BRIGHTER));
        assert!(context.take_commands().is_empty());
    }

    #[test]
    fn a_refused_light_reading_is_said_on_its_page_with_the_way_to_read_again() {
        use kobo_sdk::KoboApp;
        let mut settings = Settings::default();
        let mut context = kobo_sdk::Context::default();
        settings.on_action(&mut context, action_id(super::LIGHT));
        assert!(drawn_words(&settings.light()).contains("Checking the front light."));
        settings.on_device_result(
            &mut context,
            DeviceRequest::ReadFrontlight,
            DeviceResult::Denied(DenyReason::NotDeclared),
        );
        // Not settled the way an unsupported light is: this one may be read
        // yet, so the page offers to.
        assert_eq!(settings.light, LightState::Unread);
        let screen = settings.light();
        assert_eq!(brightness(&screen), None);
        assert!(!drawn_words(&screen).contains("Checking the front light."));
        assert!(drawn_words(&screen).contains("Cobalt did not allow Settings to do that."));
        centred_status(&screen, CLARA_BW_METRICS);
        assert!(matches!(screen.nodes.last(), Some(Node::Button {
            action, label, ..
        }) if *action == action_id(RESCAN) && label == "Read again"));
        assert_eq!(summary_of_the_light_row(&settings), "Could not be read");
        assert!(!drawn_words(&settings.battery()).contains("did not allow"));

        let _ = context.take_commands();
        settings.on_action(&mut context, action_id(RESCAN));
        assert!(context.take_commands().iter().any(|command| matches!(
            command,
            kobo_sdk::Command::Device(DeviceRequest::ReadFrontlight)
        )));
        settings.on_device_result(
            &mut context,
            DeviceRequest::ReadFrontlight,
            DeviceResult::Frontlight { percent: 20 },
        );
        let screen = settings.light();
        assert_eq!(
            brightness(&screen),
            Some(("20%".to_owned(), true, true, Some(20)))
        );
        assert!(!screen
            .nodes
            .iter()
            .any(|node| matches!(node, Node::Banner { .. })));
    }

    #[test]
    fn a_light_the_reader_failed_to_set_keeps_its_control_under_the_reason() {
        use kobo_sdk::KoboApp;
        let mut settings = light_at(40);
        let mut context = kobo_sdk::Context::default();
        settings.on_action(&mut context, action_id(super::BRIGHTER));
        settings.on_device_result(
            &mut context,
            DeviceRequest::SetFrontlight { percent: 45 },
            DeviceResult::Failed(kobo_sdk::DeviceError::Backend),
        );
        let screen = settings.light();
        assert_eq!(
            brightness(&screen),
            Some(("40%".to_owned(), true, true, Some(40)))
        );
        assert!(screen.nodes.iter().any(|node| matches!(
            node,
            Node::Banner { level: BannerLevel::Error, text, action: None, .. }
                if text == "The reader could not finish that. Try again."
        )));
        // The failed step is forgotten, so the next tap starts from the
        // level on the panel and not from the one that was never reached.
        let _ = context.take_commands();
        settings.on_action(&mut context, action_id(super::BRIGHTER));
        assert_eq!(levels_asked(&mut context), [45]);
    }

    /// The Clara in both poses at every text size, with the narrowest and
    /// coarsest panel Cobalt has a profile for, the Nia, and the widest, the
    /// Elipsa.
    fn every_panel_the_light_page_is_drawn_on() -> Vec<kobo_sdk::DisplayMetrics> {
        let mut scale = CLARA_BW_METRICS.text_scale;
        while let Some(smaller) = scale.smaller() {
            scale = smaller;
        }
        let mut scales = vec![scale];
        while let Some(larger) = scale.larger() {
            scale = larger;
            scales.push(scale);
        }
        scales
            .into_iter()
            .flat_map(|text_scale| {
                [
                    (1072, 1448, 300),
                    (1448, 1072, 300),
                    (758, 1024, 212),
                    (1404, 1872, 227),
                ]
                .map(
                    |(width, height, pixels_per_inch)| kobo_sdk::DisplayMetrics {
                        width,
                        height,
                        pixels_per_inch,
                        text_scale,
                    },
                )
            })
            .collect()
    }

    /// Every state the light page can be in, each named for a failure
    /// message.
    fn every_state_of_the_light_page() -> Vec<(&'static str, Settings)> {
        const BUSY: &str = "Something else is using that right now. Try again in a moment.";
        let refused = |light| Settings {
            light,
            trouble: Some((Topic::Light, BUSY.to_owned())),
            ..Settings::default()
        };
        let warmth_refused = |settings| Settings {
            trouble: Some((Topic::Warmth, BUSY.to_owned())),
            ..settings
        };
        vec![
            ("reading", Settings::default()),
            ("off", light_at(0)),
            ("dim", light_at(7)),
            ("full", light_at(100)),
            ("refused before a level", refused(LightState::Unread)),
            ("refused over a level", refused(LightState::Level(40))),
            (
                "unsupported",
                Settings {
                    light: LightState::Unsupported,
                    ..Settings::default()
                },
            ),
            ("both in the middle", light_and_warmth_at(40, 4)),
            ("both at the bottom", light_and_warmth_at(0, 0)),
            ("both at the top", light_and_warmth_at(100, 10)),
            (
                "a warmth that cannot be set",
                Settings {
                    warmth: WarmthState::Unsupported,
                    ..light_at(40)
                },
            ),
            (
                "a warmth refused before a reading",
                warmth_refused(light_at(40)),
            ),
            (
                "a warmth refused over a reading",
                warmth_refused(light_and_warmth_at(40, 4)),
            ),
            (
                "a warmth that cannot be set, under a refused brightness",
                Settings {
                    warmth: WarmthState::Unsupported,
                    ..refused(LightState::Level(40))
                },
            ),
        ]
    }

    /// Checks one state of the light page on one panel: every page of it
    /// fits, every end that answers is drawn large enough to tap, and a page
    /// that turns says everything the whole page would have.
    fn the_light_page_fits(
        context: &kobo_sdk::Context,
        metrics: kobo_sdk::DisplayMetrics,
        what: &str,
        settings: Settings,
    ) {
        let mut settings = Settings {
            view: View::Light,
            ..settings
        };
        let pages = settings.light_pages(context);
        if settings.trouble.is_none() {
            assert_eq!(pages, 1, "{what} on {metrics:?}: one page with no banner");
        }
        let whole = settings.light_screen(super::LightPart::Whole);
        let mut drawn = Vec::new();
        let mut said = Vec::new();
        for page in 0..pages {
            settings.light_page = page;
            let screen = settings.light_for(context);
            fits(&screen, metrics, &format!("{what}, page {page}"));
            said.extend(shape_of(&screen));
            let layout = screen.layout_with(&metrics, &Chrome::measuring(true));
            for name in [super::DIMMER, super::BRIGHTER, super::COOLER, super::WARMER] {
                if let Some(rect) = layout.rect_of_action(action_id(name)) {
                    assert!(
                        rect.height >= metrics.touch_target_minimum()
                            && rect.width >= metrics.touch_target_minimum(),
                        "{what} on {metrics:?}: {name} is {rect:?}"
                    );
                    drawn.push(name);
                }
            }
            if pages > 1 {
                // The page turns between the sections: each page
                // holds one of them whole and nothing of the other.
                let sections: Vec<_> = shape_of(&screen)
                    .into_iter()
                    .filter(|line| line.starts_with("section "))
                    .collect();
                assert_eq!(
                    sections,
                    [["section Brightness"], ["section Warmth"]][page],
                    "{what} on {metrics:?}"
                );
                let way_on = [super::MORE, super::PREVIOUS][page];
                assert!(layout.rect_of_action(action_id(way_on)).is_some());
            }
        }
        // Nothing the whole page says is lost by turning it, and
        // nothing but the banner over both pages is said twice.
        let mut expected = shape_of(&whole);
        if pages > 1 {
            let banners: Vec<_> = expected
                .iter()
                .filter(|line| line.starts_with("banner "))
                .cloned()
                .collect();
            let warmth = expected
                .iter()
                .position(|line| line == "section Warmth")
                .expect("a second section to turn to");
            expected.splice(warmth..warmth, banners);
        }
        assert_eq!(said, expected, "{what} on {metrics:?}");
        let ends = [
            (super::DIMMER, brightness(&whole).map(|control| control.1)),
            (super::BRIGHTER, brightness(&whole).map(|control| control.2)),
            (
                super::COOLER,
                warmth_control(&whole).map(|control| control.1),
            ),
            (
                super::WARMER,
                warmth_control(&whole).map(|control| control.2),
            ),
        ];
        for (name, answers) in ends {
            assert_eq!(
                drawn.contains(&name),
                answers == Some(true),
                "{what} on {metrics:?}: {name}"
            );
        }
    }

    #[test]
    fn every_state_of_the_light_page_fits_every_panel_with_both_ends_in_reach() {
        for metrics in every_panel_the_light_page_is_drawn_on() {
            let runner = kobo_sdk::AppRunner::with_metrics(Settings::default(), metrics);
            for (what, settings) in every_state_of_the_light_page() {
                the_light_page_fits(&runner.context(), metrics, what, settings);
            }
        }
    }

    /// A short viewport still needs two pages when the error banner
    /// appears. Keep the control the reader was using in reach for retry.
    #[test]
    fn a_page_too_short_for_both_controls_turns_between_them_and_stays_on_the_one_tapped() {
        use kobo_sdk::KoboApp;
        let mut largest = CLARA_BW_METRICS.text_scale;
        while let Some(larger) = largest.larger() {
            largest = larger;
        }
        let clara = kobo_sdk::DisplayMetrics {
            width: 1448,
            height: 1072,
            text_scale: largest,
            ..CLARA_BW_METRICS
        };
        let metrics = kobo_sdk::DisplayMetrics {
            height: 1000,
            ..clara
        };
        let runner = kobo_sdk::AppRunner::with_metrics(Settings::default(), metrics);
        let mut context = runner.context();
        let mut settings = light_and_warmth_at(40, 4);
        assert_eq!(settings.light_pages(&context), 1);

        settings.on_action(&mut context, action_id(super::WARMER));
        settings.on_device_result(
            &mut context,
            DeviceRequest::SetWarmth { percent: 50 },
            DeviceResult::Failed(kobo_sdk::DeviceError::Backend),
        );
        // With compact section spacing the same banner fits above both
        // controls on the full Clara panel, even at the largest size.
        let full = kobo_sdk::AppRunner::with_metrics(Settings::default(), clara);
        assert_eq!(settings.light_pages(&full.context()), 1);
        let whole = settings.light_for(&full.context());
        fits(&whole, clara, "both controls under the banner");
        assert_eq!(brightness(&whole).unwrap().0, "40%");
        assert_eq!(warmth_control(&whole).unwrap().0, "4 of 10");

        assert_eq!(settings.light_pages(&context), 2);
        let screen = settings.light_for(&context);
        fits(&screen, metrics, "the warmth page");
        assert_eq!(
            shape_of(&screen),
            [
                "banner The reader could not finish that. Try again.",
                "section Warmth",
                "stepper 4 of 10",
                "secondary Brightness and warmth reset when you close Cobalt.",
            ]
        );
        settings.on_action(&mut context, action_id(PREVIOUS));
        assert_eq!(
            shape_of(&settings.light_for(&context)),
            [
                "banner The reader could not finish that. Try again.",
                "section Brightness",
                "stepper 40%",
            ]
        );
        settings.on_action(&mut context, action_id(MORE));

        // A step that is taken clears the banner, and the page is whole.
        settings.on_action(&mut context, action_id(super::WARMER));
        for request in [
            DeviceRequest::SetWarmth { percent: 50 },
            DeviceRequest::ReadWarmth,
        ] {
            settings.on_device_result(
                &mut context,
                request,
                DeviceResult::Warmth {
                    percent: 50,
                    steps: 11,
                },
            );
        }
        assert_eq!(settings.light_pages(&context), 1);
        assert_eq!(
            shape_of(&settings.light_for(&context)),
            shape_of(&light_and_warmth_at(40, 5).light())
        );

        // Opening the page again starts at its first control.
        settings.on_action(&mut context, kobo_sdk::ActionId::BACK);
        settings.on_action(&mut context, action_id(super::LIGHT));
        assert_eq!(settings.light_page, 0);
    }

    /// The warmth control as a screen declares it: the stepper under the
    /// section named Warmth, read the way [`brightness`] reads the first.
    fn warmth_control(screen: &kobo_sdk::Screen) -> Option<(String, bool, bool, Option<u8>)> {
        screen
            .nodes
            .iter()
            .skip_while(|node| !matches!(node, Node::Section { title, .. } if title == "Warmth"))
            .find_map(|node| match node {
                Node::Stepper {
                    label,
                    less_state,
                    more_state,
                    fill,
                    ..
                } => Some((
                    label.clone(),
                    *less_state == ControlState::Enabled,
                    *more_state == ControlState::Enabled,
                    *fill,
                )),
                _ => None,
            })
    }

    /// The warmths asked for since the commands were last taken.
    fn warmths_asked(context: &mut kobo_sdk::Context) -> Vec<u8> {
        context
            .take_commands()
            .into_iter()
            .filter_map(|command| match command {
                kobo_sdk::Command::Device(DeviceRequest::SetWarmth { percent }) => Some(percent),
                _ => None,
            })
            .collect()
    }

    fn warmth_reads(context: &mut kobo_sdk::Context) -> usize {
        context
            .take_commands()
            .iter()
            .filter(|command| {
                matches!(
                    command,
                    kobo_sdk::Command::Device(DeviceRequest::ReadWarmth)
                )
            })
            .count()
    }

    /// Settings on its light page with the light at `level` and the warmth
    /// at `step` of a lamp that runs from 0 to 10, as every known one does.
    fn light_and_warmth_at(level: u8, step: u8) -> Settings {
        Settings {
            warmth: WarmthState::Level(WarmthLevel { step, last: 10 }),
            ..light_at(level)
        }
    }

    /// The text nodes of the light page, in the order they are declared,
    /// each named by what it is.
    fn shape_of(screen: &kobo_sdk::Screen) -> Vec<String> {
        screen
            .nodes
            .iter()
            .filter_map(|node| match node {
                Node::Section { title, .. } => Some(format!("section {title}")),
                Node::Stepper { label, .. } => Some(format!("stepper {label}")),
                Node::Secondary { text, .. } => Some(format!("secondary {text}")),
                Node::Text { text, .. } => Some(format!("text {text}")),
                Node::Banner { text, .. } => Some(format!("banner {text}")),
                _ => None,
            })
            .collect()
    }

    #[test]
    fn the_warmth_is_named_at_its_ends_and_counted_between_them() {
        let said = |step, last| WarmthLevel { step, last }.words();
        assert_eq!(said(0, 10), "Coolest");
        assert_eq!(said(1, 10), "1 of 10");
        assert_eq!(said(4, 10), "4 of 10");
        assert_eq!(said(9, 10), "9 of 10");
        assert_eq!(said(10, 10), "Warmest");
        // The count is the lamp's own, not a ten that was written down.
        assert_eq!(said(2, 4), "2 of 4");
        assert_eq!(said(4, 4), "Warmest");
        assert_eq!(said(0, 1), "Coolest");
        assert_eq!(said(1, 1), "Warmest");
    }

    /// One tap has to move the lamp one setting, so the percentage Settings
    /// asks for is the one the runtime reports for that setting, and a
    /// reading of it is taken back as that setting.
    #[test]
    fn every_setting_of_a_lamp_is_asked_for_by_the_percentage_that_reads_back_as_it() {
        for steps in 2..=101_u8 {
            for step in 0..steps {
                let level = WarmthLevel {
                    step,
                    last: steps - 1,
                };
                assert!(level.percent() <= 100);
                assert_eq!(
                    WarmthLevel::new(level.percent(), steps),
                    level,
                    "{step} of {steps}"
                );
            }
        }
        // Eleven settings are ten percent apart.
        assert_eq!(WarmthLevel::new(40, 11), WarmthLevel { step: 4, last: 10 });
        assert_eq!(WarmthLevel { step: 7, last: 10 }.percent(), 70);
        // A count no lamp has is still a scale with two ends.
        assert_eq!(WarmthLevel::new(100, 0), WarmthLevel { step: 1, last: 1 });
    }

    #[test]
    fn the_light_row_says_the_level_and_then_the_warmth_where_there_is_one() {
        let mut settings = light_and_warmth_at(40, 4);
        assert_eq!(summary_of_the_light_row(&settings), "40% · Warmth 4 of 10");
        settings.warmth = WarmthState::Level(WarmthLevel { step: 0, last: 10 });
        assert_eq!(summary_of_the_light_row(&settings), "40% · Coolest");
        settings.warmth = WarmthState::Level(WarmthLevel { step: 10, last: 10 });
        assert_eq!(summary_of_the_light_row(&settings), "40% · Warmest");
        // A reader whose warmth cannot be set, or has not been read, gets
        // the level alone.
        settings.warmth = WarmthState::Unsupported;
        assert_eq!(summary_of_the_light_row(&settings), "40%");
        settings.warmth = WarmthState::Unread;
        assert_eq!(summary_of_the_light_row(&settings), "40%");
        // A light that is off has no warmth to see.
        assert_eq!(summary_of_the_light_row(&light_and_warmth_at(0, 4)), "Off");
    }

    /// The home list is paginated by the longest line each row can show, so
    /// a level gaining a warmth must never be longer than what the row is
    /// measured as, or the row could move to another page as the light does.
    #[test]
    fn no_level_and_warmth_is_longer_than_the_light_row_is_measured_as() {
        let measured = super::LIGHT_ROW_WIDEST.chars().count();
        let row = Settings::default()
            .home_rows()
            .into_iter()
            .find(|row| row.action == super::LIGHT)
            .expect("the light row");
        assert_eq!(row.measure, super::LIGHT_ROW_WIDEST);
        for level in 0..=100 {
            for last in 1..=100 {
                for step in 0..=last {
                    let settings = Settings {
                        warmth: WarmthState::Level(WarmthLevel { step, last }),
                        ..light_at(level)
                    };
                    let summary = summary_of_the_light_row(&settings);
                    assert!(summary.chars().count() <= measured, "{summary}");
                }
            }
        }
        assert_eq!(
            summary_of_the_light_row(&light_and_warmth_at(100, 9)),
            "100% · Warmth 9 of 10"
        );
    }

    #[test]
    fn the_warmth_is_read_wherever_the_brightness_is() {
        use kobo_sdk::KoboApp;
        let mut settings = Settings::default();
        let mut context = kobo_sdk::Context::default();
        settings.on_start(&mut context);
        assert_eq!(warmth_reads(&mut context), 1, "the home row says it");
        settings.on_action(&mut context, action_id(super::LIGHT));
        assert_eq!(warmth_reads(&mut context), 1);
        settings.on_foreground(&mut context);
        assert_eq!(warmth_reads(&mut context), 1);
        settings.on_resume(&mut context);
        assert_eq!(warmth_reads(&mut context), 1);
        settings.on_action(&mut context, kobo_sdk::ActionId::BACK);
        settings.on_foreground(&mut context);
        assert_eq!(warmth_reads(&mut context), 0);
    }

    #[test]
    fn the_light_page_has_two_controls_and_says_once_how_long_they_last() {
        let settings = light_and_warmth_at(40, 4);
        let screen = settings.light();
        assert_eq!(
            shape_of(&screen),
            [
                "section Brightness",
                "stepper 40%",
                "section Warmth",
                "stepper 4 of 10",
                "secondary Brightness and warmth reset when you close Cobalt.",
            ]
        );
        assert_eq!(
            brightness(&screen),
            Some(("40%".to_owned(), true, true, Some(40)))
        );
        assert_eq!(
            warmth_control(&screen),
            Some(("4 of 10".to_owned(), true, true, Some(40)))
        );
        // Until the warmth has been read there is one control, and the
        // line under it speaks for one.
        assert_eq!(
            shape_of(&light_at(40).light()),
            [
                "section Brightness",
                "stepper 40%",
                "secondary Lasts until Cobalt closes. The Kobo reader keeps its own level.",
            ]
        );
    }

    #[test]
    fn a_tap_moves_the_warmth_one_setting_and_plus_is_warmer() {
        use kobo_sdk::KoboApp;
        let mut settings = light_and_warmth_at(40, 4);
        let mut context = kobo_sdk::Context::default();
        settings.on_action(&mut context, action_id(super::WARMER));
        assert_eq!(warmths_asked(&mut context), [50]);
        // Asked for, not answered: the page still says where the lamp is.
        assert_eq!(
            warmth_control(&settings.light()).map(|control| control.0),
            Some("4 of 10".to_owned())
        );
        settings.on_device_result(
            &mut context,
            DeviceRequest::SetWarmth { percent: 50 },
            DeviceResult::Warmth {
                percent: 50,
                steps: 11,
            },
        );
        assert_eq!(
            warmth_control(&settings.light()),
            Some(("5 of 10".to_owned(), true, true, Some(50)))
        );
        // The reading after the answer is the one from the lamp.
        assert_eq!(warmth_reads(&mut context), 1);
        settings.on_device_result(
            &mut context,
            DeviceRequest::ReadWarmth,
            DeviceResult::Warmth {
                percent: 50,
                steps: 11,
            },
        );
        assert!(settings.banner_for(Topic::Warmth).is_none());
        assert_eq!(summary_of_the_light_row(&settings), "40% · Warmth 5 of 10");

        settings.on_action(&mut context, action_id(super::COOLER));
        assert_eq!(warmths_asked(&mut context), [40]);

        // A lamp with five settings moves a quarter of the way on a tap.
        let mut coarse = Settings {
            warmth: WarmthState::Level(WarmthLevel { step: 1, last: 4 }),
            ..light_at(40)
        };
        coarse.on_action(&mut context, action_id(super::WARMER));
        assert_eq!(warmths_asked(&mut context), [50]);
    }

    #[test]
    fn a_second_warmth_tap_before_the_first_is_answered_steps_on_from_the_first() {
        use kobo_sdk::KoboApp;
        let mut settings = light_and_warmth_at(40, 8);
        let mut context = kobo_sdk::Context::default();
        for _ in 0..4 {
            settings.on_action(&mut context, action_id(super::WARMER));
        }
        // Two settings were left, so two are asked for and the rest are
        // taps on an end that has nowhere further to go.
        assert_eq!(warmths_asked(&mut context), [90, 100]);
    }

    #[test]
    fn each_end_of_the_warmth_is_named_and_stops_answering() {
        use kobo_sdk::KoboApp;
        let mut context = kobo_sdk::Context::default();

        let mut coolest = light_and_warmth_at(40, 0);
        assert_eq!(
            warmth_control(&coolest.light()),
            Some(("Coolest".to_owned(), false, true, Some(0)))
        );
        coolest.on_action(&mut context, action_id(super::COOLER));
        assert!(warmths_asked(&mut context).is_empty());
        coolest.on_action(&mut context, action_id(super::WARMER));
        assert_eq!(warmths_asked(&mut context), [10]);

        let mut warmest = light_and_warmth_at(40, 10);
        assert_eq!(
            warmth_control(&warmest.light()),
            Some(("Warmest".to_owned(), true, false, Some(100)))
        );
        warmest.on_action(&mut context, action_id(super::WARMER));
        assert!(warmths_asked(&mut context).is_empty());
        warmest.on_action(&mut context, action_id(super::COOLER));
        assert_eq!(warmths_asked(&mut context), [90]);
    }

    #[test]
    fn a_warmth_step_the_reader_did_not_take_is_said_over_the_setting_it_is_at() {
        use kobo_sdk::KoboApp;
        let mut settings = light_and_warmth_at(40, 4);
        let mut context = kobo_sdk::Context::default();
        settings.on_action(&mut context, action_id(super::WARMER));
        settings.on_device_result(
            &mut context,
            DeviceRequest::SetWarmth { percent: 50 },
            DeviceResult::Warmth {
                percent: 50,
                steps: 11,
            },
        );
        settings.on_device_result(
            &mut context,
            DeviceRequest::ReadWarmth,
            DeviceResult::Warmth {
                percent: 40,
                steps: 11,
            },
        );
        let screen = settings.light();
        assert_eq!(
            warmth_control(&screen),
            Some(("4 of 10".to_owned(), true, true, Some(40)))
        );
        assert!(screen.nodes.iter().any(|node| matches!(
            node,
            Node::Banner { level: BannerLevel::Error, text, action: None, .. }
                if text == "The warmth did not change. Try again."
        )));
        // A brightness that is read meanwhile says nothing about the
        // warmth, so the words stay until the warmth itself answers.
        settings.on_device_result(
            &mut context,
            DeviceRequest::ReadFrontlight,
            DeviceResult::Frontlight { percent: 40 },
        );
        assert!(settings.banner_for(Topic::Warmth).is_some());

        let _ = context.take_commands();
        settings.on_action(&mut context, action_id(super::WARMER));
        assert_eq!(warmths_asked(&mut context), [50]);
        for request in [
            DeviceRequest::SetWarmth { percent: 50 },
            DeviceRequest::ReadWarmth,
        ] {
            settings.on_device_result(
                &mut context,
                request,
                DeviceResult::Warmth {
                    percent: 50,
                    steps: 11,
                },
            );
        }
        assert!(settings.banner_for(Topic::Warmth).is_none());
        assert_eq!(
            settings.warmth,
            WarmthState::Level(WarmthLevel { step: 5, last: 10 })
        );
    }

    #[test]
    fn a_warmth_the_reader_failed_to_set_keeps_both_controls_under_the_reason() {
        use kobo_sdk::KoboApp;
        let mut settings = light_and_warmth_at(40, 4);
        let mut context = kobo_sdk::Context::default();
        settings.on_action(&mut context, action_id(super::WARMER));
        settings.on_device_result(
            &mut context,
            DeviceRequest::SetWarmth { percent: 50 },
            DeviceResult::Failed(kobo_sdk::DeviceError::Backend),
        );
        let screen = settings.light();
        assert_eq!(
            shape_of(&screen),
            [
                "banner The reader could not finish that. Try again.",
                "section Brightness",
                "stepper 40%",
                "section Warmth",
                "stepper 4 of 10",
                "secondary Brightness and warmth reset when you close Cobalt.",
            ]
        );
        // Both controls are there to try again with, so the banner offers
        // nothing of its own.
        assert!(screen
            .nodes
            .iter()
            .any(|node| matches!(node, Node::Banner { action: None, .. })));
        // The failed step is forgotten, so the next tap starts from the
        // setting on the panel.
        let _ = context.take_commands();
        settings.on_action(&mut context, action_id(super::WARMER));
        assert_eq!(warmths_asked(&mut context), [50]);
    }

    #[test]
    fn a_reader_whose_warmth_cannot_be_set_keeps_its_brightness_and_gets_a_sentence() {
        use kobo_sdk::KoboApp;
        let mut settings = Settings::default();
        let mut context = kobo_sdk::Context::default();
        settings.on_action(&mut context, action_id(super::LIGHT));
        settings.on_device_result(
            &mut context,
            DeviceRequest::ReadFrontlight,
            DeviceResult::Frontlight { percent: 40 },
        );
        settings.on_device_result(
            &mut context,
            DeviceRequest::ReadWarmth,
            DeviceResult::Denied(DenyReason::Unsupported),
        );
        assert_eq!(settings.warmth, WarmthState::Unsupported);
        let screen = settings.light();
        // No banner: nothing went wrong, and the brightness works.
        assert_eq!(
            shape_of(&screen),
            [
                "section Brightness",
                "stepper 40%",
                "secondary Lasts until Cobalt closes. The Kobo reader keeps its own level.",
                "section Warmth",
                "text This version of Cobalt cannot set the warmth on this reader.",
            ]
        );
        assert!(settings.trouble.is_none());
        assert_eq!(warmth_control(&screen), None);
        assert_eq!(summary_of_the_light_row(&settings), "40%");

        // Nothing asks for a warmth this reader does not have: not a tap,
        // and not the readings the page takes when it comes back.
        let _ = context.take_commands();
        settings.on_action(&mut context, action_id(super::WARMER));
        settings.on_action(&mut context, action_id(super::COOLER));
        settings.on_foreground(&mut context);
        let asked = context.take_commands();
        assert!(asked.iter().all(|command| !matches!(
            command,
            kobo_sdk::Command::Device(DeviceRequest::ReadWarmth | DeviceRequest::SetWarmth { .. })
        )));
        assert!(asked.iter().any(|command| matches!(
            command,
            kobo_sdk::Command::Device(DeviceRequest::ReadFrontlight)
        )));
        // The brightness still steps.
        settings.on_action(&mut context, action_id(super::BRIGHTER));
        assert_eq!(levels_asked(&mut context), [45]);
    }

    #[test]
    fn a_refused_warmth_reading_is_said_over_the_brightness_with_the_way_to_read_again() {
        use kobo_sdk::KoboApp;
        let mut settings = light_at(40);
        let mut context = kobo_sdk::Context::default();
        settings.on_device_result(
            &mut context,
            DeviceRequest::ReadWarmth,
            DeviceResult::Denied(DenyReason::Busy),
        );
        // Not settled the way an unsupported warmth is: this one may be
        // read yet, so the page offers to.
        assert_eq!(settings.warmth, WarmthState::Unread);
        let screen = settings.light();
        assert_eq!(
            shape_of(&screen),
            [
                "banner Something else is using that right now. Try again in a moment.",
                "section Brightness",
                "stepper 40%",
                "secondary Lasts until Cobalt closes. The Kobo reader keeps its own level.",
            ]
        );
        assert!(screen.nodes.iter().any(|node| matches!(
            node,
            Node::Banner { action: Some(action), .. }
                if action.action == action_id(RESCAN) && action.label == "Read again"
        )));
        // The home row still has a level to say.
        assert_eq!(summary_of_the_light_row(&settings), "40%");

        let _ = context.take_commands();
        settings.on_action(&mut context, action_id(RESCAN));
        assert_eq!(warmth_reads(&mut context), 1);
        settings.on_device_result(
            &mut context,
            DeviceRequest::ReadWarmth,
            DeviceResult::Warmth {
                percent: 70,
                steps: 11,
            },
        );
        let screen = settings.light();
        assert_eq!(
            warmth_control(&screen),
            Some(("7 of 10".to_owned(), true, true, Some(70)))
        );
        assert!(!screen
            .nodes
            .iter()
            .any(|node| matches!(node, Node::Banner { .. })));
    }

    /// What Settings asked the runtime for since the commands were last
    /// taken, light and warmth only, in the order it asked.
    fn light_requests(context: &mut kobo_sdk::Context) -> Vec<DeviceRequest> {
        context
            .take_commands()
            .into_iter()
            .filter_map(|command| match command {
                kobo_sdk::Command::Device(
                    request @ (DeviceRequest::SetFrontlight { .. }
                    | DeviceRequest::SetWarmth { .. }
                    | DeviceRequest::ReadFrontlight
                    | DeviceRequest::ReadWarmth),
                ) => Some(request),
                _ => None,
            })
            .collect()
    }

    fn warmth_answer(percent: u8) -> DeviceResult {
        DeviceResult::Warmth { percent, steps: 11 }
    }

    /// The runtime moves the balance between the lamps at the top of the
    /// brightness range until a warmth has been set. On this page that
    /// would be the Warmth reading jumping because Brightness was tapped,
    /// so the first brightness step of a run is preceded by setting the
    /// warmth to the value it already has.
    #[test]
    fn the_first_brightness_step_keeps_the_warmth_first_and_the_second_does_not() {
        use kobo_sdk::KoboApp;
        let mut settings = light_and_warmth_at(95, 7);
        let mut context = kobo_sdk::Context::default();

        // Opening the page reads and sets nothing.
        settings.on_action(&mut context, kobo_sdk::ActionId::BACK);
        settings.on_action(&mut context, action_id(super::LIGHT));
        assert_eq!(
            light_requests(&mut context),
            [DeviceRequest::ReadFrontlight, DeviceRequest::ReadWarmth]
        );

        settings.on_action(&mut context, action_id(super::BRIGHTER));
        // The warmth as it was read, and no brightness yet.
        assert_eq!(
            light_requests(&mut context),
            [DeviceRequest::SetWarmth { percent: 70 }]
        );
        assert_eq!(settings.light, LightState::Level(95));
        settings.on_device_result(
            &mut context,
            DeviceRequest::SetWarmth { percent: 70 },
            warmth_answer(70),
        );
        // Answered, so the step goes out.
        assert_eq!(
            light_requests(&mut context),
            [
                DeviceRequest::SetFrontlight { percent: 100 },
                DeviceRequest::ReadWarmth
            ]
        );
        settings.on_device_result(&mut context, DeviceRequest::ReadWarmth, warmth_answer(70));
        settings.on_device_result(
            &mut context,
            DeviceRequest::SetFrontlight { percent: 100 },
            DeviceResult::Frontlight { percent: 100 },
        );
        let _ = context.take_commands();
        settings.on_device_result(
            &mut context,
            DeviceRequest::ReadFrontlight,
            DeviceResult::Frontlight { percent: 100 },
        );
        let screen = settings.light();
        assert_eq!(
            brightness(&screen).map(|control| control.0),
            Some("100%".to_owned())
        );
        assert_eq!(
            warmth_control(&screen).map(|control| control.0),
            Some("7 of 10".to_owned())
        );
        assert!(settings.trouble.is_none());

        // Once a run: the second step is a brightness step and nothing else,
        // and so is one taken after leaving the page and coming back.
        let _ = context.take_commands();
        settings.on_action(&mut context, action_id(super::DIMMER));
        assert_eq!(
            light_requests(&mut context),
            [DeviceRequest::SetFrontlight { percent: 95 }]
        );
        settings.on_action(&mut context, kobo_sdk::ActionId::BACK);
        settings.on_action(&mut context, action_id(super::LIGHT));
        let _ = context.take_commands();
        settings.on_action(&mut context, action_id(super::DIMMER));
        assert_eq!(
            light_requests(&mut context),
            [DeviceRequest::SetFrontlight { percent: 90 }]
        );
    }

    #[test]
    fn brightness_taps_while_the_warmth_is_being_kept_go_out_as_one_step_to_the_last() {
        use kobo_sdk::KoboApp;
        let mut settings = light_and_warmth_at(8, 4);
        let mut context = kobo_sdk::Context::default();
        for _ in 0..3 {
            settings.on_action(&mut context, action_id(super::BRIGHTER));
        }
        assert_eq!(
            light_requests(&mut context),
            [DeviceRequest::SetWarmth { percent: 40 }]
        );
        settings.on_device_result(
            &mut context,
            DeviceRequest::SetWarmth { percent: 40 },
            warmth_answer(40),
        );
        assert_eq!(levels_asked(&mut context), [15]);
        // Nothing is left waiting for a later answer to release.
        settings.on_device_result(
            &mut context,
            DeviceRequest::SetWarmth { percent: 40 },
            warmth_answer(40),
        );
        assert!(levels_asked(&mut context).is_empty());
    }

    /// A warmth the owner set on this page is already the one the runtime
    /// keeps, so a brightness step after it has nothing to keep first.
    #[test]
    fn a_warmth_the_owner_chose_needs_no_keeping_before_a_brightness_step() {
        use kobo_sdk::KoboApp;
        let mut settings = light_and_warmth_at(95, 4);
        let mut context = kobo_sdk::Context::default();
        settings.on_action(&mut context, action_id(super::WARMER));
        assert_eq!(
            light_requests(&mut context),
            [DeviceRequest::SetWarmth { percent: 50 }]
        );
        settings.on_action(&mut context, action_id(super::BRIGHTER));
        assert_eq!(
            light_requests(&mut context),
            [DeviceRequest::SetFrontlight { percent: 100 }]
        );
    }

    #[test]
    fn a_reader_with_no_warmth_to_keep_steps_its_brightness_straight_away() {
        use kobo_sdk::KoboApp;
        for warmth in [WarmthState::Unsupported, WarmthState::Unread] {
            let mut settings = Settings {
                warmth,
                ..light_at(95)
            };
            let mut context = kobo_sdk::Context::default();
            settings.on_action(&mut context, action_id(super::BRIGHTER));
            assert_eq!(
                light_requests(&mut context),
                [DeviceRequest::SetFrontlight { percent: 100 }],
                "{warmth:?}"
            );
            settings.on_device_result(
                &mut context,
                DeviceRequest::SetFrontlight { percent: 100 },
                DeviceResult::Frontlight { percent: 100 },
            );
            // And is not asked for a warmth it does not have.
            assert_eq!(
                light_requests(&mut context),
                [DeviceRequest::ReadFrontlight],
                "{warmth:?}"
            );
        }
    }

    /// The owner asked for the light to change. A warmth that could not be
    /// kept is said over the page, and the light still changes.
    #[test]
    fn a_warmth_that_could_not_be_kept_is_said_and_the_brightness_step_still_goes() {
        use kobo_sdk::KoboApp;
        for (answer, words) in [
            (
                DeviceResult::Failed(kobo_sdk::DeviceError::Backend),
                "The reader could not finish that. Try again.",
            ),
            (
                DeviceResult::Denied(DenyReason::NotDeclared),
                "Cobalt did not allow Settings to do that.",
            ),
        ] {
            let mut settings = light_and_warmth_at(95, 7);
            let mut context = kobo_sdk::Context::default();
            settings.on_action(&mut context, action_id(super::BRIGHTER));
            let _ = context.take_commands();
            settings.on_device_result(
                &mut context,
                DeviceRequest::SetWarmth { percent: 70 },
                answer,
            );
            assert_eq!(
                light_requests(&mut context),
                [DeviceRequest::SetFrontlight { percent: 100 }],
                "{words}"
            );
            settings.on_device_result(
                &mut context,
                DeviceRequest::SetFrontlight { percent: 100 },
                DeviceResult::Frontlight { percent: 100 },
            );
            // The step is checked against the light as ever. The warmth is
            // not read behind it, which would clear the words unread.
            assert_eq!(
                light_requests(&mut context),
                [DeviceRequest::ReadFrontlight],
                "{words}"
            );
            settings.on_device_result(
                &mut context,
                DeviceRequest::ReadFrontlight,
                DeviceResult::Frontlight { percent: 100 },
            );
            assert_eq!(
                shape_of(&settings.light()),
                [
                    format!("banner {words}").as_str(),
                    "section Brightness",
                    "stepper 100%",
                    "section Warmth",
                    "stepper 7 of 10",
                    "secondary Brightness and warmth reset when you close Cobalt.",
                ]
            );
            // Not tried again on the next step: once a run.
            settings.on_action(&mut context, action_id(super::DIMMER));
            assert_eq!(
                light_requests(&mut context),
                [DeviceRequest::SetFrontlight { percent: 95 }],
                "{words}"
            );
        }
    }

    /// Where the warmth could not be kept, the top of the brightness range
    /// still moves it. Once the words about that are gone, the page reads
    /// the warmth after a brightness step so the second control never shows
    /// a setting the light has left.
    #[test]
    fn a_brightness_step_is_followed_by_a_reading_of_the_warmth_where_it_may_have_moved() {
        use kobo_sdk::KoboApp;
        let mut settings = Settings {
            warmth_set: true,
            ..light_and_warmth_at(95, 10)
        };
        let mut context = kobo_sdk::Context::default();
        settings.on_action(&mut context, action_id(super::BRIGHTER));
        let _ = context.take_commands();
        settings.on_device_result(
            &mut context,
            DeviceRequest::SetFrontlight { percent: 100 },
            DeviceResult::Frontlight { percent: 100 },
        );
        assert_eq!(warmth_reads(&mut context), 1);
        settings.on_device_result(&mut context, DeviceRequest::ReadWarmth, warmth_answer(50));
        assert_eq!(
            warmth_control(&settings.light()).map(|control| control.0),
            Some("5 of 10".to_owned())
        );
        assert!(settings.trouble.is_none());
    }

    /// The sleep switch's label, line and position, or nothing where the
    /// page draws no switch.
    fn sleep_switch(screen: &kobo_sdk::Screen) -> Option<(String, String, bool)> {
        screen.nodes.iter().find_map(|node| match node {
            Node::Toggle {
                action,
                label,
                summary,
                on,
                ..
            } if *action == action_id(super::SLEEP_IN_PLACE) => {
                Some((label.clone(), summary.clone(), *on))
            }
            _ => None,
        })
    }

    /// What Settings asked its saved state to keep since the last look.
    fn saved(context: &mut kobo_sdk::Context) -> Vec<(String, String)> {
        context
            .take_commands()
            .into_iter()
            .filter_map(|command| match command {
                kobo_sdk::Command::Store(kobo_sdk::StoreRequest::Save { key, value }) => {
                    Some((key, String::from_utf8_lossy(&value).into_owned()))
                }
                _ => None,
            })
            .collect()
    }

    /// Answers a load of one of the sleep keys with what is kept there.
    fn load_sleep(
        settings: &mut Settings,
        context: &mut kobo_sdk::Context,
        key: &str,
        kept: Option<&str>,
    ) {
        use kobo_sdk::KoboApp;
        settings.on_load(
            context,
            key,
            kobo_sdk::StoreResult::Loaded {
                key: key.to_owned(),
                value: kept.map(|word| word.as_bytes().to_vec()),
            },
        );
    }

    fn saved_answer() -> kobo_sdk::StoreResult {
        kobo_sdk::StoreResult::Saved {
            key: super::SLEEP_IN_PLACE.to_owned(),
        }
    }

    /// The segments of the wait before sleeping, by label and whether each
    /// is filled. Empty where the page draws no such control.
    fn sleep_after_segments(screen: &kobo_sdk::Screen) -> Vec<(String, bool)> {
        let ours: Vec<kobo_sdk::ActionId> = super::SLEEP_AFTER_CHOICES
            .iter()
            .map(|(name, _, _)| action_id(name))
            .collect();
        screen
            .nodes
            .iter()
            .filter_map(|node| match node {
                Node::Band { slots, .. } => Some(slots),
                _ => None,
            })
            .flatten()
            .flat_map(|slot| &slot.nodes)
            .filter_map(|node| match node {
                Node::Chips { chips, .. } => Some(chips),
                _ => None,
            })
            .flatten()
            .filter(|chip| ours.contains(&chip.action))
            .map(|chip| (chip.label.clone(), chip.selected))
            .collect()
    }

    /// The label of the filled segment, if the control is drawn with one.
    fn sleep_after_filled(screen: &kobo_sdk::Screen) -> Option<String> {
        sleep_after_segments(screen)
            .into_iter()
            .find(|(_, filled)| *filled)
            .map(|(label, _)| label)
    }

    /// The segments of the Screen section, by label and whether each is
    /// filled. Empty where the page draws no such control.
    fn appearance_segments(screen: &kobo_sdk::Screen) -> Vec<(String, bool)> {
        let ours: Vec<kobo_sdk::ActionId> = super::APPEARANCE_CHOICES
            .iter()
            .map(|(name, _, _)| action_id(name))
            .collect();
        screen
            .nodes
            .iter()
            .filter_map(|node| match node {
                Node::Band { slots, .. } => Some(slots),
                _ => None,
            })
            .flatten()
            .flat_map(|slot| &slot.nodes)
            .filter_map(|node| match node {
                Node::Chips { chips, .. } => Some(chips),
                _ => None,
            })
            .flatten()
            .filter(|chip| ours.contains(&chip.action))
            .map(|chip| (chip.label.clone(), chip.selected))
            .collect()
    }

    fn appearance_filled(screen: &kobo_sdk::Screen) -> Option<String> {
        appearance_segments(screen)
            .into_iter()
            .find(|(_, filled)| *filled)
            .map(|(label, _)| label)
    }

    #[test]
    fn the_screen_is_light_until_chosen_and_a_choice_is_kept_as_the_word_the_runtime_reads() {
        use kobo_sdk::KoboApp;
        let mut settings = Settings::default();
        let mut context = kobo_sdk::Context::default();
        settings.on_action(&mut context, action_id(super::LIGHT));
        let _ = context.take_commands();
        assert!(
            appearance_segments(&settings.light()).is_empty(),
            "no control until the kept choice has answered, so it never shows the wrong one"
        );

        load_sleep(&mut settings, &mut context, super::APPEARANCE, None);
        assert!(appearance_segments(&settings.light()).is_empty());
        settings.on_action(&mut context, action_id("display-mode"));
        assert_eq!(
            appearance_filled(&settings.light()).as_deref(),
            Some("Light")
        );
        assert_eq!(
            appearance_segments(&settings.light())
                .into_iter()
                .map(|(label, _)| label)
                .collect::<Vec<_>>(),
            ["Light", "Dark", "Auto"]
        );

        settings.on_action(&mut context, action_id("appearance-dark"));
        assert_eq!(
            saved(&mut context),
            [("appearance".to_owned(), "dark".to_owned())]
        );
        assert_eq!(
            appearance_filled(&settings.light()).as_deref(),
            Some("Dark")
        );
        settings.on_save(
            &mut context,
            super::APPEARANCE,
            kobo_sdk::StoreResult::Saved {
                key: super::APPEARANCE.to_owned(),
            },
        );

        // A refused save puts the segment back and says so under it.
        settings.on_action(&mut context, action_id("appearance-auto"));
        assert_eq!(
            saved(&mut context),
            [("appearance".to_owned(), "auto".to_owned())]
        );
        settings.on_save(
            &mut context,
            super::APPEARANCE,
            kobo_sdk::StoreResult::Denied(kobo_sdk::StoreError::Unwritable),
        );
        assert_eq!(
            appearance_filled(&settings.light()).as_deref(),
            Some("Dark")
        );
        assert!(shape_of(&settings.light())
            .iter()
            .any(|line| line.contains("Could not be saved")));
    }

    #[test]
    fn a_word_nobody_offered_is_a_light_screen_as_the_runtime_reads_it() {
        let mut settings = Settings::default();
        let mut context = kobo_sdk::Context::default();
        load_sleep(
            &mut settings,
            &mut context,
            super::APPEARANCE,
            Some("sepia"),
        );
        assert_eq!(settings.appearance, Some(0));
        load_sleep(
            &mut settings,
            &mut context,
            super::APPEARANCE,
            Some("auto\n"),
        );
        assert_eq!(settings.appearance, Some(super::APPEARANCE_AUTO));
    }

    #[test]
    fn an_automatic_screen_says_when_it_is_dark_by_the_sun_with_a_city_and_by_the_clock_without() {
        let auto = |time_zone| Settings {
            view: View::Light,
            appearance: Some(super::APPEARANCE_AUTO),
            detail: super::Detail::Appearance,
            time_zone,
            ..light_and_warmth_at(40, 4)
        };
        let said = |settings: &Settings| shape_of(&settings.light()).join("\n");
        let kolkata = kobo_policy::zones::find("Asia/Kolkata").unwrap();
        assert!(said(&auto(ZoneChoice::City(kolkata)))
            .contains("Dark from sunset to sunrise in Kolkata."));
        assert!(said(&auto(ZoneChoice::Unset))
            .contains("Dark from 19:00 to 07:00. Set a time zone to follow the sun."));

        let dark = Settings {
            appearance: Some(1),
            ..auto(ZoneChoice::City(kolkata))
        };
        assert!(
            !said(&dark).contains("Dark from"),
            "a screen that is always dark has no hours to give"
        );
    }

    #[test]
    fn both_display_tabs_fit_every_light_state_on_every_panel() {
        for metrics in every_panel_the_light_page_is_drawn_on() {
            let runner = kobo_sdk::AppRunner::with_metrics(Settings::default(), metrics);
            let context = runner.context();
            for (what, settings) in every_state_of_the_light_page() {
                // Auto with no city is the tallest the section gets: its line
                // is the longest and wraps first.
                let mut settings = Settings {
                    view: View::Light,
                    appearance: Some(super::APPEARANCE_AUTO),
                    ..settings
                };
                let mut sections = 0;
                for appearance in [false, true] {
                    settings.detail = if appearance {
                        super::Detail::Appearance
                    } else {
                        super::Detail::Overview
                    };
                    for page in 0..settings.light_pages(&context) {
                        settings.light_page = page;
                        let screen = settings.light_for(&context);
                        fits(
                            &screen,
                            metrics,
                            &format!("{what}, tab {appearance}, page {page}"),
                        );
                        let layout = screen.layout_with(&metrics, &Chrome::measuring(true));
                        assert!(layout.rect_of_action(action_id("display-mode")).is_some());
                        if appearance {
                            assert!(layout.rect_of_action(action_id("front-light")).is_some());
                        }
                        assert_eq!(!appearance_segments(&screen).is_empty(), appearance);
                        sections += usize::from(appearance);
                        if !appearance_segments(&screen).is_empty() {
                            let layout = screen.layout_with(&metrics, &Chrome::measuring(true));
                            for (name, _, _) in super::APPEARANCE_CHOICES {
                                let rect = layout
                                    .rect_of_action(action_id(name))
                                    .unwrap_or_else(|| panic!("{what} on {metrics:?}: no {name}"));
                                assert!(
                                    rect.height >= metrics.touch_target_minimum(),
                                    "{what} on {metrics:?}: {name} is {rect:?}"
                                );
                            }
                        }
                    }
                }
                assert_eq!(
                    sections, 1,
                    "{what} on {metrics:?}: the section is drawn once"
                );
            }
        }
    }

    #[test]
    fn the_wait_before_sleeping_is_fifteen_minutes_until_chosen_and_shows_only_while_sleeping_in_place(
    ) {
        use kobo_sdk::KoboApp;
        let mut settings = Settings::default();
        let mut context = kobo_sdk::Context::default();
        settings.on_action(&mut context, action_id(super::BATTERY));
        let _ = context.take_commands();
        load_sleep(
            &mut settings,
            &mut context,
            super::SLEEP_IN_PLACE_DEFAULT,
            Some("on"),
        );
        load_sleep(&mut settings, &mut context, super::SLEEP_IN_PLACE, None);
        load_sleep(&mut settings, &mut context, super::SLEEP_AFTER, None);
        assert_eq!(
            sleep_after_filled(&settings.battery()).as_deref(),
            Some("15 min")
        );

        settings.on_action(&mut context, action_id("sleep-after-5"));
        assert_eq!(
            saved(&mut context),
            [("sleep-after".to_owned(), "5".to_owned())]
        );
        assert_eq!(
            sleep_after_filled(&settings.battery()).as_deref(),
            Some("5 min")
        );
        settings.on_save(
            &mut context,
            super::SLEEP_AFTER,
            kobo_sdk::StoreResult::Saved {
                key: super::SLEEP_AFTER.to_owned(),
            },
        );

        // A refused save puts the segment back and says so under the switch.
        settings.on_action(&mut context, action_id("sleep-after-60"));
        assert_eq!(
            saved(&mut context),
            [("sleep-after".to_owned(), "60".to_owned())]
        );
        settings.on_save(
            &mut context,
            super::SLEEP_AFTER,
            kobo_sdk::StoreResult::Denied(kobo_sdk::StoreError::Unwritable),
        );
        assert_eq!(
            sleep_after_filled(&settings.battery()).as_deref(),
            Some("5 min")
        );
        assert_eq!(
            sleep_switch(&settings.battery()).map(|switch| switch.1),
            Some("Could not be saved".to_owned())
        );

        // A reader that goes back to the Kobo reader to sleep waits its own
        // hour, so the choice is not offered there.
        settings.on_action(&mut context, action_id(super::SLEEP_IN_PLACE));
        assert!(sleep_after_segments(&settings.battery()).is_empty());
    }

    #[test]
    fn a_wait_kept_some_other_way_fills_no_segment_and_a_bad_one_is_the_runtimes_own() {
        use kobo_sdk::KoboApp;
        let mut settings = Settings::default();
        let mut context = kobo_sdk::Context::default();
        settings.on_action(&mut context, action_id(super::BATTERY));
        load_sleep(
            &mut settings,
            &mut context,
            super::SLEEP_IN_PLACE_DEFAULT,
            Some("on"),
        );
        load_sleep(&mut settings, &mut context, super::SLEEP_IN_PLACE, None);
        load_sleep(
            &mut settings,
            &mut context,
            super::SLEEP_AFTER,
            Some("45\n"),
        );
        assert_eq!(sleep_after_segments(&settings.battery()).len(), 4);
        assert_eq!(sleep_after_filled(&settings.battery()), None);
        load_sleep(
            &mut settings,
            &mut context,
            super::SLEEP_AFTER,
            Some("a while"),
        );
        assert_eq!(
            sleep_after_filled(&settings.battery()).as_deref(),
            Some("15 min")
        );
    }

    /// The printer switch's label, line and position, or nothing where the
    /// page draws no switch.
    fn printer_switch(screen: &kobo_sdk::Screen) -> Option<(String, String, bool)> {
        screen.nodes.iter().find_map(|node| match node {
            Node::Toggle {
                action,
                label,
                summary,
                on,
                ..
            } if *action == action_id(super::PRINTER) => {
                Some((label.clone(), summary.clone(), *on))
            }
            _ => None,
        })
    }

    #[test]
    fn the_printer_switch_is_off_until_turned_on_and_is_kept_where_the_runtime_reads_it() {
        use kobo_sdk::KoboApp;
        let mut settings = Settings::default();
        let mut context = kobo_sdk::Context::default();
        settings.on_action(&mut context, action_id(super::WIFI));
        // Asked for as the page opens, and no switch until it is answered.
        assert!(context.take_commands().iter().any(|command| matches!(
            command,
            kobo_sdk::Command::Store(kobo_sdk::StoreRequest::Load { key }) if key == "printer"
        )));
        assert_eq!(printer_switch(&settings.wifi()), None);

        load_sleep(&mut settings, &mut context, super::PRINTER, None);
        assert_eq!(
            printer_switch(&settings.wifi()),
            Some((
                "Print to Kobo".to_owned(),
                "Use a trusted Wi-Fi network. Pages arrive in Library under Printed.".to_owned(),
                false
            ))
        );
        let _ = context.take_commands();

        settings.on_action(&mut context, action_id(super::PRINTER));
        assert_eq!(
            saved(&mut context),
            [("printer".to_owned(), "on".to_owned())]
        );
        assert_eq!(
            printer_switch(&settings.wifi()).map(|switch| switch.2),
            Some(true)
        );
        // A second tap before the save is answered waits for it.
        settings.on_action(&mut context, action_id(super::PRINTER));
        assert!(saved(&mut context).is_empty());
        settings.on_save(
            &mut context,
            super::PRINTER,
            kobo_sdk::StoreResult::Saved {
                key: super::PRINTER.to_owned(),
            },
        );

        settings.on_action(&mut context, action_id(super::PRINTER));
        assert_eq!(
            saved(&mut context),
            [("printer".to_owned(), "off".to_owned())]
        );
        assert_eq!(
            printer_switch(&settings.wifi()).map(|switch| switch.2),
            Some(false)
        );
    }

    #[test]
    fn the_printer_switch_reads_what_is_kept_the_way_the_runtime_does() {
        for (kept, on) in [
            (Some("on"), true),
            (Some("on\n"), true),
            (Some("off"), false),
            (Some("ON"), false),
            (Some(""), false),
            (None, false),
        ] {
            let mut settings = Settings::default();
            let mut context = kobo_sdk::Context::default();
            load_sleep(&mut settings, &mut context, super::PRINTER, kept);
            assert_eq!(
                printer_switch(&settings.wifi()).map(|switch| switch.2),
                Some(on),
                "{kept:?}"
            );
        }
    }

    #[test]
    fn a_printer_choice_that_cannot_be_saved_goes_back_and_says_so() {
        use kobo_sdk::KoboApp;
        let mut settings = Settings::default();
        let mut context = kobo_sdk::Context::default();
        settings.on_action(&mut context, action_id(super::WIFI));
        load_sleep(&mut settings, &mut context, super::PRINTER, Some("off"));
        settings.on_action(&mut context, action_id(super::PRINTER));
        settings.on_save(
            &mut context,
            super::PRINTER,
            kobo_sdk::StoreResult::Denied(kobo_sdk::StoreError::Unwritable),
        );
        assert_eq!(
            printer_switch(&settings.wifi()),
            Some((
                "Print to Kobo".to_owned(),
                "Could not be saved".to_owned(),
                false
            ))
        );
        // And a choice that cannot be read draws no switch at all.
        settings.on_load(
            &mut context,
            super::PRINTER,
            kobo_sdk::StoreResult::Denied(kobo_sdk::StoreError::Unwritable),
        );
        assert_eq!(printer_switch(&settings.wifi()), None);
    }

    #[test]
    fn transfer_help_is_read_only_and_leads_back_from_wifi() {
        use kobo_sdk::KoboApp;
        let mut settings = Settings::default();
        let mut context = kobo_sdk::Context::default();
        settings.on_open_place(&mut context, super::SEND_GUIDE);
        load_sleep(&mut settings, &mut context, super::PRINTER, None);
        assert_eq!(settings.view, View::Transfer);
        assert!(settings.can_print());
        settings.on_action(&mut context, action_id(super::WIFI));
        assert_eq!(settings.view, View::Wifi);
        assert_eq!(settings.printer, Some(false));
        settings.on_action(&mut context, kobo_sdk::ActionId::BACK);
        assert_eq!(settings.view, View::Transfer);
        assert!(saved(&mut context).is_empty());
        settings.on_background(&mut context);
        assert_eq!(settings.view, View::Home);
        settings.wifi_state = RadioState::Unavailable;
        assert!(!settings.can_print());
        let words = drawn_words(&settings.transfer(&mut context));
        assert!(!words.contains(super::PRINTER_LABEL));
        assert!(words.contains("Using a cable"));
    }

    #[test]
    fn transfer_guide_explains_the_printer_and_follows_the_current_switch() {
        let mut context = kobo_sdk::Context::default();
        for enabled in [false, true] {
            let mut settings = Settings {
                printer: Some(enabled),
                ..Settings::default()
            };
            let screen = settings.transfer(&mut context);
            let words = drawn_words(&screen);
            assert!(words.contains("virtual printer"));
            assert!(words.contains("Library → Printed"));
            assert!(words.contains("phone or laptop"));
            assert!(words.contains("recognise the sender"));
            assert_eq!(words.contains("Turn on Print to Kobo"), !enabled);
            assert_eq!(words.contains("Print to Kobo is on"), enabled);
            let icons = context
                .take_commands()
                .into_iter()
                .filter(|c| {
                    matches!(
                        c, kobo_sdk::Command::PutPicture { pixels, .. } if pixels.iter().any(|&pixel| pixel < 255)
                    )
                })
                .count();
            assert_eq!(icons, 2);
            let _ = settings.transfer(&mut context);
            assert!(context.take_commands().is_empty(), "icons sent twice");
        }
    }

    #[test]
    fn library_transfer_help_returns_to_the_library_after_visiting_wifi() {
        use kobo_sdk::KoboApp;
        let mut settings = Settings::default();
        let mut context = kobo_sdk::Context::default();
        settings.on_open_place(&mut context, super::LIBRARY_SEND_GUIDE);
        load_sleep(&mut settings, &mut context, super::PRINTER, None);
        settings.on_action(&mut context, action_id(super::WIFI));
        settings.on_action(&mut context, kobo_sdk::ActionId::BACK);
        assert_eq!(settings.view, View::Transfer);
        settings.on_action(&mut context, kobo_sdk::ActionId::BACK);
        assert!(context
            .take_commands()
            .iter()
            .any(|c| matches!(c, kobo_sdk::Command::Launch(id) if id == "books#shelf-library")));
    }

    #[test]
    fn send_and_print_fits_every_panel_and_type_size() {
        for printer in [None, Some(false), Some(true)] {
            let settings = Settings {
                printer,
                ..Settings::default()
            };
            for metrics in every_panel_the_light_page_is_drawn_on() {
                let context =
                    kobo_sdk::AppRunner::with_metrics(Settings::default(), metrics).context();
                let pages = settings.transfer_pages(&context);
                for (n, parts) in pages.iter().enumerate() {
                    fits(
                        &settings.transfer_screen(parts, n, pages.len()),
                        metrics,
                        "Send & print",
                    );
                }
            }
        }
    }

    #[test]
    fn the_printer_switch_is_only_on_the_wi_fi_page_and_fits_it_on_every_panel() {
        use kobo_sdk::KoboApp;
        let mut settings = Settings::default();
        let mut context = kobo_sdk::Context::default();
        load_sleep(&mut settings, &mut context, super::PRINTER, Some("on"));
        // A tap on its action from anywhere else turns nothing.
        settings.on_action(&mut context, action_id(super::PRINTER));
        assert!(saved(&mut context).is_empty());
        assert_eq!(printer_switch(&settings.home()), None);

        settings.on_action(&mut context, action_id(super::WIFI));
        for metrics in this_panel_at_every_size() {
            let screen = settings.wifi();
            assert!(printer_switch(&screen).is_some());
            assert!(
                !screen
                    .diagnostics(&metrics, &kobo_sdk::Chrome::measuring(true))
                    .has_errors(),
                "the Wi-Fi page with the printer switch does not fit {metrics:?}: {:?}",
                screen.diagnostics(&metrics, &kobo_sdk::Chrome::measuring(true))
            );
        }
    }

    #[test]
    fn the_sleep_switch_saves_on_and_off_in_the_settings_store() {
        use kobo_sdk::KoboApp;
        let mut settings = Settings::default();
        let mut context = kobo_sdk::Context::default();
        settings.on_action(&mut context, action_id(super::BATTERY));
        let loads: Vec<String> = context
            .take_commands()
            .into_iter()
            .filter_map(|command| match command {
                kobo_sdk::Command::Store(kobo_sdk::StoreRequest::Load { key }) => Some(key),
                _ => None,
            })
            .collect();
        assert_eq!(
            loads,
            [
                "sleep-in-place-default",
                "sleep-in-place",
                "sleep-after",
                "sleep-picture-choice",
                "app-wallpapers-v1",
                "awake-apps"
            ]
        );
        load_sleep(
            &mut settings,
            &mut context,
            super::SLEEP_IN_PLACE_DEFAULT,
            None,
        );
        load_sleep(&mut settings, &mut context, super::SLEEP_IN_PLACE, None);
        assert_eq!(
            sleep_switch(&settings.battery()),
            Some((
                "Stay in Cobalt when asleep".to_owned(),
                "Goes back to the Kobo reader to sleep".to_owned(),
                false
            ))
        );

        settings.on_action(&mut context, action_id(super::SLEEP_IN_PLACE));
        assert_eq!(
            saved(&mut context),
            [("sleep-in-place".to_owned(), "on".to_owned())]
        );
        settings.on_save(&mut context, super::SLEEP_IN_PLACE, saved_answer());
        assert_eq!(
            sleep_switch(&settings.battery()).map(|switch| (switch.1, switch.2)),
            Some(("Wakes on the same screen".to_owned(), true))
        );

        settings.on_action(&mut context, action_id(super::SLEEP_IN_PLACE));
        assert_eq!(
            saved(&mut context),
            [("sleep-in-place".to_owned(), "off".to_owned())]
        );
        settings.on_save(&mut context, super::SLEEP_IN_PLACE, saved_answer());
        assert_eq!(
            sleep_switch(&settings.battery()).map(|switch| switch.2),
            Some(false)
        );
    }

    #[test]
    fn the_sleep_switch_waits_for_the_kept_choice_before_being_drawn() {
        use kobo_sdk::KoboApp;
        let mut settings = Settings {
            view: View::Battery,
            ..Settings::default()
        };
        let mut context = kobo_sdk::Context::default();
        assert_eq!(sleep_switch(&settings.battery()), None);
        // A tap that reached a switch not yet drawn keeps nothing.
        settings.on_action(&mut context, action_id(super::SLEEP_IN_PLACE));
        assert!(saved(&mut context).is_empty());
        // Nor does a choice that could not be read draw one.
        settings.on_load(
            &mut context,
            super::SLEEP_IN_PLACE,
            kobo_sdk::StoreResult::Denied(kobo_sdk::StoreError::Unwritable),
        );
        assert_eq!(sleep_switch(&settings.battery()), None);
        load_sleep(
            &mut settings,
            &mut context,
            super::SLEEP_IN_PLACE,
            Some("on\n"),
        );
        // Nor before the reader's default has answered as well.
        assert_eq!(sleep_switch(&settings.battery()), None);
        load_sleep(
            &mut settings,
            &mut context,
            super::SLEEP_IN_PLACE_DEFAULT,
            None,
        );
        assert_eq!(
            sleep_switch(&settings.battery()).map(|switch| switch.2),
            Some(true)
        );
    }

    #[test]
    fn a_refused_save_puts_the_sleep_switch_back_and_says_so() {
        use kobo_sdk::KoboApp;
        let mut settings = Settings {
            view: View::Battery,
            sleep_in_place: Some(false),
            ..Settings::default()
        };
        let mut context = kobo_sdk::Context::default();
        settings.on_action(&mut context, action_id(super::SLEEP_IN_PLACE));
        assert_eq!(saved(&mut context).len(), 1);
        // A second tap before the first is answered keeps nothing more.
        settings.on_action(&mut context, action_id(super::SLEEP_IN_PLACE));
        assert!(saved(&mut context).is_empty());
        settings.on_save(
            &mut context,
            super::SLEEP_IN_PLACE,
            kobo_sdk::StoreResult::Denied(kobo_sdk::StoreError::TooFull),
        );
        assert_eq!(
            sleep_switch(&settings.battery()).map(|switch| (switch.1, switch.2)),
            Some(("Could not be saved".to_owned(), false))
        );
        // The next tap tries again, and its line says what is true once kept.
        settings.on_action(&mut context, action_id(super::SLEEP_IN_PLACE));
        assert_eq!(
            saved(&mut context),
            [("sleep-in-place".to_owned(), "on".to_owned())]
        );
        assert_eq!(
            sleep_switch(&settings.battery()).map(|switch| switch.1),
            Some("Wakes on the same screen".to_owned())
        );
    }

    #[test]
    fn the_kept_choice_is_read_the_way_the_runtime_reads_it() {
        for (kept, on) in [
            (None, None),
            (Some(&b"on"[..]), Some(true)),
            (Some(&b" ON\n"[..]), Some(true)),
            (Some(&b"off"[..]), Some(false)),
            (Some(&b" Off\n"[..]), Some(false)),
            (Some(&b"onward"[..]), None),
            (Some(&b""[..]), None),
            (Some(&[0xff, 0xfe][..]), None),
        ] {
            assert_eq!(super::sleep_kept(kept), on, "{kept:?}");
        }
    }

    #[test]
    fn with_no_choice_made_the_switch_shows_what_the_reader_does_by_default() {
        for (default, on) in [(Some("on"), true), (Some("off"), false), (None, false)] {
            let mut settings = Settings {
                view: View::Battery,
                ..Settings::default()
            };
            let mut context = kobo_sdk::Context::default();
            load_sleep(
                &mut settings,
                &mut context,
                super::SLEEP_IN_PLACE_DEFAULT,
                default,
            );
            load_sleep(&mut settings, &mut context, super::SLEEP_IN_PLACE, None);
            assert_eq!(
                sleep_switch(&settings.battery()).map(|switch| (switch.1, switch.2)),
                Some((super::sleep_summary(on).to_owned(), on)),
                "{default:?}"
            );
        }
    }

    #[test]
    fn turning_off_a_reader_that_sleeps_in_place_by_default_keeps_off_and_it_stays_off() {
        use kobo_sdk::KoboApp;
        let mut settings = Settings {
            view: View::Battery,
            ..Settings::default()
        };
        let mut context = kobo_sdk::Context::default();
        load_sleep(
            &mut settings,
            &mut context,
            super::SLEEP_IN_PLACE_DEFAULT,
            Some("on"),
        );
        load_sleep(&mut settings, &mut context, super::SLEEP_IN_PLACE, None);
        settings.on_action(&mut context, action_id(super::SLEEP_IN_PLACE));
        assert_eq!(
            saved(&mut context),
            [("sleep-in-place".to_owned(), "off".to_owned())]
        );
        settings.on_save(&mut context, super::SLEEP_IN_PLACE, saved_answer());
        // Opened again later, the owner's off wins over the reader's on.
        load_sleep(
            &mut settings,
            &mut context,
            super::SLEEP_IN_PLACE_DEFAULT,
            Some("on"),
        );
        load_sleep(
            &mut settings,
            &mut context,
            super::SLEEP_IN_PLACE,
            Some("off"),
        );
        assert_eq!(
            sleep_switch(&settings.battery()).map(|switch| switch.2),
            Some(false)
        );
    }

    #[test]
    fn the_battery_page_keeps_the_sleep_switch_in_reach_at_every_size() {
        for metrics in every_size_and_pose() {
            let context = kobo_sdk::AppRunner::with_metrics(Settings::default(), metrics).context();
            for (on, trouble) in [
                (false, None),
                (
                    true,
                    Some("Something else is using that right now. Try again in a moment."),
                ),
            ] {
                let settings = Settings {
                    view: View::Battery,
                    sleep_in_place: Some(on),
                    trouble: trouble.map(|words| (Topic::Battery, words.to_owned())),
                    battery: Some(BatteryDetail {
                        percent: Some(28),
                        status: Some("Discharging".to_owned()),
                        health: Some("Good".to_owned()),
                        technology: Some("Li-ion".to_owned()),
                        decidegrees: Some(290),
                        microvolts: Some(3_720_000),
                        microamps: Some(-180_000),
                        charge_now: Some(420_000),
                        charge_full: Some(1_480_000),
                        charge_full_design: Some(1_500_000),
                    }),
                    ..Settings::default()
                };
                let screen = settings.battery_for(&context);
                fits(&screen, metrics, "Battery with the sleep switch");
                let layout = screen.layout_with(&metrics, &Chrome::measuring(true));
                let drawn = |words: &str| {
                    layout
                        .nodes
                        .iter()
                        .any(|node| node.text_lines.iter().any(|line| line == words))
                };
                let summary = super::sleep_summary(on);
                assert!(drawn(summary), "{summary:?} is cut on {metrics:?}");
                assert!(
                    layout
                        .rect_of_action(action_id(super::SLEEP_IN_PLACE))
                        .is_some(),
                    "the switch is out of reach on {metrics:?}"
                );
                // The details give way at the foot, never the first of them.
                assert!(drawn("Status"), "{metrics:?}");
                // Held upright at the size a reader starts at, nothing gives way.
                if metrics == CLARA_BW_METRICS {
                    assert!(drawn("Sleep") && !drawn("Charge when new"));
                    assert!(layout
                        .rect_of_action(action_id("battery-details"))
                        .is_some());
                    let details = Settings {
                        detail: super::Detail::Battery,
                        ..settings
                    }
                    .battery_for(&context);
                    fits(&details, metrics, "Battery details");
                    assert!(format!("{details:?}").contains("Charge when new"));
                }
            }
            // Where the gauge has not answered, the switch is there all the
            // same: the choice does not wait on a reading.
            let reading = Settings {
                view: View::Battery,
                sleep_in_place: Some(false),
                ..Settings::default()
            }
            .battery_for(&context);
            fits(
                &reading,
                metrics,
                "Battery being read with the sleep switch",
            );
            assert!(sleep_switch(&reading).is_some());
        }
    }
}

#[cfg(test)]
mod awake_apps_tests;
#[cfg(test)]
mod list_tests;
#[cfg(test)]
mod sleep_tests;

#[test]
fn returning_to_settings_refreshes_both_radios_and_address() {
    let mut settings = Settings {
        address: Some("old".into()),
        ..Settings::default()
    };
    let mut cx = Context::default();
    settings.on_foreground(&mut cx);
    let commands = cx.take_commands();
    let key = kobo_policy::services::READER_ADDRESS;
    assert!(
        commands.contains(&kobo_sdk::Command::Store(kobo_sdk::StoreRequest::Load {
            key: key.into()
        }))
    );
    for value in [Some("192.0.2.42"), None] {
        settings.on_load(
            &mut cx,
            key,
            StoreResult::Loaded {
                key: key.into(),
                value: value.map(|s| s.as_bytes().to_vec()),
            },
        );
        assert_eq!(settings.address.as_deref(), value);
    }
    assert!(commands.contains(&kobo_sdk::Command::Device(DeviceRequest::ReadWifi)));
    assert!(commands.contains(&kobo_sdk::Command::Device(DeviceRequest::ReadBluetooth)));
}
