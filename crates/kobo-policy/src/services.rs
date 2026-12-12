//! The runtime side of the application hardware API.
//!
//! Applications describe intent; this module decides what actually happens.
//! Two rules hold everywhere:
//!
//! * A capability that this build cannot perform safely is refused as
//!   `Unsupported`. It is never silently reported as done.
//! * A capability that is allowed is still clamped by [`PowerPolicy`], so an
//!   application cannot hold Wi-Fi or block suspend for longer than the system
//!   is willing to pay for.

use crate::{Capability, Declared, Grant, Grants, PowerPolicy};
use kobo_protocol::{
    AudioDetail, AudioPlaybackState, AudioSource, DenyReason, DeviceError, DeviceRequest,
    DeviceResult, DictionaryEntry, UpdateChannel,
};
use std::collections::BTreeSet;
use std::time::{Duration, Instant};

/// How many settings the simulated warmth has: 0 to 10, which is what every
/// reader with a warmth control publishes.
pub const SIMULATED_WARMTH_STEPS: u8 = 11;

/// The address of the keyboard the simulator can put within reach. See
/// [`DeviceServices::with_keyboard_nearby`].
pub const SIMULATED_KEYBOARD: &str = "00:11:22:33:44:66";

/// Which hardware this build is actually allowed to operate.
///
/// A capability that is not in this set is refused as unsupported, even when
/// the application declared it and policy would allow it. That is what keeps a
/// build honest: an unimplemented backend can never be reported as done.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct Backends {
    available: BTreeSet<Capability>,
}

impl Backends {
    /// Nothing is owned. This is the only configuration currently proven safe,
    /// so it is what both the simulator and the device build use.
    #[must_use]
    pub fn none() -> Self {
        Self::default()
    }

    /// Declares exactly which capabilities this build can really perform.
    #[must_use]
    pub fn with(capabilities: impl IntoIterator<Item = Capability>) -> Self {
        Self {
            available: capabilities.into_iter().collect(),
        }
    }

    #[must_use]
    pub fn supports(&self, capability: Capability) -> bool {
        self.available.contains(&capability)
    }

    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.available.is_empty()
    }
}

/// The observable hardware state the runtime answers reads from.
///
/// On a device the runtime keeps this current from its own hardware sources;
/// in the simulator it is a believable model. Applications cannot tell the
/// difference, which is the point: the same application code is exercised.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct DeviceState {
    pub battery_percent: u8,
    pub charging: bool,
    pub frontlight_percent: u8,
    /// The warmth of the front light, 0 at the coolest and 100 at the
    /// warmest. Only a model: on a device the runtime answers warmth from
    /// the lamp itself and this is never consulted.
    pub warmth_percent: u8,
    /// Whether a magnet is at the hall sensor.
    pub magnet_present: bool,
}

impl Default for DeviceState {
    fn default() -> Self {
        Self {
            battery_percent: 72,
            charging: false,
            frontlight_percent: 20,
            // The middle of the scale, so a step either way has somewhere
            // to go.
            warmth_percent: 50,
            magnet_present: false,
        }
    }
}

/// What a simulated load learned about a source.
#[derive(Clone, Debug)]
pub struct SimulatedBook {
    pub duration_ms: u32,
    pub detail: AudioDetail,
}

/// What opens an audio source for a simulator: the book behind it, a device
/// error for a source that is there and will not play, or `None` for one it
/// cannot see at all, which is then simulated as a half-hour book.
pub type OpenAudio =
    dyn Fn(&AudioSource) -> Option<Result<SimulatedBook, DeviceError>> + Send + Sync;

/// How a simulator opens audio sources.
#[derive(Clone)]
pub struct AudioOpener(pub std::sync::Arc<OpenAudio>);

impl std::fmt::Debug for AudioOpener {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("AudioOpener")
    }
}

#[derive(Clone, Debug)]
pub struct DeviceServices {
    grants: Grants,
    backends: Backends,
    state: DeviceState,
    wifi_held_for: Option<Duration>,
    awake_held_for: Option<Duration>,
    wake_scheduled_in: Option<Duration>,
    bluetooth_enabled: bool,
    /// A keyboard within reach of the simulated radio, and whether it is
    /// paired and connected. `None` unless the simulator was asked for one.
    keyboard: Option<(bool, bool)>,
    wifi_enabled: bool,
    connected_ssid: Option<String>,
    audio_state: AudioPlaybackState,
    audio_position_ms: u32,
    audio_duration_ms: u32,
    audio_volume: u8,
    audio_speed_percent: u16,
    /// What the loaded source says about itself, once loaded.
    audio_detail: Option<AudioDetail>,
    /// When playing began and where, so the position moves with the clock
    /// the way a reader's does.
    audio_started: Option<(Instant, u32)>,
    /// How the simulator opens a real file for its length and description.
    /// Without one, every source is a half-hour book that says nothing.
    audio_opener: Option<AudioOpener>,
    dictionaries: kobo_dict::Index,
    /// Where the library is read from, when not the reader's own storage.
    ///
    /// Only the simulator sets this. A computer has no `/mnt/onboard`, so
    /// without a folder of its own every library app opened on an empty
    /// shelf and nothing about opening or reopening a book could be tried.
    library_roots: Option<Vec<std::path::PathBuf>>,
    auto_update: AutoUpdateChoices,
    update_channel: UpdateChannel,
    /// The time zone picked in Settings. Kept in memory here, for the
    /// simulator; the runtime keeps it on the card.
    time_zone: Option<&'static crate::zones::Zone>,
    /// How many settings the modelled warmth has, or `None` where it cannot
    /// be set.
    ///
    /// Apart from the front light backend on purpose. A reader can have a
    /// light whose brightness the runtime drives and a warmth it has no
    /// mapping for, and an application must be able to meet that reader in
    /// the simulator before it meets one in somebody's hands.
    warmth_steps: Option<u8>,
    /// How many system readings the simulated model has answered, which
    /// moves its numbers so a screen that redraws sees them change.
    system_reads: u32,
}

/// The two standing update switches, held together because they are asked
/// and answered together.
#[derive(Clone, Copy, Debug)]
struct AutoUpdateChoices {
    cobalt: bool,
    apps: bool,
}

impl DeviceServices {
    /// Services for host development, where nothing real is touched.
    ///
    /// Every capability is available so an application's power, network and
    /// front-light paths can be exercised end to end, and every grant is still
    /// clamped by the real policy, so what an application learns here is what
    /// it will get on a device.
    #[must_use]
    pub fn simulated() -> Self {
        Self::new(
            Declared::all(),
            PowerPolicy::DEFAULT,
            Backends::with(Capability::ALL),
        )
        .with_warmth_steps(Some(SIMULATED_WARMTH_STEPS))
    }

    /// Puts a keyboard within reach of the simulated radio, unpaired.
    ///
    /// Only the simulator asks. The keyboard is found once Bluetooth is on,
    /// pairs and connects when asked, and answers each of those the way the
    /// reader's radio does, with the state everything is now in, so the path
    /// an application takes to a keyboard can be walked off the reader. It
    /// is not there unless asked for, so a screen that lists headphones
    /// lists what it always did.
    #[must_use]
    pub fn with_keyboard_nearby(mut self, nearby: bool) -> Self {
        self.keyboard = nearby.then_some((false, false));
        self
    }

    /// Models a warmth with this many settings, or one that cannot be set.
    ///
    /// A count the protocol could not carry is no warmth at all, which is
    /// how the runtime treats a control it cannot make sense of.
    #[must_use]
    pub fn with_warmth_steps(mut self, steps: Option<u8>) -> Self {
        self.warmth_steps = steps.filter(|steps| {
            (kobo_protocol::MIN_WARMTH_STEPS..=kobo_protocol::MAX_WARMTH_STEPS).contains(steps)
        });
        self.state.warmth_percent = self.nearest_warmth(self.state.warmth_percent);
        self
    }

    /// Services for a real device.
    ///
    /// Pass only the capabilities this build can genuinely perform. Anything
    /// else is refused as unsupported rather than silently ignored.
    /// Reads the library from these folders instead of the reader's storage.
    #[must_use]
    pub fn with_library_roots(mut self, roots: Vec<std::path::PathBuf>) -> Self {
        self.library_roots = Some(roots);
        self
    }

    /// Opens audio sources with `opener`, so a simulated load has the
    /// length, chapters and cover of the real file behind it.
    #[must_use]
    pub fn with_audio_opener(mut self, opener: AudioOpener) -> Self {
        self.audio_opener = Some(opener);
        self
    }

    /// The folders the audio library is read from: the ones given, else the
    /// reader's own.
    #[must_use]
    pub fn library_roots(&self) -> Vec<std::path::PathBuf> {
        self.library_roots.clone().unwrap_or_else(|| {
            crate::library::ROOTS
                .iter()
                .map(std::path::PathBuf::from)
                .collect()
        })
    }

    #[must_use]
    pub fn new(declared: Declared, policy: PowerPolicy, backends: Backends) -> Self {
        Self {
            grants: Grants::new(declared, policy),
            backends,
            state: DeviceState::default(),
            wifi_held_for: None,
            awake_held_for: None,
            wake_scheduled_in: None,
            bluetooth_enabled: false,
            keyboard: None,
            wifi_enabled: true,
            connected_ssid: None,
            audio_state: AudioPlaybackState::Idle,
            audio_position_ms: 0,
            audio_duration_ms: 0,
            audio_volume: 70,
            audio_speed_percent: 100,
            audio_detail: None,
            audio_started: None,
            audio_opener: None,
            dictionaries: kobo_dict::Index::default(),
            library_roots: None,
            // Both on, matching a real reader that never opened settings.
            auto_update: AutoUpdateChoices {
                cobalt: true,
                apps: true,
            },
            update_channel: UpdateChannel::Stable,
            time_zone: None,
            warmth_steps: None,
            system_reads: 0,
        }
    }

    /// Loads owner-installed offline dictionaries from bounded UTF-8 TSV
    /// files. Missing or malformed files yield fewer dictionaries rather than
    /// making the reading service unavailable.
    pub fn load_dictionaries(&mut self, directory: &std::path::Path) -> usize {
        self.dictionaries = kobo_dict::Index::load_directory(directory);
        self.dictionaries.len()
    }

    #[cfg(test)]
    pub fn install_dictionary(&mut self, dictionary: kobo_dict::Dictionary) -> bool {
        self.dictionaries.install(dictionary)
    }

    /// Updates the battery state used for both reads and policy decisions.
    pub fn observe_battery(&mut self, percent: u8, charging: bool) {
        self.grants.observe_battery(percent, charging);
        self.state.battery_percent = percent.min(100);
        self.state.charging = charging;
    }

    /// Whether a capability would be allowed right now.
    ///
    /// For callers that must drive hardware before the policy answers, so that
    /// an undeclared application or a low battery still stops the write rather
    /// than merely changing what it is told about it.
    #[must_use]
    pub fn may(&self, capability: Capability) -> bool {
        self.refusal(capability).is_none()
    }

    /// Records what the front light is actually set to.
    ///
    /// The stock reader is still running and may move the light underneath us,
    /// so this is a reading rather than a memory of what was last asked for.
    pub fn observe_frontlight(&mut self, percent: u8) {
        self.state.frontlight_percent = percent.min(100);
    }

    /// Records where the modelled warmth stands, on the nearest setting the
    /// modelled lamp has.
    pub fn observe_warmth(&mut self, percent: u8) {
        self.state.warmth_percent = self.nearest_warmth(percent);
    }

    /// How many settings the modelled warmth has, or `None` where it cannot
    /// be set.
    #[must_use]
    pub const fn warmth_steps(&self) -> Option<u8> {
        self.warmth_steps
    }

    /// The percentage of the setting nearest `percent`, as a lamp with this
    /// many settings would report it.
    fn nearest_warmth(&self, percent: u8) -> u8 {
        let percent = u32::from(percent.min(100));
        let Some(last) = self
            .warmth_steps
            .map(|steps| u32::from(steps.saturating_sub(1)))
            .filter(|last| *last > 0)
        else {
            return u8::try_from(percent).unwrap_or(100);
        };
        let step = (percent * last + 50) / 100;
        u8::try_from((step * 100 + last / 2) / last).unwrap_or(100)
    }

    /// Moves the simulated magnet, and says whether that was a change.
    ///
    /// There is no bezel to hold a magnet against in the simulator, so this is
    /// how the two states are reached. It reports whether anything moved
    /// because a restated state must not be delivered as an edge: an
    /// application counting changes would count one that nobody made.
    pub fn set_magnet(&mut self, present: bool) -> bool {
        let changed = self.state.magnet_present != present;
        self.state.magnet_present = present;
        changed
    }

    /// The state applications currently observe.
    #[must_use]
    pub const fn state(&self) -> DeviceState {
        self.state
    }

    /// Currently held Wi-Fi duration, if any.
    #[must_use]
    pub const fn wifi_hold(&self) -> Option<Duration> {
        self.wifi_held_for
    }

    /// Currently held wake duration, if any.
    #[must_use]
    pub const fn wake_hold(&self) -> Option<Duration> {
        self.awake_held_for
    }

    /// Currently scheduled wake delay, if any.
    #[must_use]
    pub const fn scheduled_wake(&self) -> Option<Duration> {
        self.wake_scheduled_in
    }

    /// Answers exactly one request.
    #[allow(clippy::too_many_lines)]
    pub fn handle(&mut self, request: DeviceRequest) -> DeviceResult {
        match request {
            DeviceRequest::ReadBattery => self.read_battery(),
            DeviceRequest::ReadBatteryDetail => self.read_battery_detail(),
            DeviceRequest::ReadIdentity => Self::read_identity(),
            DeviceRequest::ReadCover => self.read_cover(),
            DeviceRequest::HoldWifi { seconds } => self.hold_wifi(seconds),
            DeviceRequest::ReleaseWifi => {
                self.wifi_held_for = None;
                DeviceResult::Done
            }
            DeviceRequest::KeepAwake { seconds } => self.keep_awake(seconds),
            DeviceRequest::AllowSleep => {
                self.awake_held_for = None;
                DeviceResult::Done
            }
            DeviceRequest::ScheduleWake { seconds } => self.schedule_wake(seconds),
            DeviceRequest::CancelWake => {
                self.wake_scheduled_in = None;
                DeviceResult::Done
            }
            DeviceRequest::SetFrontlight { percent } => self.set_frontlight(percent),
            DeviceRequest::ReadFrontlight => self.read_frontlight(),
            DeviceRequest::SetWarmth { percent } => self.warmth(Some(percent)),
            DeviceRequest::ReadWarmth => self.warmth(None),
            DeviceRequest::ReadSystem => self.read_system(),
            DeviceRequest::ReadBluetooth | DeviceRequest::ScanBluetooth => self.bluetooth_state(),
            DeviceRequest::SetBluetooth { enabled } => {
                if let Some(reason) = self.refusal(Capability::BluetoothControl) {
                    DeviceResult::Denied(reason)
                } else {
                    self.bluetooth_enabled = enabled;
                    if !enabled {
                        // A radio that is off holds no connections.
                        if let Some((_, connected)) = self.keyboard.as_mut() {
                            *connected = false;
                        }
                    }
                    self.bluetooth_state()
                }
            }
            DeviceRequest::PairBluetooth { ref address }
            | DeviceRequest::ConnectBluetooth { ref address }
            | DeviceRequest::DisconnectBluetooth { ref address }
            | DeviceRequest::ForgetBluetooth { ref address }
                if address == SIMULATED_KEYBOARD
                    && self.keyboard.is_some()
                    && self.bluetooth_enabled
                    && self.refusal(Capability::BluetoothControl).is_none() =>
            {
                // Paired by everything but forgetting, connected only by
                // connecting.
                self.keyboard = Some((
                    !matches!(request, DeviceRequest::ForgetBluetooth { .. }),
                    matches!(request, DeviceRequest::ConnectBluetooth { .. }),
                ));
                self.bluetooth_state()
            }
            DeviceRequest::PairBluetooth { .. }
            | DeviceRequest::ConnectBluetooth { .. }
            | DeviceRequest::DisconnectBluetooth { .. }
            | DeviceRequest::ForgetBluetooth { .. } => {
                if let Some(reason) = self.refusal(Capability::BluetoothControl) {
                    DeviceResult::Denied(reason)
                } else if self.bluetooth_enabled {
                    DeviceResult::Done
                } else {
                    DeviceResult::Failed(DeviceError::Unreachable)
                }
            }
            DeviceRequest::ReadWifi | DeviceRequest::ScanWifi => self.wifi_state(),
            DeviceRequest::SetWifi { enabled } => {
                if let Some(reason) = self.refusal(Capability::WifiControl) {
                    DeviceResult::Denied(reason)
                } else {
                    self.wifi_enabled = enabled;
                    if !enabled {
                        self.connected_ssid = None;
                    }
                    self.wifi_state()
                }
            }
            DeviceRequest::JoinWifi { ssid, .. } => {
                if let Some(reason) = self.refusal(Capability::WifiControl) {
                    DeviceResult::Denied(reason)
                } else {
                    self.wifi_enabled = true;
                    self.connected_ssid = Some(ssid);
                    self.wifi_state()
                }
            }
            DeviceRequest::DisconnectWifi => {
                if let Some(reason) = self.refusal(Capability::WifiControl) {
                    DeviceResult::Denied(reason)
                } else {
                    self.connected_ssid = None;
                    self.wifi_state()
                }
            }
            request @ (DeviceRequest::ReadAudio
            | DeviceRequest::LoadAudio { .. }
            | DeviceRequest::PlayAudio
            | DeviceRequest::PauseAudio
            | DeviceRequest::SeekAudio { .. }
            | DeviceRequest::StopAudio
            | DeviceRequest::SetAudioVolume { .. }
            | DeviceRequest::ReadAudioDetail
            | DeviceRequest::SetAudioSpeed { .. }) => self.handle_audio(&request),
            DeviceRequest::ListAudio => self.list_audio(),
            // Only a real reader has an installation to replace, so nothing
            // is downloaded or written here. The simulator answers the way a
            // reader that finished installing would, which is what lets an
            // application's whole update flow be exercised at a desk: the
            // scenario refusals still apply first, and a permitted request
            // simply reports done.
            DeviceRequest::Update { .. } => self
                .refusal(Capability::Network)
                .map_or(DeviceResult::Done, DeviceResult::Denied),
            DeviceRequest::ListInstalledApps
            | DeviceRequest::ReadAppCatalog
            | DeviceRequest::RefreshAppCatalog => Self::empty_apps(),
            DeviceRequest::InstallApp { .. } | DeviceRequest::UninstallApp { .. } => {
                DeviceResult::Done
            }
            DeviceRequest::LookupWord { word, language } => {
                self.lookup_word(word, language.as_deref())
            }
            // Only the host's durable credential handler can answer for
            // secrets, and only a host with a panel can draw a keyboard.
            DeviceRequest::SetSecret { .. }
            | DeviceRequest::SetServerSecret { .. }
            | DeviceRequest::CheckSecrets { .. }
            | DeviceRequest::TypeText { .. }
            | DeviceRequest::ReadAppLink
            | DeviceRequest::BeginAppLink
            | DeviceRequest::PollAppLink
            | DeviceRequest::DisconnectAppLink
            // The notices belong to the runtime's session, which answers for
            // them before a request reaches here.
            | DeviceRequest::MarkNoticesRead
            | DeviceRequest::ClearNotices
            | DeviceRequest::OpenNotice { .. }
            // Ending the session belongs to the runtime that runs it, which
            // acts on the request before it reaches here and never answers.
            | DeviceRequest::ReturnToReader => DeviceResult::Denied(DenyReason::Unsupported),
            request @ (DeviceRequest::ReadAutoUpdate
            | DeviceRequest::SetAutoUpdate { .. }
            | DeviceRequest::ReadUpdateChannel
            | DeviceRequest::SetUpdateChannel { .. }) => self.handle_update_preferences(&request),
            DeviceRequest::ReadTimeZone => crate::zones::answer(self.time_zone, 0),
            DeviceRequest::SetTimeZone { zone } if zone.is_empty() => {
                self.time_zone = None;
                crate::zones::answer(None, 0)
            }
            DeviceRequest::SetTimeZone { zone } => match crate::zones::find(&zone) {
                Some(found) => {
                    self.time_zone = Some(found);
                    crate::zones::answer(self.time_zone, 0)
                }
                None => DeviceResult::Failed(DeviceError::InvalidInput),
            },
            DeviceRequest::ListLibrary => self.list_library(),
            DeviceRequest::ReadLibrary { id } => self.read_library(&id),
            DeviceRequest::ReadLibraryRange { id, offset, length } => {
                self.read_library_range(&id, offset, length)
            }
            DeviceRequest::RemoveArticle { id } => self.remove_article(&id),
        }
    }

    /// Who may ask is decided by the host, by identity: only Books.
    fn remove_article(&self, id: &str) -> DeviceResult {
        if let Some(reason) = self.refusal(Capability::Library) {
            return DeviceResult::Denied(reason);
        }
        match crate::library::remove_article(&self.library_roots(), id) {
            Ok(()) => DeviceResult::Done,
            Err(crate::library::Removal::NotAnArticle) => {
                DeviceResult::Failed(DeviceError::NotFound)
            }
            Err(crate::library::Removal::Refused) => DeviceResult::Failed(DeviceError::Backend),
        }
    }

    fn list_library(&self) -> DeviceResult {
        if let Some(reason) = self.refusal(Capability::Library) {
            return DeviceResult::Denied(reason);
        }
        let listing = self
            .library_roots
            .as_deref()
            .map_or_else(crate::library::list, crate::library::list_with_stock_in);
        let truncated =
            listing.truncated || listing.entries.len() > kobo_protocol::MAX_LIBRARY_ENTRIES;
        DeviceResult::Library {
            entries: listing
                .entries
                .into_iter()
                .take(kobo_protocol::MAX_LIBRARY_ENTRIES)
                .map(crate::library::to_wire)
                .collect(),
            truncated,
        }
    }

    fn read_library(&self, id: &str) -> DeviceResult {
        if let Some(reason) = self.refusal(Capability::Library) {
            return DeviceResult::Denied(reason);
        }
        let bytes = match self.library_roots.as_deref() {
            Some(roots) => crate::library::read_with_stock_in(roots, id),
            None => crate::library::read(id),
        };
        match bytes {
            Some(bytes) if bytes.len() <= kobo_protocol::MAX_LIBRARY_DOCUMENT_BYTES => {
                DeviceResult::LibraryDocument {
                    id: id.to_owned(),
                    bytes,
                }
            }
            Some(_) => DeviceResult::Failed(DeviceError::Backend),
            None => DeviceResult::LibraryDocument {
                id: id.to_owned(),
                bytes: Vec::new(),
            },
        }
    }

    /// One range of a document, with the identifier resolved and checked
    /// from the start, as [`Self::read_library`] does it, on every call: a
    /// range is not a continuation of the one before it, and an application
    /// that edits the identifier between two is refused at the second.
    fn read_library_range(&self, id: &str, offset: u32, length: u32) -> DeviceResult {
        use crate::library::RangeFault;
        if let Some(reason) = self.refusal(Capability::Library) {
            return DeviceResult::Denied(reason);
        }
        let range = match self.library_roots.as_deref() {
            Some(roots) => crate::library::read_range_with_stock_in(roots, id, offset, length),
            None => crate::library::read_range(id, offset, length),
        };
        match range {
            Ok(range) => DeviceResult::LibraryRange {
                id: id.to_owned(),
                offset,
                size: range.size,
                stamp: range.stamp,
                bytes: range.bytes,
            },
            Err(RangeFault::NotADocument) => DeviceResult::Failed(DeviceError::NotFound),
            Err(RangeFault::Unreadable) => DeviceResult::Failed(DeviceError::Backend),
        }
    }

    fn empty_apps() -> DeviceResult {
        DeviceResult::Apps {
            entries: Vec::new(),
        }
    }

    fn handle_update_preferences(&mut self, request: &DeviceRequest) -> DeviceResult {
        match request {
            DeviceRequest::ReadAutoUpdate => self.auto_update_state(),
            DeviceRequest::SetAutoUpdate { cobalt, apps } => {
                self.choose_auto_update(*cobalt, *apps)
            }
            DeviceRequest::ReadUpdateChannel => DeviceResult::UpdateChannel(self.update_channel),
            DeviceRequest::SetUpdateChannel { channel } => {
                self.update_channel = *channel;
                DeviceResult::UpdateChannel(self.update_channel)
            }
            _ => unreachable!("caller passes only update-preference requests"),
        }
    }

    fn choose_auto_update(&mut self, cobalt: bool, apps: bool) -> DeviceResult {
        self.auto_update = AutoUpdateChoices { cobalt, apps };
        self.auto_update_state()
    }

    /// The simulator keeps the two switches in memory so a settings screen's
    /// whole flow can be exercised at a desk.
    const fn auto_update_state(&self) -> DeviceResult {
        DeviceResult::AutoUpdate {
            cobalt: self.auto_update.cobalt,
            apps: self.auto_update.apps,
        }
    }

    fn lookup_word(&self, word: String, language: Option<&str>) -> DeviceResult {
        let entries = self
            .dictionaries
            .lookup(&word, language)
            .into_iter()
            .map(|entry| DictionaryEntry {
                dictionary: entry.dictionary,
                language: entry.language,
                headword: entry.headword,
                definition: entry.definition,
            })
            .collect();
        DeviceResult::Dictionary { word, entries }
    }

    /// Returns the policy refusal for a request that a real hardware backend
    /// wants to execute, or `None` when the backend may proceed.
    #[must_use]
    pub fn refusal_for(&self, request: &DeviceRequest) -> Option<DenyReason> {
        request_capability(request).and_then(|capability| self.refusal(capability))
    }

    /// Returns the refusal that applies to a capability, or `None` when the
    /// request may proceed.
    ///
    /// The order matters and is deliberate: an application first learns that it
    /// forgot to declare something, then that the battery is too low, and only
    /// then that this build cannot do it at all.
    fn refusal(&self, capability: Capability) -> Option<DenyReason> {
        match self.grants.check(capability) {
            Grant::NotDeclared => return Some(DenyReason::NotDeclared),
            Grant::WithheldForBattery => return Some(DenyReason::WithheldForBattery),
            Grant::Allowed => {}
        }
        if self.backends.supports(capability) {
            None
        } else {
            Some(DenyReason::Unsupported)
        }
    }

    fn read_battery(&self) -> DeviceResult {
        self.refusal(Capability::BatteryRead).map_or(
            DeviceResult::Battery {
                percent: self.state.battery_percent,
                charging: self.state.charging,
            },
            DeviceResult::Denied,
        )
    }

    /// The simulator has no gauge, so it publishes the fields it can derive
    /// from the state it does hold and leaves the rest absent. That is the
    /// same shape a reader with a thinner driver produces, which is the case
    /// worth having a simulator for.
    fn read_battery_detail(&self) -> DeviceResult {
        self.refusal(Capability::BatteryRead).map_or_else(
            || {
                DeviceResult::BatteryDetail(kobo_protocol::BatteryDetail {
                    percent: Some(self.state.battery_percent),
                    status: Some(
                        if self.state.charging {
                            "Charging"
                        } else {
                            "Discharging"
                        }
                        .to_owned(),
                    ),
                    ..kobo_protocol::BatteryDetail::default()
                })
            },
            DeviceResult::Denied,
        )
    }

    /// The simulator is not a reader, and the honest answer says so. The
    /// profile name makes that unmistakable in a screenshot, so a simulator
    /// capture can never pass for the hardware evidence the About screen
    /// exists to provide.
    fn read_identity() -> DeviceResult {
        DeviceResult::Identity(kobo_protocol::DeviceIdentity {
            profile_id: "SIMULATOR".to_owned(),
            model: "Simulated reader".to_owned(),
            device_code: 0,
            firmware: String::new(),
            kernel: String::new(),
            runtime_version: env!("CARGO_PKG_VERSION").to_owned(),
            panel_width: 1072,
            panel_height: 1448,
        })
    }

    /// A believable reader for the simulator: two cores, a quarter gigabyte
    /// and a short list of processes whose numbers move a little with every
    /// reading. Deterministic, so a capture taken twice is the same picture.
    /// On a device the runtime reads the kernel instead and never asks this.
    fn read_system(&mut self) -> DeviceResult {
        if let Some(reason) = self.refusal(Capability::SystemMonitor) {
            return DeviceResult::Denied(reason);
        }
        let tick = self.system_reads;
        self.system_reads = self.system_reads.wrapping_add(1);
        DeviceResult::System(simulated_system(tick))
    }

    /// The simulator has no bezel to hold a magnet against, so it reports a
    /// sensor that is present and sees nothing. An application then exercises
    /// the same path it will on hardware rather than a "no sensor" branch it
    /// would never otherwise reach.
    fn read_cover(&self) -> DeviceResult {
        self.refusal(Capability::CoverSensor).map_or(
            DeviceResult::Cover {
                available: true,
                magnet_present: self.state.magnet_present,
            },
            DeviceResult::Denied,
        )
    }

    fn read_frontlight(&self) -> DeviceResult {
        self.refusal(Capability::FrontlightControl).map_or(
            DeviceResult::Frontlight {
                percent: self.state.frontlight_percent,
            },
            DeviceResult::Denied,
        )
    }

    fn bluetooth_state(&self) -> DeviceResult {
        self.refusal(Capability::BluetoothControl).map_or_else(
            || DeviceResult::Bluetooth {
                available: true,
                enabled: self.bluetooth_enabled,
                // A pair of headphones, paired and connected, the moment the
                // radio is on. Without one no player under the simulator
                // ever plays: Play opens the picker, the scan finds nothing,
                // and the one path every audio application takes could not
                // be tried off the reader.
                devices: if self.bluetooth_enabled {
                    let mut devices = vec![kobo_protocol::BluetoothDevice {
                        address: "00:11:22:33:44:55".to_owned(),
                        name: "Simulated headphones".to_owned(),
                        kind: kobo_protocol::BluetoothDeviceKind::Audio,
                        paired: true,
                        connected: true,
                    }];
                    if let Some((paired, connected)) = self.keyboard {
                        devices.push(kobo_protocol::BluetoothDevice {
                            address: SIMULATED_KEYBOARD.to_owned(),
                            name: "Simulated keyboard".to_owned(),
                            kind: kobo_protocol::BluetoothDeviceKind::Keyboard,
                            paired,
                            connected,
                        });
                    }
                    devices
                } else {
                    Vec::new()
                },
                // The simulated host hands the panel back by returning, so
                // nothing here ever reboots.
                restart_on_exit: false,
            },
            DeviceResult::Denied,
        )
    }

    fn wifi_state(&self) -> DeviceResult {
        self.refusal(Capability::WifiControl).map_or_else(
            || DeviceResult::Wifi {
                available: true,
                enabled: self.wifi_enabled,
                connected_ssid: self.connected_ssid.clone(),
                networks: Vec::new(),
            },
            DeviceResult::Denied,
        )
    }

    fn audio_state(&self) -> DeviceResult {
        self.refusal(Capability::BluetoothAudio).map_or(
            DeviceResult::Audio {
                available: true,
                state: self.audio_state,
                position_ms: self.audio_position_ms,
                duration_ms: self.audio_duration_ms,
                volume: self.audio_volume,
            },
            DeviceResult::Denied,
        )
    }

    /// Moves a playing book's position on with the clock, and finishes it
    /// at its end, so a simulated player sees what a reader's would.
    fn refresh_audio(&mut self) {
        let Some((since, from_ms)) = self.audio_started else {
            return;
        };
        if self.audio_state != AudioPlaybackState::Playing {
            self.audio_started = None;
            return;
        }
        let elapsed = u64::try_from(since.elapsed().as_millis()).unwrap_or(u64::MAX);
        let moved = elapsed.saturating_mul(u64::from(self.audio_speed_percent)) / 100;
        let position = u64::from(from_ms).saturating_add(moved);
        if position >= u64::from(self.audio_duration_ms) {
            self.audio_position_ms = self.audio_duration_ms;
            self.audio_state = AudioPlaybackState::Finished;
            self.audio_started = None;
        } else {
            self.audio_position_ms = u32::try_from(position).unwrap_or(u32::MAX);
        }
    }

    fn handle_audio(&mut self, request: &DeviceRequest) -> DeviceResult {
        if let Some(reason) = self.refusal(Capability::BluetoothAudio) {
            return DeviceResult::Denied(reason);
        }
        self.refresh_audio();
        let loaded = !matches!(
            self.audio_state,
            AudioPlaybackState::Idle | AudioPlaybackState::Loading
        );
        match request {
            DeviceRequest::ReadAudio => {}
            DeviceRequest::LoadAudio { source } => {
                self.audio_started = None;
                let opened = self
                    .audio_opener
                    .as_ref()
                    .and_then(|opener| (opener.0)(source));
                match opened {
                    Some(Ok(book)) => {
                        self.audio_duration_ms = book.duration_ms;
                        self.audio_detail = Some(book.detail);
                    }
                    Some(Err(error)) => {
                        self.audio_state = AudioPlaybackState::Idle;
                        self.audio_duration_ms = 0;
                        self.audio_detail = None;
                        return DeviceResult::Failed(error);
                    }
                    None => {
                        self.audio_duration_ms = 30 * 60 * 1_000;
                        self.audio_detail = Some(AudioDetail {
                            duration_ms: self.audio_duration_ms,
                            ..AudioDetail::default()
                        });
                    }
                }
                self.audio_state = AudioPlaybackState::Ready;
                self.audio_position_ms = 0;
            }
            DeviceRequest::PlayAudio
            | DeviceRequest::SeekAudio { .. }
            | DeviceRequest::ReadAudioDetail
                if !loaded =>
            {
                return DeviceResult::Failed(DeviceError::NotFound);
            }
            DeviceRequest::PlayAudio => {
                if self.audio_state == AudioPlaybackState::Finished {
                    self.audio_position_ms = 0;
                }
                self.audio_state = AudioPlaybackState::Playing;
                self.audio_started = Some((Instant::now(), self.audio_position_ms));
            }
            DeviceRequest::PauseAudio => {
                if self.audio_state == AudioPlaybackState::Playing {
                    self.audio_state = AudioPlaybackState::Paused;
                }
                self.audio_started = None;
            }
            DeviceRequest::SeekAudio { position_ms } => {
                self.audio_position_ms = (*position_ms).min(self.audio_duration_ms);
                if self.audio_state == AudioPlaybackState::Finished {
                    self.audio_state = AudioPlaybackState::Paused;
                }
                if self.audio_state == AudioPlaybackState::Playing {
                    self.audio_started = Some((Instant::now(), self.audio_position_ms));
                }
            }
            DeviceRequest::StopAudio => {
                self.audio_state = if self.audio_duration_ms == 0 {
                    AudioPlaybackState::Idle
                } else {
                    AudioPlaybackState::Ready
                };
                self.audio_position_ms = 0;
                self.audio_started = None;
            }
            DeviceRequest::SetAudioVolume { percent } => self.audio_volume = (*percent).min(100),
            DeviceRequest::SetAudioSpeed { percent } => {
                // Rebased so the clock keeps counting from here at the new
                // speed rather than re-pricing the time already played.
                if let Some(started) = self.audio_started.as_mut() {
                    *started = (Instant::now(), self.audio_position_ms);
                }
                self.audio_speed_percent = (*percent).clamp(50, 300);
            }
            DeviceRequest::ReadAudioDetail => {
                return self.audio_detail.clone().map_or(
                    DeviceResult::Failed(DeviceError::NotFound),
                    DeviceResult::AudioDetail,
                );
            }
            _ => return DeviceResult::Failed(DeviceError::InvalidInput),
        }
        self.audio_state()
    }

    fn list_audio(&self) -> DeviceResult {
        if let Some(reason) = self.refusal(Capability::Audio) {
            return DeviceResult::Denied(reason);
        }
        let listing = crate::audio_library::list_in(&self.library_roots());
        let truncated =
            listing.truncated || listing.entries.len() > kobo_protocol::MAX_AUDIO_ENTRIES;
        DeviceResult::AudioLibrary {
            entries: listing
                .entries
                .into_iter()
                .take(kobo_protocol::MAX_AUDIO_ENTRIES)
                .map(crate::audio_library::to_wire)
                .collect(),
            truncated,
        }
    }

    fn set_frontlight(&mut self, percent: u8) -> DeviceResult {
        if let Some(reason) = self.refusal(Capability::FrontlightControl) {
            return DeviceResult::Denied(reason);
        }
        self.state.frontlight_percent = percent.min(100);
        DeviceResult::Frontlight {
            percent: self.state.frontlight_percent,
        }
    }

    /// Answers a warmth request from the model: sets it first when a
    /// percentage came with the request, then says where it stands.
    ///
    /// A runtime on a device answers these from the lamp and never reaches
    /// this. Anything that does reach it without a modelled warmth is told
    /// the warmth cannot be set, which is the answer for a reader with no
    /// mapping and the only safe one for a build with no lamp to ask.
    fn warmth(&mut self, percent: Option<u8>) -> DeviceResult {
        if let Some(reason) = self.refusal(Capability::FrontlightControl) {
            return DeviceResult::Denied(reason);
        }
        let Some(steps) = self.warmth_steps else {
            return DeviceResult::Denied(DenyReason::Unsupported);
        };
        if let Some(percent) = percent {
            self.state.warmth_percent = self.nearest_warmth(percent);
        }
        DeviceResult::Warmth {
            percent: self.state.warmth_percent,
            steps,
        }
    }

    fn hold_wifi(&mut self, seconds: u32) -> DeviceResult {
        if seconds == 0 {
            return DeviceResult::Denied(DenyReason::PolicyRejected);
        }
        if let Some(reason) = self.refusal(Capability::HoldWifi) {
            return DeviceResult::Denied(reason);
        }
        let granted = self
            .grants
            .policy()
            .clamp_wifi_hold(Duration::from_secs(u64::from(seconds)));
        self.wifi_held_for = Some(granted);
        DeviceResult::Granted {
            seconds: clamp_seconds(granted),
        }
    }

    fn keep_awake(&mut self, seconds: u32) -> DeviceResult {
        if seconds == 0 {
            return DeviceResult::Denied(DenyReason::PolicyRejected);
        }
        if let Some(reason) = self.refusal(Capability::KeepAwake) {
            return DeviceResult::Denied(reason);
        }
        let policy = self.grants.policy();
        let granted = Duration::from_secs(u64::from(seconds)).min(policy.maximum_foreground_awake);
        self.awake_held_for = Some(granted);
        DeviceResult::Granted {
            seconds: clamp_seconds(granted),
        }
    }

    fn schedule_wake(&mut self, seconds: u32) -> DeviceResult {
        if let Some(reason) = self.refusal(Capability::ScheduledWake) {
            return DeviceResult::Denied(reason);
        }
        let granted = self
            .grants
            .policy()
            .clamp_wake_interval(Duration::from_secs(u64::from(seconds)));
        self.wake_scheduled_in = Some(granted);
        DeviceResult::Granted {
            seconds: clamp_seconds(granted),
        }
    }
}

/// Returns the application capability required by a hardware or platform request.
///
/// Runtime-owned app-store transactions return `None`; they are authorized by
/// the built-in caller identity instead of a third-party manifest capability.
#[must_use]
pub fn request_capability(request: &DeviceRequest) -> Option<Capability> {
    Some(match request {
        DeviceRequest::ReadBattery | DeviceRequest::ReadBatteryDetail => Capability::BatteryRead,
        DeviceRequest::ReadCover => Capability::CoverSensor,
        DeviceRequest::ReadSystem => Capability::SystemMonitor,
        DeviceRequest::HoldWifi { .. } | DeviceRequest::ReleaseWifi => Capability::HoldWifi,
        DeviceRequest::KeepAwake { .. } | DeviceRequest::AllowSleep => Capability::KeepAwake,
        DeviceRequest::ScheduleWake { .. } | DeviceRequest::CancelWake => Capability::ScheduledWake,
        // Warmth is the same lamp and the same kind of change as its
        // brightness, so it is asked for under the same declaration.
        DeviceRequest::SetFrontlight { .. }
        | DeviceRequest::ReadFrontlight
        | DeviceRequest::SetWarmth { .. }
        | DeviceRequest::ReadWarmth => Capability::FrontlightControl,
        DeviceRequest::ReadBluetooth
        | DeviceRequest::SetBluetooth { .. }
        | DeviceRequest::ScanBluetooth
        | DeviceRequest::PairBluetooth { .. }
        | DeviceRequest::ConnectBluetooth { .. }
        | DeviceRequest::DisconnectBluetooth { .. }
        | DeviceRequest::ForgetBluetooth { .. } => Capability::BluetoothControl,
        DeviceRequest::ReadWifi
        | DeviceRequest::SetWifi { .. }
        | DeviceRequest::ScanWifi
        | DeviceRequest::JoinWifi { .. }
        | DeviceRequest::DisconnectWifi => Capability::WifiControl,
        DeviceRequest::ReadAudio
        | DeviceRequest::LoadAudio { .. }
        | DeviceRequest::PlayAudio
        | DeviceRequest::PauseAudio
        | DeviceRequest::SeekAudio { .. }
        | DeviceRequest::StopAudio
        | DeviceRequest::SetAudioVolume { .. }
        | DeviceRequest::ReadAudioDetail
        | DeviceRequest::SetAudioSpeed { .. } => Capability::BluetoothAudio,
        DeviceRequest::ListAudio => Capability::Audio,
        // An update is fetched from the network and applied to the
        // installation the requester is already running from, so the network
        // permission is the one that governs it.
        DeviceRequest::Update { .. } => Capability::Network,
        DeviceRequest::ListInstalledApps
        | DeviceRequest::ReadAppCatalog
        | DeviceRequest::RefreshAppCatalog
        | DeviceRequest::InstallApp { .. }
        | DeviceRequest::UninstallApp { .. }
        | DeviceRequest::LookupWord { .. }
        | DeviceRequest::ReadAppLink
        | DeviceRequest::BeginAppLink
        | DeviceRequest::PollAppLink
        | DeviceRequest::DisconnectAppLink
        // Identity is what the About screen shows so a photograph of it can
        // prove a build ran. It touches no radio and costs no power, and the
        // values are already on the session's own banner, so it is free.
        | DeviceRequest::ReadIdentity
        // Notices are news the runtime already holds and shows; the launcher
        // is the only caller the runtime accepts, by identity.
        | DeviceRequest::MarkNoticesRead
        | DeviceRequest::ClearNotices
        | DeviceRequest::OpenNotice { .. }
        // Reading and choosing the standing preference touch a settings file,
        // not a radio or the panel, so no capability governs them; who may
        // ask is decided by the runtime, exactly as for the store requests.
        | DeviceRequest::ReadAutoUpdate
        | DeviceRequest::SetAutoUpdate { .. }
        | DeviceRequest::ReadUpdateChannel
        | DeviceRequest::SetUpdateChannel { .. }
        // The time zone is the same kind of choice: one line in a file.
        | DeviceRequest::ReadTimeZone
        | DeviceRequest::SetTimeZone { .. }
        // Leaving touches no radio and no file; who may ask is decided by
        // the runtime, by identity, as for the update preferences above.
        | DeviceRequest::ReturnToReader
        | DeviceRequest::SetSecret { .. }
        | DeviceRequest::SetServerSecret { .. }
        | DeviceRequest::CheckSecrets { .. }
        // Typing touches nothing but the panel the application already has.
        // A secret typed into a field is held to the same per-name review as
        // one set directly, by the host, before the field is drawn.
        | DeviceRequest::TypeText { .. } => return None,
        DeviceRequest::ListLibrary
        | DeviceRequest::ReadLibrary { .. }
        | DeviceRequest::ReadLibraryRange { .. }
        | DeviceRequest::RemoveArticle { .. } => Capability::Library,
    })
}

fn clamp_seconds(duration: Duration) -> u32 {
    u32::try_from(duration.as_secs()).unwrap_or(u32::MAX)
}

/// One process of the simulated reader: the id, the application it belongs to
/// if it is one, its state letter, its threads, the processor use its wave
/// sits on and how far it swings, and its memory.
struct Simulated {
    pid: u32,
    app: Option<&'static str>,
    state: u8,
    threads: u16,
    base: u32,
    span: u32,
    rss: u32,
}

/// The processes the simulated reader reports: the two applications the
/// simulator has running, by the id the runtime started them under, and a few
/// that belong to none, which are the runtime's own and the rest of the
/// reader. A process that is not an application is reported with no id, as on
/// the device.
const SIMULATED_PROCESSES: [Simulated; 9] = [
    Simulated {
        pid: 1,
        app: None,
        state: b'S',
        threads: 1,
        base: 0,
        span: 0,
        rss: 1_100,
    },
    Simulated {
        pid: 214,
        app: None,
        state: b'S',
        threads: 6,
        base: 300,
        span: 120,
        rss: 18_400,
    },
    Simulated {
        pid: 231,
        app: Some("monitor"),
        state: b'R',
        threads: 2,
        base: 120,
        span: 100,
        rss: 9_600,
    },
    Simulated {
        pid: 233,
        app: None,
        state: b'S',
        threads: 1,
        base: 0,
        span: 4,
        rss: 3_200,
    },
    Simulated {
        pid: 240,
        app: None,
        state: b'S',
        threads: 1,
        base: 0,
        span: 0,
        rss: 900,
    },
    Simulated {
        pid: 252,
        app: None,
        state: b'S',
        threads: 1,
        base: 0,
        span: 6,
        rss: 2_100,
    },
    Simulated {
        pid: 260,
        app: None,
        state: b'D',
        threads: 1,
        base: 0,
        span: 30,
        rss: 0,
    },
    Simulated {
        pid: 301,
        app: Some("launcher"),
        state: b'S',
        threads: 4,
        base: 450,
        span: 260,
        rss: 41_800,
    },
    Simulated {
        pid: 344,
        app: None,
        state: b'S',
        threads: 1,
        base: 0,
        span: 0,
        rss: 1_300,
    },
];

/// The processes of reading `tick`, in the order the simulated reader holds
/// them.
fn simulated_processes(tick: u32) -> Vec<kobo_protocol::ProcessEntry> {
    use kobo_protocol::ProcessEntry;
    // A small triangle wave per process, so values rise and fall without a
    // random source.
    let wave = |seed: u32, span: u32| -> u32 {
        let span = span.max(1);
        let phase = (tick.wrapping_mul(3).wrapping_add(seed * 7)) % (span * 2);
        if phase < span {
            phase
        } else {
            span * 2 - phase
        }
    };
    let mut processes: Vec<ProcessEntry> = SIMULATED_PROCESSES
        .iter()
        .enumerate()
        .map(|(index, process)| ProcessEntry {
            pid: process.pid,
            app: process.app.map(str::to_owned),
            state: process.state,
            threads: process.threads,
            cpu_permille: if tick == 0 {
                0
            } else {
                u16::try_from(
                    process.base + wave(u32::try_from(index).unwrap_or(0) + 1, process.span),
                )
                .unwrap_or(u16::MAX)
            },
            rss_kib: process.rss + wave(u32::try_from(index).unwrap_or(0) + 11, 40) * 4,
        })
        .collect();
    processes.sort_by(|a, b| {
        b.cpu_permille
            .cmp(&a.cpu_permille)
            .then(b.rss_kib.cmp(&a.rss_kib))
            .then(a.pid.cmp(&b.pid))
    });
    processes
}

/// The simulated reader behind [`Services::read_system`] for reading number
/// `tick`. The first reading reports no use, as a real one does, because it
/// has no earlier reading to measure against.
fn simulated_system(tick: u32) -> kobo_protocol::SystemSnapshot {
    use kobo_protocol::SystemSnapshot;
    let live = u16::from(tick > 0);
    let processes = simulated_processes(tick);
    let wave = |seed: u32, span: u32| -> u32 {
        let span = span.max(1);
        let phase = (tick.wrapping_mul(3).wrapping_add(seed * 7)) % (span * 2);
        if phase < span {
            phase
        } else {
            span * 2 - phase
        }
    };
    let busy: u32 = processes.iter().map(|p| u32::from(p.cpu_permille)).sum();
    let core_a = (busy * 55 / 100).min(1000);
    let core_b = (busy * 45 / 100).min(1000);
    let total = u16::try_from(processes.len()).unwrap_or(u16::MAX);
    SystemSnapshot {
        uptime_seconds: 5_025 + tick,
        core_permille: vec![
            u16::try_from(core_a).unwrap_or(1000) * live,
            u16::try_from(core_b).unwrap_or(1000) * live,
        ],
        load_centi: [48, 61, 57],
        mem_total_kib: 245_760,
        mem_available_kib: 131_072 - wave(3, 60) * 64,
        swap_total_kib: 0,
        swap_free_kib: 0,
        process_total: total,
        processes,
    }
}

#[cfg(test)]
mod tests {
    use super::{Backends, DeviceServices, DeviceState};
    use crate::{Capability, Declared, PowerPolicy};
    use kobo_protocol::{DenyReason, DeviceRequest, DeviceResult, UpdateChannel};

    fn seconds_of(duration: std::time::Duration) -> u32 {
        u32::try_from(duration.as_secs()).expect("policy fits in u32")
    }

    #[test]
    fn dictionary_lookup_is_local_normalized_and_explicit_when_missing() {
        let mut services = DeviceServices::simulated();
        assert!(services.install_dictionary(kobo_dict::Dictionary::from_tsv(
            "Pocket",
            "# language=en\nstory\tAn account of events.\n",
        )));
        assert!(matches!(
            services.handle(DeviceRequest::LookupWord {
                word: "stories".into(),
                language: Some("en".into()),
            }),
            DeviceResult::Dictionary { entries, .. }
                if entries.len() == 1 && entries[0].headword == "story"
        ));
        assert_eq!(
            services.handle(DeviceRequest::LookupWord {
                word: "absent".into(),
                language: Some("en".into()),
            }),
            DeviceResult::Dictionary {
                word: "absent".into(),
                entries: Vec::new(),
            }
        );
    }

    #[test]
    fn a_simulator_library_folder_is_listed_and_read_instead_of_the_readers_storage() {
        let folder =
            std::env::temp_dir().join(format!("kobo-policy-library-{}", std::process::id()));
        std::fs::create_dir_all(&folder).expect("library folder");
        std::fs::write(folder.join("Moby Dick.epub"), b"not really a book").expect("document");
        let mut services = DeviceServices::simulated().with_library_roots(vec![folder.clone()]);
        let DeviceResult::Library { entries, .. } = services.handle(DeviceRequest::ListLibrary)
        else {
            panic!("the library is listed");
        };
        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0].title, "Moby Dick");
        assert_eq!(
            services.handle(DeviceRequest::ReadLibrary {
                id: entries[0].id.clone()
            }),
            DeviceResult::LibraryDocument {
                id: entries[0].id.clone(),
                bytes: b"not really a book".to_vec(),
            }
        );
        std::fs::remove_dir_all(folder).expect("clean up");
    }

    #[test]
    fn a_library_document_is_handed_over_in_ranges_the_wire_can_carry() {
        let folder =
            std::env::temp_dir().join(format!("kobo-policy-ranges-{}", std::process::id()));
        std::fs::create_dir_all(&folder).expect("library folder");
        let book: Vec<u8> = (0..300_000_u32).map(|at| at.to_le_bytes()[0]).collect();
        std::fs::write(folder.join("Atlas.epub"), &book).expect("document");
        let mut services = DeviceServices::simulated().with_library_roots(vec![folder.clone()]);
        let mut held = Vec::new();
        for offset in [0, 262_144] {
            let answer = services.handle(DeviceRequest::ReadLibraryRange {
                id: "0/Atlas.epub".to_owned(),
                offset,
                // More than a piece, which the wire would have refused: the
                // answer still has to be one the wire carries.
                length: u32::MAX,
            });
            let frame = kobo_protocol::Frame {
                version: kobo_protocol::VERSION,
                request_id: 1,
                message: kobo_protocol::Message::DeviceResult(answer.clone()),
            };
            assert!(
                kobo_protocol::encode(&frame).is_ok(),
                "an answer the encoder refuses ends the session that asked"
            );
            let DeviceResult::LibraryRange {
                id,
                offset: from,
                size,
                bytes,
                ..
            } = answer
            else {
                panic!("a range was not answered with a range: {answer:?}");
            };
            assert_eq!((id.as_str(), from, size), ("0/Atlas.epub", offset, 300_000));
            held.extend_from_slice(&bytes);
        }
        assert_eq!(held, book);
        assert_eq!(
            services.handle(DeviceRequest::ReadLibraryRange {
                id: "0/Missing.epub".to_owned(),
                offset: 0,
                length: 1,
            }),
            DeviceResult::Failed(kobo_protocol::DeviceError::NotFound)
        );
        std::fs::remove_dir_all(folder).expect("clean up");
    }

    #[test]
    fn a_range_is_refused_to_an_application_that_does_not_hold_the_library() {
        let folder =
            std::env::temp_dir().join(format!("kobo-policy-ranges-denied-{}", std::process::id()));
        std::fs::create_dir_all(&folder).expect("library folder");
        std::fs::write(folder.join("Atlas.epub"), b"a book").expect("document");
        let ask = || DeviceRequest::ReadLibraryRange {
            id: "0/Atlas.epub".to_owned(),
            offset: 0,
            length: 6,
        };
        let mut undeclared = DeviceServices::new(
            declared(&["network"]),
            PowerPolicy::DEFAULT,
            Backends::with(Capability::ALL),
        )
        .with_library_roots(vec![folder.clone()]);
        assert_eq!(
            undeclared.handle(ask()),
            DeviceResult::Denied(DenyReason::NotDeclared)
        );
        let mut unbacked = DeviceServices::new(
            declared(&["library"]),
            PowerPolicy::DEFAULT,
            Backends::none(),
        )
        .with_library_roots(vec![folder.clone()]);
        assert_eq!(
            unbacked.handle(ask()),
            DeviceResult::Denied(DenyReason::Unsupported)
        );
        assert_eq!(
            unbacked.refusal_for(&ask()),
            Some(DenyReason::Unsupported),
            "a host that checks before it answers was told a range needs nothing"
        );
        std::fs::remove_dir_all(folder).expect("clean up");
    }

    /// A folder of `count` small books, each a file of its own.
    fn a_library_of(name: &str, count: usize) -> std::path::PathBuf {
        let folder =
            std::env::temp_dir().join(format!("kobo-policy-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&folder);
        std::fs::create_dir_all(&folder).expect("library folder");
        for place in 0..count {
            std::fs::write(folder.join(format!("Book {place:04}.txt")), b"words").expect("a book");
        }
        folder
    }

    fn listed(services: &mut DeviceServices) -> (usize, bool) {
        let answer = services.handle(DeviceRequest::ListLibrary);
        let frame = kobo_protocol::Frame {
            version: kobo_protocol::VERSION,
            request_id: 1,
            message: kobo_protocol::Message::DeviceResult(answer.clone()),
        };
        assert!(
            kobo_protocol::encode(&frame).is_ok(),
            "a listing the encoder refuses ends the session that asked"
        );
        let DeviceResult::Library { entries, truncated } = answer else {
            panic!("the library is listed");
        };
        (entries.len(), truncated)
    }

    #[test]
    fn a_library_of_several_hundred_books_is_listed_whole() {
        // More than the four hundred a listing used to stop at.
        let folder = a_library_of("library-hundreds", 650);
        let mut services = DeviceServices::simulated().with_library_roots(vec![folder.clone()]);
        assert_eq!(listed(&mut services), (650, false));
        std::fs::remove_dir_all(folder).expect("clean up");
    }

    #[test]
    fn a_library_past_what_the_walk_lists_stops_there_and_says_so() {
        let most = crate::library::MAX_ENTRIES;
        let folder = a_library_of("library-thousands", most + 3);
        let mut services = DeviceServices::simulated().with_library_roots(vec![folder.clone()]);
        assert_eq!(listed(&mut services), (most, true));
        std::fs::remove_dir_all(folder).expect("clean up");
    }

    fn declared(names: &[&str]) -> Declared {
        Declared::parse(names.iter().copied()).expect("valid declaration")
    }

    #[test]
    fn a_capability_that_was_not_declared_is_refused_first() {
        let mut services = DeviceServices::new(
            declared(&[]),
            PowerPolicy::DEFAULT,
            Backends::with([Capability::BatteryRead]),
        );
        assert_eq!(
            services.handle(DeviceRequest::ReadBattery),
            DeviceResult::Denied(DenyReason::NotDeclared)
        );
    }

    #[test]
    fn a_declared_capability_without_a_backend_is_refused_as_unsupported() {
        let mut services = DeviceServices::new(
            declared(&["network", "hold-wifi"]),
            PowerPolicy::DEFAULT,
            Backends::none(),
        );
        assert_eq!(
            services.handle(DeviceRequest::HoldWifi { seconds: 60 }),
            DeviceResult::Denied(DenyReason::Unsupported)
        );
        assert_eq!(services.wifi_hold(), None);
    }

    #[test]
    fn a_simulated_update_reports_done_so_the_flow_can_be_tested() {
        let mut services = DeviceServices::new(
            declared(&["network"]),
            PowerPolicy::DEFAULT,
            Backends::with([Capability::Network]),
        );
        assert_eq!(
            services.handle(DeviceRequest::Update {
                url: "https://example.com/cobalt.tgz".to_owned(),
                sha256: "a".repeat(64),
            }),
            DeviceResult::Done
        );
    }

    /// Only the runtime can end the session it runs, and it does so before a
    /// request reaches the policy. Anything that does reach here is a host
    /// with no session to end, and is told so rather than told it worked.
    #[test]
    fn returning_to_the_reader_is_never_answered_as_done_and_needs_no_capability() {
        let mut services = DeviceServices::simulated();
        assert_eq!(
            services.handle(DeviceRequest::ReturnToReader),
            DeviceResult::Denied(DenyReason::Unsupported)
        );
        assert_eq!(
            super::request_capability(&DeviceRequest::ReturnToReader),
            None
        );
    }

    #[test]
    fn simulated_automatic_updates_start_on_and_remember_a_choice() {
        let mut services = DeviceServices::simulated();
        assert_eq!(
            services.handle(DeviceRequest::ReadAutoUpdate),
            DeviceResult::AutoUpdate {
                cobalt: true,
                apps: true,
            }
        );
        assert_eq!(
            services.handle(DeviceRequest::SetAutoUpdate {
                cobalt: false,
                apps: true,
            }),
            DeviceResult::AutoUpdate {
                cobalt: false,
                apps: true,
            }
        );
        assert_eq!(
            services.handle(DeviceRequest::ReadAutoUpdate),
            DeviceResult::AutoUpdate {
                cobalt: false,
                apps: true,
            }
        );
        assert_eq!(
            services.handle(DeviceRequest::ReadUpdateChannel),
            DeviceResult::UpdateChannel(UpdateChannel::Stable)
        );
        assert_eq!(
            services.handle(DeviceRequest::SetUpdateChannel {
                channel: UpdateChannel::Beta,
            }),
            DeviceResult::UpdateChannel(UpdateChannel::Beta)
        );
        assert_eq!(
            services.handle(DeviceRequest::ReadUpdateChannel),
            DeviceResult::UpdateChannel(UpdateChannel::Beta)
        );
    }

    #[test]
    fn a_picked_time_zone_is_kept_and_one_that_is_not_on_the_list_is_refused() {
        let mut services =
            DeviceServices::new(declared(&[]), PowerPolicy::DEFAULT, Backends::with([]));
        assert_eq!(
            services.handle(DeviceRequest::ReadTimeZone),
            DeviceResult::TimeZone {
                zone: None,
                offset_minutes: 0
            }
        );
        assert_eq!(
            services.handle(DeviceRequest::SetTimeZone {
                zone: "Asia/Kolkata".into()
            }),
            DeviceResult::TimeZone {
                zone: Some("Asia/Kolkata".into()),
                offset_minutes: 330
            }
        );
        assert_eq!(
            services.handle(DeviceRequest::SetTimeZone {
                zone: "Mars/Olympus_Mons".into()
            }),
            DeviceResult::Failed(kobo_protocol::DeviceError::InvalidInput)
        );
        assert_eq!(
            services.handle(DeviceRequest::ReadTimeZone),
            DeviceResult::TimeZone {
                zone: Some("Asia/Kolkata".into()),
                offset_minutes: 330
            }
        );
    }

    #[test]
    fn an_update_without_the_network_declaration_is_refused() {
        let mut services = DeviceServices::new(
            declared(&[]),
            PowerPolicy::DEFAULT,
            Backends::with([Capability::Network]),
        );
        assert_eq!(
            services.handle(DeviceRequest::Update {
                url: "https://example.com/cobalt.tgz".to_owned(),
                sha256: "a".repeat(64),
            }),
            DeviceResult::Denied(DenyReason::NotDeclared)
        );
    }

    #[test]
    fn a_wifi_hold_is_clamped_to_the_policy_maximum() {
        let mut services = DeviceServices::new(
            declared(&["network", "hold-wifi"]),
            PowerPolicy::DEFAULT,
            Backends::with([Capability::HoldWifi]),
        );
        let result = services.handle(DeviceRequest::HoldWifi {
            seconds: 24 * 60 * 60,
        });
        let maximum = u32::try_from(PowerPolicy::DEFAULT.maximum_wifi_hold.as_secs())
            .expect("policy fits in u32");
        assert_eq!(result, DeviceResult::Granted { seconds: maximum });
        assert_eq!(
            services.wifi_hold(),
            Some(PowerPolicy::DEFAULT.maximum_wifi_hold)
        );
    }

    #[test]
    fn a_wake_request_is_raised_to_the_policy_minimum() {
        let mut services = DeviceServices::new(
            declared(&["scheduled-wake"]),
            PowerPolicy::DEFAULT,
            Backends::with([Capability::ScheduledWake]),
        );
        let result = services.handle(DeviceRequest::ScheduleWake { seconds: 1 });
        let minimum = u32::try_from(PowerPolicy::DEFAULT.minimum_wake_interval.as_secs())
            .expect("policy fits in u32");
        assert_eq!(result, DeviceResult::Granted { seconds: minimum });
    }

    #[test]
    fn expensive_capabilities_are_withheld_on_a_low_battery() {
        let mut services = DeviceServices::new(
            declared(&["network", "hold-wifi", "battery-read"]),
            PowerPolicy::DEFAULT,
            Backends::with([Capability::HoldWifi, Capability::BatteryRead]),
        );
        services.observe_battery(5, false);
        assert_eq!(
            services.handle(DeviceRequest::HoldWifi { seconds: 60 }),
            DeviceResult::Denied(DenyReason::WithheldForBattery)
        );
        // Reading the battery is cheap and must keep working, or an application
        // could not discover why it was refused.
        assert_eq!(
            services.handle(DeviceRequest::ReadBattery),
            DeviceResult::Battery {
                percent: 5,
                charging: false,
            }
        );
        // Charging restores the grant.
        services.observe_battery(5, true);
        assert!(matches!(
            services.handle(DeviceRequest::HoldWifi { seconds: 60 }),
            DeviceResult::Granted { .. }
        ));
    }

    #[test]
    fn a_zero_length_hold_is_rejected_rather_than_granted_forever() {
        let mut services = DeviceServices::new(
            declared(&["network", "hold-wifi", "keep-awake"]),
            PowerPolicy::DEFAULT,
            Backends::with([Capability::HoldWifi, Capability::KeepAwake]),
        );
        assert_eq!(
            services.handle(DeviceRequest::HoldWifi { seconds: 0 }),
            DeviceResult::Denied(DenyReason::PolicyRejected)
        );
        assert_eq!(
            services.handle(DeviceRequest::KeepAwake { seconds: 0 }),
            DeviceResult::Denied(DenyReason::PolicyRejected)
        );
    }

    #[test]
    fn releasing_a_hold_always_succeeds_and_clears_it() {
        let mut services = DeviceServices::new(
            declared(&["network", "hold-wifi", "keep-awake", "scheduled-wake"]),
            PowerPolicy::DEFAULT,
            Backends::with([
                Capability::HoldWifi,
                Capability::KeepAwake,
                Capability::ScheduledWake,
            ]),
        );
        services.handle(DeviceRequest::HoldWifi { seconds: 60 });
        services.handle(DeviceRequest::KeepAwake { seconds: 60 });
        services.handle(DeviceRequest::ScheduleWake { seconds: 3600 });
        assert!(services.wifi_hold().is_some());
        assert_eq!(
            services.handle(DeviceRequest::ReleaseWifi),
            DeviceResult::Done
        );
        assert_eq!(
            services.handle(DeviceRequest::AllowSleep),
            DeviceResult::Done
        );
        assert_eq!(
            services.handle(DeviceRequest::CancelWake),
            DeviceResult::Done
        );
        assert_eq!(services.wifi_hold(), None);
        assert_eq!(services.wake_hold(), None);
        assert_eq!(services.scheduled_wake(), None);
    }

    #[test]
    fn the_simulator_exercises_every_path_an_application_will_take() {
        let mut services = DeviceServices::simulated();
        let default = DeviceState::default();
        assert_eq!(
            services.handle(DeviceRequest::ReadBattery),
            DeviceResult::Battery {
                percent: default.battery_percent,
                charging: default.charging,
            }
        );
        assert_eq!(
            services.handle(DeviceRequest::SetFrontlight { percent: 80 }),
            DeviceResult::Frontlight { percent: 80 }
        );
        assert_eq!(
            services.handle(DeviceRequest::ReadFrontlight),
            DeviceResult::Frontlight { percent: 80 }
        );
        // Holds are granted, but with exactly the clamping a device applies, so
        // an application cannot be surprised later.
        assert_eq!(
            services.handle(DeviceRequest::HoldWifi {
                seconds: 24 * 60 * 60
            }),
            DeviceResult::Granted {
                seconds: seconds_of(PowerPolicy::DEFAULT.maximum_wifi_hold),
            }
        );
        assert_eq!(
            services.handle(DeviceRequest::ScheduleWake { seconds: 1 }),
            DeviceResult::Granted {
                seconds: seconds_of(PowerPolicy::DEFAULT.minimum_wake_interval),
            }
        );
    }

    #[test]
    fn a_device_build_that_owns_no_hardware_refuses_every_change() {
        let mut services =
            DeviceServices::new(Declared::all(), PowerPolicy::DEFAULT, Backends::none());
        for request in [
            DeviceRequest::ReadBattery,
            DeviceRequest::HoldWifi { seconds: 60 },
            DeviceRequest::KeepAwake { seconds: 60 },
            DeviceRequest::ScheduleWake { seconds: 3600 },
            DeviceRequest::SetFrontlight { percent: 50 },
            DeviceRequest::ReadFrontlight,
            DeviceRequest::SetWarmth { percent: 50 },
            DeviceRequest::ReadWarmth,
        ] {
            assert_eq!(
                services.handle(request.clone()),
                DeviceResult::Denied(DenyReason::Unsupported),
                "{request:?} must be refused without a backend"
            );
        }
    }

    #[test]
    fn warmth_is_asked_for_under_the_front_light_declaration() {
        for request in [
            DeviceRequest::ReadWarmth,
            DeviceRequest::SetWarmth { percent: 100 },
        ] {
            assert_eq!(
                super::request_capability(&request),
                Some(Capability::FrontlightControl)
            );
            let mut undeclared = DeviceServices::new(
                declared(&[]),
                PowerPolicy::DEFAULT,
                Backends::with([Capability::FrontlightControl]),
            )
            .with_warmth_steps(Some(11));
            assert_eq!(
                undeclared.handle(request),
                DeviceResult::Denied(DenyReason::NotDeclared)
            );
        }
    }

    /// A light whose brightness can be set says nothing about its warmth. A
    /// reader with no mapping has the first and not the second, and has to
    /// be told so and left exactly as it was.
    #[test]
    fn a_light_with_no_modelled_warmth_refuses_it_and_still_sets_its_brightness() {
        let mut services = DeviceServices::new(
            Declared::all(),
            PowerPolicy::DEFAULT,
            Backends::with([Capability::FrontlightControl]),
        );
        assert_eq!(services.warmth_steps(), None);
        let before = services.state().warmth_percent;
        for request in [
            DeviceRequest::ReadWarmth,
            DeviceRequest::SetWarmth { percent: 100 },
        ] {
            assert_eq!(
                services.handle(request),
                DeviceResult::Denied(DenyReason::Unsupported)
            );
        }
        assert_eq!(services.state().warmth_percent, before);
        assert_eq!(
            services.handle(DeviceRequest::SetFrontlight { percent: 80 }),
            DeviceResult::Frontlight { percent: 80 }
        );
        // A count the protocol has no room for is no warmth either.
        for steps in [0, 1, 102, u8::MAX] {
            assert_eq!(
                services
                    .clone()
                    .with_warmth_steps(Some(steps))
                    .warmth_steps(),
                None,
                "{steps}"
            );
        }
    }

    #[test]
    fn the_modelled_warmth_starts_in_the_middle_and_moves_a_setting_at_a_time() {
        let mut services = DeviceServices::simulated();
        let warmth = |percent| DeviceResult::Warmth { percent, steps: 11 };
        assert_eq!(services.handle(DeviceRequest::ReadWarmth), warmth(50));
        for (asked, set) in [(60, 60), (64, 60), (65, 70), (0, 0), (100, 100), (255, 100)] {
            assert_eq!(
                services.handle(DeviceRequest::SetWarmth { percent: asked }),
                warmth(set),
                "{asked}"
            );
            assert_eq!(services.handle(DeviceRequest::ReadWarmth), warmth(set));
            assert_eq!(services.state().warmth_percent, set);
        }
        // Brightness and warmth are two settings of one lamp, and neither
        // moves the other here.
        services.handle(DeviceRequest::SetFrontlight { percent: 100 });
        assert_eq!(services.handle(DeviceRequest::ReadWarmth), warmth(100));
        services.observe_warmth(33);
        assert_eq!(services.handle(DeviceRequest::ReadWarmth), warmth(30));
        assert_eq!(services.state().frontlight_percent, 100);
    }

    #[test]
    fn no_capability_is_supported_by_the_empty_backend_set() {
        for capability in Capability::ALL {
            assert!(
                !Backends::none().supports(capability),
                "{capability} must not be supported without a backend"
            );
        }
    }

    #[test]
    fn the_simulated_system_reports_nothing_busy_at_first_then_moves() {
        let mut services = DeviceServices::simulated();
        let DeviceResult::System(first) = services.handle(DeviceRequest::ReadSystem) else {
            panic!("the simulated reader answers a system read");
        };
        assert!(first.processes.iter().all(|p| p.cpu_permille == 0));
        assert!(!first.core_permille.is_empty());
        let DeviceResult::System(second) = services.handle(DeviceRequest::ReadSystem) else {
            panic!("the simulated reader answers a system read");
        };
        assert!(second.processes.iter().any(|p| p.cpu_permille > 0));
        assert!(second.mem_available_kib <= second.mem_total_kib);
    }

    #[test]
    fn a_system_read_needs_the_declaration_and_a_backend() {
        let mut undeclared = DeviceServices::new(
            declared(&["network"]),
            PowerPolicy::DEFAULT,
            Backends::with(Capability::ALL),
        );
        assert_eq!(
            undeclared.handle(DeviceRequest::ReadSystem),
            DeviceResult::Denied(DenyReason::NotDeclared)
        );
        let mut unbacked = DeviceServices::new(
            declared(&["system-monitor"]),
            PowerPolicy::DEFAULT,
            Backends::none(),
        );
        assert_eq!(
            unbacked.handle(DeviceRequest::ReadSystem),
            DeviceResult::Denied(DenyReason::Unsupported)
        );
    }

    #[test]
    fn a_simulated_low_battery_still_withholds_expensive_capabilities() {
        let mut services = DeviceServices::simulated();
        services.observe_battery(3, false);
        assert_eq!(
            services.handle(DeviceRequest::HoldWifi { seconds: 60 }),
            DeviceResult::Denied(DenyReason::WithheldForBattery)
        );
        assert_eq!(
            services.handle(DeviceRequest::ReadBattery),
            DeviceResult::Battery {
                percent: 3,
                charging: false,
            }
        );
    }
}
