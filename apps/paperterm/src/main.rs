//! The device half of Paperterm. It renders host rows but never owns a shell.
mod onboarding;
mod pairing;

use kobo_sdk::keyboard::{Keyboard, Layer, Pressed};
use kobo_sdk::terminal::{bytes_for_key, TerminalKeys, Typed};
use kobo_sdk::{
    action_id, ActionId, BannerLevel, Caret, Context, DisplayMetrics, Glyph, KeyPress, KoboApp,
    LandscapeTurn, Orientation, Screen, ScreenBuilder, StoreResult, Task, TaskError, TaskId,
    TaskOutcome, TerminalColour, TerminalLook, TerminalRun, TerminalStyle, TextScale,
};
use std::collections::VecDeque;
use std::process::ExitCode;

/// One host request may wait this long before returning an unchanged screen.
const LONGEST_POLL_SECONDS: u32 = 25;
/// Failed radio requests rest before trying again, with one request in flight.
const FAILURE_SLEEP_SECONDS: u32 = 5;
/// Bounded enough that a malformed host cannot fill the app task channel,
/// and roomy enough for a full screen of styled runs: a program that colours
/// every other cell sends one run per cell.
const MAX_REPLY_BYTES: u32 = 256 * 1024;
const MAX_KEY_BYTES: usize = 64;
const PAIRING: &str = "pairing";
/// Every host the paired computer answers at, saved beside [`PAIRING`] so a
/// Paperterm older than this one reads that record as it always did.
const HOSTS: &str = kobo_dial::HOSTS_KEY;
const REPAIR: &str = "repair";
const PAIRING_MENU: &str = "pairing-menu";
const RETRY_PAIRING: &str = "retry-pairing";
const RETRY_LOAD: &str = "retry-pairing-load";
const TOGGLE_KEYBOARD: &str = "toggle-keyboard";
/// Where upright or sideways, and light or dark, are kept between sessions.
const TURN_KEY: &str = "turn";
/// The menu entry that opens the choice of look.
const LOOK: &str = "terminal-look";
/// The choice of look, one action per look, wire value appended.
const LOOK_CHOICE: &str = "terminal-look-";
const TURN: &str = "turn";
const OTHER_WAY: &str = "turn-other-way";
/// The terminal's own menu, behind the dots in its top bar.
const MORE: &str = "more";
/// The menu entry that opens the type size stepper.
const TEXT_SIZE: &str = "terminal-text-size";
/// A step of the type size stepper, the size's wire value appended.
const SIZE_CHOICE: &str = "terminal-size-";
/// How many columns a sideways terminal is set to by default, on every
/// reader: the width most programs are laid out for, and the one a sideways
/// panel at its smallest type runs well past, which leaves the letters
/// smaller than they need to be.
const SIDEWAYS_COLUMNS: u16 = 80;
const OFF_AIR: &str = "Connection lost. Reconnecting.";
/// Said instead of [`OFF_AIR`] until the computer has answered once: nothing
/// was lost, and the usual reason is that no session is being shared yet.
const NOT_YET: &str = "Not connected yet. On your computer, run kobo stream terminal. After a first pairing, reopen Cobalt once.";
/// Said instead of [`NOT_YET`] for a pairing saved on an earlier run. The
/// computer confirmed it then, so the first-pairing advice to reopen Cobalt
/// would send the owner round a step they have already taken.
const NOT_ANSWERING: &str =
    "Your computer is not answering. On it, run kobo stream terminal and leave it open.";
/// The computer answered and turned the code away. Never put down to the
/// network or the address, which are both fine when this is what happened.
const CODE_REFUSED: &str = "Your computer did not accept this pairing code. Run kobo stream init on it, or choose Pairing to enter the code again.";
const READER_OFFLINE: &str = "This Kobo is not on Wi-Fi. Join a network in Cobalt Settings.";
const PAIRING_REFUSED: &str =
    "Something other than Paperterm answered at this address. Check the address kobo stream init printed.";
const INPUT_REFUSED: &str =
    "Your computer refused the input. Check the terminal before continuing.";
const INPUT_UNCERTAIN: &str = "Input may have reached your computer. Queued keys were discarded. Check the terminal before continuing.";
const INPUT_BUSY: &str = "Typing paused because your computer is not keeping up. Queued keys were discarded. Check the terminal before continuing.";
const MAX_QUEUED_KEY_BYTES: usize = 256;
const RESUME_INPUT: &str = "resume-input";
const KB_SHIFT: &str = "kb.shift";
const KB_LAYER: &str = "kb.layer";
const KB_SPACE: &str = "kb.space";
const KB_BACKSPACE: &str = "kb.backspace";
const KB_ENTER: &str = "kb.enter";
const CONTROL_COLUMNS: u8 = 6;
const CONTROL_KEYS: [(&str, &str, &[u8]); 9] = [
    ("key-up", "↑", b"\x1b[A"),
    ("key-down", "↓", b"\x1b[B"),
    ("key-left", "←", b"\x1b[D"),
    ("key-right", "→", b"\x1b[C"),
    ("key-enter", "Enter", b"\r"),
    ("key-esc", "Esc", b"\x1b"),
    ("key-y", "y", b"y"),
    ("key-n", "n", b"n"),
    ("key-ctrl-c", "Ctrl-C", b"\x03"),
];

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum View {
    Opening,
    LoadFailed,
    PairingMenu,
    Welcome,
    Setup,
    Trust,
    Start,
    Preview,
    Address,
    Code,
    Watching,
    Ended,
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Input {
    None,
    Controls,
    Full,
}
impl Input {
    fn label(self) -> &'static str {
        match self {
            Self::None => "Read only",
            Self::Controls => "Controls",
            Self::Full => "Keyboard",
        }
    }
    fn from_wire(text: &str) -> Self {
        match text {
            "controls" => Self::Controls,
            "full" => Self::Full,
            _ => Self::None,
        }
    }
}

/// Whether the current pairing has reached a session yet.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Reached {
    Never,
    /// Confirmed on an earlier run and saved, but not reached on this one.
    Saved,
    Before,
}

/// How a lease request was handed to the runtime.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum LeaseSent {
    /// With the runtime's own second attempt, as every request is when
    /// there is nowhere else to go.
    WithRetry,
    /// Once, because another host was waiting behind this one.
    Once,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum PairingRead {
    Pending,
    Available,
    Failed,
    Temporary,
}

#[allow(
    clippy::struct_excessive_bools,
    reason = "independent facts about the screen, the pairing and the reader's turn, each either so or not"
)]
struct Paperterm {
    view: View,
    keyboard: Keyboard,
    /// The host this pairing was made with: the one the owner typed, or the
    /// first one the computer wrote.
    address: String,
    /// Every host the paired computer answers at, the one to dial now first.
    hosts: kobo_dial::Hosts,
    /// The hosts record as the store last gave it, kept until the pairing it
    /// belongs beside has been read.
    hosts_record: Option<Vec<u8>>,
    /// How the lease in flight was handed to the runtime.
    lease_sent: LeaseSent,
    code: String,
    rows: Vec<String>,
    /// Each row's styled runs, beside [`Self::rows`] and as long.
    styles: Vec<Vec<TerminalRun>>,
    cursor: Option<Caret>,
    input: Input,
    keyboard_open: bool,
    viewport: (u16, u16),
    session: Option<u64>,
    sequence: u64,
    pairing_generation: u64,
    grid_generation: u64,
    lease: Option<u64>,
    lease_task: Option<TaskId>,
    lease_pairing_generation: u64,
    hello: Option<TaskId>,
    hello_grid: Option<(u16, u16)>,
    hello_pairing_generation: u64,
    hello_grid_generation: u64,
    poll: Option<TaskId>,
    poll_pairing_generation: u64,
    poll_grid_generation: u64,
    nap: Option<TaskId>,
    nap_pairing_generation: u64,
    send: Option<TaskId>,
    send_pairing_generation: u64,
    send_session: Option<u64>,
    send_queue: VecDeque<Vec<u8>>,
    keys: TerminalKeys,
    input_notice: Option<String>,
    form_error: Option<&'static str>,
    pairing_read: PairingRead,
    pairing_writing: Option<String>,
    pairing_wanted: Option<String>,
    pairing_saved: Option<String>,
    pairing_save_failed: bool,
    pairing_to_verify: bool,
    menu_return: View,
    failure: Option<String>,
    /// Whether this pairing has ever reached a session. Until it has, a
    /// failure is "not connected yet" rather than "connection lost".
    reached: Reached,
    /// Whether the reader is on its side, as for a keyboard on the table in
    /// front of it, the way a laptop's screen stands behind its keys.
    sideways: bool,
    /// Whether a sideways page lies the other way from the quarter turn
    /// clockwise it is given by default, for a stand or case that holds the
    /// reader on its other side.
    other_side: bool,
    /// How the reader says it is held, on a reader that can tell.
    held: Option<Orientation>,
    /// A change to upright or sideways not yet saved, because the pairing
    /// was being saved and the store's answers do not say which key a
    /// refusal was for.
    turn_unsaved: bool,
    /// Whether the menu behind the dots is open.
    more_open: bool,
    /// What the terminal is drawn on. Dark unless the owner asks: a terminal
    /// is read the way a computer draws one.
    look: TerminalLook,
    /// Whether the reader's panel shows colour, so sand and bottle green are
    /// worth offering.
    colour: bool,
    /// Whether the menu is showing the looks rather than its own entries.
    choosing_look: bool,
    /// The type size the owner chose for an upright terminal. None keeps the
    /// reader's own text size, which is what every screen is set in.
    upright_scale: Option<TextScale>,
    /// The type size the owner chose for a sideways terminal. None sets the
    /// size that gives [`SIDEWAYS_COLUMNS`] on this reader's panel.
    sideways_scale: Option<TextScale>,
    /// The type size in force, settled from the two above, the way the page
    /// lies and the reader's own size whenever one of them changes. Kept
    /// rather than worked out at drawing time because working it out needs
    /// the panel, and the screen is built without it.
    scale: TextScale,
    /// How many columns the terminal has at [`Self::scale`], said beside it.
    columns: u16,
    /// Whether the type size stepper is open over the terminal.
    sizing: bool,
}

/// How a look is kept in the store.
const fn look_name(look: TerminalLook) -> &'static str {
    match look {
        TerminalLook::Paper => "paper",
        TerminalLook::Dark => "dark",
        TerminalLook::Sand => "sand",
        TerminalLook::Green => "green",
    }
}
fn look_named(name: &str) -> Option<TerminalLook> {
    TerminalLook::ALL
        .into_iter()
        .find(|look| look_name(*look) == name)
}
fn look_action(look: TerminalLook) -> String {
    format!("{LOOK_CHOICE}{}", look_name(look))
}
/// A row's styled runs as the computer sends them: start, length, the two
/// colours and the flags. A run that does not read as one is left out, so a
/// computer that sends something new costs a colour, never the row.
fn parse_runs(runs: &[kobo_json::Value]) -> Vec<TerminalRun> {
    runs.iter()
        .take(kobo_sdk::MAX_TERMINAL_COLUMNS)
        .filter_map(|run| {
            let run = run.as_array()?;
            let number = |index: usize| run.get(index).and_then(kobo_json::Value::as_i64);
            Some(TerminalRun {
                start: u16::try_from(number(0)?).ok()?,
                length: u16::try_from(number(1)?).ok()?,
                style: TerminalStyle {
                    foreground: wire_colour(number(2)?)?,
                    background: wire_colour(number(3)?)?,
                    flags: u8::try_from(number(4)?).ok()? & TerminalStyle::ALL_FLAGS,
                },
            })
        })
        .collect()
}

/// A colour as the computer numbers it: -1 for the terminal's own, 0 to 255
/// for a numbered one, 256 plus the 24-bit value for one given by channels.
fn wire_colour(value: i64) -> Option<TerminalColour> {
    match value {
        -1 => Some(TerminalColour::Default),
        0..=255 => Some(TerminalColour::Indexed(u8::try_from(value).ok()?)),
        256..=0x0100_00FF => {
            let rgb = value - 256;
            Some(TerminalColour::Rgb([
                u8::try_from((rgb >> 16) & 0xFF).ok()?,
                u8::try_from((rgb >> 8) & 0xFF).ok()?,
                u8::try_from(rgb & 0xFF).ok()?,
            ]))
        }
        _ => None,
    }
}

fn size_action(scale: TextScale) -> String {
    format!("{SIZE_CHOICE}{}", scale.wire_value())
}
const fn look_action_static(look: TerminalLook) -> &'static str {
    match look {
        TerminalLook::Paper => "terminal-look-paper",
        TerminalLook::Dark => "terminal-look-dark",
        TerminalLook::Sand => "terminal-look-sand",
        TerminalLook::Green => "terminal-look-green",
    }
}
/// The look's name in the menu, marked when it is the one in use.
const fn look_label(look: TerminalLook, current: bool) -> &'static str {
    match (look, current) {
        (TerminalLook::Paper, false) => "Paper",
        (TerminalLook::Paper, true) => "Paper (current)",
        (TerminalLook::Dark, false) => "Dark",
        (TerminalLook::Dark, true) => "Dark (current)",
        (TerminalLook::Sand, false) => "Sand",
        (TerminalLook::Sand, true) => "Sand (current)",
        (TerminalLook::Green, false) => "Bottle green",
        (TerminalLook::Green, true) => "Bottle green (current)",
    }
}

impl Default for Paperterm {
    fn default() -> Self {
        Self {
            view: View::Opening,
            keyboard: Keyboard::new(),
            address: String::new(),
            hosts: kobo_dial::Hosts::default(),
            hosts_record: None,
            lease_sent: LeaseSent::WithRetry,
            code: String::new(),
            rows: Vec::new(),
            styles: Vec::new(),
            cursor: None,
            input: Input::None,
            keyboard_open: false,
            viewport: (0, 0),
            session: None,
            sequence: 0,
            pairing_generation: 0,
            grid_generation: 0,
            lease: None,
            lease_task: None,
            lease_pairing_generation: 0,
            hello: None,
            hello_grid: None,
            hello_pairing_generation: 0,
            hello_grid_generation: 0,
            poll: None,
            poll_pairing_generation: 0,
            poll_grid_generation: 0,
            nap: None,
            nap_pairing_generation: 0,
            send: None,
            send_pairing_generation: 0,
            send_session: None,
            send_queue: VecDeque::new(),
            keys: TerminalKeys::new(),
            input_notice: None,
            form_error: None,
            pairing_read: PairingRead::Pending,
            pairing_writing: None,
            pairing_wanted: None,
            pairing_saved: None,
            pairing_save_failed: false,
            pairing_to_verify: false,
            menu_return: View::Watching,
            failure: None,
            reached: Reached::Never,
            sideways: false,
            other_side: false,
            look: TerminalLook::Dark,
            colour: false,
            choosing_look: false,
            upright_scale: None,
            sideways_scale: None,
            scale: TextScale::Default,
            columns: 0,
            sizing: false,
            held: None,
            turn_unsaved: false,
            more_open: false,
        }
    }
}

impl Paperterm {
    fn onboarding_action(&mut self, context: &mut Context, action: ActionId) -> bool {
        if matches!(self.view, View::Address | View::Code) && action == action_id("setup") {
            if self.view == View::Address {
                self.address = self.keyboard.text().to_owned();
            } else {
                self.code = self.keyboard.text().to_owned();
            }
            self.form_error = None;
            self.view = View::Setup;
            self.show(context);
            return true;
        }
        if self.view == View::Code && action == action_id("edit-address") {
            self.code = self.keyboard.text().to_owned();
            self.keyboard = Keyboard::with_text(&self.address);
            self.form_error = None;
            self.view = View::Address;
            self.show(context);
            return true;
        }
        if matches!(
            self.view,
            View::Welcome | View::Setup | View::Trust | View::Start | View::Preview
        ) {
            let next = if action == ActionId::BACK {
                self.back_to()
            } else if action == action_id("trust") {
                Some(View::Trust)
            } else if action == action_id("start") {
                Some(View::Start)
            } else if action == action_id("setup") {
                Some(View::Setup)
            } else if action == action_id("preview") {
                Some(View::Preview)
            } else if action == action_id("welcome") {
                Some(View::Welcome)
            } else if action == action_id("enter-address") {
                Some(View::Address)
            } else {
                None
            };
            if let Some(view) = next {
                self.form_error = None;
                if view == View::Address {
                    self.keyboard = Keyboard::with_text(&self.address);
                }
                self.view = view;
                self.show(context);
            }
            return true;
        }
        false
    }
    const fn orientation(&self) -> Orientation {
        if self.sideways {
            Orientation::Landscape
        } else {
            Orientation::Portrait
        }
    }
    const fn sideways_turn(&self) -> LandscapeTurn {
        if self.other_side {
            LandscapeTurn::CounterClockwise
        } else {
            LandscapeTurn::Clockwise
        }
    }
    /// Upright or sideways, and which way, as the store keeps it, with the
    /// look and the two type sizes after. A Paperterm from before the sizes
    /// reads the first three lines and stops, so the record stays one key.
    fn turn_record(&self) -> Vec<u8> {
        let way = if self.sideways { "sideways" } else { "upright" };
        let side = if self.other_side { "other" } else { "usual" };
        let look = look_name(self.look);
        let chosen = |scale: Option<TextScale>| {
            scale.map_or_else(
                || "default".to_owned(),
                |scale| scale.wire_value().to_string(),
            )
        };
        format!(
            "{way}\n{side}\n{look}\n{}\n{}",
            chosen(self.upright_scale),
            chosen(self.sideways_scale)
        )
        .into_bytes()
    }
    /// A record that cannot be read leaves the reader upright, which is
    /// where every reader starts.
    fn restore_turn(&mut self, value: Option<&[u8]>) {
        let text = value
            .and_then(|bytes| std::str::from_utf8(bytes).ok())
            .unwrap_or("");
        let mut lines = text.lines();
        self.sideways = lines.next() == Some("sideways");
        self.other_side = lines.next() == Some("other");
        self.look = lines
            .next()
            .and_then(look_named)
            .unwrap_or(TerminalLook::Dark);
        let mut size = || {
            lines
                .next()
                .and_then(|line| line.parse::<u8>().ok())
                .and_then(TextScale::from_wire)
        };
        self.upright_scale = size();
        self.sideways_scale = size();
    }
    /// The panel as the terminal is measured on it: the way it lies. The
    /// interface size stays the owner's; the terminal's own size rides on the
    /// screen, so the bar is measured at the size the reader draws it.
    fn page_metrics(&self, context: &Context) -> DisplayMetrics {
        context.metrics().oriented(self.orientation())
    }
    /// Works out the type size in force and the columns it gives, after the
    /// page has turned, the owner has chosen, or the choices were read back.
    fn settle_scale(&mut self, context: &Context) {
        let page = context.metrics().oriented(self.orientation());
        self.scale = if self.sideways {
            self.sideways_scale
                .unwrap_or_else(|| Self::sideways_default(&page))
        } else {
            self.upright_scale.unwrap_or(page.text_scale)
        };
        self.columns = Self::columns_at(&page, self.scale);
    }
    fn columns_at(page: &DisplayMetrics, scale: TextScale) -> u16 {
        Self::grid_at(Input::None, false, page, scale).0
    }
    /// The largest type that still gives [`SIDEWAYS_COLUMNS`] across this
    /// panel held sideways, or the smallest there is on a panel too narrow
    /// for that many at any size.
    fn sideways_default(page: &DisplayMetrics) -> TextScale {
        TextScale::STEPS
            .into_iter()
            .rev()
            .find(|scale| Self::columns_at(page, *scale) >= SIDEWAYS_COLUMNS)
            .unwrap_or(TextScale::STEPS[0])
    }
    /// Sets the type size for the way the page lies now, remembers it, and
    /// gives the computer the grid it makes.
    fn choose_scale(&mut self, context: &mut Context, scale: TextScale) {
        if self.sideways {
            self.sideways_scale = Some(scale);
        } else {
            self.upright_scale = Some(scale);
        }
        self.settle_scale(context);
        self.save_turn(context);
        self.regrid(context);
    }
    fn save_turn(&mut self, context: &mut Context) {
        if self.pairing_writing.is_some() {
            self.turn_unsaved = true;
            return;
        }
        self.turn_unsaved = false;
        context.store().save(TURN_KEY, self.turn_record());
    }
    /// Asks the runtime for the page the way it is now meant to lie. A
    /// reader that says how it is held lies the page by that, so the side is
    /// only sent for one that cannot tell.
    fn lie_page(&self, context: &mut Context) {
        if self.sideways && self.held.is_none() && self.other_side {
            context.turn_sideways(self.sideways_turn());
        }
        context.set_orientation(self.orientation());
    }
    /// Sets the reader upright or on its side, remembers it, and gives the
    /// computer the grid of the page it now has.
    fn turn_to(&mut self, context: &mut Context, sideways: bool) {
        self.sideways = sideways;
        self.settle_scale(context);
        self.lie_page(context);
        self.save_turn(context);
        self.regrid(context);
    }
    fn turn_other_way(&mut self, context: &mut Context) {
        self.other_side = !self.other_side;
        context.turn_sideways(self.sideways_turn());
        context.set_orientation(self.orientation());
        self.save_turn(context);
        self.regrid(context);
    }
    /// A page of another shape is a grid of another size, and the computer
    /// draws for the grid it was given, so a terminal that is connected or
    /// connecting asks again.
    fn regrid(&mut self, context: &mut Context) {
        if self.view == View::Watching && self.lease.is_some() {
            self.renegotiate(context);
        }
    }
    /// The switches that turn the page by hand: upright or sideways, and
    /// once sideways, the other way round. None on a reader that says how it
    /// is held, which turns the page by being turned.
    fn turn_items(&self) -> Vec<(&'static str, &'static str)> {
        match (self.held, self.sideways) {
            (Some(_), _) => Vec::new(),
            (None, false) => vec![(TURN, "Turn sideways")],
            (None, true) => vec![(TURN, "Turn upright"), (OTHER_WAY, "Turn the other way")],
        }
    }
    /// Opens and closes the menu behind the dots, and does what its turns
    /// say. Pairing is left to the Pairing screen's own handling.
    fn more_action(&mut self, context: &mut Context, action: ActionId) -> bool {
        if !matches!(self.view, View::Watching | View::Ended) {
            return false;
        }
        if self.sizing && (action == action_id(MORE) || action == ActionId::BACK) {
            // The stepper hangs from the dots, so they close it, as Back does.
            self.sizing = false;
        } else if action == action_id(MORE) {
            self.more_open = !self.more_open;
            self.choosing_look = false;
        } else if action == action_id(TEXT_SIZE) {
            self.more_open = false;
            self.sizing = true;
        } else if let Some(scale) = TextScale::STEPS
            .into_iter()
            .find(|scale| self.sizing && action == action_id(&size_action(*scale)))
        {
            // The stepper stays open, so the type can be walked a notch at a
            // time against the rows it is changing.
            self.choose_scale(context, scale);
        } else if self.more_open && action == ActionId::BACK {
            // Back from the looks returns to the menu, then closes it.
            if self.choosing_look {
                self.choosing_look = false;
            } else {
                self.more_open = false;
            }
        } else if action == action_id(TURN) {
            self.more_open = false;
            self.turn_to(context, !self.sideways);
        } else if action == action_id(OTHER_WAY) {
            self.more_open = false;
            self.turn_other_way(context);
        } else if action == action_id(LOOK) {
            self.choosing_look = true;
        } else if let Some(look) = self
            .offered_looks()
            .into_iter()
            .find(|look| action == action_id(&look_action(*look)))
        {
            // Every look has the same grid, so the computer is not asked
            // again: only the tones change.
            self.more_open = false;
            self.choosing_look = false;
            self.look = look;
            self.save_turn(context);
        } else {
            return false;
        }
        self.show(context);
        true
    }
    /// What the dots in the terminal's bar offer: the turns a reader without
    /// a sensor needs, and the computer it is paired with.
    fn more_items(&self) -> Vec<(&'static str, &'static str)> {
        if self.choosing_look {
            return self
                .offered_looks()
                .into_iter()
                .map(|look| {
                    (
                        look_action_static(look),
                        look_label(look, look == self.look),
                    )
                })
                .collect();
        }
        let mut items = self.turn_items();
        items.push((TEXT_SIZE, "Text size"));
        items.push((LOOK, "Colours"));
        items.push((PAIRING_MENU, "Pairing"));
        items
    }
    /// The looks this reader can show: paper and dark everywhere, and sand
    /// and bottle green on a colour panel, where they differ from those two.
    fn offered_looks(&self) -> Vec<TerminalLook> {
        TerminalLook::ALL
            .into_iter()
            .filter(|look| self.colour || !look.needs_colour())
            .collect()
    }
    /// Whether the line under the top bar would only say that all is well.
    ///
    /// The terminal is the point of the screen. "Connected · Keyboard" over
    /// a working session is a row taken from it to say what the session
    /// shows by working, so the line is drawn only when something is not as
    /// it should be: connecting, reconnecting, paused, ended, or a pairing
    /// that will not be remembered.
    fn status_line_wanted(&self) -> bool {
        !(self.view == View::Watching
            && self.session.is_some()
            && self.failure.is_none()
            && self.input_notice.is_none()
            && !self.pairing_save_failed
            && self.pairing_read != PairingRead::Temporary)
    }
    /// Whether the terminal shows a session that is there to be read and
    /// typed into: the one state in which its bar keeps out of sight. A note
    /// beside a live session, that typing is paused or that the pairing is
    /// not saved, leaves it live: the rows are still the session's, and the
    /// note's own control or the called-back bar is the way on.
    fn session_live(&self) -> bool {
        self.view == View::Watching && self.session.is_some() && self.failure.is_none()
    }
    fn show(&self, context: &mut Context) {
        context.set_screen(
            self.screen()
                .with_own_back(self.back_to().is_some() || self.more_open || self.sizing),
        );
    }
    /// Where the top bar's back arrow goes from the help steps, the preview
    /// and the Pairing menu: the same place their own Back or Return button
    /// goes. The arrow used to do nothing on these screens.
    fn back_to(&self) -> Option<View> {
        match self.view {
            View::Setup | View::Preview => Some(View::Welcome),
            View::Trust => Some(View::Setup),
            View::Start => Some(View::Trust),
            View::PairingMenu => Some(self.menu_return),
            _ => None,
        }
    }
    fn connection_label(&self) -> String {
        let mut label = self.session_label();
        if self.pairing_save_failed || self.pairing_read == PairingRead::Temporary {
            label.push_str(" · Not saved");
        }
        label
    }
    fn session_label(&self) -> String {
        if self.view == View::Ended {
            return "Session ended".into();
        }
        let state = if self.input_notice.is_some() {
            "Input paused"
        } else if self.failure.is_some() && self.reached == Reached::Before {
            "Reconnecting"
        } else if self.failure.is_some() {
            "Not connected"
        } else if self.session.is_some() {
            "Connected"
        } else {
            "Connecting"
        };
        if self.session.is_none() && self.input == Input::None {
            state.into()
        } else {
            format!("{state} · {}", self.input.label())
        }
    }
    fn screen(&self) -> Screen {
        match self.view {
            View::Opening => ScreenBuilder::new("paperterm-opening")
                .top_bar("Paperterm")
                .activity("Reading pairing", None)
                .build(),
            View::LoadFailed => ScreenBuilder::new("paperterm-load-failed")
                .top_bar("Paperterm").heading("Pairing could not be read")
                .text("Your saved pairing has not been changed. Retry, or continue without saving a connection.")
                .rows([
                    (RETRY_LOAD, "Retry reading", "", Glyph::Refresh),
                    ("temporary-pairing", "Continue without saving", "", Glyph::Next),
                ]).build(),
            View::PairingMenu => self.pairing_menu(),
            View::Welcome => onboarding::welcome(self.form_error),
            View::Setup => onboarding::setup(),
            View::Trust => onboarding::trust(),
            View::Start => onboarding::start(),
            View::Preview => onboarding::preview(),
            View::Address => onboarding::entry(false, &self.keyboard, self.form_error),
            View::Code => onboarding::entry(true, &self.keyboard, self.form_error),
            View::Watching | View::Ended => {
                let mut screen = ScreenBuilder::new(if self.view == View::Ended {
                    "paperterm-ended"
                } else {
                    "paperterm-watching"
                })
                .top_bar("Paperterm");
                if self.view == View::Watching
                    && self.input == Input::Full
                    && self.input_notice.is_none()
                {
                    screen = screen.top_bar_action(
                        TOGGLE_KEYBOARD,
                        if self.keyboard_open {
                            "Close keys"
                        } else {
                            "Keyboard"
                        },
                    );
                }
                screen = screen.top_bar_overflow(MORE, self.more_open, self.more_items());
                if self.sizing {
                    screen = screen.popover(MORE, |panel| self.size_panel(panel));
                }
                if self.status_line_wanted() {
                    screen = screen.secondary(self.connection_label());
                }
                if let Some(failure) = &self.failure {
                    screen = screen.banner(BannerLevel::Attention, failure.clone());
                }
                if let Some(notice) = &self.input_notice {
                    screen = screen.banner(BannerLevel::Attention, notice);
                }
                // A look saved on a colour reader and restored on a grey one
                // is drawn as the grey panel draws it, so it needs no undoing.
                screen = screen.terminal_styled(
                    self.rows.clone(),
                    self.styles.clone(),
                    self.cursor,
                    self.look,
                );
                if self.input_notice.is_some() {
                    screen = screen.fill();
                    screen = if self.view == View::Watching
                        && self.session.is_some()
                        && self.failure.is_none()
                    {
                        screen.button(RESUME_INPUT, "Resume typing")
                    } else {
                        screen.disabled_button(RESUME_INPUT, "Resume typing")
                    };
                } else if self.view == View::Watching {
                    screen = match self.input {
                        Input::Controls => screen.fill().grid(
                            CONTROL_COLUMNS,
                            false,
                            CONTROL_KEYS.map(|(name, label, _)| (name, label)),
                        ),
                        Input::Full if self.keyboard_open => {
                            paperterm_terminal_keys(screen, &self.keys)
                        }
                        Input::None | Input::Full => screen,
                    };
                }
                terminal_page(screen.build(), self.session_live()).with_text_scale(Some(self.scale))
            }
        }
    }
    /// The type size stepper, the same one the book reader offers, with the
    /// columns the size gives beside it: the number a terminal is read by.
    fn size_panel(&self, panel: ScreenBuilder) -> ScreenBuilder {
        let scale = self.scale;
        let smaller = scale.smaller().unwrap_or(scale);
        let larger = scale.larger().unwrap_or(scale);
        panel
            .stepper(
                format!("{}% · {} columns", scale.percent(), self.columns),
                size_action(smaller),
                Glyph::Minus,
                size_action(larger),
                Glyph::Plus,
            )
            .stepper_ends(scale.smaller().is_some(), scale.larger().is_some())
            .stepper_track(
                u8::try_from(scale.step().saturating_mul(100) / (TextScale::STEPS.len() - 1))
                    .unwrap_or(100),
            )
    }

    fn grid(&self, context: &Context) -> (u16, u16) {
        if self.view == View::PairingMenu {
            return if self.viewport.0 > 0 && self.viewport.1 > 0 {
                self.viewport
            } else {
                Self::grid_at(
                    self.input,
                    self.keyboard_open,
                    &self.page_metrics(context),
                    self.scale,
                )
            };
        }
        if self.input_notice.is_none()
            && self.failure.is_none()
            && !self.pairing_save_failed
            && self.pairing_read != PairingRead::Temporary
        {
            return Self::grid_at(
                self.input,
                self.keyboard_open,
                &self.page_metrics(context),
                self.scale,
            );
        }
        kobo_sdk::terminal_grid_for(&self.screen(), &self.page_metrics(context))
    }
    /// The grid with the terminal at the interface's own size.
    #[cfg(test)]
    fn grid_for(input: Input, keyboard_open: bool, metrics: &DisplayMetrics) -> (u16, u16) {
        Self::grid_at(input, keyboard_open, metrics, metrics.text_scale)
    }
    /// The grid with the terminal set at `scale` and everything around it at
    /// the interface's size, as the reader draws the screen.
    fn grid_at(
        input: Input,
        keyboard_open: bool,
        metrics: &DisplayMetrics,
        scale: TextScale,
    ) -> (u16, u16) {
        kobo_sdk::terminal_grid_for(
            &Self::screen_for_grid(input, keyboard_open).with_text_scale(Some(scale)),
            metrics,
        )
    }
    fn screen_for_grid(input: Input, keyboard_open: bool) -> Screen {
        let mut screen = ScreenBuilder::new("paperterm-grid").top_bar("Paperterm");
        if input == Input::Full {
            screen = screen.top_bar_action(
                TOGGLE_KEYBOARD,
                if keyboard_open {
                    "Close keys"
                } else {
                    "Keyboard"
                },
            );
        }
        screen = screen
            .top_bar_overflow(MORE, false, [(PAIRING_MENU, "Pairing")])
            .terminal(Vec::<String>::new(), None);
        let screen = match (input, keyboard_open) {
            (Input::Controls, _) => screen.fill().grid(
                CONTROL_COLUMNS,
                false,
                CONTROL_KEYS.map(|(name, label, _)| (name, label)),
            ),
            (Input::Full, true) => paperterm_terminal_keys(screen, &TerminalKeys::new()),
            (Input::None | Input::Full, _) => screen,
        }
        .build();
        terminal_page(screen, true)
    }
    fn retain_grid(&mut self, grid: (u16, u16)) {
        if self.viewport == grid {
            return;
        }
        self.rows.resize(usize::from(grid.1), String::new());
        self.styles.resize(usize::from(grid.1), Vec::new());
        self.viewport = grid;
    }
    /// The host every request goes to now.
    fn host(&self) -> &str {
        match self.hosts.current() {
            "" => &self.address,
            host => host,
        }
    }
    /// Asks for a lease, which is where each connection starts and so where
    /// Paperterm finds out which of the computer's hosts is there.
    fn acquire_lease(&mut self, context: &mut Context) {
        self.request_lease(context, false);
    }
    /// `again` is the second attempt at a host that was sent once and found
    /// the reader without a network, which gets the runtime's own retry.
    fn request_lease(&mut self, context: &mut Context, again: bool) {
        if self.lease.is_some() || self.lease_task.is_some() {
            return;
        }
        let work = Task::Fetch {
            url: format!("https://{}/lease?token={}", self.host(), self.code),
            offset: 0,
            max_bytes: MAX_REPLY_BYTES,
            credential: None,
            headers: Vec::new(),
        };
        // With another host behind this one, it is asked once. The runtime's
        // own second attempt at a host that is not there would wait out a
        // second connection timeout, thirty seconds, before the other host
        // was tried at all.
        self.lease_sent = if self.hosts.other_left() && !again {
            LeaseSent::Once
        } else {
            LeaseSent::WithRetry
        };
        self.lease_task = match self.lease_sent {
            LeaseSent::Once => context.spawn(work),
            LeaseSent::WithRetry => context.spawn_retrying(work),
        };
        if self.lease_task.is_some() {
            self.lease_pairing_generation = self.pairing_generation;
        }
    }
    fn hello(&mut self, context: &mut Context) {
        if self.hello.is_some() {
            return;
        }
        let Some(lease) = self.lease else {
            self.acquire_lease(context);
            return;
        };
        let (columns, rows) = self.grid(context);
        self.retain_grid((columns, rows));
        let url = format!(
            "https://{}/hello?token={}&grid={}x{}&lease={lease}&generation={}&rich=1",
            self.host(),
            self.code,
            columns,
            rows,
            self.grid_generation
        );
        self.hello = context.spawn_retrying(Task::Fetch {
            url,
            offset: 0,
            max_bytes: MAX_REPLY_BYTES,
            credential: None,
            headers: Vec::new(),
        });
        if self.hello.is_some() {
            self.hello_grid = Some((columns, rows));
            self.hello_pairing_generation = self.pairing_generation;
            self.hello_grid_generation = self.grid_generation;
        }
    }
    fn renegotiate(&mut self, context: &mut Context) {
        self.grid_generation = self.grid_generation.saturating_add(1);
        self.retain_grid(self.grid(context));
        if let Some(task) = self.hello.take() {
            context.cancel(task);
        }
        self.hello_grid = None;
        if let Some(task) = self.poll.take() {
            context.cancel(task);
        }
        self.hello(context);
    }
    fn poll(&mut self, context: &mut Context) {
        if self.poll.is_some()
            || self.hello.is_some()
            || self.session.is_none()
            || self.lease.is_none()
        {
            return;
        }
        let lease = self.lease.unwrap_or(0);
        let url = format!(
            "https://{}/screen?token={}&session={}&seq={}&wait={LONGEST_POLL_SECONDS}&lease={lease}&generation={}",
            self.host(),
            self.code,
            self.session.unwrap_or(0),
            self.sequence,
            self.grid_generation
        );
        self.poll = context.spawn_retrying(Task::Fetch {
            url,
            offset: 0,
            max_bytes: MAX_REPLY_BYTES,
            credential: None,
            headers: Vec::new(),
        });
        if self.poll.is_some() {
            self.poll_pairing_generation = self.pairing_generation;
            self.poll_grid_generation = self.grid_generation;
        }
    }
    fn retry(&mut self, context: &mut Context) {
        if self.nap.is_some() {
            return;
        }
        self.nap = context.spawn(Task::Sleep {
            seconds: FAILURE_SLEEP_SECONDS,
        });
        if self.nap.is_some() {
            self.nap_pairing_generation = self.pairing_generation;
        }
    }
    /// What a failed request means for this pairing, in one sentence.
    fn failure_for(&self, error: TaskError) -> &'static str {
        match error {
            TaskError::Unauthorized => CODE_REFUSED,
            TaskError::Offline => READER_OFFLINE,
            _ if self.reached == Reached::Before => OFF_AIR,
            _ if self.reached == Reached::Saved => NOT_ANSWERING,
            _ => NOT_YET,
        }
    }
    fn set_failure(&mut self, message: &str) -> bool {
        if self.failure.as_deref() == Some(message) {
            return false;
        }
        self.failure = Some(message.to_owned());
        true
    }
    fn clear_failure(&mut self) -> bool {
        self.failure.take().is_some()
    }
    fn save_pairing(&mut self, context: &mut Context) {
        if self.pairing_read == PairingRead::Temporary {
            return;
        }
        self.pairing_wanted = Some(format!("{}\n{}", self.address, self.code));
        self.flush_pairing(context);
    }
    fn flush_pairing(&mut self, context: &mut Context) {
        if self.pairing_read != PairingRead::Available || self.pairing_writing.is_some() {
            return;
        }
        let Some(value) = self.pairing_wanted.as_ref() else {
            return;
        };
        if self.pairing_saved.as_ref() == Some(value) {
            return;
        }
        self.pairing_save_failed = false;
        self.pairing_writing = Some(value.clone());
        context.store().save(PAIRING, value.clone());
    }
    /// The failed save is the one state here the owner has to act on, so it
    /// is an Error banner carrying its own Retry saving, rather than a line of
    /// text that reads like the others with a loose button under it. Progress
    /// and success stay plain sentences: nothing is wrong and nothing is to do.
    fn pairing_menu(&self) -> Screen {
        let message = if self.pairing_read == PairingRead::Temporary {
            Some("This connection will not be remembered. Reopen Paperterm to retry reading your saved pairing.")
        } else if self.pairing_to_verify && self.pairing_saved.is_some() {
            Some("Waiting for this computer to confirm pairing. Your saved connection has not been changed.")
        } else if self.pairing_to_verify {
            Some("Waiting for this computer to confirm pairing. It is saved once confirmed.")
        } else if self.pairing_writing.is_some() {
            Some("Saving pairing…")
        } else if self.pairing_save_failed {
            None
        } else {
            Some("Pairing is saved for next time.")
        };
        let mut screen = ScreenBuilder::new("paperterm-pairing-menu").top_bar("Paperterm");
        if message.is_none() {
            screen = screen
                .banner(
                    BannerLevel::Error,
                    "Pairing was not saved. Your previous pairing is unchanged. This session can continue.",
                )
                .banner_action(RETRY_PAIRING, "Retry saving");
        }
        screen = screen.heading("Computer connection").text(self.host());
        if let Some(message) = message {
            screen = screen.text(message);
        }
        screen
            .rows([
                ("return-session", "Return to terminal", "", Glyph::Terminal),
                (REPAIR, "Change computer", "", Glyph::Settings),
            ])
            .build()
    }
    fn pairing_storage_action(&mut self, context: &mut Context, action: ActionId) -> bool {
        if self.view == View::LoadFailed {
            if action == action_id(RETRY_LOAD) {
                self.pairing_read = PairingRead::Pending;
                self.view = View::Opening;
                context.store().load(PAIRING);
            } else if action == action_id("temporary-pairing") {
                self.pairing_read = PairingRead::Temporary;
                self.view = View::Welcome;
            } else {
                return true;
            }
            self.show(context);
            return true;
        }
        if action == action_id(PAIRING_MENU) && matches!(self.view, View::Watching | View::Ended) {
            self.more_open = false;
            self.menu_return = self.view;
            self.view = View::PairingMenu;
            self.show(context);
            return true;
        }
        if self.view == View::PairingMenu {
            let action = if action == ActionId::BACK {
                action_id("return-session")
            } else {
                action
            };
            if action == action_id(RETRY_PAIRING)
                && self.pairing_save_failed
                && !self.pairing_to_verify
            {
                self.flush_pairing(context);
                self.show(context);
                return true;
            }
            if action == action_id("return-session") {
                self.view = self.menu_return;
                if self.view == View::Watching && self.session.is_some() && self.lease.is_some() {
                    self.renegotiate(context);
                }
                self.show(context);
                return true;
            }
        }
        false
    }
    fn pairing_result(&mut self, context: &mut Context, result: &StoreResult) -> bool {
        match result {
            StoreResult::Saved { key } if key == PAIRING && self.pairing_writing.is_some() => {
                self.pairing_saved = self.pairing_writing.take();
                self.pairing_save_failed = false;
                self.flush_pairing(context);
                if self.turn_unsaved {
                    self.save_turn(context);
                }
            }
            StoreResult::Denied(_) if self.pairing_read == PairingRead::Pending => {
                self.pairing_read = PairingRead::Failed;
                self.view = View::LoadFailed;
            }
            StoreResult::Denied(_) if self.pairing_writing.is_some() => {
                self.pairing_writing = None;
                self.pairing_save_failed = true;
            }
            _ => return false,
        }
        self.show(context);
        true
    }
    fn send(&mut self, context: &mut Context, bytes: &[u8]) {
        if self.session.is_none() || self.input_notice.is_some() || self.input == Input::None {
            return;
        }
        if self.input == Input::Controls && !CONTROL_KEYS.iter().any(|(_, _, key)| *key == bytes) {
            return;
        }
        if self.send_queue.iter().map(Vec::len).sum::<usize>() + bytes.len() > MAX_QUEUED_KEY_BYTES
        {
            self.pause_input(context, INPUT_BUSY);
            return;
        }
        if bytes.is_empty() || bytes.len() > MAX_KEY_BYTES {
            if self.set_failure(INPUT_REFUSED) {
                self.show(context);
            }
            return;
        }
        self.send_queue.push_back(bytes.to_vec());
        self.flush_send(context);
    }
    fn flush_send(&mut self, context: &mut Context) {
        let Some(session) = self.session else { return };
        let Some(lease) = self.lease else { return };
        if self.send.is_some() || self.send_queue.is_empty() || self.input_notice.is_some() {
            return;
        }
        let mut actions = Vec::new();
        let mut bytes = Vec::new();
        while let Some(action) = self.send_queue.front() {
            if bytes.len() + action.len() > MAX_KEY_BYTES {
                break;
            }
            let action = self.send_queue.pop_front().unwrap_or_default();
            bytes.extend_from_slice(&action);
            actions.push(action);
        }
        let body = format!(
            r#"{{"session":{session},"bytes_b64":"{}"}}"#,
            base64(&bytes)
        );
        self.send = context.spawn(Task::Post {
            url: format!(
                "https://{}/keys?token={}&lease={lease}",
                self.host(),
                self.code
            ),
            body,
            content_type: "application/json".to_owned(),
            credential: None,
            headers: Vec::new(),
            max_bytes: MAX_REPLY_BYTES,
        });
        if self.send.is_some() {
            self.send_pairing_generation = self.pairing_generation;
            self.send_session = Some(session);
        } else {
            for action in actions.into_iter().rev() {
                self.send_queue.push_front(action);
            }
            if self.set_failure(INPUT_REFUSED) {
                self.show(context);
            }
        }
    }
    fn clear_send(&mut self, context: &mut Context) {
        if let Some(task) = self.send.take() {
            context.cancel(task);
        }
        self.send_session = None;
        self.send_queue.clear();
    }
    fn typed(&mut self, context: &mut Context, action: ActionId) -> bool {
        let Some(pressed) = self.keyboard.press(action) else {
            return false;
        };
        self.form_error = None;
        if pressed == Pressed::Submitted {
            let text = self.keyboard.text();
            if self.view == View::Address {
                if let Some(address) = pairing::address(text) {
                    self.address = address;
                    self.keyboard = Keyboard::with_text(&self.code);
                    self.view = View::Code;
                } else {
                    self.form_error = Some("Use a name or IP address, for example laptop:9332.");
                }
            } else if let Some(code) = pairing::code(text) {
                self.code = code;
                // A pairing typed here names one host, whatever the computer
                // wrote before.
                self.hosts = kobo_dial::Hosts::one(self.address.clone());
                self.keyboard = Keyboard::new();
                self.pairing_to_verify = true;
                self.view = View::Watching;
                self.hello(context);
            } else {
                self.form_error = Some("Enter the six letters and numbers from your computer.");
            }
        }
        self.show(context);
        true
    }
    fn parse_lease(bytes: &[u8]) -> Option<u64> {
        kobo_json::parse(std::str::from_utf8(bytes).unwrap_or(""))
            .ok()?
            .get("lease")
            .and_then(kobo_json::Value::as_i64)
            .and_then(|lease| u64::try_from(lease).ok())
            .filter(|lease| *lease != 0)
    }
    fn parse_hello(&mut self, bytes: &[u8]) -> bool {
        let Ok(value) = kobo_json::parse(std::str::from_utf8(bytes).unwrap_or("")) else {
            return false;
        };
        let Some(session) = value
            .get("session")
            .and_then(kobo_json::Value::as_i64)
            .and_then(|id| u64::try_from(id).ok())
        else {
            return false;
        };
        let input = Input::from_wire(
            value
                .get("input")
                .and_then(kobo_json::Value::as_str)
                .unwrap_or("none"),
        );
        self.input = input;
        if input != Input::Full {
            self.keyboard_open = false;
        }
        if self.session != Some(session) {
            self.sequence = 0;
        }
        self.session = Some(session);
        true
    }
    fn parse_screen(&mut self, bytes: &[u8]) -> Option<bool> {
        if bytes.len() > MAX_REPLY_BYTES as usize {
            return None;
        }
        let Ok(value) = kobo_json::parse(std::str::from_utf8(bytes).unwrap_or("")) else {
            return None;
        };
        let sequence = value
            .get("seq")
            .and_then(kobo_json::Value::as_i64)
            .and_then(|value| u64::try_from(value).ok())?;
        let rows = value.get("rows").and_then(kobo_json::Value::as_array)?;
        // Validate the whole delta before changing retained output. In particular,
        // a tiny reply with a huge row index must never cause a huge allocation.
        if sequence < self.sequence
            || rows.len() > 64
            || rows.iter().any(|row| {
                let y = row.get("y").and_then(kobo_json::Value::as_i64);
                let cells = row.get("cells").and_then(kobo_json::Value::as_str);
                !y.is_some_and(|y| (0..64).contains(&y))
                    || cells.is_none_or(|cells| cells.chars().count() > 640)
            })
        {
            return None;
        }
        let mut changed = false;
        for row in rows {
            let (Some(y), Some(cells)) = (
                row.get("y")
                    .and_then(kobo_json::Value::as_i64)
                    .and_then(|value| usize::try_from(value).ok()),
                row.get("cells").and_then(kobo_json::Value::as_str),
            ) else {
                continue;
            };
            if self.viewport.1 != 0 && y >= usize::from(self.viewport.1) {
                continue;
            }
            if self.rows.len() <= y {
                self.rows.resize(y + 1, String::new());
            }
            if self.styles.len() <= y {
                self.styles.resize(y + 1, Vec::new());
            }
            if self.rows[y] != cells {
                cells.clone_into(&mut self.rows[y]);
                changed = true;
            }
            let runs = row
                .get("runs")
                .and_then(kobo_json::Value::as_array)
                .map_or_else(Vec::new, parse_runs);
            if self.styles[y] != runs {
                self.styles[y] = runs;
                changed = true;
            }
            let next_cursor = row
                .get("cursor")
                .and_then(kobo_json::Value::as_i64)
                .and_then(|value| u16::try_from(value).ok());
            if let Ok(row) = u16::try_from(y) {
                if let Some(column) = next_cursor {
                    let next = Some(Caret::new(row, column));
                    if self.cursor != next {
                        self.cursor = next;
                        changed = true;
                    }
                } else if self.cursor.is_some_and(|cursor| cursor.row == row) {
                    self.cursor = None;
                    changed = true;
                }
            }
        }
        if self.viewport.1 != 0 {
            self.rows
                .resize(usize::from(self.viewport.1), String::new());
            self.styles.resize(usize::from(self.viewport.1), Vec::new());
        }
        self.sequence = sequence;
        if value.get("ended").and_then(kobo_json::Value::as_bool) == Some(true) {
            self.view = View::Ended;
            changed = true;
        }
        Some(changed)
    }
    fn disconnect(&mut self, context: &mut Context, message: &str) {
        if self.send.is_some() || !self.send_queue.is_empty() {
            self.input_notice = Some(INPUT_UNCERTAIN.to_owned());
        }
        self.clear_send(context);
        self.session = None;
        self.lease = None;
        if self.set_failure(message) {
            self.show(context);
        }
        self.retry(context);
    }
    fn handle_lease(&mut self, context: &mut Context, outcome: TaskOutcome) {
        let current = self.lease_pairing_generation == self.pairing_generation;
        self.lease_task = None;
        if !current {
            return;
        }
        let once = std::mem::replace(&mut self.lease_sent, LeaseSent::WithRetry) == LeaseSent::Once;
        match outcome {
            TaskOutcome::Completed(bytes) => {
                if let Some(lease) = Self::parse_lease(&bytes) {
                    if let Some(record) = self.hosts.answered() {
                        context.store().save(HOSTS, record);
                    }
                    self.lease = Some(lease);
                    self.grid_generation = 0;
                    self.hello(context);
                } else {
                    // Something answered, so the host is there, and it is
                    // not this computer's Paperterm host. That is the answer
                    // for this round.
                    self.hosts.end_round();
                    if self.set_failure(PAIRING_REFUSED) {
                        self.show(context);
                    }
                    self.retry(context);
                }
            }
            // Sent once and the reader had no network: the radio is often
            // still waking. This is the second attempt the runtime would have
            // made, at the same host, since no host is any nearer.
            TaskOutcome::Failed(TaskError::Offline) if once => self.request_lease(context, true),
            TaskOutcome::Failed(error) => {
                if self.hosts.failed(error) {
                    self.acquire_lease(context);
                    return;
                }
                if self.set_failure(self.failure_for(error)) {
                    self.show(context);
                }
                self.retry(context);
            }
            TaskOutcome::Cancelled => {}
        }
    }
    fn handle_hello(&mut self, context: &mut Context, outcome: TaskOutcome) {
        let current = self.hello_pairing_generation == self.pairing_generation
            && self.hello_grid_generation == self.grid_generation;
        self.hello = None;
        let requested_grid = self.hello_grid.take();
        if !current {
            return;
        }
        match outcome {
            TaskOutcome::Completed(bytes) => {
                let previous_input = self.input;
                let previous_keyboard_open = self.keyboard_open;
                let previous_session = self.session;
                if self.parse_hello(&bytes) {
                    self.reached = Reached::Before;
                    if self.pairing_to_verify {
                        self.pairing_to_verify = false;
                        self.save_pairing(context);
                    }
                    if self.session != previous_session {
                        self.clear_send(context);
                    }
                    let repaint = self.clear_failure()
                        || self.input != previous_input
                        || self.keyboard_open != previous_keyboard_open
                        || self.session != previous_session;
                    if repaint {
                        self.show(context);
                    }
                    if requested_grid == Some(self.grid(context)) {
                        if self.view != View::Ended {
                            self.poll(context);
                        }
                    } else {
                        self.grid_generation = self.grid_generation.saturating_add(1);
                        self.hello(context);
                    }
                } else {
                    self.disconnect(context, PAIRING_REFUSED);
                }
            }
            TaskOutcome::Failed(error) => self.disconnect(context, self.failure_for(error)),
            TaskOutcome::Cancelled => {}
        }
    }
    fn handle_poll(&mut self, context: &mut Context, outcome: TaskOutcome) {
        let current = self.poll_pairing_generation == self.pairing_generation
            && self.poll_grid_generation == self.grid_generation;
        self.poll = None;
        if !current {
            return;
        }
        match outcome {
            TaskOutcome::Completed(bytes) => {
                if let Some(content_changed) = self.parse_screen(&bytes) {
                    let repaint = self.clear_failure() || content_changed;
                    if repaint {
                        self.show(context);
                    }
                } else {
                    self.disconnect(
                        context,
                        "The computer sent an unreadable screen. Reconnecting.",
                    );
                    return;
                }
                if self.view != View::Ended {
                    self.poll(context);
                }
            }
            TaskOutcome::Failed(error) => self.disconnect(context, self.failure_for(error)),
            TaskOutcome::Cancelled => {}
        }
    }
    fn handle_nap(&mut self, context: &mut Context) {
        let current = self.nap_pairing_generation == self.pairing_generation;
        self.nap = None;
        if !current {
            return;
        }
        if self.session.is_some() {
            self.poll(context);
        } else if self.lease.is_some() {
            self.hello(context);
        } else {
            self.acquire_lease(context);
        }
    }
    fn handle_send(&mut self, context: &mut Context, outcome: &TaskOutcome) {
        let current = self.send_pairing_generation == self.pairing_generation
            && self.send_session.is_some()
            && self.send_session == self.session;
        self.send = None;
        self.send_session = None;
        if !current {
            return;
        }
        let accepted = match outcome {
            TaskOutcome::Completed(bytes) => std::str::from_utf8(bytes)
                .ok()
                .and_then(|text| kobo_json::parse(text).ok())
                .and_then(|value| value.get("accepted").and_then(kobo_json::Value::as_bool)),
            _ => None,
        };
        if accepted == Some(true) {
            self.flush_send(context);
        } else {
            self.pause_input(
                context,
                if accepted == Some(false) {
                    INPUT_REFUSED
                } else {
                    INPUT_UNCERTAIN
                },
            );
        }
    }
    fn pause_input(&mut self, context: &mut Context, message: &str) {
        self.clear_send(context);
        self.input_notice = Some(message.to_owned());
        if self.session.is_some() && self.lease.is_some() {
            self.renegotiate(context);
        }
        self.show(context);
    }
}

fn paperterm_terminal_keys(screen: ScreenBuilder, keys: &TerminalKeys) -> ScreenBuilder {
    let keyboard = keys.keyboard();
    let shifted = keyboard.is_shifted();
    let row = |row, characters: &str| {
        characters
            .chars()
            .enumerate()
            .map(|(column, character)| {
                (
                    format!("kb.r{row}c{column}"),
                    keyboard.key_character(character).to_string(),
                )
            })
            .collect::<Vec<_>>()
    };
    // The keyboard's own rows, never a copy of them. A copy here fell behind
    // when the underscore and the hash were added, and those keys were then
    // decoded but never drawn.
    let rows = keyboard.rows();
    let top = row(0, rows[0]);
    let mut home = row(1, rows[1]);
    let mut controls = Vec::new();
    if let Some((name, label)) = keyboard.accent_key() {
        controls.push((name.to_string(), label.to_string()));
    }
    if home.len() < 10 {
        home.push((
            "term.ctrl".to_string(),
            if keys.is_control() { "CTRL" } else { "ctrl" }.to_string(),
        ));
    } else {
        controls.push((
            "term.ctrl".to_string(),
            if keys.is_control() { "CTRL" } else { "ctrl" }.to_string(),
        ));
    }
    let mut lower = vec![(
        KB_SHIFT.to_string(),
        if shifted { "⇧•" } else { "⇧" }.to_string(),
    )];
    lower.extend(row(2, rows[2]));
    lower.push((KB_BACKSPACE.to_string(), "back".to_string()));
    lower.push(("term.esc".to_string(), "esc".to_string()));

    controls.extend([
        ("term.tab".to_string(), "tab".to_string()),
        (
            KB_LAYER.to_string(),
            match keyboard.layer() {
                Layer::Letters => "?123".to_string(),
                Layer::Symbols => "abc".to_string(),
            },
        ),
        (KB_SPACE.to_string(), "space".to_string()),
        (KB_ENTER.to_string(), "enter".to_string()),
        ("term.up".to_string(), "up".to_string()),
        ("term.down".to_string(), "down".to_string()),
        ("term.left".to_string(), "left".to_string()),
        ("term.right".to_string(), "right".to_string()),
    ]);
    screen
        .fill()
        .grid(u8::try_from(top.len()).unwrap_or(u8::MAX), false, top)
        .grid(u8::try_from(home.len()).unwrap_or(u8::MAX), false, home)
        .grid(u8::try_from(lower.len()).unwrap_or(u8::MAX), false, lower)
        .grid(
            u8::try_from(controls.len()).unwrap_or(u8::MAX),
            false,
            controls,
        )
}

impl KoboApp for Paperterm {
    fn on_start(&mut self, context: &mut Context) {
        self.colour = context.panel_shows_colour();
        self.settle_scale(context);
        context.set_orientation(Orientation::Portrait);
        context.listen_for_keys(true);
        context.watch_orientation(true);
        // Upright or sideways first, so the first grid the computer is given
        // is the page's real shape. Then the hosts, so they are in hand when
        // the pairing arrives and its first request goes out.
        context.store().load(TURN_KEY);
        context.store().load(HOSTS);
        context.store().load(PAIRING);
        self.show(context);
    }
    fn on_store(&mut self, context: &mut Context, result: StoreResult) {
        if self.pairing_result(context, &result) {
            return;
        }
        let StoreResult::Loaded { key, value } = result else {
            return;
        };
        if key == TURN_KEY {
            self.restore_turn(value.as_deref());
            // A reader that has already said how it is held is believed over
            // what was chosen last time.
            if let Some(held) = self.held {
                self.sideways = held == Orientation::Landscape;
            }
            self.settle_scale(context);
            if self.sideways {
                self.lie_page(context);
            }
            return;
        }
        // The store answers in the order it was asked, so this is in hand
        // before the pairing is.
        if key == HOSTS {
            self.hosts_record = value;
            return;
        }
        if key != PAIRING || self.pairing_read != PairingRead::Pending {
            return;
        }
        self.pairing_read = PairingRead::Available;
        self.pairing_saved = value
            .as_deref()
            .and_then(|bytes| std::str::from_utf8(bytes).ok())
            .map(str::to_owned);
        if let Some((address, code)) = value
            .as_deref()
            .and_then(|bytes| std::str::from_utf8(bytes).ok())
            .and_then(|text| text.split_once('\n'))
            .and_then(|(address, code)| Some((pairing::address(address)?, pairing::code(code)?)))
        {
            self.hosts =
                kobo_dial::Hosts::paired(&address, self.hosts_record.as_deref(), pairing::address);
            self.address = address;
            self.code = code;
            // Only a pairing the computer confirmed is ever saved.
            self.reached = Reached::Saved;
            self.view = View::Watching;
            self.keyboard_open = false;
            self.hello(context);
        } else {
            self.view = View::Welcome;
            if value.is_some() {
                self.form_error = Some("Saved pairing could not be read. You can enter it again.");
            }
        }
        self.show(context);
    }
    fn on_action(&mut self, context: &mut Context, action: ActionId) {
        if self.more_action(context, action) {
            return;
        }
        if self.pairing_storage_action(context, action) {
            return;
        }
        if self.onboarding_action(context, action) {
            return;
        }
        if matches!(self.view, View::Address | View::Code) && self.typed(context, action) {
            return;
        }
        if action == action_id(RESUME_INPUT) && self.input_notice.is_some() {
            if self.view == View::Watching && self.session.is_some() && self.failure.is_none() {
                self.input_notice = None;
                self.renegotiate(context);
                self.show(context);
            }
            return;
        }
        if action == action_id(REPAIR) {
            self.reached = Reached::Never;
            self.pairing_to_verify = false;
            self.pairing_generation = self.pairing_generation.saturating_add(1);
            self.grid_generation = 0;
            self.lease = None;
            if let Some(task) = self.lease_task.take() {
                context.cancel(task);
            }
            if let Some(task) = self.hello.take() {
                context.cancel(task);
            }
            if let Some(task) = self.poll.take() {
                context.cancel(task);
            }
            if let Some(task) = self.nap.take() {
                context.cancel(task);
            }
            self.clear_send(context);
            self.input_notice = None;
            self.form_error = None;
            self.hello_grid = None;
            self.keyboard = Keyboard::with_text(&self.address);
            self.keyboard_open = false;
            self.input = Input::None;
            self.view = View::Address;
            self.session = None;
            self.show(context);
            return;
        }
        if matches!(self.view, View::Watching) {
            if action == action_id(TOGGLE_KEYBOARD) && self.input == Input::Full {
                self.keyboard_open = !self.keyboard_open;
                self.renegotiate(context);
                self.show(context);
                return;
            }
            if let Some((_, _, bytes)) = CONTROL_KEYS
                .iter()
                .find(|(name, _, _)| action == action_id(name))
            {
                self.send(context, bytes);
                return;
            }
            if self.input == Input::Full {
                if let Some(typed) = self.keys.press(action) {
                    match typed {
                        Typed::Send(bytes) => self.send(context, &bytes),
                        Typed::Changed => self.show(context),
                    }
                }
            }
        }
    }
    fn on_task(&mut self, context: &mut Context, task: TaskId, outcome: TaskOutcome) {
        if self.lease_task == Some(task) {
            self.handle_lease(context, outcome);
        } else if self.hello == Some(task) {
            self.handle_hello(context, outcome);
        } else if self.poll == Some(task) {
            self.handle_poll(context, outcome);
        } else if self.nap == Some(task) {
            self.handle_nap(context);
        } else if self.send == Some(task) {
            self.handle_send(context, &outcome);
        }
    }
    /// A key on a keyboard connected to the reader goes to the shell as a
    /// terminal would send it. The keys drawn on the panel give their room
    /// back the first time one arrives: the keyboard on the table is the one
    /// being typed on.
    fn on_key(&mut self, context: &mut Context, press: KeyPress) {
        if self.view != View::Watching || self.input != Input::Full {
            return;
        }
        if self.keyboard_open {
            self.keyboard_open = false;
            self.renegotiate(context);
            self.show(context);
        }
        if let Some(bytes) = bytes_for_key(press) {
            self.send(context, &bytes);
        }
    }
    fn on_held(&mut self, context: &mut Context, orientation: Option<Orientation>) {
        let Some(held) = orientation else {
            return;
        };
        self.held = Some(held);
        // Before the store has answered there is nothing to turn yet; what
        // was just noted is used when it has.
        if self.view == View::Opening {
            return;
        }
        let sideways = held == Orientation::Landscape;
        if sideways != self.sideways {
            self.turn_to(context, sideways);
        }
        self.show(context);
    }
    fn on_foreground(&mut self, context: &mut Context) {
        if self.view == View::Watching
            && self.hello.is_none()
            && self.poll.is_none()
            && self.nap.is_none()
        {
            if self.session.is_some() {
                self.poll(context);
            } else {
                self.hello(context);
            }
        }
    }
}

/// The terminal's page: a reading screen whose top bar, over a live session,
/// keeps out of sight until the band it would fill is touched, as Frame and
/// Birds keep theirs.
///
/// A terminal is read the way a page is, and the rows the bar and the
/// status band gave back are rows of the session. Being a reading screen is
/// what hides the band, and only a screen without a band may hide its bar.
///
/// Only a live session gives the bar up. While Paperterm connects or
/// reconnects, and once a session has ended, there is no session to give the
/// rows to, and the bar is the way out: on a reader whose computer had gone
/// to sleep, "Connection lost. Reconnecting." sat over the last rows with no
/// Back and no dots in sight, and touches at the top did not call the bar
/// back until the computer answered again. Kept drawn, the bar is laid out
/// above the line that says what is wrong, so the rows under it are measured
/// with it there, and the grid a live session is given, which is measured
/// with the bar out of sight, does not change.
fn terminal_page(screen: Screen, hides_bar: bool) -> Screen {
    screen
        .with_reading(true)
        .with_auto_hidden_top_bar(hides_bar)
}

fn base64(bytes: &[u8]) -> String {
    const A: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut text = String::new();
    for chunk in bytes.chunks(3) {
        let value = (u32::from(chunk[0]) << 16)
            | (u32::from(*chunk.get(1).unwrap_or(&0)) << 8)
            | u32::from(*chunk.get(2).unwrap_or(&0));
        text.push(A[((value >> 18) & 63) as usize] as char);
        text.push(A[((value >> 12) & 63) as usize] as char);
        text.push(if chunk.len() > 1 {
            A[((value >> 6) & 63) as usize] as char
        } else {
            '='
        });
        text.push(if chunk.len() > 2 {
            A[(value & 63) as usize] as char
        } else {
            '='
        });
    }
    text
}
fn main() -> ExitCode {
    kobo_sdk::language::carry(kobo_sdk::words!("../words.tsv"));
    kobo_sdk::run("paperterm", Paperterm::default()).map_or_else(
        |error| {
            eprintln!("paperterm: {error}");
            ExitCode::FAILURE
        },
        |()| ExitCode::SUCCESS,
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use kobo_sdk::{Command, StoreRequest};
    use kobo_ui::{Chrome, CLARA_BW_METRICS};

    const HOST_MAX_COLUMNS: u16 = 300;
    const HOST_MAX_ROWS: u16 = 120;

    fn begin_hello(app: &mut Paperterm, context: &mut Context) -> TaskId {
        app.lease.get_or_insert(1);
        app.hello(context);
        app.hello.expect("hello task")
    }

    fn grid_from_url(url: &str) -> (u16, u16) {
        let grid = url
            .split("grid=")
            .nth(1)
            .expect("hello carries a grid")
            .split('&')
            .next()
            .expect("grid value");
        let (columns, rows) = grid.split_once('x').expect("COLSxROWS");
        (
            columns.parse().expect("numeric columns"),
            rows.parse().expect("numeric rows"),
        )
    }

    fn assert_host_valid(grid: (u16, u16), context: &str) {
        assert!(
            (1..=HOST_MAX_COLUMNS).contains(&grid.0) && (1..=HOST_MAX_ROWS).contains(&grid.1),
            "{context}: {grid:?} is outside 1x1 through 300x120"
        );
    }

    fn wire_screen(screen: &kobo_stream::Screen) -> Vec<u8> {
        let rows = screen
            .rows
            .iter()
            .map(|row| {
                let cells = row.cells.replace('\\', "\\\\").replace('"', "\\\"");
                let cursor = row
                    .cursor
                    .map_or_else(|| "null".to_owned(), |column| column.to_string());
                format!(r#"{{"y":{},"cells":"{}","cursor":{cursor}}}"#, row.y, cells)
            })
            .collect::<Vec<_>>()
            .join(",");
        format!(
            r#"{{"seq":{},"rows":[{rows}],"ended":{},"exit":null}}"#,
            screen.seq, screen.ended
        )
        .into_bytes()
    }

    fn occurrences(rows: &[String], needle: &str) -> usize {
        rows.iter().filter(|row| row.contains(needle)).count()
    }

    fn assert_retained_rows(actual: &[String], expected: &[String]) {
        assert!(actual.len() >= expected.len());
        assert_eq!(&actual[..expected.len()], expected);
        assert!(actual[expected.len()..].iter().all(String::is_empty));
    }

    fn posted_key_payloads(context: &Context) -> Vec<String> {
        context
            .commands()
            .iter()
            .filter_map(|command| match command {
                Command::Spawn {
                    work: Task::Post { body, url, .. },
                    ..
                } if url.contains("/keys?") => kobo_json::parse(body).ok().and_then(|value| {
                    value
                        .get("bytes_b64")
                        .and_then(kobo_json::Value::as_str)
                        .map(str::to_owned)
                }),
                _ => None,
            })
            .collect()
    }

    #[test]
    fn first_run_preview_and_setup_have_no_network_or_save_effects() {
        let mut app = Paperterm::default();
        let mut context = Context::default();
        app.on_store(
            &mut context,
            StoreResult::Loaded {
                key: PAIRING.into(),
                value: None,
            },
        );
        assert_eq!(app.view, View::Welcome);
        app.on_action(&mut context, action_id("preview"));
        assert_eq!(app.view, View::Preview);
        app.on_action(&mut context, action_id("kb.r0c0"));
        app.on_foreground(&mut context);
        assert_eq!(app.view, View::Preview);
        app.on_action(&mut context, action_id("welcome"));
        app.on_action(&mut context, action_id("setup"));
        assert_eq!(app.view, View::Setup);
        app.on_action(&mut context, action_id("trust"));
        assert_eq!(app.view, View::Trust);
        app.on_action(&mut context, action_id("start"));
        assert_eq!(app.view, View::Start);
        app.on_action(&mut context, action_id("enter-address"));
        assert_eq!(app.view, View::Address);
        assert!(!context.commands().iter().any(|command| matches!(
            command,
            Command::Spawn { .. } | Command::Store(StoreRequest::Save { .. })
        )));
    }
    /// The environment variable naming the one panel a child run lays out.
    const PANEL_UNDER_TEST: &str = "PAPERTERM_PANEL";

    /// Each panel is laid out in a process of its own, with the real faces
    /// installed at that panel's metrics, because that is what the device
    /// draws with. The built-in bitmap fallback sizes type for a 300 ppi panel
    /// and on the Nia's 212 ppi reports overflow the device does not have. The
    /// typesetter is installed once per process, hence one child per panel.
    #[test]
    fn entry_and_empty_terminal_screens_fit_all_supported_profiles_and_text_sizes() {
        if let Ok(panel) = std::env::var(PANEL_UNDER_TEST) {
            let profile = kobo_profile::SUPPORTED_PROFILES
                .iter()
                .find(|profile| profile.id == panel)
                .expect("the parent names a supported panel");
            screens_fit_one_panel(profile);
            return;
        }
        let executable = std::env::current_exe().expect("the test binary can find itself");
        let failures = kobo_profile::SUPPORTED_PROFILES
            .iter()
            .filter_map(|profile| {
                let child = std::process::Command::new(&executable)
                    .args([
                        "--exact",
                        "tests::entry_and_empty_terminal_screens_fit_all_supported_profiles_and_text_sizes",
                        "--test-threads=1",
                    ])
                    .env(PANEL_UNDER_TEST, profile.id)
                    .output()
                    .expect("a panel run can be started");
                (!child.status.success()).then(|| {
                    format!(
                        "{}:\n{}{}",
                        profile.id,
                        String::from_utf8_lossy(&child.stdout),
                        String::from_utf8_lossy(&child.stderr)
                    )
                })
            })
            .collect::<Vec<_>>();
        assert!(failures.is_empty(), "{}", failures.join("\n"));
    }

    /// On this panel, both ways up, at every type size Paperterm offers and
    /// with the reader's interface at its smallest and largest, the grid asked
    /// of the computer is the grid the reader lays out, and a full row of it
    /// reaches across the panel. They once disagreed: the grid was counted in
    /// the chosen size and the reader drew the cells at the interface's, so
    /// eighty columns sideways filled two thirds of the panel.
    fn terminal_fills_one_panel(profile: &kobo_profile::DeviceProfile, base: DisplayMetrics) {
        for interface in [TextScale::STEPS[0], TextScale::Default, TextScale::STEPS[8]] {
            for sideways in [false, true] {
                let orientation = if sideways {
                    Orientation::Landscape
                } else {
                    Orientation::Portrait
                };
                let upright = DisplayMetrics {
                    text_scale: interface,
                    ..base
                };
                let page = upright.oriented(orientation);
                let runner = kobo_sdk::AppRunner::with_metrics(Paperterm::default(), upright);
                let context = runner.context();
                let mut app = typing();
                app.sideways = sideways;
                app.look = TerminalLook::Paper;
                app.settle_scale(&context);
                if sideways {
                    assert!(
                        app.columns >= SIDEWAYS_COLUMNS || app.scale == TextScale::STEPS[0],
                        "{} sideways gives {} columns at {:?}",
                        profile.id,
                        app.columns,
                        app.scale
                    );
                }
                for scale in TextScale::STEPS {
                    app.scale = scale;
                    let (columns, rows) = app.grid(&context);
                    let label = format!(
                        "{} {orientation:?} interface {interface:?} terminal {scale:?}",
                        profile.id
                    );
                    assert!(columns > 0 && rows > 0, "{label}: no grid");
                    app.rows = vec!["█".repeat(usize::from(columns) + 8); usize::from(rows) + 4];
                    app.styles = Vec::new();
                    let screen = app.screen();
                    // A reading screen is drawn without the status band.
                    let chrome = Chrome::with_back(true);
                    let layout = screen.layout_with(&page, &chrome);
                    let grid = layout
                        .nodes
                        .iter()
                        .find(|node| node.kind == kobo_ui::LayoutKind::TerminalGrid)
                        .expect("a terminal");
                    assert_eq!(
                        grid.text_lines.len(),
                        usize::from(rows),
                        "{label}: rows laid out"
                    );
                    assert_eq!(
                        grid.text_lines[0].chars().count(),
                        usize::from(columns),
                        "{label}: columns laid out"
                    );
                    let mut surface = kobo_ui::Surface::new(
                        usize::try_from(page.width).expect("a width"),
                        usize::try_from(page.height).expect("a height"),
                    );
                    kobo_ui::render_with(&screen, &page, &chrome, &mut surface, None);
                    // A row in the middle, clear of the bar that is drawn
                    // over the top rows when it is called back.
                    let y = usize::try_from(grid.rect.y + grid.rect.height / 2).expect("a row");
                    let inked = (0..surface.width)
                        .rev()
                        .find(|&x| surface.pixels[y * surface.width + x] == 0)
                        .expect("ink");
                    let right = usize::try_from(grid.rect.x + grid.rect.width).expect("an edge");
                    let cell =
                        usize::try_from(grid.rect.width).expect("a width") / usize::from(columns);
                    assert!(
                        inked + 1 + cell >= right,
                        "{label}: a full row ends at {inked}, the terminal at {right}"
                    );
                }
            }
        }
    }

    /// On this panel, both ways up and at every terminal size, the dots menu
    /// over the terminal keeps its words inside its rows and itself inside
    /// the panel. The terminal is a reading screen, so a menu's rows are set
    /// in the book's face at the terminal's size; they were measured in the
    /// interface's, and sideways on a Clara "Turn the other way" ran past the
    /// menu's right edge.
    fn the_dots_menu_fits_one_panel(profile: &kobo_profile::DeviceProfile, base: DisplayMetrics) {
        for sideways in [false, true] {
            let page = base.oriented(if sideways {
                Orientation::Landscape
            } else {
                Orientation::Portrait
            });
            let runner = kobo_sdk::AppRunner::with_metrics(Paperterm::default(), base);
            let context = runner.context();
            for scale in TextScale::STEPS {
                let mut app = typing();
                app.sideways = sideways;
                app.settle_scale(&context);
                app.scale = scale;
                app.more_open = true;
                let label = format!("{} sideways={sideways} terminal {scale:?}", profile.id);
                // As the runtime shows it: the bar the menu hangs from stays
                // drawn while the menu is open.
                let chrome = Chrome::with_back(true);
                let screen = kobo_ui::ensure_way_back_revealed(
                    app.screen(),
                    &chrome,
                    "paperterm",
                    kobo_ui::TopBarState::Hidden,
                );
                let layout = screen.layout_with(&page, &chrome);
                let frame = layout
                    .nodes
                    .iter()
                    .find(|node| node.kind == kobo_ui::LayoutKind::Overlay)
                    .expect("the menu")
                    .rect;
                assert!(
                    frame.x >= 0
                        && frame.y >= 0
                        && frame.x + frame.width <= page.width
                        && frame.y + frame.height <= page.height,
                    "{label}: the menu at {frame:?} leaves the panel"
                );
                let titles: Vec<_> = layout
                    .nodes
                    .iter()
                    .filter(|node| node.kind == kobo_ui::LayoutKind::RowTitle)
                    .collect();
                assert_eq!(titles.len(), app.more_items().len(), "{label}: rows");
                kobo_ui::with_reading_scale(scale, || {
                    for title in &titles {
                        for line in &title.text_lines {
                            let wide = kobo_ui::measure_text_in(
                                line,
                                kobo_ui::FontSize::Body,
                                kobo_ui::Face::Reading,
                            )
                            .0;
                            assert!(
                                wide <= title.rect.width
                                    && title.rect.x + wide <= frame.x + frame.width,
                                "{label}: {line:?} is {wide} wide in a row of {} at {}",
                                title.rect.width,
                                title.rect.x
                            );
                        }
                    }
                });
                let issues = screen.diagnostics(&page, &chrome).issues;
                assert!(issues.is_empty(), "{label}: {issues:?}");
            }
        }
    }

    fn screens_fit_one_panel(profile: &kobo_profile::DeviceProfile) {
        let base = DisplayMetrics {
            width: i32::try_from(profile.width).expect("profile width"),
            height: i32::try_from(profile.height).expect("profile height"),
            pixels_per_inch: i32::from(profile.pixels_per_inch),
            text_scale: kobo_ui::TextScale::Default,
        };
        kobo_text::install(base).expect("the bundled faces load");
        terminal_fills_one_panel(profile, base);
        the_dots_menu_fits_one_panel(profile, base);
        for text_scale in kobo_ui::TextScale::STEPS {
            let metrics = DisplayMetrics {
                width: i32::try_from(profile.width).expect("profile width"),
                height: i32::try_from(profile.height).expect("profile height"),
                pixels_per_inch: i32::from(profile.pixels_per_inch),
                text_scale,
            };
            let _runner = kobo_sdk::AppRunner::with_metrics(Paperterm::default(), metrics);
            for view in [
                View::Welcome,
                View::Setup,
                View::Trust,
                View::Start,
                View::Preview,
                View::Address,
                View::Code,
                View::Watching,
            ] {
                for form_error in [
                    None,
                    Some("Use a name or IP address, for example laptop:9332."),
                    Some("Enter the six letters and numbers from your computer."),
                    Some("Saved pairing could not be read. You can enter it again."),
                ] {
                    let app = Paperterm {
                        view,
                        form_error,
                        ..Paperterm::default()
                    };
                    let diagnostics = app.screen().diagnostics(&metrics, &Chrome::measuring(true));
                    assert!(
                        diagnostics.issues.is_empty(),
                        "{} {text_scale:?} {view:?}: {:?}",
                        profile.id,
                        diagnostics.issues
                    );
                }
            }
        }
    }
    #[test]
    fn a_refused_address_is_said_in_the_fields_hint_without_moving_the_field_or_the_keys() {
        let metrics = DisplayMetrics {
            text_scale: kobo_ui::TextScale::Largest,
            ..kobo_ui::CLARA_BW_METRICS
        };
        let _runner = kobo_sdk::AppRunner::with_metrics(Paperterm::default(), metrics);
        let place = |form_error| {
            let app = Paperterm {
                view: View::Address,
                form_error,
                ..Paperterm::default()
            };
            let screen = app.screen();
            let field = screen.nodes.iter().find_map(|node| match node {
                kobo_ui::Node::Field {
                    label,
                    hint,
                    error,
                    kind,
                    ..
                } => Some((label.clone(), hint.clone(), error.clone(), *kind)),
                _ => None,
            });
            let layout = screen.layout_with(&metrics, &Chrome::measuring(true));
            (
                field,
                layout.rect_of_action(action_id("address")),
                layout.rect_of_action(action_id(KB_ENTER)),
            )
        };
        let (calm, calm_field, calm_enter) = place(None);
        let (refused, refused_field, refused_enter) =
            place(Some("Use a name or IP address, for example laptop:9332."));
        let (label, hint, error, kind) = refused.expect("a field");
        assert_eq!(label.as_deref(), Some("Address"));
        assert!(hint.is_some_and(|hint| hint.contains("kobo stream init")));
        assert_eq!(
            error.as_deref(),
            Some("Use a name or IP address, for example laptop:9332.")
        );
        assert_eq!(kind, kobo_sdk::FieldKind::Address);
        assert!(calm.expect("a field").2.is_none());
        assert_eq!(calm_field, refused_field, "the field moved");
        assert_eq!(calm_enter, refused_enter, "the keys moved");
    }

    #[test]
    fn pairing_errors_preserve_typed_values_and_do_not_start_requests() {
        let mut app = Paperterm {
            view: View::Address,
            keyboard: Keyboard::with_text("http://bad/path"),
            ..Paperterm::default()
        };
        let mut context = Context::default();
        app.on_action(&mut context, action_id(KB_ENTER));
        assert_eq!(app.view, View::Address);
        assert_eq!(app.keyboard.text(), "http://bad/path");
        assert!(app.form_error.is_some());
        app.keyboard = Keyboard::with_text("Laptop");
        app.on_action(&mut context, action_id(KB_ENTER));
        assert_eq!(app.view, View::Code);
        assert_eq!(app.address, "laptop:9332");
        app.keyboard = Keyboard::with_text("ab&123");
        app.on_action(&mut context, action_id(KB_ENTER));
        assert_eq!(app.view, View::Code);
        assert_eq!(app.keyboard.text(), "ab&123");
        assert!(!context.commands().iter().any(|command| matches!(
            command,
            Command::Spawn { .. } | Command::Store(StoreRequest::Save { .. })
        )));
        app.on_action(&mut context, action_id("edit-address"));
        assert_eq!(app.view, View::Address);
        assert_eq!(app.keyboard.text(), "laptop:9332");
        app.on_action(&mut context, action_id(KB_ENTER));
        assert_eq!(app.view, View::Code);
        assert_eq!(app.keyboard.text(), "ab&123");
        app.keyboard = Keyboard::with_text("ABC234");
        app.on_action(&mut context, action_id(KB_ENTER));
        assert_eq!(app.code, "abc234");
        assert_eq!(app.view, View::Watching);
        assert!(app.form_error.is_none());
    }
    #[test]
    fn unreadable_saved_pairing_is_preserved_without_network_requests() {
        let mut app = Paperterm::default();
        let mut context = Context::default();
        app.on_store(
            &mut context,
            StoreResult::Loaded {
                key: PAIRING.into(),
                value: Some(b"host/path\nabc123".to_vec()),
            },
        );
        assert_eq!(app.view, View::Welcome);
        assert!(app.form_error.is_some());
        assert!(!context.commands().iter().any(|command| matches!(
            command,
            Command::Spawn { .. } | Command::Store(StoreRequest::Save { .. })
        )));
    }
    #[test]
    fn a_pairing_that_never_connected_says_not_connected_yet_rather_than_lost() {
        let mut app = Paperterm {
            view: View::Watching,
            address: "host:9332".to_owned(),
            code: "abc123".to_owned(),
            ..Paperterm::default()
        };
        let mut context = Context::default();
        app.hello(&mut context);
        let lease = app.lease_task.expect("a lease request");
        app.on_task(
            &mut context,
            lease,
            TaskOutcome::Failed(kobo_sdk::TaskError::Unreachable),
        );
        assert_eq!(app.failure.as_deref(), Some(NOT_YET));
        assert_eq!(app.connection_label(), "Not connected");
        let shown = format!("{:?}", app.screen());
        assert!(!shown.contains("Connection lost"), "{shown}");
    }
    #[test]
    fn a_saved_pairing_that_cannot_reach_its_computer_does_not_give_first_pairing_advice() {
        let mut app = Paperterm::default();
        let mut context = Context::default();
        app.on_store(
            &mut context,
            StoreResult::Loaded {
                key: PAIRING.into(),
                value: Some(b"laptop:9332\nabc234".to_vec()),
            },
        );
        assert_eq!(app.view, View::Watching);
        let lease = app.lease_task.expect("a lease request");
        app.on_task(
            &mut context,
            lease,
            TaskOutcome::Failed(kobo_sdk::TaskError::Unreachable),
        );
        assert_eq!(app.failure.as_deref(), Some(NOT_ANSWERING));
        assert_eq!(app.connection_label(), "Not connected");
        let shown = format!("{:?}", app.screen());
        assert!(!shown.contains("reopen Cobalt"), "{shown}");
    }
    /// The URLs of every request `context` holds, in the order sent.
    fn fetched(context: &Context) -> Vec<String> {
        context
            .commands()
            .iter()
            .filter_map(|command| match command {
                Command::Spawn {
                    work: Task::Fetch { url, .. },
                    ..
                } => Some(url.clone()),
                _ => None,
            })
            .collect()
    }

    /// Paperterm opened on what the computer wrote: `pairing`, and `hosts`
    /// when there is a hosts record.
    fn opened_on(pairing: &[u8], hosts: Option<&[u8]>) -> (Paperterm, Context) {
        let mut app = Paperterm::default();
        let mut context = Context::default();
        app.on_start(&mut context);
        app.on_store(
            &mut context,
            StoreResult::Loaded {
                key: HOSTS.into(),
                value: hosts.map(<[u8]>::to_vec),
            },
        );
        app.on_store(
            &mut context,
            StoreResult::Loaded {
                key: PAIRING.into(),
                value: Some(pairing.to_vec()),
            },
        );
        (app, context)
    }

    const AT_HOME: &str = "192.168.1.20:9332";
    const ANYWHERE: &str = "studio.example.ts.net:9332";

    fn both_hosts() -> String {
        format!("{AT_HOME}\n{ANYWHERE}")
    }

    #[test]
    fn a_pairing_written_before_there_were_two_hosts_dials_its_one_host_as_before() {
        let (mut app, mut context) = opened_on(b"192.168.1.20:9332\nabc234", None);
        let lease = app.lease_task.expect("a lease request");
        assert!(fetched(&context)[0].starts_with("https://192.168.1.20:9332/lease?"));
        app.on_task(
            &mut context,
            lease,
            TaskOutcome::Failed(kobo_sdk::TaskError::Unreachable),
        );
        assert_eq!(app.failure.as_deref(), Some(NOT_ANSWERING));
        assert_eq!(fetched(&context).len(), 1, "there is no other host to try");
    }

    #[test]
    fn the_record_an_older_paperterm_reads_is_the_same_for_a_pairing_with_two_hosts() {
        // An older Paperterm never asks for the hosts record, so it opens on
        // the pairing alone, and that is unchanged: one host, then the code.
        let pairing = format!("{AT_HOME}\nabc234");
        let (address, code) = pairing.split_once('\n').expect("two lines");
        assert_eq!(pairing::address(address).as_deref(), Some(AT_HOME));
        assert_eq!(pairing::code(code).as_deref(), Some("abc234"));
        let (app, context) = opened_on(pairing.as_bytes(), Some(both_hosts().as_bytes()));
        assert!(app.lease_task.is_some());
        assert!(fetched(&context)[0].starts_with(&format!("https://{AT_HOME}/lease?")));
    }

    #[test]
    fn a_computer_that_is_not_at_its_first_host_is_asked_at_the_other_at_once() {
        let pairing = format!("{AT_HOME}\nabc234");
        let (mut app, mut context) = opened_on(pairing.as_bytes(), Some(both_hosts().as_bytes()));
        let lease = app.lease_task.expect("a lease request");
        app.on_task(
            &mut context,
            lease,
            TaskOutcome::Failed(kobo_sdk::TaskError::Unreachable),
        );
        assert_eq!(
            app.failure, None,
            "nothing is said while the other host is asked"
        );
        assert!(app.nap.is_none(), "the other host is asked without a pause");
        let urls = fetched(&context);
        assert!(
            urls[1].starts_with(&format!("https://{ANYWHERE}/lease?")),
            "{urls:?}"
        );
        let lease = app.lease_task.expect("a lease request at the other host");
        app.on_task(
            &mut context,
            lease,
            TaskOutcome::Completed(br#"{"lease":7}"#.to_vec()),
        );
        // The host that answered is first from now on, here and next time.
        assert!(context.commands().iter().any(|command| matches!(
            command,
            Command::Store(StoreRequest::Save { key, value })
                if key == HOSTS && value == format!("{ANYWHERE}\n{AT_HOME}").as_bytes()
        )));
        let urls = fetched(&context);
        assert!(
            urls[2].starts_with(&format!("https://{ANYWHERE}/hello?")),
            "{urls:?}"
        );
        let (app, context) = opened_on(
            pairing.as_bytes(),
            Some(format!("{ANYWHERE}\n{AT_HOME}").as_bytes()),
        );
        assert!(app.lease_task.is_some());
        assert!(fetched(&context)[0].starts_with(&format!("https://{ANYWHERE}/lease?")));
    }

    #[test]
    fn a_refused_code_or_a_slow_computer_is_never_taken_to_the_other_host() {
        let pairing = format!("{AT_HOME}\nabc234");
        for (error, said) in [
            (kobo_sdk::TaskError::Unauthorized, CODE_REFUSED),
            (kobo_sdk::TaskError::TimedOut, NOT_ANSWERING),
        ] {
            let (mut app, mut context) =
                opened_on(pairing.as_bytes(), Some(both_hosts().as_bytes()));
            let lease = app.lease_task.expect("a lease request");
            app.on_task(&mut context, lease, TaskOutcome::Failed(error));
            assert_eq!(app.failure.as_deref(), Some(said), "{error:?}");
            assert_eq!(fetched(&context).len(), 1, "{error:?}");
        }
    }

    #[test]
    fn a_reader_still_waking_its_radio_asks_the_same_host_again() {
        let pairing = format!("{AT_HOME}\nabc234");
        let (mut app, mut context) = opened_on(pairing.as_bytes(), Some(both_hosts().as_bytes()));
        let lease = app.lease_task.expect("a lease request");
        app.on_task(
            &mut context,
            lease,
            TaskOutcome::Failed(kobo_sdk::TaskError::Offline),
        );
        assert_eq!(app.failure, None);
        let urls = fetched(&context);
        assert!(
            urls[1].starts_with(&format!("https://{AT_HOME}/lease?")),
            "{urls:?}"
        );
        // That second attempt, if the host is then not there, still moves on.
        let lease = app.lease_task.expect("a second lease request");
        app.on_task(
            &mut context,
            lease,
            TaskOutcome::Failed(kobo_sdk::TaskError::Unreachable),
        );
        assert!(fetched(&context)[2].starts_with(&format!("https://{ANYWHERE}/lease?")));
    }

    #[test]
    fn when_neither_host_answers_it_is_said_once_and_the_next_try_starts_at_the_first() {
        let pairing = format!("{AT_HOME}\nabc234");
        let (mut app, mut context) = opened_on(pairing.as_bytes(), Some(both_hosts().as_bytes()));
        for _ in 0..2 {
            let lease = app.lease_task.expect("a lease request");
            app.on_task(
                &mut context,
                lease,
                TaskOutcome::Failed(kobo_sdk::TaskError::Unreachable),
            );
        }
        assert_eq!(app.failure.as_deref(), Some(NOT_ANSWERING));
        let nap = app.nap.expect("a pause before trying again");
        app.on_task(&mut context, nap, TaskOutcome::Completed(Vec::new()));
        let urls = fetched(&context);
        assert_eq!(urls.len(), 3, "{urls:?}");
        assert!(
            urls[2].starts_with(&format!("https://{AT_HOME}/lease?")),
            "{urls:?}"
        );
    }

    #[test]
    fn a_hosts_record_from_another_computer_is_not_dialled() {
        let (mut app, mut context) = opened_on(
            b"laptop:9332\nabc234",
            Some(b"10.0.0.4:9332\nother.example.ts.net:9332"),
        );
        let lease = app.lease_task.expect("a lease request");
        app.on_task(
            &mut context,
            lease,
            TaskOutcome::Failed(kobo_sdk::TaskError::Unreachable),
        );
        let urls = fetched(&context);
        assert_eq!(urls.len(), 1, "{urls:?}");
        assert!(urls[0].starts_with("https://laptop:9332/lease?"));
    }

    #[test]
    fn a_pairing_typed_on_the_reader_dials_only_the_host_typed() {
        let pairing = format!("{AT_HOME}\nabc234");
        let (mut app, mut context) = opened_on(pairing.as_bytes(), Some(both_hosts().as_bytes()));
        app.on_action(&mut context, action_id(REPAIR));
        app.keyboard = Keyboard::with_text(AT_HOME);
        app.on_action(&mut context, action_id(KB_ENTER));
        app.keyboard = Keyboard::with_text("xyz789");
        app.on_action(&mut context, action_id(KB_ENTER));
        let lease = app.lease_task.expect("a lease request");
        app.on_task(
            &mut context,
            lease,
            TaskOutcome::Failed(kobo_sdk::TaskError::Unreachable),
        );
        let urls = fetched(&context);
        assert!(urls.last().is_some_and(|url| url.contains("token=xyz789")));
        assert!(!urls
            .iter()
            .any(|url| url.contains(ANYWHERE) && url.contains("xyz789")));
    }

    #[test]
    fn a_first_pairing_menu_does_not_mention_a_saved_connection() {
        let mut app = Paperterm {
            view: View::PairingMenu,
            address: "laptop:9332".to_owned(),
            pairing_read: PairingRead::Available,
            pairing_to_verify: true,
            ..Paperterm::default()
        };
        let shown = format!("{:?}", app.screen());
        assert!(shown.contains("Waiting for this computer"), "{shown}");
        assert!(!shown.contains("saved connection"), "{shown}");
        app.pairing_saved = Some("old:9332\nabc234".to_owned());
        let shown = format!("{:?}", app.screen());
        assert!(
            shown.contains("saved connection has not been changed"),
            "{shown}"
        );
    }
    #[test]
    fn the_back_arrow_walks_the_help_steps_and_leaves_the_pairing_menu() {
        let mut app = Paperterm {
            view: View::Start,
            ..Paperterm::default()
        };
        let mut context = Context::default();
        for expected in [View::Trust, View::Setup, View::Welcome] {
            app.on_action(&mut context, ActionId::BACK);
            assert_eq!(app.view, expected);
        }
        app.view = View::PairingMenu;
        app.menu_return = View::Ended;
        app.on_action(&mut context, ActionId::BACK);
        assert_eq!(app.view, View::Ended);
    }
    #[test]
    fn a_refused_code_is_named_as_the_code_whatever_has_happened_before() {
        let mut app = Paperterm {
            view: View::Watching,
            address: "host:9332".to_owned(),
            code: "abc123".to_owned(),
            reached: Reached::Before,
            ..Paperterm::default()
        };
        let mut context = Context::default();
        app.hello(&mut context);
        let lease = app.lease_task.expect("a lease request");
        app.on_task(
            &mut context,
            lease,
            TaskOutcome::Failed(kobo_sdk::TaskError::Unauthorized),
        );
        assert_eq!(app.failure.as_deref(), Some(CODE_REFUSED));
    }
    #[test]
    fn connection_labels_distinguish_modes_and_recovery() {
        let mut app = Paperterm {
            view: View::Watching,
            ..Paperterm::default()
        };
        assert_eq!(app.connection_label(), "Connecting");
        app.session = Some(1);
        for (input, label) in [
            (Input::None, "Read only"),
            (Input::Controls, "Controls"),
            (Input::Full, "Keyboard"),
        ] {
            app.input = input;
            assert_eq!(app.connection_label(), format!("Connected · {label}"));
        }
        app.failure = Some(NOT_YET.into());
        assert_eq!(app.connection_label(), "Not connected · Keyboard");
        app.reached = Reached::Before;
        app.failure = Some(OFF_AIR.into());
        assert_eq!(app.connection_label(), "Reconnecting · Keyboard");
        app.input_notice = Some(INPUT_UNCERTAIN.into());
        assert_eq!(app.connection_label(), "Input paused · Keyboard");
        app.view = View::Ended;
        assert_eq!(app.connection_label(), "Session ended");
    }
    #[test]
    fn failed_pairing_read_can_retry_or_continue_without_overwriting_storage() {
        for temporary in [false, true] {
            let mut app = Paperterm::default();
            let mut context = Context::default();
            app.on_store(
                &mut context,
                StoreResult::Denied(kobo_sdk::StoreError::Unwritable),
            );
            assert_eq!(app.view, View::LoadFailed);
            if temporary {
                app.on_action(&mut context, action_id("temporary-pairing"));
                assert_eq!(app.view, View::Welcome);
                app.address = "host:9332".into();
                app.code = "abc234".into();
                app.save_pairing(&mut context);
                assert_eq!(app.pairing_read, PairingRead::Temporary);
                assert!(!context
                    .commands()
                    .iter()
                    .any(|command| matches!(command, Command::Store(StoreRequest::Save { .. }))));
            } else {
                app.on_action(&mut context, action_id(RETRY_LOAD));
                assert_eq!(app.view, View::Opening);
                app.on_store(
                    &mut context,
                    StoreResult::Loaded {
                        key: PAIRING.into(),
                        value: None,
                    },
                );
                assert_eq!(app.view, View::Welcome);
            }
        }
    }
    #[test]
    fn pairing_writes_are_serialized_and_only_acknowledge_their_own_snapshot() {
        let mut app = Paperterm {
            pairing_read: PairingRead::Available,
            address: "first:9332".into(),
            code: "abc234".into(),
            ..Paperterm::default()
        };
        let mut context = Context::default();
        app.save_pairing(&mut context);
        app.address = "second:9332".into();
        app.save_pairing(&mut context);
        assert_eq!(app.pairing_writing.as_deref(), Some("first:9332\nabc234"));
        app.on_store(
            &mut context,
            StoreResult::Saved {
                key: PAIRING.into(),
            },
        );
        assert_eq!(app.pairing_saved.as_deref(), Some("first:9332\nabc234"));
        assert_eq!(app.pairing_writing.as_deref(), Some("second:9332\nabc234"));
        app.on_store(
            &mut context,
            StoreResult::Denied(kobo_sdk::StoreError::Unwritable),
        );
        assert!(app.pairing_save_failed);
        assert_eq!(app.pairing_saved.as_deref(), Some("first:9332\nabc234"));
        app.view = View::PairingMenu;
        app.viewport = (75, 25);
        assert_eq!(
            app.grid(&context),
            (75, 25),
            "menus must retain a valid host grid"
        );
        app.on_action(&mut context, action_id(RETRY_PAIRING));
        assert_eq!(app.pairing_writing.as_deref(), Some("second:9332\nabc234"));
        app.on_store(
            &mut context,
            StoreResult::Saved {
                key: PAIRING.into(),
            },
        );
        assert_eq!(app.pairing_saved.as_deref(), Some("second:9332\nabc234"));
        assert!(app.pairing_writing.is_none());
        assert!(!app.pairing_save_failed);
    }
    #[test]
    fn pairing_storage_recovery_screens_fit_all_text_sizes() {
        for text_scale in kobo_ui::TextScale::STEPS {
            let metrics = DisplayMetrics {
                text_scale,
                ..CLARA_BW_METRICS
            };
            let _runner = kobo_sdk::AppRunner::with_metrics(Paperterm::default(), metrics);
            for view in [View::LoadFailed, View::PairingMenu, View::Watching] {
                let app = Paperterm {
                    view,
                    pairing_read: PairingRead::Available,
                    address: "laptop.local:9332".into(),
                    pairing_save_failed: true,
                    session: Some(1),
                    input: Input::Full,
                    keyboard_open: true,
                    rows: vec!["terminal".into(); 64],
                    ..Paperterm::default()
                };
                let diagnostic = app.screen().diagnostics(&metrics, &Chrome::measuring(true));
                assert!(
                    diagnostic.issues.is_empty(),
                    "{view:?} {text_scale:?}: {:?}",
                    diagnostic.issues
                );
            }
        }
    }
    #[test]
    fn a_pairing_that_was_not_saved_is_an_error_banner_carrying_retry_saving_and_nothing_else_retries(
    ) {
        let failed = Paperterm {
            view: View::PairingMenu,
            pairing_read: PairingRead::Available,
            address: "laptop.local:9332".into(),
            pairing_save_failed: true,
            ..Paperterm::default()
        };
        let screen = failed.screen();
        let banners: Vec<_> = screen
            .nodes
            .iter()
            .filter_map(|node| match node {
                kobo_ui::Node::Banner { level, action, .. } => Some((*level, action.clone())),
                _ => None,
            })
            .collect();
        assert_eq!(banners.len(), 1, "{:?}", screen.nodes);
        let (level, action) = &banners[0];
        assert_eq!(*level, BannerLevel::Error);
        let action = action.as_ref().expect("the banner carries the retry");
        assert_eq!(action.action, action_id(RETRY_PAIRING));
        assert_eq!(action.label, "Retry saving");
        assert!(
            !screen.nodes.iter().any(|node| matches!(
                node,
                kobo_ui::Node::Button { action, .. } if *action == action_id(RETRY_PAIRING)
            )),
            "no loose Retry saving button under the words"
        );
        for writing in [true, false] {
            let calm = Paperterm {
                view: View::PairingMenu,
                pairing_read: PairingRead::Available,
                pairing_writing: writing.then(|| "laptop.local:9332\nabc234".to_owned()),
                ..Paperterm::default()
            };
            assert!(
                !calm
                    .screen()
                    .nodes
                    .iter()
                    .any(|node| matches!(node, kobo_ui::Node::Banner { .. })),
                "progress and success keep their plain sentences"
            );
        }
    }
    #[test]
    fn new_pairing_is_saved_only_after_host_verification_and_not_retried_by_resize() {
        let old = "old:9332\nabc234";
        let mut app = Paperterm {
            view: View::Watching,
            address: "new:9332".into(),
            code: "def567".into(),
            pairing_saved: Some(old.into()),
            pairing_read: PairingRead::Available,
            pairing_to_verify: true,
            ..Paperterm::default()
        };
        let mut context = Context::default();
        app.handle_hello(
            &mut context,
            TaskOutcome::Failed(kobo_sdk::TaskError::Unreachable),
        );
        assert_eq!(app.pairing_saved.as_deref(), Some(old));
        assert!(app.pairing_writing.is_none());
        assert!(app.pairing_to_verify);
        app.handle_hello(
            &mut context,
            TaskOutcome::Completed(br#"{"session":1,"input":"full"}"#.to_vec()),
        );
        assert_eq!(app.pairing_writing.as_deref(), Some("new:9332\ndef567"));
        app.on_store(
            &mut context,
            StoreResult::Denied(kobo_sdk::StoreError::Unwritable),
        );
        app.handle_hello(
            &mut context,
            TaskOutcome::Completed(br#"{"session":1,"input":"full"}"#.to_vec()),
        );
        assert!(
            app.pairing_writing.is_none(),
            "a resize must not retry a failed save"
        );
        assert!(app.pairing_save_failed);
        assert_eq!(app.pairing_saved.as_deref(), Some(old));
    }
    #[test]
    fn paired_start_measures_grid_and_asks_the_host() {
        let mut app = Paperterm::default();
        let mut context = Context::default();
        app.on_store(
            &mut context,
            StoreResult::Loaded {
                key: PAIRING.to_owned(),
                value: Some(b"host:9332\nabc123".to_vec()),
            },
        );
        assert!(context.commands().iter().any(|command| matches!(command, Command::Spawn { work: Task::Fetch { url, .. }, .. } if url.contains("/lease?token=abc123"))));
    }

    #[test]
    fn initial_hidden_keyboard_hello_is_host_valid_and_reaches_stable_polling() {
        let mut app = Paperterm::default();
        let mut context = Context::default();
        app.on_store(
            &mut context,
            StoreResult::Loaded {
                key: PAIRING.to_owned(),
                value: Some(b"host:9332\nabc123".to_vec()),
            },
        );
        let lease_task = app.lease_task.expect("lease task");
        app.on_task(
            &mut context,
            lease_task,
            TaskOutcome::Completed(br#"{"lease":7}"#.to_vec()),
        );
        let url = context
            .commands()
            .iter()
            .find_map(|command| match command {
                Command::Spawn {
                    work: Task::Fetch { url, .. },
                    ..
                } if url.contains("/hello?") => Some(url),
                _ => None,
            })
            .expect("initial hello");
        assert_host_valid(grid_from_url(url), "Clara BW hidden-keyboard hello");
        assert!(url.contains("lease=7"));

        let hello = app.hello.expect("hello task");
        app.on_task(
            &mut context,
            hello,
            TaskOutcome::Completed(br#"{"session":42,"input":"full"}"#.to_vec()),
        );
        assert_eq!(app.view, View::Watching);
        assert_eq!(app.session, Some(42));
        assert!(!app.keyboard_open);
        assert!(app.hello.is_none());
        assert!(
            app.poll.is_some(),
            "valid hello did not reach stable polling"
        );
    }

    #[test]
    fn every_profile_negotiates_host_valid_hidden_controls_and_keyboard_grids() {
        for profile in kobo_profile::SUPPORTED_PROFILES {
            for text_scale in kobo_ui::TextScale::STEPS {
                let metrics = DisplayMetrics {
                    width: i32::try_from(profile.width).expect("profile width"),
                    height: i32::try_from(profile.height).expect("profile height"),
                    pixels_per_inch: i32::from(profile.pixels_per_inch),
                    text_scale,
                }
                .oriented(Orientation::Portrait);
                // Use the shipped fonts, not bitmap fallback geometry.
                let _runner = kobo_sdk::AppRunner::with_metrics(Paperterm::default(), metrics);
                let hidden = Paperterm::grid_for(Input::Full, false, &metrics);
                let controls = Paperterm::grid_for(Input::Controls, false, &metrics);
                let open = Paperterm::grid_for(Input::Full, true, &metrics);
                for (state, grid) in [
                    ("initial", Paperterm::grid_for(Input::None, false, &metrics)),
                    ("hidden", hidden),
                    ("controls", controls),
                    ("open", open),
                ] {
                    assert_host_valid(grid, &format!("{} {text_scale:?} {state}", profile.id));
                }
                assert_eq!(hidden.0, open.0, "{} columns", profile.id);
                // Large panels may reach the 64-row protocol bound in either state.
                assert!(hidden.1 >= open.1, "{} keyboard rows", profile.id);
                assert!(hidden.1 >= controls.1, "{} control rows", profile.id);
                if profile.id == "clara-bw-391" && text_scale == kobo_ui::TextScale::Default {
                    assert!(
                        (70..=80).contains(&hidden.0),
                        "portrait terminal density: {hidden:?}"
                    );
                    assert!(hidden.1 > open.1);
                }
            }
        }
    }
    #[test]
    fn changed_rows_repaint_but_an_empty_poll_does_not() {
        let mut app = Paperterm {
            session: Some(4),
            view: View::Watching,
            ..Paperterm::default()
        };
        assert_eq!(
            app.parse_screen(
                br#"{"seq":1,"rows":[{"y":0,"cells":"hello","cursor":5}],"ended":false,"exit":null}"#
            ),
            Some(true)
        );
        assert_eq!(
            app.parse_screen(br#"{"seq":1,"rows":[],"ended":false,"exit":null}"#),
            Some(false)
        );
    }

    #[test]
    fn full_input_starts_with_the_keyboard_hidden_and_the_larger_canvas() {
        for metrics in [
            CLARA_BW_METRICS,
            CLARA_BW_METRICS.oriented(Orientation::Landscape),
        ] {
            let closed = Paperterm::grid_for(Input::Full, false, &metrics);
            let open = Paperterm::grid_for(Input::Full, true, &metrics);
            assert_eq!(closed.0, open.0);
            assert!(
                closed.1 > open.1,
                "{}x{} did not return the hidden keyboard space to the terminal",
                metrics.width,
                metrics.height
            );

            let app = Paperterm {
                view: View::Watching,
                input: Input::Full,
                ..Paperterm::default()
            };
            let layout = app.screen().layout_with(&metrics, &Chrome::measuring(true));
            assert!(layout.rect_of_action(action_id(TOGGLE_KEYBOARD)).is_some());
            assert!(layout.rect_of_action(action_id("kb.r0c0")).is_none());
        }
    }

    #[test]
    fn keyboard_toggle_renegotiates_without_replacing_terminal_state() {
        let rows = vec!["first".to_owned(), "second".to_owned()];
        let cursor = Some(Caret::new(1, 3));
        let mut app = Paperterm {
            view: View::Watching,
            input: Input::Full,
            rows: rows.clone(),
            cursor,
            session: Some(41),
            lease: Some(1),
            sequence: 19,
            ..Paperterm::default()
        };
        let _changed = app.keys.press(action_id("term.ctrl"));
        let mut context = Context::default();

        app.on_action(&mut context, action_id(TOGGLE_KEYBOARD));
        assert!(app.keyboard_open);
        assert_retained_rows(&app.rows, &rows);
        assert_eq!(app.cursor, cursor);
        assert_eq!(app.session, Some(41));
        assert_eq!(app.sequence, 19);
        assert!(app.keys.is_control());
        let open_grid = app.hello_grid.expect("opening keys renegotiates");
        assert_host_valid(open_grid, "open keyboard");
        assert!(app
            .screen()
            .layout_with(
                &CLARA_BW_METRICS.oriented(Orientation::Landscape),
                &Chrome::measuring(true),
            )
            .rect_of_action(action_id("kb.r0c0"))
            .is_some());

        let hello = app.hello.expect("open-grid hello");
        app.on_task(
            &mut context,
            hello,
            TaskOutcome::Completed(br#"{"session":41,"input":"full"}"#.to_vec()),
        );
        assert_eq!(app.session, Some(41));
        assert_eq!(app.sequence, 19);
        let poll = app.poll.expect("poll resumes after resize");

        app.on_action(&mut context, action_id(TOGGLE_KEYBOARD));
        assert!(!app.keyboard_open);
        let close_hello = app.hello.expect("close-grid hello starts immediately");
        assert!(app.poll.is_none());
        assert!(context.commands().contains(&Command::Cancel(poll)));
        let closed_grid = app.hello_grid.expect("closing keys renegotiates");
        assert_host_valid(closed_grid, "closed keyboard");
        assert_eq!(closed_grid.0, open_grid.0);
        assert!(closed_grid.1 > open_grid.1);
        let retained = app.rows.clone();
        app.on_task(
            &mut context,
            poll,
            TaskOutcome::Completed(
                br#"{"seq":20,"rows":[{"y":0,"cells":"obsolete"}],"ended":false}"#.to_vec(),
            ),
        );
        assert_eq!(app.rows, retained, "obsolete poll changed resized rows");
        assert_eq!(app.hello, Some(close_hello));
        app.on_task(
            &mut context,
            close_hello,
            TaskOutcome::Completed(br#"{"session":41,"input":"full"}"#.to_vec()),
        );
        assert!(app.poll.is_some(), "resized polling did not resume");
        assert_retained_rows(&app.rows, &rows);
        assert_eq!(app.cursor, cursor);
        assert_eq!(app.session, Some(41));
        assert_eq!(app.sequence, 19);
        assert!(app.keys.is_control());
    }

    /// A recorded screen of a coding assistant, with a block logo, box
    /// panels, braille, colours and every style, goes from the computer's
    /// terminal through the wire to the panel. On a colour panel the logo
    /// and fields keep their colours; on a grey one they are greys.
    #[test]
    fn a_rich_screen_from_the_computer_is_drawn_in_colour_or_in_greys() {
        let page = CLARA_BW_METRICS.oriented(Orientation::Landscape);
        let grid = Paperterm::grid_for(Input::Full, false, &page);
        let host = kobo_stream::Session::new(kobo_stream::Grid {
            columns: grid.0,
            rows: grid.1,
        });
        host.set_rich(true);
        host.feed(include_bytes!("../fixtures/rich-terminal.ansi"));
        let mut app = Paperterm {
            view: View::Watching,
            input: Input::Full,
            session: Some(41),
            lease: Some(1),
            look: TerminalLook::Dark,
            ..Paperterm::default()
        };
        app.retain_grid(grid);
        let wire = kobo_stream::screen_json(&host.screen(0));
        assert_eq!(app.parse_screen(wire.as_bytes()), Some(true));
        assert!(app.rows[0].contains("▐▛███▜▌"), "{:?}", app.rows[0]);
        assert!(app.rows[14].starts_with("│ ═══ ║"), "{:?}", app.rows[14]);
        assert_eq!(
            app.styles[0][0].style.foreground,
            TerminalColour::Indexed(174)
        );

        let screen = app.screen();
        let paint = |appearance| {
            let chrome = Chrome::measuring(true).with_appearance(appearance);
            let mut surface = kobo_ui::Surface::new(
                usize::try_from(page.width).expect("a width"),
                usize::try_from(page.height).expect("a height"),
            );
            kobo_ui::render_with(&screen, &page, &chrome, &mut surface, None);
            surface
        };
        let colour = paint(kobo_ui::Appearance::Colour);
        let count = |surface: &kobo_ui::Surface, rgb: [u8; 3]| {
            (0..surface.width * surface.height)
                .filter(|&index| surface.rgb_at(index) == Some(rgb))
                .count()
        };
        assert!(count(&colour, [0xDD, 0x88, 0x88]) > 500, "no salmon logo");
        assert!(count(&colour, [0xCC, 0xEE, 0xCC]) > 500, "no green field");

        let grey = paint(kobo_ui::Appearance::Grey);
        assert!(!grey.has_colour());
        let prompt_field = grey
            .pixels
            .iter()
            .fold(0_usize, |count, &tone| count + usize::from(tone == 0x33));
        assert!(prompt_field > 500, "the prompt's field is not its grey");
    }

    #[test]
    fn full_tui_hidden_open_closed_replaces_rows_without_a_stale_duplicate() {
        let metrics = CLARA_BW_METRICS.oriented(Orientation::Landscape);
        let hidden = Paperterm::grid_for(Input::Full, false, &metrics);
        let open = Paperterm::grid_for(Input::Full, true, &metrics);
        assert!(hidden.1 > open.1);
        let host = kobo_stream::Session::new(kobo_stream::Grid {
            columns: hidden.0,
            rows: hidden.1,
        });
        let mut tui = String::from("\x1b[2J\x1b[H");
        for _ in 0..hidden.1.saturating_sub(6) {
            tui.push_str("\r\n");
        }
        tui.push_str(
            "Quick safety check\r\n\
             Security guide\r\n\
             1. Yes, I trust this folder\r\n\
             2. No, exit\r\n\
             Enter to confirm",
        );
        host.feed(tui.as_bytes());

        let mut app = Paperterm {
            view: View::Watching,
            input: Input::Full,
            session: Some(41),
            lease: Some(1),
            ..Paperterm::default()
        };
        app.retain_grid(hidden);
        assert_eq!(app.parse_screen(&wire_screen(&host.screen(0))), Some(true));
        assert_eq!(occurrences(&app.rows, "Enter to confirm"), 1);

        host.resize(kobo_stream::Grid {
            columns: open.0,
            rows: open.1,
        });
        host.feed(
            b"\x1b[2J\x1b[HQuick safety check\r\n\
              Security guide\r\n\
              1. Yes, I trust this folder\r\n\
              2. No, exit\r\n\
              Enter to confirm",
        );
        app.retain_grid(open);
        let smaller = host.screen(app.sequence);
        assert_eq!(app.parse_screen(&wire_screen(&smaller)), Some(true));
        assert_eq!(app.rows.len(), usize::from(open.1));
        assert_eq!(occurrences(&app.rows, "Enter to confirm"), 1);
        assert_eq!(app.session, Some(41));

        let cursor = app.cursor;
        app.retain_grid(hidden);
        assert_eq!(app.cursor, cursor, "grid expansion replaced the cursor");
        assert_eq!(app.session, Some(41));
        assert_eq!(occurrences(&app.rows, "Enter to confirm"), 1);
        assert!(app.rows[usize::from(open.1)..].iter().all(String::is_empty));

        host.resize(kobo_stream::Grid {
            columns: hidden.0,
            rows: hidden.1,
        });
        host.feed(
            b"\x1b[2J\x1b[HQuick safety check\r\n\
              Security guide\r\n\
              1. Yes, I trust this folder\r\n\
              2. No, exit\r\n\
              Enter to confirm",
        );
        let expanded = host.screen(app.sequence);
        assert!(app.parse_screen(&wire_screen(&expanded)).is_some());
        assert_eq!(app.rows.len(), usize::from(hidden.1));
        assert_eq!(occurrences(&app.rows, "Enter to confirm"), 1);
        assert!(app.rows[usize::from(open.1)..]
            .iter()
            .all(|row| row.trim().is_empty()));
        assert_eq!(app.session, Some(41));
    }

    #[test]
    fn rapid_keys_are_queued_in_order_and_batched_to_the_host_limit() {
        let mut app = Paperterm {
            view: View::Watching,
            input: Input::Controls,
            session: Some(41),
            lease: Some(1),
            ..Paperterm::default()
        };
        let mut context = Context::default();
        for _ in 0..22 {
            app.send(&mut context, b"\x1b[A");
        }
        let first = app.send.expect("first key post");
        assert_eq!(app.send_queue.len(), 21);

        app.on_task(
            &mut context,
            first,
            TaskOutcome::Completed(br#"{"accepted":true}"#.to_vec()),
        );
        let second = app.send.expect("whole-action queued batch");
        app.on_task(
            &mut context,
            second,
            TaskOutcome::Completed(br#"{"accepted":true}"#.to_vec()),
        );

        let payloads = posted_key_payloads(&context);
        assert_eq!(
            payloads,
            vec![base64(b"\x1b[A"), base64(&b"\x1b[A".repeat(21))]
        );
        assert!(kobo_stream::permits_input(
            kobo_stream::InputMode::Controls,
            &b"\x1b[A".repeat(21)
        ));
        assert!(app.send_queue.is_empty());
        assert!(app.send.is_none());
    }

    #[test]
    fn mixed_full_input_actions_keep_escape_and_utf8_sequences_whole() {
        let mut app = Paperterm {
            view: View::Watching,
            input: Input::Full,
            session: Some(41),
            lease: Some(1),
            ..Paperterm::default()
        };
        let mut context = Context::default();
        app.send(&mut context, b"x");
        let first = app.send.expect("active key post");
        for action in [b"\x1b[A".as_slice(), "界".as_bytes(), b"\r".as_slice()] {
            app.send(&mut context, action);
        }
        app.on_task(
            &mut context,
            first,
            TaskOutcome::Completed(br#"{"accepted":true}"#.to_vec()),
        );
        let second = app.send.expect("mixed action batch");
        app.on_task(
            &mut context,
            second,
            TaskOutcome::Completed(br#"{"accepted":true}"#.to_vec()),
        );
        assert_eq!(
            posted_key_payloads(&context),
            vec![base64(b"x"), base64(b"\x1b[A\xe7\x95\x8c\r")]
        );
    }

    #[test]
    fn uncertain_key_post_discards_queue_and_requires_explicit_resume() {
        for outcome in [
            TaskOutcome::Failed(kobo_sdk::TaskError::Unreachable),
            TaskOutcome::Completed(Vec::new()),
            TaskOutcome::Completed(br#"{"accepted":false}"#.to_vec()),
        ] {
            let mut app = Paperterm {
                view: View::Watching,
                input: Input::Full,
                session: Some(41),
                lease: Some(1),
                ..Paperterm::default()
            };
            let mut context = Context::default();
            app.send(&mut context, b"a");
            let first = app.send.unwrap();
            app.send(&mut context, b"b");
            app.on_task(&mut context, first, outcome);
            assert!(app.input_notice.is_some());
            assert!(app.send_queue.is_empty());
            app.send(&mut context, b"c");
            assert!(app.send.is_none());
            assert_eq!(posted_key_payloads(&context), vec![base64(b"a")]);
            app.clear_failure();
            assert!(
                app.input_notice.is_some(),
                "successful polling must not resume input"
            );
            app.on_action(&mut context, action_id(RESUME_INPUT));
            app.send(&mut context, b"d");
            assert_eq!(
                posted_key_payloads(&context),
                vec![base64(b"a"), base64(b"d")]
            );
        }
    }
    #[test]
    fn stalled_input_is_bounded_and_read_only_sessions_cannot_send() {
        let mut app = Paperterm {
            view: View::Watching,
            input: Input::Full,
            session: Some(41),
            lease: Some(1),
            ..Paperterm::default()
        };
        let mut context = Context::default();
        for _ in 0..300 {
            app.send(&mut context, b"x");
        }
        assert_eq!(app.input_notice.as_deref(), Some(INPUT_BUSY));
        assert!(app.send_queue.is_empty());
        assert_eq!(posted_key_payloads(&context).len(), 1);
        app.input_notice = None;
        app.input = Input::None;
        app.send(&mut context, b"x");
        assert_eq!(posted_key_payloads(&context).len(), 1);
    }
    #[test]
    fn input_recovery_keeps_the_resume_action_visible_at_every_text_size() {
        for text_scale in kobo_ui::TextScale::STEPS {
            let metrics = DisplayMetrics {
                text_scale,
                ..CLARA_BW_METRICS
            };
            let _runner = kobo_sdk::AppRunner::with_metrics(Paperterm::default(), metrics);
            let app = Paperterm {
                view: View::Watching,
                input: Input::Full,
                keyboard_open: true,
                session: Some(41),
                lease: Some(1),
                rows: vec!["terminal".into(); 64],
                input_notice: Some(INPUT_UNCERTAIN.into()),
                ..Paperterm::default()
            };
            let screen = app.screen();
            let chrome = Chrome::measuring(true);
            assert!(
                screen.diagnostics(&metrics, &chrome).issues.is_empty(),
                "{text_scale:?}"
            );
            let layout = screen.layout_with(&metrics, &chrome);
            assert!(layout.rect_of_action(action_id(RESUME_INPUT)).is_some());
            assert!(layout.rect_of_action(action_id("kb.r0c0")).is_none());
        }
    }
    #[test]
    fn malformed_terminal_delta_cannot_allocate_or_partially_replace_rows() {
        let mut app = Paperterm {
            rows: vec!["retained".into()],
            ..Paperterm::default()
        };
        for bytes in [
            br#"{"seq":1,"rows":[{"y":0,"cells":"changed"},{"y":999999999,"cells":"x"}]}"#
                .as_slice(),
            br#"{"seq":1,"rows":[{"y":-1,"cells":"x"}]}"#.as_slice(),
        ] {
            assert_eq!(app.parse_screen(bytes), None);
            assert_eq!(app.rows, ["retained"]);
            assert_eq!(app.sequence, 0);
        }
    }
    #[test]
    fn session_change_cancels_active_send_and_discards_queued_old_input() {
        let mut app = Paperterm {
            view: View::Watching,
            input: Input::Full,
            session: Some(41),
            lease: Some(1),
            ..Paperterm::default()
        };
        let mut context = Context::default();
        app.send(&mut context, b"old-active");
        let old_send = app.send.expect("active old-session post");
        app.send(&mut context, b"old-queued");
        app.hello = Some(TaskId(9));
        app.hello_grid = Some(app.grid(&context));
        app.on_task(
            &mut context,
            TaskId(9),
            TaskOutcome::Completed(br#"{"session":42,"input":"full"}"#.to_vec()),
        );
        assert_eq!(app.session, Some(42));
        assert!(app.send.is_none());
        assert!(app.send_queue.is_empty());
        assert!(context.commands().contains(&Command::Cancel(old_send)));

        app.on_task(
            &mut context,
            old_send,
            TaskOutcome::Completed(br#"{"accepted":true}"#.to_vec()),
        );
        assert!(app.send.is_none());
        app.send(&mut context, b"new");
        let latest_body = context
            .commands()
            .iter()
            .rev()
            .find_map(|command| match command {
                Command::Spawn {
                    work: Task::Post { body, .. },
                    ..
                } => Some(body),
                _ => None,
            })
            .expect("new-session post");
        assert!(latest_body.contains(r#""session":42"#));
        assert_eq!(posted_key_payloads(&context).last(), Some(&base64(b"new")));
    }

    #[test]
    fn controls_send_exact_bytes_and_full_input_is_not_shown_when_read_only() {
        assert_eq!(base64(b"\x1b[A"), "G1tB");
        let app = Paperterm {
            view: View::Watching,
            input: Input::None,
            rows: vec![String::new(); 20],
            ..Paperterm::default()
        };
        let screen = app.screen();
        // Pairing is behind the dots in the bar, and in the menu they open.
        assert!(screen
            .layout_with(&CLARA_BW_METRICS, &Chrome::default())
            .rect_of_action(action_id(MORE))
            .is_some());
        assert!(screen
            .diagnostics(&CLARA_BW_METRICS, &Chrome::default())
            .issues
            .is_empty());
        let open = Paperterm {
            more_open: true,
            ..app
        };
        assert!(open
            .screen()
            .layout_with(&CLARA_BW_METRICS, &Chrome::default())
            .rect_of_action(action_id(PAIRING_MENU))
            .is_some());
    }
    #[test]
    fn pairing_save_is_app_scoped() {
        let mut app = Paperterm {
            address: "host:9332".to_owned(),
            code: "abc123".to_owned(),
            ..Paperterm::default()
        };
        let mut context = Context::default();
        app.pairing_read = PairingRead::Available;
        app.save_pairing(&mut context);
        assert!(
            matches!(context.commands().first(), Some(Command::Store(StoreRequest::Save { key, .. })) if key == PAIRING)
        );
    }

    #[test]
    fn a_failed_poll_restarts_pairing_instead_of_retrying_a_dead_session() {
        let mut app = Paperterm {
            view: View::Watching,
            address: "host:9332".to_owned(),
            code: "abc123".to_owned(),
            lease: Some(1),
            session: Some(4),
            poll: Some(TaskId(9)),
            ..Paperterm::default()
        };
        let mut context = Context::default();
        app.on_task(
            &mut context,
            TaskId(9),
            TaskOutcome::Failed(kobo_sdk::TaskError::Unreachable),
        );
        assert_eq!(app.session, None);
        assert_eq!(
            context
                .commands()
                .iter()
                .filter(|command| matches!(command, Command::SetScreen(_)))
                .count(),
            1
        );
        let nap = app.nap.expect("retry sleep");
        app.on_task(
            &mut context,
            nap,
            TaskOutcome::Completed(br#"{"accepted":true}"#.to_vec()),
        );
        assert!(context.commands().iter().any(
            |command| matches!(command, Command::Spawn { work: Task::Fetch { url, .. }, .. } if url.contains("/lease?"))
        ));
    }

    #[test]
    fn reconnect_retains_terminal_rows_and_cursor_then_resumes_polling() {
        let rows = vec!["Claude".to_owned(), "thinking…".to_owned()];
        let cursor = Some(Caret::new(1, 9));
        let mut app = Paperterm {
            view: View::Watching,
            address: "host:9332".to_owned(),
            code: "abc123".to_owned(),
            rows: rows.clone(),
            cursor,
            input: Input::Full,
            lease: Some(1),
            session: Some(4),
            sequence: 27,
            poll: Some(TaskId(9)),
            reached: Reached::Before,
            ..Paperterm::default()
        };
        let mut context = Context::default();
        app.on_task(
            &mut context,
            TaskId(9),
            TaskOutcome::Failed(kobo_sdk::TaskError::Unreachable),
        );
        assert_retained_rows(&app.rows, &rows);
        assert_eq!(app.cursor, cursor);
        assert_eq!(app.failure.as_deref(), Some(OFF_AIR));

        let nap = app.nap.expect("retry sleep");
        app.on_task(
            &mut context,
            nap,
            TaskOutcome::Completed(br#"{"accepted":true}"#.to_vec()),
        );
        let lease_task = app.lease_task.expect("reconnect lease");
        app.on_task(
            &mut context,
            lease_task,
            TaskOutcome::Completed(br#"{"lease":2}"#.to_vec()),
        );
        let hello = app.hello.expect("reconnect hello");
        app.on_task(
            &mut context,
            hello,
            TaskOutcome::Completed(br#"{"session":5,"input":"full"}"#.to_vec()),
        );
        assert_retained_rows(&app.rows, &rows);
        assert_eq!(app.cursor, cursor);
        assert_eq!(app.session, Some(5));
        assert_eq!(app.sequence, 0);
        assert_eq!(app.failure, None);
        // Removing the reconnect banner returns its space to the terminal,
        // and the computer is asked for the larger grid, unless the grid
        // under the banner was already all a terminal may have.
        if let Some(resize) = app.hello {
            // Runtime callbacks get a fresh context with completed work released.
            let mut context = Context::default();
            app.on_task(
                &mut context,
                resize,
                TaskOutcome::Completed(br#"{"session":5,"input":"full"}"#.to_vec()),
            );
        } else {
            assert_eq!(usize::from(app.viewport.1), kobo_ui::MAX_TERMINAL_ROWS);
        }
        assert!(app.poll.is_some());
    }

    #[test]
    fn repairing_cancels_retry_and_fences_every_old_host_outcome() {
        let mut app = Paperterm {
            view: View::Watching,
            address: "old-host:9332".to_owned(),
            code: "old123".to_owned(),
            lease: Some(1),
            grid_generation: 9,
            hello: Some(TaskId(9)),
            hello_grid: Some((80, 24)),
            poll: Some(TaskId(10)),
            nap: Some(TaskId(11)),
            send: Some(TaskId(12)),
            session: Some(4),
            ..Paperterm::default()
        };
        let mut context = Context::default();
        app.on_action(&mut context, action_id(REPAIR));
        assert_eq!(app.pairing_generation, 1);
        assert_eq!(app.grid_generation, 0);
        assert!(app.hello.is_none());
        assert!(app.lease.is_none());
        assert!(app.poll.is_none());
        assert!(app.nap.is_none());
        assert!(app.send.is_none());
        for task in [TaskId(9), TaskId(10), TaskId(11), TaskId(12)] {
            assert!(context.commands().contains(&Command::Cancel(task)));
        }

        app.address = "new-host:9332".to_owned();
        app.code = "new123".to_owned();
        app.view = View::Watching;
        app.hello(&mut context);
        let lease_task = app.lease_task.expect("new pairing lease");
        assert!(context.commands().iter().any(
            |command| matches!(command, Command::Spawn { task, work: Task::Fetch { url, .. } }
                if *task == lease_task && url.contains("new-host:9332/lease"))
        ));

        app.on_task(
            &mut context,
            TaskId(9),
            TaskOutcome::Completed(br#"{"session":99,"input":"full"}"#.to_vec()),
        );
        app.on_task(
            &mut context,
            TaskId(11),
            TaskOutcome::Completed(br#"{"accepted":true}"#.to_vec()),
        );
        assert_eq!(app.lease_task, Some(lease_task));
        assert_eq!(app.session, None);
        assert_eq!(app.address, "new-host:9332");

        app.on_task(
            &mut context,
            lease_task,
            TaskOutcome::Completed(br#"{"lease":2}"#.to_vec()),
        );
        let current = app.hello.expect("new pairing hello");
        assert!(context.commands().iter().any(
            |command| matches!(command, Command::Spawn { task, work: Task::Fetch { url, .. } }
                if *task == current && url.contains("lease=2") && url.contains("generation=0"))
        ));
        app.on_task(
            &mut context,
            current,
            TaskOutcome::Completed(br#"{"session":5,"input":"full"}"#.to_vec()),
        );
        assert_eq!(app.session, Some(5));
        assert!(app.poll.is_some());
    }

    #[test]
    fn repeated_offline_failures_do_not_repaint() {
        let mut app = Paperterm {
            view: View::Watching,
            failure: Some(OFF_AIR.to_owned()),
            poll: Some(TaskId(9)),
            reached: Reached::Before,
            ..Paperterm::default()
        };
        let mut context = Context::default();
        app.on_task(
            &mut context,
            TaskId(9),
            TaskOutcome::Failed(kobo_sdk::TaskError::Unreachable),
        );
        assert!(!context
            .commands()
            .iter()
            .any(|command| matches!(command, Command::SetScreen(_))));
        assert!(app.nap.is_some());
    }

    #[test]
    fn successful_hello_clears_offline_state_with_one_repaint() {
        let mut app = Paperterm {
            view: View::Watching,
            address: "host:9332".to_owned(),
            code: "abc123".to_owned(),
            failure: Some(OFF_AIR.to_owned()),
            lease: Some(1),
            ..Paperterm::default()
        };
        let mut context = Context::default();
        app.hello = Some(TaskId(9));
        app.hello_grid = Some(app.grid(&context));
        app.on_task(
            &mut context,
            TaskId(9),
            TaskOutcome::Completed(br#"{"session":4,"input":"full"}"#.to_vec()),
        );
        assert_eq!(app.failure, None);
        assert_eq!(
            context
                .commands()
                .iter()
                .filter(|command| matches!(command, Command::SetScreen(_)))
                .count(),
            1
        );
    }

    #[test]
    fn successful_resize_hello_clears_offline_state_before_renegotiating() {
        let mut app = Paperterm {
            view: View::Watching,
            address: "host:9332".to_owned(),
            code: "abc123".to_owned(),
            failure: Some(OFF_AIR.to_owned()),
            lease: Some(1),
            ..Paperterm::default()
        };
        let mut context = Context::default();
        app.hello = Some(TaskId(9));
        app.hello_grid = Some(app.grid(&context));
        app.on_task(
            &mut context,
            TaskId(9),
            TaskOutcome::Completed(br#"{"session":4,"input":"controls"}"#.to_vec()),
        );
        assert_eq!(app.failure, None);
        assert_eq!(app.session, Some(4));
        assert_eq!(
            context
                .commands()
                .iter()
                .filter(|command| matches!(command, Command::SetScreen(_)))
                .count(),
            1
        );
        assert!(context.commands().iter().any(
            |command| matches!(command, Command::Spawn { work: Task::Fetch { url, .. }, .. } if url.contains("/hello?"))
        ));
        assert!(app.hello.is_some());
    }

    #[test]
    fn unchanged_successful_hello_does_not_repaint() {
        let mut app = Paperterm {
            view: View::Watching,
            address: "host:9332".to_owned(),
            code: "abc123".to_owned(),
            input: Input::Full,
            session: Some(4),
            hello: Some(TaskId(9)),
            ..Paperterm::default()
        };
        let mut context = Context::default();
        app.hello_grid = Some(app.grid(&context));
        app.on_task(
            &mut context,
            TaskId(9),
            TaskOutcome::Completed(br#"{"session":4,"input":"full"}"#.to_vec()),
        );
        assert!(!context
            .commands()
            .iter()
            .any(|command| matches!(command, Command::SetScreen(_))));
    }

    #[test]
    fn successful_unchanged_screen_clears_failure_with_one_repaint() {
        let mut app = Paperterm {
            view: View::Watching,
            address: "host:9332".to_owned(),
            code: "abc123".to_owned(),
            session: Some(4),
            failure: Some(OFF_AIR.to_owned()),
            poll: Some(TaskId(9)),
            ..Paperterm::default()
        };
        let mut context = Context::default();
        app.on_task(
            &mut context,
            TaskId(9),
            TaskOutcome::Completed(br#"{"seq":0,"rows":[],"ended":false,"exit":null}"#.to_vec()),
        );
        assert_eq!(app.failure, None);
        assert_eq!(
            context
                .commands()
                .iter()
                .filter(|command| matches!(command, Command::SetScreen(_)))
                .count(),
            1
        );
    }

    #[test]
    fn cursor_only_deltas_move_and_clear_the_visible_caret() {
        let mut app = Paperterm {
            rows: vec!["prompt".to_owned()],
            cursor: Some(Caret::new(0, 3)),
            ..Paperterm::default()
        };
        assert_eq!(
            app.parse_screen(
                br#"{"seq":2,"rows":[{"y":0,"cells":"prompt","cursor":2}],"ended":false}"#
            ),
            Some(true)
        );
        assert_eq!(app.cursor, Some(Caret::new(0, 2)));
        assert_eq!(
            app.parse_screen(
                br#"{"seq":3,"rows":[{"y":0,"cells":"prompt","cursor":null}],"ended":false}"#
            ),
            Some(true)
        );
        assert_eq!(app.cursor, None);
    }

    #[test]
    fn paperterm_uses_the_terminal_viewport_reported_by_the_runtime() {
        for metrics in [
            CLARA_BW_METRICS,
            CLARA_BW_METRICS.oriented(Orientation::Landscape),
        ] {
            let hidden = Paperterm::grid_for(Input::Full, false, &metrics);
            let open = Paperterm::grid_for(Input::Full, true, &metrics);
            let controls = Paperterm::grid_for(Input::Controls, false, &metrics);
            assert!(hidden.0 > 0 && hidden.1 > 0);
            assert_eq!(hidden.0, open.0);
            assert_eq!(controls.0, hidden.0);
            assert!(hidden.1 > open.1);
            assert!(hidden.1 > controls.1);
        }
    }

    #[test]
    fn paperterm_requests_portrait_before_its_first_screen() {
        let mut app = Paperterm::default();
        let mut context = Context::default();
        app.on_start(&mut context);
        assert_eq!(
            context.commands().first(),
            Some(&Command::SetOrientation(Orientation::Portrait))
        );
    }

    /// A session that is connected and takes the whole keyboard.
    fn typing() -> Paperterm {
        Paperterm {
            view: View::Watching,
            address: "host:9332".to_owned(),
            code: "abc123".to_owned(),
            input: Input::Full,
            lease: Some(1),
            session: Some(4),
            reached: Reached::Saved,
            pairing_read: PairingRead::Available,
            rows: vec![String::new(); 20],
            ..Paperterm::default()
        }
    }

    fn saved_turns(context: &Context) -> Vec<String> {
        context
            .commands()
            .iter()
            .filter_map(|command| match command {
                Command::Store(StoreRequest::Save { key, value }) if key == TURN_KEY => {
                    Some(String::from_utf8_lossy(value).into_owned())
                }
                _ => None,
            })
            .collect()
    }

    fn hello_grids(context: &Context) -> Vec<String> {
        context
            .commands()
            .iter()
            .filter_map(|command| match command {
                Command::Spawn {
                    work: Task::Fetch { url, .. },
                    ..
                } if url.contains("/hello?") => url
                    .split("grid=")
                    .nth(1)
                    .and_then(|rest| rest.split('&').next())
                    .map(str::to_owned),
                _ => None,
            })
            .collect()
    }

    #[test]
    fn paperterm_listens_for_a_keyboard_and_how_it_is_held_and_reads_its_turn_first() {
        let mut app = Paperterm::default();
        let mut context = Context::default();
        app.on_start(&mut context);
        let commands = context.commands();
        assert!(commands.contains(&Command::ListenForKeys(true)));
        assert!(commands.contains(&Command::WatchOrientation(true)));
        let loads: Vec<&str> = commands
            .iter()
            .filter_map(|command| match command {
                Command::Store(StoreRequest::Load { key }) => Some(key.as_str()),
                _ => None,
            })
            .collect();
        assert_eq!(loads, [TURN_KEY, HOSTS, PAIRING]);
    }

    #[test]
    fn keys_on_a_connected_keyboard_reach_the_shell_as_a_terminal_sends_them() {
        use kobo_sdk::{Key, KeyModifiers};
        let mut app = typing();
        let mut context = Context::default();
        app.on_key(&mut context, KeyPress::character('l'));
        app.on_key(
            &mut context,
            KeyPress {
                key: Key::Character('c'),
                modifiers: KeyModifiers {
                    control: true,
                    ..KeyModifiers::NONE
                },
                repeat: false,
            },
        );
        app.on_key(&mut context, KeyPress::plain(Key::Up));
        // The first goes at once; the rest wait their turn behind it.
        let posted = posted_key_payloads(&context);
        let queued: Vec<u8> = app.send_queue.iter().flatten().copied().collect();
        for expected in [&b"l"[..], &[0x03][..], &b"\x1b[A"[..]] {
            assert!(
                posted.contains(&base64(expected))
                    || queued
                        .windows(expected.len())
                        .any(|window| window == expected),
                "{expected:?} never left for the computer: {posted:?} {queued:?}"
            );
        }
    }

    #[test]
    fn a_read_only_session_or_a_menu_takes_no_keys() {
        for app in [
            Paperterm {
                input: Input::None,
                ..typing()
            },
            Paperterm {
                input: Input::Controls,
                ..typing()
            },
            Paperterm {
                view: View::PairingMenu,
                ..typing()
            },
        ] {
            let mut app = app;
            let mut context = Context::default();
            app.on_key(&mut context, KeyPress::character('x'));
            assert!(posted_key_payloads(&context).is_empty());
            assert!(app.send_queue.is_empty());
        }
    }

    #[test]
    fn the_first_key_from_a_keyboard_puts_the_drawn_keys_away() {
        let mut app = Paperterm {
            keyboard_open: true,
            ..typing()
        };
        let mut context = Context::default();
        app.on_key(&mut context, KeyPress::character('a'));
        assert!(!app.keyboard_open);
        assert_eq!(
            hello_grids(&context).len(),
            1,
            "the larger grid is asked for"
        );
    }

    #[test]
    fn turning_sideways_lies_the_page_down_remembers_it_and_regrids() {
        let mut app = typing();
        let mut context = Context::default();
        app.on_action(&mut context, action_id(MORE));
        assert!(app.more_open);
        app.on_action(&mut context, action_id(TURN));
        assert!(app.sideways && !app.more_open);
        assert!(context
            .commands()
            .contains(&Command::SetOrientation(Orientation::Landscape)));
        assert_eq!(
            saved_turns(&context),
            ["sideways\nusual\ndark\ndefault\ndefault"]
        );
        // Sideways is set in the type that gives eighty columns.
        let mut sideways = kobo_ui::CLARA_BW_METRICS.oriented(Orientation::Landscape);
        sideways.text_scale = Paperterm::sideways_default(&sideways);
        let landscape = Paperterm::grid_for(Input::Full, false, &sideways);
        assert!(landscape.0 >= SIDEWAYS_COLUMNS, "{landscape:?}");
        let wanted = format!("{}x{}", landscape.0, landscape.1);
        assert_eq!(hello_grids(&context), [wanted]);

        // And back.
        let mut context = Context::default();
        app.on_action(&mut context, action_id(MORE));
        app.on_action(&mut context, action_id(TURN));
        assert!(!app.sideways);
        assert!(context
            .commands()
            .contains(&Command::SetOrientation(Orientation::Portrait)));
        assert_eq!(
            saved_turns(&context),
            ["upright\nusual\ndark\ndefault\ndefault"]
        );
    }

    #[test]
    fn the_type_size_steps_from_the_menu_is_kept_for_each_way_the_page_lies_and_regrids() {
        let mut app = typing();
        let mut context = Context::default();
        app.on_action(&mut context, action_id(MORE));
        app.on_action(&mut context, action_id(TEXT_SIZE));
        assert!(app.sizing && !app.more_open);
        let upright = app.scale;
        let larger = upright.larger().expect("a larger size");
        app.on_action(&mut context, action_id(&size_action(larger)));
        assert_eq!(app.scale, larger);
        assert!(app.sizing, "the stepper stays open for the next notch");
        assert_eq!(
            saved_turns(&context),
            [format!(
                "upright\nusual\ndark\n{}\ndefault",
                larger.wire_value()
            )]
        );
        let mut page = kobo_ui::CLARA_BW_METRICS.oriented(Orientation::Portrait);
        page.text_scale = larger;
        let grid = Paperterm::grid_for(Input::Full, false, &page);
        assert_eq!(hello_grids(&context), [format!("{}x{}", grid.0, grid.1)]);
        assert_eq!(app.columns, grid.0);
        assert!(app.screen().text_scale == Some(larger));

        // Sideways keeps its own size, the one that gives eighty columns,
        // and upright finds its own again on the way back.
        app.on_action(&mut context, ActionId::BACK);
        assert!(!app.sizing);
        let mut context = Context::default();
        app.on_action(&mut context, action_id(MORE));
        app.on_action(&mut context, action_id(TURN));
        let sideways = kobo_ui::CLARA_BW_METRICS.oriented(Orientation::Landscape);
        assert_eq!(app.scale, Paperterm::sideways_default(&sideways));
        assert!(app.columns >= SIDEWAYS_COLUMNS);
        app.on_action(&mut context, action_id(MORE));
        app.on_action(&mut context, action_id(TURN));
        assert_eq!(app.scale, larger);

        // And both come back from the record.
        let mut restored = Paperterm::default();
        restored.restore_turn(Some(
            format!("upright\nusual\ndark\n{}\ndefault", larger.wire_value()).as_bytes(),
        ));
        assert_eq!(restored.upright_scale, Some(larger));
        assert_eq!(restored.sideways_scale, None);
        // A record from before the sizes keeps the reader's own size.
        restored.restore_turn(Some(b"sideways\nusual\npaper"));
        assert_eq!(
            (restored.upright_scale, restored.sideways_scale),
            (None, None)
        );
    }

    #[test]
    fn a_sideways_clara_is_set_in_the_largest_type_that_still_gives_eighty_columns() {
        let sideways = kobo_ui::CLARA_BW_METRICS.oriented(Orientation::Landscape);
        let _runner = kobo_sdk::AppRunner::with_metrics(Paperterm::default(), sideways);
        let chosen = Paperterm::sideways_default(&sideways);
        assert!(Paperterm::columns_at(&sideways, chosen) >= SIDEWAYS_COLUMNS);
        if let Some(larger) = chosen.larger() {
            assert!(Paperterm::columns_at(&sideways, larger) < SIDEWAYS_COLUMNS);
        }
    }

    #[test]
    fn styled_runs_from_the_computer_reach_the_screen_and_asking_for_them_is_in_the_hello() {
        let mut app = typing();
        app.viewport = (80, 20);
        let reply = br#"{"seq":2,"rows":[{"y":0,"cells":"\u2590\u259b ok","cursor":null,"runs":[[0,2,1,-1,1],[3,2,-1,66307,16],[9,1,999999999,-1,0]]},{"y":1,"cells":"plain","cursor":null}],"ended":false,"exit":null}"#;
        assert_eq!(app.parse_screen(reply), Some(true));
        assert_eq!(app.rows[0], "▐▛ ok");
        assert_eq!(
            app.styles[0],
            [
                TerminalRun {
                    start: 0,
                    length: 2,
                    style: TerminalStyle {
                        foreground: TerminalColour::Indexed(1),
                        background: TerminalColour::Default,
                        flags: TerminalStyle::BOLD,
                    },
                },
                TerminalRun {
                    start: 3,
                    length: 2,
                    style: TerminalStyle {
                        foreground: TerminalColour::Default,
                        background: TerminalColour::Rgb([1, 2, 3]),
                        flags: TerminalStyle::INVERSE,
                    },
                },
            ],
            "a run with a colour out of range is left out, not the row"
        );
        assert!(app.styles[1].is_empty());
        let screen = app.screen();
        let styled = screen.nodes.iter().any(|node| {
            matches!(node, kobo_ui::Node::Terminal { styles, .. } if styles.first().is_some_and(|row| row.len() == 2))
        });
        assert!(styled, "the runs are not on the screen");

        let mut context = Context::default();
        app.hello(&mut context);
        assert!(context.commands().iter().any(|command| matches!(
            command,
            Command::Spawn { work: Task::Fetch { url, .. }, .. } if url.contains("/hello?") && url.ends_with("&rich=1")
        )));
    }

    #[test]
    fn the_other_way_round_is_offered_only_sideways_and_sent_before_the_turn() {
        let mut app = typing();
        assert_eq!(
            app.more_items(),
            [
                (TURN, "Turn sideways"),
                (TEXT_SIZE, "Text size"),
                (LOOK, "Colours"),
                (PAIRING_MENU, "Pairing")
            ]
        );
        app.sideways = true;
        assert_eq!(
            app.more_items(),
            [
                (TURN, "Turn upright"),
                (OTHER_WAY, "Turn the other way"),
                (TEXT_SIZE, "Text size"),
                (LOOK, "Colours"),
                (PAIRING_MENU, "Pairing")
            ]
        );
        let mut context = Context::default();
        app.on_action(&mut context, action_id(OTHER_WAY));
        let commands = context.commands();
        let turned = commands
            .iter()
            .position(|command| *command == Command::TurnSideways(LandscapeTurn::CounterClockwise))
            .expect("the side is sent");
        let oriented = commands
            .iter()
            .position(|command| *command == Command::SetOrientation(Orientation::Landscape))
            .expect("the page is asked for again");
        assert!(turned < oriented);
        assert_eq!(
            saved_turns(&context),
            ["sideways\nother\ndark\ndefault\ndefault"]
        );
    }

    #[test]
    fn a_turn_kept_from_last_time_lies_the_page_before_the_first_grid() {
        let mut app = Paperterm::default();
        let mut context = Context::default();
        app.on_start(&mut context);
        let mut context = Context::default();
        app.on_store(
            &mut context,
            StoreResult::Loaded {
                key: TURN_KEY.into(),
                value: Some(b"sideways\nusual".to_vec()),
            },
        );
        assert!(app.sideways);
        assert!(context
            .commands()
            .contains(&Command::SetOrientation(Orientation::Landscape)));
        // Unreadable is upright.
        app.restore_turn(Some(b"\xff\xfe"));
        assert!(!app.sideways && !app.other_side);
        app.restore_turn(None);
        assert!(!app.sideways);
    }

    #[test]
    fn a_reader_that_says_how_it_is_held_turns_the_page_by_being_turned() {
        let mut app = typing();
        let mut context = Context::default();
        app.on_held(&mut context, Some(Orientation::Landscape));
        assert!(app.sideways);
        assert!(context
            .commands()
            .contains(&Command::SetOrientation(Orientation::Landscape)));
        // No switches the next tilt would undo, only the look and Pairing.
        assert_eq!(
            app.more_items(),
            [
                (TEXT_SIZE, "Text size"),
                (LOOK, "Colours"),
                (PAIRING_MENU, "Pairing")
            ]
        );
        // No side is sent: such a reader lies the page by how it is held.
        app.other_side = true;
        let mut context = Context::default();
        app.on_held(&mut context, Some(Orientation::Portrait));
        app.on_held(&mut context, Some(Orientation::Landscape));
        assert!(!context
            .commands()
            .iter()
            .any(|command| matches!(command, Command::TurnSideways(_))));
    }

    #[test]
    fn a_turn_waits_to_be_saved_while_the_pairing_is_being_saved() {
        let mut app = Paperterm {
            pairing_writing: Some("host:9332\nabc123".into()),
            ..typing()
        };
        let mut context = Context::default();
        app.on_action(&mut context, action_id(TURN));
        assert!(saved_turns(&context).is_empty());
        assert!(app.turn_unsaved);
        let mut context = Context::default();
        app.on_store(
            &mut context,
            StoreResult::Saved {
                key: PAIRING.into(),
            },
        );
        assert_eq!(
            saved_turns(&context),
            ["sideways\nusual\ndark\ndefault\ndefault"]
        );
        assert!(!app.turn_unsaved);
    }

    #[test]
    fn a_working_session_has_no_status_line_and_a_troubled_one_does() {
        let secondary = |app: &Paperterm| {
            app.screen()
                .nodes
                .iter()
                .any(|node| matches!(node, kobo_ui::Node::Secondary { .. }))
        };
        assert!(!secondary(&typing()));
        for troubled in [
            Paperterm {
                session: None,
                ..typing()
            },
            Paperterm {
                failure: Some(OFF_AIR.into()),
                ..typing()
            },
            Paperterm {
                view: View::Ended,
                ..typing()
            },
            Paperterm {
                pairing_read: PairingRead::Temporary,
                ..typing()
            },
        ] {
            assert!(secondary(&troubled), "{:?}", troubled.session_label());
        }
    }

    #[test]
    fn the_terminal_hides_its_top_bar_like_a_picture_does() {
        let screen = typing().screen();
        assert!(screen.reading && screen.auto_hide_top_bar);
        // An ended session is not live, and keeps the way out in sight.
        let ended = Paperterm {
            view: View::Ended,
            ..typing()
        }
        .screen();
        assert!(ended.reading && !ended.auto_hide_top_bar);
        // The other screens keep theirs.
        let menu = Paperterm {
            view: View::PairingMenu,
            ..typing()
        }
        .screen();
        assert!(!menu.auto_hide_top_bar);
    }

    #[test]
    fn a_terminal_without_a_live_session_always_shows_back_and_the_dots() {
        let lost = || Paperterm {
            session: None,
            lease: None,
            reached: Reached::Before,
            failure: Some(OFF_AIR.into()),
            rows: vec!["last row from the computer".to_owned(); 60],
            ..typing()
        };
        let reconnecting = lost();
        let not_connected = Paperterm {
            reached: Reached::Saved,
            failure: Some(NOT_ANSWERING.into()),
            ..lost()
        };
        let connecting = Paperterm {
            failure: None,
            ..lost()
        };
        let ended = Paperterm {
            view: View::Ended,
            ..typing()
        };
        for (state, app) in [
            ("reconnecting", &reconnecting),
            ("not connected", &not_connected),
            ("connecting", &connecting),
            ("ended", &ended),
        ] {
            for metrics in [
                CLARA_BW_METRICS,
                CLARA_BW_METRICS.oriented(Orientation::Landscape),
            ] {
                let label = format!("{state} at {}x{}", metrics.width, metrics.height);
                // As the runtime first draws a screen: with a bar that asked
                // to hide out of sight, before any touch has called it back.
                let chrome = Chrome::with_back(true);
                let screen = kobo_ui::ensure_way_back_revealed(
                    app.screen(),
                    &chrome,
                    "paperterm",
                    kobo_ui::TopBarState::Hidden,
                );
                let layout = screen.layout_with(&metrics, &chrome);
                assert!(
                    layout.rect_of_action(ActionId::BACK).is_some(),
                    "{label}: no Back"
                );
                assert!(
                    layout.rect_of_action(action_id(MORE)).is_some(),
                    "{label}: no dots"
                );
                // The bar is laid out above the rows rather than over them,
                // and the rows that do not fit under it are left off rather
                // than drawn past the foot.
                let bar = layout
                    .nodes
                    .iter()
                    .find(|node| node.kind == kobo_ui::LayoutKind::TopBar)
                    .expect("a bar")
                    .rect;
                let grid = layout
                    .nodes
                    .iter()
                    .find(|node| node.kind == kobo_ui::LayoutKind::TerminalGrid)
                    .expect("a terminal")
                    .rect;
                assert!(grid.y >= bar.y + bar.height, "{label}: rows under the bar");
                assert!(
                    grid.y + grid.height <= metrics.height,
                    "{label}: rows past the foot"
                );
                let issues = screen.diagnostics(&metrics, &chrome).issues;
                assert!(issues.is_empty(), "{label}: {issues:?}");
            }
        }
    }

    #[test]
    fn terminal_rows_never_push_enabled_controls_off_panel() {
        for metrics in [
            CLARA_BW_METRICS,
            CLARA_BW_METRICS.oriented(Orientation::Landscape),
        ] {
            for (input, keyboard_open) in [
                (Input::Controls, false),
                (Input::Full, false),
                (Input::Full, true),
            ] {
                let app = Paperterm {
                    view: View::Watching,
                    input,
                    keyboard_open,
                    rows: vec!["terminal row".to_owned(); 64],
                    ..Paperterm::default()
                };
                let screen = app.screen();
                let chrome = Chrome::measuring(true);
                assert!(
                    screen.diagnostics(&metrics, &chrome).issues.is_empty(),
                    "{input:?} controls were clipped at {}x{}",
                    metrics.width,
                    metrics.height
                );
                let required = match (input, keyboard_open) {
                    (Input::Controls, _) => CONTROL_KEYS
                        .iter()
                        .map(|(name, _, _)| action_id(name))
                        .collect::<Vec<_>>(),
                    (Input::Full, true) => [
                        TOGGLE_KEYBOARD,
                        "term.esc",
                        "term.right",
                        "kb.r0c0",
                        KB_ENTER,
                    ]
                    .map(action_id)
                    .to_vec(),
                    (Input::Full, false) => vec![action_id(TOGGLE_KEYBOARD)],
                    (Input::None, _) => unreachable!(),
                };
                let layout = screen.layout_with(&metrics, &chrome);
                for action in required {
                    assert!(
                        layout.rect_of_action(action).is_some(),
                        "{input:?} action {action:?} was not visible at {}x{}",
                        metrics.width,
                        metrics.height
                    );
                }
            }
        }
    }

    #[test]
    fn negotiated_grid_matches_the_rows_the_layout_can_show() {
        for metrics in [
            CLARA_BW_METRICS,
            CLARA_BW_METRICS.oriented(Orientation::Landscape),
        ] {
            for (input, keyboard_open) in [
                (Input::None, false),
                (Input::Controls, false),
                (Input::Full, false),
                (Input::Full, true),
            ] {
                let (_, rows) = Paperterm::grid_for(input, keyboard_open, &metrics);
                let app = Paperterm {
                    view: View::Watching,
                    input,
                    keyboard_open,
                    session: Some(1),
                    rows: vec!["terminal row".to_owned(); usize::from(rows)],
                    ..Paperterm::default()
                };
                // Drawn as the runtime draws a reading screen: no band, and
                // the bar either out of sight or called back over the page.
                let screen = app.screen();
                assert!(screen.reading && screen.auto_hide_top_bar);
                let mut hidden = screen.clone();
                hidden.top_bar = None;
                for (bar, drawn) in [("bar shown", &screen), ("bar hidden", &hidden)] {
                    let layout = drawn.layout_with(&metrics, &Chrome::with_back(true));
                    let shown = layout
                        .nodes
                        .iter()
                        .find(|node| node.kind == kobo_ui::LayoutKind::TerminalGrid)
                        .expect("terminal")
                        .text_lines
                        .len();
                    assert_eq!(
                        shown,
                        usize::from(rows),
                        "{input:?}, keyboard_open={keyboard_open}, {bar}, {}x{}",
                        metrics.width,
                        metrics.height
                    );
                }
            }
        }
    }

    #[test]
    fn hello_is_repeated_once_when_the_host_input_mode_changes_the_grid() {
        let mut app = Paperterm {
            view: View::Watching,
            address: "host:9332".to_owned(),
            code: "abc123".to_owned(),
            ..Paperterm::default()
        };
        let mut context = Context::default();
        let first = begin_hello(&mut app, &mut context);
        let first_grid = app.hello_grid.expect("initial grid");
        assert_host_valid(first_grid, "initial hello");
        app.on_task(
            &mut context,
            first,
            TaskOutcome::Completed(
                br#"{"session":42,"grid":"100x25","title":"claude","input":"controls"}"#.to_vec(),
            ),
        );
        assert_eq!(app.input, Input::Controls);
        assert_eq!(app.session, Some(42));
        let second = app.hello.expect("control grid hello");
        let second_grid = app.hello_grid.expect("control grid");
        assert_host_valid(second_grid, "controls resize hello");
        assert_ne!(second_grid, first_grid);
        app.on_task(
            &mut context,
            second,
            TaskOutcome::Completed(br#"{"session":42,"input":"controls"}"#.to_vec()),
        );
        assert!(app.hello.is_none());
        assert!(app.poll.is_some());
    }

    #[test]
    fn every_character_the_keys_send_has_a_key_drawn_for_it() {
        // Paperterm draws its own terminal keys, and while that copy spelled
        // the symbol rows out itself it fell behind the shared keyboard: the
        // underscore and the hash were decoded but never drawn, so a shell
        // mirrored here could take neither.
        const PAGES: [&[&str]; 4] = [&[], &["kb.shift"], &["kb.layer"], &["kb.layer", "kb.shift"]];
        for page in PAGES {
            let mut keys = TerminalKeys::new();
            for name in page {
                let _changed = keys.press(action_id(name));
            }
            let drawn = paperterm_terminal_keys(ScreenBuilder::new("keys"), &keys)
                .build()
                .nodes
                .into_iter()
                .flat_map(|node| match node {
                    kobo_ui::Node::Grid { cells, .. } => cells,
                    _ => Vec::new(),
                })
                .map(|cell| (cell.action, cell.label))
                .collect::<Vec<_>>();
            for row in 0..3 {
                for column in 0..16 {
                    let action = action_id(&format!("kb.r{row}c{column}"));
                    let Some(Typed::Send(bytes)) = keys.clone().press(action) else {
                        continue;
                    };
                    let sent = String::from_utf8(bytes).expect("a key sends text");
                    assert!(
                        drawn.contains(&(action, sent.clone())),
                        "{page:?}: {sent:?} is sent by a key that is not drawn"
                    );
                }
            }
        }
    }

    #[test]
    fn landscape_keyboard_is_compact_and_all_keys_remain_in_bounds() {
        let metrics = CLARA_BW_METRICS.oriented(Orientation::Landscape);
        let app = Paperterm {
            view: View::Watching,
            input: Input::Full,
            keyboard_open: true,
            rows: vec!["terminal".to_owned(); 64],
            ..Paperterm::default()
        };
        let layout = app.screen().layout_with(&metrics, &Chrome::measuring(true));
        let keys = layout
            .nodes
            .iter()
            .filter(|node| matches!(node.kind, kobo_ui::LayoutKind::Cell(..)))
            .collect::<Vec<_>>();
        let mut key_rows = keys.iter().map(|key| key.rect.y).collect::<Vec<_>>();
        key_rows.sort_unstable();
        key_rows.dedup();
        assert_eq!(key_rows.len(), 4);
        assert!(keys.iter().all(|key| {
            key.rect.x >= 0
                && key.rect.y >= 0
                && key.rect.x + key.rect.width <= metrics.width
                && key.rect.y + key.rect.height <= metrics.height
                && key.rect.width >= metrics.touch_target_minimum()
                && key.rect.height >= metrics.touch_target_minimum()
        }));
    }

    fn drawn_look(app: &Paperterm) -> Option<TerminalLook> {
        app.screen().nodes.iter().find_map(|node| match node {
            kobo_sdk::Node::Terminal { look, .. } => Some(*look),
            _ => None,
        })
    }

    /// The terminal is dark until the owner picks another look from Colours,
    /// the choice is kept with the turn, and picking does not ask the
    /// computer for a new grid.
    #[test]
    fn the_terminal_is_dark_until_the_owner_picks_another_look() {
        let mut app = typing();
        assert_eq!(drawn_look(&app), Some(TerminalLook::Dark));
        let mut context = Context::default();
        app.on_action(&mut context, action_id(MORE));
        app.on_action(&mut context, action_id(LOOK));
        // A grey reader is offered the two looks it can tell apart.
        assert_eq!(
            app.more_items(),
            [
                ("terminal-look-paper", "Paper"),
                ("terminal-look-dark", "Dark (current)")
            ]
        );
        // Back returns to the menu rather than closing it.
        app.on_action(&mut context, ActionId::BACK);
        assert!(app.more_open && !app.choosing_look);
        app.on_action(&mut context, action_id(LOOK));
        app.on_action(&mut context, action_id("terminal-look-paper"));
        assert_eq!(drawn_look(&app), Some(TerminalLook::Paper));
        assert!(!app.more_open);
        assert_eq!(
            saved_turns(&context),
            ["upright\nusual\npaper\ndefault\ndefault"]
        );
        // Kept between sessions, and a record from before looks is dark.
        let mut restored = Paperterm::default();
        restored.restore_turn(Some(b"sideways\nusual\ngreen"));
        assert!(restored.sideways);
        assert_eq!(restored.look, TerminalLook::Green);
        restored.restore_turn(Some(b"sideways\nusual"));
        assert_eq!(restored.look, TerminalLook::Dark);
    }

    /// A colour reader is offered sand and bottle green as well, and a look
    /// it was not offered cannot be chosen by its action.
    #[test]
    fn a_colour_reader_is_offered_sand_and_bottle_green() {
        let mut app = typing();
        let mut context = Context::default();
        app.on_action(&mut context, action_id("terminal-look-green"));
        assert_eq!(drawn_look(&app), Some(TerminalLook::Dark));
        app.colour = true;
        app.on_action(&mut context, action_id(MORE));
        app.on_action(&mut context, action_id(LOOK));
        let names: Vec<_> = app
            .more_items()
            .into_iter()
            .map(|(_, label)| label)
            .collect();
        assert_eq!(names, ["Paper", "Dark (current)", "Sand", "Bottle green"]);
        app.on_action(&mut context, action_id("terminal-look-green"));
        assert_eq!(drawn_look(&app), Some(TerminalLook::Green));
    }
}
