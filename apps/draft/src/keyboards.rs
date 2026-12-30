//! Finding a Bluetooth keyboard and connecting it, without leaving the page
//! behind.
//!
//! It is here, rather than left to the reader's own settings, because a
//! keyboard is what this application is used with, and it sleeps: picking it
//! back up should be two taps from the draft rather than a trip out of it.
//!
//! Keyboards are listed first, under their own heading, and whatever else is
//! nearby comes after under another, so the thing with keys on it is never
//! one name among a room's smart plugs. Headphones are somebody else's
//! business and are not listed at all.

use crate::layout::{Layout, LAYOUTS};
use kobo_sdk::{
    action_id, ActionId, BannerLevel, BluetoothDevice, BluetoothDeviceKind, Context, DenyReason,
    DeviceError, DeviceRequest, DeviceResult, Glyph, Position, Screen, ScreenBuilder, Task, TaskId,
    TaskOutcome,
};

const TOGGLE: &str = "bluetooth";
const RESCAN: &str = "rescan";
pub const EARLIER: &str = "keyboards-earlier";
pub const LATER: &str = "keyboards-later";

/// How long a scan runs before what it found is read.
///
/// Starting a scan answers at once with nothing in it; what the radio finds
/// is collected by the next reading, which also ends the scan. A keyboard in
/// pairing mode takes a few seconds to be heard, so the reading waits.
const LOOK_SECONDS: u32 = 8;

/// What is known of the radio. A reader with no radio and a release that
/// cannot drive the one it has are different answers, and neither is "still
/// checking".
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
enum Radio {
    #[default]
    Unknown,
    Unavailable,
    Unsupported,
    Off,
    On,
}

/// The Bluetooth keyboards screen.
#[derive(Debug, Default)]
pub struct Keyboards {
    radio: Radio,
    devices: Vec<BluetoothDevice>,
    /// The state the switch was tapped towards, until the radio answers.
    switching: Option<bool>,
    /// The device being paired, connected or disconnected, and the words
    /// its row says meanwhile.
    busy: Option<(String, &'static str)>,
    /// A device to connect as soon as its pairing is answered.
    connect_after_pair: Option<String>,
    restart_on_exit: bool,
    trouble: Option<String>,
    page: usize,
    layout_page: Option<usize>,
    /// The wait before a scan's findings are read, while one runs.
    looking: Option<TaskId>,
}

fn device_action(address: &str) -> String {
    format!("keyboard-{address}")
}

impl Keyboards {
    /// Asks the radio how things stand. Called when the screen is opened.
    pub fn open(&mut self, context: &mut Context) {
        self.trouble = None;
        self.page = 0;
        context.device().read_bluetooth();
    }

    /// The name of a keyboard that is connected, if one is.
    #[must_use]
    pub fn connected(&self) -> Option<&str> {
        self.listed()
            .into_iter()
            .find(|device| device.connected)
            .map(|device| device.name.as_str())
    }

    /// Whether `device` goes under Keyboards: it says it is one, or the
    /// reader already uses it.
    fn is_keyboard(device: &BluetoothDevice) -> bool {
        device.kind == BluetoothDeviceKind::Keyboard || device.connected || device.paired
    }

    /// Everything but headphones: keyboards first, connected ones at the
    /// top, then whatever else is nearby.
    fn listed(&self) -> Vec<&BluetoothDevice> {
        let mut devices = self
            .devices
            .iter()
            .filter(|device| device.kind != BluetoothDeviceKind::Audio)
            .collect::<Vec<_>>();
        devices.sort_by_key(|device| {
            (
                !Self::is_keyboard(device),
                !device.connected,
                device.kind != BluetoothDeviceKind::Keyboard,
                !device.paired,
            )
        });
        devices
    }

    /// Starts looking for what is nearby, and reads what was found once the
    /// radio has had time to hear it.
    fn scan(&mut self, context: &mut Context) {
        context.device().scan_bluetooth();
        self.looking = context.spawn(Task::Sleep {
            seconds: LOOK_SECONDS,
        });
    }

    /// Takes the end of the wait a scan started. Returns whether the task
    /// was this screen's.
    pub fn on_task(&mut self, context: &mut Context, task: TaskId, outcome: &TaskOutcome) -> bool {
        if self.looking != Some(task) {
            return false;
        }
        self.looking = None;
        // A wait cancelled by the cover closing is not followed up: the
        // screen asks again when it is opened.
        if matches!(outcome, TaskOutcome::Completed(_)) {
            context.device().read_bluetooth();
        }
        true
    }

    /// Applies a tap on this screen. Returns whether the tap was for it.
    pub fn act(&mut self, context: &mut Context, action: ActionId) -> bool {
        if action == action_id(TOGGLE) {
            let on = !self.switching.unwrap_or(self.radio == Radio::On);
            self.switching = Some(on);
            self.trouble = None;
            context.device().set_bluetooth(on);
            return true;
        }
        if action == action_id(RESCAN) {
            self.trouble = None;
            self.busy = None;
            self.scan(context);
            return true;
        }
        if action == action_id(EARLIER) {
            self.page = self.page.saturating_sub(1);
            return true;
        }
        if action == action_id(LATER) {
            self.page = self.page.saturating_add(1);
            return true;
        }
        let Some(device) = self
            .listed()
            .into_iter()
            .find(|device| action == action_id(&device_action(&device.address)))
            .cloned()
        else {
            return false;
        };
        // One thing at a time. The radio makes one connection attempt at a
        // time and answers a second with a refusal.
        if self.busy.is_some() {
            return true;
        }
        self.trouble = None;
        if device.connected {
            self.busy = Some((device.address.clone(), "Disconnecting…"));
            context.device().disconnect_bluetooth(device.address);
        } else if device.paired {
            self.busy = Some((device.address.clone(), "Connecting…"));
            context.device().connect_bluetooth(device.address);
        } else {
            self.busy = Some((device.address.clone(), "Pairing…"));
            self.connect_after_pair = Some(device.address.clone());
            context.device().pair_bluetooth(device.address);
        }
        true
    }

    /// Takes the radio's answer to `request`. Returns whether it was an
    /// answer about Bluetooth.
    pub fn answered(
        &mut self,
        context: &mut Context,
        request: &DeviceRequest,
        result: DeviceResult,
    ) -> bool {
        if !matches!(
            request,
            DeviceRequest::ReadBluetooth
                | DeviceRequest::SetBluetooth { .. }
                | DeviceRequest::ScanBluetooth
                | DeviceRequest::PairBluetooth { .. }
                | DeviceRequest::ConnectBluetooth { .. }
                | DeviceRequest::DisconnectBluetooth { .. }
        ) {
            return false;
        }
        // Whatever the answer, the switch now shows where the radio is.
        self.switching = None;
        self.busy = None;
        match result {
            DeviceResult::Bluetooth {
                available,
                enabled,
                devices,
                restart_on_exit,
            } => {
                let started_before = self.restart_on_exit;
                // Latched, so a later reading cannot take back a warning
                // the writer has already been shown.
                self.restart_on_exit |= restart_on_exit;
                self.radio = match (available, enabled) {
                    (false, _) => Radio::Unavailable,
                    (true, false) => Radio::Off,
                    (true, true) => Radio::On,
                };
                self.devices = devices;
                match request {
                    DeviceRequest::SetBluetooth { enabled: true } if available && !enabled => {
                        self.trouble = Some(
                            if started_before {
                                "Bluetooth can start once each time the reader is turned on. Restart the reader to use it again."
                            } else {
                                "Bluetooth did not start. Restart the reader, then turn it on again."
                            }
                            .to_owned(),
                        );
                    }
                    // Turned on a moment ago, so look for what is nearby
                    // without being asked.
                    DeviceRequest::SetBluetooth { enabled: true } if enabled => {
                        self.scan(context);
                    }
                    DeviceRequest::PairBluetooth { address } => {
                        if self.connect_after_pair.take().as_ref() == Some(address) {
                            self.busy = Some((address.clone(), "Connecting…"));
                            context.device().connect_bluetooth(address.clone());
                        }
                    }
                    _ => {}
                }
            }
            DeviceResult::Denied(DenyReason::Unsupported)
                if matches!(request, DeviceRequest::ReadBluetooth) =>
            {
                self.radio = Radio::Unsupported;
            }
            DeviceResult::Denied(reason) => {
                self.connect_after_pair = None;
                self.trouble = Some(refusal_words(reason).to_owned());
            }
            DeviceResult::Failed(error) => {
                self.connect_after_pair = None;
                self.trouble = Some(failure_words(error, request).to_owned());
            }
            // Done, with no word on what state things are now in. The
            // reader's radio answers with that state; anything that does
            // not is asked for it.
            _ => {
                self.connect_after_pair = None;
                context.device().read_bluetooth();
            }
        }
        true
    }

    fn rows(&self, measuring: &Context) -> Vec<(String, String, &'static str, Glyph)> {
        self.listed()
            .into_iter()
            .map(|device| {
                let words = if let Some((_, words)) = self
                    .busy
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
                };
                (
                    device_action(&device.address),
                    measuring.clamped_row(&device.name, 1, true),
                    words,
                    if device.connected {
                        Glyph::Check
                    } else {
                        Glyph::Circle
                    },
                )
            })
            .collect()
    }

    fn layout_pages(measuring: &Context) -> Vec<Vec<usize>> {
        let labels = LAYOUTS.iter().map(|l| (l.label, "")).collect::<Vec<_>>();
        measuring.paginate_rows(&labels, true)
    }

    pub fn layout_action(
        &mut self,
        measuring: &Context,
        action: ActionId,
        selected: &mut Layout,
    ) -> bool {
        if action == action_id("keyboard-layout") {
            self.layout_page = Some(
                Self::layout_pages(measuring)
                    .iter()
                    .position(|rows| rows.iter().any(|&i| LAYOUTS[i] == *selected))
                    .unwrap_or(0),
            );
            return true;
        }
        let Some(page) = &mut self.layout_page else {
            return false;
        };
        let last = Self::layout_pages(measuring).len().saturating_sub(1);
        *page = (*page).min(last);
        if action == action_id(LATER) {
            *page = page.saturating_add(1).min(last);
        } else if action == action_id(EARLIER) {
            *page = page.saturating_sub(1);
        } else if action == ActionId::BACK {
            self.layout_page = None;
        } else if let Some(layout) = LAYOUTS
            .iter()
            .find(|l| action == action_id(&format!("layout-{}", l.id)))
        {
            *selected = *layout;
            self.layout_page = None;
        }
        true
    }

    fn layouts(measuring: &Context, selected: Layout, page: usize) -> Screen {
        let pages = Self::layout_pages(measuring);
        let page = page.min(pages.len().saturating_sub(1));
        let mut screen = ScreenBuilder::new("draft-layouts")
            .top_bar("Keyboard layout")
            .owns_back(true)
            .rows(pages.get(page).into_iter().flatten().map(|&i| {
                let layout = LAYOUTS[i];
                let glyph = if selected == layout {
                    Glyph::Check
                } else {
                    Glyph::Circle
                };
                (format!("layout-{}", layout.id), layout.label, "", glyph)
            }));
        if pages.len() > 1 {
            screen = screen.page_turns(EARLIER, LATER).page_position(
                u16::try_from(page + 1).unwrap_or_default(),
                u16::try_from(pages.len()).unwrap_or_default(),
            );
        }
        screen.build()
    }

    fn head(&self, layout: Layout) -> ScreenBuilder {
        let summary = match (self.switching, self.radio) {
            (Some(true), _) => "Turning on. This can take up to a minute.".to_owned(),
            (Some(false), _) => "Turning off…".to_owned(),
            (None, Radio::Unknown) => "Checking…".to_owned(),
            (None, Radio::On) => self.connected().map_or_else(
                || "No keyboard connected".to_owned(),
                |name| format!("Connected to {name}"),
            ),
            (None, Radio::Off) if self.restart_on_exit => {
                "Restart the reader to turn it on again".to_owned()
            }
            _ => "Turn on to find a keyboard".to_owned(),
        };
        let on = self.switching.unwrap_or(self.radio == Radio::On);
        let mut screen = ScreenBuilder::new("draft-keyboards")
            .top_bar("Keyboard")
            .owns_back(true)
            .toggle(TOGGLE, "Bluetooth", summary, on)
            .rows_with_trailing([(
                "keyboard-layout",
                "Keyboard layout",
                "",
                Glyph::Globe,
                layout.label,
            )]);
        if let Some(trouble) = &self.trouble {
            screen = screen.banner(BannerLevel::Error, trouble.clone());
        } else if self.restart_on_exit {
            screen = screen.banner(
                BannerLevel::Info,
                "Bluetooth shares Wi-Fi and starts once per boot. Leaving Cobalt restarts the reader. Drafts are kept.",
            );
        }
        screen
    }

    /// The screen, measured by `measuring` for the way the reader is held.
    #[must_use]
    pub fn screen(&self, measuring: &Context, layout: Layout) -> Screen {
        if let Some(page) = self.layout_page {
            return Self::layouts(measuring, layout, page);
        }
        if matches!(self.radio, Radio::Unavailable | Radio::Unsupported) {
            return ScreenBuilder::new("draft-keyboards")
                .top_bar("Keyboard")
                .owns_back(true)
                .text(if self.radio == Radio::Unavailable {
                    "This reader has no Bluetooth."
                } else {
                    "This version of Cobalt cannot use Bluetooth on this reader."
                })
                .build();
        }
        let mut screen = self.head(layout);
        if self.radio != Radio::On || self.switching.is_some() {
            return screen.build();
        }
        let listed = self.listed();
        let keyboards = listed
            .iter()
            .filter(|device| Self::is_keyboard(device))
            .count();
        let rows = self.rows(measuring);
        let none_yet = if self.looking.is_some() {
            "Looking for keyboards…"
        } else {
            "No keyboards found. Put your keyboard in pairing mode, then rescan."
        };
        if rows.is_empty() {
            return screen
                .text(none_yet)
                .bottom_action(RESCAN, "Rescan")
                .build();
        }
        let measured = rows
            .iter()
            .map(|(_, name, words, _)| (name.as_str(), *words))
            .collect::<Vec<_>>();
        // Measured with both headings, and the line said when no keyboard
        // was found, on every page, so a page that has them all still fits.
        let mut placed = self.head(layout).section("Keyboards");
        if keyboards == 0 {
            placed = placed.text(none_yet);
        }
        let placed = placed.section("Other devices").build();
        let pages = measuring.paginate_rows_under(&measured, true, Position::AtTheFoot, &placed);
        let page = self.page.min(pages.len().saturating_sub(1));
        let shown = pages.get(page).cloned().unwrap_or_default();
        let row = |index: &usize| {
            rows.get(*index)
                .map(|(action, name, words, glyph)| (action.clone(), name.clone(), *words, *glyph))
        };
        let (mine, others): (Vec<usize>, Vec<usize>) =
            shown.iter().partition(|index| **index < keyboards);
        if page == 0 || !mine.is_empty() {
            screen = screen.section("Keyboards");
            if keyboards == 0 {
                screen = screen.text(none_yet);
            }
            screen = screen.rows(mine.iter().filter_map(row));
        }
        if !others.is_empty() {
            screen = screen
                .section("Other devices")
                .rows(others.iter().filter_map(row));
        }
        if pages.len() > 1 {
            screen = screen.page_turns(EARLIER, LATER).page_position(
                u16::try_from(page + 1).unwrap_or(u16::MAX),
                u16::try_from(pages.len()).unwrap_or(u16::MAX),
            );
        }
        screen.bottom_action(RESCAN, "Rescan").build()
    }
}

/// What a refused request means to the person holding the reader.
const fn refusal_words(reason: DenyReason) -> &'static str {
    match reason {
        DenyReason::NotDeclared | DenyReason::PolicyRejected => {
            "Cobalt did not allow Draft to do that."
        }
        DenyReason::WithheldForBattery => {
            "The battery is too low for that. Charge the reader, then try again."
        }
        DenyReason::Unsupported => "This version of Cobalt cannot do that on this reader.",
        DenyReason::Busy => "Something else is using that right now. Try again in a moment.",
    }
}

/// What a failed request means to the person holding the reader.
const fn failure_words(error: DeviceError, request: &DeviceRequest) -> &'static str {
    match (error, request) {
        (DeviceError::Unreachable, DeviceRequest::SetBluetooth { enabled: true }) => {
            "Bluetooth has not been used since the reader was turned on. Turn it on once from the reader's own home screen, then come back."
        }
        (DeviceError::NotFound | DeviceError::Unreachable, _) => {
            "That keyboard was not found. Wake it or put it in pairing mode, then try again."
        }
        (DeviceError::Authentication, _) => {
            "The pairing was not accepted. Put the keyboard in pairing mode, then try again."
        }
        (DeviceError::TimedOut, _) => {
            "The keyboard did not answer. Wake it, then try again."
        }
        _ => "The reader could not finish that. Try again.",
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use kobo_sdk::Command;

    fn device(
        name: &str,
        kind: BluetoothDeviceKind,
        paired: bool,
        connected: bool,
    ) -> BluetoothDevice {
        BluetoothDevice {
            address: format!("AA:BB:CC:00:00:{:02X}", name.len()),
            name: name.to_owned(),
            kind,
            paired,
            connected,
        }
    }

    fn radio(devices: Vec<BluetoothDevice>) -> DeviceResult {
        DeviceResult::Bluetooth {
            available: true,
            enabled: true,
            devices,
            restart_on_exit: false,
        }
    }

    fn requests(context: &mut Context) -> Vec<DeviceRequest> {
        context
            .take_commands()
            .into_iter()
            .filter_map(|command| match command {
                Command::Device(request) => Some(request),
                _ => None,
            })
            .collect()
    }

    fn words(screen: &Screen) -> String {
        format!("{screen:?}")
    }

    #[test]
    fn headphones_are_not_offered_as_something_to_type_on() {
        let mut keyboards = Keyboards::default();
        let mut context = Context::default();
        keyboards.answered(
            &mut context,
            &DeviceRequest::ScanBluetooth,
            radio(vec![
                device("Headphones", BluetoothDeviceKind::Audio, true, true),
                device("Unnamed thing", BluetoothDeviceKind::Other, false, false),
                device(
                    "Travel Keyboard",
                    BluetoothDeviceKind::Keyboard,
                    false,
                    false,
                ),
            ]),
        );
        let screen = words(&keyboards.screen(&Context::default(), crate::layout::US));
        assert!(!screen.contains("Headphones"), "{screen}");
        let keyboard = screen
            .find("Travel Keyboard")
            .expect("the keyboard is listed");
        let other = screen
            .find("Unnamed thing")
            .expect("an unknown device is listed");
        assert!(keyboard < other, "the keyboard is listed first");
        assert_eq!(keyboards.connected(), None);
    }

    #[test]
    fn tapping_a_new_keyboard_pairs_it_and_then_connects_it() {
        let mut keyboards = Keyboards::default();
        let mut context = Context::default();
        let found = device(
            "Travel Keyboard",
            BluetoothDeviceKind::Keyboard,
            false,
            false,
        );
        let address = found.address.clone();
        keyboards.answered(
            &mut context,
            &DeviceRequest::ScanBluetooth,
            radio(vec![found.clone()]),
        );
        assert!(keyboards.act(&mut context, action_id(&device_action(&address))));
        assert_eq!(
            requests(&mut context),
            [DeviceRequest::PairBluetooth {
                address: address.clone()
            }]
        );
        assert!(
            words(&keyboards.screen(&Context::default(), crate::layout::US)).contains("Pairing…")
        );
        // A second tap while the radio is busy asks for nothing more.
        assert!(keyboards.act(&mut context, action_id(&device_action(&address))));
        assert!(requests(&mut context).is_empty());

        let paired = BluetoothDevice {
            paired: true,
            ..found.clone()
        };
        keyboards.answered(
            &mut context,
            &DeviceRequest::PairBluetooth {
                address: address.clone(),
            },
            radio(vec![paired.clone()]),
        );
        assert_eq!(
            requests(&mut context),
            [DeviceRequest::ConnectBluetooth {
                address: address.clone()
            }]
        );
        assert!(
            words(&keyboards.screen(&Context::default(), crate::layout::US))
                .contains("Connecting…")
        );

        keyboards.answered(
            &mut context,
            &DeviceRequest::ConnectBluetooth { address },
            radio(vec![BluetoothDevice {
                connected: true,
                ..paired
            }]),
        );
        assert_eq!(keyboards.connected(), Some("Travel Keyboard"));
        let screen = words(&keyboards.screen(&Context::default(), crate::layout::US));
        assert!(screen.contains("Connected to Travel Keyboard"), "{screen}");
        assert!(screen.contains("Tap to disconnect"), "{screen}");
    }

    #[test]
    fn turning_bluetooth_on_looks_for_keyboards_without_being_asked() {
        let mut keyboards = Keyboards::default();
        let mut context = Context::default();
        keyboards.open(&mut context);
        assert_eq!(requests(&mut context), [DeviceRequest::ReadBluetooth]);
        keyboards.answered(
            &mut context,
            &DeviceRequest::ReadBluetooth,
            DeviceResult::Bluetooth {
                available: true,
                enabled: false,
                devices: Vec::new(),
                restart_on_exit: false,
            },
        );
        assert!(
            words(&keyboards.screen(&Context::default(), crate::layout::US))
                .contains("Turn on to find a keyboard")
        );
        assert!(keyboards.act(&mut context, action_id(TOGGLE)));
        assert_eq!(
            requests(&mut context),
            [DeviceRequest::SetBluetooth { enabled: true }]
        );
        assert!(
            words(&keyboards.screen(&Context::default(), crate::layout::US)).contains("Turning on")
        );
        keyboards.answered(
            &mut context,
            &DeviceRequest::SetBluetooth { enabled: true },
            radio(Vec::new()),
        );
        assert_eq!(requests(&mut context), [DeviceRequest::ScanBluetooth]);
        // While the scan listens the screen says so, rather than that
        // nothing was found before anything could have been.
        assert!(
            words(&keyboards.screen(&Context::default(), crate::layout::US))
                .contains("Looking for keyboards")
        );
    }

    #[test]
    fn a_radio_that_will_not_start_says_what_to_do_about_it() {
        let mut keyboards = Keyboards::default();
        let mut context = Context::default();
        keyboards.answered(
            &mut context,
            &DeviceRequest::SetBluetooth { enabled: true },
            DeviceResult::Failed(DeviceError::Unreachable),
        );
        let screen = words(&keyboards.screen(&Context::default(), crate::layout::US));
        assert!(
            screen.contains("Turn it on once from the reader's own home screen"),
            "{screen}"
        );

        keyboards.answered(
            &mut context,
            &DeviceRequest::SetBluetooth { enabled: true },
            DeviceResult::Bluetooth {
                available: true,
                enabled: false,
                devices: Vec::new(),
                restart_on_exit: true,
            },
        );
        let screen = words(&keyboards.screen(&Context::default(), crate::layout::US));
        assert!(screen.contains("Bluetooth did not start"), "{screen}");
    }

    #[test]
    fn a_reader_without_bluetooth_and_a_release_that_cannot_use_it_say_so_apart() {
        let mut keyboards = Keyboards::default();
        let mut context = Context::default();
        keyboards.answered(
            &mut context,
            &DeviceRequest::ReadBluetooth,
            DeviceResult::Bluetooth {
                available: false,
                enabled: false,
                devices: Vec::new(),
                restart_on_exit: false,
            },
        );
        assert!(
            words(&keyboards.screen(&Context::default(), crate::layout::US))
                .contains("no Bluetooth")
        );
        keyboards.answered(
            &mut context,
            &DeviceRequest::ReadBluetooth,
            DeviceResult::Denied(DenyReason::Unsupported),
        );
        assert!(
            words(&keyboards.screen(&Context::default(), crate::layout::US))
                .contains("cannot use Bluetooth")
        );
        // An answer about something else is not this screen's.
        assert!(!keyboards.answered(
            &mut context,
            &DeviceRequest::ReadBattery,
            DeviceResult::Denied(DenyReason::Busy),
        ));
    }

    #[test]
    fn a_keyboard_that_does_not_answer_leaves_its_row_ready_to_try_again() {
        let mut keyboards = Keyboards::default();
        let mut context = Context::default();
        let asleep = device(
            "Travel Keyboard",
            BluetoothDeviceKind::Keyboard,
            true,
            false,
        );
        let address = asleep.address.clone();
        keyboards.answered(
            &mut context,
            &DeviceRequest::ScanBluetooth,
            radio(vec![asleep]),
        );
        keyboards.act(&mut context, action_id(&device_action(&address)));
        requests(&mut context);
        keyboards.answered(
            &mut context,
            &DeviceRequest::ConnectBluetooth {
                address: address.clone(),
            },
            DeviceResult::Failed(DeviceError::TimedOut),
        );
        let screen = words(&keyboards.screen(&Context::default(), crate::layout::US));
        assert!(screen.contains("did not answer"), "{screen}");
        assert!(screen.contains("Tap to connect"), "{screen}");
        assert!(keyboards.act(&mut context, action_id(&device_action(&address))));
        assert_eq!(
            requests(&mut context),
            [DeviceRequest::ConnectBluetooth { address }]
        );
    }

    /// A scan answers at once with nothing in it. What it heard is read a
    /// few seconds later, or a keyboard in pairing mode is never listed.
    #[test]
    fn a_scan_reads_what_it_heard_once_the_radio_has_listened() {
        let mut keyboards = Keyboards::default();
        let mut context = Context::default();
        keyboards.answered(
            &mut context,
            &DeviceRequest::ReadBluetooth,
            radio(Vec::new()),
        );
        let _ = context.take_commands();
        assert!(keyboards.act(&mut context, action_id(RESCAN)));
        let commands = context.take_commands();
        assert!(commands
            .iter()
            .any(|command| matches!(command, Command::Device(DeviceRequest::ScanBluetooth))));
        let task = commands
            .iter()
            .find_map(|command| match command {
                Command::Spawn {
                    task,
                    work: Task::Sleep { seconds },
                } if *seconds == LOOK_SECONDS => Some(*task),
                _ => None,
            })
            .expect("a wait before reading");
        assert!(
            words(&keyboards.screen(&Context::default(), crate::layout::US))
                .contains("Looking for keyboards")
        );
        keyboards.answered(
            &mut context,
            &DeviceRequest::ScanBluetooth,
            radio(Vec::new()),
        );
        assert!(keyboards.on_task(&mut context, task, &TaskOutcome::Completed(Vec::new())));
        assert_eq!(requests(&mut context), [DeviceRequest::ReadBluetooth]);
        keyboards.answered(
            &mut context,
            &DeviceRequest::ReadBluetooth,
            radio(vec![device(
                "Magic Keyboard",
                BluetoothDeviceKind::Keyboard,
                false,
                false,
            )]),
        );
        assert!(
            words(&keyboards.screen(&Context::default(), crate::layout::US))
                .contains("Magic Keyboard")
        );
        assert!(!keyboards.on_task(&mut context, task, &TaskOutcome::Completed(Vec::new())));
    }

    /// Keyboards come first under their own heading, and the room's plugs,
    /// fans and computers after them under another, so a fan is never
    /// offered as a keyboard.
    #[test]
    fn keyboards_and_other_devices_are_listed_under_headings_of_their_own() {
        let mut keyboards = Keyboards::default();
        let mut context = Context::default();
        let room = vec![
            device("Smart plug", BluetoothDeviceKind::Other, false, false),
            device("Laptop", BluetoothDeviceKind::Other, false, false),
            device(
                "Magic Keyboard",
                BluetoothDeviceKind::Keyboard,
                false,
                false,
            ),
        ];
        keyboards.answered(&mut context, &DeviceRequest::ReadBluetooth, radio(room));
        let screen = words(&keyboards.screen(&Context::default(), crate::layout::US));
        let at = |text: &str| {
            screen
                .find(text)
                .unwrap_or_else(|| panic!("{text}: {screen}"))
        };
        assert!(at("Keyboards") < at("Magic Keyboard"));
        assert!(at("Magic Keyboard") < at("Other devices"));
        assert!(at("Other devices") < at("Smart plug"));
        assert!(at("Other devices") < at("Laptop"));

        keyboards.answered(
            &mut context,
            &DeviceRequest::ReadBluetooth,
            radio(vec![device(
                "Smart plug",
                BluetoothDeviceKind::Other,
                false,
                false,
            )]),
        );
        let screen = words(&keyboards.screen(&Context::default(), crate::layout::US));
        let at = |text: &str| {
            screen
                .find(text)
                .unwrap_or_else(|| panic!("{text}: {screen}"))
        };
        assert!(at("Keyboards") < at("No keyboards found"));
        assert!(at("No keyboards found") < at("Other devices"));
        assert!(at("Other devices") < at("Smart plug"));
    }
}
